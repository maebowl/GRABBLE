//! Every movement value in one resource, edited live in an egui window.
//!
//! `MovementTuning` is the source of truth. When it changes, `sync_to_controllers` copies it into
//! Ahoy's `CharacterController` on the player. Add your own slide/wallrun/grapple values here
//! too, so all game-feel numbers stay in one window.
//!
//! Units follow Ahoy (Source-engine style): speeds in m/s, gravity in m/s^2, and the `*_hz` rates
//! are "how fast you reach wish speed": acceleration per tick = speed * hz * dt.

use avian3d::prelude::LinearVelocity;
use bevy::prelude::*;
use bevy_ahoy::prelude::*;
use bevy_egui::{EguiContexts, EguiPrimaryContextPass, egui};

use crate::player::{MovementState, Player, StateTimer};

pub(super) fn plugin(app: &mut App) {
    app.init_resource::<MovementTuning>()
        .add_systems(
            Update,
            sync_to_controllers.run_if(resource_changed::<MovementTuning>),
        )
        .add_systems(EguiPrimaryContextPass, tuning_window);
}

#[derive(Resource, Clone, Debug, PartialEq, Reflect)]
#[reflect(Resource)]
pub struct MovementTuning {
    /// Max ground speed from input (m/s).
    pub speed: f32,
    /// How quickly you reach `speed` on the ground. Lower = heavier, more inertia.
    pub acceleration_hz: f32,
    /// Ground friction. Lower = you keep sliding after letting go.
    pub friction_hz: f32,
    /// Below this speed, friction acts as if you were moving this fast, so you stop fully.
    pub stop_speed: f32,
    /// Air acceleration. With `air_speed` this sets how much you can steer mid-air.
    pub air_acceleration_hz: f32,
    /// Max speed air input can add in the wish direction (Quake-style air strafing cap).
    pub air_speed: f32,
    /// Hard cap on total speed (m/s).
    pub max_speed: f32,
    /// Gravity (m/s^2, positive = down).
    pub gravity: f32,
    /// Jump apex height (m). Ahoy derives the jump velocity from this and gravity.
    pub jump_height: f32,
    /// Speed multiplier while crouched.
    pub crouch_speed_scale: f32,

    /// Right stick turn speed at full tilt, degrees per second.
    pub stick_yaw_speed: f32,
    pub stick_pitch_speed: f32,
    /// Right stick radial dead zone, 0..1.
    pub stick_dead_zone: f32,
    /// Right stick response curve exponent. 1 = linear, higher = finer aim near center.
    pub stick_curve: f32,
    /// Flip right stick vertical look.
    pub stick_invert_y: bool,
}

impl Default for MovementTuning {
    /// Starts from Ahoy's defaults so nothing changes until you move a slider.
    fn default() -> Self {
        let c = CharacterController::default();
        Self {
            speed: c.speed,
            acceleration_hz: c.acceleration_hz,
            friction_hz: c.friction_hz,
            stop_speed: c.stop_speed,
            air_acceleration_hz: c.air_acceleration_hz,
            air_speed: c.air_speed,
            max_speed: c.max_speed,
            gravity: c.gravity,
            jump_height: c.jump_height,
            crouch_speed_scale: c.crouch_speed_scale,
            stick_yaw_speed: 240.0,
            stick_pitch_speed: 170.0,
            stick_dead_zone: 0.12,
            stick_curve: 2.0,
            stick_invert_y: false,
        }
    }
}

impl MovementTuning {
    /// Copies the Ahoy fields. Stick look values are read directly by `player::look`.
    pub fn apply_to(&self, c: &mut CharacterController) {
        c.speed = self.speed;
        c.acceleration_hz = self.acceleration_hz;
        c.friction_hz = self.friction_hz;
        c.stop_speed = self.stop_speed;
        c.air_acceleration_hz = self.air_acceleration_hz;
        c.air_speed = self.air_speed;
        c.max_speed = self.max_speed;
        c.gravity = self.gravity;
        c.jump_height = self.jump_height;
        c.crouch_speed_scale = self.crouch_speed_scale;
    }
}

fn sync_to_controllers(
    tuning: Res<MovementTuning>,
    mut controllers: Query<&mut CharacterController, With<Player>>,
) {
    for mut controller in &mut controllers {
        tuning.apply_to(&mut controller);
    }
}

fn tuning_window(
    mut contexts: EguiContexts,
    mut tuning: ResMut<MovementTuning>,
    player: Single<(&MovementState, &StateTimer, &LinearVelocity), With<Player>>,
    gamepads: Query<(Entity, Option<&Name>, &Gamepad)>,
) -> Result {
    let (state, timer, velocity) = *player;
    let horizontal_speed = velocity.with_y(0.0).length();

    // Edit a copy and write back only on change, so `resource_changed` fires only on real edits.
    let mut edited = tuning.clone();

    egui::Window::new("Movement tuning")
        .default_pos([10.0, 10.0])
        .show(contexts.ctx_mut()?, |ui| {
            ui.label("Start / Tab / Esc: toggle play. Click the world: play.");
            ui.separator();
            ui.monospace(format!("state:   {state:?} ({:.1}s)", timer.time_in_state));
            ui.monospace(format!("h speed: {horizontal_speed:6.2} m/s"));
            ui.monospace(format!("v speed: {:6.2} m/s", velocity.y));
            ui.separator();

            egui::Grid::new("tuning").num_columns(2).show(ui, |ui| {
                row(ui, "speed", &mut edited.speed, 1.0..=40.0);
                row(ui, "accel (hz)", &mut edited.acceleration_hz, 0.1..=30.0);
                row(ui, "friction (hz)", &mut edited.friction_hz, 0.0..=30.0);
                row(ui, "stop speed", &mut edited.stop_speed, 0.0..=10.0);
                row(
                    ui,
                    "air accel (hz)",
                    &mut edited.air_acceleration_hz,
                    0.0..=100.0,
                );
                row(ui, "air speed", &mut edited.air_speed, 0.0..=20.0);
                row(ui, "max speed", &mut edited.max_speed, 5.0..=200.0);
                row(ui, "gravity", &mut edited.gravity, 0.0..=80.0);
                row(ui, "jump height", &mut edited.jump_height, 0.0..=6.0);
                row(
                    ui,
                    "crouch speed x",
                    &mut edited.crouch_speed_scale,
                    0.05..=1.0,
                );
            });

            ui.separator();
            ui.label("Gamepad look");
            // Raw stick values from Bevy, before any of our shaping. Pushing a stick up
            // should read y = +1. Useful for checking a controller's mapping.
            for (entity, name, pad) in &gamepads {
                let (l, r) = (pad.left_stick(), pad.right_stick());
                ui.monospace(name.map_or_else(|| format!("{entity}"), |n| n.to_string()));
                ui.monospace(format!(
                    "  L {:+.2} {:+.2}   R {:+.2} {:+.2}",
                    l.x, l.y, r.x, r.y
                ));
            }
            egui::Grid::new("stick").num_columns(2).show(ui, |ui| {
                row(
                    ui,
                    "yaw speed (deg/s)",
                    &mut edited.stick_yaw_speed,
                    30.0..=720.0,
                );
                row(
                    ui,
                    "pitch speed (deg/s)",
                    &mut edited.stick_pitch_speed,
                    30.0..=720.0,
                );
                row(ui, "dead zone", &mut edited.stick_dead_zone, 0.0..=0.5);
                row(ui, "response curve", &mut edited.stick_curve, 1.0..=4.0);
                ui.label("invert Y");
                ui.checkbox(&mut edited.stick_invert_y, "");
                ui.end_row();
            });

            ui.separator();
            if ui.button("Reset to Ahoy defaults").clicked() {
                edited = MovementTuning::default();
            }
        });

    if edited != *tuning {
        *tuning = edited;
    }
    Ok(())
}

fn row(ui: &mut egui::Ui, label: &str, value: &mut f32, range: std::ops::RangeInclusive<f32>) {
    ui.label(label);
    ui.add(egui::Slider::new(value, range));
    ui.end_row();
}
