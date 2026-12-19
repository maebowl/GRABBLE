# GRABBLE

First-person movement sandbox: Bevy 0.19, Avian 0.7, bevy_ahoy 0.2, bevy_enhanced_input 0.26, bevy_egui 0.40.

```sh
cargo run                              # last level you picked (the built-in test level at first)
cargo run -- --map maps/example.glb    # a Blender glTF map from assets/
```

Switch levels in game from the **Maps** window (open the UI with Start / Tab / Esc; D-pad + A on a
controller). The choice is saved to `level.ron`. Making maps in Blender: see [docs/map-authoring.md](docs/map-authoring.md).

Controller first. The game starts in play mode. **Start** (or Tab / Esc) opens the tuning UI and frees the cursor; Start again or a click returns to play. Connected controllers are logged in the terminal (`gamepad connected: ...`).

| | Gamepad | Keyboard / mouse |
|---|---|---|
| Move | Left stick | WASD |
| Look | Right stick | Mouse |
| Jump | A / Cross | Space |
| Crouch | B / Circle, R3 | Ctrl, C |
| Toggle tuning UI | Start | Tab, Esc |

The tuning window itself needs a mouse (egui has no gamepad navigation). It's a dev tool.

## Where things go

- `src/map.rs`: glTF map loading, mesh colliders, opt-out surface tags (`NoWallrun` / `NoGrapple`).
- `src/level.rs`: level choice (`--map`) and the greybox test level (floor, 20 degree ramp, 1 m and 2.2 m ledges, 60 m wall, 20 m pillars).
- `src/tuning.rs`: `MovementTuning`, the single resource for every movement number, plus the egui window.
- `src/player/mod.rs`: player spawn, input bindings, cursor / UI mode.
- `src/player/look.rs`: right-stick look (deg/s, radial dead zone, response curve).
- `src/player/state.rs`: `MovementState` state machine and the `PlayerSystems::{PreMove, PostMove}` sets.
  Read the module docs before adding slide / wallrun / mantle / grapple.

## Dependency notes

- `bevy_ahoy` is built with `default-features = false` to drop `avian_pickup` (gravity gun), which we don't use.
- `Cargo.lock` pins `glam` to 0.32.1. Avian's BVH crate (`obvhs`) accepts it, so this keeps a single `glam`
  shared with Bevy. If `cargo update` brings back a second `glam`, run
  `cargo update -p glam@<newer> --precise 0.32.1`.
- `cargo tree -d` still lists generic duplicates (`thiserror`, `syn`, `hashbrown`, ...) from deep in the
  ecosystem; none are Bevy or Avian crates.
