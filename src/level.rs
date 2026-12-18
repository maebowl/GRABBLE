//! Picks the level to play: a Blender glTF map if one was passed on the command line,
//! otherwise the built-in greybox test level made of primitive meshes.
//!
//! ```sh
//! cargo run                              # primitive test level
//! cargo run -- --map maps/example.glb    # glTF map, path relative to assets/
//! ```

use avian3d::prelude::*;
use bevy::prelude::*;

use crate::map::{Grappleable, Wallrunnable};

pub(super) fn plugin(app: &mut App) {
    app.add_systems(Startup, (spawn_level, spawn_light));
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

fn spawn_level(
    mut commands: Commands,
    asset_server: Res<AssetServer>,
    meshes: ResMut<Assets<Mesh>>,
    materials: ResMut<Assets<StandardMaterial>>,
) {
    match map_arg() {
        Some(path) => crate::map::spawn_map(&mut commands, &asset_server, &path),
        None => spawn_test_level(commands, meshes, materials),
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
    mut commands: Commands,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
) {
    let floor_mat = materials.add(Color::srgb(0.35, 0.37, 0.40));
    let block_mat = materials.add(Color::srgb(0.75, 0.55, 0.30));
    let wall_mat = materials.add(Color::srgb(0.30, 0.50, 0.70));
    let pillar_mat = materials.add(Color::srgb(0.60, 0.30, 0.35));

    // A static box: mesh and collider built from the same full extents so they always match.
    let mut cuboid = |size: Vec3, transform: Transform, material: &Handle<StandardMaterial>| {
        commands.spawn((
            Mesh3d(meshes.add(Cuboid::from_size(size))),
            MeshMaterial3d(material.clone()),
            transform,
            RigidBody::Static,
            Collider::cuboid(size.x, size.y, size.z),
            // Same default as glTF maps: every surface is wallrunnable and grappleable.
            Wallrunnable,
            Grappleable,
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
            Mesh3d(pillar_mesh.clone()),
            MeshMaterial3d(pillar_mat.clone()),
            Transform::from_xyz(x, pillar_height * 0.5, z),
            RigidBody::Static,
            Collider::cylinder(pillar_radius, pillar_height),
            Wallrunnable,
            Grappleable,
        ));
    }
}
