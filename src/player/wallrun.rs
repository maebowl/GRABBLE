//! Titanfall 2 style wallrunning.
//!
//! # How it plays (controller first)
//!
//! - **Start:** jump at a wall at an angle and keep the left stick pushed (forward or toward the
//!   wall). You attach automatically when you're airborne, next to a wall, and moving along it
//!   faster than `wallrun_min_speed`. There's no wallrun button, like Titanfall.
//! - **Run:** holding the stick forward speeds you up along the wall toward
//!   `wallrun_max_speed`. Speed above that is never taken away, so momentum from a slide-jump
//!   carries straight through. Looking up climbs and looking down sinks (right stick pitch).
//! - **Jump (B on Switch Pro, A on Xbox):** kicks you off the wall, up and out, plus a little
//!   toward where the left stick points. Your speed along the wall is kept.
//! - **Drop off:** press slide (ZR) or crouch (R3), or point the stick away from the wall.
//! - **Ends** after `wallrun_time_limit`, at the end of the wall, when you slow down below
//!   `wallrun_min_speed`, or on touching the ground. You slowly start sinking in the last part
//!   of the run (`wallrun_sink_*`), and the camera tilt fades out as a cue.
//! - You can't run the same wall twice without touching the ground or another wall first, so
//!   walls can't be climbed by hopping up them.
//!
//! # Values
//!
//! From Titanfall 2's multiplayer pilot settings (`scripts/players/mp/pilot_mp.set`, 1 unit =
//! 1 inch): `wallrun_timeLimit 1.75`, `wallrunMaxSpeedHorizontal 420`,
//! `wallrunAccelerateHorizontal 1500`, `wallrunMaxSpeedVertical 225`,
//! `wallrunAccelerateVertical 360`, `wallrunJumpOutwardSpeed 205`, `wallrunJumpUpSpeed 230`,
//! `wallrunJumpInputDirSpeed 80`. Respawn's engine code isn't public, so how those are applied
//! (and the camera tilt) follows Momentum Mod's open-source Titanfall-style wallrun
//! (`mom_gamemovement.cpp`, `sv_wallrun_*` in `movevars_shared.cpp`): roll 14 degrees scaled by
//! how parallel you look to the wall, 45 degree "stick angle" for leaving the wall, and fall
//! speed limited on the wall. The sink ramp and minimum speed are our own picks.
//!
//! # Surfaces
//!
//! Every wall is wallrunnable unless its collider has [`NoWallrun`]
//! (`crate::map`; a Blender map tags it with a name prefix or custom property, see
//! `docs/map-authoring.md`). "Wall" means a surface too
//! steep to walk on and leaning no more than ~17 degrees from vertical.
//!
//! # Where it runs
//!
//! `PreMove` (before Ahoy): start/stop the run, wall jump, and set this tick's velocity along
//! the wall with a small push into it, so Ahoy's move-and-slide keeps us touching it (also round
//! pillars). `PostMove` (after Ahoy): undo Ahoy's gravity and keep velocity flat against the
//! wall. Like every state, velocity is only redirected, never reset, so speed carries in and out.

use avian3d::prelude::*;
use bevy::{prelude::*, transform::TransformSystems};
use bevy_ahoy::{CharacterLook, input::AccumulatedInput, prelude::*};

use super::{MovementState, Player, PlayerSystems, StateTimer, slide::SlideState};
use crate::{map::NoWallrun, tuning::MovementTuning};

pub(super) fn plugin(app: &mut App) {
    app.add_observer(add_wallrun_state)
        .add_systems(
            FixedPostUpdate,
            (
                wallrun_pre_move.in_set(PlayerSystems::PreMove),
                wallrun_post_move.in_set(PlayerSystems::PostMove),
            ),
        )
        .add_systems(PostUpdate, tilt_camera.before(TransformSystems::Propagate));
}

/// Per-player wallrun bookkeeping. Added to the player automatically.
#[derive(Component, Debug, Default)]
pub struct WallrunState {
    /// Normal of the wall we're running on (horizontal, pointing away from the wall).
    normal: Vec3,
    /// Collider we're running on.
    wall: Option<Entity>,
    /// The last wall we left, and its normal. Can't run it again until grounded or another wall.
    last_wall: Option<(Entity, Vec3)>,
    /// Seconds since we last left a wall.
    since_left: f32,
    /// Current camera roll (radians), smoothed.
    roll: f32,
    /// Wall-jump turn-out in progress: total yaw to turn (radians, signed) and seconds so far.
    turn_out: Option<(f32, f32)>,
}

fn add_wallrun_state(add: On<Add, Player>, mut commands: Commands) {
    commands.entity(add.entity).insert(WallrunState {
        since_left: f32::INFINITY,
        ..default()
    });
}

/// How far past the collider's side a wall still counts as touching (m).
const WALL_PROBE: f32 = 0.35;
/// Walls can lean this much from vertical (normal.y range), ~17 degrees.
const MAX_WALL_NORMAL_Y: f32 = 0.3;
/// Pushes into the wall each tick so move-and-slide keeps contact, also around pillars (m/s).
const STICK_SPEED: f32 = 2.0;
/// Momentum Mod's `sv_wallrun_stick_angle`: stick more than 45 degrees away from the wall
/// (pointing out) drops you off.
const LEAVE_STICK_COS: f32 = std::f32::consts::FRAC_1_SQRT_2;
/// Stick tilt needed to count as "pushing".
const STICK_PUSH: f32 = 0.3;
/// Momentum Mod's `sv_wallrun_min_rise` (-50 u/s): the fastest you can be falling on the wall.
const MAX_FALL_ON_WALL: f32 = 50.0 * crate::tuning::UNIT;
/// After leaving any wall, wait this long before attaching to one (s).
const REATTACH_DELAY: f32 = 0.2;
/// Push away from the wall when the time limit runs out, so you don't re-touch it (m/s).
const TIMEOUT_PUSH: f32 = 1.0;
/// Camera tilt fades out over the last this many seconds of the run, as a "time's up" cue.
const ROLL_FADE_OUT: f32 = 0.3;

type PreMoveQuery<'a> = (
    &'a mut MovementState,
    &'a mut StateTimer,
    &'a mut WallrunState,
    &'a mut LinearVelocity,
    &'a mut AccumulatedInput,
    &'a CharacterControllerState,
    &'a CharacterController,
    Option<&'a CharacterLook>,
    &'a SlideState,
    &'a Position,
    &'a Collider,
);

fn wallrun_pre_move(
    time: Res<Time>,
    tuning: Res<MovementTuning>,
    spatial: SpatialQuery,
    blocked: Query<(), With<NoWallrun>>,
    mut players: Query<PreMoveQuery, With<Player>>,
) {
    let dt = time.delta_secs();
    for (
        mut state,
        mut timer,
        mut run,
        mut velocity,
        mut input,
        kcc,
        controller,
        look,
        slide,
        position,
        collider,
    ) in &mut players
    {
        let radius = collider_radius(collider);
        let grounded = kcc.grounded.is_some();
        let wish = input
            .last_movement
            .and_then(|stick| wish_direction(kcc.orientation, stick).map(|d| (d, stick)));
        let drop_pressed = input.crouched || slide.button_held;

        if grounded {
            run.last_wall = None;
        }
        if *state != MovementState::Wallrun {
            run.since_left += dt;
        }

        match *state {
            MovementState::Air => {
                if drop_pressed || run.since_left < REATTACH_DELAY {
                    continue;
                }
                let Some((stick_dir, stick)) = wish else {
                    continue;
                };
                if stick.length() < STICK_PUSH {
                    continue;
                }
                let Some((wall, normal)) = find_wall_to_start(
                    &spatial, &blocked, controller, position.0, radius, velocity.0,
                ) else {
                    continue;
                };
                // Not pointing the stick away from the wall.
                if stick_dir.dot(normal) > LEAVE_STICK_COS {
                    continue;
                }
                // Same wall again (same collider, facing the same way): ground or another wall
                // first. A round pillar's other side counts as another wall.
                if run
                    .last_wall
                    .is_some_and(|(e, n)| e == wall && n.dot(normal) > 0.9)
                {
                    continue;
                }
                let horizontal = velocity.with_y(0.0);
                let along = horizontal - normal * horizontal.dot(normal);
                if along.length() < tuning.wallrun_min_speed {
                    continue;
                }

                // Carry momentum in: turn all horizontal speed along the wall.
                let speed = horizontal.length();
                velocity.0 =
                    along.normalize() * speed + Vec3::Y * velocity.y.max(-MAX_FALL_ON_WALL);
                run.normal = normal;
                run.wall = Some(wall);
                timer.transition(&mut state, MovementState::Wallrun);
                // Fall through into this tick's wallrun movement below.
            }
            MovementState::Wallrun => {}
            _ => continue,
        }

        // --- Wallrunning ---
        let leave = |run: &mut WallrunState, state: &mut MovementState, timer: &mut StateTimer| {
            run.last_wall = run.wall.map(|e| (e, run.normal));
            run.wall = None;
            run.since_left = 0.0;
            timer.transition(state, MovementState::Air);
        };

        if grounded {
            run.last_wall = None;
            run.wall = None;
            run.since_left = 0.0;
            timer.transition(&mut state, MovementState::Ground);
            continue;
        }

        // Wall jump: only presses made while on the wall, so a jump pressed just before touching
        // it (still in Ahoy's buffer) doesn't kick you straight off.
        if input
            .jumped
            .as_ref()
            .is_some_and(|press| press.elapsed_secs() <= timer.time_in_state + dt)
        {
            input.jumped = None;
            let mut v = velocity.0 + run.normal * tuning.wallrun_jump_out_speed;
            if let Some((stick_dir, stick)) = wish {
                v += stick_dir * tuning.wallrun_jump_input_speed * stick.length().min(1.0);
            }
            v.y = v.y.max(tuning.wallrun_jump_up_speed);
            velocity.0 = v;
            run.turn_out = turn_out_yaw(kcc.orientation, v, tuning.wallrun_jump_turn_angle)
                .map(|yaw| (yaw, 0.0));
            leave(&mut run, &mut state, &mut timer);
            continue;
        }

        if drop_pressed {
            leave(&mut run, &mut state, &mut timer);
            continue;
        }
        if timer.time_in_state >= tuning.wallrun_time_limit {
            velocity.0 += run.normal * TIMEOUT_PUSH;
            leave(&mut run, &mut state, &mut timer);
            continue;
        }
        if let Some((stick_dir, stick)) = wish
            && stick.length() >= STICK_PUSH
            && stick_dir.dot(run.normal) > LEAVE_STICK_COS
        {
            leave(&mut run, &mut state, &mut timer);
            continue;
        }

        // Follow the wall (re-read the normal so round pillars work), or fall off its end.
        let Some((wall, normal)) = probe_wall(
            &spatial,
            &blocked,
            controller,
            position.0,
            -run.normal,
            radius,
        ) else {
            leave(&mut run, &mut state, &mut timer);
            continue;
        };
        // A different collider straight on (a wall built from several pieces) continues the same
        // run, timer included.
        run.wall = Some(wall);
        run.normal = normal;

        let horizontal = velocity.with_y(0.0);
        let along = horizontal - normal * horizontal.dot(normal);
        let mut speed = along.length();
        let Some(dir) = along.try_normalize() else {
            leave(&mut run, &mut state, &mut timer);
            continue;
        };

        // Stick forward speeds you up along the wall (TF2: accelerate to max horizontal speed,
        // never slowing you if you're already faster).
        if let Some((stick_dir, stick)) = wish {
            let push = stick_dir.dot(dir).max(0.0) * stick.length().min(1.0);
            if push > 0.0 && speed < tuning.wallrun_max_speed {
                speed = (speed + tuning.wallrun_accel * push * dt).min(tuning.wallrun_max_speed);
            }
            // Pulling the stick back along the wall brakes; below the minimum you drop off.
            let brake = (-stick_dir.dot(dir)).max(0.0) * stick.length().min(1.0);
            speed = (speed - tuning.wallrun_accel * brake * dt).max(0.0);
        }
        if speed < tuning.wallrun_min_speed {
            leave(&mut run, &mut state, &mut timer);
            continue;
        }

        // Vertical: look up to climb, down to sink, up to TF2's max vertical speed, reached at
        // TF2's vertical acceleration. Late in the run you start sinking anyway.
        let climb = look.map_or(0.0, |l| l.pitch.sin()) * tuning.wallrun_max_vertical_speed;
        let sink = sink_fraction(timer.time_in_state, &tuning) * tuning.wallrun_sink_speed;
        let target_vy = climb - sink;
        let vy = approach(
            velocity.y.max(-MAX_FALL_ON_WALL),
            target_vy,
            tuning.wallrun_vertical_accel * dt,
        );

        // Ahoy applies half its gravity before moving and half after. Pre-cancel the first half
        // so the move uses `vy`; `wallrun_post_move` restores `vy` afterwards.
        velocity.0 =
            dir * speed - normal * STICK_SPEED + Vec3::Y * (vy + controller.gravity * 0.5 * dt);
    }
}

/// After Ahoy moved us: no gravity on the wall, and don't keep the push into the wall.
fn wallrun_post_move(
    time: Res<Time>,
    mut players: Query<
        (
            &MovementState,
            &WallrunState,
            &mut LinearVelocity,
            &CharacterController,
        ),
        With<Player>,
    >,
) {
    for (state, run, mut velocity, controller) in &mut players {
        if *state != MovementState::Wallrun {
            continue;
        }
        // Undo Ahoy's two gravity halves plus our pre-cancel: back to the `vy` we chose.
        velocity.y += controller.gravity * 0.5 * time.delta_secs();
        let into = velocity.0.dot(run.normal);
        if into < 0.0 {
            velocity.0 -= run.normal * into;
        }
    }
}

/// 0 for the first part of the run, rising to 1 at the time limit.
fn sink_fraction(time_in_run: f32, tuning: &MovementTuning) -> f32 {
    let start = tuning.wallrun_sink_start * tuning.wallrun_time_limit;
    let span = (tuning.wallrun_time_limit - start).max(f32::EPSILON);
    ((time_in_run - start) / span).clamp(0.0, 1.0)
}

fn approach(value: f32, target: f32, max_step: f32) -> f32 {
    value + (target - value).clamp(-max_step, max_step)
}

/// Camera tilts away from the wall while running (Momentum Mod: `sv_wallrun_roll` 14 degrees,
/// times the sine of the angle between your look direction and the wall normal, so looking along
/// the wall tilts fully and looking straight at or away from it doesn't tilt).
///
/// Runs after Ahoy and the stick look have set yaw and pitch this frame. Ahoy keeps roll when it
/// writes the camera, and it ignores roll when reading the look direction, so the tilt never
/// changes where you aim or move.
fn tilt_camera(
    time: Res<Time>,
    tuning: Res<MovementTuning>,
    mut players: Query<
        (
            &MovementState,
            &StateTimer,
            &mut WallrunState,
            &CharacterControllerCamera,
        ),
        With<Player>,
    >,
    mut transforms: Query<&mut Transform>,
) {
    for (state, timer, mut run, camera) in &mut players {
        let Ok(mut transform) = transforms.get_mut(camera.get()) else {
            continue;
        };
        let (mut yaw, pitch, _) = transform.rotation.to_euler(EulerRot::YXZ);

        // Wall-jump turn-out: ease the view toward the launch direction (ease-out curve).
        if let Some((total, elapsed)) = run.turn_out {
            let duration = tuning.wallrun_jump_turn_time.max(0.0);
            let now = elapsed + time.delta_secs();
            let eased = |t: f32| {
                let t = if duration > 0.0 {
                    (t / duration).clamp(0.0, 1.0)
                } else {
                    1.0
                };
                1.0 - (1.0 - t) * (1.0 - t)
            };
            yaw += total * (eased(now) - eased(elapsed));
            run.turn_out = (now < duration).then_some((total, now));
        }

        let target = if *state == MovementState::Wallrun {
            let right = Quat::from_rotation_y(yaw) * Vec3::X;
            // Wall on the right (normal pointing left) -> positive roll leans the view left,
            // away from the wall.
            let side = -right.dot(run.normal);
            let left = tuning.wallrun_time_limit - timer.time_in_state;
            let fade = (left / ROLL_FADE_OUT).clamp(0.0, 1.0);
            tuning.wallrun_camera_roll.to_radians() * side * fade
        } else {
            0.0
        };
        // Exponential ease toward the target; `wallrun_roll_time` is roughly time to 95%.
        let rate = 3.0 / tuning.wallrun_roll_time.max(0.01);
        run.roll += (target - run.roll) * (1.0 - (-rate * time.delta_secs()).exp());
        if run.roll.abs() < 1.0e-4 && target == 0.0 {
            run.roll = 0.0;
        }
        let rotation = Quat::from_euler(EulerRot::YXZ, yaw, pitch, run.roll);
        if transform.rotation != rotation {
            transform.rotation = rotation;
        }
    }
}

/// Assisted turn-out on a wall jump: signed yaw (radians) that turns the view toward the
/// launch direction, at most `max_deg`. `None` when off or already facing that way.
///
/// Titanfall doesn't turn you, since you usually look along the wall. On a pad, though, a wall
/// jump often sends you off at an angle you aren't facing. Mirror's Edge Catalyst solves this
/// with a turn button; parkour prototypes like Project Haste ease the camera toward the jump
/// instead, which suits a controller. 0 = Titanfall (off).
fn turn_out_yaw(orientation: Quat, launch: Vec3, max_deg: f32) -> Option<f32> {
    let forward = (orientation * Vec3::NEG_Z).with_y(0.0).try_normalize()?;
    let launch = launch.with_y(0.0).try_normalize()?;
    let angle = forward.cross(launch).y.atan2(forward.dot(launch));
    let max = max_deg.to_radians();
    let yaw = angle.clamp(-max, max);
    (yaw.abs() > 1.0e-3).then_some(yaw)
}

/// World-space horizontal direction the stick points, relative to the camera's yaw.
fn wish_direction(orientation: Quat, stick: Vec2) -> Option<Vec3> {
    let forward = (orientation * Vec3::NEG_Z).with_y(0.0).normalize_or_zero();
    let right = (orientation * Vec3::X).with_y(0.0).normalize_or_zero();
    (forward * stick.y + right * stick.x).try_normalize()
}

fn collider_radius(collider: &Collider) -> f32 {
    let aabb = collider.aabb(Vec3::ZERO, Quat::IDENTITY);
    let size = aabb.size();
    0.5 * size.x.max(size.z)
}

/// Looks for a wall beside or ahead of us to start running on: casts to both sides of our
/// velocity and diagonally ahead, and picks the closest valid hit.
fn find_wall_to_start(
    spatial: &SpatialQuery,
    blocked: &Query<(), With<NoWallrun>>,
    controller: &CharacterController,
    position: Vec3,
    radius: f32,
    velocity: Vec3,
) -> Option<(Entity, Vec3)> {
    let forward = velocity.with_y(0.0).try_normalize()?;
    let right = forward.cross(Vec3::Y);
    [
        right,
        -right,
        (forward + right).normalize(),
        (forward - right).normalize(),
    ]
    .into_iter()
    .filter_map(|dir| {
        let dir = Dir3::new(dir).ok()?;
        let hit = spatial.cast_ray(position, dir, radius + WALL_PROBE, true, &controller.filter)?;
        is_wall(hit.normal, controller, blocked, hit.entity)
            .then(|| (hit.distance, hit.entity, horizontal_normal(hit.normal)))
    })
    .min_by(|a, b| a.0.total_cmp(&b.0))
    .map(|(_, entity, normal)| (entity, normal))
}

/// The wall in `toward`, if it's still within reach.
fn probe_wall(
    spatial: &SpatialQuery,
    blocked: &Query<(), With<NoWallrun>>,
    controller: &CharacterController,
    position: Vec3,
    toward: Vec3,
    radius: f32,
) -> Option<(Entity, Vec3)> {
    let dir = Dir3::new(toward.with_y(0.0)).ok()?;
    let hit = spatial.cast_ray(position, dir, radius + WALL_PROBE, true, &controller.filter)?;
    is_wall(hit.normal, controller, blocked, hit.entity)
        .then(|| (hit.entity, horizontal_normal(hit.normal)))
}

fn is_wall(
    normal: Vec3,
    controller: &CharacterController,
    blocked: &Query<(), With<NoWallrun>>,
    entity: Entity,
) -> bool {
    normal.y.abs() <= MAX_WALL_NORMAL_Y
        && normal.y < controller.min_walk_cos
        && !blocked.contains(entity)
}

fn horizontal_normal(normal: Vec3) -> Vec3 {
    normal.with_y(0.0).normalize_or_zero()
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use bevy::time::{Stopwatch, TimeUpdateStrategy};
    use bevy_enhanced_input::prelude::EnhancedInputPlugin;

    use super::*;
    use crate::player::{CROUCH_HEIGHT, PLAYER_HEIGHT, PLAYER_RADIUS, jump, slide, state};

    #[derive(Resource, Default)]
    struct Pad {
        jump: bool,
    }

    fn feed_input(mut pad: ResMut<Pad>, mut inputs: Query<&mut AccumulatedInput>) {
        for mut input in &mut inputs {
            input.last_movement = Some(Vec2::Y);
            if std::mem::take(&mut pad.jump) {
                input.jumped = Some(Stopwatch::new());
            }
        }
    }

    /// Headless: a 100 m wall along Z on the player's right, floor far below. The player starts
    /// beside it in the air, moving along it (-Z, the default look direction) with the stick
    /// forward.
    fn wall_app() -> (App, Entity) {
        let tuning = MovementTuning::default();
        let mut app = App::new();
        app.add_plugins((
            MinimalPlugins,
            TransformPlugin,
            AssetPlugin::default(),
            bevy::mesh::MeshPlugin,
            bevy::scene::ScenePlugin,
            PhysicsPlugins::default(),
            EnhancedInputPlugin,
            AhoyPlugins::default(),
            state::plugin,
            jump::plugin,
            slide::plugin,
            plugin,
        ))
        .insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_secs_f32(
            1.0 / 60.0,
        )))
        .insert_resource(tuning.clone())
        .init_resource::<Pad>()
        .add_systems(
            RunFixedMainLoop,
            feed_input.in_set(RunFixedMainLoopSystems::BeforeFixedMainLoop),
        );
        app.finish();
        app.cleanup();

        // Floor top at y = 0, wall face at x = 0.5.
        app.world_mut().spawn((
            RigidBody::Static,
            Collider::cuboid(200.0, 1.0, 200.0),
            Transform::from_xyz(0.0, -0.5, 0.0),
        ));
        app.world_mut().spawn((
            RigidBody::Static,
            Collider::cuboid(1.0, 20.0, 100.0),
            Transform::from_xyz(1.0, 10.0, -50.0),
        ));
        let mut controller = CharacterController::default();
        tuning.apply_to(&mut controller);
        controller.crouch_height = CROUCH_HEIGHT;
        let player = app
            .world_mut()
            .spawn((
                Player,
                state::MovementState::default(),
                jump::LandingGate::default(),
                slide::SlideState::default(),
                controller,
                Collider::cylinder(PLAYER_RADIUS, PLAYER_HEIGHT),
                Transform::from_xyz(0.5 - PLAYER_RADIUS - 0.05, 8.0, -2.0),
                LinearVelocity(vec3(0.0, 1.0, -7.0)),
            ))
            .id();
        (app, player)
    }

    fn run(app: &mut App, seconds: f32) {
        for _ in 0..(seconds * 60.0) as usize {
            app.update();
        }
    }

    #[test]
    fn runs_along_wall_speeds_up_and_wall_jumps_off() {
        let (mut app, player) = wall_app();
        run(&mut app, 0.6);
        let world = app.world();
        let state = *world.get::<MovementState>(player).unwrap();
        let v = world.get::<LinearVelocity>(player).unwrap().0;
        let y = world.get::<Transform>(player).unwrap().translation.y;
        println!("on wall: state {state:?}, v {v:?}, y {y:.2}");
        assert_eq!(state, MovementState::Wallrun);
        // TF2 max wallrun speed, reached from 7 m/s within the first ~0.1 s.
        let tuning = MovementTuning::default();
        assert!(
            (-v.z - tuning.wallrun_max_speed).abs() < 0.2,
            "speed {}",
            -v.z
        );
        // No gravity on the wall: still near the starting height.
        assert!(y > 7.5, "fell to {y}");

        app.world_mut().resource_mut::<Pad>().jump = true;
        run(&mut app, 0.1);
        let world = app.world();
        let state = *world.get::<MovementState>(player).unwrap();
        let v = world.get::<LinearVelocity>(player).unwrap().0;
        println!("after wall jump: state {state:?}, v {v:?}");
        assert_eq!(state, MovementState::Air);
        assert!(v.x < -4.0, "kicked away from the wall: {}", v.x);
        assert!(
            -v.z > tuning.wallrun_max_speed - 0.5,
            "kept speed along wall: {}",
            -v.z
        );
    }

    #[test]
    fn falls_off_after_time_limit() {
        let (mut app, player) = wall_app();
        run(&mut app, MovementTuning::default().wallrun_time_limit + 0.3);
        let state = *app.world().get::<MovementState>(player).unwrap();
        assert_ne!(state, MovementState::Wallrun);
    }

    #[test]
    fn no_wallrun_marker_blocks_the_wall() {
        let (mut app, player) = wall_app();
        let walls: Vec<Entity> = app
            .world_mut()
            .query_filtered::<Entity, (With<Collider>, Without<Player>)>()
            .iter(app.world())
            .collect();
        for wall in walls {
            app.world_mut().entity_mut(wall).insert(NoWallrun);
        }
        run(&mut app, 0.6);
        let state = *app.world().get::<MovementState>(player).unwrap();
        assert_ne!(state, MovementState::Wallrun);
    }

    #[test]
    fn sink_starts_late_and_reaches_full_at_time_limit() {
        let tuning = MovementTuning::default();
        let start = tuning.wallrun_sink_start * tuning.wallrun_time_limit;
        assert_eq!(sink_fraction(0.0, &tuning), 0.0);
        assert_eq!(sink_fraction(start, &tuning), 0.0);
        assert!((sink_fraction(tuning.wallrun_time_limit, &tuning) - 1.0).abs() < 1e-5);
    }

    #[test]
    fn turn_out_turns_toward_launch_and_is_capped() {
        // Looking down -Z, launching toward -X (left): turn left (positive yaw), capped.
        let yaw = turn_out_yaw(Quat::IDENTITY, Vec3::NEG_X, 35.0).unwrap();
        assert!((yaw - 35f32.to_radians()).abs() < 1e-4);
        let launched = Quat::from_rotation_y(yaw) * Vec3::NEG_Z;
        assert!(launched.x < 0.0);
        // Small angles turn fully; 0 = off.
        let small = Vec3::new(-0.1, 0.0, -1.0);
        let yaw = turn_out_yaw(Quat::IDENTITY, small, 35.0).unwrap();
        assert!((yaw - 0.1f32.atan()).abs() < 1e-4);
        assert!(turn_out_yaw(Quat::IDENTITY, Vec3::NEG_X, 0.0).is_none());
    }

    #[test]
    fn approach_never_overshoots() {
        assert_eq!(approach(0.0, 5.0, 1.0), 1.0);
        assert_eq!(approach(4.5, 5.0, 1.0), 5.0);
        assert_eq!(approach(-3.0, 0.0, 1.0), -2.0);
    }
}
