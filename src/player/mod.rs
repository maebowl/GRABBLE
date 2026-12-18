//! The player: spawning, input bindings, cursor handling and the movement state machine.

use avian3d::prelude::*;
use bevy::{
    prelude::*,
    window::{CursorGrabMode, CursorOptions},
};
use bevy_ahoy::prelude::*;
use bevy_enhanced_input::prelude::*;

use crate::tuning::{MovementTuning, UNIT};

pub mod air;
pub mod jump;
pub mod look;
pub mod slide;
pub mod state;
pub mod wallrun;

pub use state::{MovementState, PlayerSystems, StateTimer};

pub(super) fn plugin(app: &mut App) {
    app.add_plugins((
        state::plugin,
        look::plugin,
        jump::plugin,
        slide::plugin,
        air::plugin,
        wallrun::plugin,
    ))
    .add_input_context::<PlayerInput>()
    .add_systems(Startup, (spawn_player, lock_cursor_on_start))
    .add_systems(Update, (toggle_ui_mode, log_gamepad_connections));
}

/// Marker for the player entity.
#[derive(Component, Default)]
pub struct Player;

/// Enhanced Input context holding all player actions. We deactivate it while the tuning UI
/// has the mouse, so dragging a slider doesn't also spin the camera.
#[derive(Component, Default)]
pub struct PlayerInput;

const SPAWN_POINT: Vec3 = vec3(0.0, 2.0, 0.0);

// Player body, from Titanfall 2's pilot (`pilot_mp.set`, 1 unit = 1 inch): standing hull
// 32 x 32 x 72 units, crouched/sliding hull 47 units tall. Eye heights are in `MovementTuning`.
/// Collider radius (16 u).
pub const PLAYER_RADIUS: f32 = 16.0 * UNIT;
/// Standing collider height (72 u = 1.83 m).
pub const PLAYER_HEIGHT: f32 = 72.0 * UNIT;
/// Crouched and sliding collider height (47 u = 1.19 m). Ahoy builds the crouch collider once
/// at spawn, so this isn't a live slider.
pub const CROUCH_HEIGHT: f32 = 47.0 * UNIT;

fn spawn_player(mut commands: Commands, tuning: Res<MovementTuning>) {
    let mut controller = CharacterController::default();
    tuning.apply_to(&mut controller);
    controller.crouch_height = CROUCH_HEIGHT;

    let player = commands
        .spawn((
            Name::new("Player"),
            Player,
            MovementState::default(),
            jump::LandingGate::default(),
            slide::SlideState::default(),
            look::TurnRamp::default(),
            look::MoveStickRange::default(),
            controller,
            // Ahoy's docs: the KCC behaves best with a cylinder.
            Collider::cylinder(PLAYER_RADIUS, PLAYER_HEIGHT),
            Transform::from_translation(SPAWN_POINT),
            PlayerInput,
            // Start in play mode, so a controller works right away with no click needed.
            // `lock_cursor_on_start` locks the mouse to match.
            actions!(PlayerInput[
                (
                    // Keyboard only. The left stick goes through `look::StickMove` so it gets
                    // the same per-direction calibration as the right stick.
                    Action::<Movement>::new(),
                    DeadZone::default(),
                    Bindings::spawn(Cardinal::wasd_keys()),
                ),
                (
                    // `Press` fires once per button press. Without a condition the action
                    // fires every frame while held, and Ahoy treats each fire as a fresh jump:
                    // holding auto-hops, so you never stay grounded long enough for ground
                    // accel or friction, and the buffered input jumps again after release.
                    // Ahoy's own playground example binds Jump the same way.
                    Action::<Jump>::new(),
                    bevy_enhanced_input::prelude::Press::default(),
                    bindings![KeyCode::Space, GamepadButton::South],
                ),
                (
                    // Plain crouch: click the right stick. On keyboard, crouch also slides.
                    Action::<Crouch>::new(),
                    bindings![KeyCode::ControlLeft, KeyCode::KeyC, GamepadButton::RightThumb],
                ),
                (
                    // Dedicated slide: the right trigger (ZR on a Switch Pro, RT on Xbox, R2 on
                    // PlayStation; Bevy calls it RightTrigger2). Analog triggers count as held
                    // past half-pull; ZR is digital. Only slides, never a plain crouch.
                    Action::<slide::SlideButton>::new(),
                    bindings![GamepadButton::RightTrigger2],
                ),
                (
                    // Mouse only. Ahoy adds this value to the camera as degrees per event,
                    // which is right for mouse deltas but frame-rate dependent for a stick.
                    Action::<RotateCamera>::new(),
                    Bindings::spawn(Spawn((Binding::mouse_motion(), Scale::splat(0.07)))),
                ),
                (
                    // Right stick look, handled by `look.rs` with time scaling, a radial dead
                    // zone and a response curve, all tunable in `MovementTuning`.
                    Action::<look::StickLook>::new(),
                    Bindings::spawn(Axial::right_stick()),
                ),
                (
                    Action::<look::StickMove>::new(),
                    Bindings::spawn(Axial::left_stick()),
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

/// Start (gamepad), Tab or Escape toggles between "play" (cursor locked, player input on) and
/// "UI" (cursor free for the tuning window, player input off). A click in the world also plays.
///
/// This reads raw input instead of an Enhanced Input action on purpose: `PlayerInput` is
/// switched off in UI mode, so an action in it couldn't switch it back on.
fn toggle_ui_mode(
    keys: Res<ButtonInput<KeyCode>>,
    mouse: Res<ButtonInput<MouseButton>>,
    gamepads: Query<&Gamepad>,
    mut cursor: Single<&mut CursorOptions>,
    mut egui: bevy_egui::EguiContexts,
    player: Single<Entity, With<PlayerInput>>,
    mut commands: Commands,
) -> Result {
    let playing = cursor.grab_mode != CursorGrabMode::None;
    let over_ui = egui.ctx_mut()?.is_pointer_over_egui();
    let toggle = keys.any_just_pressed([KeyCode::Tab, KeyCode::Escape])
        || gamepads
            .iter()
            .any(|pad| pad.just_pressed(GamepadButton::Start));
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

fn lock_cursor_on_start(mut cursor: Single<&mut CursorOptions>) {
    cursor.grab_mode = CursorGrabMode::Locked;
    cursor.visible = false;
}

/// Prints controller connects/disconnects to the terminal, to check the OS sees the pad.
fn log_gamepad_connections(
    mut events: MessageReader<bevy::input::gamepad::GamepadConnectionEvent>,
) {
    for event in events.read() {
        match &event.connection {
            bevy::input::gamepad::GamepadConnection::Connected { name, .. } => {
                info!("gamepad connected: {name}")
            }
            bevy::input::gamepad::GamepadConnection::Disconnected => info!("gamepad disconnected"),
        }
    }
}
