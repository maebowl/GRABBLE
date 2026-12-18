//! Player movement state machine.
//!
//! # Rules this module is built around
//!
//! 1. **Exactly one state at a time**, stored in the [`MovementState`] component. Every state
//!    system checks the current state first and does nothing otherwise, so states can't fight.
//! 2. **Velocity is never owned by a state.** The one source of truth is Avian's
//!    [`LinearVelocity`] on the player. Changing state never writes velocity, so momentum carries
//!    across every transition (grapple -> slide -> jump, wallrun -> jump, ...) for free. A state
//!    that wants a different feel *adds to* or *redirects* velocity; it never resets it.
//! 3. **Fixed order inside each physics tick** (`FixedPostUpdate`):
//!
//!    ```text
//!    PlayerSystems::PreMove    decide transitions from input; set up Ahoy for this tick
//!    AhoySystems::MoveCharacters    Ahoy: friction, accel, gravity, jump, move-and-slide
//!    PlayerSystems::PostMove   read Ahoy's result (grounded?), then velocity overrides
//!    PhysicsSystems::First...  Avian solver (it does not move the kinematic player)
//!    ```
//!
//!    Ahoy is kinematic: it integrates position itself from `LinearVelocity`. Anything that
//!    writes `LinearVelocity` in `PostMove` (the grapple) is what Ahoy starts from next tick.
//!
//! # Grapple: kept open for pull, swing, or hybrid
//!
//! All three are "edit velocity after Ahoy" problems, so they all fit in `PostMove`:
//! - pull:   add acceleration toward the anchor.
//! - swing:  remove the outward radial part of velocity when the rope is taut (a velocity-level
//!   rope constraint). Prefer this over teleporting the transform, which can tunnel through walls
//!   because it skips Ahoy's move-and-slide.
//! - hybrid: both, weighted.
//!
//! While grappling, Ahoy still runs (gravity, collisions, air control). If Ahoy's ground friction
//! or snapping gets in the way, tweak `CharacterController` in `PreMove` for that tick instead of
//! skipping Ahoy, so collisions keep working. To leave the ground, give the player upward speed
//! above `CharacterController::unground_speed`.

use avian3d::prelude::*;
use bevy::prelude::*;
use bevy_ahoy::prelude::*;

use super::Player;

pub(super) fn plugin(app: &mut App) {
    app.configure_sets(
        FixedPostUpdate,
        (
            PlayerSystems::PreMove.before(AhoySystems::MoveCharacters),
            PlayerSystems::PostMove
                .after(AhoySystems::MoveCharacters)
                .before(PhysicsSystems::First),
        ),
    )
    .add_systems(
        FixedPostUpdate,
        (
            tick_time_in_state.in_set(PlayerSystems::PreMove),
            update_ground_air.in_set(PlayerSystems::PostMove),
        ),
    );
}

/// Where player movement systems go, relative to Ahoy. See the module docs.
#[derive(SystemSet, Debug, Clone, Copy, Hash, PartialEq, Eq)]
pub enum PlayerSystems {
    /// Before Ahoy moves the player: read input, start/stop states, adjust Ahoy's config.
    PreMove,
    /// After Ahoy moved the player: react to its result and apply velocity overrides (grapple).
    PostMove,
}

/// What the player is doing right now.
#[derive(Component, Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Reflect)]
#[reflect(Component)]
#[require(StateTimer)]
pub enum MovementState {
    /// On the ground, Ahoy's normal walking.
    Ground,
    /// Airborne, Ahoy's normal air control.
    #[default]
    Air,
    Slide,
    Grapple,
    Wallrun,
    Mantle,
}

impl MovementState {
    /// Ground and Air come straight from Ahoy's grounded check. Every other state is entered
    /// and exited by its own system, and Ahoy's grounded check must not override it.
    pub fn is_basic(self) -> bool {
        matches!(self, Self::Ground | Self::Air)
    }
}

/// Bookkeeping for the state machine. Change state only through [`StateTimer::transition`] so
/// `previous` and `time_in_state` stay correct, and velocity is left alone.
#[derive(Component, Debug, Default, Reflect)]
#[reflect(Component)]
pub struct StateTimer {
    pub previous: MovementState,
    /// Seconds spent in the current state.
    pub time_in_state: f32,
}

impl StateTimer {
    pub fn transition(&mut self, state: &mut MovementState, to: MovementState) {
        if *state == to {
            return;
        }
        debug!("movement state {:?} -> {:?}", *state, to);
        self.previous = *state;
        self.time_in_state = 0.0;
        *state = to;
    }
}

fn tick_time_in_state(time: Res<Time>, mut timers: Query<&mut StateTimer, With<Player>>) {
    for mut timer in &mut timers {
        timer.time_in_state += time.delta_secs();
    }
}

/// Ground <-> Air from Ahoy's grounded result. Leaves every other state alone.
fn update_ground_air(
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
        if !state.is_basic() {
            continue;
        }
        let next = if kcc.grounded.is_some() {
            MovementState::Ground
        } else {
            MovementState::Air
        };
        timer.transition(&mut state, next);
    }
}
