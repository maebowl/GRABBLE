//! Momentum slide.
//!
//! Hold the slide button (or crouch, on keyboard) while grounded and moving faster than `slide_start_speed` to slide. While
//! sliding, ground friction and steering drop to the slide values and slopes pull you downhill,
//! so a slide keeps (or gains) speed. The slide ends when you let go of crouch, slow below
//! `slide_end_speed`, or leave the ground.
//!
//! Slide-hop: jump out of a slide and keep crouch held. Landing at speed puts you straight back
//! in Slide, and `player::jump` lets slide landings jump on the touchdown tick
//! (`slide_landing_ticks` = 0), so no friction runs and the hop keeps its speed. Plain hops get
//! `landing_ticks` of friction instead, so bunnyhopping without sliding is weak.
//!
//! Velocity is never reset here: entering adds an optional boost, everything else is friction,
//! steering and slope gravity on top of the current `LinearVelocity`.

use avian3d::prelude::*;
use bevy::prelude::*;
use bevy_ahoy::{input::AccumulatedInput, prelude::*};
use bevy_enhanced_input::prelude::{Complete, Fire, InputAction};

use super::{MovementState, Player, PlayerSystems, StateTimer, jump::gate_jump_after_landing};
use crate::tuning::MovementTuning;

pub(super) fn plugin(app: &mut App) {
    app.add_observer(press_slide)
        .add_observer(release_slide)
        .add_systems(
            FixedPostUpdate,
            (
                (enter_or_exit_slide, apply_slide_physics)
                    .chain()
                    .in_set(PlayerSystems::PreMove)
                    // So a slide-hop landing is already in Slide when the landing gate checks.
                    .before(gate_jump_after_landing),
                leave_slide_when_airborne.in_set(PlayerSystems::PostMove),
            ),
        );
}

/// Dedicated slide input. Unlike crouch, it does nothing unless you're fast enough to slide.
#[derive(Debug, InputAction)]
#[action_output(bool)]
pub struct SlideButton;

fn press_slide(event: On<Fire<SlideButton>>, mut slides: Query<&mut SlideState>) {
    if let Ok(mut slide) = slides.get_mut(event.context) {
        slide.button_held = true;
    }
}

fn release_slide(event: On<Complete<SlideButton>>, mut slides: Query<&mut SlideState>) {
    if let Ok(mut slide) = slides.get_mut(event.context) {
        slide.button_held = false;
    }
}

/// Per-player slide bookkeeping.
#[derive(Component, Debug)]
pub struct SlideState {
    /// Consecutive fixed ticks that started on the ground. 1 = this is the landing tick.
    grounded_ticks: u32,
    /// Seconds since the last slide boost.
    since_boost: f32,
    /// Slide button currently held.
    pub button_held: bool,
}

impl Default for SlideState {
    fn default() -> Self {
        Self {
            grounded_ticks: 0,
            since_boost: f32::INFINITY,
            button_held: false,
        }
    }
}

fn enter_or_exit_slide(
    time: Res<Time>,
    tuning: Res<MovementTuning>,
    mut players: Query<
        (
            &mut MovementState,
            &mut StateTimer,
            &mut SlideState,
            &mut LinearVelocity,
            &mut AccumulatedInput,
            &CharacterControllerState,
        ),
        With<Player>,
    >,
) {
    for (mut state, mut timer, mut slide, mut velocity, mut input, kcc) in &mut players {
        let grounded = kcc.grounded.is_some();
        slide.grounded_ticks = if grounded {
            slide.grounded_ticks.saturating_add(1)
        } else {
            0
        };
        slide.since_boost += time.delta_secs();

        let horizontal = velocity.with_y(0.0);
        let speed = horizontal.length();
        let crouching = input.crouched || slide.button_held;

        match *state {
            MovementState::Slide => {
                if !grounded {
                    timer.transition(&mut state, MovementState::Air);
                } else if !crouching || speed < tuning.slide_end_speed {
                    timer.transition(&mut state, MovementState::Ground);
                }
            }
            MovementState::Ground | MovementState::Air
                if grounded && crouching && speed >= tuning.slide_start_speed =>
            {
                let landing = slide.grounded_ticks == 1;
                // Boost only slides started on the ground, so slide-hops can't stack boosts.
                if !landing && slide.since_boost >= tuning.slide_boost_cooldown {
                    velocity.0 += horizontal / speed * tuning.slide_boost;
                    slide.since_boost = 0.0;
                }
                timer.transition(&mut state, MovementState::Slide);
            }
            _ => {}
        }

        // Sliding always uses the crouched (shorter) collider, even from the slide button.
        if *state == MovementState::Slide {
            input.crouched = true;
        }
    }
}

/// Set Ahoy's ground friction/accel for the current state (slide values while sliding), and add
/// slope gravity while sliding.
fn apply_slide_physics(
    time: Res<Time>,
    tuning: Res<MovementTuning>,
    default_friction: Res<DefaultFriction>,
    mut players: Query<
        (
            &MovementState,
            &mut CharacterController,
            &mut LinearVelocity,
            &CharacterControllerState,
        ),
        With<Player>,
    >,
) {
    for (state, mut controller, mut velocity, kcc) in &mut players {
        let (friction, accel) = if *state == MovementState::Slide {
            (tuning.slide_friction_hz, tuning.slide_steer_hz)
        } else {
            (tuning.friction_hz, tuning.acceleration_hz)
        };
        // Ahoy scales friction by the surface's Avian friction; undo that for normal ground.
        let friction = friction / default_friction.dynamic_coefficient.max(f32::EPSILON);
        // Only write on change, so we don't trip change detection every tick.
        if controller.friction_hz != friction || controller.acceleration_hz != accel {
            controller.friction_hz = friction;
            controller.acceleration_hz = accel;
        }

        if *state == MovementState::Slide
            && let Some(ground) = kcc.grounded
        {
            // Gravity along the ground plane. Ahoy keeps grounded velocity horizontal, so only
            // the horizontal part matters: zero on flat ground, downhill on slopes.
            let normal = ground.normal1.normalize_or_zero();
            let gravity = Vec3::NEG_Y * controller.gravity * tuning.slide_slope_gravity;
            let along_slope = gravity - normal * gravity.dot(normal);
            velocity.0 += along_slope.with_y(0.0) * time.delta_secs();
        }
    }
}

/// Jumping or running off a ledge ends the slide (after Ahoy moved us this tick).
fn leave_slide_when_airborne(
    mut players: Query<
        (
            &mut MovementState,
            &mut StateTimer,
            &CharacterControllerState,
        ),
        With<Player>,
    >,
) {
    for (mut state, mut timer, kcc) in &mut players {
        if *state == MovementState::Slide && kcc.grounded.is_none() {
            timer.transition(&mut state, MovementState::Air);
        }
    }
}
