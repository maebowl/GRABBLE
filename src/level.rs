//! Which level is loaded: the built-in greybox test level or a Blender glTF map.
//!
//! The choice lives in the [`CurrentLevel`] resource. Changing it (the Maps window does) despawns
//! the old level, spawns the new one and puts the player back at the spawn point, without a
//! restart. The last choice is saved to `level.ron` and loaded on the next start.
//!
//! ```sh
//! cargo run                              # last level you picked (test level the first time)
//! cargo run -- --map maps/example.glb    # force a glTF map, path relative to assets/
//! ```

use avian3d::prelude::*;
use bevy::prelude::*;
use serde::{Deserialize, Serialize};

use crate::player::Player;

pub(super) fn plugin(app: &mut App) {
    app.insert_resource(startup_level())
        .add_systems(Startup, spawn_light)
        .add_systems(Update, switch_level);
}

/// Saved next to where you run the game, like `controls.ron`. Git ignores it.
const SAVE_PATH: &str = "level.ron";

/// Where the player goes before a map's `spawn` object (if any) moves them. Same as the player's
/// own spawn point.
pub const DEFAULT_SPAWN: Vec3 = vec3(0.0, 2.0, 0.0);

/// The level to play. Change it to switch levels.
#[derive(Resource, Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum CurrentLevel {
    /// The primitive greybox level in this file.
    TestLevel,
    /// A glTF map, path relative to `assets/` (e.g. `maps/blockout_01.glb`).
    Map(String),
}

impl CurrentLevel {
    pub fn label(&self) -> &str {
        match self {
            Self::TestLevel => "Test level (built in)",
            Self::Map(path) => path.strip_prefix("maps/").unwrap_or(path),
        }
    }
}

/// Root entity of whatever level is loaded. Despawning it removes the whole level.
#[derive(Component, Default)]
pub struct LevelRoot;

/// `--map` on the command line wins, then the saved choice, then the test level.
fn startup_level() -> CurrentLevel {
    if let Some(path) = map_arg() {
        return CurrentLevel::Map(path);
    }
    std::fs::read_to_string(SAVE_PATH)
        .ok()
        .and_then(|text| ron::from_str(&text).ok())
        .unwrap_or(CurrentLevel::TestLevel)
}

/// The value after `--map`, if any.
fn map_arg() -> Option<String> {
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        if arg == "--map" {
            return args.next();
        }
        if let Some(path) = arg.strip_prefix("--map=") {
            return Some(path.to_owned());
        }
    }
    None
}

/// Runs on the first frame and whenever `CurrentLevel` changes.
fn switch_level(
    level: Res<CurrentLevel>,
    mut commands: Commands,
    asset_server: Res<AssetServer>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    old_roots: Query<Entity, With<LevelRoot>>,
    mut player: Query<(&mut Transform, Option<&mut LinearVelocity>), With<Player>>,
    mut previous: Local<Option<CurrentLevel>>,
) {
    if !level.is_changed() {
        return;
    }
    let same_as_before = previous.as_ref() == Some(&*level);
    *previous = Some(level.clone());

    match &*level {
        // Same map picked again: read the file from disk again so a fresh Blender export shows
        // up. Bevy respawns the loaded map in place when the reload finishes, and the map's
        // ready handler runs again (colliders, tags, spawn point).
        CurrentLevel::Map(path) if same_as_before && !old_roots.is_empty() => {
            asset_server.reload(path.clone());
        }
        _ => {
            for root in &old_roots {
                commands.entity(root).despawn();
            }
            match &*level {
                CurrentLevel::TestLevel => {
                    spawn_test_level(&mut commands, &mut meshes, &mut materials)
                }
                CurrentLevel::Map(path) => {
                    crate::map::spawn_map(&mut commands, &asset_server, path)
                }
            }
        }
    }

    // Back to the start, standing still. A map's `spawn` object moves the player again once
    // the map has loaded.
    for (mut transform, velocity) in &mut player {
        transform.translation = DEFAULT_SPAWN;
        if let Some(mut velocity) = velocity {
            velocity.0 = Vec3::ZERO;
        }
    }

    if !level.is_added() {
        match ron::ser::to_string_pretty(&*level, default()) {
            Ok(text) => {
                if let Err(err) = std::fs::write(SAVE_PATH, text) {
                    warn!("couldn't save {SAVE_PATH}: {err}");
                }
            }
            Err(err) => warn!("couldn't serialize level choice: {err}"),
        }
    }
}

/// Sun light, shared by every level. Maps can add their own lights on top.
fn spawn_light(mut commands: Commands) {
    commands.spawn((
        DirectionalLight {
            shadow_maps_enabled: true,
            illuminance: 8_000.0,
            ..default()
        },
        Transform::from_xyz(0.0, 1.0, 0.0).looking_at(vec3(-1.0, -2.0, -1.5), Vec3::Y),
    ));
}

/// Greybox test level: primitive meshes with matching static Avian colliders.
fn spawn_test_level(
    commands: &mut Commands,
    meshes: &mut Assets<Mesh>,
    materials: &mut Assets<StandardMaterial>,
) {
    // Everything hangs off one root so switching levels can despawn it in one go.
    let root = commands
        .spawn((
            Name::new("Test level"),
            LevelRoot,
            Transform::default(),
            Visibility::default(),
        ))
        .id();

    let floor_mat = materials.add(Color::srgb(0.35, 0.37, 0.40));
    let block_mat = materials.add(Color::srgb(0.75, 0.55, 0.30));
    let wall_mat = materials.add(Color::srgb(0.30, 0.50, 0.70));
    let pillar_mat = materials.add(Color::srgb(0.60, 0.30, 0.35));

    // A static box: mesh and collider built from the same full extents so they always match.
    let mut cuboid = |size: Vec3, transform: Transform, material: &Handle<StandardMaterial>| {
        commands.spawn((
            ChildOf(root),
            Mesh3d(meshes.add(Cuboid::from_size(size))),
            MeshMaterial3d(material.clone()),
            transform,
            RigidBody::Static,
            Collider::cuboid(size.x, size.y, size.z),
        ));
    };

    // Floor: 200 x 200 m, top surface at y = 0.
    cuboid(
        vec3(200.0, 1.0, 200.0),
        Transform::from_xyz(0.0, -0.5, 0.0),
        &floor_mat,
    );

    // Ramp: 20 degrees, for testing slides that pick up speed downhill.
    let ramp_angle = 20.0_f32.to_radians();
    let ramp_len = 16.0;
    cuboid(
        vec3(6.0, 0.5, ramp_len),
        Transform::from_xyz(-12.0, ramp_len * 0.5 * ramp_angle.sin() - 0.25, -10.0)
            .with_rotation(Quat::from_rotation_x(ramp_angle)),
        &block_mat,
    );

    // Ledges: one at Ahoy's default mantle height (1 m) and one you have to climb (2.2 m).
    cuboid(
        vec3(6.0, 1.0, 4.0),
        Transform::from_xyz(4.0, 0.5, -12.0),
        &block_mat,
    );
    cuboid(
        vec3(6.0, 2.2, 4.0),
        Transform::from_xyz(12.0, 1.1, -12.0),
        &block_mat,
    );

    // Long wall for wallruns: 60 m long, 6 m tall.
    cuboid(
        vec3(1.0, 6.0, 60.0),
        Transform::from_xyz(24.0, 3.0, -30.0),
        &wall_mat,
    );

    // Tall pillars: grapple anchors and swing-around obstacles.
    let pillar_height = 20.0;
    let pillar_radius = 1.0;
    let pillar_mesh = meshes.add(Cylinder::new(pillar_radius, pillar_height));
    for (x, z) in [(-20.0, -40.0), (0.0, -50.0), (-10.0, -70.0), (10.0, -80.0)] {
        commands.spawn((
            ChildOf(root),
            Mesh3d(pillar_mesh.clone()),
            MeshMaterial3d(pillar_mat.clone()),
            Transform::from_xyz(x, pillar_height * 0.5, z),
            RigidBody::Static,
            Collider::cylinder(pillar_radius, pillar_height),
        ));
    }
}
