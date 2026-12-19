//! Gamepad camera look, modelled on Respawn's (Titanfall 2 / Apex) custom look controls.
//!
//! Ahoy's `RotateCamera` adds its value straight to the camera each time it fires. That suits
//! mouse deltas, but a held stick fires every frame, so turn speed would depend on frame rate.
//! This handles the right stick separately, in degrees per second:
//!
//! 0. Per-direction range calibration. Switch controllers store calibration (center plus a
//!    separate range for each of +X, -X, +Y, -Y) in the controller, and SDL's Switch driver
//!    applies it, but Bevy's input backend (gilrs, over plain HID on macOS) doesn't, so
//!    mabel's Switch Pro reads ~0.6 one way and ~0.8 the other. We learn the furthest each of
//!    the four directions has gone and scale each one separately, so full tilt reads 1.0 in
//!    every direction.
//! 1. Radial dead zone (inner) and outer threshold: the stick reads 0 until it leaves the dead
//!    zone and full tilt a little before the physical edge.
//! 2. Response curve: `t^curve`, for fine aim near the center.
//! 3. Base yaw/pitch speed at full tilt.
//! 4. Turn ramp: once the stick is held at full tilt for `turn_ramp_delay`, extra yaw/pitch
//!    speed fades in over `turn_ramp_time`. Small aim stays precise, but a held flick spins
//!    you around fast. Releasing the edge resets it.

use std::f32::consts::FRAC_PI_2;

use bevy::prelude::*;
use bevy_ahoy::{input::AccumulatedInput, prelude::*};
use bevy_enhanced_input::prelude::*;

use crate::tuning::MovementTuning;

pub(super) fn plugin(app: &mut App) {
    app.add_observer(apply_stick_move)
        .add_observer(apply_stick_look)
        .add_observer(reset_turn_ramp);
}

/// Raw right stick, -1..1 per axis. Shaping happens in [`apply_stick_look`].
#[derive(Debug, InputAction)]
#[action_output(Vec2)]
pub struct StickLook;

/// Raw left stick, -1..1 per axis. Calibrated in [`apply_stick_move`], then handed to Ahoy.
#[derive(Debug, InputAction)]
#[action_output(Vec2)]
pub struct StickMove;

/// Learned per-direction range of the left stick: [+X, -X, +Y, -Y]. Lives on the player.
#[derive(Component, Debug)]
pub struct MoveStickRange(pub [f32; 4]);

impl Default for MoveStickRange {
    fn default() -> Self {
        Self([MIN_STICK_RANGE; 4])
    }
}

/// Left stick -> Ahoy movement. Ahoy only uses the stick's direction (it always moves at full
/// `speed`), so an uneven stick bends diagonals; calibrating each direction straightens them.
fn apply_stick_move(
    stick: On<Fire<StickMove>>,
    tuning: Res<MovementTuning>,
    mut players: Query<(&mut MoveStickRange, &mut AccumulatedInput)>,
) {
    let Ok((mut range, mut input)) = players.get_mut(stick.context) else {
        return;
    };
    // Dead zone on the raw value, before calibration. Calibration can scale a direction up to
    // 2x, so applying the dead zone afterwards turned resting drift into walking.
    let dead_zone = tuning.move_dead_zone;
    let calibrated = calibrate(stick.value, dead_zone, &mut range.0);
    let magnitude = calibrated.length();
    if magnitude <= dead_zone {
        return;
    }
    let t = ((magnitude - dead_zone) / (1.0 - dead_zone).max(f32::EPSILON)).min(1.0);
    input.last_movement = Some(calibrated / magnitude * t);
}

/// How long the right stick has been held at full tilt, and the stick's learned range.
/// Lives on the player.
#[derive(Component, Debug)]
pub struct TurnRamp {
    at_edge_secs: f32,
    /// Furthest the stick has gone in +X, -X, +Y, -Y. Starts low so a short-range pad reaches
    /// full tilt right away; each grows the first time the stick goes further that way.
    pub range: [f32; 4],
}

impl Default for TurnRamp {
    fn default() -> Self {
        Self {
            at_edge_secs: 0.0,
            range: [MIN_STICK_RANGE; 4],
        }
    }
}

/// Lowest range we'll calibrate to, so a gentle first push isn't treated as full tilt forever.
const MIN_STICK_RANGE: f32 = 0.5;

fn apply_stick_look(
    look: On<Fire<StickLook>>,
    time: Res<Time>,
    tuning: Res<MovementTuning>,
    friction: Res<super::grapple::AimFriction>,
    mut players: Query<(&CharacterControllerCamera, &mut TurnRamp)>,
    mut transforms: Query<&mut Transform>,
) {
    let Ok((camera, mut ramp)) = players.get_mut(look.context) else {
        return;
    };
    let Ok(mut transform) = transforms.get_mut(camera.get()) else {
        return;
    };

    let calibrated = calibrate(look.value, tuning.stick_dead_zone, &mut ramp.range);

    let (shaped, at_edge) = shape_stick(
        calibrated,
        tuning.stick_dead_zone,
        tuning.stick_outer_threshold,
        tuning.stick_curve,
    );

    // Turn ramp: extra speed fades in while the stick stays at full tilt.
    ramp.at_edge_secs = if at_edge {
        ramp.at_edge_secs + time.delta_secs()
    } else {
        0.0
    };
    let ramp_t = if tuning.stick_turn_ramp_time > 0.0 {
        ((ramp.at_edge_secs - tuning.stick_turn_ramp_delay) / tuning.stick_turn_ramp_time)
            .clamp(0.0, 1.0)
    } else if ramp.at_edge_secs > tuning.stick_turn_ramp_delay {
        1.0
    } else {
        0.0
    };
    let yaw_speed = tuning.stick_yaw_speed + tuning.stick_turn_extra_yaw * ramp_t;
    let pitch_speed = tuning.stick_pitch_speed + tuning.stick_turn_extra_pitch * ramp_t;

    // Aim friction from the grapple assist (1 = none): slower turning next to an edge.
    let mut step = shaped * time.delta_secs() * friction.0;
    if tuning.stick_invert_y {
        step.y = -step.y;
    }

    let (mut yaw, mut pitch, _) = transform.rotation.to_euler(EulerRot::YXZ);
    yaw -= (step.x * yaw_speed).to_radians();
    pitch += (step.y * pitch_speed).to_radians();
    pitch = pitch.clamp(-FRAC_PI_2 + 0.01, FRAC_PI_2 - 0.01);
    transform.rotation = Quat::from_euler(EulerRot::YXZ, yaw, pitch, 0.0);
}

/// The stick went back to center: stop any turn ramp.
fn reset_turn_ramp(look: On<Complete<StickLook>>, mut ramps: Query<&mut TurnRamp>) {
    if let Ok(mut ramp) = ramps.get_mut(look.context) {
        ramp.at_edge_secs = 0.0;
    }
}

/// Learn and apply per-direction range: [+X, -X, +Y, -Y].
/// Returns zero while the raw stick is inside `dead_zone`, and only learns range outside it,
/// so resting drift is never amplified.
fn calibrate(raw: Vec2, dead_zone: f32, range: &mut [f32; 4]) -> Vec2 {
    if raw.length() <= dead_zone {
        return Vec2::ZERO;
    }
    let mut axis = |value: f32, pos: usize, neg: usize| {
        let slot = if value >= 0.0 { pos } else { neg };
        range[slot] = range[slot].max(value.abs().min(1.0));
        (value / range[slot]).clamp(-1.0, 1.0)
    };
    Vec2::new(axis(raw.x, 0, 1), axis(raw.y, 2, 3))
}

/// Radial dead zone and outer threshold, rescaled to 0..1, then a power curve.
/// Also returns whether the stick is at full tilt.
fn shape_stick(raw: Vec2, dead_zone: f32, outer_threshold: f32, curve: f32) -> (Vec2, bool) {
    let magnitude = raw.length();
    if magnitude <= dead_zone {
        return (Vec2::ZERO, false);
    }
    let live_range = (1.0 - dead_zone - outer_threshold).max(f32::EPSILON);
    let t = ((magnitude - dead_zone) / live_range).min(1.0);
    (raw / magnitude * t.powf(curve), t >= 1.0)
}

#[cfg(test)]
mod tests {
    use super::{MIN_STICK_RANGE, calibrate, shape_stick};
    use bevy::math::Vec2;

    #[test]
    fn uneven_stick_is_calibrated_per_direction() {
        let mut range = [MIN_STICK_RANGE; 4];
        // A pad that reaches 0.6 to the right but 0.8 to the left.
        calibrate(Vec2::new(0.6, 0.0), 0.15, &mut range);
        calibrate(Vec2::new(-0.8, 0.0), 0.15, &mut range);
        assert_eq!(calibrate(Vec2::new(0.6, 0.0), 0.15, &mut range), Vec2::X);
        assert_eq!(
            calibrate(Vec2::new(-0.8, 0.0), 0.15, &mut range),
            Vec2::NEG_X
        );
        assert_eq!(
            calibrate(Vec2::new(0.3, 0.0), 0.15, &mut range),
            Vec2::new(0.5, 0.0)
        );
    }

    #[test]
    fn resting_drift_is_not_amplified() {
        let mut range = [MIN_STICK_RANGE; 4];
        // Resting drift a little inside the dead zone. Scaled by the 0.5 starting range it
        // would have read as 0.26 and walked the player backwards and to the right.
        let drift = Vec2::new(0.08, -0.1);
        assert_eq!(calibrate(drift, 0.15, &mut range), Vec2::ZERO);
        assert_eq!(range, [MIN_STICK_RANGE; 4], "drift must not teach range");
    }

    #[test]
    fn stick_shaping() {
        let (out, edge) = shape_stick(Vec2::new(0.1, 0.0), 0.15, 0.02, 2.0);
        assert_eq!((out, edge), (Vec2::ZERO, false), "inside dead zone");
        let (out, edge) = shape_stick(Vec2::new(0.0, 0.99), 0.15, 0.02, 2.0);
        assert!(
            edge && (out.y - 1.0).abs() < 1e-5,
            "outer threshold saturates: {out}"
        );
        let (out, edge) = shape_stick(Vec2::new(0.565, 0.0), 0.15, 0.02, 2.0);
        assert!(
            !edge && (out.x - 0.25).abs() < 0.01,
            "half tilt -> quarter speed: {out}"
        );
    }
}
