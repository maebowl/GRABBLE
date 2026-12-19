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

**By default, every surface is wallrunnable and grappleable** and gets an exact-mesh collider.
You only tag the exceptions.

Tags go on **objects** (what you see in the Outliner), not on mesh data or materials.
A tag on a parent (an empty) applies to every child under it, so parenting all the glass panels
to one empty named `nograpple_Glass` makes them all unhookable.

### Name prefixes (quick way)

Stack as many as you like at the start of the object name, in any order.
Case doesn't matter, and Blender's `.001` endings are fine.

| Prefix       | Meaning                                                   |
| ------------ | --------------------------------------------------------- |
| `nowall_`    | Can't wallrun on it                                       |
| `nograpple_` | The grappling hook can't attach to it                     |
| `convex_`    | Collider is a convex hull instead of the exact mesh       |
| `nocollide_` | No collider at all (decoration only)                      |
| `glass_`     | See-through (30% opaque), still solid. See *Transparent surfaces* |
| `invisible_` | Not drawn at all, but still solid (boundary walls)        |
| `wall_`, `grapple_` | Switch a tag back on for a child under a `nowall_` / `nograpple_` parent |

Examples: `nograpple_Window`, `nowall_nograpple_Fence.003`, `nocollide_Bushes`.

### Custom properties (same tags, more control)

In **Object Properties > Custom Properties**, add:

| Property   | Type          | Values                                     |
| ---------- | ------------- | ------------------------------------------ |
| `wallrun`  | Bool or Int   | off / 0 = can't wallrun, on / 1 = can (default) |
| `grapple`  | Bool or Int   | off / 0 = can't hook, on / 1 = can (default)    |
| `collider` | String        | `trimesh` (default), `convex`, or `none`   |
| `opacity`  | Float         | 0 to 1; makes the surface see-through at that opacity |
| `invisible` | Bool or Int  | on / 1 = not drawn, still solid           |

Custom properties win over name prefixes, so a child can switch back on a tag its parent turned
off (for example `wallrun = 1` on one pillar under `nowall_Pillars`).

### Transparent surfaces

The glTF exporter only understands the **Principled BSDF** shader. Glass BSDF, Transparent BSDF
and Mix Shader setups export as a blank material, so the wall shows up as plain opaque white in game.

To make transparency come through from Blender:

1. Use a **Principled BSDF** as the material's only shader (straight into Material Output).
2. Set its **Alpha** below 1 (for example 0.3). Leave the Alpha socket unconnected, or drive it
   with a texture. The exporter then writes the material as blended (glTF `BLEND`).
3. For hard cutouts (fences, grates) instead of see-through, put a Math node set to **Round**
   between the alpha source and the Alpha socket. That exports as `MASK`.

If the shader can't be changed, tag the object instead: name prefix `glass_`, or the custom
property `opacity` (0 to 1). The game then makes that mesh see-through at load time, whatever the
material says. Transparent surfaces keep their collider, and they still count for wallruns and the grapple.

For walls the player should not see at all (map boundaries), use `invisible_` or `invisible = 1`
instead. The mesh isn't drawn and casts no shadow, but it still blocks the player and, like every
other surface, can be wallrun on and grappled. Add `nowall_` / `nograpple_` too if it shouldn't be.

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

Or skip the command line: open the UI (Start / Tab / Esc) and pick the map in the **Maps** window
(D-pad + A on a controller). New files in `assets/maps` show up each time the UI opens. After
re-exporting, pick the same map again to reload it from disk. The game remembers the last map. The console prints how many mesh colliders it
built and warns if there's no `spawn`.

`assets/maps/example.glb` is a tiny sample to compare against: a floor and wall with no tags, a
`nograpple_` ledge, two pillars under a `nowall_` empty (one switched back on with `wallrun = 1`), a crane
with `wallrun = 0`, a `nocollide_` banner, and a spawn point. It loads as 6 colliders, 4 wallrunnable,
5 grappleable.

## What the game does with tags (for code)

Every collider is wallrunnable and grappleable. Opted-out ones get a marker component on the
mesh's collider entity, in `src/map.rs`: `NoWallrun` and `NoGrapple`. A ray or shape cast hit gives
you that entity directly, so a grapple check is `!no_grapple.contains(hit.entity)`. The primitive
test level has no markers, so all of it counts.

## About Skein

[Skein](https://bevy-skein.netlify.app) is a Blender add-on that lets you attach real Bevy components
to objects in Blender. It does support Bevy 0.19 (`bevy_skein` 0.6; 0.7 is for Bevy 0.20).
We're not using it yet because the on/off tags above don't need it, and it adds a step (running the game
with Bevy Remote so Blender can fetch the component list). It's worth adding once maps need more than
on/off tags, such as per-surface grapple settings, moving platforms or triggers.
