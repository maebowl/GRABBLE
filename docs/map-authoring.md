# Making maps in Blender

Maps are built in Blender, exported as one `.glb` file, and dropped into `assets/maps/`.
The game turns every mesh into a collider and reads a few tags you set on the objects.

## 1. Build it

- **Scale: 1 Blender unit = 1 meter.** Blender's default (Metric, Unit Scale 1.0) is right.
  The player is 0.8 m wide and 1.8 m tall; Ahoy steps up ledges under ~1 m without jumping.
- Up is +Z in Blender. The exporter converts it to the game's +Y, so build as usual.
- Use the greybox kit plus plain cubes, ramps and cylinders. Keep collision shapes closed
  (no single-sided planes for floors you can stand on) and avoid paper-thin walls.
- Object scale and rotation are fine to leave un-applied; the game reads them.
- For a detailed art mesh, put a simple low-poly box around it for collision and tag the
  art mesh `nocollide_` (see below). That keeps physics cheap and smooth to run along.

## 2. Tag the objects

Tags go on **objects** (what you see in the Outliner), not on mesh data or materials.
A tag on a parent (an empty or collection-instance parent) applies to every child under it,
so you can parent all the hookable pillars to one empty named `grapple_Pillars`.

### Name prefixes (quick way)

Stack as many as you like at the start of the object name, in any order.
Case doesn't matter, and Blender's `.001` endings are fine.

| Prefix       | Meaning                                                   |
| ------------ | --------------------------------------------------------- |
| `wall_`      | Wallrunnable surface                                      |
| `grapple_`   | The grappling hook can attach here                        |
| `convex_`    | Collider is a convex hull instead of the exact mesh       |
| `nocollide_` | No collider at all (decoration only)                      |

Examples: `wall_LongWall`, `grapple_wall_Tower.003`, `nocollide_Bushes`.

Objects with no prefix still get an exact-mesh collider. They just aren't wallrunnable or hookable.

### Custom properties (same tags, more control)

In **Object Properties > Custom Properties**, add:

| Property   | Type          | Values                                     |
| ---------- | ------------- | ------------------------------------------ |
| `wallrun`  | Bool or Int   | on / 1 = wallrunnable, off / 0 = not        |
| `grapple`  | Bool or Int   | on / 1 = hookable, off / 0 = not            |
| `collider` | String        | `trimesh` (default), `convex`, or `none`    |

Custom properties win over name prefixes, so a child can opt out of a tag it inherits from its
parent (for example `grapple = 0` on one pillar under `grapple_Pillars`).

### Player spawn

Add an **Empty** named exactly `spawn`, standing on the floor where the player should start.
Without one, the player starts at the origin.

## 3. Export

**File > Export > glTF 2.0** with these settings:

- Format: **glTF Binary (.glb)**
- Include > Data: tick **Custom Properties** (otherwise property tags are lost; prefixes still work)
- Include > Limit to: leave off unless you only want the selected objects
- Transform: **+Y Up** on (the default)
- Data > Mesh: **Apply Modifiers** on

Save into the game's `assets/maps/` folder, for example `assets/maps/blockout_01.glb`.

## 4. Play it

```sh
cargo run -- --map maps/blockout_01.glb
```

The path is relative to `assets/`. Plain `cargo run` still loads the built-in primitive test level.
After re-exporting, restart the game to see changes. The console prints how many mesh colliders it
built and warns if there's no `spawn`.

`assets/maps/example.glb` is a tiny sample (floor, wallrun wall, two hookable pillars, a crane tagged
with custom properties, a decoration banner with no collider, and a spawn point) to compare against.

## What the game does with tags (for code)

Tags become marker components on each mesh's collider entity, in `src/map.rs`:
`Wallrunnable` and `Grappleable`. A ray or shape cast hit gives you that entity directly,
so a grapple or wallrun check is `grappleable.contains(hit.entity)`.

## About Skein

[Skein](https://bevy-skein.netlify.app) is a Blender add-on that lets you attach real Bevy components
to objects in Blender. It does support Bevy 0.19 (`bevy_skein` 0.6; 0.7 is for Bevy 0.20).
We're not using it yet because the two tags above don't need it, and it adds a step (running the game
with Bevy Remote so Blender can fetch the component list). It's worth adding once maps need more than
on/off tags, such as per-surface grapple settings, moving platforms or triggers.
