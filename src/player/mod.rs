//! The player: spawning, input bindings, cursor handling and the movement state machine.

use avian3d::prelude::*;
use bevy::{
    prelude::*,
    window::{CursorGrabMode, CursorOptions},
};
use bevy_ahoy::prelude::*;
use bevy_enhanced_input::prelude::*;

use crate::tuning::MovementTuning;

pub mod state;

pub use state::{MovementState, StateTimer};

pub(super) fn plugin(app: &mut App) {
    app.add_plugins(state::plugin)
        .add_input_context::<PlayerInput>()
        .add_systems(Startup, spawn_player)
        .add_systems(Update, toggle_ui_mode);
}

/// Marker for the player entity. Also the Enhanced Input context for on-foot controls.
#[derive(Component, Default)]
pub struct Player;

/// Enhanced Input context holding all player actions. We deactivate it while the tuning UI
/// has the mouse, so dragging a slider doesn't also spin the camera.
#[derive(Component, Default)]
pub struct PlayerInput;

const SPAWN_POINT: Vec3 = vec3(0.0, 2.0, 0.0);

fn spawn_player(mut commands: Commands, tuning: Res<MovementTuning>) {
    let mut controller = CharacterController::default();
    tuning.apply_to(&mut controller);

    let player = commands
        .spawn((
            Name::new("Player"),
            Player,
            MovementState::default(),
            controller,
            // Ahoy's docs: the KCC behaves best with a cylinder. 0.4 m radius, 1.8 m tall.
            Collider::cylinder(0.4, 1.8),
            Transform::from_translation(SPAWN_POINT),
            PlayerInput,
            // Start in UI mode (cursor free). Click in the world to take control.
            ContextActivity::<PlayerInput>::INACTIVE,
            actions!(PlayerInput[
                (
                    Action::<Movement>::new(),
                    DeadZone::default(),
                    Bindings::spawn((Cardinal::wasd_keys(), Axial::left_stick())),
                ),
                (
                    Action::<Jump>::new(),
                    bindings![KeyCode::Space, GamepadButton::South],
                ),
                (
                    // Ahoy's crouch. Your slide will most likely start from this input.
                    Action::<Crouch>::new(),
                    bindings![KeyCode::ControlLeft, KeyCode::KeyC, GamepadButton::East],
                ),
                (
                    Action::<RotateCamera>::new(),
                    Bindings::spawn((
                        Spawn((Binding::mouse_motion(), Scale::splat(0.07))),
                        Axial::right_stick().with((Scale::splat(4.0), DeadZone::default())),
                    )),
                ),
            ]),
            // Ahoy also has Mantle, Crane, Climbdown and Tac actions. They stay unbound, so
            // Ahoy's own versions never trigger and don't fight the systems you'll write.
        ))
        .id();

    // Ahoy's first-person camera: follows the player at eye height, with step smoothing.
    commands.spawn((
        Name::new("Player Camera"),
        Camera3d::default(),
        CharacterControllerCameraOf::new(player),
        Projection::Perspective(PerspectiveProjection {
            fov: 100.0_f32.to_radians(),
            ..default()
        }),
    ));
}

/// Tab or Escape toggles between "play" (cursor locked, player input on) and
/// "UI" (cursor free for the tuning window, player input off). Click to go back to play.
fn toggle_ui_mode(
    keys: Res<ButtonInput<KeyCode>>,
    mouse: Res<ButtonInput<MouseButton>>,
    mut cursor: Single<&mut CursorOptions>,
    mut egui: bevy_egui::EguiContexts,
    player: Single<Entity, With<PlayerInput>>,
    mut commands: Commands,
) -> Result {
    let playing = cursor.grab_mode != CursorGrabMode::None;
    let over_ui = egui.ctx_mut()?.is_pointer_over_egui();
    let toggle = keys.any_just_pressed([KeyCode::Tab, KeyCode::Escape]);
    let click_in_world = !playing && mouse.just_pressed(MouseButton::Left) && !over_ui;

    let play = if toggle {
        !playing
    } else if click_in_world {
        true
    } else {
        return Ok(());
    };

    cursor.grab_mode = if play {
        CursorGrabMode::Locked
    } else {
        CursorGrabMode::None
    };
    cursor.visible = !play;
    commands
        .entity(*player)
        .insert(ContextActivity::<PlayerInput>::new(play));
    Ok(())
}
