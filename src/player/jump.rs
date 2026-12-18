//! Landing gate for buffered jumps.
//!
//! Ahoy (like Quake and Source) handles a jump *before* friction and ground acceleration in the
//! same tick. So if a jump is waiting when you land (held button, or a press inside the 150 ms
//! jump buffer), you leave the ground on the very tick you touch it, and friction and ground
//! acceleration never run. In the air you can only add a little speed (`max_air_wish_speed`) and
//! nothing slows you down, so a chain of hops can't get you moving from rest and can't stop you.
//!
//! This holds a pending jump for some fixed ticks after touching down, so every landing gets
//! that many ticks of ground movement (friction) first. The count depends on the player's
//! [`MovementState`] on the landing tick:
//!
//! - `landing_ticks` (default 6, ~94 ms): normal hops bleed a lot of speed, so plain
//!   bunnyhopping is weak.
//! - `slide_landing_ticks` (default 0): landing straight into a slide (crouch held) jumps on the
//!   touchdown tick, so no friction runs and a slide-hop keeps all its speed.
//!
//! `player::slide` enters Slide before this gate runs, so a slide-hop is recognised on landing.

use bevy::{prelude::*, time::Stopwatch};
use bevy_ahoy::{input::AccumulatedInput, prelude::*};

use super::{MovementState, Player, PlayerSystems};
use crate::tuning::MovementTuning;

pub(super) fn plugin(app: &mut App) {
    app.add_systems(
        FixedPostUpdate,
        gate_jump_after_landing.in_set(PlayerSystems::PreMove),
    );
}

/// Per-player bookkeeping for the landing gate.
#[derive(Component, Default, Debug)]
pub struct LandingGate {
    /// Consecutive fixed ticks the player started on the ground.
    ground_ticks: u32,
    /// A jump held back until the landing ticks have passed.
    held: Option<Stopwatch>,
}

/// Landing ticks for the state the player is in when they touch down.
pub fn landing_ticks_for(state: MovementState, tuning: &MovementTuning) -> u32 {
    match state {
        MovementState::Slide => tuning.slide_landing_ticks,
        _ => tuning.landing_ticks,
    }
}

/// Public so movement systems can order themselves `.before(gate_jump_after_landing)`.
pub fn gate_jump_after_landing(
    tuning: Res<MovementTuning>,
    mut players: Query<
        (
            &mut LandingGate,
            &mut AccumulatedInput,
            &CharacterControllerState,
            &MovementState,
        ),
        With<Player>,
    >,
) {
    for (mut gate, mut input, kcc, state) in &mut players {
        if kcc.grounded.is_none() {
            // Airborne: no gating, and give back anything we held so coyote time still works.
            gate.ground_ticks = 0;
            if let Some(held) = gate.held.take() {
                input.jumped.get_or_insert(held);
            }
            continue;
        }

        gate.ground_ticks = gate.ground_ticks.saturating_add(1);
        if gate.ground_ticks <= landing_ticks_for(*state, &tuning) {
            if let Some(jump) = input.jumped.take() {
                gate.held = Some(jump);
            }
        } else if let Some(held) = gate.held.take() {
            // Keep the newest press if there is one; Ahoy still expires it after the buffer.
            input.jumped.get_or_insert(held);
        }
    }
}

#[cfg(test)]
mod tests {
    //! Headless repro of the held-jump bugs: scripted input straight into Ahoy, 5 s per case.
    //! Run with `cargo test -- --nocapture` to see the speeds.
    use std::time::Duration;

    use avian3d::prelude::*;
    use bevy::time::TimeUpdateStrategy;
    use bevy_enhanced_input::prelude::*;

    use super::*;
    use crate::player::{slide, state};

    #[derive(Resource, Clone, Copy)]
    struct Script {
        start_speed: f32,
        push_forward: bool,
        crouch: bool,
        jump: bool,
        /// Hold the slide button (ZR) instead of crouch.
        slide_button: bool,
        /// Tap the slide button instead: pressed for 4 frames, starting this many frames after
        /// touching down.
        slide_tap: Option<i32>,
        /// Instead of holding jump, press it once per hop: `k >= 0` on the k-th frame after
        /// touching down, `k < 0` that many frames before touching down (inside the buffer).
        press_at: Option<i32>,
    }

    fn simulate(landing_ticks: u32, script: Script) -> f32 {
        simulate_on(0.0, landing_ticks, script)
    }

    /// Ground is a 400 m long slope descending toward +Z at `slope_deg` (0 = flat floor). The
    /// player starts on it at `script.start_speed`, heading downhill (+Z).
    fn simulate_on(slope_deg: f32, landing_ticks: u32, script: Script) -> f32 {
        let tuning = MovementTuning {
            landing_ticks,
            ..default()
        };
        let mut app = App::new();
        app.add_plugins((
            MinimalPlugins,
            TransformPlugin,
            AssetPlugin::default(),
            bevy::mesh::MeshPlugin,
            bevy::scene::ScenePlugin,
            PhysicsPlugins::default(),
            EnhancedInputPlugin,
            AhoyPlugins::default(),
            state::plugin,
            plugin,
            slide::plugin,
        ))
        .insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_secs_f32(
            1.0 / 60.0,
        )))
        .insert_resource(script)
        .insert_resource(tuning.clone())
        .add_systems(
            RunFixedMainLoop,
            hold_jump.in_set(RunFixedMainLoopSystems::BeforeFixedMainLoop),
        );
        app.finish();
        app.cleanup();

        let mut controller = CharacterController::default();
        tuning.apply_to(&mut controller);
        controller.crouch_height = super::super::CROUCH_HEIGHT;
        // Box centered at the origin, top face tilted down toward +Z.
        let slope = slope_deg.to_radians();
        app.world_mut().spawn((
            RigidBody::Static,
            Collider::cuboid(500.0, 1.0, 400.0),
            Transform::from_rotation(Quat::from_rotation_x(slope)),
        ));
        let start_z = -150.0;
        let surface_y = (0.5 - start_z * slope.sin()) / slope.cos();
        let player = app
            .world_mut()
            .spawn((
                Player,
                state::MovementState::default(),
                LandingGate::default(),
                slide::SlideState::default(),
                controller,
                Collider::cylinder(super::super::PLAYER_RADIUS, super::super::PLAYER_HEIGHT),
                Transform::from_xyz(
                    0.0,
                    surface_y + super::super::PLAYER_HEIGHT / 2.0 + 0.02,
                    start_z,
                ),
                LinearVelocity(Vec3::Z * script.start_speed),
            ))
            .id();

        // 5 s at 60 fps.
        for _ in 0..300 {
            app.update();
        }
        app.world()
            .get::<LinearVelocity>(player)
            .unwrap()
            .xz()
            .length()
    }

    /// Feeds the script's input each frame. Jump is held every frame (like the old binding, or a
    /// well-timed press inside the buffer), or pressed once per hop with `press_at`.
    fn hold_jump(
        script: Res<Script>,
        mut inputs: Query<(
            &mut AccumulatedInput,
            &mut slide::SlideState,
            &CharacterControllerState,
            &Position,
            &LinearVelocity,
        )>,
        tuning: Res<MovementTuning>,
        mut frames: Local<(bool, i32, i32)>,
    ) {
        for (mut input, mut slide, kcc, position, velocity) in &mut inputs {
            // (was grounded, frames on the ground or in the air, last hop's air frames)
            let (was_grounded, count, last_air) = &mut *frames;
            let grounded = kcc.grounded.is_some();
            if grounded != *was_grounded {
                // Only real hops count, not settling onto the floor at spawn.
                if grounded && *count > 10 {
                    *last_air = *count;
                }
                *count = 0;
            }
            *was_grounded = grounded;
            match script.press_at {
                None if script.jump => input.jumped = Some(Stopwatch::new()),
                Some(k) if k >= 0 && grounded && *count == k => {
                    input.jumped = Some(Stopwatch::new());
                }
                // On the ground (first hop, or a press that came too early): jump now.
                Some(k) if k < 0 && grounded && *count == 0 => {
                    input.jumped = Some(Stopwatch::new());
                }
                // Falling: press once when touchdown is |k| frames away (flat floor only).
                Some(k) if k < 0 && !grounded && velocity.y < 0.0 => {
                    // Floor top is y = 0.5, feet are half the height below the center.
                    let h = position.y - super::super::PLAYER_HEIGHT / 2.0 - 0.5;
                    let (v, g) = (-velocity.y, tuning.gravity);
                    let t = (-v + (v * v + 2.0 * g * h).sqrt()) / g;
                    let frames_left = (t * 60.0).round() as i32;
                    if frames_left == -k && input.jumped.is_none() {
                        input.jumped = Some(Stopwatch::new());
                    }
                }
                _ => {}
            }
            *count += 1;
            input.crouched = script.crouch;
            slide.button_held = script.slide_button
                || script
                    .slide_tap
                    .is_some_and(|at| grounded && *count >= at && *count < at + 4);
            if script.push_forward {
                input.last_movement = Some(Vec2::Y);
            }
        }
    }

    const FROM_REST: Script = Script {
        start_speed: 0.0,
        push_forward: true,
        crouch: false,
        jump: true,
        slide_button: false,
        slide_tap: None,
        press_at: None,
    };
    const COASTING: Script = Script {
        start_speed: 12.0,
        push_forward: false,
        crouch: false,
        jump: true,
        slide_button: false,
        slide_tap: None,
        press_at: None,
    };
    /// Crouch + jump held: chained slide-hops.
    const SLIDE_HOPPING: Script = Script {
        crouch: true,
        ..COASTING
    };
    /// Crouch held, no jump: one long slide on flat ground.
    const SLIDING: Script = Script {
        crouch: true,
        jump: false,
        ..COASTING
    };

    #[test]
    fn without_gate_hopping_reproduces_the_bugs() {
        let from_rest = simulate(0, FROM_REST);
        let coasting = simulate(0, COASTING);
        println!("gate 0: from rest {from_rest:.2} m/s, coasting {coasting:.2} m/s");
        let cap = MovementTuning::default().max_air_wish_speed;
        assert!(
            from_rest <= cap + 0.01,
            "stuck at the air-control cap: {from_rest}"
        );
        assert!(coasting > 11.9, "no friction ever applies: {coasting}");
    }

    #[test]
    fn landing_gate_lets_you_start_and_stop_while_hopping() {
        // A light gate already fixes both bugs; the default is heavier on purpose.
        let ticks = 2;
        let from_rest = simulate(ticks, FROM_REST);
        let coasting = simulate(ticks, COASTING);
        println!("gate {ticks}: from rest {from_rest:.2} m/s, coasting {coasting:.2} m/s");
        let cap = MovementTuning::default().max_air_wish_speed;
        assert!(
            from_rest > 2.0 * cap,
            "should build speed hop to hop: {from_rest}"
        );
        assert!(
            coasting < 0.8 * COASTING.start_speed,
            "friction should bleed speed: {coasting}"
        );
    }

    #[test]
    fn default_bhop_is_weak() {
        let ticks = MovementTuning::default().landing_ticks;
        let coasting = simulate(ticks, COASTING);
        println!("gate {ticks} (default): coasting {coasting:.2} m/s");
        assert!(
            coasting < 0.5 * COASTING.start_speed,
            "plain hops should bleed speed: {coasting}"
        );
    }

    #[test]
    fn slide_hops_build_speed_plain_hops_dont() {
        let tuning = MovementTuning::default();
        let plain = simulate(tuning.landing_ticks, COASTING);
        let slide_hops = simulate(tuning.landing_ticks, SLIDE_HOPPING);
        println!(
            "5 s of hopping from 12 m/s: plain {plain:.2} m/s, slide-hops {slide_hops:.2} m/s"
        );
        // Each slide-jump multiplies speed (Satisfactory boost jump), up to the cap.
        assert!(
            slide_hops > 1.3 * COASTING.start_speed,
            "slide-hops build speed: {slide_hops}"
        );
        assert!(
            slide_hops <= tuning.slide_jump_speed_cap + 0.01,
            "capped: {slide_hops}"
        );
        assert!(
            plain < 0.5 * COASTING.start_speed,
            "plain hops lose it: {plain}"
        );
    }

    #[test]
    fn slide_ends_when_too_slow() {
        let ticks = MovementTuning::default().landing_ticks;
        let speed = simulate(ticks, SLIDING);
        println!("5 s of sliding from 12 m/s on flat ground: {speed:.2} m/s");
        // Slide friction carries you a long way, then normal friction stops you once the slide
        // ends below slide_end_speed.
        assert!(
            speed < MovementTuning::default().slide_end_speed,
            "slide should end: {speed}"
        );
    }

    #[test]
    fn slides_speed_up_downhill() {
        let ticks = MovementTuning::default().landing_ticks;
        let start = Script {
            start_speed: 6.6,
            ..SLIDING
        };
        let flat = simulate_on(0.0, ticks, start);
        let ramp = simulate_on(20.0, ticks, start);
        println!("5 s sliding from 6.6 m/s: flat {flat:.2} m/s, 20 deg downhill {ramp:.2} m/s");
        // g * sin(20 deg) is about 5.6 m/s^2 with no downhill friction: ~+16 m/s over 3 s.
        assert!(
            ramp > 18.0,
            "downhill slide should keep accelerating: {ramp}"
        );
        assert!(flat < 6.6, "flat slide should slow down: {flat}");
    }

    /// The controller flow: slide button (ZR) held, jump tapped once per hop, a little early
    /// (inside the jump buffer) or a little late.
    #[test]
    fn slide_hops_with_slide_button_and_taps_build_speed() {
        let tuning = MovementTuning::default();
        for frames in [-6, -2, 0, 2] {
            let speed = simulate(
                tuning.landing_ticks,
                Script {
                    slide_button: true,
                    press_at: Some(frames),
                    ..COASTING
                },
            );
            println!("slide button held, jump tapped at {frames:+} frames: {speed:.2} m/s");
            assert!(
                speed > 1.3 * COASTING.start_speed,
                "tap at {frames:+} frames: {speed}"
            );
        }
    }

    /// Tapping slide on each landing must not beat holding it (it used to farm the slide boost).
    #[test]
    fn tapping_slide_each_hop_is_no_faster_than_holding() {
        let tuning = MovementTuning::default();
        let held = simulate(
            tuning.landing_ticks,
            Script {
                slide_button: true,
                press_at: Some(1),
                ..COASTING
            },
        );
        let tapped = simulate(
            tuning.landing_ticks,
            Script {
                // Tap slide 3 frames after landing, jump 2 frames after: this used to reach
                // 21.9 m/s vs 19.8 held, by re-triggering the slide boost every 2 s.
                slide_tap: Some(3),
                press_at: Some(2),
                ..COASTING
            },
        );
        println!("slide held {held:.2} m/s, slide tapped each hop {tapped:.2} m/s");
        assert!(tapped <= held + 0.5, "tapped {tapped} vs held {held}");
    }
}
