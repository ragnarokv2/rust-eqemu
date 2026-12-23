//! `Bot::AI_Process` (zone/bot.cpp:2114), B5b: the checks that come before a fight and the out-of-combat
//! part: `IsAIProcessValid`, the follow mob, `CheckIfIncapacitated`, the hold order, `DoOutOfCombatChecks` and
//! `TryNonCombatMovementChecks` (follow the follow mob, or hold the guard point).
//!
//! An engaged bot falls through to the NPC code (pursuit and swings) until B5c ports the engaged half
//! (`GetBotTarget`, combat range, positioning, `DoClassAttacks`). Not yet here: `TryAutoDefend`,
//! `TryIdleChecks` (idle casting and meditation, B6) and `SetOwnerTarget` (the attack flag, B5c).

use crate::bot::process::{AiEvent, PetAi};
use crate::movement::{self, Ctx, Mode};
use crate::npc::Npc;
use crate::random::ZoneRandom;

/// What the pass over the zone's bots works out for one bot before the movement loop (it needs the
/// clients and the groups, which the loop does not hold).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Plan {
    /// the zone part of the fear point choice (`ai::FearArea`)
    pub area: crate::ai::FearArea,
    /// the bot is a member of a group (`!bot_group && !raid` makes `IsAIProcessValid` false)
    pub in_group: bool,
    /// the bot is in a raid but in none of its groups (`raid && r_group == RAID_GROUPLESS`): it only follows, as if held
    pub raid_groupless: bool,
    /// where the follow mob stands (`follow_mob->GetPosition()`)
    pub follow_pos: [f32; 4],
    /// where the owner stands (the leash is measured from it)
    pub owner_pos: [f32; 4],
    /// the owner's target when the bot has the attack order and `HasBotAttackFlag(target)` holds
    pub owner_attack: Option<Target>,
    /// the bot's current target
    pub target: Option<Target>,
    /// the owner's current target (the pull order's) and `bot_owner->GetBotPulling()`: one of the owner's bots
    /// pulls or returns
    pub owner_target: Option<Target>,
    pub owner_pulling: bool,
    /// `GetBotRangedValue()` (bow range + arrow range, 0 without a usable pair)
    pub ranged_value: f32,
    /// what `prepare` found: the hate list holds someone (`IsEngaged`), the target passed the checks up to
    /// combat range (`IsValidTarget`, divine aura), and the bot is on its way back from a pull
    pub engaged: bool,
    pub fight: bool,
    pub returning_move: bool,
    /// what `pre_cast` found: the bot is at combat range of its target, it must wait (positioning, turning) before
    /// it casts, shoots or swings, and a puller holds still in sight of its target
    pub pre_done: bool,
    pub at_range: bool,
    pub busy: bool,
    pub pull_hold: bool,
    /// `Bots:UseSpellPulling`: the range of `Bots:PullSpellID` when that is a valid spell (a pull reaches this far)
    pub pull_spell_range: Option<f32>,
    /// `Bots:LeashDistance` (a squared distance)
    pub leash: f32,
    /// `Combat:HitBoxMod`, `Combat:MinRangedAttackDist`
    pub hitbox_mod: f32,
    pub min_ranged_dist: f32,
    /// `Bots:MinJitterTimer`, `Bots:MaxJitterTimer`
    pub jitter: (i32, i32),
}

/// What the AI reads of a mob it fights: gathered by the server before the movement loop.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Target {
    pub id: u16,
    pub pos: [f32; 4],
    pub size: f32,
    pub race: u16,
    /// `IsNPC()`
    pub is_npc: bool,
    pub mezzed: bool,
    pub feared: bool,
    pub rooted: bool,
    /// `Mob::HasBotAttackFlag(target)` for this bot
    pub attack_flagged: bool,
    /// `IsAttackAllowed(target)`
    pub attack_allowed: bool,
    /// the target's own owner is a client, bot or merc (`GetUltimateOwner()->IsOfClientBotMerc()`)
    pub owned_by_player: bool,
    /// `tar->CheckAggro(this)`: the bot is on the target's hate list
    pub aggro_on_bot: bool,
    /// `IsEnraged()` of the target
    pub enraged: bool,
    /// `HasTargetReflection()`: the target's own target is the bot
    pub reflects: bool,
    /// `GetHateList().size()` of the target is not 0
    pub has_hate: bool,
    /// `DoLosChecks(target)` from the bot
    pub has_los: bool,
}

/// `CombatRangeOutput` (zone/bot.h)
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CombatRange {
    pub at_combat_range: bool,
    pub melee_distance_min: f32,
    pub melee_distance: f32,
    pub melee_distance_max: f32,
}

/// The inputs of `Bot::EvaluateCombatRange` besides the sizes and races of the two mobs.
#[derive(Clone, Copy, Debug)]
pub struct RangeInput {
    pub taunting: bool,
    /// `IsBotRanged()`, `GetBotRangedValue()` (0 without a ranged weapon and ammo), `GetBotDistanceRanged()`
    pub ranged: bool,
    pub ranged_value: f32,
    pub distance_ranged: f32,
    /// `GetLevel() >= GetStopMeleeLevel()`
    pub stop_melee_level: bool,
    /// `GetMaxMeleeRange()`
    pub max_melee_range: bool,
    pub target_distance: f32,
    pub hitbox_mod: f32,
    pub min_ranged_dist: f32,
}

/// `Bot::EvaluateCombatRange` (bot.cpp:3060). `size`/`race` are the bot's, `tsize`/`trace` the target's.
pub fn evaluate_combat_range(
    size: f32,
    race: u16,
    tsize: f32,
    trace: u16,
    i: RangeInput,
) -> CombatRange {
    // LavaDragon 49, Wurm 158, GhostDragon 196 have a fixed size
    let fixed = |r: u16| matches!(r, 49 | 158 | 196);
    let norm = |s: f32, r: u16| {
        if fixed(r) {
            60.0
        } else if s < 6.0 {
            8.0
        } else {
            s
        }
    };
    let mut size_mod = norm(size, race);
    let other = norm(tsize, trace);
    if other > size_mod {
        size_mod = other;
    }
    if size_mod > 29.0 {
        size_mod *= size_mod;
    } else if size_mod > 19.0 {
        let s = size_mod;
        size_mod = s * (s * 2.0);
    } else {
        let s = size_mod;
        size_mod = s * (s * 4.0);
    }
    // VeliousDragon 184, DragonSkeleton 89
    if trace == 184 {
        size_mod *= 1.75;
    }
    if trace == 89 {
        size_mod *= 2.25;
    }
    size_mod *= i.hitbox_mod;
    if size_mod > 10000.0 {
        size_mod /= 7.0;
    }
    let max = size_mod.sqrt();
    let (min, dist) = if i.taunting {
        (max * 0.25, max * 0.45)
    } else if i.ranged {
        let max_distance = if i.ranged_value == 0.0 {
            i.distance_ranged
        } else {
            i.ranged_value
        };
        (
            i.min_ranged_dist.max(i.distance_ranged * 0.75),
            max_distance.min(i.distance_ranged),
        )
    } else if i.stop_melee_level {
        (
            max.max(i.distance_ranged * 0.75),
            (max * 1.25).max(i.distance_ranged),
        )
    } else if i.max_melee_range {
        (max * 0.80, max * 0.95)
    } else {
        (max * 0.30, max * 0.65)
    };
    CombatRange {
        at_combat_range: i.target_distance <= dist,
        melee_distance_min: min,
        melee_distance: dist,
        melee_distance_max: max,
    }
}

/// `DistanceSquared` of the positions (x, y, z)
fn dist2(a: [f32; 4], b: [f32; 4]) -> f32 {
    (0..3).map(|i| (a[i] - b[i]).powi(2)).sum()
}

/// `Bot::TryNonCombatMovementChecks` (bot.cpp:2504): true when the bot started or stopped moving. `casting`
/// is `IsCasting()`; a bard may move while it casts.
fn non_combat_movement(ctx: &mut Ctx, n: &mut Npc, follow_pos: [f32; 4], casting: bool) -> bool {
    if !n.ai_movement_timer.check() || (casting && n.class_ != 8) {
        return false;
    }
    let guarding = n.bot.as_deref().is_some_and(|b| b.orders.guard);
    let goal = if guarding { n.guard_point } else { follow_pos };
    let follow = n
        .bot
        .as_deref()
        .map_or(0, |b| b.base_settings.follow_distance_squared) as f32;
    if dist2(n.position, goal) > follow {
        if !n.buffs.rooted {
            if let Some(b) = n.bot.as_deref_mut() {
                b.process.rest.disable();
            }
            // RunTo
            run_to(ctx, n, goal[0], goal[1], goal[2]);
            return true;
        }
    } else if n.moving {
        movement::stop_navigation(n);
        return true;
    }
    false
}

/// `Bot::RunTo` (waypoints.cpp:1275): a sitting bot stands first (`if (IsSitting()) Stand()`), then `Mob::RunTo`.
fn run_to(ctx: &mut Ctx, n: &mut Npc, x: f32, y: f32, z: f32) {
    if n.appearance == 1 && !n.moving {
        n.appearance = 0;
        if let Some(b) = n.bot.as_deref_mut() {
            b.process.events.push(AiEvent::StoodUp);
        }
    }
    movement::navigate_to(ctx, n, x, y, z, Mode::Running);
}

/// `PlayerState::Aggressive`
const AGGRESSIVE_STATE: u32 = 4;

/// `if (!(m_PlayerState & Aggressive)) SendAddPlayerState(Aggressive)` (bot.cpp:2278, 2795): the packet is the server's.
fn add_aggressive(n: &mut Npc) {
    if n.player_state & AGGRESSIVE_STATE == 0 {
        n.player_state |= AGGRESSIVE_STATE;
        if let Some(b) = n.bot.as_deref_mut() {
            b.process.events.push(AiEvent::Aggressive(true));
        }
    }
}

/// `if (m_PlayerState & Aggressive) SendRemovePlayerState(Aggressive)` (bot.cpp:2588, 3340)
fn remove_aggressive(n: &mut Npc) {
    if n.player_state & AGGRESSIVE_STATE != 0 {
        n.player_state &= !AGGRESSIVE_STATE;
        if let Some(b) = n.bot.as_deref_mut() {
            b.process.events.push(AiEvent::Aggressive(false));
        }
    }
}

/// An order to the bot's pet, for the server's pass (`Server::bot_pet_order`); a bot with no pet ignores it there.
fn pet(n: &mut Npc, order: PetAi) {
    if let Some(b) = n.bot.as_deref_mut() {
        b.process.events.push(AiEvent::Pet(order));
    }
}

/// `Bot::SetOwnerTarget` (bot.cpp:3518): the orders end (a pet that pulled or returned follows again); unless
/// holding or passive, the owner's flagged target becomes the only enemy and the target, and a pet that listens
/// attacks it.
fn set_owner_target(n: &mut Npc, plan: &Plan) -> Option<Target> {
    let b = n.bot.as_deref_mut()?;
    b.process.combat_round_alert = false;
    if b.orders.pulling || b.orders.returning {
        b.process.events.push(AiEvent::Pet(PetAi::Follow));
    }
    b.orders.attack = false;
    b.orders.attacking = false;
    b.orders.pull = false;
    b.orders.pulling = false;
    b.orders.returning = false;
    let (hold, passive) = (b.orders.hold, b.stance == crate::bot::stance::PASSIVE);
    if !hold
        && !passive
        && let Some(t) = plan.owner_attack
    {
        n.combat.hate.clear();
        n.combat.hate.add(t.id, 1, 1);
        set_target(n, t.id);
        if let Some(b) = n.bot.as_deref_mut() {
            b.orders.attacking = true;
        }
        pet(n, PetAi::Attack(t.id));
        return Some(t);
    }
    None
}

/// `Bot::BotPullerProcess` (bot.cpp:3549): the pull order ends and the pet follows again; unless holding or passive,
/// the owner's target is announced, becomes the only enemy and the target, and this bot pulls (the pet stands by).
fn puller_process(n: &mut Npc, plan: &Plan) -> Option<Target> {
    let b = n.bot.as_deref_mut()?;
    b.orders.attack = false;
    b.orders.attacking = false;
    b.orders.pull = false;
    b.orders.pulling = false;
    b.orders.returning = false;
    b.process.events.push(AiEvent::Pet(PetAi::FollowClearGuard));
    let (hold, passive) = (b.orders.hold, b.stance == crate::bot::stance::PASSIVE);
    if hold || passive {
        return None;
    }
    let t = plan.owner_target?;
    b.process.events.push(AiEvent::Pulling(t.id));
    b.process.events.push(AiEvent::Interrupt);
    b.orders.pulling = true;
    n.combat.hate.clear();
    n.combat.hate.add(t.id, 1, 1);
    set_target(n, t.id);
    pet(n, PetAi::PullGuard);
    Some(t)
}

/// `Bot::PullingFlagChecks` (bot.cpp:3309): false when the checks ended the pull (no target: the fight is
/// off; a target that has someone on its hate list: the pull worked and the bot returns).
/// The pet follows again, or is held back from (or joins) the fight that the pull started, and the bot is no longer
/// aggressive.
fn pulling_flag_checks(n: &mut Npc, plan: &Plan) -> bool {
    let Some(t) = plan.target else {
        clear_fight(n);
        pet(n, PetAi::FollowClearGuard);
        return false;
    };
    if t.has_hate {
        if let Some(b) = n.bot.as_deref_mut() {
            b.orders.pulling = false;
            b.orders.returning = true;
        }
        pet(n, PetAi::PullHated(t.id));
        remove_aggressive(n);
        return false;
    }
    true
}

/// `Bot::ReturningFlagChecks` (bot.cpp:3261): true while the bot is still on its way back (the step runs it
/// home). Back (near the follow mob or the guard point, and the target within 75 or gone) clears the flags so the
/// other bots join in.
fn returning_flag_checks(n: &mut Npc, plan: &Plan) -> bool {
    let Some(b) = n.bot.as_deref() else {
        return false;
    };
    let (guarding, follow) = (
        b.orders.guard,
        b.base_settings.follow_distance_squared as f32,
    );
    let target_check = plan
        .target
        .is_none_or(|t| dist2(n.position, t.pos).sqrt() <= 75.0);
    let returned = if guarding {
        dist2(n.position, n.guard_point) <= follow
    } else {
        dist2(n.position, plan.follow_pos) <= follow
    };
    if target_check && returned {
        clear_fight(n);
        pet(n, PetAi::FollowClearGuard);
        pet(n, PetAi::BackOff);
        return false;
    }
    true
}

/// `Mob::IsFacingMob` (mob.cpp:7599): the heading angle to the mob within 80 of the heading; it wraps around 0
/// only for a heading below 40 with an angle above 472 (and the reverse), as the C++ does.
pub(crate) fn is_facing_mob(angle: f32, heading: f32) -> bool {
    let mut angle = angle;
    if angle > 472.0 && heading < 40.0 {
        angle = heading;
    }
    if angle < 40.0 && heading > 472.0 {
        angle = heading;
    }
    (angle - heading).abs() <= 80.0
}

/// `Mob::MobAngle(other, ourx, oury)` of the mob at `pos` (x, y, z, heading) towards the point.
fn mob_angle(pos: [f32; 4], ourx: f32, oury: f32) -> f32 {
    crate::ops_skills::mob_angle(pos, ourx, oury)
}

/// `CombatPositioningInput` (zone/bot.h) beyond the target.
#[derive(Clone, Copy)]
struct Positioning {
    tar_distance: f32,
    range: CombatRange,
    stop_melee_level: bool,
    has_los: bool,
    /// the bot stands in front of / behind the target (`InFrontMob(tar, x, y)`, `BehindMob(tar, x, y)`)
    front_mob: bool,
    behind_mob: bool,
}

/// `FindPositionInput`
#[derive(Clone, Copy)]
struct FindPosition {
    distance_min: f32,
    distance_max: f32,
    behind_only: bool,
    front_only: bool,
}

/// `Bot::RequiresLoSForPositioning` (bot.cpp:12249): a caster below the stop melee level, or a bot with
/// a spell type (other than a heal or the PBAE nuke) that is not on hold.
fn requires_los_for_positioning(n: &Npc) -> bool {
    let Some(b) = n.bot.as_deref() else {
        return false;
    };
    n.level < b.base_settings.stop_melee_level
        || b.spell_ai.type_settings.iter().any(|s| {
            !crate::bot::spells::types::is_heal(s.spell_type)
                && s.spell_type != crate::bot::spells::types::PBAE_NUKE
                && !s.hold
        })
}

/// `Bot::PlotBotPositionAroundTarget` (bot.cpp:12158): up to 50 random points around the target that are
/// on the ground, within the distance band, in front of or behind it as asked and in line of sight; the bot
/// then runs to the first (`RunToGoalWithJitter`).
fn plot_position(
    ctx: &mut Ctx,
    n: &mut Npc,
    t: &Target,
    f: FindPosition,
    jitter: (i32, i32),
    rng: &mut dyn ZoneRandom,
) -> bool {
    use eq_map::{BEST_Z_INVALID, Vec3};
    let needs_los = requires_los_for_positioning(n);
    for _ in 0..50 {
        let x = t.pos[0] + rng.real(-f64::from(f.distance_max), f64::from(f.distance_max)) as f32;
        let y = t.pos[1] + rng.real(-f64::from(f.distance_max), f64::from(f.distance_max)) as f32;
        let z = movement::get_fixed_z(ctx, n, Vec3::new(x, y, t.pos[2]), 5);
        if z == BEST_Z_INVALID {
            continue;
        }
        let d = ((t.pos[0] - x).powi(2) + (t.pos[1] - y).powi(2) + (t.pos[2] - z).powi(2)).sqrt();
        if d > f.distance_max || d < f.distance_min.max(f.distance_max * 0.75) {
            continue;
        }
        // (the C++: `if (front_only && !InFront) continue; else if (behind_only && !Behind) continue;`)
        let angle = mob_angle(t.pos, x, y);
        if (f.front_only && angle >= 56.0) || (f.behind_only && angle <= 90.0) {
            continue;
        }
        if needs_los
            && let Some(map) = ctx.map
            && !eq_map::map::check_los_fn(
                map,
                Vec3::new(x, y, z),
                n.size,
                Vec3::new(t.pos[0], t.pos[1], t.pos[2]),
                t.size,
            )
        {
            continue;
        }
        // RunToGoalWithJitter: RunTo, then SetCombatJitter
        run_to(ctx, n, x, y, z);
        if jitter.1 > 0
            && let Some(b) = n.bot.as_deref_mut()
        {
            b.process
                .jitter
                .start_change(rng.int(jitter.0, jitter.1) as u32, true);
        }
        return true;
    }
    false
}

/// `Bot::DoCombatPositioning` (bot.cpp:12071): true when the bot is out of place; then it looks for a place
/// (when it may: not moving, the jitter timer up, not casting unless a bard), else it stands where it is.
fn combat_positioning(
    ctx: &mut Ctx,
    n: &mut Npc,
    t: &Target,
    jitter: (i32, i32),
    i: Positioning,
    rng: &mut dyn ZoneRandom,
) -> bool {
    let Some(b) = n.bot.as_deref() else {
        return false;
    };
    let (ranged, behind_setting) = (b.base_settings.ranged, b.base_settings.behind_mob);
    let taunting = n.taunting;
    let is_too_close = i.tar_distance < i.range.melee_distance_min;
    let los_adjust = requires_los_for_positioning(n) && !i.has_los;
    let behind_mob_set = !i.stop_melee_level && !ranged && behind_setting;
    let bard = n.class_ == 8;
    let casting = n.mob.casting.is_casting();
    let jitter_ready = n
        .bot
        .as_deref_mut()
        .is_some_and(|b| b.process.jitter.check_reset(false));
    let allowed = !n.moving && jitter_ready && (!casting || bard);
    let is_melee = !i.stop_melee_level && !ranged;
    let mut f = FindPosition {
        distance_min: i.range.melee_distance_min,
        distance_max: i.range.melee_distance_max,
        behind_only: behind_mob_set,
        front_only: taunting,
    };
    let needed;
    if t.rooted && !taunting {
        // move non-taunting melee out of range of a rooted target
        needed = i.tar_distance <= i.range.melee_distance_max && t.reflects;
        if needed && allowed {
            f.distance_min = i.range.melee_distance_max + 1.0;
            f.distance_max = i.range.melee_distance_max * 1.25;
            plot_position(ctx, n, t, f, jitter, rng);
        }
    } else if t.feared {
        needed = los_adjust;
        if needed && allowed {
            f.distance_min = i.range.melee_distance_min;
            f.distance_max = i.range.melee_distance;
            f.behind_only = false;
            f.front_only = false;
            plot_position(ctx, n, t, f, jitter, rng);
        }
    } else if taunting || t.reflects {
        needed = (taunting && is_too_close) || los_adjust || (is_melee && !i.front_mob);
        if needed && allowed {
            f.distance_min = i.range.melee_distance_min;
            f.distance_max = i.range.melee_distance;
            f.behind_only = false;
            f.front_only = true;
            plot_position(ctx, n, t, f, jitter, rng);
        }
    } else if t.enraged && is_melee {
        // melee bots go behind an enraged target
        needed = !behind_mob_set || is_too_close || los_adjust;
        if needed && allowed {
            f.distance_min = i.range.melee_distance_min;
            f.distance_max = i.range.melee_distance;
            f.behind_only = true;
            f.front_only = false;
            plot_position(ctx, n, t, f, jitter, rng);
        }
    } else {
        needed = is_too_close || los_adjust || (behind_mob_set && !i.behind_mob);
        if needed && allowed {
            f.distance_min = i.range.melee_distance_min;
            f.distance_max = i.range.melee_distance;
            plot_position(ctx, n, t, f, jitter, rng);
        }
    }
    if !needed && n.moving {
        movement::stop_navigation(n);
    }
    needed
}

/// `Bot::CheckIfIncapacitated`, `HOLDING` and `CheckIfCasting` for the engaged half: the AI works on the owner's
/// orders and the target only for a bot in a group that is not paused, stunned, mezzed, dead, held or casting
/// (a bard casts on).
pub(crate) fn engaged_half_runs(n: &Npc, plan: &Plan) -> bool {
    let Some(b) = n.bot.as_deref() else {
        return false;
    };
    plan.in_group
        && !b.orders.pause_ai
        && !b.orders.hold
        && !plan.raid_groupless
        && !n.combat.stun.is_active()
        && !n.buffs.mezzed
        && n.appearance != 3
        // CheckIfIncapacitated: a feared, fleeing bot runs from its fear points and does nothing else
        && !(n.ai.currently_fleeing && n.buffs.feared)
        && !(n.mob.casting.is_casting() && n.class_ != 8)
}

/// `Bot::SetTarget(mob)` (bot.cpp:2093): a bot never targets itself, anything else is `NPC::SetTarget`.
pub(crate) fn set_target(n: &mut Npc, target: u16) {
    if target != n.id {
        n.combat.target = Some(target);
    }
}

/// The first half of `AI_Process` past the casting checks (bot.cpp:2204-2300), in the C++ order: `SetOwnerTarget`
/// or `BotPullerProcess`, `IsEngaged` (the hate list only), `PullingFlagChecks`, `ReturningFlagChecks`,
/// `GetBotTarget`, the attacking flag, `IsValidTarget` and the divine aura. It sets `plan.engaged`, `plan.fight`
/// (the checks passed: combat range comes next), `plan.returning_move` and the refreshed `plan.target`. The checks
/// end a fight by what they remove (the target from the hate list, not the whole list). Run by the server before
/// its casting pass and again by `step`; the second run finds nothing to change.
pub(crate) fn prepare(n: &mut Npc, plan: &mut Plan) {
    plan.engaged = false;
    plan.fight = false;
    plan.returning_move = false;
    plan.pre_done = false;
    plan.at_range = false;
    plan.busy = false;
    plan.pull_hold = false;
    let (attack, pull) = n
        .bot
        .as_deref()
        .map_or((false, false), |b| (b.orders.attack, b.orders.pull));
    if attack {
        if let Some(t) = set_owner_target(n, plan) {
            plan.target = Some(t);
        }
    } else if pull && let Some(t) = puller_process(n, plan) {
        plan.target = Some(t);
    }
    // the target the hate list does not know is not engaged (`IsEngaged`)
    plan.engaged = !n.combat.hate.is_empty();
    if !plan.engaged {
        return;
    }
    let (pulling, returning, passive, attacking, hold) = match n.bot.as_deref() {
        Some(b) => (
            b.orders.pulling,
            b.orders.returning,
            b.stance == crate::bot::stance::PASSIVE,
            b.orders.attacking,
            b.orders.hold || plan.raid_groupless,
        ),
        None => return,
    };
    if pulling && !pulling_flag_checks(n, plan) {
        plan.engaged = !n.combat.hate.is_empty();
        return;
    }
    if returning && returning_flag_checks(n, plan) {
        plan.returning_move = true;
        return;
    }
    // GetBotTarget: no target, or passive: the fight is off
    let Some(t) = plan
        .target
        .filter(|_| n.combat.target.is_some() && !passive)
    else {
        // GetBotTarget: the flags of a pull end and the pet follows again
        if pulling || returning {
            pet(n, PetAi::FollowClearGuard);
        }
        clear_fight(n);
        // `BotMeditate(IsSitting())`, for the server's pass
        if let Some(b) = n.bot.as_deref_mut() {
            b.process.events.push(AiEvent::Meditate);
        }
        plan.target = None;
        plan.engaged = false;
        return;
    };
    // ATTACKING FLAG (HATE VALIDATION)
    let attacking = attacking && !t.aggro_on_bot;
    if let Some(b) = n.bot.as_deref_mut() {
        b.orders.attacking = attacking;
    }
    let tar_distance2 = {
        let (dx, dy) = (n.position[0] - t.pos[0], n.position[1] - t.pos[1]);
        dx * dx + dy * dy
    };
    // IsValidTarget
    let lo_distance = dist2(n.position, plan.owner_pos);
    if hold
        || !t.is_npc
        || (t.mezzed && !t.attack_flagged)
        || t.owned_by_player /* !Charmed(): a bot is never charmed */
        || lo_distance > plan.leash
        || tar_distance2 > plan.leash
        || (!attacking && !t.has_los)
        || !t.attack_allowed
    {
        // RemoveFromHateList(tar), SetTarget(nullptr), the flags go; a puller's too (and the pet follows again)
        pet(n, PetAi::Drop(t.id));
        if pulling || returning {
            pet(n, PetAi::FollowClearGuard);
        }
        n.combat.hate.remove(t.id);
        n.combat.target = None;
        if let Some(b) = n.bot.as_deref_mut() {
            b.process.combat_round_alert = false;
            b.orders.attack = false;
            b.orders.attacking = false;
            b.orders.pulling = false;
            b.orders.returning = false;
        }
        plan.target = None;
        plan.engaged = !n.combat.hate.is_empty();
        if n.moving {
            movement::stop_navigation(n);
        }
        return;
    }
    // "This causes conflicts with default pet handler": a pet that listens takes the target, but not in a pull
    if !pulling && !returning {
        pet(n, PetAi::Target(t.id));
    }
    // DivineAura: a bot under it does not fight
    if n.buffs.divine_aura {
        return;
    }
    add_aggressive(n);
    plan.fight = true;
}

/// The combat half of `AI_Process` up to the casting (bot.cpp:2380-2430) for a bot that `prepare` left on the fight:
/// combat range, the other bots' pull, the puller's waiting, `DoCombatPositioning` and turning to the target. It
/// sets `plan.at_range`, `plan.busy` (the bot must not cast, shoot or swing this pass) and `plan.pull_hold`. The
/// server runs it before the casting pass, as the C++ orders them; `engaged_step` runs it if it was not.
pub(crate) fn pre_cast(ctx: &mut Ctx, n: &mut Npc, plan: &mut Plan, rng: &mut dyn ZoneRandom) {
    plan.pre_done = true;
    let (ranged, stop_melee, max_melee, distance_ranged) = match n.bot.as_deref() {
        Some(b) => (
            b.base_settings.ranged,
            n.level >= b.base_settings.stop_melee_level,
            b.base_settings.max_melee_range,
            b.base_settings.distance_ranged as f32,
        ),
        None => return,
    };
    let Some(t) = plan.target else {
        return;
    };
    let has_los = t.has_los;
    let tar_distance = {
        let (dx, dy) = (n.position[0] - t.pos[0], n.position[1] - t.pos[1]);
        (dx * dx + dy * dy).sqrt()
    };
    let range = evaluate_combat_range(
        n.size,
        n.race,
        t.size,
        t.race,
        RangeInput {
            taunting: n.taunting,
            ranged,
            ranged_value: plan.ranged_value,
            distance_ranged,
            stop_melee_level: stop_melee,
            max_melee_range: max_melee,
            target_distance: tar_distance,
            hitbox_mod: plan.hitbox_mod,
            min_ranged_dist: plan.min_ranged_dist,
        },
    );
    plan.at_range = range.at_combat_range;
    let (pulling, returning) = n
        .bot
        .as_deref()
        .map_or((false, false), |b| (b.orders.pulling, b.orders.returning));
    // another of the owner's bots pulls: this one neither fights nor pursues (bot.cpp:2397)
    if plan.owner_pulling && !pulling && !returning {
        plan.busy = true;
        plan.at_range = false;
        return;
    }
    // PULLING FLAG (ACTIONABLE RANGE): at range and in sight the bot waits for its shot (the ranged pull is the
    // cast pass's); else it goes to the target. Not yet: the spell pulls (`Bots:UseSpellPulling`).
    // bot.cpp:2323: a puller is also at range once the target is in reach of `Bots:PullSpellID`
    let pull_range =
        range.at_combat_range || plan.pull_spell_range.is_some_and(|r| tar_distance <= r);
    if pulling {
        if pull_range && has_los {
            plan.pull_hold = true;
            if n.moving {
                movement::stop_navigation(n);
            }
        }
        return;
    }
    if !range.at_combat_range {
        // TryPursueTarget: a feared target and the movement timer not due: the bot turns to it for its casts
        if t.feared
            && !n.mob.casting.is_casting()
            && !n.ai_movement_timer.check_reset(false)
            && n.ai_think_timer.check_reset(false)
        {
            let h = eq_map::position::calculate_heading_angle_between_positions(
                n.position[0],
                n.position[1],
                t.pos[0],
                t.pos[1],
            );
            if !is_facing_mob(h, n.position[3]) {
                movement::rotate_to(n, h, Mode::Running);
            }
        }
        return;
    }
    // DoCombatPositioning; a bot that is moving to a new place waits for it
    // InFrontMob(tar, x, y) / BehindMob(tar, x, y): the angle at the target between its facing and the bot
    let angle = mob_angle(t.pos, n.position[0], n.position[1]);
    let input = Positioning {
        tar_distance,
        range,
        stop_melee_level: stop_melee,
        has_los,
        front_mob: angle < 56.0,
        behind_mob: angle > 90.0,
    };
    if combat_positioning(ctx, n, &t, plan.jitter, input, rng) && n.moving {
        plan.busy = true;
        return;
    }
    // not sitting and not facing the target: face it
    if n.appearance != 1 {
        let h = eq_map::position::calculate_heading_angle_between_positions(
            n.position[0],
            n.position[1],
            t.pos[0],
            t.pos[1],
        );
        if !is_facing_mob(h, n.position[3]) {
            // FaceTarget: an engaged mob turns running
            movement::rotate_to(n, h, Mode::Running);
            plan.busy = true;
        }
    }
}

/// What is left of the combat half after `pre_cast` and the casting pass (bot.cpp:2430-2485): the swings are
/// allowed where the bot stands ready (not ranged, below its stop melee level), else `TryPursueTarget`.
/// True: the bot is dealt with.
fn engaged_step(ctx: &mut Ctx, n: &mut Npc, mut plan: Plan, rng: &mut dyn ZoneRandom) -> bool {
    if !plan.pre_done {
        pre_cast(ctx, n, &mut plan, rng);
    }
    let Some(t) = plan.target else {
        return true;
    };
    let (pulling, returning, ranged, stop_melee) = match n.bot.as_deref() {
        Some(b) => (
            b.orders.pulling,
            b.orders.returning,
            b.base_settings.ranged,
            n.level >= b.base_settings.stop_melee_level,
        ),
        None => return false,
    };
    if (plan.owner_pulling && !pulling && !returning) || plan.pull_hold {
        return true;
    }
    // "End not in combat range": while the owner's bots pull, the pet of one that fights stands down
    if plan.owner_pulling {
        pet(n, PetAi::StandDown);
    }
    if plan.at_range && !pulling {
        // the casting pass (before the movement) found nothing to cast and a ranged bot shot there; the others swing
        if !plan.busy
            && !ranged
            && !stop_melee
            && let Some(b) = n.bot.as_deref_mut()
        {
            b.process.melee_ok = true;
        }
        return true;
    }
    let tar_distance2 = {
        let (dx, dy) = (n.position[0] - t.pos[0], n.position[1] - t.pos[1]);
        dx * dx + dy * dy
    };
    // TryPursueTarget: past the leash the bot gives up, else it runs to the target
    if !n.ai_movement_timer.check() {
        return true;
    }
    if n.buffs.rooted {
        return true;
    }
    if tar_distance2 + (n.position[2] - t.pos[2]).powi(2) <= plan.leash {
        run_to(ctx, n, t.pos[0], t.pos[1], t.pos[2]);
    } else {
        n.combat.hate.clear();
        n.combat.target = None;
        pet(n, PetAi::BackOff);
    }
    true
}

/// The end of a fight: the hate list, the target and the orders go (`WipeHateList`, `SetTarget(nullptr)`,
/// `SetAttackFlag(false)`, `SetAttackingFlag(false)`, ...).
fn clear_fight(n: &mut Npc) {
    n.combat.hate.clear();
    n.combat.target = None;
    if let Some(b) = n.bot.as_deref_mut() {
        b.orders.attack = false;
        b.orders.attacking = false;
        b.orders.pulling = false;
        b.orders.returning = false;
    }
}

/// `Bot::BotProcessBlind` (bot.cpp:3466): on the combat jitter timer and `Bots:BlindMoveChance` percent, the blinded bot
/// runs at its target (else its owner) and the jitter timer restarts. True: it moved.
fn blind_move(ctx: &mut Ctx, n: &mut Npc, plan: &Plan, rng: &mut dyn ZoneRandom) -> bool {
    let ready = n
        .bot
        .as_deref_mut()
        .is_some_and(|b| b.process.jitter.check());
    if !(ready && rng.int(1, 100) <= ctx.rules.i("Bots:BlindMoveChance")) {
        return false;
    }
    let goal = plan.target.map_or(plan.owner_pos, |t| t.pos);
    run_to(ctx, n, goal[0], goal[1], goal[2]);
    if plan.jitter.1 > 0
        && let Some(b) = n.bot.as_deref_mut()
    {
        b.process
            .jitter
            .start_change(rng.int(plan.jitter.0, plan.jitter.1) as u32, true);
    }
    true
}

/// One pass of the bot's AI for the part ported so far. True when the bot has been dealt with (the NPC
/// code must not move it); false for an engaged bot, which the NPC code still moves.
pub fn step(ctx: &mut Ctx, n: &mut Npc, plan: Plan, rng: &mut dyn ZoneRandom) -> bool {
    let mut plan = plan;
    if let Some(b) = n.bot.as_deref_mut() {
        b.process.melee_ok = false;
    }
    // IsAIProcessValid: no group, no AI
    if !plan.in_group {
        return true;
    }
    let (pause, hold) = match n.bot.as_deref() {
        Some(b) => (b.orders.pause_ai, b.orders.hold || plan.raid_groupless),
        None => return false,
    };
    // CheckIfIncapacitated: a paused, stunned, mezzed or dead bot (it stops casting: the server's pass); a rooted
    // bot stops moving
    if pause || n.combat.stun.active() || n.buffs.mezzed || n.appearance == 3 {
        return true;
    }
    if n.buffs.rooted && n.moving {
        movement::stop_navigation(n);
        return true;
    }
    // CheckIfIncapacitated's fleeing: a bot with a Fear effect runs to its fear points (`Combat:EnableFearPathing`), a
    // blinded one (fleeing with no Fear effect) stumbles about (`Bot::BotProcessBlind`)
    if n.ai.currently_fleeing {
        if n.buffs.feared {
            if ctx.rules.b("Combat:EnableFearPathing") && n.ai_movement_timer.check() {
                let here = [n.position[0], n.position[1], n.position[2]];
                if crate::ai::dist_no_z(here, n.ai.fear_target) <= 5.0 {
                    movement::stop_navigation(n);
                    crate::ai::calculate_new_fearpoint(ctx, n, rng, plan.area, None);
                }
                let t = n.ai.fear_target;
                run_to(ctx, n, t[0], t[1], t[2]);
            }
            return true;
        }
        if blind_move(ctx, n, &plan, rng) {
            return true;
        }
    }
    // HOLDING: only the non-combat movement checks
    if hold {
        non_combat_movement(ctx, n, plan.follow_pos, false);
        return true;
    }
    prepare(n, &mut plan);
    if plan.returning_move {
        // ReturningFlagChecks: the bot is not home yet and runs there
        if !n.moving {
            let guarding = n.bot.as_deref().is_some_and(|b| b.orders.guard);
            let goal = if guarding {
                n.guard_point
            } else {
                plan.follow_pos
            };
            run_to(ctx, n, goal[0], goal[1], goal[2]);
        }
        return true;
    }
    if plan.fight {
        return engaged_step(ctx, n, plan, rng);
    }
    if plan.engaged {
        return true;
    }
    // DoOutOfCombatChecks: the flags of a pull end (and the pet follows again) when it was this bot's or nobody's, the
    // target goes, and a pet that is held back forgets the fight
    if n.bot
        .as_deref()
        .is_some_and(|b| b.orders.pulling || b.orders.returning)
        || !plan.owner_pulling
    {
        pet(n, PetAi::FollowClearGuard);
    }
    pet(n, PetAi::BackOff);
    remove_aggressive(n);
    n.combat.target = None;
    if let Some(b) = n.bot.as_deref_mut() {
        b.process.combat_round_alert = false;
        b.orders.attack = false;
        b.orders.attacking = false;
        b.orders.pull = false;
        b.orders.pulling = false;
        b.orders.returning = false;
    }
    non_combat_movement(ctx, n, plan.follow_pos, false);
    true
}

impl crate::Server {
    /// The casting half of `Bot::AI_Process`, run before the movement loop because it needs the whole server:
    /// `CheckIfCasting`, the engaged cast check at combat range (`AI_EngagedCastCheck`, after the bot faces
    /// its target) and `TryIdleChecks` (`AI_IdleCastCheck` within the follow distance). The bots it returns are
    /// done for this pass (the C++ returns after a cast or while casting): the loop leaves them alone.
    /// Not yet: the heal rotation hooks, `AI_PursueCastCheck`, bard casts on the move and `BotMeditate`.
    #[cfg(test)]
    pub(crate) fn bot_ai_cast_pass(
        &mut self,
        plans: &std::collections::HashMap<u16, Plan>,
    ) -> std::collections::HashSet<u16> {
        self.bot_ai_cast_pass_shots(plans, &mut Vec::new())
    }

    /// `Bots:UseSpellPulling` with a valid `Bots:PullSpellID`: that spell's range.
    fn bot_pull_spell_range(&self) -> Option<f32> {
        if !self.rules.b("Bots:UseSpellPulling") {
            return None;
        }
        let id = u16::try_from(self.rules.i("Bots:PullSpellID")).ok()?;
        self.spells.get(id).map(|s| s.range)
    }

    /// `StopMoving(heading to the target)` of a puller: it stands where it is.
    fn bot_stop_for_pull(&mut self, bot: u16) {
        if let Some(n) = self.entity.npcs.get_mut(&bot)
            && n.moving
        {
            movement::stop_navigation(n);
        }
    }

    /// `SetPullingSpell(flag)`
    fn bot_set_pulling_spell(&mut self, bot: u16, flag: bool) {
        if let Some(b) = self
            .entity
            .npcs
            .get_mut(&bot)
            .and_then(|n| n.bot.as_deref_mut())
        {
            b.spell_ai.pulling_spell = flag;
        }
    }

    /// `bot_ai_cast_pass`, also giving the (bot, target) pairs of ranged bots at combat range that did not cast:
    /// `BotRangedAttack` (an async shot) runs for them after the pass.
    pub(crate) fn bot_ai_cast_pass_shots(
        &mut self,
        plans: &std::collections::HashMap<u16, Plan>,
        shots: &mut Vec<(u16, u16)>,
    ) -> std::collections::HashSet<u16> {
        let mut done = std::collections::HashSet::new();
        let allow_ranged_pull = self.rules.b("Bots:AllowRangedPulling");
        let allow_spell_pull = self.rules.b("Bots:AllowAISpellPulling");
        // what the AI step asked of the server (the say of a pull, its interrupt)
        let ids: Vec<u16> = plans.keys().copied().collect();
        for id in ids {
            let events = self
                .entity
                .npcs
                .get_mut(&id)
                .and_then(|n| n.bot.as_deref_mut())
                .map(|b| std::mem::take(&mut b.process.events))
                .unwrap_or_default();
            for e in events {
                match e {
                    crate::bot::process::AiEvent::Pulling(t) => {
                        let text = format!("Pulling {}.", self.bot_clean_name(t));
                        self.bot_raid_group_say(id, &text);
                    }
                    crate::bot::process::AiEvent::Interrupt => self.interrupt_active_spell(id),
                    crate::bot::process::AiEvent::Meditate => self.bot_meditate(id),
                    crate::bot::process::AiEvent::StoodUp => {
                        self.npc_appearance_packet(id, 0, false)
                    }
                    crate::bot::process::AiEvent::Aggressive(on) => {
                        let op = if on {
                            eq_rof2::ops::OP_PlayerStateAdd
                        } else {
                            eq_rof2::ops::OP_PlayerStateRemove
                        };
                        let mut b = u32::from(id).to_le_bytes().to_vec();
                        b.extend(AGGRESSIVE_STATE.to_le_bytes());
                        self.entity.queue_clients(None, false, op, &b);
                    }
                    crate::bot::process::AiEvent::Pet(o) => self.bot_pet_order(id, o),
                }
            }
        }
        // The heal rotation's share of `CheckIfIncapacitated`, `CheckIfCasting` and `HealRotationChecks`
        // (bot.cpp:3350-3425), before the rest of the checks: the bots that cast for their rotation are done, and
        // `was_casting` is what `CheckIfCasting` saw (a cast the rotation starts here is not one it saw).
        let mut was_casting = std::collections::HashMap::new();
        for (&id, plan) in plans {
            let Some(n) = self.entity.npcs.get_mut(&id) else {
                continue;
            };
            let stunned = n.combat.stun.active();
            if n.bot.is_none() || !plan.in_group {
                continue;
            }
            self.bot_set_berserk_state(id);
            let Some(n) = self.entity.npcs.get_mut(&id) else {
                continue;
            };
            let Some(b) = n.bot.as_deref() else {
                continue;
            };
            if b.orders.pause_ai || stunned || n.buffs.mezzed || n.appearance == 3 {
                self.bot_heal_rotation_incapacitated(id);
                continue;
            }
            if b.orders.hold || plan.raid_groupless {
                continue;
            }
            let class = n.class_;
            let mut casting = n.mob.casting.is_casting();
            if casting {
                match self.bot_heal_rotation_check_if_casting(id) {
                    crate::bot::heal_rotation::HrCasting::CastingForRotation => {
                        done.insert(id);
                        continue;
                    }
                    crate::bot::heal_rotation::HrCasting::Interrupted => casting = false,
                    crate::bot::heal_rotation::HrCasting::Other => {}
                }
            } else {
                self.bot_heal_rotation_not_casting(id);
            }
            was_casting.insert(id, casting);
            // CheckIfCasting returns true for a casting bot that is not a bard: no rotation checks then
            if !casting || class == 8 {
                self.bot_heal_rotation_checks(id);
            }
        }
        for (&id, plan) in plans {
            if done.contains(&id) {
                continue;
            }
            let Some(n) = self.entity.npcs.get_mut(&id) else {
                continue;
            };
            let stunned = n.combat.stun.active();
            // `AI_movement_timer->Check()` is the movement half's to consume; the casts below run when it is not due
            let move_ready = n.ai_movement_timer.check_reset(false);
            let n = &*n;
            let Some(b) = n.bot.as_deref() else {
                continue;
            };
            // CheckIfIncapacitated: a paused, stunned, mezzed or dead bot stops casting
            if plan.in_group
                && (b.orders.pause_ai || stunned || n.buffs.mezzed || n.appearance == 3)
            {
                if n.mob.casting.is_casting() {
                    self.interrupt_active_spell(id);
                }
                continue;
            }
            // IsAIProcessValid, HOLDING: no casting checks; a feared, fleeing bot only runs
            if !plan.in_group
                || b.orders.hold
                || plan.raid_groupless
                || (n.ai.currently_fleeing && n.buffs.feared)
            {
                continue;
            }
            let engaged = plan.engaged;
            let (pulling, returning) = (b.orders.pulling, b.orders.returning);
            // the engaged casting of a bot that pulls (ranged or spell pulls) or stands aside for a puller
            let other_pulling = plan.owner_pulling && !pulling && !returning;
            let guarding = b.orders.guard;
            let follow = b.base_settings.follow_distance_squared as f32;
            let goal = if guarding {
                n.guard_point
            } else {
                plan.follow_pos
            };
            let moving_needed = dist2(n.position, goal) > follow;
            // what `CheckIfCasting` saw before the heal rotation's own cast
            let casting = was_casting
                .get(&id)
                .copied()
                .unwrap_or_else(|| n.mob.casting.is_casting());
            let ranged = b.base_settings.ranged;
            let taunting = n.taunting;
            let bard = n.class_ == 8;
            let (moving, passive_stance) = (n.moving, b.stance == crate::bot::stance::PASSIVE);
            // a sitting bot that has to move stands first
            if moving_needed && !engaged && n.appearance == 1 {
                self.bot_set_sitting(id, false);
                continue;
            }
            // CheckIfCasting
            if casting && !bard {
                if !engaged && moving_needed {
                    self.interrupt_active_spell(id);
                }
                done.insert(id);
                continue;
            }
            // IsBotNonSpellFighter: warrior, monk, rogue, berserker (a bard is not one)
            let non_spell_fighter = matches!(n.class_, 1 | 7 | 9 | 16);
            let casts = !non_spell_fighter && b.spell_ai.has_spells();
            if !casts && !engaged {
                // TryMeditate: a bot that does not cast sits and stands by the same rule
                let idle = !moving_needed && !n.moving;
                if idle {
                    self.bot_try_meditate(id);
                }
                continue;
            }
            if engaged {
                // a bot that is on its way back from a pull, or whose target failed the checks, does not cast
                if !plan.fight || plan.returning_move {
                    continue;
                }
                let Some(t) = plan.target else {
                    continue;
                };
                if pulling {
                    // bot.cpp:2327: a ranged bot pulls with its shot (`Bots:AllowRangedPulling`); the AI spell pull
                    // is the cast check (`Bots:AllowAISpellPulling`)
                    if plan.pull_hold {
                        if ranged && allow_ranged_pull {
                            shots.push((id, t.id));
                            done.insert(id);
                        } else {
                            // bot.cpp:2352: StopMoving, SetPullingSpell(true), AI_EngagedCastCheck, SetPullingSpell(false)
                            let mut cast = false;
                            if casts && allow_spell_pull {
                                self.bot_stop_for_pull(id);
                                self.bot_set_pulling_spell(id, true);
                                cast = self.bot_ai_engaged_cast_check(id);
                                self.bot_set_pulling_spell(id, false);
                            }
                            if cast {
                                done.insert(id);
                            } else if let Some(r) = plan.pull_spell_range {
                                // `Bots:UseSpellPulling`: CastSpell(pull_spell_id, target) in range, whose slot is the
                                // item slot, the default of `CastSpell`
                                let dist = self.entity.npcs.get(&id).map_or(f32::MAX, |n| {
                                    let (dx, dy) =
                                        (n.position[0] - t.pos[0], n.position[1] - t.pos[1]);
                                    (dx * dx + dy * dy).sqrt()
                                });
                                if dist <= r {
                                    let spell = self.rules.i("Bots:PullSpellID") as u16;
                                    self.bot_stop_for_pull(id);
                                    self.bot_set_pulling_spell(id, true);
                                    self.bot_cast_spell(
                                        id,
                                        spell,
                                        t.id,
                                        crate::bot::spells::cast::ITEM_SLOT,
                                        -1,
                                        -1,
                                    );
                                    self.bot_set_pulling_spell(id, false);
                                }
                                done.insert(id);
                            }
                        }
                    }
                    continue;
                }
                // TryEvade (bot.cpp:2385): the target looks at the bot, which is not taunting
                let fleeing = self
                    .entity
                    .npcs
                    .get(&t.id)
                    .is_some_and(|x| x.ai.currently_fleeing);
                if t.reflects && !taunting && !fleeing && !t.feared && self.bot_try_evade(id, t.id)
                {
                    done.insert(id);
                    continue;
                }
                // TryPursueTarget (bot.cpp:2822): out of combat range with a feared target and the movement timer
                // not due, a bot that can cast gets a pursue cast check on the think timer's beat
                if !plan.at_range
                    && !other_pulling
                    && !move_ready
                    && t.feared
                    && !casting
                    && self
                        .entity
                        .npcs
                        .get_mut(&id)
                        .is_some_and(|n| n.ai_think_timer.check())
                {
                    if casts {
                        self.bot_ai_pursue_cast_check(id);
                    }
                    done.insert(id);
                    continue;
                }
                // another bot's pull: this one neither casts nor shoots; a bot that must position or turn first waits
                if other_pulling || plan.busy {
                    continue;
                }
                if plan.at_range {
                    if casts && self.bot_ai_engaged_cast_check(id) {
                        done.insert(id);
                    } else if ranged && !self.bot_target_ranged_immune(t.id) {
                        shots.push((id, t.id));
                    }
                }
                continue;
            }
            // TryIdleChecks: standing within the follow distance, the think timer, no cast running
            let within = if guarding {
                dist2(n.position, n.guard_point) <= follow
            } else {
                dist2(n.position, plan.follow_pos) <= follow
            };
            if within && !n.moving && !casting {
                let think = self
                    .entity
                    .npcs
                    .get_mut(&id)
                    .is_some_and(|n| n.ai_think_timer.check());
                if think {
                    // `if (!AI_IdleCastCheck() && !IsCasting()) BotMeditate(IsSitting())`
                    let cast = self.bot_ai_idle_cast_check(id);
                    let now_casting = self
                        .entity
                        .npcs
                        .get(&id)
                        .is_some_and(|n| n.mob.casting.is_casting());
                    if !cast && !now_casting {
                        self.bot_meditate(id);
                    }
                    done.insert(id);
                }
            }
            // TryBardMovementCasts (bot.cpp:2491, after the movement checks that the due movement timer ran): a moving
            // bard gets an idle cast check on the think timer's beat
            if bard && moving && !move_ready && !casting && !passive_stance && !done.contains(&id) {
                let think = self
                    .entity
                    .npcs
                    .get_mut(&id)
                    .is_some_and(|n| n.ai_think_timer.check());
                if self.bot_try_bard_movement_casts(id, || think) {
                    done.insert(id);
                }
            }
            // TryMeditate (bot.cpp:2788): what is left once the idle checks did not take the pass, for a bot that stands
            // still and is not casting (a caster whose think timer was not due, a bard that is not moving)
            if !done.contains(&id) && !moving && !casting && !moving_needed {
                self.bot_try_meditate(id);
            }
        }
        done
    }

    /// `Bot::TryMeditate` (bot.cpp:2788) for a bot that stands still and is not casting: `BotMeditate(IsSitting())`, then the
    /// bot is aggressive again (`SendAddPlayerState`: it was made not aggressive by `DoOutOfCombatChecks` this same pass).
    fn bot_try_meditate(&mut self, id: u16) {
        self.bot_meditate(id);
        let Some(n) = self.entity.npcs.get_mut(&id) else {
            return;
        };
        if n.player_state & AGGRESSIVE_STATE == 0 {
            n.player_state |= AGGRESSIVE_STATE;
            let mut b = u32::from(id).to_le_bytes().to_vec();
            b.extend(AGGRESSIVE_STATE.to_le_bytes());
            self.entity
                .queue_clients(None, false, eq_rof2::ops::OP_PlayerStateAdd, &b);
        }
    }

    /// `Bot::SetBerserkState` (bot.cpp:3477): a warrior or berserker goes berserk below `Combat:BerserkerFrenzyStart`
    /// percent of its hit points and stops above `Combat:BerserkerFrenzyEnd`, and says so to everyone within 200.
    pub(crate) fn bot_set_berserk_state(&mut self, id: u16) {
        const BERSERK_START: u32 = 1027;
        const BERSERK_END: u32 = 1030;
        let Some(n) = self.entity.npcs.get(&id) else {
            return;
        };
        if !matches!(n.class_, 1 | 16) {
            return;
        }
        let (mut berserk, name) = (n.combat.berserk, n.name.clone());
        let ratio = self.fighter_hp_ratio(id);
        // two ifs in a row, as upstream: a start above the end makes the bot go berserk and stop in the same call
        let start = !berserk && ratio < self.rules.i("Combat:BerserkerFrenzyStart") as f32;
        berserk |= start;
        let stop = berserk && ratio > self.rules.i("Combat:BerserkerFrenzyEnd") as f32;
        for (happened, string_id) in [(start, BERSERK_START), (stop, BERSERK_END)] {
            if happened && let Some(body) = self.combat_body(id) {
                self.message_close_string(body, 200.0, 0, string_id, &[&name]);
            }
        }
        if let Some(n) = self.entity.npcs.get_mut(&id) {
            n.combat.berserk = berserk && !stop;
        }
    }

    /// `Sit()` or `Stand()` of a bot: the appearance and the packet to the clients.
    pub(crate) fn bot_set_sitting(&mut self, id: u16, sit: bool) {
        let a = u8::from(sit);
        if let Some(n) = self.entity.npcs.get_mut(&id)
            && n.appearance != a
        {
            n.appearance = a;
            self.npc_appearance_packet(id, a, false);
        }
    }

    /// `Bot::BotMeditate(IsSitting())` (bot.cpp:1828): sit to recover mana and health out of combat (or in it
    /// with the `MedInCombat` setting below the sit percents), stand when there is no need.
    pub(crate) fn bot_meditate(&mut self, id: u16) {
        let Some(n) = self.entity.npcs.get(&id) else {
            return;
        };
        let Some(b) = n.bot.as_deref() else {
            return;
        };
        let pct = |cur: i64, max: i64| {
            if max <= 0 {
                100
            } else {
                (cur * 100 / max) as i32
            }
        };
        let (mana, hp) = (pct(n.mana, n.max_mana), pct(n.current_hp, n.max_hp));
        // IsEngaged: the hate list
        let engaged = !n.combat.hate.is_empty();
        let s = &b.base_settings;
        let needs = (!engaged && (mana < 100 || hp < 100))
            || (s.med_in_combat
                // HasTargetReflection(): the target's target is the bot
                && !n
                    .combat
                    .target
                    .and_then(|t| self.entity.npcs.get(&t))
                    .is_some_and(|t| t.combat.target == Some(id))
                && (mana < i32::from(s.sit_mana_pct)
                    || (hp < i32::from(s.sit_hp_pct) && n.level >= s.stop_melee_level)));
        let sitting = n.appearance == 1;
        if needs && !sitting {
            self.bot_set_sitting(id, true);
        } else if !needs && sitting {
            self.bot_set_sitting(id, false);
        }
    }

    /// What the bot `bot` reads of `tar` (`None` when it is not in the zone).
    fn bot_target_info(&mut self, bot: u16, tar: u16) -> Option<Target> {
        let attack_flagged = self.bot_has_attack_flag(bot, tar);
        let feared = self.is_feared(tar);
        let allowed = self.attack_allowed(bot, tar);
        let m = self.entity.mob_ref(tar)?;
        let (pos, size, race) = (m.position, m.size, m.race);
        let (mezzed, rooted) = (m.buffs.mezzed, m.is_rooted());
        let owned_by_player = {
            let o = self.ultimate_owner(tar);
            self.entity.clients.contains_key(&o)
                || self.entity.npcs.get(&o).is_some_and(|n| n.bot.is_some())
        };
        // `Bot::IsValidTarget`: SetHasLoS(DoLosChecks(tar))
        let has_los = self.do_los_checks(bot, tar);
        if let Some(b) = self
            .entity
            .npcs
            .get_mut(&bot)
            .and_then(|n| n.bot.as_deref_mut())
        {
            b.spell_ai.has_los = has_los;
        }
        let npc = self.entity.npcs.get(&tar);
        Some(Target {
            id: tar,
            pos,
            size,
            race,
            is_npc: npc.is_some_and(|n| n.bot.is_none()),
            mezzed,
            feared,
            rooted,
            attack_flagged,
            attack_allowed: allowed,
            owned_by_player,
            aggro_on_bot: npc.is_some_and(|n| n.combat.hate.contains(bot)),
            enraged: npc.is_some_and(|n| n.combat.enraged),
            reflects: npc.is_some_and(|n| n.combat.target == Some(bot)),
            has_hate: npc.is_some_and(|n| !n.combat.hate.is_empty()),
            has_los,
        })
    }

    /// The plan of every bot with an owner in the zone. `IsAIProcessValid`'s dead owner ends the AI: the bot
    /// loses its target and its owner. The follow mob is `GetFollowID()` when that mob is in the bot's group,
    /// else the owner (and the follow id becomes that mob).
    pub(crate) fn bot_ai_plans(&mut self) -> std::collections::HashMap<u16, Plan> {
        let ids: Vec<u16> = self
            .entity
            .npcs
            .iter()
            .filter(|(_, n)| n.bot.as_deref().is_some_and(|b| b.owner.is_some()) && !n.p_depop)
            .map(|(&i, _)| i)
            .collect();
        let mut plans = std::collections::HashMap::new();
        for &id in &ids {
            // the swings are the AI step's to allow, every pass
            if let Some(b) = self
                .entity
                .npcs
                .get_mut(&id)
                .and_then(|n| n.bot.as_deref_mut())
            {
                b.process.melee_ok = false;
            }
        }
        for id in ids {
            let Some(n) = self.entity.npcs.get(&id) else {
                continue;
            };
            let Some(owner) = n.bot.as_deref().and_then(|b| b.owner) else {
                continue;
            };
            let name = eq_db_repos::latin1_decode(&n.name);
            // IsAIProcessValid: `!bot_group && !raid` ends the AI; a raid member in none of its groups only follows
            let raid = self.raids.by_member(&name);
            let raid_groupless =
                raid.is_some_and(|r| r.group_of(&name) == crate::raids::RAID_GROUPLESS);
            let in_group = raid.is_some() || self.groups.get_group_by_client_name(&name).is_some();
            let Some(oc) = self.entity.clients.get(&owner) else {
                continue;
            };
            let owner_client_pos = oc.position;
            // IsAIProcessValid: the dead owner is looked at only for a bot of a group or a raid
            if in_group && oc.combat.dead {
                if let Some(n) = self.entity.npcs.get_mut(&id) {
                    n.combat.target = None;
                    if let Some(b) = n.bot.as_deref_mut() {
                        b.owner = None;
                    }
                }
                continue;
            }
            // Bot::SetLeashOwner and Bot::SetFollowMob (bot.cpp AI_Process): the leash is measured from the group
            // or raid group's leader (else the owner), the bot follows `GetFollowID()` while it is here
            let leash_owner = self.bot_set_leash_owner(id, owner);
            let follow_mob = self.bot_set_follow_mob(id, leash_owner);
            let owner_pos = self.mob_pos(leash_owner).unwrap_or(owner_client_pos);
            let follow_pos = self.mob_pos(follow_mob).unwrap_or(owner_pos);
            // the bot's target, and the owner's when the attack order stands
            let target_id = self.entity.npcs.get(&id).and_then(|n| n.combat.target);
            let attack_order = self
                .entity
                .npcs
                .get(&id)
                .and_then(|n| n.bot.as_deref())
                .is_some_and(|b| b.orders.attack);
            let owner_target = if attack_order {
                self.entity
                    .clients
                    .get(&owner)
                    .and_then(|c| c.combat.target)
            } else {
                None
            };
            let owner_attack = match owner_target {
                Some(t) if self.bot_has_attack_flag(id, t) => self.bot_target_info(id, t),
                _ => None,
            };
            let target = target_id.and_then(|t| self.bot_target_info(id, t));
            // the pull order puts the owner's target on the hate list; `bot_owner->GetBotPulling()` is held by the
            // owner's bots that pull or return
            let pull_order = self
                .entity
                .npcs
                .get(&id)
                .and_then(|n| n.bot.as_deref())
                .is_some_and(|b| b.orders.pull);
            let owner_target = if pull_order {
                self.entity
                    .clients
                    .get(&owner)
                    .and_then(|c| c.combat.target)
                    .and_then(|t| self.bot_target_info(id, t))
            } else {
                None
            };
            let owner_pulling = self.entity.npcs.values().any(|o| {
                o.bot.as_deref().is_some_and(|b| {
                    b.owner == Some(owner) && (b.orders.pulling || b.orders.returning)
                })
            });
            let mut plan = Plan {
                area: self.fear_area(),
                in_group,
                raid_groupless,
                follow_pos,
                owner_pos,
                owner_attack,
                target,
                owner_target,
                owner_pulling,
                ranged_value: self.bot_ranged_value(id),
                pull_spell_range: self.bot_pull_spell_range(),
                engaged: false,
                fight: false,
                returning_move: false,
                pre_done: false,
                at_range: false,
                busy: false,
                pull_hold: false,
                leash: self.rules.r("Bots:LeashDistance"),
                hitbox_mod: self.rules.r("Combat:HitBoxMod"),
                min_ranged_dist: self.rules.i("Combat:MinRangedAttackDist") as f32,
                jitter: (
                    self.rules.i("Bots:MinJitterTimer"),
                    self.rules.i("Bots:MaxJitterTimer"),
                ),
            };
            // the owner's orders, the hate list and the target checks come before any casting (bot.cpp:2204-2300)
            if let Some(n) = self.entity.npcs.get_mut(&id)
                && engaged_half_runs(n, &plan)
            {
                prepare(n, &mut plan);
                // DoOutOfCombatChecks: TryAutoDefend ends the bot's pass when it found an enemy to take
                if !plan.engaged && self.bot_try_auto_defend(id, plan.leash) {
                    plan.engaged = true;
                }
            }
            plans.insert(id, plan);
        }
        plans
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bot::spawn::bot_from_data;
    use crate::rules::Rules;
    use eq_db_repos::tables::bot_data::BotData;
    use eq_map::pathfinder::PathfinderNull;

    #[test]
    fn distances_are_squared_and_three_dimensional() {
        assert_eq!(dist2([0.0, 0.0, 0.0, 0.0], [3.0, 4.0, 12.0, 0.0]), 169.0);
    }

    fn plan(in_group: bool, follow: [f32; 4]) -> Plan {
        Plan {
            area: Default::default(),
            in_group,
            raid_groupless: false,
            follow_pos: follow,
            owner_pos: follow,
            owner_attack: None,
            target: None,
            owner_target: None,
            owner_pulling: false,
            ranged_value: 0.0,
            engaged: false,
            fight: false,
            returning_move: false,
            pre_done: false,
            at_range: false,
            busy: false,
            pull_hold: false,
            pull_spell_range: None,
            leash: 562_500.0,
            hitbox_mod: 1.0,
            min_ranged_dist: 25.0,
            jitter: (500, 2500),
        }
    }

    fn bot() -> Npc {
        let row = BotData {
            bot_id: 7,
            owner_id: 42,
            name: "Warbot".into(),
            race: 1,
            class_: 1,
            level: 20,
            hp: 100,
            ..Default::default()
        };
        let mut n = bot_from_data(&row, None);
        n.id = 5;
        n.bot
            .as_deref_mut()
            .unwrap()
            .base_settings
            .follow_distance_squared = 184 * 184;
        // GetDefaultBotBaseSetting: a melee class never stops meleeing
        n.bot.as_deref_mut().unwrap().base_settings.stop_melee_level = 255;
        n
    }

    fn run(n: &mut Npc, plan: Plan, now: u32) -> (bool, usize) {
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
        let mut rng = crate::random::StdRandom::default();
        let r = step(&mut ctx, n, plan, &mut rng);
        (r, n.mv.commands.len())
    }

    /// bot.cpp:3364 `IsAIProcessValid` (no group, no AI), :2504 `TryNonCombatMovementChecks` (run to the
    /// follow mob beyond the follow distance, stand within it), :2186 (hold: movement checks only) and
    /// bot.cpp:2218 (an engaged bot is left to the fight code).
    #[test]
    fn a_grouped_bot_follows_beyond_the_follow_distance_and_an_engaged_one_falls_through() {
        crate::timer::set_for_test(1000);
        let far = plan(true, [500.0, 0.0, 0.0, 0.0]);
        let near = plan(true, [50.0, 0.0, 0.0, 0.0]);
        let mut n = bot();
        // not in a group: nothing moves
        let (handled, cmds) = run(
            &mut n,
            Plan {
                in_group: false,
                ..far
            },
            1000,
        );
        assert!(handled && cmds == 0);
        // 500 away, follow distance 184: it runs
        crate::timer::set_for_test(2000);
        let (handled, cmds) = run(&mut n, far, 2000);
        assert!(handled);
        assert!(cmds > 0, "it starts to run");
        // within the distance and not moving: nothing to do
        let mut m = bot();
        crate::timer::set_for_test(3000);
        let (handled, cmds) = run(&mut m, near, 3000);
        assert!(handled && cmds == 0);
        // engaged with a target the plan does not know (gone): the fight ends (GetBotTarget)
        let mut e = bot();
        e.combat.target = Some(9);
        e.combat.hate.add(9, 1, 1);
        crate::timer::set_for_test(4000);
        assert!(run(&mut e, far, 4000).0);
        assert!(e.combat.target.is_none() && e.combat.hate.is_empty());
        // paused: handled, no movement
        let mut p = bot();
        p.bot.as_deref_mut().unwrap().orders.pause_ai = true;
        crate::timer::set_for_test(5000);
        let (handled, cmds) = run(&mut p, far, 5000);
        assert!(handled && cmds == 0);
    }

    fn target(x: f32) -> Target {
        Target {
            id: 9,
            pos: [x, 0.0, 0.0, 0.0],
            size: 6.0,
            race: 1,
            is_npc: true,
            mezzed: false,
            feared: false,
            rooted: false,
            attack_flagged: false,
            attack_allowed: true,
            owned_by_player: false,
            aggro_on_bot: false,
            enraged: false,
            reflects: false,
            has_hate: false,
            has_los: true,
        }
    }

    fn range_input(distance: f32) -> RangeInput {
        RangeInput {
            taunting: false,
            ranged: false,
            ranged_value: 0.0,
            distance_ranged: 0.0,
            stop_melee_level: false,
            max_melee_range: false,
            target_distance: distance,
            hitbox_mod: 1.0,
            min_ranged_dist: 25.0,
        }
    }

    /// bot.cpp:3060-3150: two size 6 mobs: size_mod = 6 * 6 * 4 = 144, max 12, regular melee 30% and 65%;
    /// taunting 25% and 45%; max melee range 80% and 95%; a caster (stop melee level) at the desired range.
    #[test]
    fn combat_range_follows_upstream() {
        let r = evaluate_combat_range(6.0, 1, 6.0, 1, range_input(7.0));
        assert_eq!((r.melee_distance_max, r.at_combat_range), (12.0, true));
        assert!((r.melee_distance - 7.8).abs() < 1e-4 && (r.melee_distance_min - 3.6).abs() < 1e-4);
        assert!(!evaluate_combat_range(6.0, 1, 6.0, 1, range_input(8.0)).at_combat_range);
        let mut i = range_input(5.0);
        i.taunting = true;
        let r = evaluate_combat_range(6.0, 1, 6.0, 1, i);
        assert!((r.melee_distance - 5.4).abs() < 1e-4 && (r.melee_distance_min - 3.0).abs() < 1e-4);
        let mut i = range_input(5.0);
        i.max_melee_range = true;
        assert!((evaluate_combat_range(6.0, 1, 6.0, 1, i).melee_distance - 11.4).abs() < 1e-4);
        let mut i = range_input(60.0);
        i.stop_melee_level = true;
        i.distance_ranged = 100.0;
        let r = evaluate_combat_range(6.0, 1, 6.0, 1, i);
        assert_eq!(
            (r.melee_distance, r.melee_distance_min, r.at_combat_range),
            (100.0, 75.0, true)
        );
        // a small mob is a size 8 for the range: 8 * 8 * 4 = 256, max 16
        assert_eq!(
            evaluate_combat_range(5.0, 1, 5.0, 1, range_input(0.0)).melee_distance_max,
            16.0
        );
    }

    /// bot.cpp:3518 SetOwnerTarget and 2218-2480: the attack order makes the owner's flagged target the only
    /// enemy; the bot runs to a target that is out of range, faces one that is in range, and gives the
    /// fight up when the target is out of the leash or not attackable.
    #[test]
    fn the_engaged_bot_pursues_faces_and_gives_up() {
        let mut n = bot();
        crate::timer::set_for_test(10_000);
        let mut p = plan(true, [0.0, 0.0, 0.0, 0.0]);
        p.owner_attack = Some(target(200.0));
        n.bot.as_deref_mut().unwrap().orders.attack = true;
        p.target = Some(target(200.0));
        let (handled, cmds) = run(&mut n, p, 10_000);
        assert!(handled);
        assert_eq!(n.combat.target, Some(9));
        assert!(
            n.bot.as_deref().unwrap().orders.attacking && !n.bot.as_deref().unwrap().orders.attack
        );
        assert!(cmds > 0, "it runs to the target 200 away");
        // in range, facing away: it turns
        let mut n = bot();
        n.combat.target = Some(9);
        n.combat.hate.add(9, 1, 1);
        n.position = [0.0, 0.0, 0.0, 0.0];
        let mut p = plan(true, [0.0, 0.0, 0.0, 0.0]);
        p.target = Some(target(5.0));
        crate::timer::set_for_test(20_000);
        let (handled, cmds) = run(&mut n, p, 20_000);
        assert!(handled && n.combat.target == Some(9));
        assert!(cmds > 0, "it rotates to face the target");
        // out of the leash: the fight ends
        let mut n = bot();
        n.combat.target = Some(9);
        n.combat.hate.add(9, 1, 1);
        let mut p = plan(true, [0.0, 0.0, 0.0, 0.0]);
        p.target = Some(target(2000.0));
        crate::timer::set_for_test(30_000);
        assert!(run(&mut n, p, 30_000).0);
        assert!(n.combat.target.is_none() && n.combat.hate.is_empty());
        // not attackable: the same
        let mut n = bot();
        n.combat.target = Some(9);
        n.combat.hate.add(9, 1, 1);
        let mut t = target(20.0);
        t.attack_allowed = false;
        let mut p = plan(true, [0.0, 0.0, 0.0, 0.0]);
        p.target = Some(t);
        crate::timer::set_for_test(40_000);
        assert!(run(&mut n, p, 40_000).0);
        assert!(n.combat.target.is_none());
        // passive: no fight either
        let mut n = bot();
        n.bot.as_deref_mut().unwrap().stance = crate::bot::stance::PASSIVE;
        n.combat.target = Some(9);
        n.combat.hate.add(9, 1, 1);
        let mut p = plan(true, [0.0, 0.0, 0.0, 0.0]);
        p.target = Some(target(20.0));
        crate::timer::set_for_test(50_000);
        assert!(run(&mut n, p, 50_000).0);
        assert!(n.combat.hate.is_empty());
    }

    /// bot.cpp:2154 and 2422, 2597: no casting checks for a bot with no group, on hold, or that is a non spell
    /// fighter (a warrior) or has no spells; nothing is cast and the loop keeps the bot.
    #[tokio::test]
    async fn the_cast_pass_leaves_bots_that_cannot_cast_alone() {
        let (mut s, _) = crate::itest::server(0, crate::itest::dead_db(), vec![]);
        crate::timer::set_for_test(1000);
        let warrior = s.add_bot(bot());
        let mut caster = bot();
        caster.class_ = 12;
        let caster = s.add_bot(caster);
        let mut held = bot();
        held.class_ = 12;
        held.bot.as_deref_mut().unwrap().orders.hold = true;
        let held = s.add_bot(held);
        let mut plans = std::collections::HashMap::new();
        for id in [warrior, caster, held] {
            plans.insert(id, plan(true, [0.0, 0.0, 0.0, 0.0]));
        }
        plans.insert(caster, plan(false, [0.0, 0.0, 0.0, 0.0]));
        assert!(s.bot_ai_cast_pass(&plans).is_empty());
        // in a group but with no spell list: still nothing
        plans.insert(caster, plan(true, [0.0, 0.0, 0.0, 0.0]));
        assert!(s.bot_ai_cast_pass(&plans).is_empty());
    }

    /// bot.cpp:1828 `BotMeditate`, :2605 `TryMeditate`: an idle bot that is hurt sits, one that is whole stands, and a
    /// sitting bot that has to follow stands first.
    #[tokio::test]
    async fn an_idle_bot_sits_to_recover_and_stands_to_follow() {
        let (mut s, _) = crate::itest::server(0, crate::itest::dead_db(), vec![]);
        crate::timer::set_for_test(1000);
        let mut b = bot();
        b.mob.max_hp = 100;
        b.mob.current_hp = 40;
        let id = s.add_bot(b);
        let mut plans = std::collections::HashMap::new();
        plans.insert(id, plan(true, [0.0, 0.0, 0.0, 0.0]));
        s.bot_ai_cast_pass(&plans);
        assert_eq!(s.entity.npcs[&id].appearance, 1, "hurt: it sits");
        s.entity.npcs.get_mut(&id).unwrap().mob.current_hp = 100;
        s.bot_ai_cast_pass(&plans);
        assert_eq!(s.entity.npcs[&id].appearance, 0, "whole: it stands");
        // sitting again, then the owner walks off: it stands to follow
        s.entity.npcs.get_mut(&id).unwrap().mob.current_hp = 40;
        s.bot_ai_cast_pass(&plans);
        assert_eq!(s.entity.npcs[&id].appearance, 1);
        plans.insert(id, plan(true, [900.0, 0.0, 0.0, 0.0]));
        s.bot_ai_cast_pass(&plans);
        assert_eq!(s.entity.npcs[&id].appearance, 0);
    }

    /// bot.cpp:12071 `DoCombatPositioning` and 12158 `PlotBotPositionAroundTarget`: a melee bot standing inside
    /// the minimum distance of its target looks for a place (in the band of the melee distances, in front when
    /// taunting or when the target faces it) and runs there; one that stands well stays still.
    #[test]
    fn a_bot_too_close_to_its_target_moves_to_a_better_place() {
        let mut t = target(1.0);
        t.size = 6.0;
        let engaged = |x: f32| {
            let mut n = bot();
            n.position = [0.0, 0.0, 0.0, 0.0];
            n.combat.target = Some(9);
            n.combat.hate.add(9, 1, 1);
            let mut p = plan(true, [0.0, 0.0, 0.0, 0.0]);
            let mut tt = t;
            tt.pos = [x, 0.0, 0.0, 0.0];
            p.target = Some(tt);
            (n, p)
        };
        crate::timer::set_for_test(5_000);
        // 1 unit away: inside the 3.6 minimum of a size 6 pair
        let (mut n, p) = engaged(1.0);
        let (handled, cmds) = run(&mut n, p, 5_000);
        assert!(handled);
        assert!(cmds > 0, "it runs to a place in the band");
        // 7 units away: between the minimum and the melee distance: nothing to adjust
        let (mut n, p) = engaged(7.0);
        crate::timer::set_for_test(9_000);
        let (handled, cmds) = run(&mut n, p, 9_000);
        assert!(handled);
        assert!(cmds <= 1, "at most the turn to face the target");
        assert!(!n.moving);
    }

    /// bot.cpp:3549 BotPullerProcess, 3309 PullingFlagChecks, 3261 ReturningFlagChecks: the pull order makes the
    /// owner's target the only enemy and this bot the puller; once the target has someone on its hate list the
    /// bot returns; back at the follow mob the flags go and the others may join.
    #[test]
    fn a_pull_goes_out_then_returns_and_ends() {
        let mut n = bot();
        crate::timer::set_for_test(30_000);
        let mut p = plan(true, [0.0, 0.0, 0.0, 0.0]);
        p.owner_target = Some(target(200.0));
        n.bot.as_deref_mut().unwrap().orders.pull = true;
        let (handled, cmds) = run(&mut n, p, 30_000);
        let b = n.bot.as_deref().unwrap();
        assert!(handled && b.orders.pulling && !b.orders.pull);
        assert_eq!(n.combat.target, Some(9));
        // the pet follows again (bot.cpp:3556), then the pull is told, then the pet stands by (bot.cpp:3581)
        assert_eq!(
            b.process.events,
            vec![
                AiEvent::Pet(PetAi::FollowClearGuard),
                AiEvent::Pulling(9),
                AiEvent::Interrupt,
                AiEvent::Pet(PetAi::PullGuard),
                // bot.cpp:2278: the bot is aggressive once it fights
                AiEvent::Aggressive(true)
            ]
        );
        n.bot.as_deref_mut().unwrap().process.events.clear();
        assert!(cmds > 0, "it goes to the target");
        // the target has aggro on someone: the pull worked, the bot returns
        let mut p = plan(true, [0.0, 0.0, 0.0, 0.0]);
        let mut t = target(200.0);
        t.has_hate = true;
        p.target = Some(t);
        crate::timer::set_for_test(40_000);
        run(&mut n, p, 40_000);
        let b = n.bot.as_deref().unwrap();
        assert!(!b.orders.pulling && b.orders.returning);
        // the pull worked: the pet that listens stands back, the one that does not joins (bot.cpp:3328)
        assert!(
            b.process
                .events
                .contains(&AiEvent::Pet(PetAi::PullHated(9)))
        );
        // and it is no longer aggressive (bot.cpp:3341)
        assert!(b.process.events.contains(&AiEvent::Aggressive(false)));
        n.bot.as_deref_mut().unwrap().process.events.clear();
        // back at the follow mob with the target within 75 (bot.cpp:3262): the flags and the fight are over
        n.position = [0.0, 0.0, 0.0, 0.0];
        let mut t = target(50.0);
        t.has_hate = true;
        let mut p = plan(true, [0.0, 0.0, 0.0, 0.0]);
        p.target = Some(t);
        crate::timer::set_for_test(50_000);
        run(&mut n, p, 50_000);
        let b = n.bot.as_deref().unwrap();
        assert!(!b.orders.returning && n.combat.target.is_none());
        // the pet follows again and stands back (bot.cpp:3273)
        assert!(
            b.process
                .events
                .contains(&AiEvent::Pet(PetAi::FollowClearGuard))
        );
        assert!(b.process.events.contains(&AiEvent::Pet(PetAi::BackOff)));
        // another bot's pull: this bot stands aside
        let mut n = bot();
        n.combat.target = Some(9);
        n.combat.hate.add(9, 1, 1);
        n.position = [0.0, 0.0, 0.0, 0.0];
        let mut p = plan(true, [0.0, 0.0, 0.0, 0.0]);
        p.target = Some(target(5.0));
        p.owner_pulling = true;
        crate::timer::set_for_test(60_000);
        run(&mut n, p, 60_000);
        assert!(
            !n.bot.as_deref().unwrap().process.melee_ok,
            "another bot pulls: no swings"
        );
    }

    /// bot.cpp:2204-2300: the owner's target is set before the target checks (an attack order with no prior target
    /// engages), `IsEngaged` is the hate list alone, and a target that fails `IsValidTarget` leaves the hate list
    /// (only it) before anything casts.
    #[test]
    fn prepare_follows_the_cpp_order() {
        crate::timer::set_for_test(70_000);
        let mut n = bot();
        let mut p = plan(true, [0.0, 0.0, 0.0, 0.0]);
        p.owner_attack = Some(target(20.0));
        n.bot.as_deref_mut().unwrap().orders.attack = true;
        prepare(&mut n, &mut p);
        assert!(
            p.engaged && p.fight,
            "no prior target: the attack order still engages"
        );
        assert_eq!(n.combat.target, Some(9));
        // a target without a hate list is not engaged
        let mut n = bot();
        n.combat.target = Some(9);
        let mut p = plan(true, [0.0, 0.0, 0.0, 0.0]);
        p.target = Some(target(20.0));
        prepare(&mut n, &mut p);
        assert!(!p.engaged && !p.fight);
        // a mezzed target is dropped alone, before any cast: the other enemy stays on the list
        let mut n = bot();
        n.combat.target = Some(9);
        n.combat.hate.add(9, 1, 1);
        n.combat.hate.add(10, 1, 1);
        let mut t = target(20.0);
        t.mezzed = true;
        let mut p = plan(true, [0.0, 0.0, 0.0, 0.0]);
        p.target = Some(t);
        prepare(&mut n, &mut p);
        assert!(!p.fight && n.combat.target.is_none());
        assert!(!n.combat.hate.contains(9) && n.combat.hate.contains(10));
    }

    /// mob.cpp:7599: the heading wraps around 0 only for a heading below 40 with an angle above 472 (and the reverse).
    #[test]
    fn facing_wraps_only_at_the_ends() {
        assert!(is_facing_mob(100.0, 150.0));
        assert!(!is_facing_mob(100.0, 200.0));
        assert!(is_facing_mob(500.0, 10.0));
        assert!(is_facing_mob(10.0, 500.0));
        // the true circular distance (500 to 100 is 112) does not wrap here
        assert!(!is_facing_mob(500.0, 100.0));
    }

    /// bot.cpp:3436: a bot with a Fear effect runs to its fear point and does nothing else.
    #[test]
    fn a_feared_bot_runs_to_its_fear_point() {
        crate::timer::set_for_test(80_000);
        let mut n = bot();
        n.ai.currently_fleeing = true;
        n.buffs.feared = true;
        n.ai.fear_target = [300.0, 0.0, 0.0];
        n.ai_movement_timer.trigger();
        n.combat.target = Some(9);
        n.combat.hate.add(9, 1, 1);
        let mut p = plan(true, [0.0, 0.0, 0.0, 0.0]);
        p.target = Some(target(5.0));
        let (handled, cmds) = run(&mut n, p, 80_000);
        assert!(handled);
        assert!(cmds > 0, "it runs");
        assert!(!n.bot.as_deref().unwrap().process.melee_ok);
    }

    /// bot.cpp:3218 `GetBotTarget`: a passive bot with a fight drops it and meditates (`BotMeditate`).
    #[test]
    fn a_passive_bot_drops_its_fight_and_meditates() {
        let mut n = bot();
        n.bot.as_deref_mut().unwrap().stance = crate::bot::stance::PASSIVE;
        n.combat.target = Some(9);
        n.combat.hate.add(9, 1, 1);
        let mut p = plan(true, [0.0, 0.0, 0.0, 0.0]);
        p.target = Some(target(5.0));
        prepare(&mut n, &mut p);
        assert!(!p.engaged && n.combat.target.is_none() && n.combat.hate.is_empty());
        assert_eq!(
            n.bot.as_deref().unwrap().process.events,
            vec![AiEvent::Meditate]
        );
    }

    /// bot.cpp:2323: the pull spell is only a range when `Bots:UseSpellPulling` is on and `Bots:PullSpellID` is a spell.
    #[tokio::test]
    async fn the_pull_spell_gives_a_range_only_when_valid_and_on() {
        use crate::bot::spells::casting::tests::world;
        let (mut s, _bot, _npc, _) = world().await;
        let mut sp = crate::spell_effects::tests::spell(7002, 0, -5, 0, true);
        sp.range = 80.0;
        s.spells.insert_for_test(sp);
        s.rules.set("Bots:PullSpellID", "7002");
        s.rules.set("Bots:UseSpellPulling", "true");
        assert_eq!(s.bot_pull_spell_range(), Some(80.0));
        s.rules.set("Bots:UseSpellPulling", "false");
        assert_eq!(s.bot_pull_spell_range(), None);
        s.rules.set("Bots:UseSpellPulling", "true");
        s.rules.set("Bots:PullSpellID", "7999");
        assert_eq!(s.bot_pull_spell_range(), None);
    }

    /// bot.cpp AI_Process: with no follow id the bot follows the leash owner, the leader of its group when that is a
    /// client, and the leash is measured from that leader (`SetLeashOwner`, `SetFollowMob`); the follow id is then
    /// the leader's, and a follow id that is here stays.
    #[tokio::test]
    async fn a_bot_without_a_follow_id_follows_the_leader_of_its_group() {
        let (mut s, bot, _npc, owner) = crate::bot::spells::casting::tests::world().await;
        s.entity.clients.get_mut(&owner).unwrap().name = b"Owner".to_vec();
        s.entity.clients.get_mut(&owner).unwrap().position = [10.0, 10.0, 0.0, 0.0];
        let mut l = crate::client::Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
        l.client_state = crate::client::ClientState::Connected;
        l.conn_state = crate::client::ConnState::ClientConnectFinished;
        l.name = b"Leader".to_vec();
        l.level = 20;
        l.current_hp = 100;
        l.max_hp = 100;
        l.position = [200.0, 10.0, 0.0, 0.0];
        let leader = s.entity.add_client(l);
        let bot_name = s.bot_clean_name(bot);
        let mut g = crate::groups::Group::new(2, "Leader".into());
        g.add_member("Leader".into(), 1, false);
        g.add_member("Owner".into(), 1, false);
        g.add_member(bot_name, 0, false);
        s.groups.groups.insert(2, g);
        s.entity.npcs.get_mut(&bot).unwrap().follow_id = 0;
        let plans = s.bot_ai_plans();
        let p = &plans[&bot];
        assert_eq!(
            p.follow_pos[..2],
            [200.0, 10.0],
            "the follow goal is the leader"
        );
        assert_eq!(
            p.owner_pos[..2],
            [200.0, 10.0],
            "the leash is measured from the leader"
        );
        assert_eq!(s.entity.npcs[&bot].follow_id, leader);
        s.entity.npcs.get_mut(&bot).unwrap().follow_id = owner;
        let plans = s.bot_ai_plans();
        assert_eq!(plans[&bot].follow_pos[..2], [10.0, 10.0]);
        assert_eq!(plans[&bot].owner_pos[..2], [200.0, 10.0]);
    }

    /// `Mob::GMMove` (tether, leash, summon, knockback, gravity; mob.cpp:3621) places the mob and leaves
    /// its movement commands and navigation goal as they are. Before, it also replaced them with a teleport.
    #[tokio::test]
    async fn a_gm_move_leaves_the_movement_commands() {
        let (mut s, bot, _, owner) = crate::bot::spells::casting::tests::world().await;
        let n = s.entity.npcs.get_mut(&bot).unwrap();
        n.follow_id = owner;
        n.mv.nav = [1.0, 2.0, 3.0, 0.0, 1.0];
        n.mv.commands.clear();
        n.mv.commands.push_back(crate::movement::Cmd::Stop);
        s.gm_move_mob(bot, [30.0, 40.0, 0.0, 0.0]);
        let n = &s.entity.npcs[&bot];
        assert_eq!(n.position[..2], [30.0, 40.0]);
        assert_eq!(n.mv.nav, [1.0, 2.0, 3.0, 0.0, 1.0]);
        assert_eq!(n.mv.commands, [crate::movement::Cmd::Stop]);
    }

    /// `Mob::TryMoveAlong` ends in `Teleport` (waypoints.cpp:1033): a following bot's goal goes along, so the next
    /// pass's `NavigateTo` leaves the queued teleport.
    #[tokio::test]
    async fn a_followers_try_move_along_keeps_its_teleport() {
        let (mut s, bot, _, owner) = crate::bot::spells::casting::tests::world().await;
        let n = s.entity.npcs.get_mut(&bot).unwrap();
        n.follow_id = owner;
        n.mv.nav = [1.0, 2.0, 3.0, 0.0, 1.0];
        s.quest_try_move_along(bot, 10.0, 0.0);
        let n = &s.entity.npcs[&bot];
        assert!((n.mv.nav[0] as f32 - n.position[0]).abs() < 20.0);
        assert_ne!(n.mv.nav[0], 1.0, "the goal followed the teleport");
        assert!(!n.mv.commands.is_empty());
    }

    /// bot.cpp:2834: a target fleeing at low health is a feared one (mob.h `IsFeared`). Before, only a fear spell
    /// counted.
    #[test]
    fn a_fleeing_target_is_feared_for_a_bot() {
        let (mut s, _owner, npc) = crate::spell_effects::tests::zone_fixture();
        let row = BotData {
            bot_id: 7,
            owner_id: 42,
            name: "Warbot".into(),
            race: 1,
            class_: 1,
            level: 20,
            ..Default::default()
        };
        let id = s.add_bot(bot_from_data(&row, None));
        assert!(!s.bot_target_info(id, npc).unwrap().feared);
        s.entity.npcs.get_mut(&npc).unwrap().ai.flee_mode = true;
        assert!(s.bot_target_info(id, npc).unwrap().feared);
    }

    /// bot.cpp:3477: a warrior goes berserk below the start percent and stops above the end percent; the two checks run
    /// one after the other, so a start above the end leaves the bot not berserk.
    #[tokio::test]
    async fn a_warrior_bot_goes_berserk_and_stops_by_two_checks() {
        use crate::bot::spawn::bot_from_data;
        use crate::spell_effects::tests::zone_fixture;
        use eq_db_repos::tables::bot_data::BotData;
        let (mut s, _owner, _npc) = zone_fixture();
        let row = BotData {
            bot_id: 7,
            owner_id: 42,
            name: "Warbot".into(),
            race: 1,
            class_: 1,
            level: 20,
            ..Default::default()
        };
        let id = s.add_bot(bot_from_data(&row, None));
        s.rules.set("Combat:BerserkerFrenzyStart", "30");
        s.rules.set("Combat:BerserkerFrenzyEnd", "50");
        let hp = |s: &mut crate::Server, v: i64| {
            let n = s.entity.npcs.get_mut(&id).unwrap();
            n.mob.max_hp = 100;
            n.mob.current_hp = v;
        };
        hp(&mut s, 20);
        s.bot_set_berserk_state(id);
        assert!(s.entity.npcs[&id].combat.berserk);
        hp(&mut s, 40);
        s.bot_set_berserk_state(id);
        assert!(s.entity.npcs[&id].combat.berserk, "between the two");
        hp(&mut s, 60);
        s.bot_set_berserk_state(id);
        assert!(!s.entity.npcs[&id].combat.berserk);
        // a start above the end: on and off in the same call
        s.rules.set("Combat:BerserkerFrenzyStart", "50");
        s.rules.set("Combat:BerserkerFrenzyEnd", "40");
        hp(&mut s, 45);
        s.bot_set_berserk_state(id);
        assert!(!s.entity.npcs[&id].combat.berserk);
    }

    /// bot.cpp:3364 (`IsAIProcessValid`: `!bot_group && !raid` ends the AI) and bot.cpp:2186 (a raid member in none of the
    /// raid's groups only follows): a bot of a raid has its AI, a bot of no group and no raid has not.
    #[tokio::test]
    async fn a_bot_of_a_raid_has_its_ai_and_a_groupless_one_only_follows() {
        use crate::spell_effects::tests::zone_fixture;
        let (mut s, owner, _npc) = zone_fixture();
        let row = BotData {
            bot_id: 7,
            owner_id: 42,
            name: "Botty".into(),
            race: 1,
            class_: 2,
            level: 20,
            ..Default::default()
        };
        let id = s.add_bot(bot_from_data(&row, None));
        s.entity
            .npcs
            .get_mut(&id)
            .unwrap()
            .bot
            .as_deref_mut()
            .unwrap()
            .owner = Some(owner);
        let plan = |s: &mut crate::Server| s.bot_ai_plans().remove(&id).unwrap();
        let p = plan(&mut s);
        assert!(!p.in_group && !p.raid_groupless, "no group, no raid");
        let mut r = crate::raids::Raid::new(3, "Aay");
        r.members.push(crate::raids::RaidMember {
            name: "Botty".into(),
            group: 1,
            bot_id: 7,
            ..Default::default()
        });
        s.raids.raids.insert(3, r);
        let p = plan(&mut s);
        assert!(p.in_group && !p.raid_groupless, "in a raid group");
        s.raids.raids.get_mut(&3).unwrap().members[0].group = crate::raids::RAID_GROUPLESS;
        let p = plan(&mut s);
        assert!(
            p.in_group && p.raid_groupless,
            "in the raid, in none of its groups"
        );
    }

    /// bot.cpp:2588 and 2795: out of combat the bot is made not aggressive (`DoOutOfCombatChecks`), and `TryMeditate`
    /// makes it aggressive again (once, when it is not).
    #[tokio::test]
    async fn an_idle_bot_is_made_not_aggressive_and_meditating_makes_it_so_again() {
        use crate::spell_effects::tests::zone_fixture;
        let (mut s, owner, _npc) = zone_fixture();
        let row = BotData {
            bot_id: 7,
            owner_id: 42,
            name: "Warbot".into(),
            race: 1,
            class_: 1,
            level: 20,
            ..Default::default()
        };
        let id = s.add_bot(bot_from_data(&row, None));
        // out of combat, aggressive: the step takes the state away (an event for the server)
        let mut n = bot();
        n.player_state = 4;
        let (handled, _) = run(&mut n, plan(true, [0.0, 0.0, 0.0, 0.0]), 70_000);
        assert!(handled);
        assert_eq!(n.player_state & 4, 0);
        assert!(
            n.bot
                .as_deref()
                .unwrap()
                .process
                .events
                .contains(&AiEvent::Aggressive(false))
        );
        // TryMeditate: the state comes back, and the clients are told once
        s.cl(owner).unwrap().outbox.clear();
        s.bot_try_meditate(id);
        s.bot_try_meditate(id);
        let adds = s
            .cl(owner)
            .unwrap()
            .outbox
            .iter()
            .filter(|(op, _)| *op == eq_rof2::ops::OP_PlayerStateAdd)
            .count();
        assert_eq!(adds, 1);
        assert_eq!(s.entity.npcs[&id].player_state & 4, 4);
    }

    /// waypoints.cpp:1275 (`Bot::RunTo`): a sitting bot stands up when it runs, whatever sent it.
    #[test]
    fn a_bot_that_runs_stands_up_first() {
        let mut n = bot();
        n.appearance = 1;
        crate::timer::set_for_test(80_000);
        let (handled, cmds) = run(&mut n, plan(true, [500.0, 0.0, 0.0, 0.0]), 80_000);
        assert!(handled && cmds > 0, "it runs to the follow mob");
        assert_eq!(n.appearance, 0);
        assert!(
            n.bot
                .as_deref()
                .unwrap()
                .process
                .events
                .contains(&AiEvent::StoodUp)
        );
    }
}
