//! Landing gate for buffered jumps.
//!
//! Ahoy (like Quake and Source) handles a jump *before* friction and ground acceleration in the
//! same tick. So if a jump is waiting when you land (held button, or a press inside the 150 ms
//! jump buffer), you leave the ground on the very tick you touch it, and friction and ground
//! acceleration never run. In the air you can only add a little speed (`max_air_wish_speed`) and
//! nothing slows you down, so a chain of hops can't get you moving from rest and can't stop you.
//!
//! This holds a pending jump for `landing_ticks` fixed ticks after touching down, so every
//! landing gets that many ticks of normal ground movement first. 0 gives pure Source-style
//! bunnyhopping (no speed lost on landing).

use bevy::{prelude::*, time::Stopwatch};
use bevy_ahoy::{input::AccumulatedInput, prelude::*};

use super::{Player, PlayerSystems};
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

fn gate_jump_after_landing(
    tuning: Res<MovementTuning>,
    mut players: Query<
        (
            &mut LandingGate,
            &mut AccumulatedInput,
            &CharacterControllerState,
        ),
        With<Player>,
    >,
) {
    for (mut gate, mut input, kcc) in &mut players {
        if kcc.grounded.is_none() {
            // Airborne: no gating, and give back anything we held so coyote time still works.
            gate.ground_ticks = 0;
            if let Some(held) = gate.held.take() {
                input.jumped.get_or_insert(held);
            }
            continue;
        }

        gate.ground_ticks = gate.ground_ticks.saturating_add(1);
        if gate.ground_ticks <= tuning.landing_ticks {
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
    use crate::player::state;

    #[derive(Resource, Clone, Copy)]
    struct Script {
        start_speed: f32,
        push_forward: bool,
    }

    fn simulate(landing_ticks: u32, script: Script) -> f32 {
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
        app.world_mut().spawn((
            RigidBody::Static,
            Collider::cuboid(500.0, 1.0, 500.0),
            Transform::from_xyz(0.0, -0.5, 0.0),
        ));
        let player = app
            .world_mut()
            .spawn((
                Player,
                state::MovementState::default(),
                LandingGate::default(),
                controller,
                Collider::cylinder(0.4, 1.8),
                Transform::from_xyz(0.0, 0.92, 0.0),
                LinearVelocity(Vec3::NEG_Z * script.start_speed),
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

    /// Jump held every frame, like the old binding or a well-timed press inside the buffer.
    fn hold_jump(script: Res<Script>, mut inputs: Query<&mut AccumulatedInput>) {
        for mut input in &mut inputs {
            input.jumped = Some(Stopwatch::new());
            if script.push_forward {
                input.last_movement = Some(Vec2::Y);
            }
        }
    }

    const FROM_REST: Script = Script {
        start_speed: 0.0,
        push_forward: true,
    };
    const COASTING: Script = Script {
        start_speed: 12.0,
        push_forward: false,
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
        let ticks = MovementTuning::default().landing_ticks;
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
}
