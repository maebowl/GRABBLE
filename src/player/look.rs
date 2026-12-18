//! Gamepad camera look, modelled on Respawn's (Titanfall 2 / Apex) custom look controls.
//!
//! Ahoy's `RotateCamera` adds its value straight to the camera each time it fires. That suits
//! mouse deltas, but a held stick fires every frame, so turn speed would depend on frame rate.
//! This handles the right stick separately, in degrees per second:
//!
//! 0. Range calibration: some pads (mabel's Switch Pro on macOS) never report more than ~0.7 at
//!    full tilt. We track the largest magnitude seen and scale by it, so full tilt reads 1.0.
//! 1. Radial dead zone (inner) and outer threshold: the stick reads 0 until it leaves the dead
//!    zone and full tilt a little before the physical edge.
//! 2. Response curve: `t^curve`, for fine aim near the center.
//! 3. Base yaw/pitch speed at full tilt.
//! 4. Turn ramp: once the stick is held at full tilt for `turn_ramp_delay`, extra yaw/pitch
//!    speed fades in over `turn_ramp_time`. Small aim stays precise, but a held flick spins
//!    you around fast. Releasing the edge resets it.

use std::f32::consts::FRAC_PI_2;

use bevy::prelude::*;
use bevy_ahoy::prelude::*;
use bevy_enhanced_input::prelude::*;

use crate::tuning::MovementTuning;

pub(super) fn plugin(app: &mut App) {
    app.add_observer(apply_stick_look)
        .add_observer(reset_turn_ramp);
}

/// Raw right stick, -1..1 per axis. Shaping happens in [`apply_stick_look`].
#[derive(Debug, InputAction)]
#[action_output(Vec2)]
pub struct StickLook;

/// How long the right stick has been held at full tilt, and the stick's learned range.
/// Lives on the player.
#[derive(Component, Debug)]
pub struct TurnRamp {
    at_edge_secs: f32,
    /// Largest raw stick magnitude seen so far. Starts low so a short-range pad reaches full
    /// tilt right away; grows the first time a pad goes further.
    pub max_seen: f32,
}

impl Default for TurnRamp {
    fn default() -> Self {
        Self {
            at_edge_secs: 0.0,
            max_seen: MIN_STICK_RANGE,
        }
    }
}

/// Lowest range we'll calibrate to, so a gentle first push isn't treated as full tilt forever.
const MIN_STICK_RANGE: f32 = 0.5;

fn apply_stick_look(
    look: On<Fire<StickLook>>,
    time: Res<Time>,
    tuning: Res<MovementTuning>,
    mut players: Query<(&CharacterControllerCamera, &mut TurnRamp)>,
    mut transforms: Query<&mut Transform>,
) {
    let Ok((camera, mut ramp)) = players.get_mut(look.context) else {
        return;
    };
    let Ok(mut transform) = transforms.get_mut(camera.get()) else {
        return;
    };

    // Calibrate: scale by the biggest magnitude this stick has reported.
    let raw_len = look.value.length();
    ramp.max_seen = ramp.max_seen.max(raw_len.min(1.0));
    let calibrated = look.value / ramp.max_seen;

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

    let mut step = shaped * time.delta_secs();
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
    use super::shape_stick;
    use bevy::math::Vec2;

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
