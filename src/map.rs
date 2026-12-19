//! Loads a Blender-exported glTF map (`.glb`) and turns it into a playable level.
//!
//! What happens when a map loads:
//! 1. The `.glb` is spawned as a world asset under one entity with `RigidBody::Static`.
//! 2. When Bevy reports the instance is ready, we walk the glTF node tree once.
//!    Each node's tags come from its Blender object name prefix and its custom properties,
//!    and are inherited by its children (tag an empty, and every mesh under it gets the tag).
//! 3. Every mesh gets an Avian collider built from its triangles (or convex hull)
//!    Every surface is wallrunnable and grappleable; opted-out ones get the `NoWallrun` /
//!    `NoGrapple` markers below.
//! 4. An object named `spawn` (usually an empty) moves the player to its position.
//!
//! The authoring rules for Blender are in `docs/map-authoring.md`. Keep the two in sync.

use avian3d::prelude::*;
use bevy::{gltf::GltfExtras, prelude::*, world_serialization::WorldInstanceReady};

use crate::player::Player;

/// Every surface is wallrunnable unless its collider has this marker. It lives on the collider
/// entity, so a ray or shape cast hit can check it directly: `no_wallrun.contains(hit.entity)`.
#[derive(Component, Reflect, Default, Debug, Clone, Copy)]
#[reflect(Component)]
pub struct NoWallrun;

/// Every surface is grappleable unless its collider has this marker. Same use as `NoWallrun`.
#[derive(Component, Reflect, Default, Debug, Clone, Copy)]
#[reflect(Component)]
pub struct NoGrapple;

/// Marker for the root entity of a loaded glTF map.
#[derive(Component, Reflect, Default, Debug)]
#[reflect(Component)]
pub struct MapRoot;

pub(super) fn plugin(app: &mut App) {
    app.register_type::<(NoWallrun, NoGrapple, MapRoot)>();
}

/// Spawns the map at `path` (relative to `assets/`). Called from `level` when a map was
/// passed on the command line.
pub fn spawn_map(commands: &mut Commands, asset_server: &AssetServer, path: &str) {
    info!("Loading map {path}");
    commands
        .spawn((
            Name::new(format!("Map {path}")),
            MapRoot,
            crate::level::LevelRoot,
            WorldAssetRoot(asset_server.load(GltfAssetLabel::Scene(0).from_asset(path.to_owned()))),
            // Keep the whole glTF file loaded, not just its scene, so `AssetServer::reload`
            // can update this map in place (the map menu's "pick it again to reload").
            MapFile(asset_server.load(path.to_owned())),
            // One static body for the whole map. Colliders on descendant meshes attach to it.
            RigidBody::Static,
        ))
        .observe(on_map_ready);
}

/// Handle to the map's whole glTF file. See `spawn_map`.
#[derive(Component)]
struct MapFile(#[allow(dead_code)] Handle<bevy::gltf::Gltf>);

/// How a mesh gets its collider.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum ColliderKind {
    /// Exact triangle mesh. Right for almost all static level geometry, ramps included.
    #[default]
    Trimesh,
    /// Convex hull around the mesh. Cheaper and smoother for rounded props.
    Convex,
    /// Visual only, no collision (foliage, decals, far background).
    None,
}

/// Tags gathered from one glTF node, merged with its parent's.
#[derive(Clone, Copy, Debug)]
struct NodeTags {
    collider: ColliderKind,
    wallrun: bool,
    grapple: bool,
    /// See-through surface: replaces the mesh's material alpha with this value (0..1).
    /// For Blender shaders the glTF exporter can't translate (Glass, Transparent, Mix Shader).
    opacity: Option<f32>,
    /// Not drawn at all (no shadow either), but still solid. For invisible boundary walls.
    invisible: bool,
}

/// Everything is wallrunnable and grappleable unless tagged otherwise.
impl Default for NodeTags {
    fn default() -> Self {
        Self {
            collider: ColliderKind::Trimesh,
            wallrun: true,
            grapple: true,
            opacity: None,
            invisible: false,
        }
    }
}

impl NodeTags {
    /// Name prefixes, stackable in any order: `nowall_nograpple_Glass` opts out of both.
    /// `wall_` / `grapple_` switch a tag back on under an opted-out parent.
    /// Matching ignores case. Blender's `.001` suffixes are harmless since only prefixes count.
    fn apply_name(&mut self, name: &str) {
        let mut rest = name.to_ascii_lowercase();
        loop {
            let Some((token, tail)) = rest.split_once('_') else {
                break;
            };
            match token {
                "nowall" => self.wallrun = false,
                "nograpple" => self.grapple = false,
                "wall" => self.wallrun = true,
                "grapple" => self.grapple = true,
                "convex" => self.collider = ColliderKind::Convex,
                "nocollide" => self.collider = ColliderKind::None,
                "glass" => self.opacity = Some(GLASS_OPACITY),
                "invisible" => self.invisible = true,
                _ => break,
            }
            rest = tail.to_owned();
        }
    }

    /// Blender custom properties, exported as glTF `extras` (a JSON object).
    /// Properties override prefixes, so `wallrun = 1` can switch an inherited `nowall_` back on.
    fn apply_extras(&mut self, extras: &str) {
        let Ok(serde_json::Value::Object(props)) = serde_json::from_str(extras) else {
            return;
        };
        if let Some(v) = props.get("wallrun") {
            self.wallrun = truthy(v);
        }
        if let Some(v) = props.get("grapple") {
            self.grapple = truthy(v);
        }
        if let Some(v) = props.get("invisible") {
            self.invisible = truthy(v);
        }
        if let Some(v) = props.get("opacity").and_then(|v| v.as_f64()) {
            self.opacity = Some((v as f32).clamp(0.0, 1.0));
        }
        if let Some(v) = props.get("collider").and_then(|v| v.as_str()) {
            match v.to_ascii_lowercase().as_str() {
                "trimesh" => self.collider = ColliderKind::Trimesh,
                "convex" => self.collider = ColliderKind::Convex,
                "none" => self.collider = ColliderKind::None,
                other => warn!("Unknown collider type {other:?} in map, using the inherited one"),
            }
        }
    }
}

/// Opacity for the `glass_` name prefix.
const GLASS_OPACITY: f32 = 0.3;

/// Blender stores checkbox-style props as bools or 0/1 ints depending on how they were made.
fn truthy(v: &serde_json::Value) -> bool {
    match v {
        serde_json::Value::Bool(b) => *b,
        serde_json::Value::Number(n) => n.as_f64().is_some_and(|n| n != 0.0),
        serde_json::Value::String(s) => {
            matches!(s.to_ascii_lowercase().as_str(), "1" | "true" | "yes")
        }
        _ => false,
    }
}

fn on_map_ready(
    ready: On<WorldInstanceReady>,
    mut commands: Commands,
    children: Query<&Children>,
    nodes: Query<(Option<&Name>, Option<&GltfExtras>, Has<Mesh3d>, &Transform), Without<Player>>,
    mesh_handles: Query<&Mesh3d>,
    meshes: Res<Assets<Mesh>>,
    mesh_materials: Query<&MeshMaterial3d<StandardMaterial>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    mut player: Query<(&mut Transform, Option<&mut LinearVelocity>), With<Player>>,
) {
    // Walk the tree, carrying each parent's tags and world transform down to its children.
    // (GlobalTransform isn't propagated yet on the frame the instance becomes ready.)
    let mut stack = vec![(ready.entity, NodeTags::default(), GlobalTransform::IDENTITY)];
    let (mut colliders, mut wallrun, mut grapple) = (0, 0, 0);
    let mut spawn = None;

    while let Some((entity, mut tags, parent_global)) = stack.pop() {
        let Ok((name, extras, is_mesh, local)) = nodes.get(entity) else {
            continue;
        };
        let global = parent_global.mul_transform(*local);

        if let Some(name) = name {
            tags.apply_name(name);
            if name.as_str().eq_ignore_ascii_case("spawn") {
                spawn = Some(global.translation());
            }
        }
        if let Some(extras) = extras {
            tags.apply_extras(&extras.value);
        }

        // In Bevy, each glTF mesh primitive is a child entity of its Blender object's node,
        // so tags set on the object (or any parent of it) reach the mesh here.
        if is_mesh && tags.invisible {
            commands.entity(entity).insert(Visibility::Hidden);
        }

        if is_mesh && let Some(opacity) = tags.opacity {
            // Copy the material so other meshes sharing it stay as they are.
            let mut material = mesh_materials
                .get(entity)
                .ok()
                .and_then(|m| materials.get(&m.0))
                .cloned()
                .unwrap_or_default();
            material.base_color.set_alpha(opacity);
            material.alpha_mode = AlphaMode::Blend;
            commands
                .entity(entity)
                .insert(MeshMaterial3d(materials.add(material)));
        }

        if is_mesh && tags.collider != ColliderKind::None {
            let mut e = commands.entity(entity);
            // Build the collider here rather than through Avian's `ColliderConstructor`: Avian
            // caches those by mesh handle and doesn't notice when a reload changes the mesh,
            // so a re-exported map would keep its old collision shapes.
            let mesh = mesh_handles.get(entity).ok().and_then(|m| meshes.get(&m.0));
            let collider = mesh.and_then(|mesh| match tags.collider {
                ColliderKind::Convex => Collider::convex_hull_from_mesh(mesh),
                _ => Collider::trimesh_from_mesh(mesh),
            });
            match collider {
                Some(collider) => {
                    e.insert(collider);
                }
                None => warn!("Couldn't build a collider for map mesh {entity}"),
            }
            if tags.wallrun {
                wallrun += 1;
            } else {
                e.insert(NoWallrun);
            }
            if tags.grapple {
                grapple += 1;
            } else {
                e.insert(NoGrapple);
            }
            colliders += 1;
        }

        if let Ok(kids) = children.get(entity) {
            stack.extend(kids.iter().map(|kid| (kid, tags, global)));
        }
    }

    info!("Map ready: {colliders} mesh colliders ({wallrun} wallrunnable, {grapple} grappleable)");
    // The `spawn` empty sits on the floor; the player's origin is the middle of its 1.8 m
    // collider, so lift it a little more than half that. Without one, use the default spawn.
    // Either way, place the player again now that the map exists: during a reload the old
    // geometry is gone for a moment and the player may have started falling.
    let start = match spawn {
        Some(pos) => pos + Vec3::Y * 1.0,
        None => {
            warn!("Map has no object named `spawn`, using the default spawn point");
            crate::level::DEFAULT_SPAWN
        }
    };
    for (mut transform, velocity) in &mut player {
        transform.translation = start;
        if let Some(mut velocity) = velocity {
            velocity.0 = Vec3::ZERO;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn everything_is_tagged_by_default() {
        let mut t = NodeTags::default();
        t.apply_name("Floor.003");
        assert!(t.wallrun && t.grapple);
        assert_eq!(t.collider, ColliderKind::Trimesh);
    }

    #[test]
    fn name_prefixes_stack() {
        let mut t = NodeTags::default();
        t.apply_name("NoWall_nograpple_Glass.001");
        assert!(!t.wallrun && !t.grapple);

        let mut t = NodeTags::default();
        t.apply_name("nocollide_Bush");
        assert_eq!(t.collider, ColliderKind::None);

        // A prefix-looking word later in the name is not a tag.
        let mut t = NodeTags::default();
        t.apply_name("Big_nowall_01");
        assert!(t.wallrun);

        // A child can switch a tag back on under an opted-out parent.
        let mut t = NodeTags::default();
        t.apply_name("nowall_Group");
        t.apply_name("wall_Panel");
        assert!(t.wallrun);
    }

    #[test]
    fn extras_override_prefixes() {
        let mut t = NodeTags::default();
        t.apply_name("nowall_Panel");
        t.apply_extras(r#"{"wallrun": 1, "grapple": false, "collider": "convex"}"#);
        assert!(t.wallrun && !t.grapple);
        assert_eq!(t.collider, ColliderKind::Convex);
    }

    #[test]
    fn transparency_tags() {
        let mut t = NodeTags::default();
        t.apply_name("glass_Window");
        assert_eq!(t.opacity, Some(GLASS_OPACITY));
        t.apply_extras(r#"{"opacity": 0.6}"#);
        assert_eq!(t.opacity, Some(0.6));

        let mut t = NodeTags::default();
        t.apply_name("invisible_Boundary");
        assert!(t.invisible && t.wallrun && t.grapple);
        assert_eq!(t.collider, ColliderKind::Trimesh);
        t.apply_extras(r#"{"invisible": false}"#);
        assert!(!t.invisible);
        // Glass still collides and counts for wallrun / grapple.
        assert!(t.wallrun && t.grapple);
        assert_eq!(t.collider, ColliderKind::Trimesh);
    }
}
