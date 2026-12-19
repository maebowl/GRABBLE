//! GRABBLE: first-person movement sandbox.
//!
//! Module map:
//! - `level`:  the current level (test level or glTF map), live switching, saved choice.
//! - `map`:    loads Blender glTF maps, generates colliders, reads surface tags.
//! - `map_menu`: in-game "Maps" window to switch levels (mouse or controller).
//! - `player`: player spawn, input bindings, cursor handling, and the movement state machine.
//! - `sound`:  placeholder movement sounds (footsteps, jump, landing, slide, wind), CC0 clips.
//! - `tuning`: one `MovementTuning` resource, edited live through an egui window.

use avian3d::prelude::*;
use bevy::prelude::*;
use bevy_ahoy::prelude::*;
use bevy_egui::EguiPlugin;
use bevy_enhanced_input::prelude::*;

mod controls;
mod level;
mod map;
mod map_menu;
mod player;
mod sound;
mod tuning;

fn main() -> AppExit {
    App::new()
        .add_plugins((
            DefaultPlugins,
            // Avian: the physics engine. Runs collision detection and the solver in
            // `FixedPostUpdate`. The player is a *kinematic* body, so Avian does not move it,
            // but Ahoy uses Avian's shape casts (move-and-slide) to collide with the world.
            PhysicsPlugins::default(),
            // Enhanced Input: maps raw keys/mouse/gamepad to typed "actions" (Movement, Jump...)
            // grouped in "contexts" (here, `PlayerInput`). Contexts can be switched on and off,
            // which is how we pause player input while the tuning UI has the cursor.
            EnhancedInputPlugin,
            // Ahoy: a Source/Quake-style kinematic character controller (KCC) on top of Avian.
            // It reads Enhanced Input actions, and each fixed tick it applies friction,
            // acceleration, gravity and jumping to `LinearVelocity`, then move-and-slides the
            // collider. Also ships the first-person camera that follows the player.
            AhoyPlugins::default(),
            // egui: immediate-mode debug UI. Used for the live movement tuning window.
            EguiPlugin::default(),
        ))
        .add_plugins((
            controls::plugin,
            level::plugin,
            map::plugin,
            map_menu::plugin,
            player::plugin,
            sound::plugin,
            tuning::plugin,
        ))
        .run()
}
