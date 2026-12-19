//! Grappling hook: pull, swing, or anything in between.
//!
//! # How it plays (controller first)
//!
//! - **Fire (ZL on Switch Pro, LT on Xbox; right mouse or Q on keyboard):** hold to shoot the
//!   hook where the crosshair points. It flies for a moment, bites, and you're on the rope while
//!   you hold. Let go to release and keep all your momentum. Holding it with nothing in range
//!   waits and fires the moment something is.
//! - **Crosshair:** a dot in the middle of the screen. Cyan = a grappleable surface is in range,
//!   red = in range but tagged `NoGrapple`, grey = nothing in range. A ring = the aim assist
//!   will throw to that point instead of the crosshair.
//! - **Aim assist (controller first):** if the crosshair isn't on something grappleable, the
//!   hook goes to the closest grappleable point within `aim_assist_angle` of it, and stick look
//!   slows to `aim_friction` while that's happening, so settling onto a ledge edge is easy.
//!   These are Halo's / Insomniac's "magnetism" and "friction" (GDC 2013, Nick Weihs,
//!   "Techniques for Building Aim Assist in Console Shooters"; halopedia.org/Aim_assist),
//!   applied to grapple points. Titanfall 2 turns weapon aim assist off for its grapple
//!   (`aimassist_disable_hipfire 1` in `mp_ability_grapple.txt`), but it has no edge help either.
//! - **Jump (B) while on the rope:** let go with a jump kick, Titanfall's "jump as you
//!   release" slingshot. **Slide (ZR) or crouch (R3):** let go, so you can drop straight into a
//!   slide and slide-jump out of it with the rope's speed.
//! - **D-pad up (or G):** cycle the Swing / Hybrid / Pull presets, to feel each one quickly.
//!   The Grapple section of the tuning window has every value.
//!
//! # Pull vs. swing: one model, tunable
//!
//! Every tick on the rope, after Ahoy has moved the player (`PlayerSystems::PostMove`):
//! 1. **Pull:** accelerate toward the anchor by `pull_strength * pull_accel`, until you're
//!    reeling in at `pull_max_speed`. `pull_aim_falloff` scales that down when you look away
//!    from the anchor, so aiming past it turns a pull into a swing (Apex's Pathfinder).
//! 2. **Rope:** the rope can't stretch. Speed moving away from the anchor while the rope is taut
//!    is removed, and `swing_redirect` of it is put back along the swing, so a rope that catches
//!    a fall turns it into swing speed instead of eating it. The rope takes up slack as you get
//!    closer, so it only ever gets shorter (Pathfinder).
//! 3. **Gravity** is scaled to between `gravity_min` (rope horizontal) and `gravity_max`
//!    (hanging straight below the anchor), as Titanfall 2 does.
//! 4. **Air steering** along the stick, Titanfall 2's grapple air control.
//!
//! `pull_strength` 0 is a pure pendulum (Spider-Man, Karlson), 1 with low gravity is a straight
//! reel-in (Ultrakill's Whiplash), and the default sits between, like Titanfall 2.
//!
//! # Values and sources
//!
//! Titanfall 2's grapple settings are in its game files: `weapons/mp_ability_grapple.txt`
//! (`grapple_maxLength 1100`) and `players/mp/pilot_base.set` (`grapple_gravityFracMin 0.25`,
//! `grapple_gravityFracMax 0.7`, `grapple_airAccel 650`, `grapple_airSpeedMax 420`,
//! `grapple_impactVerticalBoost 300` / `MaxSpeed 300`, `grapple_detachLengthMax 50`,
//! `grapple_detachVerticalBoost 200` / `MaxSpeed 200`, `grapple_detachSpeedLoss 300`,
//! `grapple_detachLowSpeedThreshold 250`, `grapple_detachLowSpeedTime 1.5`,
//! `grapple_detachLowSpeedGroundTime 0.7`), with `pilot_mp.set` overriding
//! `grapple_detachSpeedLossMin` to 460. Units are inches (1 u = 1 inch). Read from the
//! unpacked files at github.com/Syampuuh/Titanfall2-orig. The engine code that applies them
//! isn't public, so how each is applied here is our reading of its name. Titanfall's pull
//! speed and hook flight speed aren't in the files, so those are our own picks.
//!
//! Behaviour from the games' wikis: the rope drops when it loses line of sight (Titanfall
//! wiki), aiming to the side swings instead of pulling and crouch cancels (Apex wiki,
//! Pathfinder). The rope constraint redirects speed rather than using a spring, after
//! coolasjake.github.io/projects/grappling-hooks.html, which found springs bouncy and bad at
//! keeping momentum.
//!
//! # Surfaces
//!
//! Every surface is grappleable unless its collider has [`NoGrapple`] (see
//! `docs/map-authoring.md`).
//!
//! # State machine
//!
//! The hook flying out doesn't change the movement state, so you keep running, sliding or
//! wallrunning until it bites. Then the state is `Grapple` until you let go, which goes to
//! `Air` (Ground/Slide/Wallrun pick up from there as usual). Velocity is only ever added to or
//! redirected, never reset, so speed carries both ways.

use avian3d::prelude::*;
use bevy::{
    audio::{AudioSink, AudioSinkPlayback, Volume},
    prelude::*,
    transform::TransformSystems,
};
use bevy_ahoy::{
    CharacterControllerDerivedProps, CharacterLook, input::AccumulatedInput, prelude::*,
};
use bevy_egui::{EguiContexts, EguiPrimaryContextPass, egui};
use bevy_enhanced_input::prelude::{Complete, Fire, InputAction};

use super::{MovementState, Player, PlayerSystems, StateTimer, slide::SlideState};
use crate::{
    map::NoGrapple,
    tuning::{MovementTuning, UNIT},
};

pub(super) fn plugin(app: &mut App) {
    app.add_observer(add_grapple_state)
        .add_observer(press_grapple)
        .add_observer(release_grapple)
        .init_resource::<GrappleAim>()
        .init_resource::<AimFriction>()
        .init_resource::<PresetToast>()
        .add_systems(Startup, (spawn_rope_visuals, load_sounds))
        .add_systems(
            FixedPostUpdate,
            (
                grapple_pre_move.in_set(PlayerSystems::PreMove),
                grapple_post_move.in_set(PlayerSystems::PostMove),
            ),
        )
        .add_systems(Update, (update_aim, cycle_preset, update_reel_sound))
        .add_systems(
            PostUpdate,
            draw_rope.after(TransformSystems::Propagate),
        )
        .add_systems(EguiPrimaryContextPass, draw_crosshair);
}

/// Hold to fire the hook and stay on the rope.
#[derive(Debug, InputAction)]
#[action_output(bool)]
pub struct GrappleButton;

// ---------------------------------------------------------------------------------------------
// Tuning
// ---------------------------------------------------------------------------------------------

/// Grapple values, shown in the tuning window and saved in `tuning.ron` under `grapple: (...)`.
#[derive(Clone, Debug, PartialEq, Reflect, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct GrappleTuning {
    /// Longest rope (m). TF2 `grapple_maxLength` 1100 u.
    pub range: f32,
    /// How fast the hook flies out (m/s). 0 = instant.
    pub hook_speed: f32,
    /// Aim assist cone (degrees from the crosshair). If the crosshair itself isn't on something
    /// grappleable, the hook goes to the grappleable point closest to the crosshair within this
    /// angle (Halo/Insomniac "magnetism", for the hook instead of bullets). 0 = off.
    pub aim_assist_angle: f32,
    /// Controller look speed while the assist is snapping to a point off the crosshair, i.e.
    /// you're right next to an edge or the end of range (Halo/Insomniac "friction"). 1 = off.
    pub aim_friction: f32,
    /// Seconds after letting go before you can fire again.
    pub cooldown: f32,

    /// The pull/swing blend. 0 = pure swing (pendulum), 1 = full pull.
    pub pull_strength: f32,
    /// Acceleration toward the anchor at full pull strength (m/s^2).
    pub pull_accel: f32,
    /// Pull stops adding speed once you're reeling in this fast (m/s). Faster is kept.
    pub pull_max_speed: f32,
    /// 0 = pull the same wherever you look. 1 = pull only as much as you look at the anchor, so
    /// aiming past it swings instead (Apex).
    pub pull_aim_falloff: f32,
    /// When the taut rope stops you moving away from the anchor, this much of that speed is put
    /// back along the swing. 0 = lost (a plain rope), 1 = all kept.
    pub swing_redirect: f32,
    /// Gravity scale with the rope horizontal (TF2 `grapple_gravityFracMin` 0.25)...
    pub gravity_min: f32,
    /// ...and hanging straight below the anchor (TF2 `grapple_gravityFracMax` 0.7).
    pub gravity_max: f32,
    /// Steering on the rope from the stick (m/s^2). TF2 `grapple_airAccel` 650 u/s^2.
    pub air_accel: f32,
    /// Steering adds speed along the stick up to this (m/s). TF2 `grapple_airSpeedMax` 420 u/s.
    pub air_max_speed: f32,

    /// Upward kick when the hook bites, to get you off the ground (m/s). TF2
    /// `grapple_impactVerticalBoost` 300 u/s...
    pub impact_up_boost: f32,
    /// ...that never takes upward speed past this (m/s). TF2 `grapple_impactVerticalMaxSpeed`.
    pub impact_up_max: f32,
    /// Jumping off the rope sets upward speed to at least this (m/s). Our pick: a normal jump.
    pub release_jump_speed: f32,

    /// Reaching the anchor: let go automatically this close to it (m). TF2
    /// `grapple_detachLengthMax` 50 u.
    pub arrive_distance: f32,
    /// ...with an upward pop (m/s), TF2 `grapple_detachVerticalBoost` 200 u/s...
    pub arrive_up_boost: f32,
    /// ...up to this upward speed (m/s), TF2 `grapple_detachVerticalMaxSpeed` 200 u/s...
    pub arrive_up_max: f32,
    /// ...and losing this much speed (m/s), TF2 `grapple_detachSpeedLoss` 300 u/s...
    pub arrive_speed_loss: f32,
    /// ...but never dropping below this (m/s). TF2 `grapple_detachSpeedLossMin` 460 u/s.
    pub arrive_speed_loss_min: f32,
    /// Below this speed for too long, the rope lets go (m/s). TF2 250 u/s.
    pub low_speed: f32,
    /// How long you can be that slow in the air (s), TF2 `grapple_detachLowSpeedTime`...
    pub low_speed_time: f32,
    /// ...and on the ground (s), TF2 `grapple_detachLowSpeedGroundTime`.
    pub low_speed_ground_time: f32,

    /// Volume of the hook sounds, times the master volume.
    pub volume: f32,
}

/// The three starting points the D-pad cycles through. Each sets only the pull/swing values;
/// range, steering, release and sounds stay as you tuned them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GrapplePreset {
    /// Pure pendulum, full gravity, speed kept when the rope catches. Spider-Man, Karlson.
    Swing,
    /// Titanfall 2: strong pull, gravity 0.25-0.7, aiming past the anchor swings (Apex).
    Hybrid,
    /// Straight reel-in that ignores gravity and aim. Ultrakill's Whiplash.
    Pull,
}

impl GrapplePreset {
    const ALL: [Self; 3] = [Self::Swing, Self::Hybrid, Self::Pull];

    pub fn label(self) -> &'static str {
        match self {
            Self::Swing => "Swing",
            Self::Hybrid => "Hybrid (Titanfall)",
            Self::Pull => "Pull",
        }
    }

    fn next(self) -> Self {
        let i = Self::ALL.iter().position(|p| *p == self).unwrap_or(0);
        Self::ALL[(i + 1) % Self::ALL.len()]
    }
}

impl GrappleTuning {
    pub fn apply_preset(&mut self, preset: GrapplePreset) {
        let tf2 = Self::default();
        match preset {
            GrapplePreset::Swing => {
                self.pull_strength = 0.0;
                self.pull_aim_falloff = 0.0;
                self.swing_redirect = 1.0;
                self.gravity_min = 1.0;
                self.gravity_max = 1.0;
                self.impact_up_boost = 0.0;
            }
            GrapplePreset::Hybrid => {
                self.pull_strength = tf2.pull_strength;
                self.pull_accel = tf2.pull_accel;
                self.pull_max_speed = tf2.pull_max_speed;
                self.pull_aim_falloff = tf2.pull_aim_falloff;
                self.swing_redirect = tf2.swing_redirect;
                self.gravity_min = tf2.gravity_min;
                self.gravity_max = tf2.gravity_max;
                self.impact_up_boost = tf2.impact_up_boost;
            }
            GrapplePreset::Pull => {
                self.pull_strength = 1.0;
                self.pull_accel = 60.0;
                self.pull_max_speed = 25.0;
                self.pull_aim_falloff = 0.0;
                self.swing_redirect = 0.0;
                self.gravity_min = 0.0;
                self.gravity_max = 0.0;
                self.impact_up_boost = tf2.impact_up_boost;
            }
        }
    }

    /// Which preset the current values match, if any.
    pub fn matching_preset(&self) -> Option<GrapplePreset> {
        GrapplePreset::ALL.into_iter().find(|p| {
            let mut t = self.clone();
            t.apply_preset(*p);
            t == *self
        })
    }
}

impl Default for GrappleTuning {
    /// Hybrid, Titanfall 2 values where they exist (see the module docs).
    fn default() -> Self {
        Self {
            range: 1100.0 * UNIT,       // grapple_maxLength (27.9 m)
            hook_speed: 120.0,          // our pick (~0.2 s to full range)
            aim_assist_angle: 4.0,      // our pick
            aim_friction: 0.55,         // our pick
            cooldown: 0.25,             // our pick; TF2 uses charges instead
            pull_strength: 1.0,         // our pick
            pull_accel: 30.0,           // our pick; TF2's pull isn't in its files
            pull_max_speed: 18.0,       // our pick
            pull_aim_falloff: 0.5,      // our pick, after Apex's aim-to-swing
            swing_redirect: 0.5,        // our pick
            gravity_min: 0.25,          // grapple_gravityFracMin
            gravity_max: 0.7,           // grapple_gravityFracMax
            air_accel: 650.0 * UNIT,    // grapple_airAccel
            air_max_speed: 420.0 * UNIT, // grapple_airSpeedMax
            impact_up_boost: 300.0 * UNIT, // grapple_impactVerticalBoost
            impact_up_max: 300.0 * UNIT,   // grapple_impactVerticalMaxSpeed
            release_jump_speed: 7.0,       // our pick, = a normal jump
            arrive_distance: 50.0 * UNIT,  // grapple_detachLengthMax
            arrive_up_boost: 200.0 * UNIT, // grapple_detachVerticalBoost
            arrive_up_max: 200.0 * UNIT,   // grapple_detachVerticalMaxSpeed
            arrive_speed_loss: 300.0 * UNIT, // grapple_detachSpeedLoss
            arrive_speed_loss_min: 460.0 * UNIT, // grapple_detachSpeedLossMin (pilot_mp)
            low_speed: 250.0 * UNIT,       // grapple_detachLowSpeedThreshold
            low_speed_time: 1.5,           // grapple_detachLowSpeedTime
            low_speed_ground_time: 0.7,    // grapple_detachLowSpeedGroundTime
            volume: 0.8,
        }
    }
}

/// The Grapple section of the tuning window.
pub fn tuning_ui(ui: &mut egui::Ui, t: &mut GrappleTuning) {
    ui.horizontal(|ui| {
        ui.label("preset:");
        let current = t.matching_preset();
        for preset in GrapplePreset::ALL {
            if ui
                .add(egui::Button::new(preset.label()).selected(current == Some(preset)))
                .clicked()
            {
                t.apply_preset(preset);
            }
        }
    });
    ui.label("D-pad up / G cycles presets in game.");
    egui::Grid::new("grapple").num_columns(2).show(ui, |ui| {
        let mut row = |label: &str, value: &mut f32, range: std::ops::RangeInclusive<f32>| {
            ui.label(label);
            ui.add(egui::Slider::new(value, range));
            ui.end_row();
        };
        row("pull <-> swing (pull strength)", &mut t.pull_strength, 0.0..=1.0);
        row("pull accel", &mut t.pull_accel, 0.0..=150.0);
        row("pull max speed", &mut t.pull_max_speed, 0.0..=60.0);
        row("look away = swing", &mut t.pull_aim_falloff, 0.0..=1.0);
        row("swing keeps speed", &mut t.swing_redirect, 0.0..=1.0);
        row("gravity x (rope flat)", &mut t.gravity_min, 0.0..=1.5);
        row("gravity x (hanging)", &mut t.gravity_max, 0.0..=1.5);
        row("steer accel", &mut t.air_accel, 0.0..=60.0);
        row("steer max speed", &mut t.air_max_speed, 0.0..=30.0);
        row("range (m)", &mut t.range, 5.0..=80.0);
        row("hook speed (0 = instant)", &mut t.hook_speed, 0.0..=400.0);
        row("aim assist cone (deg)", &mut t.aim_assist_angle, 0.0..=15.0);
        row("aim slowdown near edges", &mut t.aim_friction, 0.1..=1.0);
        row("cooldown (s)", &mut t.cooldown, 0.0..=3.0);
        row("bite up kick", &mut t.impact_up_boost, 0.0..=20.0);
        row("bite up kick max", &mut t.impact_up_max, 0.0..=20.0);
        row("jump-off up speed", &mut t.release_jump_speed, 0.0..=20.0);
        row("arrive distance", &mut t.arrive_distance, 0.0..=4.0);
        row("arrive up pop", &mut t.arrive_up_boost, 0.0..=15.0);
        row("arrive up pop max", &mut t.arrive_up_max, 0.0..=15.0);
        row("arrive speed loss", &mut t.arrive_speed_loss, 0.0..=30.0);
        row("arrive loss floor", &mut t.arrive_speed_loss_min, 0.0..=40.0);
        row("too slow (m/s)", &mut t.low_speed, 0.0..=15.0);
        row("too slow time, air", &mut t.low_speed_time, 0.0..=5.0);
        row("too slow time, ground", &mut t.low_speed_ground_time, 0.0..=5.0);
        row("volume", &mut t.volume, 0.0..=2.0);
    });
}

// ---------------------------------------------------------------------------------------------
// State
// ---------------------------------------------------------------------------------------------

/// Per-player hook bookkeeping. Added to the player automatically.
#[derive(Component, Debug, Default)]
pub struct GrappleState {
    pub hook: Hook,
    /// Button held right now (from input observers).
    button_held: bool,
    /// Button held last fixed tick, to find presses.
    button_was_held: bool,
    /// Pressed and still held but not fired yet (nothing in range, or cooling down): fires as
    /// soon as it can.
    wants_fire: bool,
    /// Slide/crouch held last tick, so a press (not a hold) lets go.
    drop_was_held: bool,
    /// Seconds since the rope last let go.
    since_release: f32,
    /// Seconds spent below `low_speed`.
    slow_time: f32,
    /// Ahoy's `unground_speed` before the grapple lowered it.
    saved_unground_speed: Option<f32>,
}

#[derive(Debug, Default, Clone, Copy, PartialEq)]
pub enum Hook {
    #[default]
    Idle,
    /// Flying out toward `target`; bites after `travel` seconds.
    Flying {
        target: Vec3,
        from: Vec3,
        elapsed: f32,
        travel: f32,
    },
    /// On the rope. The rope is at most `length` long.
    Attached { anchor: Vec3, length: f32 },
}

impl Hook {
    /// Where the hook head is now, for drawing.
    fn head(&self) -> Option<Vec3> {
        match *self {
            Hook::Idle => None,
            Hook::Flying {
                target,
                from,
                elapsed,
                travel,
            } => Some(from.lerp(target, (elapsed / travel.max(f32::EPSILON)).min(1.0))),
            Hook::Attached { anchor, .. } => Some(anchor),
        }
    }
}

fn add_grapple_state(add: On<Add, Player>, mut commands: Commands) {
    commands.entity(add.entity).insert(GrappleState {
        since_release: f32::INFINITY,
        ..default()
    });
}

fn press_grapple(event: On<Fire<GrappleButton>>, mut states: Query<&mut GrappleState>) {
    if let Ok(mut state) = states.get_mut(event.context) {
        state.button_held = true;
    }
}

fn release_grapple(event: On<Complete<GrappleButton>>, mut states: Query<&mut GrappleState>) {
    if let Ok(mut state) = states.get_mut(event.context) {
        state.button_held = false;
    }
}

/// While on the rope, any upward speed above this ungrounds you, so the rope can lift you off
/// the floor. Ahoy's default (10 m/s) would pin you to the ground.
const ROPE_UNGROUND_SPEED: f32 = 0.5;
/// How fast a stretched rope pulls back to its length (1/s), and the most it adds (m/s).
/// Fixes the drift from Ahoy moving us before the rope acts.
const ROPE_CORRECTION_HZ: f32 = 8.0;
const ROPE_CORRECTION_MAX: f32 = 10.0;
/// A rope blocked closer than this to the anchor still counts as seeing it (m).
const LINE_OF_SIGHT_SLACK: f32 = 0.3;

// ---------------------------------------------------------------------------------------------
// Fixed-tick systems
// ---------------------------------------------------------------------------------------------

type PreMoveQuery<'a> = (
    &'a mut MovementState,
    &'a mut StateTimer,
    &'a mut GrappleState,
    &'a mut LinearVelocity,
    &'a mut AccumulatedInput,
    &'a mut CharacterController,
    &'a CharacterControllerCamera,
    &'a SlideState,
    &'a Position,
);

/// Before Ahoy: fire, fly, bite, and let go on button release, jump or slide.
fn grapple_pre_move(
    mut commands: Commands,
    time: Res<Time>,
    tuning: Res<MovementTuning>,
    sounds: Option<Res<GrappleSounds>>,
    spatial: SpatialQuery,
    blocked: Query<(), With<NoGrapple>>,
    cameras: Query<&Transform>,
    mut players: Query<PreMoveQuery, With<Player>>,
) {
    let t = &tuning.grapple;
    let dt = time.delta_secs();
    let volume = t.volume * tuning.sound.master;
    let mut play = |handle: Option<Handle<AudioSource>>| {
        if let Some(handle) = handle
            && volume > 0.001
        {
            commands.spawn((
                AudioPlayer(handle),
                PlaybackSettings::DESPAWN.with_volume(Volume::Linear(volume)),
            ));
        }
    };

    for (
        mut state,
        mut timer,
        mut grapple,
        mut velocity,
        mut input,
        mut controller,
        camera,
        slide,
        position,
    ) in &mut players
    {
        let pressed = grapple.button_held && !grapple.button_was_held;
        grapple.button_was_held = grapple.button_held;
        let drop_held = input.crouched || slide.button_held;
        let drop_pressed = drop_held && !grapple.drop_was_held;
        grapple.drop_was_held = drop_held;
        if !matches!(grapple.hook, Hook::Attached { .. }) {
            grapple.since_release += dt;
        }

        // Fire. A press is remembered while the button stays held, so holding it while out of
        // range (or during the cooldown) fires the moment a target is there. Only a new press
        // fires again after letting go of the rope another way (jump, slide, arriving).
        if pressed {
            grapple.wants_fire = true;
        }
        if !grapple.button_held {
            grapple.wants_fire = false;
        }
        if grapple.wants_fire
            && grapple.hook == Hook::Idle
            && grapple.since_release >= t.cooldown
            && let Ok(camera) = cameras.get(camera.get())
        {
            match aim(&spatial, &blocked, &controller, camera, t).0 {
                AimResult::Grappleable(target) => {
                    grapple.wants_fire = false;
                    let from = hand_position(camera);
                    let travel = if t.hook_speed > 0.0 {
                        from.distance(target) / t.hook_speed
                    } else {
                        0.0
                    };
                    grapple.hook = Hook::Flying {
                        target,
                        from,
                        elapsed: 0.0,
                        travel,
                    };
                    play(sounds.as_ref().map(|s| s.fire.clone()));
                }
                // Nothing to catch: no shot. (A miss animation can go here later.)
                AimResult::Blocked(_) | AimResult::None => {}
            }
        }

        // Fly out, cancelled by letting go.
        let held = grapple.button_held;
        let mut bite = None;
        if let Hook::Flying {
            target,
            elapsed,
            travel,
            ..
        } = &mut grapple.hook
        {
            *elapsed += dt;
            if *elapsed >= *travel {
                bite = Some(*target);
            }
        }
        if matches!(grapple.hook, Hook::Flying { .. }) && !held {
            grapple.hook = Hook::Idle;
        } else if let Some(target) = bite {
            // Bite. The rope starts as long as the distance right now.
            grapple.hook = Hook::Attached {
                anchor: target,
                length: position.0.distance(target),
            };
            grapple.slow_time = 0.0;
            // TF2 impact kick: up to `impact_up_max`, never slowing a faster rise.
            if velocity.y < t.impact_up_max {
                velocity.y = (velocity.y + t.impact_up_boost).min(t.impact_up_max);
            }
            timer.transition(&mut state, MovementState::Grapple);
            play(sounds.as_ref().map(|s| s.attach.clone()));
        }

        // On the rope: let go on release, jump, or slide/crouch.
        if let Hook::Attached { .. } = grapple.hook {
            if *state != MovementState::Grapple {
                // Something else took over the state (shouldn't happen); drop the rope.
                release(&mut grapple, &mut controller);
            } else if !grapple.button_held || drop_pressed {
                release(&mut grapple, &mut controller);
                timer.transition(&mut state, MovementState::Air);
            } else if input
                .jumped
                .as_ref()
                .is_some_and(|press| press.elapsed_secs() <= timer.time_in_state + dt)
            {
                // Jump off: only presses made while on the rope, like the wall jump.
                input.jumped = None;
                velocity.y = velocity.y.max(t.release_jump_speed);
                release(&mut grapple, &mut controller);
                timer.transition(&mut state, MovementState::Air);
            } else {
                // Let the rope lift us off the floor (see ROPE_UNGROUND_SPEED).
                if grapple.saved_unground_speed.is_none() {
                    grapple.saved_unground_speed = Some(controller.unground_speed);
                }
                if controller.unground_speed != ROPE_UNGROUND_SPEED {
                    controller.unground_speed = ROPE_UNGROUND_SPEED;
                }
            }
        }
    }
}

fn release(grapple: &mut GrappleState, controller: &mut CharacterController) {
    grapple.hook = Hook::Idle;
    grapple.since_release = 0.0;
    grapple.slow_time = 0.0;
    if let Some(speed) = grapple.saved_unground_speed.take() {
        controller.unground_speed = speed;
    }
}

type PostMoveQuery<'a> = (
    &'a mut MovementState,
    &'a mut StateTimer,
    &'a mut GrappleState,
    &'a mut LinearVelocity,
    &'a mut CharacterController,
    &'a AccumulatedInput,
    &'a CharacterControllerState,
    &'a CharacterControllerDerivedProps,
    Option<&'a CharacterLook>,
    &'a Position,
);

/// After Ahoy moved us: pull, rope, gravity, steering, and the automatic let-go rules.
fn grapple_post_move(
    time: Res<Time>,
    tuning: Res<MovementTuning>,
    spatial: SpatialQuery,
    mut players: Query<PostMoveQuery, With<Player>>,
) {
    let t = &tuning.grapple;
    let dt = time.delta_secs();
    for (
        mut state,
        mut timer,
        mut grapple,
        mut velocity,
        mut controller,
        input,
        kcc,
        derived,
        look,
        position,
    ) in &mut players
    {
        let Hook::Attached { anchor, length } = grapple.hook else {
            continue;
        };
        if *state != MovementState::Grapple {
            continue;
        }
        let grounded = kcc.grounded.is_some();
        let pos = position.0;
        let to_player = pos - anchor;
        let dist = to_player.length();
        let Some(out) = to_player.try_normalize() else {
            continue;
        };

        // Arrived: let go with TF2's detach pop and speed loss.
        if distance_to_body(pos, anchor, kcc, derived) <= t.arrive_distance {
            let speed = velocity.length();
            if speed > t.arrive_speed_loss_min {
                let target = (speed - t.arrive_speed_loss).max(t.arrive_speed_loss_min);
                velocity.0 *= target / speed;
            }
            if velocity.y < t.arrive_up_max {
                velocity.y = (velocity.y + t.arrive_up_boost).min(t.arrive_up_max);
            }
            release(&mut grapple, &mut controller);
            timer.transition(&mut state, MovementState::Air);
            continue;
        }

        // Lost sight of the anchor (TF2): the rope drops.
        if let Ok(dir) = Dir3::new(-out)
            && spatial
                .cast_ray(pos, dir, dist, true, &controller.filter)
                .is_some_and(|hit| hit.distance < dist - LINE_OF_SIGHT_SLACK)
        {
            release(&mut grapple, &mut controller);
            timer.transition(&mut state, MovementState::Air);
            continue;
        }

        // Too slow for too long (TF2): stuck on something, let go.
        if velocity.length() < t.low_speed {
            grapple.slow_time += dt;
            let limit = if grounded {
                t.low_speed_ground_time
            } else {
                t.low_speed_time
            };
            if grapple.slow_time >= limit {
                release(&mut grapple, &mut controller);
                timer.transition(&mut state, MovementState::Air);
                continue;
            }
        } else {
            grapple.slow_time = 0.0;
        }

        let look_dir = look.map(|l| l.to_quat() * Vec3::NEG_Z);
        velocity.0 = rope_step(
            velocity.0,
            out,
            dist,
            length,
            look_dir,
            wish_direction(kcc.orientation, input.last_movement),
            grounded,
            controller.gravity,
            t,
            dt,
        );

        // The rope takes up slack: it only ever gets shorter.
        grapple.hook = Hook::Attached {
            anchor,
            length: length.min(dist),
        };
    }
}

/// One tick of rope physics on `velocity`. `out` points from the anchor to the player.
#[allow(clippy::too_many_arguments)]
fn rope_step(
    mut velocity: Vec3,
    out: Vec3,
    dist: f32,
    length: f32,
    look_dir: Option<Vec3>,
    wish: Option<(Vec3, f32)>,
    grounded: bool,
    gravity: f32,
    t: &GrappleTuning,
    dt: f32,
) -> Vec3 {
    let toward = -out;

    // 1. Pull, scaled down when looking away from the anchor.
    let aim = look_dir.map_or(1.0, |l| l.dot(toward).max(0.0));
    let aim_scale = 1.0 - t.pull_aim_falloff * (1.0 - aim);
    let pull = t.pull_strength * t.pull_accel * aim_scale;
    let reel_in = velocity.dot(toward);
    if pull > 0.0 && reel_in < t.pull_max_speed {
        velocity += toward * (pull * dt).min(t.pull_max_speed - reel_in);
    }

    // 2. Gravity: Ahoy applied full gravity; give back the part the rope takes away.
    if !grounded {
        let hanging = (-out.y).max(0.0);
        let scale = t.gravity_min + (t.gravity_max - t.gravity_min) * hanging;
        velocity.y += (1.0 - scale) * gravity * dt;
    }

    // 3. Steering, along the stick, up to `air_max_speed` in that direction.
    if !grounded && let Some((dir, amount)) = wish {
        let along = velocity.dot(dir);
        let add = (t.air_accel * amount * dt).min((t.air_max_speed - along).max(0.0));
        velocity += dir * add;
    }

    // 4. Rope: taut means no moving further away. Redirect some of that into the swing.
    if dist >= length {
        let outward = velocity.dot(out);
        if outward > 0.0 {
            let tangent = velocity - out * outward;
            // Keep `swing_redirect` of the speed the rope took away: 1 = same total speed.
            let kept = tangent.length();
            let speed = velocity.length();
            velocity = match tangent.try_normalize() {
                Some(tdir) => tdir * (kept + (speed - kept) * t.swing_redirect),
                None => tangent,
            };
        }
        // Pull back what we drifted past the rope's length.
        let stretch = dist - length;
        velocity += toward * (stretch * ROPE_CORRECTION_HZ).min(ROPE_CORRECTION_MAX);
    }
    velocity
}

/// Horizontal world direction of the stick relative to the camera yaw, and how far it's
/// pushed (0..1).
fn wish_direction(orientation: Quat, stick: Option<Vec2>) -> Option<(Vec3, f32)> {
    let stick = stick?;
    let amount = stick.length().min(1.0);
    let world = orientation * Vec3::new(stick.x, 0.0, -stick.y);
    let dir = world.with_y(0.0).try_normalize()?;
    (amount > 0.05).then_some((dir, amount))
}

/// Distance from the anchor to the nearest point on the player's body (its center line,
/// shrunk by the radius at the ends), so "arrived" works for anchors above, below or level.
fn distance_to_body(
    pos: Vec3,
    anchor: Vec3,
    kcc: &CharacterControllerState,
    derived: &CharacterControllerDerivedProps,
) -> f32 {
    let half = derived.pos_to_feet_dist(kcc).abs();
    let radius = super::PLAYER_RADIUS;
    let y = anchor.y.clamp(pos.y - half + radius, pos.y + half - radius);
    anchor.distance(pos.with_y(y)) - radius
}

// ---------------------------------------------------------------------------------------------
// Aiming
// ---------------------------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, Default, PartialEq)]
enum AimResult {
    #[default]
    None,
    Grappleable(Vec3),
    Blocked(Vec3),
}

/// What the crosshair points at, for the crosshair, the target marker and look friction.
#[derive(Resource, Default)]
struct GrappleAim {
    result: AimResult,
    /// The assist picked a point off the crosshair.
    assisted: bool,
    /// Where the hook would land, on screen (logical pixels).
    screen: Option<Vec2>,
}

/// Multiplier on controller look speed from aim friction; `look.rs` applies it. 1 = none.
#[derive(Resource)]
pub struct AimFriction(pub f32);

impl Default for AimFriction {
    fn default() -> Self {
        Self(1.0)
    }
}

/// Rays per ring of the assist cone, and how many rings (evenly spaced out to the full angle).
const CONE_RAYS_PER_RING: usize = 8;
const CONE_RINGS: usize = 3;

/// The crosshair ray. If that isn't grappleable, a cone of rays around it, picking the hit
/// closest to the crosshair. Returns the result and whether the cone picked it.
fn aim(
    spatial: &SpatialQuery,
    blocked: &Query<(), With<NoGrapple>>,
    controller: &CharacterController,
    camera: &Transform,
    t: &GrappleTuning,
) -> (AimResult, bool) {
    let origin = camera.translation;
    let ray = |dir: Dir3| {
        spatial
            .cast_ray(origin, dir, t.range, true, &controller.filter)
            .map(|hit| (blocked.contains(hit.entity), origin + dir * hit.distance))
    };
    let forward = camera.forward();
    let center = match ray(forward) {
        Some((false, point)) => return (AimResult::Grappleable(point), false),
        Some((true, point)) => AimResult::Blocked(point),
        None => AimResult::None,
    };
    if t.aim_assist_angle <= 0.0 {
        return (center, false);
    }
    // Rings from the inside out: the first ring with a grappleable hit is the closest angle.
    let (right, up) = (camera.right(), camera.up());
    for ring in 1..=CONE_RINGS {
        let angle = (t.aim_assist_angle * ring as f32 / CONE_RINGS as f32).to_radians();
        let mut best: Option<(f32, Vec3)> = None;
        for i in 0..CONE_RAYS_PER_RING {
            // Stagger each ring so the rays don't line up.
            let phi = (i as f32 + 0.5 * (ring % 2) as f32) / CONE_RAYS_PER_RING as f32
                * std::f32::consts::TAU;
            let offset = *right * phi.cos() + *up * phi.sin();
            let Ok(dir) = Dir3::new(*forward * angle.cos() + offset * angle.sin()) else {
                continue;
            };
            if let Some((false, point)) = ray(dir) {
                // Several hits in a ring: take the one nearest the crosshair line.
                let off_line = (point - origin).reject_from(*forward).length();
                if best.is_none_or(|(d, _)| off_line < d) {
                    best = Some((off_line, point));
                }
            }
        }
        if let Some((_, point)) = best {
            return (AimResult::Grappleable(point), true);
        }
    }
    (center, false)
}

/// Where the rope leaves from: low and to the right of the camera, like a wrist launcher.
fn hand_position(camera: &Transform) -> Vec3 {
    camera.translation + camera.right() * 0.22 + camera.down() * 0.2 + camera.forward() * 0.35
}

fn update_aim(
    time: Res<Time>,
    tuning: Res<MovementTuning>,
    spatial: SpatialQuery,
    blocked: Query<(), With<NoGrapple>>,
    players: Query<(&CharacterController, &CharacterControllerCamera, &GrappleState), With<Player>>,
    cameras: Query<(&Transform, &Camera, &GlobalTransform)>,
    mut aim_state: ResMut<GrappleAim>,
    mut friction: ResMut<AimFriction>,
) {
    let Ok((controller, camera, grapple)) = players.single() else {
        return;
    };
    let Ok((transform, camera, camera_global)) = cameras.get(camera.get()) else {
        return;
    };
    let t = &tuning.grapple;
    let (result, assisted) = aim(&spatial, &blocked, controller, transform, t);
    aim_state.result = result;
    aim_state.assisted = assisted;
    aim_state.screen = match result {
        AimResult::Grappleable(point) => camera.world_to_viewport(camera_global, point).ok(),
        _ => None,
    };

    // Friction only while picking where to throw: not on the rope or mid-throw.
    let target = if assisted && grapple.hook == Hook::Idle {
        t.aim_friction
    } else {
        1.0
    };
    // Ease in and out over ~0.06 s so the look speed never jumps.
    let blend = 1.0 - (-time.delta_secs() / 0.06).exp();
    friction.0 += (target - friction.0) * blend;
}

// ---------------------------------------------------------------------------------------------
// Presets
// ---------------------------------------------------------------------------------------------

/// The preset name shown briefly after cycling.
#[derive(Resource, Default)]
struct PresetToast {
    text: String,
    until: f32,
}

/// D-pad up or G: next preset. Raw input (not rebindable) since it's a testing shortcut.
fn cycle_preset(
    time: Res<Time>,
    keys: Res<ButtonInput<KeyCode>>,
    gamepads: Query<&Gamepad>,
    mut tuning: ResMut<MovementTuning>,
    mut toast: ResMut<PresetToast>,
    capture: Res<crate::controls::Capture>,
    cursor: Single<&bevy::window::CursorOptions>,
) {
    if capture.active() {
        return;
    }
    // While the UI is open (cursor free), the D-pad moves through the Maps menu instead.
    let ui_open = cursor.grab_mode == bevy::window::CursorGrabMode::None;
    let pressed = keys.just_pressed(KeyCode::KeyG)
        || (!ui_open
            && gamepads
                .iter()
                .any(|pad| pad.just_pressed(GamepadButton::DPadUp)));
    if !pressed {
        return;
    }
    let next = tuning
        .grapple
        .matching_preset()
        .map_or(GrapplePreset::Swing, GrapplePreset::next);
    tuning.grapple.apply_preset(next);
    toast.text = format!("Grapple: {}", next.label());
    toast.until = time.elapsed_secs() + 1.5;
}

// ---------------------------------------------------------------------------------------------
// Visuals
// ---------------------------------------------------------------------------------------------

#[derive(Component)]
struct RopeVisual;

#[derive(Component)]
struct HookVisual;

fn spawn_rope_visuals(
    mut commands: Commands,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
) {
    let rope_material = materials.add(StandardMaterial {
        base_color: Color::srgb(0.95, 0.55, 0.1),
        unlit: true,
        ..default()
    });
    let hook_material = materials.add(StandardMaterial {
        base_color: Color::srgb(0.2, 0.2, 0.22),
        perceptual_roughness: 0.4,
        metallic: 0.8,
        ..default()
    });
    // A unit-length cylinder along Y, stretched to the rope each frame.
    commands.spawn((
        Name::new("Grapple rope"),
        RopeVisual,
        Mesh3d(meshes.add(Cylinder::new(0.015, 1.0))),
        MeshMaterial3d(rope_material),
        Transform::default(),
        Visibility::Hidden,
        bevy::light::NotShadowCaster,
    ));
    commands.spawn((
        Name::new("Grapple hook"),
        HookVisual,
        Mesh3d(meshes.add(Sphere::new(0.07))),
        MeshMaterial3d(hook_material),
        Transform::default(),
        Visibility::Hidden,
    ));
}

/// Runs after transforms are final for the frame, so the rope sticks to the camera without lag.
/// It writes `GlobalTransform` too, since propagation already ran.
fn draw_rope(
    players: Query<(&GrappleState, &CharacterControllerCamera), With<Player>>,
    cameras: Query<&GlobalTransform, (Without<RopeVisual>, Without<HookVisual>)>,
    mut rope: Single<
        (&mut Transform, &mut GlobalTransform, &mut Visibility),
        (With<RopeVisual>, Without<HookVisual>),
    >,
    mut hook: Single<
        (&mut Transform, &mut GlobalTransform, &mut Visibility),
        (With<HookVisual>, Without<RopeVisual>),
    >,
) {
    let visible = players.single().ok().and_then(|(grapple, camera)| {
        let head = grapple.hook.head()?;
        let camera = cameras.get(camera.get()).ok()?.compute_transform();
        Some((hand_position(&camera), head))
    });
    let Some((hand, head)) = visible else {
        *rope.2 = Visibility::Hidden;
        *hook.2 = Visibility::Hidden;
        return;
    };
    let span = head - hand;
    let rope_transform = Transform {
        translation: hand + span * 0.5,
        rotation: Quat::from_rotation_arc(Vec3::Y, span.normalize_or(Vec3::Y)),
        scale: Vec3::new(1.0, span.length().max(0.001), 1.0),
    };
    *rope.0 = rope_transform;
    *rope.1 = rope_transform.into();
    *rope.2 = Visibility::Visible;
    let hook_transform = Transform::from_translation(head);
    *hook.0 = hook_transform;
    *hook.1 = hook_transform.into();
    *hook.2 = Visibility::Visible;
}

fn draw_crosshair(
    mut contexts: EguiContexts,
    time: Res<Time>,
    aim_state: Res<GrappleAim>,
    toast: Res<PresetToast>,
) -> Result {
    let ctx = contexts.ctx_mut()?;
    let rect = ctx.content_rect();
    let painter = ctx.layer_painter(egui::LayerId::new(
        egui::Order::Background,
        egui::Id::new("grapple_crosshair"),
    ));
    let center = rect.center();
    let (color, radius) = match aim_state.result {
        AimResult::Grappleable(_) => (egui::Color32::from_rgb(80, 230, 255), 4.0),
        AimResult::Blocked(_) => (egui::Color32::from_rgb(255, 80, 80), 3.0),
        AimResult::None => (egui::Color32::from_white_alpha(140), 2.5),
    };
    painter.circle_filled(center, radius + 1.0, egui::Color32::from_black_alpha(160));
    painter.circle_filled(center, radius, color);
    // The assist is aiming off the crosshair: ring the point the hook will go to.
    if aim_state.assisted
        && let Some(screen) = aim_state.screen
    {
        let at = egui::pos2(screen.x, screen.y);
        painter.circle_stroke(at, 8.0, egui::Stroke::new(3.0_f32, egui::Color32::from_black_alpha(160)));
        painter.circle_stroke(at, 8.0, egui::Stroke::new(1.5_f32, color));
    }

    if time.elapsed_secs() < toast.until {
        painter.text(
            center + egui::vec2(0.0, 60.0),
            egui::Align2::CENTER_CENTER,
            &toast.text,
            egui::FontId::proportional(22.0),
            egui::Color32::WHITE,
        );
    }
    Ok(())
}

// ---------------------------------------------------------------------------------------------
// Sound
// ---------------------------------------------------------------------------------------------

/// CC0 clips, see `assets/sounds/CREDITS.md`.
#[derive(Resource)]
struct GrappleSounds {
    fire: Handle<AudioSource>,
    attach: Handle<AudioSource>,
}

#[derive(Component)]
struct ReelLoop;

fn load_sounds(mut commands: Commands, assets: Res<AssetServer>) {
    commands.insert_resource(GrappleSounds {
        fire: assets.load("sounds/grapple_fire.ogg"),
        attach: assets.load("sounds/grapple_attach.ogg"),
    });
    commands.spawn((
        Name::new("Grapple reel loop"),
        ReelLoop,
        AudioPlayer::new(assets.load("sounds/grapple_reel_loop.ogg")),
        PlaybackSettings::LOOP.with_volume(Volume::SILENT),
    ));
}

/// Winch loop while on the rope, louder and higher the faster you reel in.
fn update_reel_sound(
    time: Res<Time>,
    tuning: Res<MovementTuning>,
    players: Query<(&GrappleState, &LinearVelocity, &Position), With<Player>>,
    mut sinks: Query<&mut AudioSink, With<ReelLoop>>,
) {
    let Ok((grapple, velocity, position)) = players.single() else {
        return;
    };
    let Ok(mut sink) = sinks.single_mut() else {
        return;
    };
    let (target, pitch) = match grapple.hook {
        Hook::Attached { anchor, .. } => {
            let toward = (anchor - position.0).normalize_or_zero();
            let reel = (velocity.dot(toward) / 20.0).clamp(0.0, 1.0);
            (0.25 + 0.75 * reel, 0.8 + 0.6 * reel)
        }
        _ => (0.0, 1.0),
    };
    let target = target * tuning.grapple.volume * tuning.sound.master * 0.6;
    let blend = 1.0 - (-time.delta_secs() / 0.06).exp();
    let current = sink.volume().to_linear();
    sink.set_volume(Volume::Linear(current + (target - current) * blend));
    sink.set_speed(pitch);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn step(v: Vec3, pos: Vec3, length: f32, t: &GrappleTuning) -> Vec3 {
        let dist = pos.length();
        rope_step(
            v,
            pos / dist,
            dist,
            length,
            None,
            None,
            false,
            16.0,
            t,
            1.0 / 64.0,
        )
    }

    #[test]
    fn taut_swing_keeps_tangential_speed() {
        let mut t = GrappleTuning::default();
        t.apply_preset(GrapplePreset::Swing);
        // Hanging 10 m below the anchor, moving sideways at 15 m/s.
        let v = step(Vec3::new(15.0, 0.0, 0.0), Vec3::new(0.0, -10.0, 0.0), 10.0, &t);
        assert!((v.x - 15.0).abs() < 0.01, "{v}");
    }

    #[test]
    fn swing_redirect_turns_a_caught_fall_into_swing_speed() {
        let mut t = GrappleTuning::default();
        t.apply_preset(GrapplePreset::Swing);
        // Rope at 45 degrees, falling straight down at 10 m/s when it catches.
        let pos = Vec3::new(-7.07, -7.07, 0.0);
        let v = step(Vec3::new(0.0, -10.0, 0.0), pos, 9.9, &t);
        assert!(v.dot(pos.normalize()) <= 0.01, "still moving outward: {v}");
        assert!(v.length() > 9.5, "lost speed: {v}");
        t.swing_redirect = 0.0;
        let v = step(Vec3::new(0.0, -10.0, 0.0), pos, 9.9, &t);
        assert!(v.length() < 8.0, "plain rope should lose speed: {v}");
    }

    #[test]
    fn pull_reels_in_up_to_max_speed_and_keeps_faster() {
        let mut t = GrappleTuning::default();
        t.apply_preset(GrapplePreset::Pull);
        let pos = Vec3::new(20.0, 0.0, 0.0);
        let mut v = Vec3::ZERO;
        for _ in 0..640 {
            v = step(v, pos, 30.0, &t);
        }
        assert!((v.x + t.pull_max_speed).abs() < 0.1, "{v}");
        let fast = step(Vec3::new(-40.0, 0.0, 0.0), pos, 30.0, &t);
        assert!(fast.x <= -40.0, "{fast}");
    }

    #[test]
    fn presets_round_trip() {
        for preset in GrapplePreset::ALL {
            let mut t = GrappleTuning::default();
            t.apply_preset(preset);
            assert_eq!(t.matching_preset(), Some(preset));
        }
        assert_eq!(
            GrappleTuning::default().matching_preset(),
            Some(GrapplePreset::Hybrid)
        );
    }
}
