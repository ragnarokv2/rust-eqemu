//! The NPC AI beyond the idle walk: engaged and no-longer-engaged events, calling for help,
//! fleeing at low HP and the fear path, leash and tether, and the pursuit step of
//! `Mob::AI_Process`. Ported from upstream EQEmu 1d9cb5c: zone/mob_ai.cpp (`AI_Process`,
//! `AI_Event_Engaged`, `AI_Event_NoLongerEngaged`), zone/fearpath.cpp, zone/npc.cpp
//! (`NPC::Process` assist timers), zone/mob.cpp (`_GetFearSpeed`, `GMMove`).
//!
//! Upstream runs `AI_Event_Engaged` from inside `AddToHateList`; the hate list here is filled in
//! several places, so the events fire on the AI pass that first sees the hate list change (the
//! same frame as the scan or swing that changed it).

use eq_formulas::exp::con;
use eq_formulas::mob::special as sp;
use eq_map::{Vec3, map::BEST_Z_INVALID, pathfinder::PathfinderOptions};

use crate::Server;
use crate::combat::{Body, in_range};
use crate::combat_data::abilities;
use crate::movement::{self, Ctx, Mode, Update};
use crate::npc::{EA_STANDING, Npc};
use crate::random::ZoneRandom;
use crate::rules::Rules;
use crate::timer::{Timer, current_time64};

/// `AItarget_check_duration`
pub const TARGET_CHECK_MS: u32 = 500;
/// `AIassistcheck_delay`
pub const ASSIST_CHECK_MS: u32 = 3000;

/// `SpecialAbility::` ids this module reads
pub mod spec {
    pub const FLEEING_IMMUNITY: usize = 21;
    pub const NO_BUFF_HEAL_FRIENDS: usize = 30;
    pub const LEASH: usize = 32;
    pub const TETHER: usize = 33;
    pub const ALWAYS_FLEE: usize = 36;
    pub const FLEE_PERCENT: usize = 37;
}

/// The AI state an NPC keeps besides its movement and hate list.
pub struct AiState {
    /// `ProcessSpecialAbilities(npc_types.special_abilities)`: value and parameters
    pub special: [i32; sp::MAX],
    pub special_param: [[i32; sp::MAX_PARAMETERS]; sp::MAX],
    /// the hate list was not empty on the last pass (the engaged event ran)
    pub engaged: bool,
    /// `NPC::combat_event` (EVENT_COMBAT 1 was sent): pursuit waits for it
    pub combat_event: bool,
    /// the size of the target it runs to (`CheckLosFN(x, y, z, target->GetSize())` of a flier's straight flight)
    pub target_size: f32,
    /// EVENT_AGGRO / EVENT_COMBAT were already sent by the swing that drew the NPC in
    pub quest_sent: bool,
    /// `SetPrimaryAggro` / `SetAssistAggro`
    pub primary_aggro: bool,
    pub assist_aggro: bool,
    /// `npc_assist_cap`, `assist_cap_timer`, `assist_timer`
    pub assist_cap: i32,
    pub assist_cap_timer: Timer,
    pub assist_timer: Timer,
    /// `AI_target_check_timer`
    pub target_check: Timer,
    /// `AI_scan_area_timer` (npc_aggro NPCs)
    pub scan_area: Option<Timer>,
    /// `AIautocastspell_timer` of an NPC without a spell list: `NPC::AI_Start` leaves it disabled, but
    /// `Mob::AI_Event_Engaged` starts it (300 ms) for every NPC, so after its first fight it keeps firing the
    /// engaged / pursue / idle cast check, each of which re-arms it with `RandomTimer` (a draw of `zone->random`)
    pub bare_autocast: Option<Timer>,
    /// `m_z_clip_check_timer`
    pub z_clip: Timer,
    /// `tic_timer` for `ProcessFlee`
    pub tic: Timer,
    /// `flee_mode`, `currently_fleeing`, `m_FearWalkTarget`
    pub flee_mode: bool,
    /// a client's stand-in that levitates: its fear runs are straight
    pub levitating: bool,
    pub currently_fleeing: bool,
    pub fear_target: [f32; 3],
    /// the HP at the last pass: a drop is a hit (`CheckFlee` runs when damaged)
    pub last_hp: i64,
}

impl AiState {
    pub fn new(special_abilities: &str) -> Self {
        let (special, special_param) = abilities(special_abilities);
        Self {
            special,
            special_param,
            engaged: false,
            combat_event: false,
            target_size: 0.0,
            quest_sent: false,
            primary_aggro: false,
            assist_aggro: false,
            assist_cap: 0,
            assist_cap_timer: Timer::disabled(),
            assist_timer: Timer::new(ASSIST_CHECK_MS),
            target_check: Timer::new(TARGET_CHECK_MS),
            scan_area: None,
            bare_autocast: None,
            z_clip: Timer::new(1000),
            tic: Timer::new(6000),
            flee_mode: false,
            levitating: false,
            currently_fleeing: false,
            fear_target: [0.0; 3],
            last_hp: -1,
        }
    }

    /// `Mob::IsFeared` for the flee at low HP; the fear of a spell is `buffs.feared` (spell_fear.rs)
    pub fn is_feared(&self) -> bool {
        self.flee_mode
    }

    pub fn ability(&self, id: usize) -> i32 {
        self.special.get(id).copied().unwrap_or(0)
    }

    pub fn param(&self, id: usize, index: usize) -> i32 {
        self.special_param
            .get(id)
            .and_then(|p| p.get(index))
            .copied()
            .unwrap_or(0)
    }
}

/// The rules `GetFleeRatio` reads.
#[derive(Clone, Copy, Debug)]
pub struct FleeRules {
    pub hp_ratio: i32,
    pub flee_gray: bool,
    pub gray_max_level: i32,
    pub gray_hp_ratio: i32,
    pub if_not_alone: bool,
}

impl FleeRules {
    pub fn from(r: &Rules) -> Self {
        Self {
            hp_ratio: r.i("Combat:FleeHPRatio"),
            flee_gray: r.b("Combat:FleeGray"),
            gray_max_level: r.i("Combat:FleeGrayMaxLevel"),
            gray_hp_ratio: r.i("Combat:FleeGrayHPRatio"),
            if_not_alone: r.b("Combat:FleeIfNotAlone"),
        }
    }
}

/// `Mob::GetFleeRatio(hate_top)`: the FleePercent ability, else the rule (a gray con low level
/// NPC uses the gray ratio).
pub fn flee_ratio(flee_percent: i32, rules: &FleeRules, con_of_top: u32, level: u8) -> i32 {
    if flee_percent != 0 {
        return flee_percent;
    }
    if con_of_top == con::GRAY && rules.flee_gray && i32::from(level) <= rules.gray_max_level {
        return rules.gray_hp_ratio;
    }
    rules.hp_ratio
}

/// The flee roll by the con of the top hater (`GetLevelCon(hate_top level, level)`).
pub fn flee_chance(con_of_top: u32) -> i32 {
    match con_of_top {
        con::GRAY => 100,
        con::GREEN | con::LIGHT_BLUE => 90,
        con::DARK_BLUE => 80,
        _ => 70,
    }
}

/// What `Mob::CheckFlee` reads once the early returns passed.
#[derive(Clone, Copy, Debug, Default)]
pub struct FleeInput {
    pub hp_ratio: i32,
    pub flee_ratio: i32,
    /// the top hater's `GetIntHPRatio()`
    pub top_hp_ratio: i32,
    pub con_of_top: u32,
    pub always_flee: bool,
}

/// `Mob::CheckFlee` after the pet, casting, undead, immunity and already-fleeing returns: true
/// when the NPC starts fleeing. `allies_nearby` is `FleeAllyCount(top, this) != 0` (read only
/// when needed), `roll` is `zone->random.Roll`.
pub fn check_flee(
    i: &FleeInput,
    flee_if_not_alone: bool,
    allies_nearby: impl FnOnce() -> bool,
    roll: impl FnOnce(i32) -> bool,
) -> bool {
    // (the C++ names this "has low enough health": it means the HP is NOT low enough)
    if i.hp_ratio >= i.flee_ratio {
        return false;
    }
    // a nearly dead top hater is finished off instead
    if i.top_hp_ratio < 20 {
        return false;
    }
    let chance = flee_chance(i.con_of_top);
    i.always_flee || ((flee_if_not_alone || !allies_nearby()) && roll(chance))
}

/// `Mob::_GetFearSpeed` for an NPC: `base_fear` is `GetBaseFearSpeed()`, `spell_mod` the
/// movement speed from spells and items (only a snare counts, capped at -85).
pub fn fear_speed(
    base_fear: i32,
    base_walk: i32,
    base_run: i32,
    hp_ratio: i32,
    spell_mod: i32,
    immobile: bool,
) -> i32 {
    if immobile {
        return 0;
    }
    let mut speed = base_fear;
    let base_run = base_run.min(70);
    let movemod = if spell_mod < 0 { spell_mod } else { 0 }.max(-85);
    // very large snares (50% or higher) crawl
    if movemod < -49 {
        return if hp_ratio < 25 {
            0
        } else if hp_ratio < 50 {
            8
        } else {
            12
        };
    }
    if hp_ratio < 5 {
        speed = base_walk / 3;
    } else if hp_ratio < 15 {
        speed = base_walk / 2;
    } else if hp_ratio < 25 {
        // the +1 makes them do the run animation
        speed = base_walk + 1;
    } else if hp_ratio < 50 {
        speed = speed * 82 / 100;
    }
    if movemod < 0 {
        speed += base_run * movemod / 100;
    }
    if speed < 1 { 0 } else { speed }
}

/// `GetBaseFearSpeed()` from the run speed the Mob constructor read.
pub fn base_fear_speed(runspeed: f32, base_run: i32) -> i32 {
    if runspeed == 0.7 {
        25
    } else {
        base_run * 100 / 127
    }
}

/// `Mob::GMMove(x, y, z, heading, save_guard_spot)` for an NPC: placed, told to every client.
pub fn gm_move(ctx: &mut Ctx, n: &mut Npc, p: [f32; 4], save_guard: bool) {
    n.position = p;
    ctx.out.push(Update {
        packet: movement::fill_command_struct(n, 0.0, 0.0, 0.0, 0.0, 0),
        range: movement::RANGE_ANY,
        mob_id: n.id,
        position: n.position,
        anim: 0,
    });
    if save_guard {
        n.guard_point = p;
    }
}

fn v3(p: &[f32; 4]) -> Vec3 {
    Vec3::new(p[0], p[1], p[2])
}

pub(crate) fn dist_no_z(a: [f32; 3], b: [f32; 3]) -> f32 {
    ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2)).sqrt()
}

/// What `CalculateNewFearpoint` asks of the zone and the target beyond `Ctx`.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct FearArea {
    pub zone_id: u32,
    /// `!CanCastOutdoor() && !IsCity()`
    pub open_outdoor: bool,
    /// the target's `GetCurrentSpeed() > 0.1f`, or a client's `animation != 0`
    pub target_moving: bool,
}

impl FearArea {
    /// `Zone::IsWaterZone`: Kedge Keep, and the Plane of Water below 0.
    fn is_water_zone(&self, z: f32) -> bool {
        self.zone_id == 64 || (self.zone_id == 216 && z < 0.0)
    }
}

/// `Mob::CalculateNewFearpoint`: a random place to run to; `target` is where the mob's target stands.
/// Leaves `currently_fleeing` false when none was found.
pub fn calculate_new_fearpoint(
    ctx: &mut Ctx,
    n: &mut Npc,
    rng: &mut dyn ZoneRandom,
    area: FearArea,
    target: Option<[f32; 3]>,
) {
    use eq_map::pathfinder::{PATHING_NOT_DISABLED, PATHING_ZONE_LINE};
    let me = n.position;
    let offset = n.z_offset();
    // the blind run at their target, most of the time when it moves
    if n.mob.buffs.stats.more.is_blind
        && !n.mob.buffs.feared
        && !n.ai.flee_mode // IsFeared (mob.h:1238)
        && let Some(t) = target
        && rng.int(0, 99) < if area.target_moving { 80 } else { 20 }
    {
        n.ai.fear_target = t;
        n.ai.currently_fleeing = true;
        return;
    }
    let underwater = n.npc_type.underwater;
    if ctx.rules.b("Pathing:Fear") {
        let flags = PATHING_NOT_DISABLED ^ PATHING_ZONE_LINE;
        let mut real = || rng.real(0.0, 1.0) as f32;
        // upstream passes GetZOffset() where the z belongs (kept); an underwater-only NPC gets no
        // navmesh place outside a water zone
        let mut node = if underwater && !area.is_water_zone(offset) {
            Vec3::new(0.0, 0.0, 0.0)
        } else {
            ctx.pathing
                .get_random_location(&Vec3::new(me[0], me[1], offset), flags, &mut real)
        };
        if node.x != 0.0 || node.y != 0.0 || node.z != 0.0 {
            node.z = movement::get_fixed_z(ctx, n, node, 5);
            let opts = PathfinderOptions {
                smooth_path: true,
                step_size: ctx.rules.r("Pathing:NavmeshStepSize"),
                offset,
                flags,
                ..PathfinderOptions::default()
            };
            let (mut partial, mut stuck) = (false, false);
            let route = ctx.pathing.find_path(
                &Vec3::new(me[0], me[1], offset),
                &node,
                &mut partial,
                &mut stuck,
                &opts,
            );
            let mut last_good = node;
            let size = route.len();
            if size == 2 {
                // a two node route often means FindPath failed: only trust it in line of sight
                if movement::check_los_fn(ctx.map, n, node.x, node.y, node.z, 6.0)
                    || ctx.map.is_none()
                {
                    n.ai.fear_target = [last_good.x, last_good.y, last_good.z];
                    n.ai.currently_fleeing = true;
                    return;
                }
            } else if !stuck {
                let mut previous = Vec3::new(me[0], me[1], offset);
                let mut count = 0;
                let mut have_los = true;
                let mut it = route.iter().peekable();
                while let Some(cur) = it.next() {
                    count += 1;
                    let Some(next) = it.peek() else { break };
                    previous = cur.pos;
                    if next.teleport {
                        continue;
                    }
                    if size - count < 5
                        && let Some(m) = ctx.map
                        && !m.check_los(previous, next.pos)
                    {
                        have_los = false;
                        break;
                    }
                    last_good = next.pos;
                }
                let _ = previous;
                if have_los || count > 2 {
                    n.ai.fear_target = [last_good.x, last_good.y, last_good.z];
                    n.ai.currently_fleeing = true;
                    return;
                }
            }
        }
    }
    // the fallback: a random place within 250 units whose line of sight has no z leaps
    n.ai.currently_fleeing = false;
    let myloc = Vec3::new(me[0], me[1], me[2]);
    let mut myceil = myloc;
    let ceil = ctx.map.map_or(BEST_Z_INVALID, |m| {
        m.find_ceiling(&myloc, Some(&mut myceil))
    });
    let ceiling = if ceil != BEST_Z_INVALID {
        ceil - 1.0
    } else {
        ceil
    };
    let (mut rx, mut ry, mut rz) = (0.0f32, 0.0f32, BEST_Z_INVALID);
    let inliquid = ctx.water.is_some_and(|w| w.in_liquid(&myloc)) || area.is_water_zone(me[2]);
    for lp in 0..100 {
        let ran = 250 - lp * 2;
        // outdoors a distant place is tried first
        if area.open_outdoor && lp < 19 {
            let (dx, dy) = (rng.int(0, ran), rng.int(0, ran));
            if dx + dy < 200 {
                continue;
            }
            rx = me[0] + if rng.int(0, 1) == 1 { dx } else { -dx } as f32;
            ry = me[1] + if rng.int(0, 1) == 1 { dy } else { -dy } as f32;
        } else {
            rx = me[0] + (rng.int(0, ran - 1) - rng.int(0, ran - 1)) as f32;
            ry = me[1] + (rng.int(0, ran - 1) - rng.int(0, ran - 1)) as f32;
        }
        let Some(map) = ctx.map else {
            // no map (the C++ dereferences it): any place at the current height will do
            rz = me[2];
            n.ai.currently_fleeing = true;
            break;
        };
        let mut newloc = Vec3::new(
            rx,
            ry,
            if ceiling != BEST_Z_INVALID {
                ceiling
            } else {
                me[2]
            },
        );
        // a fish stays in the water, and so does anything after 50 tries: its own z, in line of sight
        if n.ai.levitating || (inliquid && (underwater || lp >= 50)) {
            if map.check_los(myloc, newloc) {
                rz = me[2];
                n.ai.currently_fleeing = true;
                break;
            }
            rz = BEST_Z_INVALID;
            continue;
        }
        rz = if ceiling != BEST_Z_INVALID {
            map.find_ground(&newloc, Some(&mut myceil))
        } else {
            map.find_best_z(&mut newloc, Some(&mut myceil))
        };
        if rz != BEST_Z_INVALID {
            rz += offset;
        }
        if rz == BEST_Z_INVALID {
            continue;
        }
        let fdist = rz - me[2];
        if (-50.0..=50.0).contains(&fdist) {
            // CheckCoordLosNoZLeaps(x, y, z, rx, ry, rz, 1.0): both ends 5 up
            let (a, b) = (
                Vec3::new(me[0], me[1], me[2] + 5.0),
                Vec3::new(rx, ry, rz + 5.0),
            );
            if a == b || !map.line_intersects_zone_no_z_leaps(a, b, 1.0, None) {
                n.ai.currently_fleeing = true;
                break;
            }
        }
    }
    if n.ai.currently_fleeing {
        n.ai.fear_target = [rx, ry, rz];
    }
}

/// PlayerState::Aggressive (zone/common.h)
const AGGRESSIVE: u32 = 4;

/// The pursuit and fear step of `Mob::AI_Process` for an engaged NPC (movement only: the swings
/// are `npc_melee_tick`). `target` is the body of the NPC's target and whether it sees it.
/// Returns false when the NPC is not engaged and the caller runs the idle walk.
pub(crate) fn engaged_step(
    ctx: &mut Ctx,
    n: &mut Npc,
    rng: &mut dyn ZoneRandom,
    target: Option<(Body, bool)>,
    area: FearArea,
) -> bool {
    let rooted = n.is_rooted();
    let mut engaged = target.is_some();
    // Begin: the fear code
    if ctx.rules.b("Combat:EnableFearPathing") && n.ai.currently_fleeing {
        // IsBlind() && CombatRange(closest on the hate list): the target stands for the closest one
        let blind_in_reach = n.mob.buffs.stats.more.is_blind
            && target.is_some_and(|(to, los)| {
                crate::combat::in_range(Body::from(&*n), to, ctx.rules.r("Combat:HitBoxMod"), los)
            });
        if rooted || blind_in_reach {
            if n.moving {
                if let Some((to, _)) = target {
                    let from = Body::from(&*n);
                    movement::rotate_to(n, crate::combat::heading(from, to), Mode::Running);
                }
                movement::stop_navigation(n);
                n.moved = false;
            }
            engaged = true;
        } else {
            if n.ai_movement_timer.check() {
                let here = [n.position[0], n.position[1], n.position[2]];
                if dist_no_z(here, n.ai.fear_target) <= 5.0 {
                    movement::stop_navigation(n);
                    let at = target.map(|(to, _)| [to.pos[0], to.pos[1], to.pos[2]]);
                    calculate_new_fearpoint(ctx, n, rng, area, at);
                }
                let t = n.ai.fear_target;
                movement::navigate_to(ctx, n, t[0], t[1], t[2], Mode::Running);
            }
            return true;
        }
    }
    let Some((to, los)) = target.filter(|_| engaged) else {
        return false;
    };
    let from = Body::from(&*n);
    let hitbox = ctx.rules.r("Combat:HitBoxMod");
    // NPCs in a z clip next to their target get put on the ground there
    if n.ai.z_clip.check() && n.moving && !rooted {
        let self_z = n.position[2] - n.z_offset();
        // `t->GetPosition().z - t->GetZOffset()`
        let target_z = to.pos[2]
            - (0.2 * f64::from(to.size) * f64::from(crate::npc::z_offset_factor(to.race))) as f32;
        let near = dist_no_z(
            [n.position[0], n.position[1], 0.0],
            [to.pos[0], to.pos[1], 0.0],
        ) < 75.0;
        if near
            && (self_z - target_z).abs() >= 25.0
            && !movement::can_path_to(ctx, n, to.pos[0], to.pos[1], to.pos[2])
        {
            let z = ctx.map.map_or(BEST_Z_INVALID, |m| {
                let mut d = v3(&to.pos);
                m.find_best_z(&mut d, None)
            });
            let z = if z == BEST_Z_INVALID {
                to.pos[2]
            } else {
                z + n.z_offset()
            };
            gm_move(ctx, n, [to.pos[0], to.pos[1], z, to.pos[3]], false);
            movement::rotate_to(
                n,
                crate::combat::heading(Body::from(&*n), to),
                Mode::Running,
            );
        }
    }
    if n.mob.buffs.divine_aura {
        return true;
    }
    chase_distance_pseudo_root(n, from, to, los, hitbox);
    if in_range(from, to, hitbox, los) {
        if n.moving {
            movement::stop_navigation(n);
        }
        movement::rotate_to(n, crate::combat::heading(from, to), Mode::Running);
    } else if n.ai_movement_timer.check() && (n.pet.is_some() || n.ai.combat_event) {
        if rooted || n.pseudo_rooted {
            movement::rotate_to(n, crate::combat::heading(from, to), Mode::Running);
        } else {
            n.ai.target_size = to.size;
            movement::navigate_to(ctx, n, to.pos[0], to.pos[1], to.pos[2], Mode::Running);
        }
    }
    true
}

/// `CombatRange`'s SpecialAbility::NPCChaseDistance (40) band: with the target in sight (`CheckLastLosState`; a
/// third parameter that turns the sight check off leaves the NPC unrooted, as upstream) and between the minimum
/// (parameter 2; default: melee reach) and the maximum distance (parameter 1; 1 means 250), the NPC stands
/// its ground (SetPseudoRoot)
fn chase_distance_pseudo_root(n: &mut Npc, from: Body, to: Body, los: bool, hitbox: f32) {
    let (on, p) = crate::combat_data::ability(&n.npc_type.special_abilities, 40);
    if on == 0 {
        return;
    }
    let mut max = p[0] as f32;
    if max == 1.0 {
        max = 250.0;
    }
    let max = max * max;
    let min = if p[1] == 0 {
        crate::combat::reach_limit(from, to, hitbox)
    } else {
        (p[1] * p[1]) as f32
    };
    let do_los = p[2] == 0;
    let d2 = (from.pos[0] - to.pos[0]).powi(2) + (from.pos[1] - to.pos[1]).powi(2);
    n.pseudo_rooted = do_los && los && d2 >= min && d2 <= max;
}

impl Server {
    /// The per-pass AI work that needs the whole zone: engaged events, calling for help, flee
    /// checks, wiping NPCs from the hate list of a non-aggro NPC, and the leash reset.
    pub(crate) fn ai_events(&mut self) {
        if !self.zone.as_ref().is_some_and(|z| z.can_combat) {
            return;
        }
        // scan timers of npc_aggro NPCs start with a random delay (AI_Start), drawn in id order
        let Some(z) = self.zone.as_mut() else { return };
        for n in self.entity.npcs.values_mut() {
            if n.npc_aggro && n.ai.scan_area.is_none() {
                n.ai.scan_area = Some(crate::aggro::new_scan_timer(
                    z.spawns.random.as_mut(),
                    &self.rules,
                ));
            }
        }
        let ids: Vec<u16> = self.entity.npcs.keys().copied().collect();
        for id in ids {
            self.ai_pass(id);
        }
    }

    fn ai_pass(&mut self, id: u16) {
        let Some(n) = self.entity.npcs.get_mut(&id) else {
            return;
        };
        // (a bot has Bot::AI_Process of its own: bot/ai.rs; a merc has Merc::AI_Process, merc_process.rs: the NPC-only
        // hate wipe of NPC::AI_Process never runs for it, or a merc would lose the NPC it fights within a pass)
        if !n.spawned || n.p_depop || n.bot.is_some() || n.merc.is_some() {
            return;
        }
        if let Some(p) = &n.pet {
            // (a stopped or regrouping pet is not engaged, mob_ai.cpp:982)
            let engaged = !n.combat.hate.is_empty() && !p.stop && !p.regroup;
            self.sync_aggressive_state(id, engaged);
            return;
        }
        let (engaged, asleep) = (!n.combat.hate.is_empty(), n.asleep);
        // idle with nothing to announce: only the tic timer (below) is left to ask
        if !engaged
            && !n.ai.engaged
            && !n.ai.combat_event
            && n.player_state & AGGRESSIVE == 0
            && n.mob.combat.stun.is_active() == (n.player_state & crate::bash_stun::STUNNED != 0)
        {
            if !asleep && n.ai.tic.check() && n.ai.currently_fleeing {
                self.process_flee(id);
            }
            return;
        }
        if !asleep {
            self.sync_stun_state(id);
        }
        let Some(n) = self.entity.npcs.get(&id) else {
            return;
        };
        if engaged && !n.ai.engaged {
            self.ai_event_engaged(id);
        } else if !engaged && (n.ai.engaged || n.ai.combat_event) {
            // (a blow's fight can be over before this pass ever saw it)
            self.ai_event_no_longer_engaged(id);
        }
        self.sync_aggressive_state(id, engaged);
        // Engaging and disengaging come with the hate list (`AddToHateList`), asleep or not; what follows is Process()
        if asleep {
            return;
        }
        // the tic timer: `if (currently_fleeing) ProcessFlee();` (npc.cpp:631; a fleeing NPC whose hate list
        // emptied still stops)
        if let Some(n) = self.entity.npcs.get_mut(&id)
            && n.ai.tic.check()
            && n.ai.currently_fleeing
        {
            self.process_flee(id);
        }
        // no assist call and no target for a mezzed or stunned NPC (npc.cpp:748-757)
        if !self
            .entity
            .npcs
            .get(&id)
            .is_some_and(|n| n.ai.engaged && !n.combat.stun.is_active() && !n.buffs.mezzed)
        {
            return;
        }
        self.ai_assist_timers(id);
        self.ai_target_check(id);
        // CheckFlee runs when the NPC was damaged
        let (hp, last) = self
            .entity
            .npcs
            .get(&id)
            .map_or((0, 0), |n| (n.current_hp, n.ai.last_hp));
        if let Some(n) = self.entity.npcs.get_mut(&id) {
            n.ai.last_hp = hp;
        }
        if last >= 0 && hp < last {
            self.check_flee(id);
        }
    }

    /// `Mob::AI_Process`: `PlayerState::Aggressive` follows the engagement, a pet's too
    /// (`Mob::SendAddPlayerState` / `Mob::SendRemovePlayerState`)
    fn sync_aggressive_state(&mut self, id: u16, engaged: bool) {
        let Some(n) = self.entity.npcs.get_mut(&id) else {
            return;
        };
        // NPC::Process returns for a mezzed or stunned NPC before AI_Process (npc.cpp:748-757)
        if n.combat.stun.is_active() || n.buffs.mezzed {
            return;
        }
        if engaged == (n.player_state & AGGRESSIVE != 0) {
            return;
        }
        let op = if engaged {
            n.player_state |= AGGRESSIVE;
            eq_rof2::ops::OP_PlayerStateAdd
        } else {
            n.player_state &= !AGGRESSIVE;
            eq_rof2::ops::OP_PlayerStateRemove
        };
        let mut b = u32::from(id).to_le_bytes().to_vec();
        b.extend(AGGRESSIVE.to_le_bytes());
        self.entity.queue_clients(None, false, op, &b);
    }

    /// `Mob::AI_Event_Engaged(attacker, yell_for_help)`
    pub(crate) fn ai_event_engaged(&mut self, id: u16) {
        let attacker = self
            .entity
            .npcs
            .get(&id)
            .and_then(|n| n.combat.hate.target());
        let cap_rule = self.rules.i("Combat:NPCAssistCap");
        let cap_timer = self.rules.i("Combat:NPCAssistCapTimer") as u32;
        let Some(n) = self.entity.npcs.get_mut(&id) else {
            return;
        };
        n.ai.engaged = true;
        n.ai.last_hp = n.current_hp;
        // AIautocastspell_timer->Start(300, false): a pulled caster casts soon (an NPC without spells has the timer
        // too: it fails its checks and re-arms with a draw)
        if let Some(sp) = n.spell_ai.as_mut() {
            sp.autocast.start_change(300, false);
        } else {
            n.ai.bare_autocast
                .get_or_insert_with(|| Timer::new(1000))
                .start_change(300, false);
        }
        // SetAppearance(eaStanding)
        let stand = n.appearance != EA_STANDING;
        if stand {
            n.appearance = EA_STANDING;
        }
        // a pet does not call for help (`IsPet()` hands that to its owner, a client's is not AI controlled); a swarm pet is none
        let yell = !n.ai.assist_aggro && n.ai.assist_cap < cap_rule && !n.is_pet();
        if n.wp.grid > 0 {
            n.wp.distracted_from_grid = true;
        }
        if stand {
            self.npc_appearance_packet(id, EA_STANDING, false);
        }
        if yell && let Some(a) = attacker {
            self.ai_yell_for_help(id, a);
            if let Some(n) = self.entity.npcs.get_mut(&id)
                && n.ai.assist_cap > 0
                && !n.ai.assist_cap_timer.enabled()
            {
                n.ai.assist_cap_timer.start(cap_timer);
            }
        }
        self.npc_combat_event(id, attacker);
    }

    /// The end of `Mob::AI_Event_Engaged` (mob_ai.cpp:1775-1793), for a living attacker of a living NPC that is not in
    /// its fight yet: the combat event, the start of the combat record, EVENT_AGGRO and EVENT_COMBAT (unless the swing
    /// that drew it in sent them) and the enter-combat emote. `AddToHateList` runs it at once, so a blow calls it too.
    pub(crate) fn npc_combat_event(&mut self, id: u16, attacker: Option<u16>) {
        let alive = attacker.is_some_and(|a| {
            self.entity
                .clients
                .get(&a)
                .is_some_and(|c| c.combat_hp() > 0)
                || self.entity.npcs.get(&a).is_some_and(|x| x.current_hp > 0)
        });
        let fighting = |n: &crate::npc::Npc| n.ai.combat_event || n.current_hp <= 0;
        if !alive || self.entity.npcs.get(&id).is_none_or(|n| fighting(n)) {
            return;
        }
        let clean = self.clean_name_s(id);
        let Some(n) = self.entity.npcs.get_mut(&id) else {
            return;
        };
        n.ai.combat_event = true;
        n.combat_record.start_named(crate::unix_now(), clean);
        let sent = std::mem::replace(&mut n.ai.quest_sent, true);
        if !sent && let Some(a) = attacker {
            // the attacker is the event's `other`, an NPC as well (mob_ai.cpp:1781); only a client draws EVENT_AGGRO
            let by_client = self.entity.clients.contains_key(&a);
            let other = Some(if by_client {
                crate::quest::EntRef::client(u32::from(a))
            } else {
                crate::quest::EntRef::npc(u32::from(a))
            });
            if by_client {
                self.quest_event_npc(crate::quest::Event::Aggro, id, other, "1", 0, &[]);
            }
            self.quest_event_npc(crate::quest::Event::Combat, id, other, "1", 0, &[]);
        }
        if let Some(a) = attacker {
            self.do_npc_emote(id, crate::npc_emotes::EMOTE_ENTER_COMBAT, Some(a));
        }
    }

    /// `Mob::AI_Event_NoLongerEngaged`
    /// The two draws of `Mob::AI_Event_NoLongerEngaged` (mob_ai.cpp:1798-1807): the walking timer
    /// (`RandomTimer(3000, 20000)`) and the delay before the NPC may move again (`Int(min, max)` of the last fighting
    /// delay, none when they are equal). `zero`: `SmartLastFightingDelayMoving` set both to 0.
    pub(crate) fn no_longer_engaged_draws(&mut self, zero: bool) -> Option<(u32, u32)> {
        let (min, max) = if zero {
            (0, 0)
        } else {
            (
                self.rules.i("NPC:LastFightingDelayMovingMin"),
                self.rules.i("NPC:LastFightingDelayMovingMax"),
            )
        };
        let z = self.zone.as_mut()?;
        let rng = z.spawns.random.as_mut();
        let walking = movement::random_timer(rng, 3000, 20000);
        let delay = if min == max {
            min as u32
        } else {
            rng.int(min, max) as u32
        };
        Some((walking, delay))
    }

    pub(crate) fn ai_event_no_longer_engaged(&mut self, id: u16) {
        let zero = self
            .entity
            .npcs
            .get(&id)
            .is_some_and(|n| n.last_fighting_delay_zero);
        let Some((walking, delay)) = self.no_longer_engaged_draws(zero) else {
            return;
        };
        let Some(n) = self.entity.npcs.get_mut(&id) else {
            return;
        };
        n.ai.engaged = false;
        n.ai_walking_timer.start(walking);
        n.time_until_can_move = current_time64().wrapping_add(u64::from(delay));
        movement::stop_navigation(n);
        // Mob::ClearRampage: the rampage list starts over at the next fight
        n.combat.rampage.clear();
        n.ai.primary_aggro = false;
        n.ai.assist_aggro = false;
        n.combat.target = None;
        let was = std::mem::replace(&mut n.ai.combat_event, false);
        let had_sent = std::mem::replace(&mut n.ai.quest_sent, false);
        let _ = had_sent;
        if was && n.current_hp > 0 {
            n.combat_record.stop(crate::unix_now());
            self.quest_event_npc(crate::quest::Event::Combat, id, None, "0", 0, &[]);
            self.do_npc_emote(id, crate::npc_emotes::EMOTE_LEAVE_COMBAT, None);
        }
    }

    /// `Mob::WipeHateList` of an NPC (mob.cpp:4968-4977): a list that had somebody on it runs
    /// `AI_Event_NoLongerEngaged` at once, not at the next AI pass (which never looks at a pet).
    pub(crate) fn npc_wipe_hate_list(&mut self, id: u16) {
        let Some(n) = self.entity.npcs.get_mut(&id) else {
            return;
        };
        let engaged = !n.combat.hate.is_empty();
        if n.combat
            .hate
            .ids()
            .into_iter()
            .any(|h| self.entity.clients.contains_key(&h))
        {
            self.announce_haters();
        }
        if let Some(n) = self.entity.npcs.get_mut(&id) {
            n.combat.hate.clear();
        }
        if engaged {
            self.ai_event_no_longer_engaged(id);
        }
        if let Some(n) = self.entity.npcs.get_mut(&id) {
            // (a swing sets it for a pet too, which has no AI pass to clear it: the next fight is told again)
            n.ai.quest_sent = false;
            n.combat.target = None;
        }
    }

    /// The `NPC::Process` assist timers.
    fn ai_assist_timers(&mut self, id: u16) {
        let cap_rule = self.rules.i("Combat:NPCAssistCap");
        let cap_timer = self.rules.i("Combat:NPCAssistCapTimer") as u32;
        let Some(n) = self.entity.npcs.get_mut(&id) else {
            return;
        };
        if n.ai.assist_cap_timer.check() {
            if n.ai.assist_cap > 0 {
                n.ai.assist_cap -= 1;
            } else {
                n.ai.assist_cap_timer.disable();
            }
        }
        if n.ai.assist_timer.check()
            && !n.combat.hate.is_empty()
            && !n.ai.assist_aggro
            && n.ai.assist_cap < cap_rule
            && !n
                .pet
                .as_ref()
                .is_some_and(|p| p.pet_type == crate::pets::pet_type::CHARMED)
        {
            let top = n.combat.target.or_else(|| n.combat.hate.target());
            if n.combat.target.is_none() {
                n.combat.target = top;
            }
            if let Some(a) = top {
                self.ai_yell_for_help(id, a);
                if let Some(n) = self.entity.npcs.get_mut(&id)
                    && n.ai.assist_cap > 0
                    && !n.ai.assist_cap_timer.enabled()
                {
                    n.ai.assist_cap_timer.start(cap_timer);
                }
            }
        }
    }

    /// `HateList::WipeHateList(npc_only)`'s keep test (hate_list.cpp:50): the mob `h` on a hate list stays when it is
    /// a client, bot or merc (`IsOfClientBotMerc`), or a pet of one.
    pub(crate) fn keeps_on_npc_only_wipe(&self, h: u16) -> bool {
        self.entity.clients.contains_key(&h)
            || self.entity.npcs.get(&h).is_some_and(|o| {
                o.merc.is_some()
                    || o.bot.is_some()
                    || o.pet.as_ref().is_some_and(|p| {
                        self.entity.clients.contains_key(&p.owner)
                            || self
                                .entity
                                .npcs
                                .get(&p.owner)
                                .is_some_and(|m| m.merc.is_some() || m.bot.is_some())
                    })
            })
    }

    /// The `AI_target_check_timer` part of `AI_Process`: an NPC that is not an `npc_aggro` one
    /// wipes the NPCs from its hate list (to prevent a faction war) but keeps clients and
    /// client pets.
    pub(crate) fn ai_target_check(&mut self, id: u16) {
        let Some(n) = self.entity.npcs.get_mut(&id) else {
            return;
        };
        // (a swarm pet keeps the NPCs it fights: `!GetSwarmInfo()`)
        if !n.ai.target_check.check() || n.npc_aggro || n.swarm.is_some() {
            return;
        }
        let Some(n) = self.entity.npcs.get(&id) else {
            return;
        };
        let npcs: Vec<u16> = n
            .combat
            .hate
            .ids()
            .filter(|&h| !self.keeps_on_npc_only_wipe(h))
            .collect();
        if let Some(n) = self.entity.npcs.get_mut(&id) {
            for h in npcs {
                n.combat.hate.remove(h);
            }
        }
    }

    /// `Mob::CheckFlee` for an NPC that was just damaged.
    pub(crate) fn check_flee(&mut self, id: u16) {
        let Some(n) = self.entity.npcs.get(&id) else {
            return;
        };
        if n.pet.is_some()
            || n.mob.casting.is_casting()
            || n.current_hp == 0
            || n.bodytype == 3
            || n.npc_type.underwater
        {
            return;
        }
        // already fleeing: only the speed matters (movement reads it)
        if n.ai.flee_mode && n.ai.currently_fleeing {
            return;
        }
        if n.ai.ability(spec::FLEEING_IMMUNITY) != 0 || n.mob.buffs.stats.more.immune_to_flee {
            return;
        }
        let hp_ratio = i32::from(n.hp_ratio());
        let top = n.combat.hate.target();
        let Some(top) = top else {
            // no one hates us (a race): just run
            self.start_fleeing(id);
            return;
        };
        let rules = FleeRules::from(&self.rules);
        let Some((top_level, top_hp)) = self
            .entity
            .clients
            .get(&top)
            .map(|c| {
                let max = c.max_hp;
                (
                    c.level,
                    if max > 0 {
                        (c.combat_hp() as f32 / max as f32 * 100.0) as i32
                    } else {
                        0
                    },
                )
            })
            .or_else(|| {
                self.entity
                    .npcs
                    .get(&top)
                    .map(|t| (t.level, i32::from(t.hp_ratio())))
            })
        else {
            return;
        };
        let con_of_top = self
            .rules
            .f()
            .level_con(&self.rules.formula, top_level, n.level);
        let input = FleeInput {
            hp_ratio,
            flee_ratio: flee_ratio(n.ai.flee_percent(), &rules, con_of_top, n.level),
            top_hp_ratio: top_hp,
            con_of_top,
            always_flee: n.ai.ability(spec::ALWAYS_FLEE) != 0,
        };
        // the ally count is only read when the HP and the enemy allow a flee
        let allies = input.hp_ratio < input.flee_ratio
            && input.top_hp_ratio >= 20
            && self.flee_ally_count(id) != 0;
        let Some(z) = self.zone.as_mut() else { return };
        let rng = z.spawns.random.as_mut();
        if check_flee(
            &input,
            rules.if_not_alone,
            || allies,
            |c| crate::aggro::roll(rng, c),
        ) {
            self.start_fleeing(id);
        }
    }

    /// `Mob::StartFleeing`: flee mode on and the first fear point (the next AI pass picks the
    /// point: the movement step owns the pathfinder).
    fn start_fleeing(&mut self, id: u16) {
        if let Some(n) = self.entity.npcs.get_mut(&id) {
            n.ai.flee_mode = true;
            n.ai.currently_fleeing = true;
            // an unreachable fear point makes the step choose a new one at once
            n.ai.fear_target = [n.position[0], n.position[1], n.position[2]];
        }
    }

    /// `Mob::ProcessFlee` (every tic): stop fleeing once the HP is back above the flee ratio.
    fn process_flee(&mut self, id: u16) {
        let Some(n) = self.entity.npcs.get(&id) else {
            return;
        };
        if !n.ai.flee_mode {
            return;
        }
        // ImmuneFleeing (SPA 342) stops a flee that began before it, unless the mob is feared or blind
        if (n.ai.ability(spec::FLEEING_IMMUNITY) != 0 || n.mob.buffs.stats.more.immune_to_flee)
            && !n.mob.buffs.feared
            && !n.mob.buffs.stats.more.is_blind
        {
            if let Some(n) = self.entity.npcs.get_mut(&id) {
                n.ai.currently_fleeing = false;
            }
            return;
        }
        let rules = FleeRules::from(&self.rules);
        let top = n.combat.hate.target().and_then(|t| {
            self.entity
                .clients
                .get(&t)
                .map(|c| c.level)
                .or_else(|| self.entity.npcs.get(&t).map(|x| x.level))
        });
        let ratio = match top {
            Some(l) => flee_ratio(
                n.ai.flee_percent(),
                &rules,
                self.rules.f().level_con(&self.rules.formula, l, n.level),
                n.level,
            ),
            // GetFleeRatio without a hate top is 0
            None => 0,
        };
        let dying = i32::from(n.hp_ratio()) < ratio;
        // stopped for some reason (no fear point, the immunity faded): start again while still dying
        if dying {
            if !n.ai.currently_fleeing {
                self.start_fleeing(id);
            }
            return;
        }
        // StopFleeing: a spell fear or blindness keeps it running
        if let Some(n) = self.entity.npcs.get_mut(&id) {
            n.ai.flee_mode = false;
            if !n.mob.buffs.feared && !n.mob.buffs.stats.more.is_blind {
                n.ai.currently_fleeing = false;
                movement::stop_navigation(n);
            }
        }
    }

    /// The bodies the engaged step needs, by target id (clients and NPCs).
    pub(crate) fn ai_target_bodies(&self) -> std::collections::HashMap<u16, Body> {
        let mut m = std::collections::HashMap::new();
        for n in self.entity.npcs.values() {
            if let Some(t) = n.combat.target
                && let Some(c) = self.entity.clients.get(&t)
            {
                m.insert(t, Body::from(c));
            } else if let Some(t) = n.combat.target
                && let Some(x) = self.entity.npcs.get(&t)
            {
                m.insert(t, Body::from(x));
            }
        }
        m
    }
}

impl AiState {
    /// `GetSpecialAbility(SpecialAbility::FleePercent)`: the value is the percentage
    pub fn flee_percent(&self) -> i32 {
        self.ability(spec::FLEE_PERCENT)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rules() -> FleeRules {
        FleeRules {
            hp_ratio: 25,
            flee_gray: true,
            gray_max_level: 18,
            gray_hp_ratio: 50,
            if_not_alone: false,
        }
    }

    /// `AI_Event_Engaged` sets the combat event and starts the combat record together (mob_ai.cpp:1789-1790), and
    /// `AddToHateList` runs it from the blow itself: a fight that ends before an AI pass is stopped by the next one, so
    /// the fight after it does not count it. Not for a dead attacker, or an NPC this AI does not run (a pet). Before, the
    /// record a blow started ran on into the next fight.
    #[tokio::test]
    async fn a_blow_starts_the_fight_and_an_ai_pass_ends_it() {
        let (mut s, client, npc) = crate::spell_effects::tests::zone_fixture();
        s.entity.clients.get_mut(&client).unwrap().set_combat_hp(20);
        let hit = |damage| eq_formulas::combat::DamageHitInfo {
            damage_done: damage,
            ..Default::default()
        };
        let in_it = |s: &Server| {
            let n = &s.entity.npcs[&npc];
            (n.ai.combat_event, n.combat_record.running())
        };
        let engage = |s: &mut Server| {
            let n = s.entity.npcs.get_mut(&npc).unwrap();
            n.combat.add_hate(client, 10, 0, false);
        };
        engage(&mut s);
        s.apply_damage(client, npc, &hit(10), None, false).await;
        assert_eq!(in_it(&s), (true, true));
        s.entity.npcs.get_mut(&npc).unwrap().combat.hate.clear();
        s.ai_pass(npc);
        assert_eq!(in_it(&s), (false, false));
        engage(&mut s);
        s.apply_damage(client, npc, &hit(3), None, false).await;
        assert_eq!(s.entity.npcs[&npc].combat_record.damage_received(), 3);

        // a dead attacker, and a pet
        for pet in [false, true] {
            let (mut s, client, npc) = crate::spell_effects::tests::zone_fixture();
            s.entity
                .clients
                .get_mut(&client)
                .unwrap()
                .set_combat_hp(if pet { 20 } else { 0 });
            let n = s.entity.npcs.get_mut(&npc).unwrap();
            n.pet = pet.then(|| {
                crate::pets::PetState::new(
                    0,
                    b"Owner".to_vec(),
                    crate::pets::pet_type::NORMAL,
                    0,
                    0,
                )
            });
            n.combat.add_hate(client, 10, 0, false);
            s.apply_damage(client, npc, &hit(10), None, false).await;
            let n = &s.entity.npcs[&npc];
            assert!(
                !n.ai.combat_event && !n.combat_record.running(),
                "pet {pet}"
            );
        }
    }

    /// A client and an NPC with an enter and a leave combat emote and a script that notes every EVENT_COMBAT.
    fn fight() -> (Server, u16, u16, std::path::PathBuf) {
        let (mut s, client, npc) = crate::spell_effects::tests::zone_fixture();
        s.entity.clients.get_mut(&client).unwrap().set_combat_hp(20);
        s.zone.as_mut().unwrap().can_combat = true;
        let row = |event, text: &str| crate::npc_emotes::NpcEmote {
            emoteid: 7,
            event,
            typ: 1,
            text: text.into(),
        };
        s.zone.as_mut().unwrap().spawns.npc_emotes = vec![
            row(crate::npc_emotes::EMOTE_ENTER_COMBAT, "roars"),
            row(crate::npc_emotes::EMOTE_LEAVE_COMBAT, "calms"),
        ];
        let n = s.entity.npcs.get_mut(&npc).unwrap();
        std::sync::Arc::make_mut(&mut n.npc_type).emoteid = 7;
        let dir = crate::quest_events_raised::scripts(
            &mut s,
            &[(
                "global/global_npc.lua",
                "function event_combat(e) e.self:SetEntityVariable('c', e.self:GetEntityVariable('c') .. (e.joined and '1' or '0')) end",
            )],
        );
        (s, client, npc, dir)
    }

    /// The EVENT_COMBAT calls so far (1 joined, 0 left) and the enter and leave emotes the client heard
    async fn seen(s: &mut Server, client: u16, npc: u16) -> (String, usize, usize) {
        s.quest_flush().await;
        let log = s.quest_prox.npc_vars.get(&(npc, "c".to_string()));
        let heard = |word: &[u8]| {
            let out = &s.entity.clients[&client].outbox;
            out.iter()
                .filter(|(_, p)| p.windows(word.len()).any(|w| w == word))
                .count()
        };
        (
            log.cloned().unwrap_or_default(),
            heard(b"roars"),
            heard(b"calms"),
        )
    }

    async fn swing(s: &mut Server, client: u16, npc: u16) {
        let hit = eq_formulas::combat::DamageHitInfo {
            damage_done: 1,
            ..Default::default()
        };
        s.deliver_hit(client, npc, hit, Some(10)).await;
    }

    /// A swing, the AI passes and the end of the fight are one EVENT_COMBAT each way and one emote each way.
    #[tokio::test]
    async fn a_fight_is_told_once_each_way() {
        let (mut s, client, npc, dir) = fight();
        swing(&mut s, client, npc).await;
        s.ai_pass(npc);
        s.ai_pass(npc);
        swing(&mut s, client, npc).await;
        s.entity.npcs.get_mut(&npc).unwrap().combat.hate.clear();
        s.ai_pass(npc);
        s.ai_pass(npc);
        assert_eq!(seen(&mut s, client, npc).await, ("10".to_string(), 1, 1));
        let _ = std::fs::remove_dir_all(dir);
    }

    /// `Mob::WipeHateList` runs `AI_Event_NoLongerEngaged` at once (mob.cpp:4968-4977): at a charm, a leash or evade
    /// and a memory blur, and the next fight is told again. Before, only the next AI pass noticed, which never comes for
    /// a charmed pet, and a swing before it joined no new fight.
    #[tokio::test]
    async fn a_hate_wipe_ends_the_fight_at_once() {
        // a charm, then its end: the pet turns on its owner
        let (mut s, client, npc, dir) = fight();
        swing(&mut s, client, npc).await;
        s.ai_pass(npc);
        let charm = crate::spell_effects::tests::spell(300, 22, 100, 100, true);
        s.charm_effect(npc, client, &charm, 0, 100.0);
        assert!(s.entity.npcs[&npc].pet.is_some(), "charmed");
        assert_eq!(seen(&mut s, client, npc).await, ("10".to_string(), 1, 1));
        s.charm_faded(npc);
        s.ai_pass(npc);
        assert_eq!(seen(&mut s, client, npc).await.0, "101");
        let _ = std::fs::remove_dir_all(dir);

        // evade (the leash's wipe), then a swing; a memory blur, then a swing
        let (mut s, client, npc, dir) = fight();
        swing(&mut s, client, npc).await;
        s.ai_pass(npc);
        s.npc_evade_combat(npc);
        assert_eq!(seen(&mut s, client, npc).await, ("10".to_string(), 1, 1));
        swing(&mut s, client, npc).await;
        assert_eq!(seen(&mut s, client, npc).await.0, "101");
        s.wipe_hate_effect(client, npc, 100);
        assert_eq!(seen(&mut s, client, npc).await.0, "1010");
        swing(&mut s, client, npc).await;
        assert_eq!(seen(&mut s, client, npc).await.0, "10101");
        let _ = std::fs::remove_dir_all(dir);
    }

    /// `AI_Event_Engaged`: a caster that is pulled casts within 300 ms (the autocast timer restarts at 300 ms);
    /// `NPC::Process`: the periodic call for help skips a charmed NPC (`!Charmed()`), and `AI_Event_Engaged` has a pet
    /// hand the call to its owner. Before, a charmed NPC with a hate list picked a target and yelled for help.
    #[tokio::test]
    async fn a_charmed_npc_does_not_call_for_help() {
        let (mut s, client, npc) = crate::spell_effects::tests::zone_fixture();
        for (i, charmed) in [false, true].into_iter().enumerate() {
            crate::timer::set_for_test(1000 + 20_000 * i as u32);
            let n = s.entity.npcs.get_mut(&npc).unwrap();
            n.pet = charmed.then(|| {
                crate::pets::PetState::new(
                    client,
                    b"Owner".to_vec(),
                    crate::pets::pet_type::CHARMED,
                    0,
                    0,
                )
            });
            n.combat.hate.add(client, 10, 0);
            n.combat.target = None;
            n.ai.assist_aggro = false;
            n.ai.assist_cap = 0;
            n.ai.assist_timer = crate::timer::Timer::new(1);
            crate::timer::set_for_test(11_000 + 20_000 * i as u32);
            s.ai_assist_timers(npc);
            assert_eq!(
                s.entity.npcs[&npc].combat.target.is_some(),
                !charmed,
                "charmed {charmed}"
            );
        }
    }

    /// `AI_Process`: only an NPC that is neither `npc_aggro` nor a swarm pet wipes the NPCs from its hate list at its
    /// target check. Before, a swarm pet forgot every NPC it was set on.
    #[tokio::test]
    async fn a_swarm_pet_keeps_the_npcs_on_its_hate_list() {
        let (mut s, _client, npc) = crate::spell_effects::tests::zone_fixture();
        let foe = s.add_npc(crate::npc::Npc::new(
            std::sync::Arc::new(crate::npc_types::NpcType {
                class_: 1,
                level: 10,
                max_hp: 100,
                current_hp: 100,
                ..Default::default()
            }),
            0,
            [0.0; 4],
            None,
        ));
        for (i, swarm) in [false, true].into_iter().enumerate() {
            crate::timer::set_for_test(1000 + 100_000 * i as u32);
            let n = s.entity.npcs.get_mut(&npc).unwrap();
            n.swarm = swarm.then(|| crate::pet_kinds::SwarmInfo {
                owner: 0,
                owner_bonus: Default::default(),
                duration: crate::timer::Timer::new(1000),
                target: 0,
            });
            n.combat.hate.add(foe, 10, 0);
            n.ai.target_check = crate::timer::Timer::new(1);
            crate::timer::set_for_test(60_000 + 100_000 * i as u32);
            s.ai_target_check(npc);
            assert_eq!(
                s.entity.npcs[&npc].combat.hate.contains(foe),
                swarm,
                "swarm {swarm}"
            );
        }
    }

    /// `AI_Process` target check (mob_ai.cpp:1067) -> `HateList::WipeHateList(npc_only)` (hate_list.cpp:50): a bot
    /// (`IsOfClientBotMerc`) and the pet of a bot stay on an NPC's hate list while another NPC is wiped from it.
    #[tokio::test]
    async fn a_bot_and_its_pet_stay_on_an_npcs_hate_list_at_the_target_check() {
        let (mut s, client, npc) = crate::spell_effects::tests::zone_fixture();
        let mk = |s: &mut Server| {
            s.add_npc(crate::npc::Npc::new(
                std::sync::Arc::new(crate::npc_types::NpcType {
                    class_: 1,
                    level: 10,
                    max_hp: 100,
                    current_hp: 100,
                    ..Default::default()
                }),
                0,
                [0.0; 4],
                None,
            ))
        };
        let (foe, bot, pet) = (mk(&mut s), mk(&mut s), mk(&mut s));
        let row = eq_db_repos::tables::bot_data::BotData {
            bot_id: 9,
            owner_id: 42,
            name: "Botty".into(),
            race: 1,
            class_: 1,
            level: 10,
            ..Default::default()
        };
        s.entity.npcs.get_mut(&bot).unwrap().bot = crate::bot::spawn::bot_from_data(&row, None).bot;
        let mut st = crate::pets::PetState::new(bot, b"Botty".to_vec(), 0, 1, 0);
        (st.owner_npc, st.owner_bot) = (true, true);
        s.entity.npcs.get_mut(&pet).unwrap().pet = Some(st);
        crate::timer::set_for_test(1000);
        let n = s.entity.npcs.get_mut(&npc).unwrap();
        for h in [foe, bot, pet, client] {
            n.combat.hate.add(h, 10, 0);
        }
        n.ai.target_check = crate::timer::Timer::new(1);
        crate::timer::set_for_test(60_000);
        s.ai_target_check(npc);
        let hate = &s.entity.npcs[&npc].combat.hate;
        assert!(!hate.contains(foe), "an ordinary NPC is wiped");
        assert!(hate.contains(bot) && hate.contains(pet) && hate.contains(client));
    }

    /// attack.cpp:3188 `AddToHateList`: a bot that hits brings its owner client onto the NPC's hate list (hate 0);
    /// a bot counts as a player for `pcnpc_only_flag` (spells.cpp:830); the formulas see it as `IsBot()`.
    #[tokio::test]
    async fn a_bot_is_a_player_to_the_hate_list_and_the_spell_checks() {
        let (mut s, client, npc) = crate::spell_effects::tests::zone_fixture();
        s.rules.set("Bots:Enabled", "true");
        let bot = s.add_npc(crate::npc::Npc::new(
            std::sync::Arc::new(crate::npc_types::NpcType {
                class_: 1,
                level: 10,
                max_hp: 100,
                current_hp: 100,
                ..Default::default()
            }),
            0,
            [0.0; 4],
            None,
        ));
        let row = eq_db_repos::tables::bot_data::BotData {
            bot_id: 9,
            owner_id: 42,
            name: "Botty".into(),
            race: 1,
            class_: 1,
            level: 10,
            ..Default::default()
        };
        let mut st = crate::bot::spawn::bot_from_data(&row, None).bot;
        st.as_deref_mut().unwrap().owner = Some(client);
        s.entity.npcs.get_mut(&bot).unwrap().bot = st;
        s.pet_owner_joins_hate(bot, npc);
        assert!(s.entity.npcs[&npc].combat.hate.contains(client));
        let mut heal = crate::spell_effects::tests::spell(356, 0, 40, 0, false);
        heal.pcnpc_only = 2;
        assert_eq!(
            s.pcnpc_refusal(bot, &heal),
            Some("This spell only works on NPCs.")
        );
        heal.pcnpc_only = 1;
        assert_eq!(s.pcnpc_refusal(bot, &heal), None);
        let n = &s.entity.npcs[&bot];
        let m = crate::combat::npc_mob(n, &s.combat_data, &s.rules);
        assert!(m.is_bot);
    }

    /// `CheckFlee`: a casting NPC does not start to flee.
    #[tokio::test]
    async fn an_engaged_caster_casts_soon_and_a_casting_npc_does_not_flee() {
        let (mut s, client, npc) = crate::spell_effects::tests::zone_fixture();
        {
            let n = s.entity.npcs.get_mut(&npc).unwrap();
            n.spell_ai = Some(Box::new(crate::npc_spells::NpcAi {
                spells: vec![],
                vars: Default::default(),
                autocast: crate::timer::Timer::new(30_000),
                mana_tic: crate::timer::Timer::new(6000),
            }));
            n.combat.hate.add(client, 10, 0);
        }
        {
            let c = s.entity.clients.get_mut(&client).unwrap();
            (c.max_hp, c.current_hp) = (100, 100);
        }
        s.ai_event_engaged(npc);
        let n = &s.entity.npcs[&npc];
        assert_eq!(n.spell_ai.as_ref().unwrap().autocast.remaining(), 300);
        let n = s.entity.npcs.get_mut(&npc).unwrap();
        n.current_hp = 1;
        n.ai.special[spec::ALWAYS_FLEE] = 1;
        n.mob.casting.active = Some(crate::spells::Cast::for_test(std::sync::Arc::new(
            crate::spell_effects::tests::spell(1, 0, 0, 0, false),
        )));
        s.check_flee(npc);
        assert!(!s.entity.npcs[&npc].ai.flee_mode, "casting");
        s.entity.npcs.get_mut(&npc).unwrap().mob.casting.active = None;
        s.check_flee(npc);
        assert!(
            s.entity.npcs[&npc].ai.flee_mode,
            "flees once the cast is over"
        );
    }

    /// `Mob::StopFleeing` leaves a spell-feared mob running (fearpath.cpp:179). Before, healing it above its
    /// flee ratio ended the fear run.
    #[tokio::test]
    async fn a_heal_does_not_end_a_spell_fear() {
        let (mut s, client, npc) = crate::spell_effects::tests::zone_fixture();
        let n = s.entity.npcs.get_mut(&npc).unwrap();
        n.combat.hate.add(client, 10, 0);
        n.ai.flee_mode = true;
        n.ai.currently_fleeing = true;
        n.buffs.feared = true;
        s.process_flee(npc);
        let n = &s.entity.npcs[&npc];
        assert!(!n.ai.flee_mode && n.ai.currently_fleeing);
    }

    /// `Mob::ProcessFlee`: a mob in flee mode whose run stopped (no fear point, an immunity that faded) starts
    /// again while it is still below its flee ratio.
    #[tokio::test]
    async fn a_paused_flee_starts_again() {
        let (mut s, client, npc) = crate::spell_effects::tests::zone_fixture();
        {
            let c = s.entity.clients.get_mut(&client).unwrap();
            (c.max_hp, c.current_hp) = (100, 100);
        }
        let n = s.entity.npcs.get_mut(&npc).unwrap();
        n.combat.hate.add(client, 10, 0);
        n.current_hp = 1;
        n.ai.flee_mode = true;
        n.ai.currently_fleeing = false;
        s.process_flee(npc);
        assert!(s.entity.npcs[&npc].ai.currently_fleeing);
    }

    /// `NPC::Process` calls ProcessFlee on the tic only while `currently_fleeing` (npc.cpp:631): a flee that
    /// stopped for want of a fear point stays stopped until new damage. Before, the next tic ran again.
    #[tokio::test]
    async fn the_tic_does_not_restart_a_stopped_flee() {
        let (mut s, client, npc) = crate::spell_effects::tests::zone_fixture();
        let n = s.entity.npcs.get_mut(&npc).unwrap();
        n.spawned = true;
        n.combat.hate.add(client, 10, 0);
        n.current_hp = 1;
        n.ai.last_hp = 1;
        n.ai.flee_mode = true;
        n.ai.currently_fleeing = false;
        n.ai.tic.trigger();
        s.ai_pass(npc);
        assert!(!s.entity.npcs[&npc].ai.currently_fleeing);
    }

    /// An NPC that engages is sent as PlayerState::Aggressive to the clients and loses it when it disengages
    /// (`Mob::SendAddPlayerState` / `Mob::SendRemovePlayerState` in AI_Process). Before, no NPC sent it.
    #[test]
    fn an_engaged_npc_is_aggressive_to_the_clients() {
        let (mut s, _) = crate::itest::server(
            0,
            crate::itest::dead_db(),
            vec![crate::itest::test_zone_row()],
        );
        s.zone = Some(crate::zone::Zone::new(
            &s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0,
        ));
        let mut c = crate::client::Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
        c.client_state = crate::client::ClientState::Connected;
        c.conn_state = crate::client::ConnState::ClientConnectFinished;
        let cid = s.entity.add_client(c);
        let t = std::sync::Arc::new(crate::npc_types::NpcType::default());
        let id = s.add_npc(crate::npc::Npc::new(t, 0, [0.0; 4], None));
        s.entity.npcs.get_mut(&id).unwrap().spawned = true;
        let sent = |s: &mut crate::Server| -> Vec<eq_rof2::EmuOp> {
            let c = s.entity.clients.get_mut(&cid).unwrap();
            c.outbox.drain(..).map(|(op, _)| op).collect()
        };
        sent(&mut s);
        s.entity
            .npcs
            .get_mut(&id)
            .unwrap()
            .combat
            .hate
            .add(cid, 10, 0);
        s.ai_pass(id);
        assert!(sent(&mut s).contains(&eq_rof2::ops::OP_PlayerStateAdd));
        assert_eq!(s.entity.npcs[&id].player_state, AGGRESSIVE);
        s.entity.npcs.get_mut(&id).unwrap().combat.hate.clear();
        s.ai_pass(id);
        assert!(sent(&mut s).contains(&eq_rof2::ops::OP_PlayerStateRemove));
        assert_eq!(s.entity.npcs[&id].player_state, 0);
    }

    /// `NPC::Process` returns for a mezzed or stunned NPC before `AI_Process` (npc.cpp:748-757): a mez that puts its
    /// caster on the hate list announces no engagement and gets no target until it ends. Before, the mezzed NPC turned
    /// aggressive and targeted the caster at once.
    #[test]
    fn a_mezzed_npc_announces_no_engagement() {
        let (mut s, _) = crate::itest::server(
            0,
            crate::itest::dead_db(),
            vec![crate::itest::test_zone_row()],
        );
        s.zone = Some(crate::zone::Zone::new(
            &s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0,
        ));
        let t = std::sync::Arc::new(crate::npc_types::NpcType::default());
        let id = s.add_npc(crate::npc::Npc::new(t.clone(), 0, [0.0; 4], None));
        let other = s.add_npc(crate::npc::Npc::new(t, 0, [0.0; 4], None));
        let o = s.entity.npcs.get_mut(&other).unwrap();
        (o.spawned, o.current_hp) = (true, 100);
        let n = s.entity.npcs.get_mut(&id).unwrap();
        (n.spawned, n.current_hp) = (true, 100);
        n.buffs.mezzed = true;
        n.combat.hate.add(other, 10, 0);
        s.ai_pass(id);
        s.scan_npc_aggro();
        assert_eq!(s.entity.npcs[&id].player_state, 0);
        assert_eq!(s.entity.npcs[&id].combat.target, None);
        s.entity.npcs.get_mut(&id).unwrap().buffs.mezzed = false;
        s.ai_pass(id);
        s.scan_npc_aggro();
        assert_eq!(s.entity.npcs[&id].player_state, AGGRESSIVE);
        assert_eq!(s.entity.npcs[&id].combat.target, Some(other));
    }

    /// Mob::AI_Process runs for a pet too: a pet's engagement is announced, and an NPC charmed out of
    /// a fight stops being aggressive. Before, a pet was never aggressive and a charmed NPC stayed so.
    #[test]
    fn a_pet_is_aggressive_to_the_clients_while_it_fights() {
        let (mut s, _) = crate::itest::server(
            0,
            crate::itest::dead_db(),
            vec![crate::itest::test_zone_row()],
        );
        s.zone = Some(crate::zone::Zone::new(
            &s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0,
        ));
        let t = std::sync::Arc::new(crate::npc_types::NpcType::default());
        let id = s.add_npc(crate::npc::Npc::new(t, 0, [0.0; 4], None));
        let n = s.entity.npcs.get_mut(&id).unwrap();
        n.spawned = true;
        n.pet = Some(crate::pets::PetState::new(
            999,
            "Owner".into(),
            crate::pets::pet_type::CHARMED,
            0,
            0,
        ));
        n.combat.hate.add(998, 10, 0);
        s.ai_pass(id);
        assert_eq!(s.entity.npcs[&id].player_state, AGGRESSIVE);
        s.entity
            .npcs
            .get_mut(&id)
            .unwrap()
            .pet
            .as_mut()
            .unwrap()
            .stop = true;
        s.ai_pass(id);
        assert_eq!(s.entity.npcs[&id].player_state, 0);
    }

    /// `Mob::AI_Event_NoLongerEngaged` clears the rampage list (Mob::ClearRampage). Before, an NPC kept the
    /// names of its last fight and rampaged on them in the next one.
    #[test]
    fn leaving_combat_clears_the_rampage_list() {
        let (mut s, _) = crate::itest::server(
            0,
            crate::itest::dead_db(),
            vec![crate::itest::test_zone_row()],
        );
        s.zone = Some(crate::zone::Zone::new(
            &s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0,
        ));
        let t = std::sync::Arc::new(crate::npc_types::NpcType::default());
        let id = s.add_npc(crate::npc::Npc::new(t, 0, [0.0; 4], None));
        s.entity.npcs.get_mut(&id).unwrap().combat.rampage = vec![5, 6];
        s.ai_event_no_longer_engaged(id);
        assert!(s.entity.npcs[&id].combat.rampage.is_empty());
    }

    #[test]
    fn flee_ratio_uses_the_ability_then_the_gray_rule_then_the_default() {
        assert_eq!(flee_ratio(40, &rules(), con::GRAY, 10), 40);
        assert_eq!(flee_ratio(0, &rules(), con::GRAY, 10), 50);
        // a gray con above FleeGrayMaxLevel uses the normal ratio
        assert_eq!(flee_ratio(0, &rules(), con::GRAY, 19), 25);
        assert_eq!(flee_ratio(0, &rules(), con::YELLOW, 10), 25);
        let mut r = rules();
        r.flee_gray = false;
        assert_eq!(flee_ratio(0, &r, con::GRAY, 10), 25);
    }

    #[test]
    fn flee_chance_follows_the_con() {
        assert_eq!(flee_chance(con::GRAY), 100);
        assert_eq!(flee_chance(con::GREEN), 90);
        assert_eq!(flee_chance(con::LIGHT_BLUE), 90);
        assert_eq!(flee_chance(con::DARK_BLUE), 80);
        for c in [con::WHITE, con::YELLOW, con::RED] {
            assert_eq!(flee_chance(c), 70);
        }
    }

    fn input() -> FleeInput {
        FleeInput {
            hp_ratio: 20,
            flee_ratio: 25,
            top_hp_ratio: 80,
            con_of_top: con::WHITE,
            always_flee: false,
        }
    }

    #[test]
    fn flees_below_the_ratio_after_a_successful_roll() {
        let mut asked = None;
        assert!(check_flee(
            &input(),
            false,
            || false,
            |c| {
                asked = Some(c);
                true
            }
        ));
        assert_eq!(asked, Some(70));
        // a failed roll does not flee
        assert!(!check_flee(&input(), false, || false, |_| false));
    }

    #[test]
    fn does_not_flee_at_or_above_the_ratio_or_from_a_dying_enemy() {
        let mut i = input();
        i.hp_ratio = 25;
        assert!(!check_flee(&i, false, || false, |_| true));
        let mut i = input();
        i.top_hp_ratio = 19;
        assert!(!check_flee(&i, false, || false, |_| true));
        i.top_hp_ratio = 20;
        assert!(check_flee(&i, false, || false, |_| true));
    }

    #[test]
    fn flee_if_not_alone_rule_and_always_flee() {
        // allies nearby: no flee unless FleeIfNotAlone (the roll is not even made)
        assert!(!check_flee(&input(), false, || true, |_| panic!("rolled")));
        assert!(check_flee(&input(), true, || true, |_| true));
        // AlwaysFlee skips the roll and the ally check
        let mut i = input();
        i.always_flee = true;
        assert!(check_flee(
            &i,
            false,
            || panic!("counted"),
            |_| panic!("rolled")
        ));
        // but not above the ratio
        i.hp_ratio = 30;
        assert!(!check_flee(&i, false, || false, |_| true));
    }

    #[test]
    fn fear_speed_follows_hp_and_snares() {
        // run speed 1.25 -> base run 50, walk 18, fear 39
        let f = |hp, mm| fear_speed(39, 18, 50, hp, mm, false);
        assert_eq!(f(100, 0), 39);
        assert_eq!(f(49, 0), 39 * 82 / 100);
        assert_eq!(f(24, 0), 19);
        assert_eq!(f(14, 0), 9);
        assert_eq!(f(4, 0), 6);
        // a 50% snare or worse crawls, and nothing at low HP
        assert_eq!(f(60, -60), 12);
        assert_eq!(f(40, -60), 8);
        assert_eq!(f(10, -60), 0);
        // a smaller snare scales the base run speed
        assert_eq!(f(100, -20), 39 - 50 * 20 / 100);
        assert_eq!(fear_speed(39, 18, 50, 100, 0, true), 0);
        assert_eq!(base_fear_speed(1.25, 50), 39);
        assert_eq!(base_fear_speed(0.7, 28), 25);
    }

    /// `Mob::AI_Process` returns under divine aura before it pursues (mob_ai.cpp:1115). Before, the NPC chased.
    #[test]
    fn divine_aura_stops_the_pursuit() {
        let mut n = npc("");
        n.ai_movement_timer.trigger();
        n.ai.combat_event = true;
        n.buffs.divine_aura = true;
        let (engaged, _) = step(&mut n, Some((body(100.0, 0.0), true)), 1000);
        assert!(engaged && n.mv.commands.is_empty(), "{:?}", n.mv.commands);
    }

    /// The blind, fish and outdoor branches of `CalculateNewFearpoint` (fearpath.cpp:259, 360, 380). Before,
    /// all of them took a random place on the ground within 250 units.
    #[test]
    fn a_fear_point_for_the_blind_the_fish_and_the_outdoors() {
        // one floor at z -20, under a mob at z 0
        let mut m = 0x0100_0000u32.to_le_bytes().to_vec();
        m.extend(2u32.to_le_bytes());
        m.extend([0; 6]);
        for f in [
            [-999f32, -999., -20., 999., -999., -20., 999., 999., -20.],
            [-999., -999., -20., 999., 999., -20., -999., 999., -20.],
        ] {
            for v in f.iter().chain(&[0.0, 0.0, 1.0, 0.0]) {
                m.extend(v.to_le_bytes());
            }
        }
        let map = eq_map::Map::from_bytes(&m).unwrap();
        let point = |n: &mut Npc, rng: &[f64], area: FearArea, target| {
            let mut rules = Rules::default();
            rules.set("Pathing:Fear", "false");
            let (mut pf, mut out) = (PathfinderNull, vec![]);
            let mut ctx = Ctx {
                map: Some(&map),
                water: None,
                pathing: &mut pf,
                rules: &rules,
                frame_time: 0.05,
                now: 1000,
                out: &mut out,
            };
            n.position = [0.0; 4];
            let mut rng = crate::random::Scripted::new(rng);
            calculate_new_fearpoint(&mut ctx, n, &mut rng, area, target);
            assert!(n.ai.currently_fleeing);
            n.ai.fear_target
        };
        let mut blind = npc("");
        blind.mob.buffs.stats.more.is_blind = true;
        let moving = FearArea {
            target_moving: true,
            ..Default::default()
        };
        let at = Some([7.0, 8.0, 9.0]);
        assert_eq!(point(&mut blind, &[79.0], moving, at), [7.0, 8.0, 9.0]);
        assert_ne!(
            point(&mut blind, &[20.0], FearArea::default(), at),
            [7.0, 8.0, 9.0]
        );
        // one that flees at low hit points (IsFeared, mob.h:1238) runs away, not at its target
        blind.ai.flee_mode = true;
        assert_ne!(point(&mut blind, &[20.0], moving, at), [7.0, 8.0, 9.0]);
        // a levitating client runs straight: its own height, not the floor below
        let mut lev = npc("");
        lev.ai.levitating = true;
        assert_eq!(
            point(&mut lev, &[30.0, 0.0, 40.0, 0.0], FearArea::default(), None),
            [30.0, 40.0, 0.0]
        );
        let mut fish = npc("");
        std::sync::Arc::make_mut(&mut fish.npc_type).underwater = true;
        let kedge = FearArea {
            zone_id: 64,
            ..Default::default()
        };
        assert_eq!(
            point(&mut fish, &[90.0, 0.0, 30.0, 0.0], kedge, None),
            [90.0, 30.0, 0.0]
        );
        // outdoors: 100 + 50 is too near, 150 + 100 is taken
        let out = FearArea {
            open_outdoor: true,
            ..Default::default()
        };
        let p = point(
            &mut npc(""),
            &[100.0, 50.0, 150.0, 100.0, 1.0, 0.0],
            out,
            None,
        );
        assert_eq!([p[0], p[1]], [150.0, -100.0]);
    }

    #[test]
    fn special_ability_lookup_reads_value_and_params() {
        let s = AiState::new("32,1,400^21,1^37,1,35");
        assert_eq!(s.ability(spec::LEASH), 1);
        assert_eq!(s.param(spec::LEASH, 0), 400);
        assert_eq!(s.ability(spec::FLEEING_IMMUNITY), 1);
        assert_eq!(s.flee_percent(), 1);
        assert_eq!(s.ability(spec::TETHER), 0);
    }

    // ---- engaged_step ------------------------------------------------------------------------

    use crate::npc_types::NpcType;
    use eq_map::pathfinder::PathfinderNull;
    use std::sync::Arc;

    fn npc(special: &str) -> Npc {
        let t = NpcType {
            level: 10,
            runspeed: 1.25,
            flymode: -1,
            aggroradius: 70,
            assistradius: 70,
            special_abilities: special.into(),
            ..NpcType::default()
        };
        let mut n = Npc::new(Arc::new(t), 0, [0.0, 0.0, 0.0, 0.0], None);
        n.id = 5;
        n.spawn_point = [0.0, 0.0, 0.0, 128.0];
        n
    }

    fn body(x: f32, y: f32) -> Body {
        Body::from(&{
            let mut t = npc("");
            t.position = [x, y, 0.0, 0.0];
            t
        })
    }

    /// SpecialAbility::NPCChaseDistance (40): in sight and within the band (here 30..=100) the NPC stands its
    /// ground and has no speed; out of the band or out of sight it chases again.
    #[test]
    fn chase_distance_pseudo_roots_within_its_band() {
        let mut n = npc("40,1,100,30,0");
        let from = Body::from(&n);
        let hitbox = Rules::default().r("Combat:HitBoxMod");
        chase_distance_pseudo_root(&mut n, from, body(50.0, 0.0), true, hitbox);
        assert!(n.pseudo_rooted);
        assert_eq!(n.movespeed(), 0.0);
        chase_distance_pseudo_root(&mut n, from, body(50.0, 0.0), false, hitbox);
        assert!(!n.pseudo_rooted, "out of sight");
        chase_distance_pseudo_root(&mut n, from, body(150.0, 0.0), true, hitbox);
        assert!(!n.pseudo_rooted, "past the band");
        chase_distance_pseudo_root(&mut n, from, body(20.0, 0.0), true, hitbox);
        assert!(!n.pseudo_rooted, "short of the band");
        assert!(n.movespeed() > 0.0);
        // no ability: nothing changes
        let mut plain = npc("");
        chase_distance_pseudo_root(&mut plain, from, body(50.0, 0.0), true, hitbox);
        assert!(!plain.pseudo_rooted);
    }

    fn step(n: &mut Npc, target: Option<(Body, bool)>, now: u32) -> (bool, Vec<Update>) {
        let rules = Rules::default();
        let mut pf = PathfinderNull;
        let mut out = vec![];
        let mut ctx = Ctx {
            map: None,
            water: None,
            pathing: &mut pf,
            rules: &rules,
            frame_time: 0.05,
            now: u64::from(now),
            out: &mut out,
        };
        let mut rng = crate::random::Scripted::new(&[150.0, 10.0, 40.0, 90.0]);
        let r = engaged_step(&mut ctx, n, &mut rng, target, FearArea::default());
        (r, out)
    }

    /// The z clip compares the target's `GetZOffset()` (0.2 size times the model factor, 3.125 by default),
    /// not 0.2 size (mob_ai.cpp:1034). Before, this NPC was not moved onto its target.
    #[test]
    fn the_z_clip_uses_the_targets_z_offset() {
        let rules = Rules::default();
        let mut pf = eq_map::pathfinder::PathfinderNavmesh::from_mesh(None);
        let mut out = vec![];
        let mut ctx = Ctx {
            map: None,
            water: None,
            pathing: &mut pf,
            rules: &rules,
            frame_time: 0.05,
            now: 1000,
            out: &mut out,
        };
        let mut n = npc("");
        n.position = [0.0; 4];
        n.moving = true;
        n.ai.z_clip.trigger();
        let mut to = body(50.0, 0.0);
        to.pos[2] = -(22.5 + n.z_offset());
        let mut rng = crate::random::Scripted::default();
        engaged_step(
            &mut ctx,
            &mut n,
            &mut rng,
            Some((to, true)),
            FearArea::default(),
        );
        assert_eq!(n.position[0], 50.0);
    }

    #[test]
    fn pursuit_waits_for_the_combat_event_then_runs_to_the_target() {
        let mut n = npc("");
        n.position = [0.0, 0.0, 0.0, 0.0];
        n.ai_movement_timer.trigger();
        let t = Some((body(100.0, 0.0), true));
        // not yet "in combat" (EVENT_COMBAT not sent): the NPC does not move
        assert!(step(&mut n, t, 10_000).0);
        assert!(n.mv.commands.is_empty());
        n.ai.combat_event = true;
        n.ai_movement_timer.trigger();
        assert!(step(&mut n, t, 10_000).0);
        assert!(!n.mv.commands.is_empty(), "no movement command queued");
    }

    #[test]
    fn in_reach_the_npc_stops_and_faces_the_target() {
        let mut n = npc("");
        n.position = [0.0, 0.0, 0.0, 0.0];
        n.ai.combat_event = true;
        n.ai_movement_timer.trigger();
        // 4 units east: in melee reach, heading 128 (east)
        let (handled, _) = step(&mut n, Some((body(4.0, 0.0), true)), 10_000);
        assert!(handled);
        assert!(
            n.mv.commands
                .iter()
                .any(|c| matches!(c, movement::Cmd::Rotate { .. })),
            "{:?}",
            n.mv.commands
        );
    }

    #[test]
    fn a_fleeing_npc_runs_to_its_fear_point_and_picks_a_new_one() {
        let mut n = npc("");
        n.position = [0.0, 0.0, 0.0, 0.0];
        n.ai.flee_mode = true;
        n.ai.currently_fleeing = true;
        // the fear point is where the NPC stands: a new one is picked at once
        n.ai.fear_target = [0.0, 0.0, 0.0];
        n.ai_movement_timer.trigger();
        let (handled, _) = step(&mut n, Some((body(5.0, 0.0), true)), 10_000);
        assert!(handled, "a fleeing NPC never takes the pursuit branch");
        let t = n.ai.fear_target;
        assert!(n.ai.currently_fleeing);
        // x = 150 - 10, y = 40 - 90 from the scripted rolls
        assert_eq!((t[0], t[1]), (140.0, -50.0));
        assert!(!n.mv.commands.is_empty());
        // a far fear point is kept
        let mut m = npc("");
        m.ai.flee_mode = true;
        m.ai.currently_fleeing = true;
        m.ai.fear_target = [100.0, 0.0, 0.0];
        m.ai_movement_timer.trigger();
        step(&mut m, None, 10_000);
        assert_eq!(m.ai.fear_target, [100.0, 0.0, 0.0]);
    }

    #[test]
    fn a_rooted_fleeing_npc_fights_where_it_stands() {
        let mut n = npc("");
        n.position = [0.0, 0.0, 0.0, 0.0];
        n.ai.flee_mode = true;
        n.ai.currently_fleeing = true;
        n.buffs.rooted = true;
        n.ai_movement_timer.trigger();
        let (handled, _) = step(&mut n, Some((body(4.0, 0.0), true)), 10_000);
        assert!(handled);
        assert!(
            n.mv.commands
                .iter()
                .all(|c| !matches!(c, movement::Cmd::Move { .. }))
        );
    }

    #[test]
    fn fleeing_moves_at_the_fear_speed() {
        // 3 units/step check: run speed 1.25 -> base run 50 -> fear 39 at full HP, slower hurt
        let n = npc("");
        assert_eq!(base_fear_speed(n.runspeed, n.base_runspeed), 39);
        assert_eq!(
            fear_speed(39, n.base_walkspeed, n.base_runspeed, 100, 0, false),
            39
        );
        assert!(fear_speed(39, n.base_walkspeed, n.base_runspeed, 10, 0, false) < 39);
    }
}
