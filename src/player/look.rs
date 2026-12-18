//! Gamepad camera look.
//!
//! Ahoy's `RotateCamera` adds its value straight to the camera each time it fires. That suits
//! mouse deltas, but a held stick fires every frame, so turn speed would depend on frame rate.
//! This handles the right stick separately: degrees per second, scaled by frame time, with a
//! radial dead zone and a response curve for fine aim near the center.

use std::f32::consts::FRAC_PI_2;

use bevy::prelude::*;
use bevy_ahoy::prelude::*;
use bevy_enhanced_input::prelude::*;

use crate::tuning::MovementTuning;

pub(super) fn plugin(app: &mut App) {
    app.add_observer(apply_stick_look);
}

/// Raw right stick, -1..1 per axis. Shaping happens in [`apply_stick_look`].
#[derive(Debug, InputAction)]
#[action_output(Vec2)]
pub struct StickLook;

fn apply_stick_look(
    look: On<Fire<StickLook>>,
    time: Res<Time>,
    tuning: Res<MovementTuning>,
    cameras: Query<&CharacterControllerCamera>,
    mut transforms: Query<&mut Transform>,
) {
    let Ok(camera) = cameras.get(look.context) else {
        return;
    };
    let Ok(mut transform) = transforms.get_mut(camera.get()) else {
        return;
    };

    let shaped = shape_stick(look.value, tuning.stick_dead_zone, tuning.stick_curve);
    let mut step = shaped * time.delta_secs();
    if tuning.stick_invert_y {
        step.y = -step.y;
    }

    let (mut yaw, mut pitch, _) = transform.rotation.to_euler(EulerRot::YXZ);
    yaw -= (step.x * tuning.stick_yaw_speed).to_radians();
    pitch += (step.y * tuning.stick_pitch_speed).to_radians();
    pitch = pitch.clamp(-FRAC_PI_2 + 0.01, FRAC_PI_2 - 0.01);
    transform.rotation = Quat::from_euler(EulerRot::YXZ, yaw, pitch, 0.0);
}

/// Radial dead zone, rescaled so output still starts at 0 just past it, then a power curve.
fn shape_stick(raw: Vec2, dead_zone: f32, curve: f32) -> Vec2 {
    let magnitude = raw.length();
    if magnitude <= dead_zone {
        return Vec2::ZERO;
    }
    let t = ((magnitude - dead_zone) / (1.0 - dead_zone).max(f32::EPSILON)).min(1.0);
    raw / magnitude * t.powf(curve)
}
