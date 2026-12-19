//! Every movement value in one resource, edited live in an egui window.
//!
//! `MovementTuning` is the source of truth. When it changes, `sync_to_controllers` copies it into
//! Ahoy's `CharacterController` on the player. Add your own grapple values here
//! too, so all game-feel numbers stay in one window.
//!
//! Units follow Ahoy (Source-engine style): speeds in m/s, gravity in m/s^2, and the `*_hz` rates
//! are "how fast you reach wish speed": acceleration per tick = speed * hz * dt.

use avian3d::prelude::LinearVelocity;
use std::time::Duration;

use bevy::prelude::*;
use bevy_ahoy::prelude::*;
use bevy_egui::{EguiContexts, EguiPrimaryContextPass, egui};

use crate::player::{
    MovementState, Player, StateTimer,
    grapple::GrappleTuning,
    look::{MoveStickRange, TurnRamp},
};
use crate::sound::SoundSettings;

pub(super) fn plugin(app: &mut App) {
    app.insert_resource(load_saved_tuning())
        .add_systems(
            Update,
            (
                sync_to_controllers.run_if(resource_changed::<MovementTuning>),
                save_tuning,
            ),
        )
        .add_systems(EguiPrimaryContextPass, tuning_window);
}

/// Source / Titanfall "hammer units" to meters. Their player hull is 72 units tall, which matches
/// our 1.8 m collider at 1 unit = 1 inch. Ahoy's own defaults use the same scale in places
/// (`stop_speed` 2.54 = 100 units, `max_air_wish_speed` 0.76 = 30 units).
pub const UNIT: f32 = 0.0254;

/// Your tweaks, saved next to where you run the game (the repo root with `cargo run`). It's in
/// `.gitignore`, so each person keeps their own. Delete it, or press "Reset to defaults", to go
/// back to the defaults below. Values missing from the file (new settings) use the defaults.
const SAVE_PATH: &str = "tuning.ron";

fn load_saved_tuning() -> MovementTuning {
    let Ok(text) = std::fs::read_to_string(SAVE_PATH) else {
        return MovementTuning::default();
    };
    match ron::from_str(&text) {
        Ok(tuning) => {
            info!("loaded movement tuning from {SAVE_PATH}");
            tuning
        }
        Err(err) => {
            warn!("ignoring {SAVE_PATH}, couldn't read it: {err}");
            MovementTuning::default()
        }
    }
}

/// Writes the tuning file half a second after the last change, so dragging a slider doesn't
/// write every frame.
fn save_tuning(time: Res<Time>, tuning: Res<MovementTuning>, mut due: Local<Option<f32>>) {
    let now = time.elapsed_secs();
    if tuning.is_changed() && !tuning.is_added() {
        *due = Some(now + 0.5);
    }
    if due.is_some_and(|t| now >= t) {
        *due = None;
        match ron::ser::to_string_pretty(&*tuning, default()) {
            Ok(text) => {
                if let Err(err) = std::fs::write(SAVE_PATH, text) {
                    warn!("couldn't save {SAVE_PATH}: {err}");
                }
            }
            Err(err) => warn!("couldn't serialize movement tuning: {err}"),
        }
    }
}

#[derive(Resource, Clone, Debug, PartialEq, Reflect, serde::Serialize, serde::Deserialize)]
#[reflect(Resource)]
#[serde(default)]
pub struct MovementTuning {
    /// Max ground speed from input (m/s).
    pub speed: f32,
    /// How quickly you reach `speed` on the ground. Lower = heavier, more inertia.
    pub acceleration_hz: f32,
    /// Ground friction on a normal surface. Lower = you keep sliding after letting go.
    /// Ahoy multiplies its friction by the surface's Avian `Friction` (default 0.5), so
    /// `player::slide` divides by the default when it writes this, making the value here the
    /// real rate on normal ground (Source `sv_friction` units). Icy surfaces scale it down.
    pub friction_hz: f32,
    /// Below this speed, friction acts as if you were moving this fast, so you stop fully.
    pub stop_speed: f32,
    /// Air acceleration rate. Effective accel = `speed * air_acceleration_hz` (m/s^2).
    pub air_acceleration_hz: f32,
    /// Air control cap: the most air input can add along the stick direction (m/s). This is
    /// Ahoy's `max_air_wish_speed`. Low = committed jumps, high = steer freely mid-air.
    pub max_air_wish_speed: f32,
    /// Hard cap on total speed (m/s).
    pub max_speed: f32,
    /// Gravity (m/s^2, positive = down).
    pub gravity: f32,
    /// Jump apex height (m). Ahoy derives the jump velocity from this and gravity.
    pub jump_height: f32,
    /// Speed multiplier while crouched.
    pub crouch_speed_scale: f32,
    /// Tallest step you walk up without jumping (m).
    pub step_size: f32,
    /// A jump pressed this long before landing still fires on landing (s).
    pub jump_buffer: f32,
    /// You can still jump this long after walking off a ledge (s).
    pub coyote_time: f32,
    /// Camera height above the feet, standing (m).
    pub eye_height: f32,
    /// Camera height above the feet, crouched or sliding (m).
    pub crouch_eye_height: f32,
    /// Fixed ticks (64 per second) of ground movement every landing gets before a buffered jump
    /// fires. More = more friction per hop = weaker bunnyhopping. See `player::jump`.
    pub landing_ticks: u32,
    /// Same, when landing into a slide. 0 = slide-hops keep all their speed.
    pub slide_landing_ticks: u32,

    /// Horizontal speed needed to start a slide (m/s).
    pub slide_start_speed: f32,
    /// A slide ends below this horizontal speed (m/s).
    pub slide_end_speed: f32,
    /// Friction while sliding (same units as `friction_hz`). Low = long slides.
    pub slide_friction_hz: f32,
    /// Steering while sliding (same units as `acceleration_hz`).
    pub slide_steer_hz: f32,
    /// Multiplier on gravity pulling you down slopes while sliding. 0 = slopes don't matter.
    pub slide_slope_gravity: f32,
    /// Slide friction multiplier while heading straight downhill. 0 = no friction downhill, so
    /// slides keep speeding up; 1 = same friction as flat ground (speed tops out).
    pub slide_downhill_friction_scale: f32,
    /// Speed added when a slide starts (m/s), up to `slide_boost_cap`.
    pub slide_boost: f32,
    /// The slide boost never takes you above this speed (m/s).
    pub slide_boost_cap: f32,
    /// Time since you last entered a slide before the boost can happen again (s).
    pub slide_boost_cooldown: f32,
    /// CPMA-style air control strength (Quake units, see `player::air`). Hold the stick forward
    /// in the air and turn the camera to curve your hop without losing speed. 0 = off.
    pub air_control: f32,
    /// How sharply air control fades as you turn further from your velocity (higher = only
    /// gentle turns).
    pub air_control_power: f32,
    /// Speed lost while air-control turning (CPMA's penalty, 0 = none).
    pub air_control_penalty: f32,
    /// Slide-jump (Satisfactory's "boost jump"): jumping while sliding, or within
    /// `slide_jump_window` after a slide ends, multiplies horizontal speed by this...
    pub slide_jump_speed_mult: f32,
    /// ...and jump speed (so height) by this.
    pub slide_jump_height_mult: f32,
    /// Grace period after a slide ends where a jump still counts as a slide-jump (s).
    pub slide_jump_window: f32,
    /// A slide-jump never pushes horizontal speed past this (m/s).
    pub slide_jump_speed_cap: f32,

    /// Wallrun (see `player::wallrun`). Longest a run lasts (s).
    pub wallrun_time_limit: f32,
    /// Holding the stick forward speeds you up along the wall to this (m/s). Faster entries keep
    /// their speed.
    pub wallrun_max_speed: f32,
    /// How fast you reach `wallrun_max_speed` (m/s^2).
    pub wallrun_accel: f32,
    /// Need at least this much speed along the wall to start, and to keep running (m/s).
    pub wallrun_min_speed: f32,
    /// Climb speed when looking straight up (m/s); looking down sinks.
    pub wallrun_max_vertical_speed: f32,
    /// How fast vertical speed changes on the wall (m/s^2).
    pub wallrun_vertical_accel: f32,
    /// Sinking starts at this fraction of the time limit...
    pub wallrun_sink_start: f32,
    /// ...and reaches this downward speed at the time limit (m/s).
    pub wallrun_sink_speed: f32,
    /// Wall jump: speed away from the wall (m/s)...
    pub wallrun_jump_out_speed: f32,
    /// ...upward speed (m/s)...
    pub wallrun_jump_up_speed: f32,
    /// ...and extra speed toward where the left stick points (m/s).
    pub wallrun_jump_input_speed: f32,
    /// Camera tilt while wallrunning (degrees).
    pub wallrun_camera_roll: f32,
    /// Time for the tilt to settle (s).
    pub wallrun_roll_time: f32,
    /// Wall jump turns your view up to this far toward where you jump (degrees, 0 = off, like
    /// Titanfall)...
    pub wallrun_jump_turn_angle: f32,
    /// ...over this long (s).
    pub wallrun_jump_turn_time: f32,

    /// Right stick turn speed at full tilt, degrees per second.
    pub stick_yaw_speed: f32,
    pub stick_pitch_speed: f32,
    /// Extra turn speed (deg/s) that fades in while the stick is held at full tilt.
    pub stick_turn_extra_yaw: f32,
    pub stick_turn_extra_pitch: f32,
    /// How long the extra turn speed takes to fade in (s).
    pub stick_turn_ramp_time: f32,
    /// How long the stick must sit at full tilt before the ramp starts (s).
    pub stick_turn_ramp_delay: f32,
    /// Left stick radial dead zone, 0..1 (after calibration).
    pub move_dead_zone: f32,
    /// Right stick radial dead zone, 0..1.
    pub stick_dead_zone: f32,
    /// Stick reads full tilt this far before the physical edge, 0..1.
    pub stick_outer_threshold: f32,
    /// Right stick response curve exponent. 1 = linear, higher = finer aim near center.
    pub stick_curve: f32,
    /// Flip right stick vertical look.
    pub stick_invert_y: bool,

    /// Sound volumes. Saved in the same file, under `sound: (...)`.
    pub sound: SoundSettings,

    /// Grappling hook (see `player::grapple`). Saved under `grapple: (...)`.
    pub grapple: GrappleTuning,
}

impl Default for MovementTuning {
    /// Momentum-heavy starting point. Sources (TF2 = Titanfall 2 MP pilot, `pilot_mp.set`;
    /// Source = Source SDK `movevars_shared.cpp`):
    fn default() -> Self {
        Self {
            // TF2 sprintspeed 260 u/s. No sprint button yet, so this is always-sprint.
            speed: 260.0 * UNIT,
            // Between Source (10) and heavier. Full speed in ~1/6 s.
            acceleration_hz: 6.0,
            // Source sv_friction 4 (Ahoy default is 12). Coasting to a stop takes ~0.6 s.
            friction_hz: 4.0,
            // Source sv_stopspeed 100 u/s.
            stop_speed: 100.0 * UNIT,
            // TF2 airAcceleration 540 u/s^2, expressed in Ahoy's per-wish-speed form.
            air_acceleration_hz: 540.0 / 260.0,
            // TF2 airSpeed 70 u/s (Source uses 30).
            max_air_wish_speed: 70.0 * UNIT,
            // Source sv_maxvelocity 3500 u/s. Only a safety cap.
            max_speed: 3500.0 * UNIT,
            // Source sv_gravity 800 u/s^2 x TF2 pilot gravityscale 0.8. TF2's own sv_gravity
            // isn't published in the set files, so this assumes the Source default.
            gravity: 800.0 * 0.8 * UNIT,
            // TF2 jumpheight 60 u.
            jump_height: 60.0 * UNIT,
            // TF2 crouch speed 80 / walk speed 173.5.
            crouch_speed_scale: 80.0 / 173.5,
            // TF2 stepheight 18 u.
            step_size: 18.0 * UNIT,
            // Ahoy defaults.
            jump_buffer: 0.15,
            coyote_time: 0.1,
            // TF2 pilot viewheight: 60 u standing, 38 u crouched.
            eye_height: 60.0 * UNIT,
            crouch_eye_height: 38.0 * UNIT,
            // Our own picks (mabel: bhop should be bad unless sliding). ~94 ms of friction per
            // plain landing; slide-hops lose nothing.
            landing_ticks: 6,
            slide_landing_ticks: 0,
            // Slide: our own picks. TF2's pilot files have slidedecel 50 and
            // slidevelocitydecay 0.7, but their units/formula aren't documented, so these are
            // tuned for a ~2 s slide from sprint speed on flat ground instead.
            slide_start_speed: 5.0, // ~75% of sprint: you need to be running
            slide_end_speed: 2.5,
            slide_friction_hz: 0.5, // 6.6 -> 2.5 m/s in ~2 s
            slide_steer_hz: 1.0,
            slide_slope_gravity: 1.0,
            // Apex: downhill slopes counteract slide friction, so speed can build.
            slide_downhill_friction_scale: 0.0,
            // Apex slideboost: +150 u/s on slide start, capped at 400 u/s, 2 s cooldown from
            // the last slide entry.
            slide_boost: 150.0 * UNIT,
            slide_boost_cap: 400.0 * UNIT,
            slide_boost_cooldown: 2.0,
            // Xonotic physicsCPMA.cfg (from the CPM dev docs): sv_aircontrol 150, power 2,
            // penalty 0.
            air_control: 150.0,
            air_control_power: 2.0,
            air_control_penalty: 0.0,
            // Satisfactory's boost jump. Its multipliers and window are Blueprint defaults
            // that aren't published, so these are our picks; the 33 m/s cap is vanilla.
            slide_jump_speed_mult: 1.12,
            slide_jump_height_mult: 1.25,
            slide_jump_window: 0.2,
            slide_jump_speed_cap: 33.0,
            // Wallrun: Titanfall 2 multiplayer pilot (`pilot_mp.set`) unless noted.
            wallrun_time_limit: 1.75,                 // wallrun_timeLimit
            wallrun_max_speed: 420.0 * UNIT,          // wallrunMaxSpeedHorizontal
            wallrun_accel: 1500.0 * UNIT,             // wallrunAccelerateHorizontal
            wallrun_min_speed: 3.0,                   // our pick, ~half sprint
            wallrun_max_vertical_speed: 225.0 * UNIT, // wallrunMaxSpeedVertical
            wallrun_vertical_accel: 360.0 * UNIT,     // wallrunAccelerateVertical
            wallrun_sink_start: 0.5,                  // our pick
            wallrun_sink_speed: 2.0,                  // our pick
            wallrun_jump_out_speed: 205.0 * UNIT,     // wallrunJumpOutwardSpeed
            wallrun_jump_up_speed: 230.0 * UNIT,      // wallrunJumpUpSpeed
            wallrun_jump_input_speed: 80.0 * UNIT,    // wallrunJumpInputDirSpeed
            // Momentum Mod's Titanfall-style wallrun, sv_wallrun_roll. TF2's isn't published.
            wallrun_camera_roll: 14.0,
            wallrun_roll_time: 0.2, // our pick
            // Assisted turn-out (mabel asked; 30-45 degrees suggested). Our picks.
            wallrun_jump_turn_angle: 35.0,
            wallrun_jump_turn_time: 0.25,
            // Stick look: Respawn's custom look control defaults (Apex; the same
            // `gamepad_custom_*` settings exist in Titanfall 2), read from an untouched Apex
            // profile.cfg with `gamepad_custom_enabled "0"`.
            stick_yaw_speed: 160.0,   // gamepad_custom_hip_yaw
            stick_pitch_speed: 120.0, // gamepad_custom_hip_pitch
            // Turn ramp toned down from Respawn's 220 / 0.33 s / 0 s: with a full-range stick it
            // felt like the camera swings (mabel). Gentler boost, later and slower to kick in,
            // so quick flicks never trigger it.
            stick_turn_extra_yaw: 90.0, // Respawn: 220 (gamepad_custom_hip_turn_yaw)
            stick_turn_extra_pitch: 0.0, // gamepad_custom_hip_turn_pitch
            stick_turn_ramp_time: 0.5,  // Respawn: 0.33 (gamepad_custom_hip_turn_time)
            stick_turn_ramp_delay: 0.15, // Respawn: 0 (gamepad_custom_hip_turn_delay)
            // Same inner dead zone as the look stick.
            move_dead_zone: 0.15,
            stick_dead_zone: 0.15,       // gamepad_custom_deadzone_in
            stick_outer_threshold: 0.02, // gamepad_custom_deadzone_out
            // Respawn's curve setting (10) is on its own scale with no published formula, so
            // this exponent is our own pick: half tilt = quarter speed.
            stick_curve: 2.0,
            stick_invert_y: false,
            sound: SoundSettings::default(),
            grapple: GrappleTuning::default(),
        }
    }
}

impl MovementTuning {
    /// Copies the Ahoy fields. Stick look and landing values are read directly by `player`.
    pub fn apply_to(&self, c: &mut CharacterController) {
        c.speed = self.speed;
        c.acceleration_hz = self.acceleration_hz;
        // friction_hz is written every tick by `player::slide`, per state and surface scale.
        c.stop_speed = self.stop_speed;
        c.air_acceleration_hz = self.air_acceleration_hz;
        c.max_air_wish_speed = self.max_air_wish_speed;
        c.max_speed = self.max_speed;
        c.gravity = self.gravity;
        c.jump_height = self.jump_height;
        c.crouch_speed_scale = self.crouch_speed_scale;
        c.step_size = self.step_size;
        c.jump_input_buffer = Duration::from_secs_f32(self.jump_buffer);
        c.coyote_time = Duration::from_secs_f32(self.coyote_time);
        c.standing_view_height = self.eye_height;
        c.crouch_view_height = self.crouch_eye_height;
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
    player: Single<
        (
            &MovementState,
            &StateTimer,
            &LinearVelocity,
            &TurnRamp,
            &MoveStickRange,
        ),
        With<Player>,
    >,
    gamepads: Query<(Entity, Option<&Name>, &Gamepad)>,
) -> Result {
    let (state, timer, velocity, turn_ramp, move_range) = *player;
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
            if ui
                .button("Copy values")
                .on_hover_text(
                    "Copies your current values, to paste in chat and make them the defaults",
                )
                .clicked()
            {
                if let Ok(text) = ron::ser::to_string_pretty(&*tuning, default()) {
                    ui.ctx().copy_text(text);
                }
            }
            if ui.button("Reset to defaults").clicked() {
                edited = MovementTuning::default();
            }
            ui.separator();

            // Scrolls once the window would run off screen; sections collapse.
            egui::ScrollArea::vertical().show(ui, |ui| {
                egui::CollapsingHeader::new("Movement")
                    .default_open(true)
                    .show(ui, |ui| {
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
                            row(
                                ui,
                                "air strafe cap (m/s)",
                                &mut edited.max_air_wish_speed,
                                0.0..=10.0,
                            );
                            row(
                                ui,
                                "air turn strength",
                                &mut edited.air_control,
                                0.0..=600.0,
                            );
                            row(
                                ui,
                                "air turn power",
                                &mut edited.air_control_power,
                                0.5..=8.0,
                            );
                            row(
                                ui,
                                "air turn penalty",
                                &mut edited.air_control_penalty,
                                0.0..=200.0,
                            );
                            row(ui, "max speed", &mut edited.max_speed, 5.0..=200.0);
                            row(ui, "gravity", &mut edited.gravity, 0.0..=80.0);
                            row(ui, "jump height", &mut edited.jump_height, 0.0..=6.0);
                            row(
                                ui,
                                "crouch speed x",
                                &mut edited.crouch_speed_scale,
                                0.05..=1.0,
                            );
                            row(ui, "step size", &mut edited.step_size, 0.0..=1.0);
                            row(ui, "jump buffer (s)", &mut edited.jump_buffer, 0.0..=0.4);
                            row(ui, "coyote time (s)", &mut edited.coyote_time, 0.0..=0.4);
                            row(ui, "eye height", &mut edited.eye_height, 0.5..=2.0);
                            row(
                                ui,
                                "crouch eye height",
                                &mut edited.crouch_eye_height,
                                0.3..=1.5,
                            );
                            ui.label("landing ticks");
                            ui.add(egui::Slider::new(&mut edited.landing_ticks, 0..=16));
                            ui.end_row();
                            ui.label("slide landing ticks");
                            ui.add(egui::Slider::new(&mut edited.slide_landing_ticks, 0..=16));
                            ui.end_row();
                        });
                    });
                egui::CollapsingHeader::new("Slide")
                    .default_open(true)
                    .show(ui, |ui| {
                        egui::Grid::new("slide").num_columns(2).show(ui, |ui| {
                            row(ui, "start speed", &mut edited.slide_start_speed, 0.0..=15.0);
                            row(ui, "end speed", &mut edited.slide_end_speed, 0.0..=10.0);
                            row(
                                ui,
                                "friction (hz)",
                                &mut edited.slide_friction_hz,
                                0.0..=5.0,
                            );
                            row(ui, "steer (hz)", &mut edited.slide_steer_hz, 0.0..=10.0);
                            row(
                                ui,
                                "slope gravity x",
                                &mut edited.slide_slope_gravity,
                                0.0..=3.0,
                            );
                            row(
                                ui,
                                "downhill friction x",
                                &mut edited.slide_downhill_friction_scale,
                                0.0..=1.0,
                            );
                            row(ui, "boost (m/s)", &mut edited.slide_boost, 0.0..=10.0);
                            row(
                                ui,
                                "boost cap (m/s)",
                                &mut edited.slide_boost_cap,
                                0.0..=40.0,
                            );
                            row(
                                ui,
                                "slide-jump speed x",
                                &mut edited.slide_jump_speed_mult,
                                1.0..=2.0,
                            );
                            row(
                                ui,
                                "slide-jump height x",
                                &mut edited.slide_jump_height_mult,
                                1.0..=2.0,
                            );
                            row(
                                ui,
                                "slide-jump window (s)",
                                &mut edited.slide_jump_window,
                                0.0..=1.0,
                            );
                            row(
                                ui,
                                "slide-jump speed cap",
                                &mut edited.slide_jump_speed_cap,
                                5.0..=60.0,
                            );
                            row(
                                ui,
                                "boost cooldown (s)",
                                &mut edited.slide_boost_cooldown,
                                0.0..=5.0,
                            );
                        });
                    });
                egui::CollapsingHeader::new("Wallrun")
                    .default_open(true)
                    .show(ui, |ui| {
                        egui::Grid::new("wallrun").num_columns(2).show(ui, |ui| {
                            row(
                                ui,
                                "time limit (s)",
                                &mut edited.wallrun_time_limit,
                                0.2..=6.0,
                            );
                            row(ui, "max speed", &mut edited.wallrun_max_speed, 1.0..=30.0);
                            row(ui, "accel", &mut edited.wallrun_accel, 0.0..=80.0);
                            row(ui, "min speed", &mut edited.wallrun_min_speed, 0.0..=10.0);
                            row(
                                ui,
                                "climb speed (look up)",
                                &mut edited.wallrun_max_vertical_speed,
                                0.0..=15.0,
                            );
                            row(
                                ui,
                                "vertical accel",
                                &mut edited.wallrun_vertical_accel,
                                0.0..=40.0,
                            );
                            row(
                                ui,
                                "sink start (x time)",
                                &mut edited.wallrun_sink_start,
                                0.0..=1.0,
                            );
                            row(ui, "sink speed", &mut edited.wallrun_sink_speed, 0.0..=10.0);
                            row(
                                ui,
                                "wall-jump out",
                                &mut edited.wallrun_jump_out_speed,
                                0.0..=15.0,
                            );
                            row(
                                ui,
                                "wall-jump up",
                                &mut edited.wallrun_jump_up_speed,
                                0.0..=15.0,
                            );
                            row(
                                ui,
                                "wall-jump stick dir",
                                &mut edited.wallrun_jump_input_speed,
                                0.0..=10.0,
                            );
                            row(
                                ui,
                                "camera tilt (deg)",
                                &mut edited.wallrun_camera_roll,
                                0.0..=30.0,
                            );
                            row(
                                ui,
                                "tilt time (s)",
                                &mut edited.wallrun_roll_time,
                                0.01..=1.0,
                            );
                            row(
                                ui,
                                "wall-jump turn (deg)",
                                &mut edited.wallrun_jump_turn_angle,
                                0.0..=90.0,
                            );
                            row(
                                ui,
                                "wall-jump turn time (s)",
                                &mut edited.wallrun_jump_turn_time,
                                0.0..=1.0,
                            );
                        });
                    });
                egui::CollapsingHeader::new("Grapple")
                    .default_open(true)
                    .show(ui, |ui| {
                        crate::player::grapple::tuning_ui(ui, &mut edited.grapple)
                    });
                egui::CollapsingHeader::new("Gamepad look")
                    .default_open(false)
                    .show(ui, |ui| {
                        // Raw stick values from Bevy, before any of our shaping. Pushing a stick up
                        // should read y = +1. Useful for checking a controller's mapping.
                        for (entity, name, pad) in &gamepads {
                            let (l, r) = (pad.left_stick(), pad.right_stick());
                            ui.monospace(
                                name.map_or_else(|| format!("{entity}"), |n| n.to_string()),
                            );
                            ui.monospace(format!(
                                "  L {:+.2} {:+.2}   R {:+.2} {:+.2}",
                                l.x, l.y, r.x, r.y
                            ));
                        }
                        let l = move_range.0;
                        ui.monospace(format!(
                            "  left stick range learned  (+x -x +y -y): {:.2} {:.2} {:.2} {:.2}",
                            l[0], l[1], l[2], l[3]
                        ));
                        ui.monospace(format!(
                            "  right stick range learned (+x -x +y -y): {:.2} {:.2} {:.2} {:.2}",
                            turn_ramp.range[0],
                            turn_ramp.range[1],
                            turn_ramp.range[2],
                            turn_ramp.range[3]
                        ));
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
                            row(
                                ui,
                                "turn extra yaw",
                                &mut edited.stick_turn_extra_yaw,
                                0.0..=500.0,
                            );
                            row(
                                ui,
                                "turn extra pitch",
                                &mut edited.stick_turn_extra_pitch,
                                0.0..=500.0,
                            );
                            row(
                                ui,
                                "turn ramp time (s)",
                                &mut edited.stick_turn_ramp_time,
                                0.0..=1.0,
                            );
                            row(
                                ui,
                                "turn ramp delay (s)",
                                &mut edited.stick_turn_ramp_delay,
                                0.0..=1.0,
                            );
                            row(ui, "dead zone", &mut edited.stick_dead_zone, 0.0..=0.5);
                            row(ui, "move dead zone", &mut edited.move_dead_zone, 0.0..=0.5);
                            row(
                                ui,
                                "outer threshold",
                                &mut edited.stick_outer_threshold,
                                0.0..=0.3,
                            );
                            row(ui, "response curve", &mut edited.stick_curve, 1.0..=4.0);
                            ui.label("invert Y");
                            ui.checkbox(&mut edited.stick_invert_y, "");
                            ui.end_row();
                        });
                    });
                egui::CollapsingHeader::new("Sound volume")
                    .default_open(false)
                    .show(ui, |ui| {
                        egui::Grid::new("sound").num_columns(2).show(ui, |ui| {
                            row(ui, "master", &mut edited.sound.master, 0.0..=1.5);
                            row(ui, "footsteps", &mut edited.sound.footsteps, 0.0..=2.0);
                            row(ui, "jump", &mut edited.sound.jump, 0.0..=2.0);
                            row(ui, "landing", &mut edited.sound.landing, 0.0..=2.0);
                            row(ui, "slide", &mut edited.sound.slide, 0.0..=2.0);
                            row(ui, "wind", &mut edited.sound.wind, 0.0..=2.0);
                        });
                    });
            });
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

#[cfg(test)]
mod tests {
    use super::MovementTuning;

    #[test]
    fn saved_tuning_round_trips_and_fills_new_fields() {
        let tuning = MovementTuning {
            speed: 7.5,
            ..Default::default()
        };
        let text = ron::ser::to_string_pretty(&tuning, Default::default()).unwrap();
        assert_eq!(ron::from_str::<MovementTuning>(&text).unwrap(), tuning);
        // An older file without newer settings still loads, with defaults for the rest.
        let old: MovementTuning = ron::from_str("(speed: 7.5)").unwrap();
        assert_eq!(old, tuning);
    }
}
