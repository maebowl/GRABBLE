//! Rebindable controls, saved to `controls.ron`.
//!
//! Follows bevy_enhanced_input 0.26's own `keybinding_menu` example: the bindings live in a
//! serde resource ([`ControlSettings`]), and when it changes we despawn the player's actions and
//! spawn them again from the settings (`despawn_related::<Actions<_>>()`). The menu is an egui
//! window next to the tuning window, so it works with the mouse while the cursor is free.
//!
//! Each action has two keyboard/mouse slots and one controller slot. Click a slot, then press
//! the key, mouse button or controller button you want. Esc cancels, right-click clears a slot.
//! A binding already used by another action is moved, not duplicated. Sticks, Start and the mouse
//! look axis aren't rebindable; mouse sensitivity and invert are settings here instead.

use bevy::{
    input::{ButtonState, keyboard::KeyboardInput, mouse::MouseButtonInput},
    prelude::*,
};
use bevy_ahoy::prelude::*;
use bevy_egui::{EguiContexts, EguiPrimaryContextPass, egui};
use bevy_enhanced_input::prelude::*;
use serde::{Deserialize, Serialize};

use crate::player::{PlayerInput, grapple, look, slide};

pub(super) fn plugin(app: &mut App) {
    app.insert_resource(load_controls())
        .init_resource::<Capture>()
        .add_systems(
            Update,
            (capture_binding, (rebuild_player_actions, save_controls))
                .chain()
                .run_if(any_with_component::<PlayerInput>),
        )
        .add_systems(EguiPrimaryContextPass, controls_window);
}

/// Saved next to where you run the game, like `tuning.ron`. Git ignores it.
const SAVE_PATH: &str = "controls.ron";

/// One rebindable action: two keyboard/mouse slots and one controller slot.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Binds {
    pub keys: [Binding; 2],
    pub pad: Binding,
}

impl Binds {
    fn new(key1: impl Into<Binding>, key2: impl Into<Binding>, pad: impl Into<Binding>) -> Self {
        Self {
            keys: [key1.into(), key2.into()],
            pad: pad.into(),
        }
    }

    fn all(self) -> [Binding; 3] {
        [self.keys[0], self.keys[1], self.pad]
    }
}

#[derive(Resource, Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ControlSettings {
    pub forward: Binds,
    pub back: Binds,
    pub left: Binds,
    pub right: Binds,
    pub jump: Binds,
    pub crouch: Binds,
    pub slide: Binds,
    pub grapple: Binds,
    /// Degrees of camera turn per pixel of mouse movement. 0.07 was the old fixed value.
    pub mouse_sensitivity: f32,
    pub mouse_invert_y: bool,
}

impl Default for ControlSettings {
    fn default() -> Self {
        // Keyboard follows Titanfall 2 / Apex PC defaults (WASD, Space jump, Ctrl or C crouch,
        // which also slides when running). Controller: jump on the bottom face button, slide on
        // the right trigger (ZR / RT / R2), plain crouch on clicking the right stick.
        Self {
            forward: Binds::new(KeyCode::KeyW, KeyCode::ArrowUp, Binding::None),
            back: Binds::new(KeyCode::KeyS, KeyCode::ArrowDown, Binding::None),
            left: Binds::new(KeyCode::KeyA, KeyCode::ArrowLeft, Binding::None),
            right: Binds::new(KeyCode::KeyD, KeyCode::ArrowRight, Binding::None),
            jump: Binds::new(KeyCode::Space, Binding::None, GamepadButton::South),
            crouch: Binds::new(
                KeyCode::ControlLeft,
                KeyCode::KeyC,
                GamepadButton::RightThumb,
            ),
            slide: Binds::new(Binding::None, Binding::None, GamepadButton::RightTrigger2),
            // Grapple on the left trigger (ZL / LT / L2), the free trigger opposite slide. Mouse:
            // right button, plus Q (Titanfall 2's PC tactical key).
            grapple: Binds::new(MouseButton::Right, KeyCode::KeyQ, GamepadButton::LeftTrigger2),
            mouse_sensitivity: 0.07,
            mouse_invert_y: false,
        }
    }
}

/// The rows of the menu, in order: label and field.
const ROWS: [(&str, Field); 8] = [
    ("Forward", Field::Forward),
    ("Back", Field::Back),
    ("Left", Field::Left),
    ("Right", Field::Right),
    ("Jump", Field::Jump),
    ("Crouch (slides when running)", Field::Crouch),
    ("Slide", Field::Slide),
    ("Grapple (hold)", Field::Grapple),
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Field {
    Forward,
    Back,
    Left,
    Right,
    Jump,
    Crouch,
    Slide,
    Grapple,
}

impl ControlSettings {
    fn binds_mut(&mut self, field: Field) -> &mut Binds {
        match field {
            Field::Forward => &mut self.forward,
            Field::Back => &mut self.back,
            Field::Left => &mut self.left,
            Field::Right => &mut self.right,
            Field::Jump => &mut self.jump,
            Field::Crouch => &mut self.crouch,
            Field::Slide => &mut self.slide,
            Field::Grapple => &mut self.grapple,
        }
    }

    /// Put `binding` in one slot, clearing it from anywhere else it was used.
    fn assign(&mut self, field: Field, slot: Slot, binding: Binding) {
        for (_, other) in ROWS {
            let binds = self.binds_mut(other);
            for key in &mut binds.keys {
                if *key == binding {
                    *key = Binding::None;
                }
            }
            if binds.pad == binding {
                binds.pad = Binding::None;
            }
        }
        *self.binds_mut(field).slot_mut(slot) = binding;
    }

    /// The player's input actions, built from these settings. Spawned on the player at startup
    /// and again whenever a binding changes.
    pub fn player_actions(&self) -> impl Bundle {
        let look_y = if self.mouse_invert_y { -1.0 } else { 1.0 };
        let mouse_scale = Vec3::new(1.0, look_y, 1.0) * self.mouse_sensitivity;
        actions!(PlayerInput[
            (
                // Keyboard only. The left stick goes through `look::StickMove` so it gets
                // per-direction calibration.
                Action::<Movement>::new(),
                DeadZone::default(),
                Bindings::spawn((
                    Cardinal {
                        north: self.forward.keys[0],
                        east: self.right.keys[0],
                        south: self.back.keys[0],
                        west: self.left.keys[0],
                    },
                    Cardinal {
                        north: self.forward.keys[1],
                        east: self.right.keys[1],
                        south: self.back.keys[1],
                        west: self.left.keys[1],
                    },
                )),
            ),
            (
                // `Press` fires once per press. Without it the action fires every frame while
                // held and Ahoy treats each as a fresh jump (auto-hop, buffered re-jumps).
                Action::<Jump>::new(),
                bevy_enhanced_input::prelude::Press::default(),
                Bindings::spawn(SpawnIter(self.jump.all().into_iter())),
            ),
            (
                Action::<Crouch>::new(),
                Bindings::spawn(SpawnIter(self.crouch.all().into_iter())),
            ),
            (
                // Dedicated slide: only slides, never a plain crouch.
                Action::<slide::SlideButton>::new(),
                Bindings::spawn(SpawnIter(self.slide.all().into_iter())),
            ),
            (
                // Held: fires on press, stays on the rope until released.
                Action::<grapple::GrappleButton>::new(),
                Bindings::spawn(SpawnIter(self.grapple.all().into_iter())),
            ),
            (
                // Mouse only. Ahoy adds this to the camera as degrees per event.
                Action::<RotateCamera>::new(),
                Bindings::spawn(Spawn((Binding::mouse_motion(), Scale::new(mouse_scale)))),
            ),
            (
                // Right stick look: time-scaled, dead zone and curve in `look.rs`.
                Action::<look::StickLook>::new(),
                Bindings::spawn(Axial::right_stick()),
            ),
            (
                Action::<look::StickMove>::new(),
                Bindings::spawn(Axial::left_stick()),
            ),
        ])
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Slot {
    Key(usize),
    Pad,
}

impl Binds {
    fn slot_mut(&mut self, slot: Slot) -> &mut Binding {
        match slot {
            Slot::Key(i) => &mut self.keys[i],
            Slot::Pad => &mut self.pad,
        }
    }
}

/// The slot waiting for a key or button press, if any. While set, the Tab/Esc/Start play toggle
/// is ignored (see `player::toggle_ui_mode`).
#[derive(Resource, Default)]
pub struct Capture {
    target: Option<(Field, Slot)>,
    /// Frame the capture started, so the click that started it isn't captured.
    started: u32,
}

impl Capture {
    pub fn active(&self) -> bool {
        self.target.is_some()
    }
}

fn load_controls() -> ControlSettings {
    let Ok(text) = std::fs::read_to_string(SAVE_PATH) else {
        return ControlSettings::default();
    };
    ron::from_str(&text).unwrap_or_else(|err| {
        warn!("ignoring {SAVE_PATH}, couldn't read it: {err}");
        ControlSettings::default()
    })
}

fn save_controls(settings: Res<ControlSettings>) {
    if !settings.is_changed() || settings.is_added() {
        return;
    }
    match ron::ser::to_string_pretty(&*settings, default()) {
        Ok(text) => {
            if let Err(err) = std::fs::write(SAVE_PATH, text) {
                warn!("couldn't save {SAVE_PATH}: {err}");
            }
        }
        Err(err) => warn!("couldn't serialize controls: {err}"),
    }
}

fn rebuild_player_actions(
    settings: Res<ControlSettings>,
    player: Single<Entity, With<PlayerInput>>,
    mut commands: Commands,
) {
    if !settings.is_changed() || settings.is_added() {
        return;
    }
    commands
        .entity(*player)
        .despawn_related::<Actions<PlayerInput>>()
        .insert(settings.player_actions());
}

fn capture_binding(
    frame: Res<bevy::diagnostic::FrameCount>,
    mut capture: ResMut<Capture>,
    mut settings: ResMut<ControlSettings>,
    mut keys: MessageReader<KeyboardInput>,
    mut mouse: MessageReader<MouseButtonInput>,
    gamepads: Query<&Gamepad>,
) {
    // Always drain, so presses from before the capture started are never picked up.
    let key = keys
        .read()
        .filter(|e| e.state == ButtonState::Pressed)
        .map(|e| e.key_code)
        .last();
    let button = mouse
        .read()
        .filter(|e| e.state == ButtonState::Pressed)
        .map(|e| e.button)
        .last();
    let Some((field, slot)) = capture.target else {
        return;
    };
    if frame.0 <= capture.started {
        return;
    }
    if key == Some(KeyCode::Escape) {
        capture.target = None;
        return;
    }
    let binding: Option<Binding> = match slot {
        Slot::Key(_) => key.map(Into::into).or(button.map(Into::into)),
        Slot::Pad => gamepads
            .iter()
            .flat_map(|pad| pad.get_just_pressed().copied().collect::<Vec<_>>())
            .find(|b| *b != GamepadButton::Start)
            .map(Into::into),
    };
    if let Some(binding) = binding {
        settings.assign(field, slot, binding);
        capture.target = None;
    }
}

fn controls_window(
    mut contexts: EguiContexts,
    frame: Res<bevy::diagnostic::FrameCount>,
    mut capture: ResMut<Capture>,
    mut settings: ResMut<ControlSettings>,
) -> Result {
    let mut edited = settings.clone();
    egui::Window::new("Controls")
        .default_pos([380.0, 10.0])
        .default_open(false)
        .show(contexts.ctx_mut()?, |ui| {
            ui.label("Click a slot, then press a key or button. Esc cancels, right-click clears.");
            ui.separator();
            egui::Grid::new("binds")
                .num_columns(4)
                .striped(true)
                .show(ui, |ui| {
                    ui.strong("Action");
                    ui.strong("Key");
                    ui.strong("Key 2");
                    ui.strong("Controller");
                    ui.end_row();
                    for (label, field) in ROWS {
                        ui.label(label);
                        for slot in [Slot::Key(0), Slot::Key(1), Slot::Pad] {
                            let is_direction = matches!(
                                field,
                                Field::Forward | Field::Back | Field::Left | Field::Right
                            );
                            if slot == Slot::Pad && is_direction {
                                ui.weak("left stick");
                                continue;
                            }
                            let waiting = capture.target == Some((field, slot));
                            let binding = *edited.binds_mut(field).slot_mut(slot);
                            let text = if waiting {
                                "press…".to_string()
                            } else {
                                binding_label(binding)
                            };
                            let response = ui.add(egui::Button::new(text).selected(waiting));
                            if response.clicked() {
                                capture.target = Some((field, slot));
                                capture.started = frame.0;
                            }
                            if response.secondary_clicked() {
                                *edited.binds_mut(field).slot_mut(slot) = Binding::None;
                            }
                        }
                        ui.end_row();
                    }
                });
            ui.separator();
            ui.horizontal(|ui| {
                ui.label("mouse sensitivity");
                ui.add(
                    egui::Slider::new(&mut edited.mouse_sensitivity, 0.005..=0.5).logarithmic(true),
                );
            });
            ui.checkbox(&mut edited.mouse_invert_y, "invert mouse Y");
            ui.label("Controller look settings are in Movement tuning > Gamepad look.");
            ui.separator();
            if ui.button("Reset controls to defaults").clicked() {
                edited = ControlSettings::default();
                capture.target = None;
            }
        });
    if edited != *settings {
        *settings = edited;
    }
    Ok(())
}

/// Short, readable names. Controller buttons use their position plus Switch / Xbox labels.
fn binding_label(binding: Binding) -> String {
    match binding {
        Binding::None => "—".to_string(),
        Binding::Keyboard { key, .. } => format!("{key:?}")
            .trim_start_matches("Key")
            .trim_start_matches("Digit")
            .to_string(),
        Binding::GamepadButton(button) => match button {
            GamepadButton::South => "B / A (bottom)".into(),
            GamepadButton::East => "A / B (right)".into(),
            GamepadButton::West => "Y / X (left)".into(),
            GamepadButton::North => "X / Y (top)".into(),
            GamepadButton::LeftTrigger => "L / LB".into(),
            GamepadButton::RightTrigger => "R / RB".into(),
            GamepadButton::LeftTrigger2 => "ZL / LT".into(),
            GamepadButton::RightTrigger2 => "ZR / RT".into(),
            GamepadButton::LeftThumb => "L stick click".into(),
            GamepadButton::RightThumb => "R stick click".into(),
            other => format!("{other:?}"),
        },
        other => other.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rebinding_moves_a_key_and_settings_round_trip() {
        let mut settings = ControlSettings::default();
        // Space moves from jump to slide.
        settings.assign(Field::Slide, Slot::Key(0), KeyCode::Space.into());
        assert_eq!(settings.slide.keys[0], KeyCode::Space.into());
        assert_eq!(settings.jump.keys[0], Binding::None);

        let text = ron::ser::to_string_pretty(&settings, default()).unwrap();
        assert_eq!(ron::from_str::<ControlSettings>(&text).unwrap(), settings);
    }
}
