//! NPC movement: zone/mob_movement_manager.cpp (the per-mob command queue and the
//! OP_ClientUpdate position updates), zone/waypoints.cpp (grids, roambox, FixZ/SendTo) and the
//! idle movement of zone/mob_ai.cpp (Mob::AI_Process's idle branch, NPC::AI_DoMovement,
//! AI_SetupNextWaypoint, NPC::HandleRoambox). Combat and fear are in ai.rs, pets in pets.rs, followers in
//! zone_npcs.rs.

use std::collections::VecDeque;

use eq_map::pathfinder::{PATHING_NOT_DISABLED, PATHING_ZONE_LINE, Pathfinder, PathfinderOptions};
use eq_map::position::{
    calculate_heading_angle_between_positions, distance_no_z, is_heading_equal,
    is_position_equal_within_certain_z, is_position_equal2, is_position_within_simple_cylinder,
};
use eq_map::water::WaterMap;
use eq_map::{BEST_Z_INVALID, Map, Vec2, Vec3};

use eq_db_repos::tables::grid::Grid;
use eq_db_repos::tables::grid_entries::GridEntries;

use crate::client::{float_to_eq10, float_to_eq12, float_to_eq13, float_to_eq19};
use crate::npc::{GRAVITY_FLYING, Npc};
use crate::pod;
use crate::random::ZoneRandom;
use crate::rules::Rules;
use crate::structs::emu::PlayerPositionUpdateServer_Struct;

/// EQ::WaypointStatus
pub const WP_ROAMBOX_PAUSE: i32 = -3;
pub const WP_QUEST_CONTROL_NO_GRID: i32 = -2;
pub const WP_QUEST_CONTROL_GRID: i32 = -1;

/// The grid wander types (zone/common.h)
pub const GRID_CIRCULAR: i32 = 0;
pub const GRID_RANDOM10: i32 = 1;
pub const GRID_RANDOM: i32 = 2;
pub const GRID_PATROL: i32 = 3;
pub const GRID_ONE_WAY_REPOP: i32 = 4;
pub const GRID_RAND5_LOS: i32 = 5;
pub const GRID_ONE_WAY_DEPOP: i32 = 6;
pub const GRID_CENTER_POINT: i32 = 7;
pub const GRID_RANDOM_CENTER_POINT: i32 = 8;
pub const GRID_RANDOM_PATH: i32 = 9;

/// MobMovementMode
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Walking,
    Running,
}

/// ClientRange (bit flags)
pub const RANGE_CLOSE: u8 = 1;
pub const RANGE_MEDIUM: u8 = 2;
pub const RANGE_CLOSE_MEDIUM: u8 = 3;
pub const RANGE_LONG: u8 = 4;
pub const RANGE_ANY: u8 = 7;

/// wplist
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Wp {
    pub index: i32,
    pub x: f32,
    pub y: f32,
    pub z: f32,
    pub pause: i32,
    pub heading: f32,
    pub centerpoint: bool,
}

/// The NPC's grid state (npc.h).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Waypoints {
    pub grid: i32,
    pub list: Vec<Wp>,
    pub wandertype: i32,
    pub pausetype: i32,
    pub cur_wp: i32,
    pub max_wp: i32,
    pub save_wp: i32,
    pub cur_wp_pause: i32,
    pub patrol: i32,
    pub roamer: bool,
    /// m_CurrentWayPoint
    pub current: [f32; 4],
    pub pause_timer_complete: bool,
    pub distracted_from_grid: bool,
    /// entity_list.OpenDoorsNear(this) is due (the server does it: doors live in the entity list)
    pub open_doors_near: bool,
    /// Mob::HandleDoorOpen is due (the server does it)
    pub scan_doors: bool,
    /// the waypoint the NPC just reached: EVENT_WAYPOINT_ARRIVE is due (the server does it)
    pub arrived: Option<i32>,
    /// the waypoint the NPC is leaving: EVENT_WAYPOINT_DEPART is due (the server does it, after
    /// the next waypoint was picked; upstream runs the event first)
    pub departed: Option<i32>,
}

/// The commands of mob_movement_manager.cpp.
#[derive(Clone, Debug, PartialEq)]
pub enum Cmd {
    Rotate {
        to: f64,
        dir: f64,
        mode: Mode,
        started: bool,
    },
    /// MoveToCommand, FlyToCommand and SwimToCommand
    Move {
        kind: MoveKind,
        x: f64,
        y: f64,
        z: f64,
        mode: Mode,
        started: bool,
        last_sent_time: f64,
        last_sent_speed: i32,
        total_h_dist: f64,
        total_v_dist: f64,
        moved_since_correction: f64,
    },
    Teleport {
        x: f64,
        y: f64,
        z: f64,
        heading: f64,
    },
    /// StopMovingCommand (queued inline where MobMovementManager::PushStopMoving is called)
    Stop,
    EvadeCombat,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MoveKind {
    Move,
    Fly,
    Swim,
}

/// MobMovementEntry
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Movement {
    pub commands: VecDeque<Cmd>,
    /// NavigateTo: x, y, z, heading, last_set_time
    pub nav: [f64; 5],
    /// EvadeCombatCommand ran: the server wipes the NPC's fight (`movement_process`)
    pub evade: bool,
}

/// One SendCommandToClients call: the packet (FillCommandStruct at call time), the range
/// flags and the mob position the distance and "already seen" checks use.
#[derive(Clone, Copy)]
pub struct Update {
    pub packet: PlayerPositionUpdateServer_Struct,
    pub range: u8,
    pub mob_id: u16,
    pub position: [f32; 4],
    pub anim: i32,
}

/// What a step of movement can need from the zone beyond the NPC itself.
pub enum Outcome {
    /// NPC::Depop(start_spawn_timer) from a one-way grid end
    Depop(bool),
}

/// The zone pieces movement reads: geometry, rules, the frame time and the clock.
pub struct Ctx<'a> {
    pub map: Option<&'a Map>,
    pub water: Option<&'a WaterMap>,
    pub pathing: &'a mut dyn Pathfinder,
    pub rules: &'a Rules,
    /// main.cpp frame_time: seconds since the previous loop pass
    pub frame_time: f64,
    /// Timer::GetCurrentTime
    pub now: u64,
    pub out: &'a mut Vec<Update>,
}

impl Ctx<'_> {
    fn in_liquid(&self, p: Vec3) -> bool {
        self.water.is_some_and(|w| w.in_liquid(&p))
    }
}

fn v3(p: &[f32; 4]) -> Vec3 {
    Vec3::new(p[0], p[1], p[2])
}

/// MobMovementManager::FixHeading
pub fn fix_heading(i: f32) -> f32 {
    let mut h = (i as i32) % 512;
    if h < 0 {
        h += 512;
    }
    h as f32
}

/// ::FixHeading (common/misc_functions.cpp), the one RotateToCommand calls: at most 7 steps
/// of 512 each way, fraction kept.
pub fn fix_heading_misc(mut v: f32) -> f32 {
    let mut i = 0;
    if v >= 512.0 {
        loop {
            v -= 512.0;
            let go = v >= 512.0 && i <= 5;
            i += 1;
            if !go {
                break;
            }
        }
    }
    i = 0;
    if v < 0.0 {
        loop {
            v += 512.0;
            let go = v < 0.0 && i <= 5;
            i += 1;
            if !go {
                break;
            }
        }
    }
    v
}

/// MobMovementManager::FillCommandStruct
pub fn fill_command_struct(
    n: &Npc,
    dx: f32,
    dy: f32,
    dz: f32,
    dh: f32,
    anim: i32,
) -> PlayerPositionUpdateServer_Struct {
    let mut u: PlayerPositionUpdateServer_Struct = pod::zeroed();
    u.spawn_id = n.id;
    u.set_x_pos(float_to_eq19(n.position[0]));
    u.set_y_pos(float_to_eq19(n.position[1]));
    u.set_z_pos(float_to_eq19(n.position[2]));
    u.set_heading(float_to_eq12(n.position[3]));
    u.set_delta_x(float_to_eq13(dx));
    u.set_delta_y(float_to_eq13(dy));
    u.set_delta_z(float_to_eq13(dz));
    u.set_delta_heading(float_to_eq10(dh));
    u.set_animation(anim);
    u
}

/// MobMovementManager::SendCommandToClients (the delivery loop is in zone_npcs.rs)
/// SendCommandToClients for an NPC: queued for the server to deliver (the clients' side
/// of the distance test happens there, with the mob position captured here).
fn send(ctx: &mut Ctx, n: &Npc, dh: f64, anim: i32, range: u8) {
    if range == 0 {
        return;
    }
    ctx.out.push(Update {
        packet: fill_command_struct(n, 0.0, 0.0, 0.0, dh as f32, anim),
        range,
        mob_id: n.id,
        position: n.position,
        anim,
    });
}

/// MobMovementManager::Stats (`#movement stats` / `#movement clear`)
#[derive(Clone, Copy, Debug, Default)]
pub struct MovementStats {
    pub last_reset_s: f64,
    pub total: u64,
    pub heading: u64,
    pub movement: u64,
    pub position: u64,
}

/// The range test of SendCommandToClients for one client (every client for RANGE_ANY).
pub fn range_matches(u: &Update, client_pos: &[f32; 4], short_range: f32, long_range: f32) -> bool {
    if u.range == RANGE_ANY {
        return true;
    }
    // Mob::CalculateDistance (3D) from the client to the mob
    let (dx, dy, dz) = (
        client_pos[0] - u.position[0],
        client_pos[1] - u.position[1],
        client_pos[2] - u.position[2],
    );
    let distance = (dx * dx + dy * dy + dz * dz).sqrt();
    let mut m = u.range & RANGE_CLOSE != 0 && distance < short_range;
    if !m && u.range & RANGE_MEDIUM != 0 {
        m = distance >= short_range && distance < long_range;
    }
    if !m && u.range & RANGE_LONG != 0 {
        m = distance >= long_range;
    }
    m
}

/// The client side of SendCommandToClients: does this client get the update? `last_seen` is
/// the client's m_last_seen_mob_position entry for the mob. Returns true and the caller
/// queues the packet and records the position.
pub fn update_wanted(
    u: &Update,
    client_pos: &[f32; 4],
    last_seen: Option<&[f32; 4]>,
    short_range: f32,
    long_range: f32,
) -> bool {
    range_matches(u, client_pos, short_range, long_range)
        && !(last_seen == Some(&u.position) && u.anim == 0)
}

fn current_time_s(ctx: &Ctx) -> f64 {
    ctx.now as f64 / 1000.0
}

/// Mob::GetFixedZ
pub fn get_fixed_z(ctx: &Ctx, n: &Npc, dest: Vec3, z_find_offset: i32) -> f32 {
    fixed_z(
        ctx.map,
        ctx.water,
        v3(&n.position),
        n.flymode == GRAVITY_FLYING,
        n.z_offset(),
        dest,
        z_find_offset,
    )
}

/// `Mob::GetFixedZ(destination, z_find_offset)` of a mob at `own` with `z_offset` (`GetZOffset()`), flying or not.
pub fn fixed_z(
    map: Option<&Map>,
    water: Option<&WaterMap>,
    own: Vec3,
    flying: bool,
    z_offset: f32,
    dest: Vec3,
    z_find_offset: i32,
) -> f32 {
    let mut new_z = dest.z;
    let Some(map) = map else {
        return new_z;
    };
    if flying {
        return new_z;
    }
    if water.is_some_and(|w| w.in_liquid(&own)) {
        return new_z;
    }
    // Mob::FindDestGroundZ: the map's best z at the destination raised by the offset
    // FindDestGroundZ(destination, (-GetZOffset() / 2) + z_find_offset)
    let mut d = dest;
    d.z += (-z_offset / 2.0) + z_find_offset as f32;
    new_z = map.find_best_z(&mut d, None);
    if new_z != BEST_Z_INVALID {
        new_z += z_offset;
        if new_z < -2000.0 {
            new_z = own.z;
        }
    }
    new_z
}

/// Mob::FixZ(z_find_offset = 5) for an NPC
pub fn fix_z(ctx: &Ctx, n: &mut Npc) {
    if n.is_boat || n.flymode == GRAVITY_FLYING {
        return;
    }
    if ctx.in_liquid(v3(&n.position)) {
        return;
    }
    let new_z = get_fixed_z(ctx, n, v3(&n.position), 5);
    if (new_z - n.position[2]).abs() > 100.0 || new_z == n.position[2] {
        return;
    }
    if new_z > -2000.0 && new_z != BEST_Z_INVALID {
        n.position[2] = new_z;
    }
}

/// Mob::SendTo (NPC::AI_Start calls it with the spawn position).
pub fn send_to(map: Option<&Map>, water: Option<&WaterMap>, rules: &Rules, n: &mut Npc, p: Vec3) {
    n.position[0] = p.x;
    n.position[1] = p.y;
    n.position[2] = p.z;
    if n.flymode == GRAVITY_FLYING {
        return;
    }
    n.position[2] = send_to_z(map, water, rules, p);
}

/// The z `Mob::SendTo` settles on for a mob that does not fly: the map's best z plus 1 within
/// `Map:FixPathingZMaxDeltaSendTo` (not in water with `Watermap:CheckForWaterOnSendTo`), else `p.z`; without
/// a map (or the rule) 0.1 above it.
pub fn send_to_z(map: Option<&Map>, water: Option<&WaterMap>, rules: &Rules, p: Vec3) -> f32 {
    match map {
        Some(map) if rules.b("Map:FixPathingZOnSendTo") => {
            if !rules.b("Watermap:CheckForWaterOnSendTo") || water.is_none_or(|w| !w.in_water(&p)) {
                let mut dest = p;
                let newz = map.find_best_z(&mut dest, None);
                if newz > -2000.0
                    && (newz - dest.z).abs() < rules.r("Map:FixPathingZMaxDeltaSendTo")
                {
                    return newz + 1.0;
                }
            }
            p.z
        }
        _ => p.z + 0.1,
    }
}

/// Mob::GetGroundZ(x, y, z_offset = 0)
pub fn get_ground_z(map: Option<&Map>, n: &Npc, x: f32, y: f32) -> f32 {
    let Some(map) = map else {
        return BEST_Z_INVALID;
    };
    let mut me = Vec3::new(x, y, n.position[2]);
    let mut hit = Vec3::ZERO;
    map.find_best_z(&mut me, Some(&mut hit))
}

/// Mob::CheckLosFN(x, y, z, size): true without a map (LOS_DEFAULT_CAN_SEE, common/features.h).
pub fn check_los_fn(map: Option<&Map>, n: &Npc, x: f32, y: f32, z: f32, size: f32) -> bool {
    match map {
        Some(m) => eq_map::map::check_los_fn(m, v3(&n.position), n.size, Vec3::new(x, y, z), size),
        None => true,
    }
}

fn path_opts(ctx: &Ctx, n: &Npc) -> PathfinderOptions {
    PathfinderOptions {
        smooth_path: true,
        step_size: ctx.rules.r("Pathing:NavmeshStepSize"),
        offset: n.z_offset(),
        flags: PATHING_NOT_DISABLED ^ PATHING_ZONE_LINE,
        ..PathfinderOptions::default()
    }
}

/// NPC::CanPathTo
pub fn can_path_to(ctx: &mut Ctx, n: &Npc, x: f32, y: f32, z: f32) -> bool {
    let opts = path_opts(ctx, n);
    let (mut partial, mut stuck) = (false, false);
    !ctx.pathing
        .find_path(
            &v3(&n.position),
            &Vec3::new(x, y, z),
            &mut partial,
            &mut stuck,
            &opts,
        )
        .is_empty()
}

// ---- MobMovementManager ---------------------------------------------------------------------

/// MobMovementManager::PushMoveTo / MobMovementManager::PushSwimTo (`kind` picks the command)
fn push_move(n: &mut Npc, kind: MoveKind, x: f32, y: f32, z: f32, mode: Mode) {
    n.mv.commands.push_back(Cmd::Move {
        kind,
        x: x as f64,
        y: y as f64,
        z: z as f64,
        mode,
        started: false,
        last_sent_time: 0.0,
        last_sent_speed: 0,
        total_h_dist: 0.0,
        total_v_dist: 0.0,
        moved_since_correction: 0.0,
    });
}

/// MobMovementManager::PushTeleportTo
fn push_teleport(n: &mut Npc, x: f32, y: f32, z: f32, heading: f32) {
    n.mv.commands.push_back(Cmd::Teleport {
        x: x as f64,
        y: y as f64,
        z: z as f64,
        heading: heading as f64,
    });
}

/// MobMovementManager::PushRotateTo
/// PushRotateTo
fn push_rotate(n: &mut Npc, to: f32, mode: Mode) {
    let from = fix_heading(n.position[3]);
    let to = fix_heading(to);
    let mut diff = to - from;
    if diff.abs() < 0.001 {
        return;
    }
    while (diff as f64) < -256.0 {
        diff = (diff as f64 + 512.0) as f32;
    }
    while diff > 256.0 {
        diff = (diff as f64 - 512.0) as f32;
    }
    n.mv.commands.push_back(Cmd::Rotate {
        to: to as f64,
        dir: if diff > 0.0 { 1.0 } else { -1.0 },
        mode,
        started: false,
    });
}

/// MobMovementManager::RotateTo: only when nothing else is queued.
pub fn rotate_to(n: &mut Npc, to: f32, mode: Mode) {
    if !n.mv.commands.is_empty() {
        return;
    }
    push_rotate(n, to, mode);
}

/// (`Mob::Teleport` calls it with the mob's own heading)
/// MobMovementManager::Teleport: the queue is replaced by the teleport.
///
/// A mob that follows something (a bot, a pet, anything with a follow id) also has its navigation goal set to where the teleport ends: in the
/// C++ the AI thinks only now and then, so the next movement pass (every frame) runs the queued teleport first; here
/// the AI runs every pass, and its first `NavigateTo` after the followed mob has moved (the goal is the old one) would
/// clear the commands. With the goal at the teleport's end `NavigateTo` sees the same goal and a command waiting, and
/// leaves it.
pub fn teleport(n: &mut Npc, x: f32, y: f32, z: f32, heading: f32) {
    n.mv.commands.clear();
    push_teleport(n, x, y, z, heading);
    if n.follow_id != 0 || n.bot.is_some() || n.pet.is_some() {
        let now_s = crate::timer::current_time64() as f64 / 1000.0;
        n.mv.nav = [x as f64, y as f64, z as f64, 0.0, now_s];
    }
}

/// MobMovementManager::StopNavigation
pub fn stop_navigation(n: &mut Npc) {
    n.mv.nav[..4].fill(0.0);
    if n.mv.commands.is_empty() {
        n.mv.commands.push_back(Cmd::Stop);
        return;
    }
    if !n.moving {
        n.mv.commands.clear();
        return;
    }
    n.mv.commands.clear();
    n.mv.commands.push_back(Cmd::Stop);
}

/// MobMovementManager::NavigateTo
pub fn navigate_to(ctx: &mut Ctx, n: &mut Npc, x: f32, y: f32, z: f32, mode: Mode) {
    if is_position_equal_within_certain_z(&Vec3::new(x, y, z), &v3(&n.position), 6.0) {
        return;
    }
    let now = current_time_s(ctx);
    let nav = n.mv.nav;
    if now - nav[4] > 0.5 {
        let within = is_position_within_simple_cylinder(
            &Vec3::new(x, y, z),
            &Vec3::new(nav[0] as f32, nav[1] as f32, nav[2] as f32),
            1.5,
            6.0,
        );
        let heading_match = is_heading_equal(0.0, nav[3] as f32);
        if !within || !heading_match || n.mv.commands.is_empty() {
            n.mv.commands.clear();
            update_path(ctx, n, x, y, z, mode);
            n.mv.nav = [x as f64, y as f64, z as f64, 0.0, now];
        }
    }
}

/// Mob::NavigateTo: run or walk by IsRunning.
pub fn mob_navigate_to(ctx: &mut Ctx, n: &mut Npc, x: f32, y: f32, z: f32) {
    let m = if n.is_running {
        Mode::Running
    } else {
        Mode::Walking
    };
    navigate_to(ctx, n, x, y, z, m);
}

/// Mob::RotateTo: by IsRunning.
pub fn mob_rotate_to(n: &mut Npc, h: f32) {
    let m = if n.is_running {
        Mode::Running
    } else {
        Mode::Walking
    };
    rotate_to(n, h, m);
}

/// MobMovementManager::UpdatePath
fn update_path(ctx: &mut Ctx, n: &mut Npc, x: f32, y: f32, z: f32, mode: Mode) {
    if ctx.map.is_none() || ctx.water.is_none() {
        push_move(n, MoveKind::Move, x, y, z, mode);
        n.mv.commands.push_back(Cmd::Stop);
        return;
    }
    let dest = Vec3::new(x, y, z);
    let here = v3(&n.position);
    if n.is_boat {
        // MobMovementManager::UpdatePathBoat
        // UpdatePathBoat
        let to = calculate_heading_angle_between_positions(n.position[0], n.position[1], x, y);
        push_rotate(n, to, mode);
        push_move(n, MoveKind::Swim, x, y, z, mode);
        n.mv.commands.push_back(Cmd::Stop);
    } else if n.npc_type.underwater {
        update_path_underwater(ctx, n, x, y, z, mode);
    } else if n.combat.target.is_some()
        && n.flymode == GRAVITY_FLYING
        && check_los_fn(ctx.map, n, x, y, z, n.ai.target_size)
    {
        // a flier that sees its target flies straight there (MobMovementManager::PushFlyTo)
        push_move(n, MoveKind::Fly, x, y, z, mode);
        n.mv.commands.push_back(Cmd::Stop);
    } else if n.flymode == crate::npc::GRAVITY_WATER
        && ctx.in_liquid(here)
        && ctx.in_liquid(dest)
        && ctx.map.is_some_and(|m| m.check_los(here, dest))
    {
        push_move(n, MoveKind::Swim, x, y, z, mode);
        n.mv.commands.push_back(Cmd::Stop);
    } else {
        update_path_ground(ctx, n, x, y, z, mode);
    }
}

/// AdjustRoute: nodes out of liquid go to FindBestZ + the mob's z offset.
fn adjust_route(ctx: &Ctx, route: &mut [eq_map::pathfinder::PathNode], offset: f32) {
    let (Some(map), Some(_)) = (ctx.map, ctx.water) else {
        return;
    };
    for node in route.iter_mut() {
        if !ctx.in_liquid(node.pos) {
            // by reference, as the C++: a node with no floor keeps the height adjust
            let best_z = map.find_best_z(&mut node.pos, None);
            if best_z != BEST_Z_INVALID {
                node.pos.z = best_z + offset;
            }
        }
    }
}

/// The node loop shared by UpdatePathGround and UpdatePathUnderwater.
fn push_route(
    ctx: &Ctx,
    n: &mut Npc,
    route: &[eq_map::pathfinder::PathNode],
    mode: Mode,
    swim_only: bool,
) {
    let mut first_node = true;
    for i in 0..route.len() {
        if i + 1 >= route.len() {
            continue;
        }
        let current = route[i];
        let previous_pos = current.pos;
        let next = route[i + 1];
        if first_node {
            if mode == Mode::Walking {
                let h = calculate_heading_angle_between_positions(
                    n.position[0],
                    n.position[1],
                    next.pos.x,
                    next.pos.y,
                );
                push_rotate(n, h, mode);
            }
            first_node = false;
        }
        if next.teleport && next.pos.x != 0.0 && next.pos.y != 0.0 {
            let h = calculate_heading_angle_between_positions(
                current.pos.x,
                current.pos.y,
                next.pos.x,
                next.pos.y,
            );
            push_teleport(n, next.pos.x, next.pos.y, next.pos.z, h);
        } else if !next.teleport {
            let kind = if swim_only || ctx.in_liquid(previous_pos) {
                MoveKind::Swim
            } else {
                MoveKind::Move
            };
            push_move(n, kind, next.pos.x, next.pos.y, next.pos.z, mode);
        }
    }
}

/// MobMovementManager::UpdatePathGround
fn update_path_ground(ctx: &mut Ctx, n: &mut Npc, x: f32, y: f32, z: f32, mode: Mode) {
    let opts = path_opts(ctx, n);
    let (mut partial, mut stuck) = (false, false);
    let mut route = ctx.pathing.find_path(
        &v3(&n.position),
        &Vec3::new(x, y, z),
        &mut partial,
        &mut stuck,
        &opts,
    );
    if route.is_empty() {
        handle_stuck(n, x, y, z, mode);
        return;
    }
    adjust_route(ctx, &mut route, n.z_offset());
    if !stuck {
        let no_valid_path = route
            .iter()
            .all(|c| c.pos.x == n.position[0] && c.pos.y == n.position[1]);
        if no_valid_path {
            let h = calculate_heading_angle_between_positions(n.position[0], n.position[1], x, y);
            push_teleport(n, x, y, z, h);
            return;
        }
    }
    push_route(ctx, n, &route, mode, false);
    if stuck {
        handle_stuck(n, x, y, z, mode);
    } else {
        n.mv.commands.push_back(Cmd::Stop);
    }
}

/// MobMovementManager::UpdatePathUnderwater
fn update_path_underwater(ctx: &mut Ctx, n: &mut Npc, x: f32, y: f32, z: f32, mode: Mode) {
    let here = v3(&n.position);
    let dest = Vec3::new(x, y, z);
    if ctx.in_liquid(here)
        && ctx.in_liquid(dest)
        && ctx.map.is_some_and(|m| m.check_los(here, dest))
    {
        push_move(n, MoveKind::Swim, x, y, z, mode);
        n.mv.commands.push_back(Cmd::Stop);
        return;
    }
    let opts = path_opts(ctx, n);
    let (mut partial, mut stuck) = (false, false);
    let mut route = ctx
        .pathing
        .find_path(&here, &dest, &mut partial, &mut stuck, &opts);
    if route.is_empty() {
        handle_stuck(n, x, y, z, mode);
        return;
    }
    adjust_route(ctx, &mut route, n.z_offset());
    if let Some(cut) = route.iter().position(|c| !ctx.in_liquid(c.pos)) {
        stuck = true;
        route.truncate(cut);
    }
    if route.is_empty() {
        handle_stuck(n, x, y, z, mode);
        return;
    }
    push_route(ctx, n, &route, mode, true);
    if stuck {
        handle_stuck(n, x, y, z, mode);
    } else {
        n.mv.commands.push_back(Cmd::Stop);
    }
}

/// MobMovementManager::HandleStuckBehavior (the switch is on the raw value, as the C++).
fn handle_stuck(n: &mut Npc, x: f32, y: f32, z: f32, mode: Mode) {
    match n.npc_type.stuck_behavior {
        0 => {
            push_move(n, MoveKind::Move, x, y, z, mode);
            n.mv.commands.push_back(Cmd::Stop);
        }
        1 => {
            push_teleport(n, x, y, z, 0.0);
            n.mv.commands.push_back(Cmd::Stop);
        }
        2 => n.mv.commands.push_back(Cmd::Stop),
        // MobMovementManager::PushEvadeCombat
        3 => n.mv.commands.push_back(Cmd::EvadeCombat),
        _ => {}
    }
}

/// MobMovementManager::Process for one mob: run commands until one is not finished.
pub fn process(ctx: &mut Ctx, n: &mut Npc) {
    while let Some(mut cmd) = n.mv.commands.pop_front() {
        if run_command(ctx, n, &mut cmd) {
            continue;
        }
        n.mv.commands.push_front(cmd);
        break;
    }
}

/// IMovementCommand::Process. True = done.
fn run_command(ctx: &mut Ctx, n: &mut Npc, cmd: &mut Cmd) -> bool {
    match cmd {
        Cmd::Rotate {
            to,
            dir,
            mode,
            started,
        } => {
            let speed: f64 = if *mode == Mode::Running { 200.0 } else { 16.0 };
            let mut from = fix_heading_misc(n.position[3]);
            let to = fix_heading_misc(*to as f32);
            let mut diff = to - from;
            while (diff as f64) < -256.0 {
                diff = (diff as f64 + 512.0) as f32;
            }
            while diff > 256.0 {
                diff = (diff as f64 - 512.0) as f32;
            }
            let dist = diff.abs();
            if !*started {
                *started = true;
                n.turning = true;
                set_moving(n, true);
                if dist > 15.0 && speed > 0.0 && speed <= 25.0 {
                    send(ctx, n, *dir * speed, 0, RANGE_CLOSE);
                }
            }
            let td = speed * 19.0 * ctx.frame_time;
            if td >= dist as f64 {
                n.position[3] = to;
                set_moving(n, false);
                send(ctx, n, 0.0, 0, RANGE_CLOSE_MEDIUM);
                n.turning = false;
                return true;
            }
            from = (from as f64 + td * *dir) as f32;
            n.position[3] = fix_heading_misc(from);
            false
        }
        Cmd::Move {
            kind,
            x,
            y,
            z,
            mode,
            started,
            last_sent_time,
            last_sent_speed,
            total_h_dist,
            total_v_dist,
            moved_since_correction,
        } => {
            let now = current_time_s(ctx);
            // a running NPC that is fleeing (IsFeared) moves at GetFearSpeed
            let feared = *mode == Mode::Running && (n.ai.is_feared() || n.buffs.feared);
            let current_speed = if feared {
                crate::ai::fear_speed(
                    crate::ai::base_fear_speed(n.runspeed, n.base_runspeed),
                    n.base_walkspeed,
                    n.base_runspeed,
                    i32::from(n.hp_ratio()),
                    n.buffs.speed,
                    n.held(),
                )
            } else if *mode == Mode::Running {
                n.runspeed_int()
            } else {
                n.walkspeed_int()
            };
            let fixz = ctx.rules.b("Map:FixZWhenPathing");
            if !*started {
                *started = true;
                set_moving(n, true);
                n.position[3] = calculate_heading_angle_between_positions(
                    n.position[0],
                    n.position[1],
                    *x as f32,
                    *y as f32,
                );
                *last_sent_speed = current_speed;
                *last_sent_time = now;
                *total_h_dist =
                    distance_no_z(&v3(&n.position), &Vec3::new(*x as f32, *y as f32, 0.0)) as f64;
                *total_v_dist = *z - n.position[2] as f64;
                send(ctx, n, 0.0, current_speed, RANGE_CLOSE_MEDIUM);
            }
            let resend_after = match kind {
                MoveKind::Move => 5.0,
                MoveKind::Fly => 0.5,
                MoveKind::Swim => 1.5,
            };
            if current_speed != *last_sent_speed {
                if *kind == MoveKind::Move && fixz {
                    fix_z(ctx, n);
                }
                if *kind != MoveKind::Swim {
                    *moved_since_correction = 0.0;
                }
                *last_sent_speed = current_speed;
                *last_sent_time = now;
                send(ctx, n, 0.0, current_speed, RANGE_CLOSE_MEDIUM);
            }
            if now - *last_sent_time >= resend_after {
                if *kind == MoveKind::Move && fixz {
                    fix_z(ctx, n);
                }
                if *kind != MoveKind::Swim {
                    *moved_since_correction = 0.0;
                }
                *last_sent_speed = current_speed;
                *last_sent_time = now;
                send(ctx, n, 0.0, current_speed, RANGE_CLOSE_MEDIUM);
            }
            let pos = Vec2::new(n.position[0], n.position[1]);
            let tar = Vec2::new(*x as f32, *y as f32);
            let d = Vec2::new(tar.x - pos.x, tar.y - pos.y);
            // glm::distance(pos, tar) = length(tar - pos)
            let mut len = d.dot(d).sqrt() as f64;
            if len == 0.0 {
                return true;
            }
            n.moved = true;
            let inv = 1.0 / d.dot(d).sqrt();
            let ndir = Vec2::new(d.x * inv, d.y * inv);
            let distance_moved =
                ctx.frame_time * current_speed as f64 * 0.4f32 as f64 * 1.45f32 as f64;
            if distance_moved > len {
                n.position[0] = *x as f32;
                n.position[1] = *y as f32;
                n.position[2] = *z as f32;
                if *kind != MoveKind::Swim && fixz {
                    fix_z(ctx, n);
                }
                return true;
            }
            let step = distance_moved as f32;
            let npos = Vec2::new(pos.x + ndir.x * step, pos.y + ndir.y * step);
            len -= distance_moved;
            let traveled = *total_h_dist - len;
            let start_z = *z - *total_v_dist;
            let z_at_pos = start_z + (*total_v_dist * (traveled / *total_h_dist));
            n.position[0] = npos.x;
            n.position[1] = npos.y;
            n.position[2] = z_at_pos as f32;
            if *kind == MoveKind::Move && fixz {
                *moved_since_correction += distance_moved;
                let every = if n.combat.hate.is_empty() { 10.0 } else { 1.0 };
                if *moved_since_correction > every {
                    *moved_since_correction = 0.0;
                    fix_z(ctx, n);
                }
            }
            false
        }
        Cmd::Teleport { x, y, z, heading } => {
            n.position[0] = *x as f32;
            n.position[1] = *y as f32;
            n.position[2] = *z as f32;
            n.position[3] = fix_heading(*heading as f32);
            send(ctx, n, 0.0, 0, RANGE_ANY);
            true
        }
        Cmd::Stop => {
            if n.moving {
                set_moving(n, false);
                if ctx.rules.b("Map:FixZWhenPathing") {
                    fix_z(ctx, n);
                }
                send(ctx, n, 0.0, 0, RANGE_CLOSE_MEDIUM);
            }
            true
        }
        Cmd::EvadeCombat => {
            if n.moving {
                set_moving(n, false);
                send(ctx, n, 0.0, 0, RANGE_CLOSE_MEDIUM);
            }
            n.mv.evade = true;
            false
        }
    }
}

/// Mob::SetMoving: also clears m_Delta.
fn set_moving(n: &mut Npc, m: bool) {
    n.moving = m;
    n.delta = [0.0; 4];
}

// ---- waypoints.cpp --------------------------------------------------------------------------

/// NPC::AI_SetRoambox(distance, max_x, min_x, max_y, min_y, delay, min_delay)
#[allow(clippy::too_many_arguments)]
pub fn ai_set_roambox(
    n: &mut Npc,
    distance: f32,
    max_x: f32,
    min_x: f32,
    max_y: f32,
    min_y: f32,
    delay: u32,
    min_delay: u32,
) {
    let r = &mut n.roambox;
    r.distance = distance;
    r.max_x = max_x;
    r.min_x = min_x;
    r.max_y = max_y;
    r.min_y = min_y;
    r.dest_x = max_x + 1.0;
    r.delay = delay;
    r.min_delay = min_delay;
}

/// NPC::UpdateWaypoint
pub fn update_waypoint(n: &mut Npc, wp_index: i32) {
    if wp_index >= n.wp.list.len() as i32 {
        return;
    }
    // Fixed vs C++: a negative index would read before the vector
    let Some(w) = usize::try_from(wp_index)
        .ok()
        .and_then(|i| n.wp.list.get(i))
    else {
        return;
    };
    n.wp.current = [w.x, w.y, w.z, w.heading];
    n.wp.cur_wp_pause = w.pause;
}

/// NPC::SetWaypointPause (case 0's `/ 2` binds to the roll, as in the C++).
pub fn set_waypoint_pause(n: &mut Npc, rng: &mut dyn ZoneRandom) {
    let p = n.wp.cur_wp_pause;
    if p > 0 {
        match n.wp.pausetype {
            0 => {
                let r = rng.int(0, p - 1);
                n.ai_walking_timer
                    .start(((p - r / 2) as u32).wrapping_mul(1000));
            }
            1 => n.ai_walking_timer.start((p as u32).wrapping_mul(1000)),
            2 => {
                let r = rng.int(0, p - 1);
                n.ai_walking_timer.start((r as u32).wrapping_mul(1000));
            }
            _ => {}
        }
    }
}

/// NPC::GetClosestWaypoint
pub fn get_closest_waypoint(n: &Npc, loc: Vec3) -> i32 {
    if n.wp.list.len() <= 1 {
        return 0;
    }
    let mut closest = 0;
    let mut closest_dist = 9_999_999.0f32;
    for (i, w) in n.wp.list.iter().enumerate() {
        let d = eq_map::position::distance_squared(&loc, &Vec3::new(w.x, w.y, w.z));
        if d < closest_dist {
            closest_dist = d;
            closest = i as i32;
        }
    }
    closest
}

/// NPC::GetClosestWaypoints: the `count` nearest (a stable sort by squared distance).
pub fn get_closest_waypoints(n: &Npc, count: usize, loc: Vec3) -> Vec<Wp> {
    if n.wp.list.len() <= count {
        return n.wp.list.clone();
    }
    let mut d: Vec<(f32, usize)> =
        n.wp.list
            .iter()
            .enumerate()
            .map(|(i, w)| {
                let cx = (w.x - loc.x) * (w.x - loc.x);
                let cy = (w.y - loc.y) * (w.y - loc.y);
                let cz = (w.z - loc.z) * (w.z - loc.z);
                (cx + cy + cz, i)
            })
            .collect();
    // std::list::sort is stable; NaN compares false both ways like the C++ lambda
    d.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal));
    d.iter().take(count).map(|&(_, i)| n.wp.list[i]).collect()
}

/// NPC::CalculateNewWaypoint
pub fn calculate_new_waypoint(n: &mut Npc, map: Option<&Map>, rng: &mut dyn ZoneRandom) {
    let size = n.size;
    calculate_new_waypoint_los(n, &|n, x, y, z| check_los_fn(map, n, x, y, z, size), rng);
}

/// Line of sight from the NPC to a point (Mob::CheckLosFN with the NPC's size).
pub type Los<'a> = &'a dyn Fn(&Npc, f32, f32, f32) -> bool;

/// CalculateNewWaypoint with the line-of-sight test given (GridRand5LoS uses it).
pub fn calculate_new_waypoint_los(n: &mut Npc, los: Los, rng: &mut dyn ZoneRandom) {
    let old_wp = n.wp.cur_wp;
    let reached_end = n.wp.cur_wp == n.wp.max_wp - 1;
    let reached_beginning = n.wp.cur_wp == 0;
    match n.wp.wandertype {
        GRID_CIRCULAR => {
            n.wp.cur_wp = if reached_end { 0 } else { n.wp.cur_wp + 1 };
        }
        GRID_RANDOM10 => {
            let closest = get_closest_waypoints(n, 10, v3(&n.position));
            if !closest.is_empty() {
                let i = rng.int(0, closest.len() as i32 - 1);
                n.wp.cur_wp = closest[i.clamp(0, closest.len() as i32 - 1) as usize].index;
            }
        }
        GRID_RANDOM | GRID_CENTER_POINT => {
            if n.wp.wandertype == GRID_CENTER_POINT && !reached_beginning {
                n.wp.cur_wp = 0;
            } else {
                // Waypoints.size() - 1 is a size_t: -1 wraps (to -1 as the int argument, and
                // to SIZE_MAX in the comparisons), as in the C++
                let last = (n.wp.list.len() as u64).wrapping_sub(1);
                n.wp.cur_wp = rng.int(0, last as i32);
                if n.wp.cur_wp == old_wp
                    || (n.wp.wandertype == GRID_CENTER_POINT && n.wp.cur_wp == 0)
                {
                    if n.wp.cur_wp as i64 as u64 == last {
                        if n.wp.cur_wp > 0 {
                            n.wp.cur_wp -= 1;
                        }
                    } else if n.wp.cur_wp == 0 && last > 0 {
                        n.wp.cur_wp += 1;
                    }
                }
            }
        }
        GRID_RANDOM_CENTER_POINT => {
            // Fixed vs C++: Waypoints[cur_wp] out of range reads past the vector (treated as false)
            let on_center = usize::try_from(n.wp.cur_wp)
                .ok()
                .and_then(|i| n.wp.list.get(i))
                .is_some_and(|w| w.centerpoint);
            let pool: Vec<i32> =
                n.wp.list
                    .iter()
                    .filter(|w| w.index != n.wp.cur_wp && (on_center != w.centerpoint))
                    .map(|w| w.index)
                    .collect();
            if pool.is_empty() {
                n.wp.cur_wp = 0;
            } else {
                let i = rng.roll0(pool.len() as i32);
                n.wp.cur_wp = pool[i.clamp(0, pool.len() as i32 - 1) as usize];
            }
        }
        GRID_PATROL => {
            if reached_end {
                n.wp.patrol = 1;
            } else if reached_beginning {
                n.wp.patrol = 0;
            }
            n.wp.cur_wp += if n.wp.patrol == 1 { -1 } else { 1 };
        }
        GRID_ONE_WAY_REPOP | GRID_ONE_WAY_DEPOP => n.wp.cur_wp += 1,
        GRID_RAND5_LOS => {
            let mut closest = get_closest_waypoints(n, 5, v3(&n.position));
            closest.retain(|w| los(n, w.x, w.y, w.z));
            if !closest.is_empty() {
                let i = rng.int(0, closest.len() as i32 - 1);
                n.wp.cur_wp = closest[i.clamp(0, closest.len() as i32 - 1) as usize].index;
            }
        }
        GRID_RANDOM_PATH => calculate_random_path(n, rng),
        _ => {}
    }
    if n.wp.cur_wp < 0 {
        n.wp.cur_wp = old_wp;
    }
    if n.wp.cur_wp != old_wp {
        update_waypoint(n, n.wp.cur_wp);
    }
}

/// The GridRandomPath case of CalculateNewWaypoint.
fn calculate_random_path(n: &mut Npc, rng: &mut dyn ZoneRandom) {
    if n.wp.list.is_empty() {
        n.wp.cur_wp = 0;
        return;
    }
    let cur = n.wp.cur_wp;
    let at = |i: i32| {
        usize::try_from(i)
            .ok()
            .and_then(|i| n.wp.list.get(i))
            .copied()
    };
    if cur == n.wp.patrol {
        let mut chosen = false;
        if !at(cur).is_some_and(|w| w.centerpoint) {
            let centers: Vec<i32> =
                n.wp.list
                    .iter()
                    .filter(|w| w.index != cur && w.centerpoint)
                    .map(|w| w.index)
                    .collect();
            if centers.len() == 1 {
                n.wp.patrol = centers[0];
                chosen = true;
            } else if centers.len() > 1 {
                let i = rng.roll0(centers.len() as i32);
                n.wp.patrol = centers[i.clamp(0, centers.len() as i32 - 1) as usize];
                chosen = true;
            }
        }
        if chosen {
            // the C++ `break`s out of the switch here: cur_wp is not stepped
            return;
        }
        // Fixed vs C++: with no candidate waypoint the C++ indexes an empty vector (and can loop
        // forever); the patrol target stays put instead.
        let pool: Vec<i32> =
            n.wp.list
                .iter()
                .filter(|w| w.index != cur && w.pause >= 0 && !w.centerpoint)
                .map(|w| w.index)
                .collect();
        if !pool.is_empty() {
            while n.wp.patrol == cur {
                let i = rng.roll0(pool.len() as i32);
                n.wp.patrol = pool[i.clamp(0, pool.len() as i32 - 1) as usize];
            }
        }
    }
    if n.wp.patrol > cur {
        n.wp.cur_wp = cur + 1;
    } else {
        n.wp.cur_wp = cur - 1;
    }
}

/// NPC::AssignWaypoints(grid_id, start_wp) with the zone's loaded grids.
pub fn assign_waypoints(
    n: &mut Npc,
    grid_id: i32,
    start_wp: i32,
    grids: &[Grid],
    entries: &[GridEntries],
    map: Option<&Map>,
    rng: &mut dyn ZoneRandom,
) {
    let size = n.size;
    let los = |n: &Npc, x, y, z| check_los_fn(map, n, x, y, z, size);
    assign_waypoints_los(n, grid_id, start_wp, grids, entries, &los, rng);
}

/// AssignWaypoints with the line-of-sight test given.
pub fn assign_waypoints_los(
    n: &mut Npc,
    grid_id: i32,
    start_wp: i32,
    grids: &[Grid],
    entries: &[GridEntries],
    los: Los,
    rng: &mut dyn ZoneRandom,
) {
    if grid_id == 0 {
        return;
    }
    if grid_id < 0 {
        n.wp.grid = grid_id;
        return;
    }
    n.wp.list.clear();
    n.wp.roamer = false;
    // GridRepository::GetGrid: the first grid with that id
    let Some(g) = grids.iter().find(|g| g.id == grid_id) else {
        return;
    };
    n.wp.wandertype = g.r#type;
    n.wp.pausetype = g.type2;
    n.wp.grid = grid_id;
    n.wp.roamer = true;
    n.wp.max_wp = 0;
    for e in entries.iter().filter(|e| e.gridid == grid_id) {
        n.wp.list.push(Wp {
            index: n.wp.max_wp,
            x: e.x,
            y: e.y,
            z: e.z,
            pause: e.pause,
            heading: e.heading,
            centerpoint: e.centerpoint != 0,
        });
        n.wp.max_wp += 1;
    }
    n.wp.cur_wp = start_wp;
    update_waypoint(n, start_wp);
    set_waypoint_pause(n, rng);
    if n.wp.wandertype == GRID_RANDOM_PATH {
        n.wp.cur_wp = get_closest_waypoint(n, v3(&n.position));
        n.wp.patrol = n.wp.cur_wp;
    }
    if matches!(
        n.wp.wandertype,
        GRID_RANDOM10 | GRID_RANDOM | GRID_RAND5_LOS
    ) {
        calculate_new_waypoint_los(n, los, rng);
    }
}

// ---- mob_ai.cpp -----------------------------------------------------------------------------

/// Mob::RandomTimer
pub fn random_timer(rng: &mut dyn ZoneRandom, min: i32, max: i32) -> u32 {
    if min != 0 && max != 0 && min < max {
        rng.int(min, max) as u32
    } else {
        14000
    }
}

/// SetAppearance(eaStanding, false) during movement: the caller sends the packet.
fn set_standing(n: &mut Npc, appearance_changes: &mut Vec<(u16, u8)>) {
    if n.appearance != crate::npc::EA_STANDING {
        n.appearance = crate::npc::EA_STANDING;
        appearance_changes.push((n.id, crate::npc::EA_STANDING));
    }
}

/// Mob::AI_Process for an idle NPC (not engaged, not a pet, not casting): the think timer,
/// then AI_DoMovement on the movement timer. The NPC aggro scans (combat.rs, aggro.rs) and idle casting
/// (npc_spells.rs) are run by the server's NPC pass.
pub fn ai_process(
    ctx: &mut Ctx,
    n: &mut Npc,
    rng: &mut dyn ZoneRandom,
    appearance_changes: &mut Vec<(u16, u8)>,
) -> Option<Outcome> {
    // attack_timer.Check(false): the attack timer (2000 ms from the constructor) is never
    // started for an idle NPC here, so only the think timer gates the pass.
    if !n.ai_think_timer.check() {
        return None;
    }
    if n.moving && n.ai_scan_door_timer.check() {
        n.wp.scan_doors = true;
    }
    if n.ai_movement_timer.check() && n.time_until_can_move < ctx.now {
        if ctx.rules.b("NPC:SmartLastFightingDelayMoving") && !n.combat.feign_memory.is_empty() {
            n.last_fighting_delay_zero = true;
        }
        return ai_do_movement(ctx, n, rng, appearance_changes);
    }
    None
}

/// `Mob::ClearFeignMemory` with its `minLastFightingDelayMoving` / `max...` reset to the rules.
fn clear_feign_memory(n: &mut Npc) {
    n.combat.clear_feign_memory();
    n.last_fighting_delay_zero = false;
}

/// NPC::AI_DoMovement
pub fn ai_do_movement(
    ctx: &mut Ctx,
    n: &mut Npc,
    rng: &mut dyn ZoneRandom,
    appearance_changes: &mut Vec<(u16, u8)>,
) -> Option<Outcome> {
    if n.movespeed() <= 0.0 {
        return None;
    }
    if n.roambox.distance > 0.0 {
        handle_roambox(ctx, n, rng);
        return None;
    }
    if n.wp.roamer {
        if n.ai_walking_timer.check() {
            n.wp.pause_timer_complete = true;
            n.ai_walking_timer.disable();
        }
        let gridno = n.wp.grid;
        if gridno > 0 || n.wp.cur_wp == WP_QUEST_CONTROL_NO_GRID {
            if n.wp.pause_timer_complete {
                return ai_setup_next_waypoint(n, ctx.map, rng, appearance_changes);
            } else if !n.ai_walking_timer.enabled() {
                let mut do_move = true;
                let cw = n.wp.current;
                if is_position_equal2(
                    &Vec2::new(cw[0], cw[1]),
                    &Vec2::new(n.position[0], n.position[1]),
                ) {
                    if n.wp.wandertype == GRID_RANDOM_PATH {
                        if n.wp.cur_wp == n.wp.patrol {
                            if n.wp.cur_wp_pause == 0 {
                                let len = n.wp.list.len() as i32;
                                // the C++ tests size >= cur_wp, then reads Waypoints[cur_wp]
                                let here = usize::try_from(n.wp.cur_wp)
                                    .ok()
                                    .and_then(|i| n.wp.list.get(i))
                                    .map_or(0, |w| w.pause);
                                if len >= n.wp.cur_wp && here != 0 {
                                    n.wp.cur_wp_pause = here;
                                } else if len > 0 && n.wp.list[0].pause != 0 {
                                    n.wp.cur_wp_pause = n.wp.list[0].pause;
                                } else {
                                    n.wp.cur_wp_pause = 38;
                                }
                            }
                        } else {
                            n.wp.cur_wp_pause = 0;
                        }
                    }
                    set_waypoint_pause(n, rng);
                    set_standing(n, appearance_changes);
                    if n.wp.cur_wp_pause > 0 && n.wp.current[3] >= 0.0 {
                        let h = n.wp.current[3];
                        mob_rotate_to(n, h);
                    }
                    // EVENT_WAYPOINT_ARRIVE: raised by the zone's pass for the waypoint marked here, on arrival and
                    // before the pause
                    n.wp.arrived = Some(n.wp.cur_wp);
                    do_move = false;
                    if n.wp.cur_wp == WP_QUEST_CONTROL_NO_GRID {
                        let o = ai_setup_next_waypoint(n, ctx.map, rng, appearance_changes);
                        if o.is_some() {
                            return o;
                        }
                    }
                    // wipe feign memory since we reached our first waypoint
                    if n.wp.cur_wp == 1 {
                        clear_feign_memory(n);
                    }
                    if n.wp.cur_wp_pause == 0 {
                        n.wp.pause_timer_complete = true;
                        let o = ai_setup_next_waypoint(n, ctx.map, rng, appearance_changes);
                        if o.is_some() {
                            return o;
                        }
                        do_move = true;
                    }
                }
                if do_move {
                    let c = n.wp.current;
                    mob_navigate_to(ctx, n, c[0], c[1], c[2]);
                }
            }
        } else if gridno < 0 && n.wp.pause_timer_complete {
            n.wp.grid = n.wp.grid.wrapping_neg();
            set_standing(n, appearance_changes);
            calculate_new_waypoint(n, ctx.map, rng);
        }
    } else if n.guard_point[3] != 0.0 {
        // IsGuarding
        let at_gp = is_position_equal_within_certain_z(&v3(&n.position), &v3(&n.guard_point), 15.0);
        if at_gp {
            if n.moved {
                clear_feign_memory(n);
                n.moved = false;
                // no target: RotateTo(guard heading)
                let h = n.guard_point[3];
                mob_rotate_to(n, h);
                if n.appearance != n.guard_anim {
                    n.appearance = n.guard_anim;
                    appearance_changes.push((n.id, n.guard_anim));
                }
            }
        } else {
            let g = n.guard_point;
            mob_navigate_to(ctx, n, g[0], g[1], g[2]);
        }
    }
    None
}

/// NPC::AI_SetupNextWaypoint (the spawn point's NPC pointer is cleared by the caller on Depop).
fn ai_setup_next_waypoint(
    n: &mut Npc,
    map: Option<&Map>,
    rng: &mut dyn ZoneRandom,
    appearance_changes: &mut Vec<(u16, u8)>,
) -> Option<Outcome> {
    if n.wp.wandertype == GRID_ONE_WAY_REPOP && n.wp.cur_wp == n.wp.max_wp {
        return Some(Outcome::Depop(true));
    }
    if n.wp.wandertype == GRID_ONE_WAY_DEPOP && n.wp.cur_wp == n.wp.max_wp {
        return Some(Outcome::Depop(false));
    }
    n.wp.pause_timer_complete = false;
    if n.wp.cur_wp == WP_QUEST_CONTROL_NO_GRID {
        n.wp.roamer = false;
        n.wp.cur_wp = 0;
    }
    set_standing(n, appearance_changes);
    n.wp.open_doors_near = true; // entity_list.OpenDoorsNear(this)
    if !n.wp.distracted_from_grid {
        n.wp.departed = Some(n.wp.cur_wp);
        if n.wp.grid > 0 {
            calculate_new_waypoint(n, map, rng);
        }
    } else {
        n.wp.distracted_from_grid = false;
    }
    None
}

/// NPC::HandleRoambox
pub fn handle_roambox(ctx: &mut Ctx, n: &mut Npc, rng: &mut dyn ZoneRandom) {
    let rb = n.roambox;
    let delay_bounds = |rng: &mut dyn ZoneRandom| {
        let move_delay = rb.delay.max(rb.min_delay) as i32;
        let max = if move_delay > 0 {
            move_delay
        } else {
            rb.min_delay as i32 * 4
        };
        random_timer(rng, rb.min_delay as i32, max)
    };
    if n.wp.cur_wp == WP_ROAMBOX_PAUSE && !n.moving {
        let t = delay_bounds(rng);
        n.time_until_can_move = ctx.now.wrapping_add(u64::from(t));
        n.wp.cur_wp = 0;
        return;
    }
    if n.moving || n.time_until_can_move >= ctx.now {
        return;
    }
    let mut can_path = false;
    for _ in 0..10 {
        let move_x = rng.real(-rb.distance as f64, rb.distance as f64) as f32;
        let move_y = rng.real(-rb.distance as f64, rb.distance as f64) as f32;
        let rx = (n.position[0] + move_x).clamp_like_eq(rb.min_x, rb.max_x);
        let ry = (n.position[1] + move_y).clamp_like_eq(rb.min_y, rb.max_y);
        let rz = get_ground_z(ctx.map, n, rx, ry);
        if (rz - n.position[2]).abs() > 100.0 {
            continue;
        }
        for h in [0.0f32, 250.0, -250.0] {
            if can_path_to(ctx, n, rx, ry, rz + h) {
                can_path = true;
                break;
            }
        }
        if !can_path {
            continue;
        }
        let r = &mut n.roambox;
        r.dest_x = rx;
        r.dest_y = ry;
        if r.dest_x == r.min_x || r.dest_x == r.max_x {
            r.dest_x = rng.real(r.min_x as f64, r.max_x as f64) as f32;
        }
        if r.dest_y == r.min_y || r.dest_y == r.max_y {
            r.dest_y = rng.real(r.min_y as f64, r.max_y as f64) as f32;
        }
        if !n.spawned_in_water {
            let gz = get_ground_z(ctx.map, n, n.roambox.dest_x, n.roambox.dest_y);
            n.roambox.dest_z = gz;
            if ctx.map.is_some() && ctx.water.is_some() {
                let p = Vec3::new(n.roambox.dest_x, n.roambox.dest_y, n.roambox.dest_z);
                if ctx.in_liquid(p) && ctx.in_liquid(v3(&n.position)) {
                    n.roambox.dest_x = n.spawn_point[0];
                    n.roambox.dest_y = n.spawn_point[1];
                }
                if ctx.in_liquid(p) {
                    // "My destination is in water and I don't belong there!"
                    return;
                }
            }
        } else {
            n.roambox.dest_z = n.position[2];
            let p = Vec3::new(n.roambox.dest_x, n.roambox.dest_y, n.position[2] + 15.0);
            if ctx.water.is_some() && !ctx.in_liquid(p) {
                n.roambox.dest_x = n.spawn_point[0];
                n.roambox.dest_y = n.spawn_point[1];
                n.roambox.dest_z = n.spawn_point[2];
            }
        }
        n.wp.cur_wp = WP_ROAMBOX_PAUSE;
        let (x, y, z) = (n.roambox.dest_x, n.roambox.dest_y, n.roambox.dest_z);
        mob_navigate_to(ctx, n, x, y, z);
        return;
    }
    let t = delay_bounds(rng);
    n.time_until_can_move = ctx.now.wrapping_add(u64::from(t));
}

/// EQ::Clamp(value, min, max): min when below, max when above (no panic on min > max).
trait ClampLikeEq {
    fn clamp_like_eq(self, lo: f32, hi: f32) -> f32;
}

impl ClampLikeEq for f32 {
    fn clamp_like_eq(self, lo: f32, hi: f32) -> f32 {
        if self < lo {
            lo
        } else if self > hi {
            hi
        } else {
            self
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::npc_types::NpcType;
    use crate::random::Scripted;
    use eq_map::pathfinder::PathfinderNull;
    use std::sync::Arc;

    /// `Mob::GetFixedZ` (waypoints.cpp:781) for a mob that is no `Npc` (a corpse): the map's ground under the
    /// destination plus the mob's z offset; a flying mob keeps its z. `CastRezz` sends a corpse's z this way
    /// (corpse.cpp:2368). Before, the corpse's own z went out unfixed.
    #[test]
    fn fixed_z_puts_a_mob_on_the_ground() {
        // a V1 map: a 100 x 100 floor at z = 0
        let mut b = vec![];
        b.extend(0x0100_0000u32.to_le_bytes());
        b.extend(2u32.to_le_bytes());
        b.extend(0u16.to_le_bytes());
        b.extend(0u32.to_le_bytes());
        let faces: [[f32; 9]; 2] = [
            [0., 0., 0., 100., 0., 0., 100., 100., 0.],
            [0., 0., 0., 100., 100., 0., 0., 100., 0.],
        ];
        for f in faces {
            for v in f.iter().chain(&[0., 0., 1., 0.]) {
                b.extend(v.to_le_bytes());
            }
        }
        let map = Map::from_bytes(&b).unwrap();
        let here = Vec3::new(50.0, 50.0, 3.0);
        assert_eq!(fixed_z(Some(&map), None, here, false, 2.0, here, 5), 2.0);
        assert_eq!(fixed_z(Some(&map), None, here, true, 2.0, here, 5), 3.0);
        assert_eq!(fixed_z(None, None, here, false, 2.0, here, 5), 3.0);
    }

    /// The departure of a waypoint is noted for EVENT_WAYPOINT_DEPART (the zone fires it), and a
    /// distracted NPC does not report one.
    #[test]
    fn leaving_a_waypoint_is_noted_for_the_depart_event() {
        let mut n = npc();
        n.wp.cur_wp = 5;
        let mut changes = vec![];
        let mut rng = Scripted::default();
        assert!(ai_setup_next_waypoint(&mut n, None, &mut rng, &mut changes).is_none());
        assert_eq!(n.wp.departed, Some(5));
        n.wp.departed = None;
        n.wp.distracted_from_grid = true;
        ai_setup_next_waypoint(&mut n, None, &mut rng, &mut changes);
        assert_eq!(n.wp.departed, None);
    }

    /// An NPC that reaches its waypoint is noted for EVENT_WAYPOINT_ARRIVE at once, before the pause; with no
    /// pause the departure is noted in the same pass.
    #[test]
    fn reaching_a_waypoint_is_noted_for_the_arrive_event_before_the_pause() {
        crate::timer::set_for_test(1000);
        let rules = Rules::default();
        for pause in [10, 0] {
            let mut n = npc();
            n.wp.list = (0..3)
                .map(|i| Wp {
                    index: i,
                    x: i as f32 * 50.0,
                    pause,
                    ..Wp::default()
                })
                .collect();
            n.wp.max_wp = 3;
            n.wp.wandertype = GRID_CIRCULAR;
            n.wp.roamer = true;
            n.wp.grid = 7;
            n.wp.cur_wp = 1;
            update_waypoint(&mut n, 1);
            n.position = [50.0, 0.0, 0.0, 0.0];
            let (mut pf, mut out, mut changes) = (PathfinderNull, vec![], vec![]);
            let mut c = ctx(&rules, &mut pf, &mut out, 1000, 0.032);
            ai_do_movement(&mut c, &mut n, &mut Scripted::default(), &mut changes);
            assert_eq!(n.wp.arrived, Some(1), "pause {pause}");
            if pause > 0 {
                assert_eq!((n.wp.departed, n.wp.cur_wp), (None, 1));
                assert!(n.ai_walking_timer.enabled());
            } else {
                assert_eq!((n.wp.departed, n.wp.cur_wp), (Some(1), 2));
            }
        }
    }

    /// `ClearFeignMemory`: reaching the first waypoint, or a guard point after moving, wipes the feign memory
    /// (its ids wait for the server's RemoveXTarget) and the last-fighting delay goes back to the rules.
    #[test]
    fn the_first_waypoint_and_the_guard_point_wipe_feign_memory() {
        let rules = Rules::default();
        let remember = |n: &mut Npc| {
            n.combat.add_feign_memory(7);
            n.last_fighting_delay_zero = true;
        };
        let wiped = |n: &Npc| {
            n.combat.feign_memory.is_empty()
                && !n.combat.feign_remember.enabled()
                && n.combat.feign_forgotten == [7]
                && !n.last_fighting_delay_zero
        };
        let mut n = npc();
        n.wp.list = (0..3)
            .map(|i| Wp {
                index: i,
                x: i as f32 * 50.0,
                ..Wp::default()
            })
            .collect();
        n.wp.max_wp = 3;
        n.wp.wandertype = GRID_CIRCULAR;
        n.wp.roamer = true;
        n.wp.grid = 7;
        n.wp.cur_wp = 1;
        update_waypoint(&mut n, 1);
        n.position = [50.0, 0.0, 0.0, 0.0];
        remember(&mut n);
        let (mut pf, mut out, mut changes) = (PathfinderNull, vec![], vec![]);
        let mut c = ctx(&rules, &mut pf, &mut out, 1000, 0.032);
        ai_do_movement(&mut c, &mut n, &mut Scripted::default(), &mut changes);
        assert!(wiped(&n));

        let mut g = npc();
        g.guard_point = [0.0, 0.0, 0.0, 128.0];
        remember(&mut g);
        ai_do_movement(&mut c, &mut g, &mut Scripted::default(), &mut changes);
        assert!(
            !g.combat.feign_memory.is_empty(),
            "standing at the guard point, not arriving"
        );
        g.moved = true;
        ai_do_movement(&mut c, &mut g, &mut Scripted::default(), &mut changes);
        assert!(wiped(&g));
    }

    /// A 100 x 100 floor at z = 0.
    pub(crate) fn floor() -> Map {
        floors(&[0.])
    }

    /// Level floors over (0, 0)-(100, 100), one at each height.
    pub(crate) fn floors(heights: &[f32]) -> Map {
        let mut m = 0x0100_0000u32.to_le_bytes().to_vec();
        m.extend((2 * heights.len() as u32).to_le_bytes());
        m.extend([0; 6]);
        for &z in heights {
            for f in [
                [0f32, 0., z, 100., 0., z, 100., 100., z],
                [0., 0., z, 100., 100., z, 0., 100., z],
            ] {
                for v in f.iter().chain(&[0.0, 0.0, 1.0, 0.0]) {
                    m.extend(v.to_le_bytes());
                }
            }
        }
        Map::from_bytes(&m).unwrap()
    }

    /// `FixZ` every unit moved for an engaged mob, every ten otherwise (mob_movement_manager.cpp:252).
    /// Before, a chasing NPC was put on the ground only every ten units.
    #[test]
    fn an_engaged_npc_is_put_on_the_ground_every_unit() {
        let map = floor();
        let rules = Rules::default();
        let z = |engaged: bool| {
            let (mut pf, mut out) = (PathfinderNull, vec![]);
            let mut c = ctx(&rules, &mut pf, &mut out, 1000, 0.032);
            c.map = Some(&map);
            let mut n = npc();
            n.position = [10.0, 10.0, n.z_offset(), 0.0];
            if engaged {
                n.combat.hate.add(9, 1, 0);
            }
            push_move(&mut n, MoveKind::Move, 90.0, 10.0, 40.0, Mode::Running);
            for _ in 0..6 {
                process(&mut c, &mut n);
            }
            n.position[2] - n.z_offset()
        };
        assert!(z(true).abs() < 0.01, "{}", z(true));
        assert!(z(false) > 1.0, "{}", z(false));
    }

    /// Mob::CheckLosFN sees everything when the zone has no map (LOS_DEFAULT_CAN_SEE).
    #[test]
    fn check_los_fn_is_true_without_a_map() {
        assert!(check_los_fn(None, &npc(), 100.0, 100.0, 0.0, 6.0));
    }

    pub fn npc() -> Npc {
        let t = NpcType {
            npc_id: 1,
            name: "a_rat".into(),
            race: 36,
            level: 1,
            max_hp: 10,
            current_hp: 10,
            runspeed: 1.25,
            flymode: -1,
            ..NpcType::default()
        };
        let mut n = Npc::new(Arc::new(t), 0, [0.0, 0.0, 0.0, 0.0], None);
        n.id = 5;
        n
    }

    fn ctx<'a>(
        rules: &'a Rules,
        pf: &'a mut PathfinderNull,
        out: &'a mut Vec<Update>,
        now: u32,
        ft: f64,
    ) -> Ctx<'a> {
        Ctx {
            map: None,
            water: None,
            pathing: pf,
            rules,
            frame_time: ft,
            now: u64::from(now),
            out,
        }
    }

    /// A snared NPC's run is the NPC formula of `_GetRunSpeed`, applied once.
    #[test]
    fn a_snared_npc_moves_at_its_snared_speed() {
        let rules = Rules::default();
        let (mut pf, mut out) = (PathfinderNull, vec![]);
        let mut c = ctx(&rules, &mut pf, &mut out, 1000, 0.032);
        let mut n = npc();
        n.mob.buffs.speed = -55;
        push_move(&mut n, MoveKind::Move, 90.0, 0.0, 0.0, Mode::Running);
        process(&mut c, &mut n);
        // run 50 - 27 = 23
        let want = 0.032 * 23.0 * 0.58;
        assert!(
            (n.position[0] - want).abs() < 0.001,
            "{} {want}",
            n.position[0]
        );
    }

    /// A pseudo root stops the run, not the flight (`_GetFearSpeed`, mob.cpp:892-896); a root stops both.
    #[test]
    fn a_pseudo_rooted_npc_still_flees() {
        let rules = Rules::default();
        let (mut pf, mut out) = (PathfinderNull, vec![]);
        let mut c = ctx(&rules, &mut pf, &mut out, 1000, 0.032);
        for (feared, rooted, moves) in [
            (false, false, false),
            (true, false, true),
            (true, true, false),
        ] {
            let mut n = npc();
            n.pseudo_rooted = true;
            n.mob.buffs.feared = feared;
            n.mob.buffs.rooted = rooted;
            push_move(&mut n, MoveKind::Move, 90.0, 0.0, 0.0, Mode::Running);
            process(&mut c, &mut n);
            assert_eq!(n.position[0] > 0.0, moves, "{feared} {rooted}");
        }
    }

    /// `Mob::SendTo`'s z: with Map:FixPathingZOnSendTo the floor under the spot plus 1 (within the max delta),
    /// without it 0.1 above the given z.
    #[test]
    fn send_to_settles_on_the_floor() {
        let mut m = vec![];
        m.extend_from_slice(&0x0100_0000u32.to_le_bytes());
        m.extend_from_slice(&2u32.to_le_bytes());
        m.extend_from_slice(&[0, 0, 0, 0, 0, 0]);
        for f in [
            [0f32, 0., 0., 100., 0., 0., 100., 100., 0.],
            [0., 0., 0., 100., 100., 0., 0., 100., 0.],
        ] {
            for v in f.iter().chain(&[0.0, 0.0, 1.0, 0.0]) {
                m.extend_from_slice(&v.to_le_bytes());
            }
        }
        let map = Map::from_bytes(&m).unwrap();
        let mut rules = Rules::default();
        let p = Vec3::new(10.0, 10.0, 3.0);
        assert_eq!(
            send_to_z(Some(&map), None, &rules, p),
            3.1,
            "the rule is off by default"
        );
        rules.set("Map:FixPathingZOnSendTo", "true");
        assert_eq!(send_to_z(Some(&map), None, &rules, p), 1.0);
        // too far above the floor for the max delta (20): left as given
        let high = Vec3::new(10.0, 10.0, 50.0);
        assert_eq!(send_to_z(Some(&map), None, &rules, high), 50.0);
        assert_eq!(send_to_z(None, None, &rules, p), 3.1, "no map");
    }

    /// A flying NPC with a target flies straight to a point it can see (PushFlyTo then stop), looking at the
    /// target's size; behind a wall, or without a target, it takes the ground path.
    #[test]
    fn a_flier_with_a_target_flies_straight_when_it_sees_the_point() {
        let mut m = vec![];
        let face = |m: &mut Vec<u8>, f: [f32; 9]| {
            for v in f.iter().chain(&[0.0, 0.0, 1.0, 0.0]) {
                m.extend_from_slice(&v.to_le_bytes());
            }
        };
        m.extend_from_slice(&0x0100_0000u32.to_le_bytes());
        m.extend_from_slice(&4u32.to_le_bytes());
        m.extend_from_slice(&[0, 0, 0, 0, 0, 0]);
        // a floor at z 0 and a wall at x 50
        face(&mut m, [0., 0., 0., 100., 0., 0., 100., 100., 0.]);
        face(&mut m, [0., 0., 0., 100., 100., 0., 0., 100., 0.]);
        face(&mut m, [50., 0., 0., 50., 100., 0., 50., 100., 20.]);
        face(&mut m, [50., 0., 0., 50., 100., 20., 50., 0., 20.]);
        let map = Map::from_bytes(&m).unwrap();
        let mut w = b"EQEMUWATER".to_vec();
        for v in [1u32, 1, 1] {
            w.extend_from_slice(&v.to_le_bytes());
        }
        w.extend_from_slice(&[0; 32]);
        let water = WaterMap::from_bytes(&w).unwrap();
        let rules = Rules::default();
        let fly = |target: bool, to: [f32; 3], size: f32| {
            let (mut pf, mut out) = (PathfinderNull, vec![]);
            let mut c = ctx(&rules, &mut pf, &mut out, 1000, 0.032);
            c.map = Some(&map);
            c.water = Some(&water);
            let mut n = npc();
            n.position = [10.0, 10.0, 5.0, 0.0];
            n.flymode = GRAVITY_FLYING;
            n.combat.target = target.then_some(9);
            n.ai.target_size = size;
            update_path(&mut c, &mut n, to[0], to[1], to[2], Mode::Running);
            matches!(
                n.mv.commands.front(),
                Some(Cmd::Move {
                    kind: MoveKind::Fly,
                    ..
                })
            )
        };
        assert!(fly(true, [40.0, 30.0, 8.0], 0.0));
        assert!(!fly(false, [40.0, 30.0, 8.0], 0.0));
        assert!(!fly(true, [80.0, 30.0, 8.0], 0.0));
        // a big target's head shows over the wall (CheckLosFN with the target's size)
        assert!(fly(true, [80.0, 30.0, 8.0], 120.0));
    }

    /// `Mob::Teleport` of a mob that follows something (a bot, a pet): the AI of the next pass, whose goal (where the
    /// followed mob stands) is somewhere else, does not clear the queued teleport. A mob that follows nothing
    /// gets no goal from it.
    #[test]
    fn a_teleport_of_a_follower_survives_the_next_navigate_to() {
        crate::timer::set_for_test(10_000);
        let rules = Rules::default();
        let mut pf = PathfinderNull;
        let mut out = vec![];
        for (follow_id, survives) in [(9, true), (0, false)] {
            let mut n = npc();
            n.follow_id = follow_id;
            // it has been walking toward an old goal for a while
            n.mv.nav = [50.0, 0.0, 0.0, 0.0, 5.0];
            teleport(&mut n, 100.0, 100.0, 0.0, 0.0);
            let queued = n.mv.commands.len();
            assert!(queued > 0);
            {
                let mut c = ctx(&rules, &mut pf, &mut out, 10_100, 0.032);
                mob_navigate_to(&mut c, &mut n, 100.0, 100.0, 0.0);
            }
            if survives {
                assert_eq!(n.mv.commands.len(), queued, "the teleport is still queued");
            } else {
                assert!(
                    n.mv.commands.len() != queued || n.mv.nav[4] > 10.0,
                    "a mob that follows nothing navigates afresh"
                );
            }
        }
    }

    /// `AdjustRoute` hands the node to `FindBestZ` by reference, so a node with no floor keeps the height
    /// adjust it added (mob_movement_manager.cpp:676). Before, it kept its z.
    #[test]
    fn a_route_node_over_a_hole_keeps_the_height_adjust() {
        let map = floor();
        let mut w = b"EQEMUWATER".to_vec();
        for v in [1u32, 1, 1] {
            w.extend(v.to_le_bytes());
        }
        w.extend([0; 32]);
        let water = WaterMap::from_bytes(&w).unwrap();
        let rules = Rules::default();
        let (mut pf, mut out) = (PathfinderNull, vec![]);
        let mut c = ctx(&rules, &mut pf, &mut out, 1000, 0.032);
        c.map = Some(&map);
        c.water = Some(&water);
        let mut route = [eq_map::pathfinder::PathNode::at(Vec3::new(
            500.0, 500.0, 7.0,
        ))];
        adjust_route(&c, &mut route, 2.0);
        assert_eq!(route[0].pos.z, 8.0);
    }

    #[test]
    fn walk_without_a_map_is_move_then_stop() {
        let rules = Rules::default();
        let mut pf = PathfinderNull;
        let mut out = vec![];
        let mut n = npc();
        {
            let mut c = ctx(&rules, &mut pf, &mut out, 10_000, 0.032);
            navigate_to(&mut c, &mut n, 10.0, 0.0, 0.0, Mode::Walking);
        }
        assert_eq!(n.mv.commands.len(), 2);
        // walkspeed 18: 0.032 * 18 * 0.4 * 1.45 per frame
        let step = 0.032 * 18.0 * 0.4f32 as f64 * 1.45f32 as f64;
        let mut frames = 0;
        while !n.mv.commands.is_empty() {
            let mut c = ctx(&rules, &mut pf, &mut out, 10_000 + frames * 32, 0.032);
            process(&mut c, &mut n);
            frames += 1;
            assert!(frames < 100);
        }
        assert_eq!(frames as usize, (10.0 / step).ceil() as usize);
        assert_eq!(n.position[0], 10.0);
        assert!(!n.moving);
        // start (anim = walkspeed) and stop (anim 0) updates, close+medium range
        assert_eq!(out.len(), 2);
        assert_eq!((out[0].anim, out[0].range), (18, RANGE_CLOSE_MEDIUM));
        let h = calculate_heading_angle_between_positions(0.0, 0.0, 10.0, 0.0);
        assert_eq!(out[0].packet.heading(), float_to_eq12(h));
        assert_eq!((out[1].anim, out[1].packet.x_pos()), (0, 80));
    }

    #[test]
    fn update_range_and_last_seen() {
        let mut n = npc();
        n.position = [100.0, 0.0, 0.0, 0.0];
        let u = Update {
            packet: fill_command_struct(&n, 0.0, 0.0, 0.0, 0.0, 0),
            range: RANGE_CLOSE_MEDIUM,
            mob_id: 5,
            position: n.position,
            anim: 0,
        };
        assert!(update_wanted(&u, &[0.0; 4], None, 130.0, 600.0));
        assert!(!update_wanted(
            &u,
            &[0.0; 4],
            Some(&n.position),
            130.0,
            600.0
        ));
        assert!(!update_wanted(
            &u,
            &[800.0, 0.0, 0.0, 0.0],
            None,
            130.0,
            600.0
        ));
        let mut far = u;
        far.range = RANGE_ANY;
        assert!(update_wanted(
            &far,
            &[5000.0, 0.0, 0.0, 0.0],
            None,
            130.0,
            600.0
        ));
    }

    #[test]
    fn circular_and_patrol_grids() {
        let mut n = npc();
        n.wp.list = (0..3)
            .map(|i| Wp {
                index: i,
                x: i as f32,
                ..Wp::default()
            })
            .collect();
        n.wp.max_wp = 3;
        n.wp.wandertype = GRID_CIRCULAR;
        let mut r = Scripted::new(&[]);
        let seq: Vec<i32> = (0..4)
            .map(|_| {
                calculate_new_waypoint(&mut n, None, &mut r);
                n.wp.cur_wp
            })
            .collect();
        assert_eq!(seq, vec![1, 2, 0, 1]);
        n.wp.wandertype = GRID_PATROL;
        n.wp.cur_wp = 0;
        let seq: Vec<i32> = (0..5)
            .map(|_| {
                calculate_new_waypoint(&mut n, None, &mut r);
                n.wp.cur_wp
            })
            .collect();
        assert_eq!(seq, vec![1, 2, 1, 0, 1]);
        assert_eq!(n.wp.current[0], 1.0);
    }

    #[test]
    fn waypoint_pause_types() {
        let mut n = npc();
        n.wp.cur_wp_pause = 10;
        crate::timer::set_for_test(0);
        n.wp.pausetype = 0;
        set_waypoint_pause(&mut n, &mut Scripted::new(&[5.0]));
        assert_eq!(n.ai_walking_timer.duration(), (10 - 5 / 2) * 1000);
        n.wp.pausetype = 2;
        set_waypoint_pause(&mut n, &mut Scripted::new(&[3.0]));
        assert_eq!(n.ai_walking_timer.duration(), 3000);
    }

    #[test]
    fn fix_heading_wraps() {
        assert_eq!(fix_heading(513.7), 1.0);
        assert_eq!(fix_heading(-1.0), 511.0);
    }
}
