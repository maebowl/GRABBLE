//! Air control: hold a direction and turn the camera, and your hop curves with it.
//!
//! Ahoy already has Quake/Source air *strafing* (`air_accelerate`): speed only changes when you
//! hold a direction almost perpendicular to your velocity and turn smoothly toward it. That works
//! with a mouse and strafe keys but is very hard on a controller, and holding the stick forward
//! while turning does nothing at speed.
//!
//! So on top of it we add CPMA-style air control (Challenge ProMode Arena, as reimplemented in
//! Xonotic's `CPM_PM_Aircontrol`, `qcsrc/common/physics/player.qc`): while airborne and pushing
//! the stick mostly forward, your horizontal velocity is rotated toward where you're steering.
//! Speed is kept (minus an optional penalty), so a slide-hop chain can be steered around
//! corners with the right stick, like Titanfall's in-air turning.
//!
//! Per tick, with `v` the horizontal velocity direction and `w` the wish direction:
//! `k = 32 * strength * dot(v, w)^power * dt` (Quake units), and the new direction is
//! `normalize(v * speed + w * k)`. Defaults are Xonotic's `physicsCPMA.cfg`: strength 150,
//! power 2, penalty 0.

use bevy::prelude::*;
use bevy_ahoy::{input::AccumulatedInput, prelude::*};

use super::{MovementState, Player, PlayerSystems};
use crate::tuning::{MovementTuning, UNIT};

pub(super) fn plugin(app: &mut App) {
    app.add_systems(
        FixedPostUpdate,
        apply_air_control.in_set(PlayerSystems::PreMove),
    );
}

fn apply_air_control(
    time: Res<Time>,
    tuning: Res<MovementTuning>,
    mut players: Query<
        (
            &mut avian3d::prelude::LinearVelocity,
            &AccumulatedInput,
            &CharacterControllerState,
            &MovementState,
        ),
        With<Player>,
    >,
) {
    for (mut velocity, input, kcc, state) in &mut players {
        // Wallrun and grapple steer by their own rules (`player::wallrun`, `player::grapple`).
        if kcc.grounded.is_some()
            || tuning.air_control <= 0.0
            || matches!(*state, MovementState::Wallrun | MovementState::Grapple)
        {
            continue;
        }
        let Some(stick) = input.last_movement else {
            continue;
        };
        let Some(wish_dir) = wish_direction(kcc.orientation, stick) else {
            continue;
        };
        velocity.0 = air_control(velocity.0, wish_dir, stick, &tuning, time.delta_secs());
    }
}

/// World-space horizontal direction the stick points, relative to the camera's yaw.
fn wish_direction(orientation: Quat, stick: Vec2) -> Option<Vec3> {
    let forward = (orientation * Vec3::NEG_Z).with_y(0.0).normalize_or_zero();
    let right = (orientation * Vec3::X).with_y(0.0).normalize_or_zero();
    (forward * stick.y + right * stick.x).try_normalize()
}

/// CPMA air control on a velocity. Pure, so it can be tested without an app.
fn air_control(
    velocity: Vec3,
    wish_dir: Vec3,
    stick: Vec2,
    tuning: &MovementTuning,
    dt: f32,
) -> Vec3 {
    // CPMA only steers with forward held. For an analog stick: full effect straight forward,
    // fading out by 60 degrees off forward (CPMA's `k = 2 * movity - 1`), scaled by tilt.
    let tilt = stick.length().min(1.0);
    let forwardness = stick.y / stick.length().max(f32::EPSILON);
    let mut k = ((2.0 * forwardness - 1.0) * tilt).max(0.0);
    if k <= 0.0 {
        return velocity;
    }

    let horizontal = velocity.with_y(0.0);
    let Some(dir) = horizontal.try_normalize() else {
        return velocity;
    };
    let mut speed = horizontal.length();
    let dot = dir.dot(wish_dir);
    if dot <= 0.0 {
        // Can't turn more than 90 degrees this way; that's braking, which air strafing handles.
        return velocity;
    }

    k *= dot.powf(tuning.air_control_power) * dt;
    speed = (speed - tuning.air_control_penalty * (1.0 - dot * dot).max(0.0).sqrt() * k).max(0.0);
    k *= 32.0 * tuning.air_control * UNIT;
    let new_dir = (dir * speed + wish_dir * k).normalize_or_zero();
    new_dir * speed + Vec3::Y * velocity.y
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn turning_keeps_speed_and_curves_the_hop() {
        let tuning = MovementTuning::default();
        let mut velocity = Vec3::new(0.0, 3.0, -15.0);
        // Camera turned 45 degrees right, stick held forward, for half a second.
        let wish = Vec3::new(1.0, 0.0, -1.0).normalize();
        for _ in 0..32 {
            velocity = air_control(velocity, wish, Vec2::Y, &tuning, 1.0 / 64.0);
        }
        let horizontal = velocity.with_y(0.0);
        let turned = horizontal.angle_between(Vec3::NEG_Z).to_degrees();
        println!(
            "air control: turned {turned:.1} deg in 0.5 s at {:.2} m/s",
            horizontal.length()
        );
        assert!((horizontal.length() - 15.0).abs() < 1e-3, "speed kept");
        assert!(turned > 20.0, "hop curves toward the camera: {turned}");
        assert_eq!(velocity.y, 3.0, "vertical untouched");
    }

    #[test]
    fn sideways_stick_does_nothing() {
        let tuning = MovementTuning::default();
        let v = Vec3::new(0.0, 0.0, -15.0);
        assert_eq!(air_control(v, Vec3::X, Vec2::X, &tuning, 1.0 / 64.0), v);
    }
}
