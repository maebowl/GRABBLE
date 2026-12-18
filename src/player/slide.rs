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
use bevy_ahoy::{CharacterControllerDerivedProps, input::AccumulatedInput, prelude::*};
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
                (
                    apply_slide_jump,
                    glue_slide_to_slope,
                    leave_slide_when_airborne,
                )
                    .chain()
                    .in_set(PlayerSystems::PostMove),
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
    /// Seconds since the last slide *entry* (boosted or not). Apex times the boost cooldown
    /// from entering a slide, so tapping slide every hop can't farm boosts.
    since_boost: f32,
    /// Slide button currently held.
    pub button_held: bool,
    /// Seconds since the player was last in Slide (0 while sliding).
    since_slide: f32,
    /// A jump is pending this tick that counts as a slide-jump.
    boost_jump_pending: bool,
}

impl Default for SlideState {
    fn default() -> Self {
        Self {
            grounded_ticks: 0,
            since_boost: f32::INFINITY,
            button_held: false,
            since_slide: f32::INFINITY,
            boost_jump_pending: false,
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
                // Leaving the ground is handled by `leave_slide_when_airborne`.
                if !crouching || speed < tuning.slide_end_speed {
                    timer.transition(&mut state, MovementState::Ground);
                }
            }
            MovementState::Ground | MovementState::Air
                if grounded && crouching && speed >= tuning.slide_start_speed =>
            {
                // Apex slideboost rules (apexmovement.tech, Fundamental Slide Tech): the boost
                // needs 2 s since you last *entered* a slide, and only tops you up to a cap
                // (400 u/s), so it helps a slide from a run but adds nothing to a fast chain.
                if slide.since_boost >= tuning.slide_boost_cooldown {
                    let boosted =
                        (speed + tuning.slide_boost).min(tuning.slide_boost_cap.max(speed));
                    velocity.0 += horizontal / speed * (boosted - speed);
                }
                slide.since_boost = 0.0;
                timer.transition(&mut state, MovementState::Slide);
            }
            _ => {}
        }

        // Sliding always uses the crouched (shorter) collider, even from the slide button.
        if *state == MovementState::Slide {
            input.crouched = true;
        }

        // After this tick's transitions, so a landing that starts a slide counts as sliding.
        slide.since_slide = if *state == MovementState::Slide {
            0.0
        } else {
            slide.since_slide + time.delta_secs()
        };

        // A jump from the ground while sliding, or just after, is a slide-jump. Ahoy decides
        // whether it actually jumps this tick; `apply_slide_jump` checks after it moved us.
        slide.boost_jump_pending =
            grounded && input.jumped.is_some() && slide.since_slide <= tuning.slide_jump_window;
    }
}

/// Set Ahoy's ground friction/accel for the current state (slide values while sliding), and add
/// slope gravity while sliding.
fn apply_slide_physics(
    time: Res<Time>,
    tuning: Res<MovementTuning>,
    default_friction: Res<DefaultFriction>,
    spatial: SpatialQuery,
    mut players: Query<
        (
            &MovementState,
            &mut CharacterController,
            &mut LinearVelocity,
            &CharacterControllerState,
            &CharacterControllerDerivedProps,
            &Position,
        ),
        With<Player>,
    >,
) {
    for (state, mut controller, mut velocity, kcc, derived, position) in &mut players {
        let sliding = *state == MovementState::Slide;
        let (mut friction, accel) = if sliding {
            (tuning.slide_friction_hz, tuning.slide_steer_hz)
        } else {
            (tuning.friction_hz, tuning.acceleration_hz)
        };

        if sliding
            && let Some(normal) = ground_below(
                &spatial,
                position.0,
                &controller,
                derived,
                kcc,
                SLIDE_GROUND_PROBE,
            )
        {
            // Horizontal downhill direction and slope steepness (sin of the slope angle).
            let downhill = Vec3::new(normal.x, 0.0, normal.z);
            let sin_slope = downhill.length();
            if sin_slope > MIN_SLOPE_SIN {
                let downhill = downhill / sin_slope;
                // Full gravity along the slope (g * sin angle), applied horizontally because Ahoy
                // keeps grounded velocity horizontal and snaps us down the surface. Moving
                // uphill, this is the same force slowing you down.
                let accel_along = controller.gravity * tuning.slide_slope_gravity * sin_slope;
                velocity.0 += downhill * accel_along * time.delta_secs();

                // Apex-style: going downhill cancels slide friction, so speed builds instead of
                // settling at a terminal speed. Scaled by how directly you're heading downhill.
                let heading = velocity.with_y(0.0).normalize_or_zero().dot(downhill);
                if heading > 0.0 {
                    friction *= 1.0 - heading * (1.0 - tuning.slide_downhill_friction_scale);
                }
            }
        }

        // Ahoy scales friction by the surface's Avian friction; undo that for normal ground.
        let friction = friction / default_friction.dynamic_coefficient.max(f32::EPSILON);
        // Only write on change, so we don't trip change detection every tick.
        if controller.friction_hz != friction || controller.acceleration_hz != accel {
            controller.friction_hz = friction;
            controller.acceleration_hz = accel;
        }
    }
}

/// Surface normal of the ground under the player's center, if it's within `extra` meters below
/// their feet. Ahoy's own ground hit can report the cylinder's flat bottom instead of the slope
/// it's resting on, so slopes need this straight-down ray to be seen reliably.
fn ground_below(
    spatial: &SpatialQuery,
    position: Vec3,
    controller: &CharacterController,
    derived: &CharacterControllerDerivedProps,
    kcc: &CharacterControllerState,
    extra: f32,
) -> Option<Vec3> {
    let feet = -derived.pos_to_feet_dist(kcc);
    spatial
        .cast_ray(
            position,
            Dir3::NEG_Y,
            feet + extra,
            true,
            &controller.filter,
        )
        .map(|hit| hit.normal)
        .filter(|normal| normal.y >= controller.min_walk_cos)
}

/// How far below the feet still counts as "on the slope" for a slide. Going fast downhill,
/// Ahoy briefly loses ground contact every few ticks; this keeps the slide going through those.
const SLIDE_GROUND_PROBE: f32 = 0.5;

/// Below about 2 degrees, ground counts as flat (ignores tiny normal noise).
const MIN_SLOPE_SIN: f32 = 0.035;

/// Satisfactory-style boost jump: if Ahoy just jumped us out of (or right after) a slide,
/// multiply horizontal speed and jump speed. Chained slide-hops build speed up to the cap.
fn apply_slide_jump(
    tuning: Res<MovementTuning>,
    mut players: Query<
        (
            &mut SlideState,
            &mut LinearVelocity,
            &CharacterControllerState,
        ),
        With<Player>,
    >,
) {
    for (mut slide, mut velocity, kcc) in &mut players {
        if !std::mem::take(&mut slide.boost_jump_pending) {
            continue;
        }
        // Ahoy jumped if we're airborne and moving up after its move.
        if kcc.grounded.is_some() || velocity.y <= 0.0 {
            continue;
        }
        let horizontal = velocity.with_y(0.0);
        let speed = horizontal.length();
        let boosted = (speed * tuning.slide_jump_speed_mult).min(tuning.slide_jump_speed_cap);
        if boosted > speed {
            velocity.0 = horizontal * (boosted / speed) + Vec3::Y * velocity.y;
        }
        velocity.y *= tuning.slide_jump_height_mult;
    }
}

/// Keep a fast downhill slide on the slope.
///
/// Ahoy keeps grounded velocity horizontal and relies on snapping down after each step. Fast
/// enough down a slope, that snap misses (the flat-bottomed cylinder meets the slope on its
/// edge), and the player launches off the ramp like a ski jump, losing the slide. Source and
/// Titanfall avoid this by moving along the ground plane; here we do the equivalent snap
/// ourselves: if a slide just lost contact, isn't moving up (not a jump), and the slope is
/// within `SLIDE_GROUND_PROBE` below the feet, put the feet back on it.
fn glue_slide_to_slope(
    spatial: SpatialQuery,
    mut players: Query<
        (
            &MovementState,
            &mut Transform,
            &mut LinearVelocity,
            &CharacterControllerState,
            &CharacterController,
            &CharacterControllerDerivedProps,
        ),
        With<Player>,
    >,
) {
    for (state, mut transform, mut velocity, kcc, controller, derived) in &mut players {
        if *state != MovementState::Slide || kcc.grounded.is_some() || velocity.y > 0.5 {
            continue;
        }
        let feet = -derived.pos_to_feet_dist(kcc);
        let Some(hit) = spatial.cast_ray(
            transform.translation,
            Dir3::NEG_Y,
            feet + SLIDE_GROUND_PROBE,
            true,
            &controller.filter,
        ) else {
            continue;
        };
        if hit.normal.y < controller.min_walk_cos {
            continue;
        }
        let gap = hit.distance - feet - controller.move_and_slide.skin_width;
        if gap > 0.0 {
            transform.translation.y -= gap;
        }
        velocity.y = 0.0;
    }
}

/// Jumping or running off a ledge ends the slide (after Ahoy moved us this tick). Briefly
/// losing contact while sliding fast down a slope doesn't: ground still just below the feet and
/// not moving upward means we're still on the slope.
fn leave_slide_when_airborne(
    spatial: SpatialQuery,
    mut players: Query<
        (
            &mut MovementState,
            &mut StateTimer,
            &CharacterControllerState,
            &CharacterController,
            &CharacterControllerDerivedProps,
            &Position,
            &LinearVelocity,
        ),
        With<Player>,
    >,
) {
    for (mut state, mut timer, kcc, controller, derived, position, velocity) in &mut players {
        if *state != MovementState::Slide || kcc.grounded.is_some() {
            continue;
        }
        let jumped = velocity.y > 0.5;
        let on_slope = ground_below(
            &spatial,
            position.0,
            controller,
            derived,
            kcc,
            SLIDE_GROUND_PROBE,
        )
        .is_some();
        if jumped || !on_slope {
            timer.transition(&mut state, MovementState::Air);
        }
    }
}
