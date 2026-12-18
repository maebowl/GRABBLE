//! Placeholder movement sounds, to give movement some weight.
//!
//! Uses Bevy's built-in audio (`bevy_audio`, on by default, plays `.ogg` through `rodio`), so no
//! extra crates. The sounds are CC0 clips in `assets/sounds`, trimmed and normalized; sources and
//! licenses are in `assets/sounds/CREDITS.md`. To swap one, replace the file with the same name.
//!
//! - Footsteps: on the ground (not sliding), one step per stride. Strides get longer and steps
//!   louder as you run faster.
//! - Jump: when vertical speed jumps upward in one tick (a jump, coyote jump or slide-hop).
//! - Landing: when you touch down after being airborne. Volume and depth scale with the
//!   downward speed you hit the ground at.
//! - Slide: a scrape loop while in `MovementState::Slide`, louder and higher when faster.
//! - Wind: a loop that fades in at high speed, in any state.
//!
//! Detection runs in `FixedPostUpdate` after `PlayerSystems::PostMove`, so it sees Ahoy's
//! grounded result and the final velocity for the tick. Loop volumes are smoothed in `Update`.

use avian3d::prelude::*;
use bevy::{
    audio::{AudioSink, AudioSinkPlayback, Volume},
    prelude::*,
};
use bevy_ahoy::prelude::*;

use crate::player::{MovementState, Player, PlayerSystems};
use crate::tuning::MovementTuning;

const FOOTSTEP_VARIANTS: usize = 10;
const LAND_VARIANTS: usize = 3;

pub(super) fn plugin(app: &mut App) {
    app.add_systems(Startup, build_sounds)
        .add_systems(
            FixedPostUpdate,
            movement_sounds.after(PlayerSystems::PostMove),
        )
        .add_systems(Update, update_loops);
}

/// Volumes, edited in the tuning window and saved with the rest of the tuning in `tuning.ron`
/// (field `MovementTuning::sound`). Each is a multiplier (0 = off, 1 = default loudness).
#[derive(Clone, Debug, PartialEq, Reflect, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct SoundSettings {
    pub master: f32,
    pub footsteps: f32,
    pub jump: f32,
    pub landing: f32,
    pub slide: f32,
    pub wind: f32,
}

impl Default for SoundSettings {
    fn default() -> Self {
        Self {
            master: 0.8,
            footsteps: 0.6,
            jump: 0.5,
            landing: 0.6,
            slide: 0.6,
            wind: 0.6,
        }
    }
}

#[derive(Resource)]
struct Sounds {
    footsteps: Vec<Handle<AudioSource>>,
    jump: Handle<AudioSource>,
    land: Vec<Handle<AudioSource>>,
}

#[derive(Component)]
enum LoopSound {
    Slide,
    Wind,
}

/// Per-tick memory for edge detection.
#[derive(Default)]
struct Tracker {
    was_grounded: bool,
    last_vy: f32,
    air_ticks: u32,
    stride_left: f32,
    step: usize,
    rng: u32,
}

impl Tracker {
    /// Small random pitch spread so repeats don't sound robotic.
    fn jitter(&mut self, amount: f32) -> f32 {
        self.rng = self.rng.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        let unit = (self.rng >> 8) as f32 / (1u32 << 24) as f32;
        1.0 + (unit * 2.0 - 1.0) * amount
    }

    /// Random index in 0..n.
    fn pick(&mut self, n: usize) -> usize {
        self.rng = self.rng.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (self.rng >> 8) as usize % n
    }
}

fn build_sounds(mut commands: Commands, assets: Res<AssetServer>) {
    commands.insert_resource(Sounds {
        footsteps: (1..=FOOTSTEP_VARIANTS)
            .map(|i| assets.load(format!("sounds/footstep_{i}.ogg")))
            .collect(),
        jump: assets.load("sounds/jump.ogg"),
        land: (1..=LAND_VARIANTS)
            .map(|i| assets.load(format!("sounds/land_{i}.ogg")))
            .collect(),
    });
    // The loops play forever at zero volume; `update_loops` fades them in and out.
    commands.spawn((
        Name::new("Slide loop"),
        LoopSound::Slide,
        AudioPlayer::new(assets.load("sounds/slide_loop.ogg")),
        PlaybackSettings::LOOP.with_volume(Volume::SILENT),
    ));
    commands.spawn((
        Name::new("Wind loop"),
        LoopSound::Wind,
        AudioPlayer::new(assets.load("sounds/wind_loop.ogg")),
        PlaybackSettings::LOOP.with_volume(Volume::SILENT),
    ));
}

/// Tuning constants for when sounds trigger. Kept here (not in the window) since they're
/// placeholders; volumes are what you'll want to tweak.
mod trigger {
    /// Upward change in vertical speed within one tick that counts as a jump (m/s).
    pub const JUMP_DELTA_VY: f32 = 2.0;
    /// Minimum airborne ticks before touching down counts as a landing (filters ramp bumps).
    pub const MIN_AIR_TICKS: u32 = 4;
    /// Downward speed for the quietest landing, and for the full-strength thump (m/s).
    pub const LAND_MIN_SPEED: f32 = 1.5;
    pub const LAND_FULL_SPEED: f32 = 18.0;
    /// Footsteps start above this horizontal speed (m/s).
    pub const STEP_MIN_SPEED: f32 = 0.8;
    /// Stride length at walking pace and at a full sprint (m), and the sprint speed (m/s).
    pub const STRIDE_SLOW: f32 = 1.1;
    pub const STRIDE_FAST: f32 = 2.2;
    pub const STEP_FULL_SPEED: f32 = 7.0;
}

fn movement_sounds(
    mut commands: Commands,
    time: Res<Time>,
    sounds: Option<Res<Sounds>>,
    tuning: Res<MovementTuning>,
    players: Query<(&MovementState, &LinearVelocity, &CharacterControllerState), With<Player>>,
    mut tracker: Local<Tracker>,
) {
    let Some(sounds) = sounds else { return };
    let settings = &tuning.sound;
    let Ok((state, velocity, kcc)) = players.single() else {
        return;
    };
    let grounded = kcc.grounded.is_some();
    let vy = velocity.y;
    let h_speed = velocity.with_y(0.0).length();
    let mut play = |handle: &Handle<AudioSource>, volume: f32, speed: f32| {
        let volume = volume * settings.master;
        if volume > 0.001 {
            commands.spawn((
                AudioPlayer(handle.clone()),
                PlaybackSettings::DESPAWN
                    .with_volume(Volume::Linear(volume))
                    .with_speed(speed),
            ));
        }
    };

    // Jump: gravity only ever lowers vy, so a big rise in one tick is a jump impulse. Requiring
    // vy itself to be upward too rules out landings (vy snapping from falling to 0).
    if vy > trigger::JUMP_DELTA_VY && vy - tracker.last_vy > trigger::JUMP_DELTA_VY {
        let speed = tracker.jitter(0.06);
        play(&sounds.jump, settings.jump, speed);
    }

    // Landing: grounded now, airborne long enough before. Ahoy clears vy on landing, so the
    // impact speed is last tick's vy.
    if grounded && !tracker.was_grounded && tracker.air_ticks >= trigger::MIN_AIR_TICKS {
        let impact = -tracker.last_vy;
        if impact > trigger::LAND_MIN_SPEED {
            let strength = ((impact - trigger::LAND_MIN_SPEED)
                / (trigger::LAND_FULL_SPEED - trigger::LAND_MIN_SPEED))
                .clamp(0.0, 1.0);
            // Bigger drops: louder and deeper.
            let volume = 0.25 + 0.75 * strength;
            let speed = (1.15 - 0.35 * strength) * tracker.jitter(0.04);
            let variant = tracker.pick(LAND_VARIANTS);
            play(&sounds.land[variant], settings.landing * volume, speed);
        }
        // Landing counts as a footfall; start the next stride from here.
        tracker.stride_left = trigger::STRIDE_SLOW * 0.5;
    }

    // Footsteps.
    if grounded && *state == MovementState::Ground && h_speed > trigger::STEP_MIN_SPEED {
        let t = (h_speed / trigger::STEP_FULL_SPEED).clamp(0.0, 1.0);
        tracker.stride_left -= h_speed * time.delta_secs();
        if tracker.stride_left <= 0.0 {
            tracker.stride_left += trigger::STRIDE_SLOW.lerp(trigger::STRIDE_FAST, t);
            // Random variant, never the same one twice in a row.
            tracker.step =
                (tracker.step + 1 + tracker.pick(FOOTSTEP_VARIANTS - 1)) % FOOTSTEP_VARIANTS;
            let handle = &sounds.footsteps[tracker.step];
            let volume = 0.3 + 0.7 * t;
            let speed = (0.95 + 0.1 * t) * tracker.jitter(0.05);
            play(handle, settings.footsteps * volume, speed);
        }
    } else if !grounded {
        // So the first step after a stop or slide comes quickly.
        tracker.stride_left = tracker.stride_left.min(trigger::STRIDE_SLOW * 0.5);
    }

    tracker.air_ticks = if grounded { 0 } else { tracker.air_ticks + 1 };
    tracker.was_grounded = grounded;
    tracker.last_vy = vy;
}

/// Fades the slide and wind loops toward their target loudness and pitch.
fn update_loops(
    time: Res<Time>,
    tuning: Res<MovementTuning>,
    player: Query<(&MovementState, &LinearVelocity), With<Player>>,
    mut loops: Query<(&LoopSound, &mut AudioSink)>,
) {
    let Ok((state, velocity)) = player.single() else {
        return;
    };
    let settings = &tuning.sound;
    let speed = velocity.length();
    let h_speed = velocity.with_y(0.0).length();
    // Exponential smoothing, ~0.08 s time constant: quick, but no clicks.
    let blend = 1.0 - (-time.delta_secs() / 0.08).exp();

    for (kind, mut sink) in &mut loops {
        let (target, pitch) = match kind {
            LoopSound::Slide => {
                let t = (h_speed / 14.0).clamp(0.0, 1.0);
                let on = if *state == MovementState::Slide {
                    1.0
                } else {
                    0.0
                };
                (settings.slide * on * (0.35 + 0.65 * t), 0.8 + 0.5 * t)
            }
            LoopSound::Wind => {
                // Silent at a run, full at 35 m/s.
                let t = ((speed - 9.0) / 26.0).clamp(0.0, 1.0);
                let t = t * t * (3.0 - 2.0 * t);
                (settings.wind * t, 0.8 + 0.7 * t)
            }
        };
        let target = target * settings.master;
        let current = sink.volume().to_linear();
        sink.set_volume(Volume::Linear(current + (target - current) * blend));
        sink.set_speed(pitch);
    }
}
