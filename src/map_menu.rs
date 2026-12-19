//! "Maps" window: lists the built-in test level plus every `.glb` / `.gltf` in `assets/maps`,
//! and switches to the one you pick (by setting [`CurrentLevel`]).
//!
//! Mouse: click a map. Controller, while the UI is open (Start): D-pad up/down to highlight,
//! A (bottom button) to load. The folder is rescanned whenever the UI opens, so a freshly
//! exported map shows up without restarting.

use bevy::{
    asset::io::file::FileAssetReader,
    prelude::*,
    window::{CursorGrabMode, CursorOptions},
};
use bevy_egui::{EguiContexts, EguiPrimaryContextPass, egui};

use crate::{controls::Capture, level::CurrentLevel};

pub(super) fn plugin(app: &mut App) {
    app.init_resource::<MapMenu>()
        .add_systems(Update, (rescan_on_open, gamepad_navigation).chain())
        .add_systems(EguiPrimaryContextPass, maps_window);
}

#[derive(Resource, Default)]
struct MapMenu {
    /// Test level first, then maps sorted by name.
    entries: Vec<CurrentLevel>,
    /// Row the controller cursor is on.
    highlighted: usize,
    /// Whether the UI was open last frame, to rescan on open.
    was_open: bool,
}

/// UI mode is "cursor free" (see `player::toggle_ui_mode`).
fn ui_open(cursor: &CursorOptions) -> bool {
    cursor.grab_mode == CursorGrabMode::None
}

fn rescan_on_open(
    mut menu: ResMut<MapMenu>,
    cursor: Single<&CursorOptions>,
    current: Res<CurrentLevel>,
) {
    let open = ui_open(&cursor);
    if open && (!menu.was_open || menu.entries.is_empty()) {
        menu.entries = scan_maps();
        menu.highlighted = menu
            .entries
            .iter()
            .position(|e| *e == *current)
            .unwrap_or(0);
    }
    menu.was_open = open;
}

/// The built-in test level, then `assets/maps/*.glb|gltf` sorted by file name.
fn scan_maps() -> Vec<CurrentLevel> {
    let dir = FileAssetReader::get_base_path().join("assets/maps");
    let mut maps: Vec<String> = std::fs::read_dir(&dir)
        .map(|entries| {
            entries
                .filter_map(|e| e.ok())
                .map(|e| e.file_name().to_string_lossy().into_owned())
                .filter(|name| {
                    let lower = name.to_ascii_lowercase();
                    lower.ends_with(".glb") || lower.ends_with(".gltf")
                })
                .collect()
        })
        .unwrap_or_else(|err| {
            warn!("couldn't list {}: {err}", dir.display());
            Vec::new()
        });
    maps.sort_by_key(|name| name.to_ascii_lowercase());
    std::iter::once(CurrentLevel::TestLevel)
        .chain(
            maps.into_iter()
                .map(|name| CurrentLevel::Map(format!("maps/{name}"))),
        )
        .collect()
}

fn gamepad_navigation(
    mut menu: ResMut<MapMenu>,
    cursor: Single<&CursorOptions>,
    gamepads: Query<&Gamepad>,
    capture: Res<Capture>,
    mut current: ResMut<CurrentLevel>,
) {
    // The controls menu uses controller buttons while it waits for a rebind.
    if !ui_open(&cursor) || capture.active() || menu.entries.is_empty() {
        return;
    }
    let pressed = |button| gamepads.iter().any(|pad| pad.just_pressed(button));
    let count = menu.entries.len();
    if pressed(GamepadButton::DPadDown) {
        menu.highlighted = (menu.highlighted + 1) % count;
    }
    if pressed(GamepadButton::DPadUp) {
        menu.highlighted = (menu.highlighted + count - 1) % count;
    }
    if pressed(GamepadButton::South) {
        let choice = menu.entries[menu.highlighted].clone();
        current.set_if_neq(choice);
    }
}

fn maps_window(
    mut contexts: EguiContexts,
    mut menu: ResMut<MapMenu>,
    cursor: Single<&CursorOptions>,
    mut current: ResMut<CurrentLevel>,
) -> Result {
    if !ui_open(&cursor) {
        return Ok(());
    }
    let mut picked = None;
    egui::Window::new("Maps")
        .default_pos([380.0, 420.0])
        .show(contexts.ctx_mut()?, |ui| {
            ui.label("Click a map, or D-pad + A on a controller.");
            ui.separator();
            for (i, entry) in menu.entries.iter().enumerate() {
                let loaded = *entry == *current;
                let text = if loaded {
                    egui::RichText::new(format!("{}  (loaded)", entry.label())).strong()
                } else {
                    egui::RichText::new(entry.label())
                };
                let row = ui.selectable_label(i == menu.highlighted, text);
                if row.clicked() {
                    picked = Some(i);
                }
                if loaded {
                    row.on_hover_text("Loaded now. Click to reload it from disk.");
                }
            }
            if menu.entries.len() == 1 {
                ui.weak("No .glb files in assets/maps yet.");
            }
        });
    if let Some(i) = picked {
        menu.highlighted = i;
        let choice = menu.entries[i].clone();
        // Picking the loaded map again respawns it.
        if *current == choice {
            current.set_changed();
        } else {
            *current = choice;
        }
    }
    Ok(())
}
