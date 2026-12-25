//! Client and NPC ordinary melee (zone/attack.cpp, aggro.cpp and the combat ticks).

use eq_quest_lua::HateFilter;
use std::collections::HashMap;

use eq_formulas::combat::{
    DMG_INVULNERABLE, DMG_RIPOSTED, DamageHitInfo, SLOT_PRIMARY, SLOT_SECONDARY,
};
use eq_formulas::mob::{HIGHEST_SKILL, Mob, PpStats, class, skill};
use eq_formulas::rng::EqRandom;
use eq_map::{Vec3, position::calculate_heading_angle_between_positions};
use eq_rof2::{
    ops::*,
    structs::emu::{Animation_Struct, CombatDamage_Struct},
};

use crate::Server;
use crate::client::Client;
use crate::combat_data::{CombatData, abilities_into};
use crate::hate_list::HateList;
use crate::item_instance::ItemInstance;
use crate::npc::Npc;
use crate::random::ZoneRandom;
use crate::rules::Rules;
use crate::special_attacks::SkillTarget;
use crate::timer::Timer;
use eq_rof2::pod;

const PROXIMITY_AGGRO: usize = 45;
/// `SpecialAbility::IgnoreRootAggroRules`
const IGNORE_ROOT_AGGRO_RULES: usize = 42;
/// `SpecialAbility::AllowedToTank`
const ALLOWED_TO_TANK: usize = 41;
pub(crate) const DISABLE_MELEE: usize = 39;

pub struct AttackTimers {
    pub(crate) primary: Timer,
    pub(crate) secondary: Timer,
    pub(crate) animation: Timer,
    /// The target an NPC's running swing times were made for; `None`: made again before its next round
    pub(crate) timed_for: Option<u16>,
}
impl Default for AttackTimers {
    fn default() -> Self {
        Self {
            // `attack_timer(2000)` and `attack_dw_timer(2000)` of Mob::Mob (mob.cpp:105): the clock runs from the mob's
            // making. Off here (the NPC code reads `enabled()` as "the fight began"); switching a timer on does not
            // restart it. Shortcut: C++ has the off hand timer on from the start, so a client that dual wields and
            // swings within its first 2 s in the zone gets its off hand delay at once (benign); the NPC path
            // (`start()` + `trigger()` at the first fight, haste not re-applied) is left as it was
            primary: Timer::new(2000).off(),
            secondary: Timer::new(2000).off(),
            animation: Timer::new(100),
            timed_for: None,
        }
    }
}

/// Mob's combat state: both kinds carry all of it (a client has no hate list or rampage array of its
/// own to speak of, an NPC no faction cache or hide/sneak timers; the unused part stays at its default).
pub struct Combat {
    /// `m_DisableMelee` (`Mob:SetDisableMelee`) and `nimbus_effect1` .. `3`
    pub melee_disabled: bool,
    pub nimbus: [u32; 3],
    pub target: Option<u16>,
    pub auto_attack: bool,
    /// ranger auto fire (`auto_fire`)
    pub auto_fire: bool,
    pub dead: bool,
    /// its death spell (`TrySpellOnDeath`) is being cast: a hit that spell deals to it does not start its death again
    pub dying: bool,
    /// the attacker's swings are `IsFromSpell` (a spell's area attack, Rampage): they may be made while it casts
    pub attack_from_spell: bool,
    /// `Client::berserk`: a Warrior or Berserker in a frenzy (low hit points)
    pub berserk: bool,
    /// what the last `apply_exp` gave: (experience, AA experience), for the message of `SetEXP`
    pub exp_gain: Option<(u64, u64)>,
    /// AA points a `SetEXP` just gave, for the `QueryServ:PlayerLogAARate` query
    pub aa_points_gained: u32,
    pub death_timer: Option<Timer>,
    /// `Mob::_appearance` (EmuAppearance): how others see the client; a script changes only this
    pub appearance: u8,
    /// `Client::playeraction` (same numbers): what the client last reported, for IsSitting / IsStanding /
    /// IsCrouching and what hangs on them
    pub playeraction: u8,
    aggro_scan: Option<Timer>,
    same_delay_wield: u8,
    pub(crate) timers: AttackTimers,
    pub(crate) stun: TimerState,
    pub factions: HashMap<i32, i32>,
    /// `current_alliance_faction` / `current_alliance_mod` (SE_AddFaction): one alliance spell at a time
    pub(crate) alliance: (i32, i32),
    /// the combat ability timers (`pTimerCombatAbility`, `pTimerCombatAbility2`, `pTimerTaunt`,
    /// `pTimerHide`, `pTimerSneak`) and the ranged timer; they hold seconds as milliseconds
    pub(crate) ability: TimerState,
    pub(crate) ability2: TimerState,
    pub(crate) taunt: TimerState,
    pub(crate) hide: TimerState,
    pub(crate) sneak: TimerState,
    /// pTimerFishing and pTimerForaging
    pub(crate) fishing_reuse: TimerState,
    pub(crate) ranged: TimerState,
    /// what the ranged timer was last started with (`ranged_timer.GetDuration()`, for the proc chance
    /// of a shot that lands after the timer ran out)
    pub(crate) ranged_ms: u32,
    pub(crate) hidden: bool,
    /// `HasProjectIllusion` (SE 202 IllusionOther): the next illusion spell goes to the grouped target
    pub(crate) project_illusion: bool,
    /// `Client::weaponstance` (SE 476)
    pub(crate) weapon_stance: crate::weapon_stance::WeaponStanceState,
    /// Shroud of Stealth (SE 256): hidden from NPCs that see hidden, not from those that see improved hide
    pub(crate) improved_hidden: bool,
    /// tmHidden: when the hide succeeded (ms)
    pub(crate) tm_hidden: u32,
    pub(crate) sneaking: bool,
    /// feign death: the flag, `pTimerFeignDeath`, the two minute forget timer of a feigned player, and
    /// what an NPC remembers (entity ids of players who feigned: scrubbed with the other ids)
    pub(crate) feigned: bool,
    pub(crate) feign: TimerState,
    /// an NPC knight's `knightattack_timer` is `knightattack` below; a player's `pTimerMend`, `pTimerLayHands`
    /// and `pTimerHarmTouch` are persistent timers (`crate::ptimer`)
    /// `aa_timers[aaTimerRampage]` (SE_AEMelee)
    pub(crate) aa_rampage: TimerState,
    /// `use_double_melee_round_dmg_bonus`: the last `TryDoubleMeleeRoundEffect` gave a second round
    pub(crate) double_melee_round: bool,
    /// `bind_sight_target` (SE_BindSight)
    pub(crate) bind_sight: Option<u16>,
    /// `HasMGB` (SE_MassGroupBuff): the next group buff hits everyone in range
    pub(crate) mgb: bool,
    /// `aa_timers[aaTimerWarcry]` (SE_GroupFearImmunity): immune to fear while it runs
    pub(crate) warcry: TimerState,
    /// `controlled_mob_id` (SE_EyeOfZomm): the temporary pet this client moves with its own position updates
    pub(crate) controlled_mob: u16,
    pub(crate) knightattack: Timer,
    /// the proc limit timers (`spell_proclimit_timer`): (origin, kind) -> timer; origin is the buff spell, or
    /// minus the AA rank id
    pub(crate) proc_limits: HashMap<(i32, u8), Timer>,
    /// `bindwound_timer` (10 s while a bind runs) and `bindwound_target` (the target's entity id; 0 = it is gone)
    pub(crate) bindwound: Option<Timer>,
    pub(crate) bindwound_target: Option<u16>,
    pub(crate) forget: Option<Timer>,
    pub(crate) feign_memory: std::collections::BTreeSet<u16>,
    pub(crate) feign_remember: Timer,
    /// the ids `ClearFeignMemory` let go of: the server takes them off those clients' XTargets
    pub(crate) feign_forgotten: Vec<u16>,
    pub hate: HateList,
    /// `RampageArray`: entity ids that hit this NPC, in order (scrubbed in `clear_combat_target`)
    pub rampage: Vec<u16>,
    /// Mob::IsEnraged
    pub(crate) enraged: bool,
    pub(crate) enrage: TimerState,
    /// `classattack_timer` (1000 ms from creation)
    pub(crate) classattack: Timer,
    /// `hate_list_cleanup_timer` (6000 ms)
    pub(crate) hate_cleanup: Timer,
    /// the summon special ability's timer
    pub(crate) summon: Option<Timer>,
    /// `SkillDmgTaken_Mod` (`Mob:ModSkillDmgTaken`): per skill, the last slot is every skill
    pub skill_dmg_taken: Vec<i16>,
    /// /shield: who shields this mob and whom it shields (player_skills.rs)
    pub shield: crate::player_skills::ShieldState,
}

impl Combat {
    pub fn sitting(&self) -> bool {
        self.playeraction == crate::npc::EA_SITTING
    }

    /// The client's own OP_SpawnAppearance: it sets both.
    pub(crate) fn client_action(&mut self, ea: u8) {
        (self.appearance, self.playeraction) = (ea, ea);
    }
}

#[derive(Default)]
pub(crate) struct TimerState(Option<Timer>);

impl TimerState {
    /// Not running (a timer that is up is not either); a disabled timer holds nothing back (`Enabled() && !Check()`).
    pub(crate) fn active(&mut self) -> bool {
        let Some(t) = self.0.as_mut().filter(|t| t.enabled()) else {
            return false;
        };
        if t.check() {
            self.0 = None;
        }
        self.0.is_some()
    }

    /// `Timer::Disable` (`Handle_OP_AutoAttack(0)`): the clock stays where it is, as in the C++, and a timer that was idle is
    /// one whose last start is long past (`ranged_timer(2000)` starts in the `Mob` constructor), so `reenable` finds it up.
    /// `start` or `reenable` switches it on again.
    pub(crate) fn disable(&mut self) {
        self.0
            .get_or_insert_with(|| {
                let mut t = Timer::new(u32::MAX / 2);
                t.trigger();
                t
            })
            .disable();
    }

    /// `!Enabled()`: `Check(false)` of such a timer is false, so what waits for the timer is not ready either
    pub(crate) fn is_off(&self) -> bool {
        self.0.as_ref().is_some_and(|t| !t.enabled())
    }

    /// `SetAtTrigger(ms, true, true)` of a disabled timer (`SetAttackTimer`'s `reinit`): enabled with `ms` as its time and the
    /// clock where it was, so a timer whose time has run out is up at once. An enabled timer is left alone.
    pub(crate) fn reenable(&mut self, ms: u32) {
        if let Some(t) = self.0.as_mut().filter(|t| !t.enabled()) {
            t.set_trigger(ms, true, true);
        }
    }

    pub(crate) fn remaining(&self) -> u32 {
        self.0
            .as_ref()
            .filter(|t| t.enabled())
            .map_or(0, Timer::remaining)
    }

    /// `active` without the side effect of dropping a lapsed timer (a read of a snapshot)
    pub(crate) fn is_active(&self) -> bool {
        self.0
            .as_ref()
            .is_some_and(|t| t.enabled() && t.remaining() > 0)
    }

    pub(crate) fn start(&mut self, ms: i32) {
        if ms > 0 {
            self.0 = Some(Timer::new(ms as u32));
        }
    }

    pub(crate) fn stop(&mut self) {
        self.0 = None;
    }
}

/// The `ExtraAttackChance` bonuses of the three sources: (summed chance, most attacks); `kind` 0 is the two
/// hander's (SE 266), 1 the one handed primary (498), 2 the secondary (499).
pub(crate) fn extra_attacks(m: &Mob, kind: u8) -> (i32, i32) {
    let pick = |b: &eq_formulas::mob::StatBonuses| match kind {
        0 => b.extra_attack_chance,
        1 => b.extra_attack_chance_primary,
        _ => b.extra_attack_chance_secondary,
    };
    let all = [&m.aabonuses, &m.spellbonuses, &m.itembonuses].map(pick);
    (
        all.iter().map(|a| a[0]).sum(),
        all.iter().map(|a| a[1]).max().unwrap_or(0),
    )
}

impl Combat {
    /// Mob::AddRampage: the `rampage` push below.
    /// `Mob::AddToHateList` bookkeeping on the NPC: the entry, and `AddRampage` for an NPC with
    /// the rampage ability (an id already on the array is not added again).
    pub fn add_hate(&mut self, id: u16, hate: i64, damage: i64, rampage: bool) {
        self.add_rampage(id, rampage);
        self.hate.add(id, hate, damage);
    }

    /// `Mob::AddRampage`, which `AddToHateList` runs before its refusals (attack.cpp:3087).
    pub fn add_rampage(&mut self, id: u16, rampage: bool) {
        if rampage && !self.rampage.contains(&id) {
            self.rampage.push(id);
        }
    }
}

impl Default for Combat {
    fn default() -> Self {
        Self {
            melee_disabled: false,
            nimbus: [0; 3],
            target: None,
            auto_attack: false,
            auto_fire: false,
            dead: false,
            dying: false,
            attack_from_spell: false,
            berserk: false,
            exp_gain: None,
            aa_points_gained: 0,
            death_timer: None,
            appearance: crate::npc::EA_STANDING,
            playeraction: crate::npc::EA_STANDING,
            aggro_scan: None,
            same_delay_wield: 0,
            timers: AttackTimers::default(),
            stun: TimerState::default(),
            factions: HashMap::new(),
            alliance: (0, 0),
            ability: TimerState::default(),
            ability2: TimerState::default(),
            taunt: TimerState::default(),
            hide: TimerState::default(),
            sneak: TimerState::default(),
            fishing_reuse: TimerState::default(),
            ranged: TimerState::default(),
            ranged_ms: 0,
            hidden: false,
            project_illusion: false,
            weapon_stance: Default::default(),
            improved_hidden: false,
            tm_hidden: 0,
            sneaking: false,
            feigned: false,
            feign: TimerState::default(),
            aa_rampage: TimerState::default(),
            double_melee_round: false,
            bind_sight: None,
            mgb: false,
            warcry: TimerState::default(),
            controlled_mob: 0,
            knightattack: Timer::new(1000),
            proc_limits: HashMap::new(),
            bindwound: None,
            bindwound_target: None,
            forget: None,
            feign_memory: std::collections::BTreeSet::new(),
            feign_remember: Timer::disabled(),
            feign_forgotten: Vec::new(),
            hate: HateList::default(),
            rampage: Vec::new(),
            enraged: false,
            enrage: TimerState::default(),
            classattack: Timer::new(1000),
            hate_cleanup: Timer::new(6000),
            summon: None,
            skill_dmg_taken: Vec::new(),
            shield: Default::default(),
        }
    }
}

impl Combat {
    /// Mob::IsNimbusEffectActive
    pub fn is_nimbus_effect_active(&self, effect: u32) -> bool {
        self.nimbus.contains(&effect)
    }

    /// Mob::SetNimbusEffect: the first free of the three slots, else the third
    pub fn set_nimbus_effect(&mut self, effect: u32) {
        match self.nimbus.iter_mut().find(|v| **v == 0) {
            Some(slot) => *slot = effect,
            None => self.nimbus[2] = effect,
        }
    }

    /// Mob::RemoveNimbusEffect's slot: the first that holds the effect is freed
    pub fn clear_nimbus_effect(&mut self, effect: u32) {
        if let Some(slot) = self.nimbus.iter_mut().find(|v| **v == effect) {
            *slot = 0;
        }
    }

    /// `SkillDmgTaken_Mod[skill] + SkillDmgTaken_Mod[all skills]`, at least -100
    pub fn skill_dmg_taken_for(&self, skill: usize) -> i32 {
        let at = |i: usize| self.skill_dmg_taken.get(i).copied().map_or(0, i32::from);
        (at(skill) + at(eq_formulas::mob::ALL_SKILLS)).max(-100)
    }
}

/// `Mob::AddToHateList`'s early returns for the defender `d` of `a`'s hit: AggroImmunity, BotAggroImmunity against a bot,
/// ClientAggroImmunity against a client, NPCAggroImmunity against an NPC (a bot is not one), and an attacker with
/// BeingAggroImmunity.
pub(crate) fn aggro_immune(a: &Mob, d: &Mob) -> bool {
    d.special[24] != 0
        || (a.is_bot && d.special[56] != 0)
        || (a.is_client && d.special[49] != 0)
        || (!a.is_client && !a.is_bot && d.special[50] != 0)
        || a.special[25] != 0
}

pub struct FormulaRandom<'a>(pub &'a mut dyn ZoneRandom);
impl EqRandom for FormulaRandom<'_> {
    fn int_range(&mut self, low: i32, high: i32) -> i32 {
        self.0.int(low, high)
    }
    fn real_range(&mut self, low: f64, high: f64) -> f64 {
        self.0.real(low, high)
    }
}

#[derive(Clone, Copy)]
pub(crate) struct Body {
    pub pos: [f32; 4],
    pub size: f32,
    pub race: u16,
    flying: bool,
    /// `currently_fleeing && !IsBlind()`: CombatRange triples the reach to a runner
    fleeing: bool,
}
impl Body {
    /// A point in the zone (a beacon): no size, no race.
    pub(crate) fn at(pos: [f32; 4]) -> Self {
        Self {
            pos,
            size: 0.0,
            race: 0,
            flying: false,
            fleeing: false,
        }
    }
}
impl From<&Client> for Body {
    fn from(c: &Client) -> Self {
        Self {
            pos: c.position,
            size: c.size,
            race: c.race,
            flying: c.flymode == 1,
            fleeing: false,
        }
    }
}
impl From<&Npc> for Body {
    fn from(n: &Npc) -> Self {
        Self {
            pos: n.position,
            size: n.size,
            race: n.race,
            flying: n.flymode == 1,
            fleeing: n.ai.currently_fleeing && !n.mob.buffs.stats.more.is_blind,
        }
    }
}

pub(crate) fn dist_squared(a: Body, b: Body) -> f32 {
    let [dx, dy, dz] = std::array::from_fn(|i| a.pos[i] - b.pos[i]);
    dx * dx + dy * dy + dz * dz
}

/// The squared reach of `CombatRange`: the larger size's box, before the distance test.
pub(crate) fn reach_limit(a: Body, b: Body, hitbox_mod: f32) -> f32 {
    fn effective_size(b: Body) -> f32 {
        if matches!(b.race, 49 | 158 | 196) {
            60.0
        } else if b.size < 6.0 {
            8.0
        } else {
            b.size
        }
    }
    let size = effective_size(a).max(effective_size(b));
    let mut limit = size
        * size
        * (if size > 29.0 {
            1.0
        } else if size > 19.0 {
            2.0
        } else {
            4.0
        });
    limit *= match b.race {
        184 => 1.75,
        122 => 2.25,
        _ => 1.0,
    };
    limit *= hitbox_mod;
    // chasing a runner: the client's updates come too late for the exact reach
    if b.fleeing {
        limit *= 3.0;
    }
    if limit > 10_000.0 {
        limit /= 7.0;
    }
    limit
}

pub(crate) fn in_range(a: Body, b: Body, hitbox_mod: f32, los: bool) -> bool {
    let limit = reach_limit(a, b, hitbox_mod);
    let [dx, dy, dz] = std::array::from_fn(|i| a.pos[i] - b.pos[i]);
    dx * dx + dy * dy <= limit && (a.flying || dz * dz <= 500.0 || los)
}

/// What `HateList::GetMobWithMostHateOnList` reads of an NPC on a hate list: where it stands, whether it is critically
/// wounded (`GetHP() * 100 / GetMaxHP() < 20`), whether it holds a mob the way a client does (`SpecialAbility::AllowedToTank`,
/// a bot or a merc: hate_list.cpp:490), and what its buffs make of it (sanctuary; divine aura, mez or fear).
pub(crate) struct Hated {
    body: Body,
    wounded: bool,
    may_tank: bool,
    is_bot: bool,
    sanctuary: bool,
    passive: bool,
}

impl Hated {
    /// `None` for an NPC that is not in the zone any more
    pub(crate) fn of(n: &Npc) -> Option<Self> {
        (n.spawned && !n.p_depop && n.current_hp > 0).then(|| Self {
            body: n.into(),
            wounded: n.max_hp != 0 && n.current_hp * 100 / n.max_hp < 20,
            may_tank: n.ai.special[ALLOWED_TO_TANK] != 0 || n.bot.is_some() || n.merc.is_some(),
            is_bot: n.bot.is_some(),
            sanctuary: n.buffs.stats.more.sanctuary,
            // `IsFeared()` is the fear of a spell or the flee at low HP (mob.h:1238)
            passive: n.buffs.divine_aura || n.buffs.mezzed || n.buffs.feared || n.ai.is_feared(),
        })
    }
}

/// `HateList::GetMobWithMostHateOnList(center)` (hate_list.cpp:348-545) over the lookups of one pass: the clients, the
/// NPCs on hate lists that are still there, and the rules. A client's health is the same for every NPC that hates it, so
/// its `Mob` is made once a pass.
pub(crate) struct HatePick<'a> {
    clients: &'a std::collections::BTreeMap<u16, Client>,
    alive: &'a HashMap<u16, Hated>,
    data: &'a CombatData,
    rules: &'a Rules,
    smart: bool,
    melee_range_mod: i32,
    hitbox: f32,
    /// a linkdead client counts: the pick a script reads, as upstream, whose pick does not ask
    /// shortcut: the AI's picks leave one out (its attacks skip a linkdead client); upstream NPCs keep on it
    linkdead: bool,
    hp_ratios: std::cell::RefCell<HashMap<u16, f32>>,
}

impl<'a> HatePick<'a> {
    pub(crate) fn new(
        clients: &'a std::collections::BTreeMap<u16, Client>,
        alive: &'a HashMap<u16, Hated>,
        data: &'a CombatData,
        rules: &'a Rules,
    ) -> Self {
        Self {
            clients,
            alive,
            data,
            rules,
            smart: rules.b("Aggro:SmartAggroList"),
            melee_range_mod: rules.i("Aggro:MeleeRangeAggroMod"),
            hitbox: rules.r("Combat:HitBoxMod"),
            linkdead: false,
            hp_ratios: Default::default(),
        }
    }

    /// The mob of `n`'s hate list it takes as its target. With `Aggro:SmartAggroList` an entry's hate is raised by the
    /// weights (sitting, the current target, melee range, critical wounds); sanctuary, then divine aura, mez or fear,
    /// only count when nothing was taken yet; a pet (an NPC that does not hold the mob) at the top gives way to the
    /// client type in melee range with the most hate. Without it the plain hate top.
    /// shortcut: `is_entity_frenzy` (the frenzied entry that always takes the top) is not modelled; the hate list has none.
    pub(crate) fn most_hate(&self, n: &Npc) -> Option<u16> {
        self.most_hate_of(n, HateFilter::All)
    }

    /// [`Self::most_hate`] over the entries `filter` takes (hate_list.cpp:396-403)
    fn most_hate_of(&self, n: &Npc, filter: HateFilter) -> Option<u16> {
        let (r, a) = (self.rules, Body::from(n));
        let owner = n.pet.as_ref().map(|p| p.owner);
        let mut top: Option<(u16, i64)> = None;
        let mut reach: Option<(u16, i64)> = None;
        for (id, _, stored) in n.combat.hate.entries() {
            let held = |t: Option<(u16, i64)>| t.map_or(-1, |t| t.1);
            let client = self.clients.get(&id);
            let npc = self.alive.get(&id);
            if !match filter {
                HateFilter::All => true,
                HateFilter::Bots => npc.is_some_and(|o| o.is_bot),
                HateFilter::Clients => client.is_some(),
                HateFilter::Npcs => npc.is_some_and(|o| !o.is_bot),
            } {
                continue;
            }
            // (the mob's body, sitting, its buffs' sanctuary and passive, wounded, a client type)
            let (body, sitting, sanctuary, passive, wounded, client_type) = if let Some(c) = client
            {
                let here = c.connected() || (self.linkdead && c.is_ld());
                if owner == Some(id) || !here || c.zoning || c.combat.dead {
                    continue;
                }
                let b = &c.buffs;
                (
                    Body::from(c),
                    c.combat.sitting(),
                    b.stats.more.sanctuary,
                    b.divine_aura || b.mezzed || b.feared,
                    None,
                    true,
                )
            } else if let Some(o) = npc {
                (
                    o.body,
                    false,
                    o.sanctuary,
                    o.passive,
                    Some(o.wounded),
                    o.is_bot,
                )
            } else {
                continue;
            };
            if !self.smart {
                if stored > held(top) {
                    top = Some((id, stored));
                }
                continue;
            }
            if sanctuary || passive {
                if top.is_none() {
                    top = Some((id, i64::from(sanctuary)));
                }
                continue;
            }
            let mut bonus = 0;
            if sitting {
                bonus += r.i("Aggro:SittingAggroMod");
            }
            if n.combat.target == Some(id) {
                bonus += r.i("Aggro:CurrentTargetAggroMod");
            }
            if self.melee_range_mod != 0 && in_range(a, body, self.hitbox, true) {
                bonus += self.melee_range_mod;
                if client_type && stored > held(reach) {
                    reach = Some((id, stored));
                }
            }
            let wounded = wounded.unwrap_or_else(|| {
                let c = client.expect("a client");
                *self
                    .hp_ratios
                    .borrow_mut()
                    .entry(id)
                    .or_insert_with(|| client_mob(c, self.data, r).hp_ratio)
                    < 20.0
            });
            if wounded {
                bonus += r.i("Aggro:CriticallyWoundedAggroMod");
            }
            let hate = stored.saturating_add(stored.saturating_mul(i64::from(bonus)) / 100);
            if hate > held(top) {
                top = Some((id, hate));
            }
        }
        let (Some((top, _)), Some((reach, _))) = (top, reach) else {
            return top.map(|t| t.0);
        };
        let holds =
            self.clients.contains_key(&top) || self.alive.get(&top).is_some_and(|o| o.may_tank);
        Some(if holds { top } else { reach })
    }
}

/// Mob::HeadingAngleToMob: the heading angle from a to b
pub(crate) fn heading(a: Body, b: Body) -> f32 {
    calculate_heading_angle_between_positions(a.pos[0], a.pos[1], b.pos[0], b.pos[1])
}

/// Mob::IsFacingMob
pub(crate) fn is_facing(a: Body, b: Body) -> bool {
    let angle = heading(a, b);
    let h = a.pos[3];
    (angle > 472.0 && h < 40.0) || (angle < 40.0 && h > 472.0) || (angle - h).abs() <= 80.0
}

pub(crate) fn behind(a: Body, b: Body) -> bool {
    let offset = (heading(b, a) - b.pos[3]).rem_euclid(512.0);
    (128.0..384.0).contains(&offset)
}

pub(crate) fn weapon(c: &Client, hand: i32) -> Option<&ItemInstance> {
    c.items.inv.get(hand as i16)
}

pub(crate) fn can_dual_wield(c: &Client, data: &CombatData, rules: &Rules) -> bool {
    let main = weapon(c, SLOT_PRIMARY);
    let off = weapon(c, SLOT_SECONDARY);
    // Client::HasSkill (client.cpp:3171-3187, mob.cpp:4636): the skill is trained and the class can have it at `Character:MaxLevel`: a
    // warrior at 13 who has not trained Dual Wield swings one hand
    let max_level = rules.i("Character:MaxLevel").clamp(0, 255) as u8;
    c.pp.skills[skill::DUAL_WIELD] != 0
        && data.client_cap(c.class_, c.class_mask, max_level, skill::DUAL_WIELD) > 0
        && !main.is_some_and(|w| w.is_weapon() && matches!(w.item.ItemType, 1 | 4 | 35))
        && off.is_none_or(ItemInstance::is_weapon)
        && (main.is_some()
            || off.is_some()
            || [class::MONK, class::BEASTLORD, 26, 34]
                .into_iter()
                .any(|k| c.has_class(k)))
}

/// `Mob::GetItemTypeBySkill`: the item type a projectile of `skill` shows (Hand to Hand and the rest: martial)
pub(crate) fn item_type_by_skill(s: usize) -> u8 {
    match s {
        skill::THROWING => 19,
        skill::ARCHERY => 27,
        skill::ONE_HAND_SLASHING => 0,
        skill::TWO_HAND_SLASHING => 1,
        skill::ONE_HAND_PIERCING => 2,
        skill::TWO_HAND_PIERCING => 35,
        skill::ONE_HAND_BLUNT => 3,
        skill::TWO_HAND_BLUNT => 4,
        _ => 45,
    }
}

/// `Mob::GetSkillByItemType`: the melee skills of `weapon_skill`, a bow's Archery and a thrown item's Throwing
pub(crate) fn skill_by_item_type(itemtype: u8) -> usize {
    match itemtype {
        5 => skill::ARCHERY,
        7 | 19 => skill::THROWING,
        t => weapon_skill(t),
    }
}

/// `Bot::SetAttackTimer`'s delay units of the two hands (`Delay` in tenths of a second times 100, as a client's
/// `refresh_client_attack_timers`; hand to hand when the hand holds no weapon that has a damage and a delay):
/// None for an NPC that is no bot.
fn bot_attack_units(n: &Npc, m: &Mob, rules: &Rules) -> Option<(i32, i32)> {
    n.bot.as_ref()?;
    Some((
        bot_slot_units(n, m, rules, SLOT_PRIMARY as usize),
        bot_slot_units(n, m, rules, SLOT_SECONDARY as usize),
    ))
}

/// `Bot::SetAttackTimer`'s delay units of one slot (the range slot too): the item's `Delay` times 100 when it is
/// a common item with a damage and a delay and a weapon type, else the hand to hand delay.
pub(crate) fn bot_slot_units(n: &Npc, m: &Mob, rules: &Rules, slot: usize) -> i32 {
    let hth = fist_of(
        (
            n.class_,
            n.level,
            n.bot.as_ref().map_or(n.race, |b| b.base_race),
        ),
        i32::from(m.skill[skill::HAND_TO_HAND]),
        // the monk epic counts for a client only (attack.cpp:3497)
        false,
        rules,
    )
    .1;
    let w = n.equipment.get(slot).and_then(|e| e.as_ref()).filter(|w| {
        w.ItemClass == 0
            && w.Damage != 0
            && w.Delay != 0
            && (w.ItemType <= 7 || matches!(w.ItemType, 35 | 45))
    });
    100 * w.map_or(hth, |w| i32::from(w.Delay))
}

/// `HasTwoHanderEquipped` in `NPC::SetAttackTimer` (attack.cpp:6727), which the quadruple attack overrides. `Bot::SetAttackTimer`
/// (bot.cpp:5794) has no such override.
fn two_hander_blocks_off_hand(n: &Npc) -> bool {
    let quad = crate::special_attacks::spec::QUADRUPLE_ATTACK;
    n.has_two_hander()
        && (n.bot.is_some()
            || crate::combat_data::ability(&n.npc_type.special_abilities, quad).0 == 0)
}

/// An NPC (no bot) whose swing timers run and are not due swings nothing this pass, so it needs no formula snapshot: the
/// delays are read only to start a timer. `dual` is `get_skill(DUAL_WIELD) > 0` of `npc_mob`.
fn npc_swings_nothing(n: &mut Npc, data: &CombatData) -> bool {
    if n.bot.is_some() || !n.combat.timers.primary.waiting() {
        return false;
    }
    let dual = (n.level > 3 || data.cap(n.class_, n.level, skill::DUAL_WIELD) > 0)
        && !two_hander_blocks_off_hand(n);
    !dual || n.combat.timers.secondary.waiting()
}

/// The gate of `Mob::DoOffHandAttackRounds` for an NPC: the DualWield ability, the QuadrupleAttack ability under
/// `Combat:UseLiveCombatRounds`, or a weapon in the secondary slot (`GetEquippedItemFromTextureSlot`).
pub(crate) fn npc_dual_wields(n: &Npc, m: &Mob, live: bool) -> bool {
    m.special[8] != 0
        || (live && m.special[7] != 0)
        || n.equipment
            .get(SLOT_SECONDARY as usize)
            .is_some_and(Option::is_some)
}

/// `NPC::Attack`'s weapon: None without one, Some(None) when the off hand holds no one-handed weapon (the
/// swing is cancelled), else the skill its item type gives (a bow archery, a throwing item throwing).
fn npc_swing_weapon_skill(n: &Npc, hand: i32) -> Option<Option<usize>> {
    let slot = |h: i32| {
        usize::try_from(h)
            .ok()
            .and_then(|h| n.equipment.get(h))
            .and_then(|w| w.as_ref())
    };
    let w = if hand == SLOT_PRIMARY {
        slot(SLOT_PRIMARY).or_else(|| slot(SLOT_SECONDARY))
    } else {
        slot(SLOT_SECONDARY)
    }?;
    let t = w.ItemType;
    // EQ::ItemData::IsType1HWeapon
    if hand == SLOT_SECONDARY && !matches!(t, 0 | 2 | 3 | 45) {
        return Some(None);
    }
    Some(Some(match t {
        5 => skill::ARCHERY,
        7 | 19 => skill::THROWING,
        t => weapon_skill(t),
    }))
}

pub(crate) fn weapon_skill(itemtype: u8) -> usize {
    match itemtype {
        0 => skill::ONE_HAND_SLASHING,
        1 => skill::TWO_HAND_SLASHING,
        2 => skill::ONE_HAND_PIERCING,
        3 => skill::ONE_HAND_BLUNT,
        4 => skill::TWO_HAND_BLUNT,
        35 => skill::TWO_HAND_PIERCING,
        _ => skill::HAND_TO_HAND,
    }
}

impl Client {
    /// Mob::HasClass for a player: the class, or any class of the fork's class mask
    /// (`ZoneHooks::class_mask`; 0 = stock, the one class).
    pub fn has_class(&self, class: u8) -> bool {
        if self.class_mask == 0 {
            self.class_ == class
        } else {
            self.class_mask & crate::hooks::class_mask_bit(class) != 0
        }
    }

    pub(crate) fn combat_hp(&self) -> i64 {
        self.current_hp
    }

    pub(crate) fn set_combat_hp(&mut self, hp: i64) {
        self.current_hp = hp;
    }
}

/// What the formulas' `Mob` takes from the shared mob state, for a client and an NPC alike.
pub(crate) fn mob_base(m: &crate::mob::MobState) -> Mob {
    Mob {
        entity_id: m.id,
        level: m.level,
        class: m.class_,
        race: m.race,
        gender: m.gender,
        spellbonuses: m.buffs.stats.clone(),
        invisible: m.invisible != 0,
        invisible_undead: m.invisible_undead != 0,
        see_invis_undead: m.see_invis_undead != 0,
        ..Mob::default()
    }
}

/// `Client::GetSkill`: the profile's value with the item skill modifier; 0 past the highest skill
pub(crate) fn client_skill(c: &Client, i: usize) -> u16 {
    if i > HIGHEST_SKILL {
        return 0;
    }
    let skills = c.pp.skills;
    let raw = u32::from(skills[i] as u16);
    c.vitals.item.modded_skill(i, raw).min(u32::from(u16::MAX)) as u16
}

/// An NPC's `GetSkill`: its class's cap at its level, except that its double attack and dual wield come from the
/// level (a bot's are the caps); 0 past the highest skill
pub(crate) fn npc_skill(n: &Npc, db: &CombatData, i: usize) -> u16 {
    if i > HIGHEST_SKILL {
        return 0;
    }
    let by_level = u16::from(n.level).min(50) * 5;
    match i {
        skill::DOUBLE_ATTACK if n.bot.is_none() => by_level,
        skill::DUAL_WIELD if n.bot.is_none() && n.level > 3 => by_level,
        _ => db.cap(n.class_, n.level, i),
    }
}

pub fn client_mob(c: &Client, db: &CombatData, rules: &Rules) -> Mob {
    let pp = &c.pp;
    let mut m = Mob {
        is_client: true,
        base_race: pp.race as u16,
        drakkin_heritage: pp.drakkin_heritage,
        deity: c.deity,
        sitting: c.combat.sitting(),
        berserk: c.combat.berserk,
        use_double_melee_round_dmg_bonus: c.combat.double_melee_round,
        gm: pp.gm,
        exp: pp.exp,
        current_hp: c.combat_hp(),
        max_hp: c.max_hp,
        current_mana: i64::from(pp.mana),
        aabonuses: c.aa.bonuses.clone(),
        per_aa: c.epp.perAA.min(100),
        char_id: c.character_id,
        extra_haste: c.extra_haste,
        pp: PpStats {
            str: pp.STR,
            sta: pp.STA,
            dex: pp.DEX,
            agi: pp.AGI,
            int: pp.INT,
            wis: pp.WIS,
            cha: pp.CHA,
        },
        ..mob_base(&c.mob)
    };
    let skills = pp.skills;
    // Client::CanHaveSkill: the class's cap at `Character:MaxLevel` (the berserker piercing swap is for clients older than RoF2 only)
    let max_level = rules.i("Character:MaxLevel").clamp(0, 255) as u8;
    for (i, &v) in skills.iter().take(HIGHEST_SKILL + 1).enumerate() {
        m.skill[i] = client_skill(c, i);
        // Client::HasSkill (client.cpp:3171-3187): `GetSkill(skill_id) > 0 && CanHaveSkill(skill_id)`. A skill at 0 is not had however
        // high the cap of the class is; a skill set by #setskill or a script on a class with no cap is not had either
        m.has_skill[i] = v != 0 && db.client_cap(c.class_, c.class_mask, max_level, i) > 0;
    }
    // `itembonuses` is what the last `Client::CalcBonuses` left (bonuses.cpp:63-64): an item that leaves the inventory
    // without one (RemoveDuplicateLore at zone-in, inventory.cpp:2795) still counts until the next
    let ib = &c.vitals.item;
    let f = rules.f();
    let r = &rules.formula;
    // the bonuses the formulas see are what a fork's adjustments leave
    let mut item = ib.to_stat_bonuses();
    // the worn effects of the equipment (`ApplySpellsBonuses` into the item bonuses)
    let worn = crate::spell_bonuses::BonusMob {
        level: i32::from(c.level),
        ..Default::default()
    };
    for fx in &c.vitals.worn_fx {
        crate::spell_bonuses::apply_spell_bonus(&mut item, &worn, fx);
    }
    f.adjust_item_bonuses(&m, r, &mut item);
    m.itembonuses = item;
    let mut aa = std::mem::take(&mut m.aabonuses);
    f.adjust_aa_bonuses(&m, r, &mut aa);
    m.aabonuses = aa;
    let mut spell = std::mem::take(&mut m.spellbonuses);
    f.adjust_spell_bonuses(&m, r, &mut spell);
    m.spellbonuses = spell;
    // Mob::ProcessItemCaps: the Sleeper's Tomb Avatar proc (2434) counts 100 of its ATK as item ATK (what the client
    // does), and the item ATK, worn effects included, is held to CalcItemATKCap
    if c.buffs
        .slots
        .iter()
        .flatten()
        .any(|b| b.row.spell_id == 2434)
    {
        m.itembonuses.atk += 100;
        m.spellbonuses.atk -= 100;
    }
    m.itembonuses.atk = m.itembonuses.atk.min(c.item_atk_cap(rules));
    m.itembonuses.more.spell_dmg = m
        .itembonuses
        .more
        .spell_dmg
        .min(rules.i("Character:ItemSpellDmgCap"));
    m.itembonuses.more.heal_amt = m
        .itembonuses
        .more
        .heal_amt
        .min(rules.i("Character:ItemHealAmtCap"));
    (m.heroic_str, m.heroic_agi, m.heroic_dex) = (ib.heroic[0], ib.heroic[3], ib.heroic[2]);
    m.weight = c.vitals.weight;
    m.intoxication = pp.intoxication as i32;
    m.current_mana = c.mana;
    m.current_endurance = c.endurance;
    // `Mob::GetATK()` (mob.h:611) is `ATK + itembonuses.ATK + spellbonuses.ATK`, and `Client::CalcATK` makes the `ATK` field
    // (client_mods.cpp:1440) the item, spell and AA attack and the leadership offense: the item and spell attack count twice
    // (the comment of `Mob::offense` says so), which the halving there makes once
    m.atk = m.itembonuses.atk
        + m.spellbonuses.atk
        + m.aabonuses.atk
        + c.lead_bonus.offense
        + m.itembonuses.atk
        + m.spellbonuses.atk;
    m.group_lead_hp = c.lead_bonus.hp;
    m.group_lead_mana = c.lead_bonus.mana;
    // EQ::ItemData::IsType2HWeapon
    m.two_hander = weapon(c, SLOT_PRIMARY).is_some_and(|i| matches!(i.item.ItemType, 1 | 4 | 35));
    m.two_hand_blunt = weapon(c, SLOT_PRIMARY).is_some_and(|i| i.item.ItemType == 4);
    if let Some(i) = weapon(c, SLOT_SECONDARY).filter(|i| i.item.ItemType == 8) {
        m.shield = true;
        m.has_shield_item = true;
        // GetItemArmorClass(true) and GetItemRecommendedLevel(true): the augments' armor class adds up and the
        // highest recommended level counts
        let augs: Vec<_> = (0..6).filter_map(|a| i.augment(a)).collect();
        m.shield_item = eq_formulas::mob::ShieldItem {
            ac: i.item.AC + augs.iter().map(|a| a.item.AC).sum::<i32>(),
            rec_level: augs
                .iter()
                .map(|a| i32::from(a.item.RecLevel))
                .fold(i32::from(i.item.RecLevel), i32::max),
        };
    } else if weapon(c, SLOT_SECONDARY).is_none()
        && c.bonus_items
            .iter()
            .any(|(slot, i)| i32::from(*slot) == SLOT_SECONDARY && i.item.ItemType == 8)
    {
        // a fork's virtual shield standing in for the empty secondary slot: the shield flag
        // (SetShieldEquipped, the passive block) but not the equipped shield's AC
        m.shield = true;
    }
    let r = &rules.formula;
    // Client::CalcBonuses: XPRate = 100 + spellbonuses.XPRateMod
    m.xp_rate = 100 + m.spellbonuses.xp_rate_mod;
    // Client::CalcResists: the racial bases, the class and level additions and every bonus
    {
        use eq_formulas::stats::ResistKind as K;
        m.mr = f.calc_resist(&m, K::Magic);
        m.fr = f.calc_resist(&m, K::Fire);
        m.cr = f.calc_resist(&m, K::Cold);
        m.dr = f.calc_resist(&m, K::Disease);
        m.pr = f.calc_resist(&m, K::Poison);
        m.corrup = f.calc_resist(&m, K::Corruption);
    }
    m.str = rules.f().calc_str(&m, r);
    m.sta = rules.f().calc_sta(&m, r);
    m.dex = rules.f().calc_dex(&m, r);
    m.agi = rules.f().calc_agi(&m, r);
    m.cha = rules.f().calc_cha(&m, r);
    m.int = rules.f().calc_int(&m, r);
    m.wis = rules.f().calc_wis(&m, r);
    let hp = rules.f().calc_max_hp(&m, r, &db.base).max.max(1);
    m.hp_ratio = m.current_hp as f32 * 100.0 / hp as f32;
    // `Client::CalcBonuses` calls `CalcAC()` before `CalcAGI()` (bonuses.cpp:77): the mitigation AC it caches reads the AGI
    // field of the calculation before (`ACSum`: `GetAGI() / 20`), so an item or a buff that changes AGI shows in the AC at
    // the next recalculation only
    let agi = m.agi;
    if c.vitals.ac_agi != 0 {
        m.agi = c.vitals.ac_agi;
    }
    m.mitigation_ac = rules.f().ac_sum(&m, r, false);
    m.agi = agi;
    m
}

/// An NPC's AA bonuses through the formulas' adjustment (its own frame: a `StatBonuses` is large and `npc_mob`
/// is on deep paths).
#[inline(never)]
fn npc_aa_bonuses(m: &mut Mob, aa: &crate::aa::ClientAa, rules: &Rules) {
    let mut b = aa.bonuses.clone();
    rules.f().adjust_aa_bonuses(m, &rules.formula, &mut b);
    m.aabonuses = b;
}

/// The owner bonuses a pet or a swarm pet carries.
fn owner_bonus(n: &Npc) -> Option<&crate::pets::PetOwnerBonus> {
    n.pet
        .as_ref()
        .map(|p| &p.owner_bonus)
        .or_else(|| n.swarm.as_ref().map(|s| &s.owner_bonus))
}

/// What `Bot::CalcBonuses` and `Bot::GetATK()` (bot.h:311) give a bot's blows: `ATK` (`CalcATK`: the item, spell and AA
/// ATK and the group's offense) plus the item and spell ATK again (the quirk upstream) plus 90% of the strength and the
/// Offense skill; `ProcessItemCaps` holds the item ATK, spell damage and heal amount to their caps; and the shield in
/// the secondary slot is what `ACSum` reads (`CastToBot()->GetBotItem(slotSecondary)`).
fn bot_atk(n: &Npc, m: &mut Mob, rules: &Rules) {
    let Some(b) = n.bot.as_deref() else { return };
    m.itembonuses.atk = m.itembonuses.atk.min(b.calc.item_atk_cap);
    m.itembonuses.more.spell_dmg = m
        .itembonuses
        .more
        .spell_dmg
        .min(rules.i("Character:ItemSpellDmgCap"));
    m.itembonuses.more.heal_amt = m
        .itembonuses
        .more
        .heal_amt
        .min(rules.i("Character:ItemHealAmtCap"));
    let offense = i32::from(m.skill[skill::OFFENSE]);
    m.atk = b.calc.atk + m.itembonuses.atk + m.spellbonuses.atk + (m.str + offense) * 9 / 10;
    if let Some(w) = b
        .worn
        .iter()
        .find(|w| w.slot == SLOT_SECONDARY as i16 && w.item.ItemType == 8)
    {
        m.shield = true;
        m.has_shield_item = true;
        // GetItemArmorClass(true) and GetItemRecommendedLevel(true): the augments' armor class adds up and the highest
        // recommended level counts
        let augs: Vec<_> = w
            .inst
            .as_deref()
            .map(|i| (0..6).filter_map(|a| i.augment(a)).collect())
            .unwrap_or_default();
        m.shield_item = eq_formulas::mob::ShieldItem {
            ac: w.item.AC + augs.iter().map(|a| a.item.AC).sum::<i32>(),
            rec_level: augs
                .iter()
                .map(|a| i32::from(a.item.RecLevel))
                .fold(i32::from(w.item.RecLevel), i32::max),
        };
    }
}

pub(crate) fn npc_mob(n: &Npc, db: &CombatData, rules: &Rules) -> Mob {
    let t = &n.npc_type.combat;
    let mut m = Mob {
        is_npc: true,
        // IsMerc(): the `IsOfClientBotMerc` branches of the formulas, the merc haste caps
        is_merc: n.merc.is_some(),
        ai_controlled: true,
        bodytype: n.bodytype,
        str: t.strength,
        sta: t.stamina,
        agi: t.agility,
        dex: t.dexterity,
        int: t.intelligence,
        wis: t.wisdom,
        // GetCHA() of an NPC is npc_types.cha: the charisma check of its charm, mez and fear (`ResistSpell`) reads it
        cha: t.charisma,
        atk: t.atk,
        ac: t.ac,
        accuracy_rating: t.accuracy,
        avoidance_rating: t.avoidance,
        mr: t.resists[0] + n.mob.buffs.stats.mr,
        fr: t.resists[1] + n.mob.buffs.stats.fr,
        cr: t.resists[2] + n.mob.buffs.stats.cr,
        pr: t.resists[3] + n.mob.buffs.stats.pr,
        dr: t.resists[4] + n.mob.buffs.stats.dr,
        corrup: t.resists[5] + n.mob.buffs.stats.corrup,
        phr: t.resists[6],
        heroic_strikethrough: t.heroic_strikethrough,
        // the NPC's attack speed counts in the haste formula as it did; Mob::extra_haste itself is `n.extra_haste`
        extra_haste: n.extra_haste + t.attack_speed as i32,
        hp_ratio: n.current_hp as f32 * 100.0 / n.max_hp.max(1) as f32,
        merchant_type: n.npc_type.merchanttype,
        enraged: n.combat.enraged,
        is_pet: n.is_pet(),
        // `IsTempPet()`: a swarm pet (PetOnSpawn, npc.cpp:2203)
        is_temp_pet: n.swarm.is_some(),
        pet_owner_client: n.pet.as_ref().is_some_and(|p| !p.owner_npc),
        pet_ac_bonus: owner_bonus(n).map_or(0, |b| b.ac),
        pet_atk_bonus: owner_bonus(n).map_or(0, |b| b.atk),
        pet_avoidance_bonus: owner_bonus(n).map_or(0, |b| b.avoidance),
        // a pet's (or a swarm pet's: `NPC::GetSwarmOwner`) owner bonuses for `TryPetCriticalHit`
        swarm_owner: n.swarm.as_ref().map_or(0, |s| s.owner),
        pet_crit_chance: owner_bonus(n).map_or(0, |b| b.crit_chance),
        pet_crit_dmg_pct_owner: owner_bonus(n).map_or(0, |b| b.crit_dmg_pct),
        kill_exp_mod: t.kill_exp_mod,
        primary_faction: db.primary_faction(t.faction),
        ..mob_base(&n.mob)
    };
    abilities_into(
        &n.npc_type.special_abilities,
        &mut m.special,
        &mut m.special_param,
    );
    for (i, v) in m.skill.iter_mut().take(HIGHEST_SKILL + 1).enumerate() {
        *v = npc_skill(n, db, i);
    }
    // the last TryDoubleMeleeRoundEffect of a bot (its second round's damage bonus)
    m.use_double_melee_round_dmg_bonus = n.bot.is_some() && n.combat.double_melee_round;
    // a bot's frenzy (`Bot::SetBerserkState`)
    m.berserk = n.bot.is_some() && n.combat.berserk;
    // `Bot::IsNPC()` is false and `IsBot()` true: the IsOfClientBot / IsOfClientBotMerc branches of the formulas
    m.is_bot = n.bot.is_some();
    // a merc's `GetSTR()` ... `GetCHA()` and its resists are the ones `Merc::CalcBonuses` leaves (the type's base, the
    // items and the buffs, not under 1), not the NPC row's
    if n.merc.is_some() {
        let c = crate::merc_calc::calc_stats(n, 0);
        [m.str, m.sta, m.agi, m.dex, m.int, m.wis, m.cha] =
            [c.str_, c.sta, c.agi, c.dex, c.int, c.wis, c.cha];
        [m.mr, m.fr, m.cr, m.pr, m.dr, m.corrup] = [c.mr, c.fr, c.cr, c.pr, c.dr, c.corrup];
    }
    // a bot's `GetSTR()` ... `GetCHA()` and its resists are the calculated ones (`Bot::CalcBonuses`: the class and race
    // base, the items, the buffs and the AAs, capped), not the NPC row's
    if let Some(b) = n.bot.as_deref() {
        let c = &b.calc;
        if c.stats != [0; 7] {
            [m.str, m.sta, m.agi, m.dex, m.int, m.wis, m.cha] = c.stats;
            // BotCalc order: MR FR DR PR CR Corrup
            [m.mr, m.fr, m.dr, m.pr, m.cr, m.corrup] = c.resists;
        }
    }
    // Bot::IsNPC() (bot.h:326)
    m.is_npc = n.bot.is_none();
    // what its equipment gives (`NPC::CalcBonuses`, cached by `refresh_npc_item_bonuses`)
    if let Some(b) = &n.item_bonuses {
        let mut item = (**b).clone();
        rules.f().adjust_item_bonuses(&m, &rules.formula, &mut item);
        m.itembonuses = item;
    }
    // the AA ranks a script gave it (`Mob::CalcAABonuses`)
    if let Some(aa) = &n.aa {
        npc_aa_bonuses(&mut m, aa, rules);
    }
    // an NPC's buff bonuses pass through the same adjustment as a client's
    let mut spell = std::mem::take(&mut m.spellbonuses);
    rules
        .f()
        .adjust_spell_bonuses(&m, &rules.formula, &mut spell);
    m.spellbonuses = spell;
    // `Bot::GetATK()`, once the bonuses are in
    bot_atk(n, &mut m, rules);
    m.mitigation_ac = rules.f().ac_sum(&m, &rules.formula, false);
    m
}

const MNK_DMG: [u8; 63] = [
    99, 4, 4, 4, 4, 5, 5, 5, 5, 5, 6, 6, 6, 6, 6, 7, 7, 7, 7, 7, 8, 8, 8, 8, 8, 9, 9, 9, 9, 9, 10,
    10, 10, 10, 10, 11, 11, 11, 11, 11, 12, 12, 12, 12, 12, 13, 13, 13, 13, 13, 14, 14, 14, 14, 14,
    14, 14, 14, 14, 14, 14, 14, 14,
];
const BST_DMG: [u8; 50] = [
    99, 4, 4, 4, 4, 4, 5, 5, 5, 5, 5, 5, 6, 6, 6, 6, 6, 6, 7, 7, 7, 7, 7, 7, 8, 8, 8, 8, 8, 8, 9,
    9, 9, 9, 9, 9, 10, 10, 10, 10, 10, 10, 11, 11, 11, 11, 11, 11, 12, 12,
];
const MNK_HUM_DELAY: [u8; 63] = [
    99, 35, 35, 35, 35, 35, 35, 35, 35, 35, 35, 35, 35, 35, 35, 35, 35, 35, 35, 35, 35, 35, 35, 35,
    35, 35, 35, 35, 34, 34, 34, 34, 33, 33, 33, 33, 32, 32, 32, 32, 31, 31, 31, 31, 30, 30, 30, 30,
    29, 29, 29, 29, 28, 28, 28, 28, 27, 27, 27, 27, 26, 24, 22,
];
const MNK_IKS_DELAY: [u8; 63] = [
    99, 35, 35, 35, 35, 35, 35, 35, 35, 35, 35, 35, 35, 35, 35, 35, 35, 35, 35, 35, 35, 35, 35, 35,
    35, 35, 35, 35, 35, 35, 34, 34, 34, 34, 34, 34, 33, 33, 33, 33, 33, 33, 32, 32, 32, 32, 32, 32,
    31, 31, 31, 31, 31, 31, 30, 30, 30, 30, 30, 30, 29, 25, 23,
];
const BST_DELAY: [u8; 74] = [
    99, 35, 35, 35, 35, 35, 35, 35, 35, 35, 35, 35, 35, 35, 35, 35, 35, 35, 35, 35, 35, 35, 35, 35,
    35, 35, 35, 35, 35, 34, 34, 34, 34, 34, 33, 33, 33, 33, 33, 32, 32, 32, 32, 32, 31, 31, 31, 31,
    31, 30, 30, 30, 30, 30, 29, 29, 29, 29, 29, 28, 28, 28, 28, 28, 27, 27, 27, 27, 27, 26, 26, 26,
    26, 26,
];

pub(crate) fn fist_damage(c: &Client, rules: &Rules) -> i64 {
    fist(c, rules).0
}

/// The NPC's `GetBaseDamage()`, `GetMinDamage()` and its configured (min, max) damage.
pub(crate) fn npc_damage_values(n: &Npc) -> (i64, i64, (u32, u32)) {
    let t = &n.npc_type.combat;
    if let Some((base, min)) = n.charm_damage {
        return (base, min, (t.min_damage, t.max_damage));
    }
    let low = t.min_damage.min(t.max_damage);
    let high = t.min_damage.max(t.max_damage);
    let base = (f64::from(high - low) / 1.9).round() as i64;
    let min = i64::from(low) - (base as f64 / 10.0).round() as i64;
    (base, min, (t.min_damage, t.max_damage))
}

pub(crate) fn fist(c: &Client, rules: &Rules) -> (i64, i32) {
    let epic = c.items.inv.get(12).is_some_and(|i| i.item.ID == 10652);
    fist_of(
        (c.class_, c.level, c.race),
        c.pp.skills[skill::HAND_TO_HAND] as i32,
        epic,
        rules,
    )
}

/// `Mob::GetHandToHandDamage` and `Mob::GetHandToHandDelay` of a (class, level, race) with the hand to hand skill and
/// whether it wears the monk epic (item 10652 in the hands slot): (damage, delay).
pub(crate) fn fist_of(
    (class_, level_, race): (u8, u8, u16),
    hth_skill: i32,
    epic: bool,
    rules: &Rules,
) -> (i64, i32) {
    if rules.b("Combat:UseRevampHandToHand") {
        let skill = hth_skill;
        let epic = if epic && level_ > 46 { 280 } else { 0 };
        let iksar = i32::from(epic == 0 && race == 128);
        return (
            i64::from(skill.max(epic) / 15 + 3),
            iksar - epic.min(skill) / 21 + 38,
        );
    }
    let level = usize::from(level_);
    match class_ {
        class::MONK if epic && level_ > 50 => (9, 16),
        class::MONK => {
            let delay = if race == 128 {
                MNK_IKS_DELAY.get(level).copied().unwrap_or(21)
            } else {
                MNK_HUM_DELAY.get(level).copied().unwrap_or(20)
            };
            (
                i64::from(MNK_DMG.get(level).copied().unwrap_or(15)),
                i32::from(delay),
            )
        }
        class::BEASTLORD => (
            i64::from(BST_DMG.get(level).copied().unwrap_or(13)),
            i32::from(BST_DELAY.get(level).copied().unwrap_or(25)),
        ),
        _ => (2, 35),
    }
}

/// The Hundred Hands part of `SetAttackTimer`: the hasted delay `ms` of a weapon of `units` grows by
/// the effect's tenth of a percent of itself (`Spells:Jun182014HundredHandsRevamp`) or of the raw delay.
pub(crate) fn hundred_hands_delay(units: i32, ms: u32, hh: i32, revamp: bool) -> u32 {
    if hh == 0 {
        return ms;
    }
    if revamp {
        (ms as f32 + (hh as f32 / 1000.0) * ms as f32).max(0.0) as u32
    } else {
        (ms as f32 + (hh as f32 / 100.0) * units as f32).max(0.0) as u32
    }
}

pub(crate) fn delay_ms(units: i32, haste: i32, min: i32) -> u32 {
    ((units as f32 / (haste.max(1) as f32 * 0.01)) as i32)
        .max(min)
        .max(1) as u32
}

#[cfg(test)]
pub(crate) fn resolve(
    f: &eq_formulas::DynFormulas,
    a: &mut Mob,
    d: &Mob,
    r: &eq_formulas::Rules,
    hit: DamageHitInfo,
    riposte: bool,
    rng: &mut impl EqRandom,
) -> (DamageHitInfo, Option<i32>) {
    resolve_with(f, a, d, r, hit, riposte, rng, &mut Vec::new(), None)
}

/// `resolve`, also collecting the defensive skills `AvoidDamage` asked a client to skill up.
#[allow(clippy::too_many_arguments)]
pub(crate) fn resolve_with(
    f: &eq_formulas::DynFormulas,
    a: &mut Mob,
    d: &Mob,
    r: &eq_formulas::Rules,
    hit: DamageHitInfo,
    riposte: bool,
    rng: &mut impl EqRandom,
    ups: &mut Vec<usize>,
    pen: Option<eq_formulas::combat::ArmorPen>,
) -> (DamageHitInfo, Option<i32>) {
    resolve_chance(f, a, d, r, hit, riposte, rng, ups, 0, pen)
}

/// `Combat:RogueBackstabHasteCorrection` (`Mob::RogueBackstab`): haste shortens the backstab timer by at most 2 s
/// (spell haste 1 s, worn haste 1 s) but the button's own cooldown follows spell haste only, so the accuracy is
/// scaled by the ratio of the two cooldowns.
pub(crate) fn backstab_haste_accuracy(
    f: &eq_formulas::DynFormulas,
    a: &Mob,
    r: &eq_formulas::Rules,
    tohit: i32,
) -> i32 {
    if f.haste(a, r, None) <= 100 {
        return tohit;
    }
    let sb = &a.spellbonuses;
    let haste_spell = sb.haste - sb.inhibitmelee + sb.hastetype2 + sb.hastetype3;
    let haste_worn = a.itembonuses.haste;
    let reduction_spell = haste_spell.min(100);
    let reduction_worn = (2.5 * f64::from(haste_worn.min(40))) as i32;
    let intended = i32::from((1000 - reduction_spell - reduction_worn) as i16);
    if intended == 0 || haste_spell == -100 {
        return tohit;
    }
    let actual = 100_000 / (100 + haste_spell);
    let adjust = actual * 1000 / intended;
    tohit * adjust / 1000
}

/// `resolve_with` with the `chance_mod` of `GetTotalToHit(skill, chance_mod)` (`DoMeleeSkillAttackDmg`).
#[allow(clippy::too_many_arguments)]
pub(crate) fn resolve_chance(
    f: &eq_formulas::DynFormulas,
    a: &mut Mob,
    d: &Mob,
    r: &eq_formulas::Rules,
    mut hit: DamageHitInfo,
    riposte: bool,
    rng: &mut impl EqRandom,
    ups: &mut Vec<usize>,
    chance_mod: i32,
    // the armor penetration of the attack options (an NPC's flurry or rampage)
    pen: Option<eq_formulas::combat::ArmorPen>,
) -> (DamageHitInfo, Option<i32>) {
    if hit.base_damage < 0 {
        hit.damage_done = DMG_INVULNERABLE;
        return (hit, None);
    }
    hit.offense = f.offense(a, r, hit.skill);
    hit.tohit = f.total_to_hit(a, r, hit.skill, chance_mod);
    if a.backstab_haste_correction && hit.skill == skill::BACKSTAB {
        hit.tohit = backstab_haste_accuracy(f, a, r, hit.tohit);
    }
    hit.damage_done = 1;
    if !(riposte && r.combat_use_live_riposte_mechanics)
        && f.avoid_damage(d, r, a, &mut hit, rng, &mut |s| ups.push(s))
    {
        // DoAttack (auto attack and the special attacks alike): a strike through bonus turns the avoided swing
        // into one that still rolls to hit
        let strike_through = a.itembonuses.strike_through
            + a.spellbonuses.strike_through
            + a.aabonuses.strike_through;
        if strike_through != 0 && rng.roll(strike_through) {
            hit.strike_through = true;
            hit.damage_done = 1;
        } else {
            return (hit, None);
        }
    }
    if !f.check_hit_chance(d, r, a, &hit, rng) {
        hit.damage_done = 0;
        return (hit, None);
    }
    f.melee_mitigation(d, r, a, &mut hit, pen.as_ref(), rng);
    if hit.damage_done <= 0 {
        return (hit, None);
    }
    f.apply_damage_table(a, r, &mut hit, rng);
    // LuaMod::CommonOutgoingHitSuccess: a Lua mod may take the rest of the hit over
    let mobs = [("self", &*a), ("other", d)];
    if r.mods
        .ignore("CommonOutgoingHitSuccess", &mobs, &[], Some(&mut hit))
        .is_some()
    {
        return (hit, None);
    }
    // CommonOutgoingHitSuccess: SPA 186 minimum, SPA 220 / 418 flat damage, SPA 185 / 459 / 482
    let skill = hit.skill;
    let extra_mincap = f.outgoing_archery_backstab(a, r, d, &mut hit, rng);
    let min_mod = hit.base_damage * i64::from(f.melee_min_damage_mod_se(a, skill)) / 100;
    hit.min_damage +=
        i64::from(f.skill_dmg_amt(a, skill)) + eq_formulas::combat::positional_dmg_amt(a);
    // shielding mod2: the defender's item shielding trims the flat damage
    let shielding = i64::from(d.itembonuses.more.melee_mitigation);
    if shielding != 0 {
        hit.min_damage -= hit.min_damage * shielding / 100;
    }
    f.apply_melee_damage_mods(a, d, skill, &mut hit.damage_done);
    let min_mod = min_mod.max(extra_mincap);
    if min_mod != 0 && hit.damage_done < min_mod {
        hit.damage_done = min_mod;
    }
    // a client's pet goes through TryPetCriticalHit inside try_critical_hit
    let stun = f.try_critical_hit(a, r, d, &mut hit, rng);
    hit.damage_done += hit.min_damage;
    // heroic STR (melee) and DEX (ranged, thrown) damage of a client's worn items
    if a.is_client {
        hit.heroic_extra = i64::from(if matches!(skill, skill::THROWING | skill::ARCHERY) {
            a.itembonuses.heroic_dex_ranged_damage
        } else {
            a.itembonuses.heroic_str_melee_damage
        });
        hit.damage_done += hit.heroic_extra;
    }
    (hit, stun)
}

/// `SkillDamageTypes[skill]` for the skills 1HBlunt through 2HPiercing (0..=77); every skill
/// outside that range reports hand to hand, as `CommonDamage` does (`a->type`).
pub(crate) fn damage_type(s: usize) -> u8 {
    match s {
        0 | 2 => 0,
        1 | 3 => 1,
        // the spell schools, instruments and singing
        4 | 5 | 12 | 14 | 18 | 24 | 41 | 49 | 54 | 70 => 0xe7,
        7 => 7,
        8 => 8,
        10 => 10,
        21 => 21,
        23 | 52 => 23,
        25 | 28 => 4,
        26 | 30 | 38 => 30,
        36 | 77 => 36,
        51 => 51,
        74 => 74,
        0..=77 => 0xff,
        _ => 4,
    }
}

/// `AppearanceType` (common/eq_constants.h), the types the client sends of itself
pub(crate) const APPEARANCE_INVISIBILITY: u16 = 3;
pub(crate) const APPEARANCE_SNEAK: u16 = 15;
pub(crate) const APPEARANCE_ANONYMOUS: u16 = 21;
pub(crate) const APPEARANCE_SPLIT: u16 = 28;
pub(crate) const APPEARANCE_SIZE: u16 = 29;
pub(crate) const APPEARANCE_GROUP_AUTO_CONSENT: u16 = 40;
pub(crate) const APPEARANCE_RAID_AUTO_CONSENT: u16 = 41;
pub(crate) const APPEARANCE_GUILD_AUTO_CONSENT: u16 = 42;
pub(crate) const APPEARANCE_SHOW_HELM: u16 = 43;
impl Server {
    pub(crate) fn melee_los(&self, a: Body, b: Body) -> bool {
        self.zone
            .as_ref()
            .and_then(|z| z.spawns.map.as_ref())
            .is_none_or(|map| {
                eq_map::map::check_los_fn(
                    map,
                    Vec3::new(a.pos[0], a.pos[1], a.pos[2]),
                    a.size,
                    Vec3::new(b.pos[0], b.pos[1], b.pos[2]),
                    b.size,
                )
            })
    }

    pub(crate) fn melee_range(&self, a: Body, b: Body, los: bool) -> bool {
        in_range(a, b, self.rules.r("Combat:HitBoxMod"), los)
    }

    pub(crate) fn handle_melee_target(&mut self, id: u16, op: eq_rof2::EmuOp, body: &[u8]) {
        let Ok(data) = <[u8; 4]>::try_from(body) else {
            return;
        };
        let target = u16::try_from(u32::from_le_bytes(data)).ok();
        // OP_TargetCommand: a mob that is invisible to the client cannot be targeted by command
        let invisible = target.is_some_and(|t| self.is_invisible_to(t, id));
        let c = &self.entity.clients[&id];
        let npc = target
            .and_then(|t| self.entity.npcs.get(&t))
            .filter(|n| n.targetable && !n.p_depop);
        let client = target
            .and_then(|t| self.entity.clients.get(&t))
            .filter(|c| c.spawned && !c.gm_hide_me);
        let target_body = npc.map(Body::from).or_else(|| client.map(Body::from));
        if op == OP_TargetCommand {
            let allowed = target_body.is_some_and(|b| {
                c.pp.gm != 0 || (!invisible && dist_squared(c.into(), b) <= 200.0 * 200.0)
            });
            let c = self.entity.clients.get_mut(&id).unwrap();
            if allowed {
                c.queue(op, body.to_vec());
            } else {
                // MessageString(Chat::Red, DONT_SEE_TARGET) first, then the reject
                c.message_string(crate::worldserver::chat::RED, 303);
                c.queue(
                    OP_TargetReject,
                    vec![0x2f, 1, 0, 0, 0x0d, 0, 0, 0, 0, 0, 0, 0],
                );
            }
            return;
        }
        let before = self.entity.clients[&id].combat.target;
        // EntityList::GetMob also finds corpses: they can be targeted (a rez, a loot window)
        let corpse = target.is_some_and(|t| self.entity.corpses.contains_key(&t));
        self.entity.clients.get_mut(&id).unwrap().combat.target =
            target.filter(|_| target_body.is_some() || corpse);
        // `Mob::SetTarget` returns at once for the target the mob has already (mob.cpp:5512-5514): no health bar, no raid
        // extended targets, no assist target for a client that targets what it targets
        let changed = self.entity.clients[&id].combat.target != before;
        if changed && let Some(n) = npc {
            let packet = mob_health(n.id, n.current_hp, n.max_hp);
            self.entity
                .clients
                .get_mut(&id)
                .unwrap()
                .queue(OP_MobHealth, packet);
        }
        self.target_hack_check(id);
        // the hack check may drop the target (a mob beyond the clip plane, an untargetable one): another change of target
        let changed = changed || self.entity.clients[&id].combat.target != before;
        self.client_target_set(id, changed);
        // Handle_OP_TargetMouse: the target's buffs, for a client that may see them
        if op == OP_TargetMouse
            && !self.client_ai_controlled(id)
            && let Some(t) = self.entity.clients[&id].combat.target
        {
            self.send_target_buffs(id, t);
        }
        // Mob::SetTarget: EVENT_TARGET_CHANGE when the target is another one (the script gets the new one, or nobody)
        let now = self.entity.clients[&id].combat.target;
        // Mob::SetTarget -> Mob::DisplayInfo: a GM's dev tools show the new target
        if now != before
            && let Some(t) = now
        {
            self.display_info(id, t);
        }
        if now != before
            && self
                .quests
                .as_ref()
                .is_some_and(|q| q.event_mentioned("target_change"))
        {
            let other = now.and_then(|t| self.mob_entref(t));
            self.quest_event_player_with(crate::quest::Event::TargetChange, id, "", None, other);
        }
        // Mob::SetTarget: `GetTarget()->SendHPUpdate(true)`: a client that is targeted (the client itself too) gets its own hit
        // points, and whoever targets it the health bar
        if now != before
            && let Some(t) = now.filter(|t| self.entity.clients.contains_key(t))
        {
            let health = self
                .entity
                .clients
                .get_mut(&t)
                .and_then(|c| c.send_hp_update(true));
            self.send_health_to_targeters(t, health);
        }
    }

    pub(crate) fn handle_auto_attack(&mut self, id: u16, body: &[u8]) {
        let [on, _, _, _] = body else { return };
        let controlled = self.client_ai_controlled(id);
        let Some(c) = self.entity.clients.get_mut(&id) else {
            return;
        };
        match on {
            // IsAIControlled: the flag changes, the attack timers do not
            0 if controlled => c.combat.auto_attack = false,
            // client_packet.cpp:3536: the flag and `auto_fire` only
            1 if controlled => {
                c.combat.auto_attack = true;
                c.combat.auto_fire = false;
            }
            0 => {
                c.combat.auto_attack = false;
                c.combat.timers.primary.disable();
                c.combat.ranged.disable();
                c.combat.timers.secondary.disable();
            }
            1 => {
                c.combat.auto_attack = true;
                c.combat.auto_fire = false;
                self.refresh_client_attack_timers(id);
            }
            _ => {}
        }
    }

    /// `Client::SetAttackTimer`: the primary and dual wield timers of the weapons (or the fist), hasted, with
    /// Hundred Hands and the minimum hasted delay
    pub(crate) fn refresh_client_attack_timers(&mut self, id: u16) {
        // the range slot of the same loop: a disabled ranged timer is switched on again
        if let Some(c) = self.entity.clients.get_mut(&id) {
            crate::special_attacks::reenable_ranged_timer(c, &self.combat_data, &self.rules);
        }
        self.refresh_melee_attack_timers(id);
    }

    /// `NPC::SetAttackTimer` (attack.cpp:6727) of an NPC whose hands already run: a haste or slow that lands or fades
    /// (`Mob::CalcBonuses`, bonuses.cpp:37) changes the round that is running and the ones after it, without restarting the
    /// clock. A new target (npc.cpp:541), a charm that starts or ends, an item put on and `ModifyNPCStat` do so before the
    /// next round (`AttackTimers::timed_for`). A hand that has not run yet takes its delay in `npc_melee_tick`; bots and mercs
    /// have their own.
    pub(crate) fn refresh_npc_attack_timers(&mut self, id: u16) {
        let Some(n) =
            self.entity.npcs.get(&id).filter(|n| {
                n.bot.is_none() && n.merc.is_none() && n.combat.timers.primary.enabled()
            })
        else {
            return;
        };
        let m = npc_mob(n, &self.combat_data, &self.rules);
        let delay = self.hasted_delay(
            &m,
            self.haste_owner_level(id),
            n.npc_type.combat.attack_delay as i32,
        );
        let t = &mut self.entity.npcs.get_mut(&id).unwrap().combat.timers;
        t.primary.set_trigger(delay, true, true);
        if t.secondary.enabled() {
            t.secondary.set_trigger(delay, true, true);
        }
    }

    /// The owner whose level caps the haste in `Mob::GetHaste` (mob.cpp:5463): a pet's, a charmed NPC's or a swarm pet's
    pub(crate) fn haste_owner_level(&self, id: u16) -> Option<u8> {
        let n = self.entity.npcs.get(&id).filter(|n| n.bot.is_none())?;
        let owner = Self::owner_of_npc(n)?;
        Some(match self.entity.clients.get(&owner) {
            Some(c) => c.level,
            None => self.entity.npcs.get(&owner)?.level,
        })
    }

    /// The swing time of `units` of delay for this mob: hasted, with Hundred Hands, at least Combat:MinHastedDelay
    fn hasted_delay(&self, m: &Mob, owner_level: Option<u8>, units: i32) -> u32 {
        let haste = self.rules.f().haste(m, &self.rules.formula, owner_level);
        hundred_hands_delay(
            units,
            delay_ms(units, haste, 1),
            m.itembonuses.hundred_hands + m.spellbonuses.hundred_hands,
            self.rules.b("Spells:Jun182014HundredHandsRevamp"),
        )
        .max(self.rules.i("Combat:MinHastedDelay").max(1) as u32)
    }

    /// `refresh_client_attack_timers` without the range slot: the Lua `SetExtraHaste` keeps the refresh of the melee timers, but
    /// upstream (mob.cpp:8521) calls no `SetAttackTimer`, so it does not switch a disabled ranged timer on
    pub(crate) fn refresh_melee_attack_timers(&mut self, id: u16) {
        let Some(c) = self
            .entity
            .clients
            .get_mut(&id)
            .filter(|c| c.combat.auto_attack)
        else {
            return;
        };
        let m = client_mob(c, &self.combat_data, &self.rules);
        let haste = self.rules.f().client_calc_haste(&m, &self.rules.formula);
        let min = self.rules.i("Combat:MinHastedDelay").max(1) as u32;
        let fist_delay = fist(c, &self.rules).1;
        let hh = m.itembonuses.hundred_hands + m.spellbonuses.hundred_hands;
        let revamp = self.rules.b("Spells:Jun182014HundredHandsRevamp");
        let speed = |hand| {
            let units = 100
                * crate::special_attacks::timed_item(c, hand as i16)
                    .map_or(fist_delay, |w| i32::from(w.item.Delay));
            hundred_hands_delay(units, delay_ms(units, haste, 1), hh, revamp)
        };
        let primary = speed(SLOT_PRIMARY);
        let secondary = speed(SLOT_SECONDARY);
        let dual = can_dual_wield(c, &self.combat_data, &self.rules);
        c.combat.same_delay_wield = u8::from(dual && primary == secondary);
        // Client::SetAttackTimer (attack.cpp:6625): the primary timer is switched on first (4000), so its own pass
        // never re-initialises it; the clock is not restarted, so the first swing after /autoattack comes at once when
        // the timer's time is up (it is, since it was made in the zone: 2000 ms, then the delay of the last swing)
        c.combat.timers.primary.set_trigger(4000, true, false);
        c.combat
            .timers
            .primary
            .set_trigger(primary.max(min), false, false);
        if dual {
            let t = &mut c.combat.timers.secondary;
            let reinit = !t.enabled();
            t.set_trigger(secondary.max(min), reinit, reinit);
        } else {
            c.combat.timers.secondary.disable();
        }
    }

    /// `Client::Handle_OP_SpawnAppearance`: what the client says of its own appearance (stand, sit, /anon,
    /// /afk, /autosplit, the helm, the corpse consents, an invisibility or a sneak it dropped).
    pub(crate) fn handle_spawn_appearance(&mut self, id: u16, body: &[u8]) {
        use crate::structs::emu::SpawnAppearance_Struct;
        if body.len() != size_of::<SpawnAppearance_Struct>() {
            return;
        }
        let Some(a) = crate::pod::read::<SpawnAppearance_Struct>(body) else {
            return;
        };
        let (ty, parameter) = ({ a.r#type }, { a.parameter });
        // cheat_manager.ProcessSpawnApperance comes before the look at the spawn id
        if let Some(c) = self.cl(id) {
            c.cheat
                .process_spawn_appearance(ty, parameter, crate::timer::current_time());
        }
        if a.spawn_id != id {
            return;
        }
        let relay = |s: &mut Self| {
            s.entity
                .queue_clients(Some(id), true, OP_SpawnAppearance, body);
        };
        match ty {
            // the client dropped its invisibility or its hide (a parameter other than 0 is the server's to
            // say)
            APPEARANCE_INVISIBILITY => {
                if parameter != 0 {
                    return;
                }
                if let Some(m) = self.entity.mob_mut(id) {
                    // Mob::ZeroInvisibleVars(T_INVISIBLE)
                    (m.invisible, m.nobuff_invisible) = (0, 0); // ZeroInvisibleVars(T_INVISIBLE)
                }
                if let Some(c) = self.cl(id) {
                    c.combat.hidden = false;
                    c.combat.improved_hidden = false;
                }
                relay(self);
            }
            crate::npc::APPEARANCE_ANIMATION => self.animation_appearance(id, parameter, body),
            APPEARANCE_ANONYMOUS => {
                let Some(c) = self.cl(id) else { return };
                if !c.anon_toggle_timer.check() {
                    return;
                }
                c.pp.anon = match parameter {
                    0 => 0,
                    1 => 1,
                    2 | 3 => 2, // roleplay, or anonymous and roleplay
                    _ => return,
                };
                relay(self);
                self.client_update_who(id, 0);
            }
            crate::afk::APPEARANCE_AFK => self.afk_appearance(id, parameter),
            APPEARANCE_SPLIT => {
                if let Some(c) = self.cl(id) {
                    c.pp.autosplit = u32::from(parameter == 1);
                }
            }
            APPEARANCE_SNEAK => {
                if !self.cl(id).is_some_and(|c| c.combat.sneaking) {
                    return;
                }
                if parameter != 0 {
                    const SKILL_SNEAK: usize = 42;
                    if !self.has_skill(id, SKILL_SNEAK) {
                        self.pe_possible_hack(
                            id,
                            &format!(
                                "Player sent OP_SpawnAppearance with AppearanceType::Sneak [{parameter}]"
                            ),
                        );
                    }
                    return;
                }
                if let Some(c) = self.cl(id) {
                    c.combat.sneaking = false;
                }
                relay(self);
            }
            APPEARANCE_SIZE => self.pe_possible_hack(
                id,
                &format!("Player sent OP_SpawnAppearance with AppearanceType::Size [{parameter}]"),
            ),
            APPEARANCE_SHOW_HELM => {
                let Some(c) = self.cl(id) else { return };
                if c.helm_toggle_timer.check() {
                    c.pp.showhelm = u32::from(parameter == 1);
                    relay(self);
                }
            }
            APPEARANCE_GROUP_AUTO_CONSENT
            | APPEARANCE_RAID_AUTO_CONSENT
            | APPEARANCE_GUILD_AUTO_CONSENT => {
                let Some(c) = self.cl(id) else { return };
                let on = u8::from(parameter == 1);
                let grant = match ty {
                    APPEARANCE_GROUP_AUTO_CONSENT => {
                        c.pp.groupAutoconsent = on;
                        "Group"
                    }
                    APPEARANCE_RAID_AUTO_CONSENT => {
                        c.pp.raidAutoconsent = on;
                        "Raid"
                    }
                    _ => {
                        c.pp.guildAutoconsent = on;
                        "Guild"
                    }
                };
                self.consent_corpses(id, grant, parameter != 1);
            }
            // light, fly mode, health: the server tells these, the client does not
            _ => {}
        }
    }

    /// The animation case of `Handle_OP_SpawnAppearance`: stand (100), loot (105), sit (110), crouch (111),
    /// lie (115, a feign death too).
    fn animation_appearance(&mut self, id: u16, parameter: u32, body: &[u8]) {
        use crate::npc::{EA_CROUCHING, EA_DEAD, EA_LOOTING, EA_SITTING, EA_STANDING};
        let appearance = match parameter {
            100 => EA_STANDING,
            105 => EA_LOOTING,
            110 => EA_SITTING,
            111 => EA_CROUCHING,
            115 => EA_DEAD,
            _ => return,
        };
        if self.client_ai_controlled(id) {
            return;
        }
        let Some(c) = self.entity.clients.get_mut(&id) else {
            return;
        };
        if c.combat.dead {
            return;
        }
        if parameter == 110 {
            c.vitals.tm_sitting = crate::timer::current_time(); // tmSitting
        }
        c.combat.client_action(appearance);
        if parameter == 100 {
            c.camp_timer.disable();
            c.bot_camp_timer.disable();
        }
        // sitting down or crouching breaks a cast that is not a bard's song (UseBardSpellLogic), lying down
        // breaks any; with no cast in the air a pulsing song ends without a word (InterruptSpell in song mode)
        if matches!(parameter, 110 | 111 | 115) {
            // Mob::UseBardSpellLogic: a bard's song from a gem
            let bard_cast = parameter != 115
                && c.class_ == 8
                && c.casting
                    .active
                    .as_ref()
                    .is_some_and(|a| a.slot <= 12 && crate::bard::is_bard_song(&a.spell));
            if c.casting.active.is_some() {
                if !bard_cast {
                    self.interrupt_active_spell(id);
                }
            } else {
                self.end_song(id, false);
            }
        }
        if matches!(parameter, 100 | 110) {
            self.bind_wound_cancel(id);
        }
        // standing, sitting, crouching or looting ends a feign (lying, 115, is the feign itself)
        if parameter != 115 {
            self.set_feigned(id, false);
        }
        if parameter == 110 {
            self.fade_sit_modifier_buffs(id);
        }
        self.entity
            .queue_clients(Some(id), true, OP_SpawnAppearance, body);
    }

    pub(crate) async fn client_melee_tick(&mut self, id: u16) {
        if !self.zone.as_ref().is_some_and(|z| z.can_combat) {
            return;
        }
        let Some(c) = self.entity.clients.get_mut(&id) else {
            return;
        };
        let Some(target) = c.combat.target.filter(|_| {
            c.in_zone()
                && !c.combat.feigned
                // client_process.cpp:337
                && c.combat.appearance != crate::npc::EA_DEAD
                && c.combat.auto_attack
                // a bard sings and swings; anything else being cast stops the attack
                && c
                    .casting
                    .active
                    .as_ref()
                    .is_none_or(|a| crate::bard::is_bard_song(&a.spell))
                && !c.combat.dead
                && c.combat_hp() >= 0
                && !(c.combat.stun.active() || c.buffs.mezzed || c.buffs.feared)
                // Mob::IsMeleeDisabled (Lua SetDisableMelee): may_use_attacks of Client::Process
                && !c.combat.melee_disabled
                // a ranged timer still running: no melee (`ranged_timer.Enabled() && !ranged_timer.Check(false)`)
                && !c.combat.ranged.is_active()
        }) else {
            return;
        };
        let main = c.combat.timers.primary.check();
        let off =
            can_dual_wield(c, &self.combat_data, &self.rules) && c.combat.timers.secondary.check();
        if !main && !off {
            return;
        }
        // Client::Process: auto attack on oneself says TRY_ATTACKING_SOMEONE with every primary tick, and swings at nothing
        if target == id {
            if main && let Some(c) = self.entity.clients.get_mut(&id) {
                c.message_string(303, 12696); // Chat::TooFarAway
            }
            return;
        }
        // Client::Process asks in this order (client_process.cpp:430-439): CombatRange (TARGET_TOO_FAR, said whatever the target is),
        // then LOS and facing, then `GetHP() > -10 && IsAttackAllowed`
        // (a corpse the player targets is told TARGET_TOO_FAR when out of reach: it is no `combat_body`, but `CombatRange` asks first)
        let Some(b) = self.combat_body_or_corpse(target) else {
            return;
        };
        let c = &self.entity.clients[&id];
        let a = c.into();
        let los = self.melee_los(a, b);
        if !self.melee_range(a, b, los) {
            if main && let Some(c) = self.entity.clients.get_mut(&id) {
                c.message_string(303, 124); // Chat::TooFarAway, TARGET_TOO_FAR
            }
            return;
        }
        if !los || !is_facing(a, b) {
            return;
        }
        // an NPC, or another player (PvP: the flag or a duel, `attack_allowed`)
        // (the `n.targetable` requirement is not `IsAttackAllowed`'s, and predates this order)
        let npc_ok = self
            .entity
            .npcs
            .get(&target)
            .is_some_and(|n| !n.p_depop && n.targetable);
        let client_ok = self
            .entity
            .clients
            .get(&target)
            .is_some_and(Self::client_target_ok);
        if !(npc_ok || client_ok) || !self.attack_allowed(id, target) {
            return;
        }
        // DIVINE_AURA_NO_ATK comes from `Mob::Attack` (attack.cpp:1589-1592), once the checks above have passed
        // shortcut: C++ says it for every `Attack` call, after the defensive procs and with the dual wield and double attack rolls still
        // drawn; here it ends the tick once, before them. Upgrade by porting it into the swing
        if let Some(c) = self.entity.clients.get_mut(&id)
            && c.buffs.divine_aura
            && !c.get_gm()
        {
            c.message_string(crate::worldserver::chat::DEFAULT_TEXT, 12695);
            return;
        }
        // TryCombatProcs and TriggerDefensiveProcs of the primary hand with every primary tick; the off hand's
        // TryCombatProcs come below, once its dual wield check passed (Client::Process)
        // (the target as the skill-ups of this tick see it, whatever the procs and swings do to it: the C++ mob outlives its death
        // and the rounds go on, client_process.cpp:441-489)
        let against = self.skill_target(target);
        if main {
            Box::pin(self.client_hand_procs(id, target, SLOT_PRIMARY)).await;
        }
        // a defensive proc may have killed the attacker: no swing from the dead, and after a death that
        // leaves a corpse the client is no longer under this id (the corpse has it)
        let Some(c) = self.entity.clients.get(&id).filter(|c| !c.combat.dead) else {
            return;
        };
        // boxed: it lives across the swings, and this future is made for every client on every pass
        let mut m = Box::new(client_mob(c, &self.combat_data, &self.rules));
        if main {
            Box::pin(self.client_attack_rounds(id, target, &mut m, &against)).await;
            // Mob::TryDoubleMeleeRoundEffect (SE 471): a chance of a second round, with its damage mod
            let chance = m.itembonuses.more.double_melee_round[0]
                + m.aabonuses.more.double_melee_round[0]
                + m.spellbonuses.more.double_melee_round[0];
            let twice = chance != 0 && self.roll_percent(i64::from(chance));
            if let Some(c) = self.entity.clients.get_mut(&id) {
                c.combat.double_melee_round = twice;
            }
            if twice {
                Box::pin(self.client_attack_rounds(id, target, &mut m, &against)).await;
            }
            // the Rampage AA / SE_AEMelee timer: an area attack with every round
            if self
                .entity
                .clients
                .get_mut(&id)
                .is_some_and(|c| c.combat.aa_rampage.active())
            {
                Box::pin(self.ae_attack(id, 40.0, SLOT_PRIMARY, 0, false, 1)).await;
            }
        }
        // Client::Process: every off hand tick tries to raise Dual Wield (against the target, -10) before the
        // dual wield check; a pass runs the hand's combat procs (no defensive procs) and its rounds. The whole block needs
        // `auto_attack_target->GetHP() > -10` (client_process.cpp:484): a player the primary round killed sits at -500
        // (`CommonDamage`, attack.cpp:4282), so it has no try, no roll and no swing; an NPC is at 0 after `NPC::Death`, which passes.
        let off = off
            && self.off_hand_target_alive(&against, target)
            && self.melee_target_still_valid(id, target);
        if off && self.check_increase_skill_target(id, skill::DUAL_WIELD, &against, -10) {
            self.refresh_skill_of(id, &mut m, skill::DUAL_WIELD);
        }
        if off
            && self.rules.f().client_check_dual_wield(
                &m,
                &mut FormulaRandom(self.zone.as_mut().unwrap().spawns.random.as_mut()),
            )
        {
            let wpn = self
                .entity
                .clients
                .get(&id)
                .and_then(|c| c.items.inv.get(SLOT_SECONDARY as i16).cloned());
            Box::pin(self.try_combat_procs(id, target, SLOT_SECONDARY, wpn)).await;
            Box::pin(self.client_attack_rounds_hand(id, target, &mut m, &against, SLOT_SECONDARY))
                .await;
        }
    }

    /// The off hand block asks again, after the primary rounds, what the primary block asked (client_process.cpp:475-489): CombatRange,
    /// LOS and facing, and `IsAttackAllowed` (the hit points are `off_hand_target_alive`), with no message. A target that is gone (an
    /// NPC the rounds killed: the C++ mob outlives its death where it stood) passes, and the off hand's tries after a kill go on.
    /// shortcut: C++ reads the `los_status` and `los_status_facing` the primary block (client_process.cpp:412-427) or OP_AutoAttack
    /// (client_packet.cpp:3549-3550) cached; Rust works them out again, which differs only where the attacker or the target moved
    /// since, and then for the better.
    pub(crate) fn melee_target_still_valid(&self, id: u16, target: u16) -> bool {
        let Some(b) = self.combat_body(target) else {
            return true;
        };
        // (an attacker that is gone has died: `Client::Death` only sets `dead` (attack.cpp:1907) and the off hand block has no such
        // check, client_process.cpp:468-486, so the off hand's dual wield roll is still drawn)
        let Some(c) = self.entity.clients.get(&id) else {
            return true;
        };
        let a = c.into();
        let los = self.melee_los(a, b);
        self.melee_range(a, b, los)
            && los
            && is_facing(a, b)
            && self.attack_allowed_rules(id, target)
    }

    /// A player as the target of a melee tick: in the zone and alive, with `GetHP() > -10` (client_process.cpp:439: a player a delayed
    /// death keeps at -10 or less takes no round). A player at -1..-10 is neither dead nor `HasDied` (-11 by default) and can be hit by
    /// anything else; only the auto attack stops at -10.
    pub(crate) fn client_target_ok(t: &Client) -> bool {
        t.in_zone() && !t.combat.dead && !t.zoning && t.combat_hp() > -10
    }

    /// The `auto_attack_target->GetHP() > -10` of the off hand block (client_process.cpp:484) for the target seen at the start of the tick: a
    /// player must be a live client with its hit points above -10 (a client that is gone has its corpse under its id: it died);
    /// whatever else was seen (an NPC, at 0 once dead) passes.
    pub(crate) fn off_hand_target_alive(&self, against: &SkillTarget, target: u16) -> bool {
        !matches!(against, SkillTarget::SeenClient)
            || self
                .entity
                .clients
                .get(&target)
                .is_some_and(|t| t.combat_hp() > -10)
    }

    /// `Client::DoAttackRounds` for the primary hand (the double attack, the triple attack and flurry): one
    /// swing, then the extra ones the skills and bonuses give, the extra attack chance bonuses included.
    pub(crate) async fn client_attack_rounds(
        &mut self,
        id: u16,
        target: u16,
        m: &mut Mob,
        against: &SkillTarget,
    ) {
        Box::pin(self.client_attack_rounds_hand(id, target, m, against, SLOT_PRIMARY)).await;
    }

    /// `Client::DoAttackRounds(target, hand)` (attack.cpp:6772-6847): a swing with `hand`, the double attack (the off hand needs 150
    /// skill or a GiveDoubleAttack bonus), then the extra attack chances of the hand; the triple attack and the flurry come with
    /// the primary hand only.
    pub(crate) async fn client_attack_rounds_hand(
        &mut self,
        id: u16,
        target: u16,
        m: &mut Mob,
        against: &SkillTarget,
        hand: i32,
    ) {
        Box::pin(self.melee_swing(id, target, hand)).await;
        if self.client_double_attack_round(id, against, m, hand == SLOT_SECONDARY) {
            Box::pin(self.melee_swing(id, target, hand)).await;
            // ExtraAttackChance (a two hander), ExtraAttackChancePrimary or ExtraAttackChanceSecondary: a chance of more swings
            let which = if hand == SLOT_SECONDARY {
                Some(2)
            } else if hand == SLOT_PRIMARY {
                Some(if m.two_hander { 0 } else { 1 })
            } else {
                None
            };
            if let Some(which) = which {
                let (chance, atks) = extra_attacks(m, which);
                if chance != 0 && self.roll_percent(i64::from(chance)) {
                    for _ in 0..atks {
                        Box::pin(self.melee_swing(id, target, hand)).await;
                    }
                }
            }
            if hand == SLOT_PRIMARY && self.client_triple_attack_round(id, against, m) {
                Box::pin(self.melee_swing(id, target, SLOT_PRIMARY)).await;
                // Flurry (SE 279): up to two more swings, each rolled on the chance
                let flurry = m.spellbonuses.flurry_chance
                    + m.itembonuses.flurry_chance
                    + m.aabonuses.flurry_chance;
                if flurry != 0 && self.roll_percent(i64::from(flurry)) {
                    Box::pin(self.melee_swing(id, target, SLOT_PRIMARY)).await;
                    if self.roll_percent(i64::from(flurry)) {
                        Box::pin(self.melee_swing(id, target, SLOT_PRIMARY)).await;
                    }
                    if let Some(c) = self.entity.clients.get_mut(&id) {
                        // Chat::NPCFlurry, YOU_FLURRY
                        c.message_string(305, 128);
                    }
                }
            }
        }
    }

    /// `Mob::MeleeLifeTap`: SE 178 and 45 heal the attacker by a percent of the damage it did (a negative
    /// value hurts it).
    pub(crate) async fn melee_life_tap(&mut self, id: u16, damage: i64) {
        let Some(m) = self.entity.mob_ref(id) else {
            return;
        };
        // Mob::MeleeLifeTap (mob.cpp:6850): spell + AA bonuses (the worn items' are not read here)
        let aa = self.entity.clients.get(&id).map_or(0, |c| {
            c.aa.bonuses
                .melee_lifetap
                .saturating_add(c.aa.bonuses.vampirism)
        });
        let tap = m
            .buffs
            .stats
            .melee_lifetap
            .saturating_add(m.buffs.stats.vampirism)
            .saturating_add(aa);
        if tap == 0 || damage <= 0 {
            return;
        }
        let amount = (damage as f32 * (tap as f32 / 100.0)) as i64;
        if amount < 0 {
            // `Damage(this, -amount, 0, SkillEvocation, false)`: a hit of no spell
            Box::pin(self.self_damage(id, amount.saturating_neg())).await;
        } else {
            Box::pin(self.spell_hit_points(id, id, amount, 0, false)).await;
        }
    }

    /// `m` after a skill-up: the skill and whether the client has it, as the client has them now (the combat code reads a mob made
    /// before the raise, where C++ reads `GetSkill` again).
    fn refresh_skill_of(&self, id: u16, m: &mut Mob, s: usize) {
        if let Some(c) = self.entity.clients.get(&id) {
            let fresh = client_mob(c, &self.combat_data, &self.rules);
            m.skill[s] = fresh.skill[s];
            m.has_skill[s] = fresh.has_skill[s];
        }
    }

    /// The double attack of `Client::DoAttackRounds` (attack.cpp:6774-6790): a class that can double attack tries to raise Double
    /// Attack against the target (-10), then rolls the chance. The off hand needs 150 skill or any GiveDoubleAttack bonus first;
    /// without it the class cannot double attack there, and nothing is tried or rolled.
    pub(crate) fn client_double_attack_round(
        &mut self,
        id: u16,
        against: &SkillTarget,
        m: &mut Mob,
        off_hand: bool,
    ) -> bool {
        let give = m
            .aabonuses
            .give_double_attack
            .wrapping_add(m.spellbonuses.give_double_attack)
            .wrapping_add(m.itembonuses.give_double_attack);
        let can = self.rules.f().can_this_class_double_attack(m)
            && (!off_hand || m.get_skill(skill::DOUBLE_ATTACK) > 149 || give > 0);
        if !can {
            return false;
        }
        // CheckDoubleAttack reads the skill as the raise left it (`GetSkill`, attack.cpp:3927): so does the roll here
        if self.check_increase_skill_target(id, skill::DOUBLE_ATTACK, against, -10) {
            self.refresh_skill_of(id, m, skill::DOUBLE_ATTACK);
        }
        self.rules.f().client_check_double_attack(
            m,
            &self.rules.formula,
            &mut FormulaRandom(self.zone.as_mut().unwrap().spawns.random.as_mut()),
        )
    }

    /// The triple attack of `Client::DoAttackRounds` (attack.cpp:6828-6834), after a double attack: a class that can triple attack
    /// (`Mob::CanThisClassTripleAttack`: classic level 60 war/rng/mnk/ber, else the triple attack skill) tries to raise Triple
    /// Attack against the target (-10) unless `Combat:ClassicTripleAttack`, then rolls the chance.
    pub(crate) fn client_triple_attack_round(
        &mut self,
        id: u16,
        against: &SkillTarget,
        m: &mut Mob,
    ) -> bool {
        let classic = self.rules.b("Combat:ClassicTripleAttack");
        let can = if classic {
            m.level >= 60
                && matches!(
                    m.class,
                    class::WARRIOR | class::RANGER | class::MONK | class::BERSERKER
                )
        } else {
            m.has_skill[skill::TRIPLE_ATTACK]
        };
        if !can {
            return false;
        }
        if !classic && self.check_increase_skill_target(id, skill::TRIPLE_ATTACK, against, -10) {
            self.refresh_skill_of(id, m, skill::TRIPLE_ATTACK);
        }
        self.rules.f().client_check_triple_attack(
            m,
            &self.rules.formula,
            &mut FormulaRandom(self.zone.as_mut().unwrap().spawns.random.as_mut()),
        )
    }

    pub(crate) async fn npc_melee_tick(&mut self, id: u16) {
        // Mob::AI_Process: `if (IsCasting()) return;` (mob_ai.cpp:973): no swing, class attack or shot in the middle of a cast
        if self
            .entity
            .npcs
            .get(&id)
            .is_some_and(|n| n.bot.is_none() && n.mob.casting.is_casting())
        {
            return;
        }
        // AI_Process: a pet whose target is mezzed lets it be (CANNOT_WAKE to a player owner) and drops its hate
        if let Some((owner, target)) = self
            .entity
            .npcs
            .get(&id)
            .and_then(|n| Some((n.pet.as_ref()?.owner, n.combat.target?)))
            && self.entity.mob_ref(target).is_some_and(|m| m.buffs.mezzed)
        {
            let (pn, tn) = (self.clean_name(id), self.clean_name(target));
            if let Some(c) = self.entity.clients.get_mut(&owner) {
                c.message_string_args(
                    crate::pets::NPC_QUEST_SAY,
                    crate::pets::sid::CANNOT_WAKE,
                    &[&pn, &tn],
                );
            }
            if let Some(n) = self.entity.npcs.get_mut(&id) {
                n.combat.hate.remove(target);
                // the next AI pass fights the new top of the list, if any
                n.combat.target = n.combat.hate.target();
            }
            return;
        }
        // NPC::SetTarget (npc.cpp:541): a target dropped and taken again counts as a new one (unless both happen
        // between two passes)
        if let Some(n) = self.entity.npcs.get_mut(&id) {
            let target = n.combat.target;
            if std::mem::replace(&mut n.combat.timers.timed_for, target) != target
                && target.is_some()
            {
                self.refresh_npc_attack_timers(id);
            }
        }
        let Some(z) = self.zone.as_mut().filter(|z| z.can_combat) else {
            return;
        };
        let Some(target) = self
            .entity
            .npcs
            .get(&id)
            .filter(|n| !n.p_depop && n.spawned)
            .and_then(|n| n.combat.target)
        else {
            return;
        };
        // the target is a client, or (a pet's fight, or a fight with a pet) another NPC
        let b: Body = if let Some(c) = self.entity.clients.get(&target) {
            if !(c.in_zone() && !c.combat.dead && !c.zoning) {
                return;
            }
            c.into()
        } else if let Some(t) = self
            .entity
            .npcs
            .get(&target)
            .filter(|t| t.id != id && !t.p_depop && t.spawned && t.current_hp > 0)
        {
            t.into()
        } else {
            return;
        };
        let Some(n) = self.entity.npcs.get_mut(&id) else {
            return;
        };
        // a stopped, regrouping or feigning pet does not fight
        if n.pet
            .as_ref()
            .is_some_and(|p| p.stop || p.regroup || p.feigned)
        {
            return;
        }
        // a merc swings in Merc::AI_Process (merc_combat.rs)
        if n.merc.is_some() {
            return;
        }
        let a: Body = (&*n).into();
        let los = z.spawns.map.is_none()
            || crate::movement::check_los_fn(
                z.spawns.map.as_ref(),
                n,
                b.pos[0],
                b.pos[1],
                b.pos[2],
                b.size,
            );
        let reach = in_range(a, b, self.rules.r("Combat:HitBoxMod"), los);
        // AI_Process: a stunned, mezzed or divinely protected NPC does not fight (NPC::Attack: DivineAura)
        if n.combat.stun.active() || n.buffs.mezzed || n.buffs.divine_aura {
            return;
        }
        // Mob::AI_Process: a mob that runs from its fear point returns before the attack code; only a
        // rooted one, or a blind one with its enemy in reach, fights where it stands
        if self.rules.b("Combat:EnableFearPathing")
            && n.ai.currently_fleeing
            && !(n.is_rooted() || (n.mob.buffs.stats.more.is_blind && reach))
        {
            return;
        }
        // `StartEnrage()` (mob_ai.cpp:1146): before the combat range and melee checks, in the `engaged` branch
        // (a non-empty hate list). Bot::AI_Process has no such call
        if n.bot.is_none() && !n.combat.hate.is_empty() {
            self.npc_engaged_start(id);
        }
        let Some(n) = self.entity.npcs.get_mut(&id) else {
            return;
        };
        // the two abilities asked about below, without the formula snapshot: that is built only for a swing
        let has = |a| crate::combat_data::ability(&n.npc_type.special_abilities, a).0 != 0;
        if !reach {
            // out of melee reach: a summoner pulls its target in (DisableMelee or not), else a ranged attacker
            // shoots
            let ranged =
                has(crate::special_attacks::spec::RANGED_ATTACK) || n.has_bow && n.has_arrow;
            if self.hate_summon(id) {
                return;
            }
            if ranged {
                Box::pin(self.npc_ranged_attack(id, target)).await;
            }
            return;
        }
        // `GetAppearance() != eaDead && !IsMeleeDisabled()`: the special ability or Lua SetDisableMelee, and an NPC a script lay
        // down (AI_Process, mob_ai.cpp:1158)
        if has(DISABLE_MELEE) || n.combat.melee_disabled || n.appearance == crate::npc::EA_DEAD {
            return;
        }
        // An NPC whose swing timers run and are not due swings nothing this pass, so it needs no snapshot: its
        // delays are read only to start a timer. `dual` is `get_skill(DUAL_WIELD) > 0` of `npc_mob`.
        if npc_swings_nothing(n, &self.combat_data) {
            Box::pin(self.npc_class_attacks(id, target)).await;
            return;
        }
        let m = npc_mob(n, &self.combat_data, &self.rules);
        // Bot::AI_Process (bot.cpp:2455): a bot swings only where its AI step reached the swings (at combat range,
        // facing, nothing cast, not ranged, below its stop melee level), and Mob::Attack cancels while casting
        // (attack.cpp:1579); the class attacks wait for a taunting bot, no max melee range, or
        // Bots:DisableSpecialAbilitiesAtMaxMelee off
        let mut bot_class_attacks = true;
        if let Some(b) = n.bot.as_deref() {
            if !b.process.melee_ok || n.mob.casting.is_casting() {
                return;
            }
            bot_class_attacks = n.taunting
                || !b.base_settings.max_melee_range
                || !self.rules.b("Bots:DisableSpecialAbilitiesAtMaxMelee");
        }
        // NPC::SetAttackTimer: the type's delay, hasted, with Hundred Hands
        // a bot's hands take the delay of what they hold (`Bot::SetAttackTimer`), an NPC's the type's
        let (units, units2) = match bot_attack_units(n, &m, &self.rules) {
            Some(u) => u,
            None => {
                let u = n.npc_type.combat.attack_delay as i32;
                (u, u)
            }
        };
        let owner_level = self.haste_owner_level(id);
        let delay = self.hasted_delay(&m, owner_level, units);
        let delay2 = self.hasted_delay(&m, owner_level, units2);
        let Some(n) = self.entity.npcs.get_mut(&id) else {
            return;
        };
        let is_bot = n.bot.is_some();
        // a bot's timers follow its weapons and haste every time (`Bot::SetAttackTimer` from `CalcBonuses`)
        if !n.combat.timers.primary.enabled() {
            if is_bot {
                n.combat.timers.primary.start(delay);
                n.combat.timers.primary.trigger();
            } else {
                // NPC::SetAttackTimer (attack.cpp:6727): `SetAtTrigger(speed, true, true)` leaves the clock of
                // `attack_timer(2000)` (mob.cpp:105) running from the NPC's making, so a freshly made NPC swings
                // `delay` after it appeared, an older one at once
                n.combat.timers.primary.set_trigger(delay, true, true);
            }
        } else if is_bot {
            n.combat.timers.primary.set_attack_delay(delay);
        }
        let live = self.rules.b("Combat:UseLiveCombatRounds");
        // NPC::SetAttackTimer (attack.cpp:6727): the off hand timer runs for an NPC with the skill (`CanThisClassDualWield`) that no
        // two hander blocks
        let dual = m.get_skill(skill::DUAL_WIELD) > 0 && !two_hander_blocks_off_hand(n);
        if dual && !n.combat.timers.secondary.enabled() {
            if is_bot {
                n.combat.timers.secondary.start(delay2);
                n.combat.timers.secondary.trigger();
            } else {
                // `attack_dw_timer(2000)` runs from the NPC's making too (see the primary timer above)
                n.combat.timers.secondary.set_trigger(delay2, true, true);
            }
        } else if dual && is_bot {
            n.combat.timers.secondary.set_attack_delay(delay2);
        }
        if is_bot {
            // Bot::AI_Process's swings (bot/attack_rounds.rs), not the NPC's rounds and specials
            Box::pin(self.bot_melee(id, target, dual, bot_class_attacks)).await;
            return;
        }
        let primary = n.combat.timers.primary.check();
        let secondary = dual && n.combat.timers.secondary.check() && npc_dual_wields(n, &m, live);
        let doubles = self.rules.f().can_this_class_double_attack(&m);
        if primary {
            Box::pin(self.npc_main_hand_rounds(id, target, false)).await;
            Box::pin(self.trigger_defensive_procs(id, target, SLOT_PRIMARY)).await;
            // flurry, rampage or area rampage: one of them a round
            Box::pin(self.npc_special_round(id, target)).await;
        }
        // Mob::DoOffHandAttackRounds
        if secondary
            && self.rules.f().check_dual_wield(
                &m,
                &mut FormulaRandom(self.zone.as_mut().unwrap().spawns.random.as_mut()),
            )
        {
            Box::pin(self.melee_swing(id, target, SLOT_SECONDARY)).await;
            if m.level > 35 && doubles && self.npc_double_attack(&m) {
                Box::pin(self.melee_swing(id, target, SLOT_SECONDARY)).await;
                Box::pin(self.pet_double_attack_flurry(id)).await;
            }
        }
        // now the special attacks (kick, bash, ...)
        if bot_class_attacks {
            if self.entity.npcs.get(&id).is_some_and(|n| n.bot.is_some()) {
                Box::pin(self.bot_class_attacks(id, target, false)).await;
            } else {
                Box::pin(self.npc_class_attacks(id, target)).await;
            }
        }
    }

    fn npc_double_attack(&mut self, m: &Mob) -> bool {
        self.rules.f().check_double_attack(
            m,
            &mut FormulaRandom(self.zone.as_mut().unwrap().spawns.random.as_mut()),
        )
    }

    /// The start of `NPC::Attack` (attack.cpp:2209-2234): a mob in Divine Aura does not swing, an NPC with no target takes `other`
    /// for it, and an attack that is not allowed has the NPC (an owned one: a pet, a charmed NPC, a merc; not a swarm pet, which has
    /// no owner id) say NOT_LEGAL_TARGET to everyone within 200, the target drop it from its extended targets, and the NPC take the
    /// target off its hate list (`RemoveFromHateList`) and rampage list, and not swing. A bot goes the `Mob::Attack` way (no removal).
    /// `IsAttackAllowed` has no check of anybody's life (a swing at a foe that has died is no refusal, and a swing like C++'s).
    fn npc_attack_refused(&mut self, source: u16, target: u16) -> bool {
        if !self
            .entity
            .npcs
            .get(&source)
            .is_some_and(|n| n.bot.is_none())
        {
            return false;
        }
        let n = &self.entity.npcs[&source];
        if n.buffs.divine_aura {
            return true;
        }
        let owned = n
            .pet
            .as_ref()
            .is_some_and(|p| p.pet_type != crate::pets::pet_type::SWARM)
            || n.merc.as_ref().is_some_and(|m| m.owner != 0);
        // a foe that is gone (died earlier in the round) is not taken as the target: its id is stale
        if n.combat.target.is_none() && self.entity.mob_ref(target).is_some() {
            self.npc_set_target(source, Some(target));
        }
        if self.attack_allowed_rules(source, target) {
            return false;
        }
        if owned {
            self.pet_say_close(source, crate::pets::sid::NOT_LEGAL_TARGET, &[]);
        }
        if self.entity.clients.contains_key(&target) {
            self.client_remove_xtarget(target, source);
        }
        self.npc_remove_from_hate_list(source, target);
        if let Some(n) = self.entity.npcs.get_mut(&source) {
            n.combat.rampage.retain(|&r| r != target);
        }
        true
    }

    /// The two double riposte chances of `Mob::DoRiposte` (attack.cpp:5659-5678): SE 223's, then SE 224's with no skill.
    pub(crate) fn riposte_chances(&mut self, riposter: u16) -> [i32; 2] {
        let mut chances = [self.bonus_sum_limit(riposter, 223, None), 0];
        chances[1] = self.give_double_riposte_chance(riposter);
        chances
    }

    /// The skill riposte of `Mob::DoRiposte` (attack.cpp:5683-5692): the skill of the Return Kick AAs when its roll lands.
    pub(crate) fn riposte_skill_roll(&mut self, riposter: u16) -> Option<usize> {
        self.skill_riposte(riposter)
            .filter(|&(chance, _)| self.roll(chance))
            .map(|(_, skill)| skill)
    }

    /// What `Mob::DoRiposte` does after its first counter swing (attack.cpp:5655-5693), also when `Mob::Attack` refused that swing (a
    /// casting player): the double riposte chances (SE 223, then SE 224's) each roll and give a counter swing again, and the skill
    /// riposte (the Return Kick AAs) rolls. The swings are the riposter's; the skill attack is made once they are dealt.
    /// shortcut: every roll is made before a swing lands, where C++ stops at `HasDied()` after each swing (:5667, :5678); the melee loop
    /// suspends its swings until they are all made. The special attack's riposte lands each swing as it is made (`special_attacks.rs`)
    pub(crate) fn riposte_followups(
        &mut self,
        riposter: u16,
        attacker: u16,
    ) -> (Vec<(DamageHitInfo, Option<i64>)>, Option<usize>) {
        let mut swings = vec![];
        for chance in self.riposte_chances(riposter) {
            if chance != 0
                && self.roll(chance)
                && let Some(swing) =
                    self.single_swing_ex(riposter, attacker, SLOT_PRIMARY, true, true)
            {
                swings.push(swing);
            }
        }
        (swings, self.riposte_skill_roll(riposter))
    }

    pub(crate) fn melee_swing(
        &mut self,
        source: u16,
        target: u16,
        hand: i32,
    ) -> impl std::future::Future<Output = ()> + '_ {
        self.melee_swing_ex(source, target, hand, false)
    }

    /// `Mob::Attack(other, Hand, bRiposte)`: `b_riposte` makes the first swing a riposte's (the hit resolved as one,
    /// and no weapon or spell procs after it). A merc's double, triple and quad attacks pass it.
    pub(crate) async fn melee_swing_ex(
        &mut self,
        mut source: u16,
        mut target: u16,
        mut hand: i32,
        b_riposte: bool,
    ) {
        if self.npc_attack_refused(source, target) {
            return;
        }
        let first = (source, target, hand);
        let mut pending = Vec::new();
        let mut skill_ripostes = Vec::new();
        // Resolve ripostes before applying their suspended swings. Classic chains must stay bounded.
        for depth in 0..16 {
            let Some(swing) =
                self.single_swing_ex(source, target, hand, depth != 0 || b_riposte, depth != 0)
            else {
                // DoRiposte: a counter swing that `Mob::Attack` refused (a casting player) still rolls the double ripostes (refused as
                // well) and the skill riposte, unless the attacker has died (attack.cpp:5655-5693)
                if depth != 0 && !self.has_died(target) {
                    let (swings, skill) = self.riposte_followups(source, target);
                    pending.extend(swings.into_iter().map(|w| (source, target, w)));
                    skill_ripostes.extend(skill.map(|k| (source, target, k)));
                }
                break;
            };
            // Mob::DoRiposte asks whether the riposter faces the attacker; Bot::DoRiposte (bot.cpp:5139) does not
            let bot_attacker = self
                .entity
                .npcs
                .get(&source)
                .is_some_and(|n| n.bot.is_some());
            let counter = swing.0.damage_done == DMG_RIPOSTED
                && (bot_attacker
                    || self
                        .combat_body(source)
                        .zip(self.combat_body(target))
                        .is_some_and(|(a, d)| is_facing(d, a)));
            // Mob::DoRiposte (attack.cpp:5650-5653): a riposter that does not face the attacker is told so
            if swing.0.damage_done == DMG_RIPOSTED && !counter {
                self.riposter_cannot_see(target);
            }
            pending.push((source, target, swing));
            // DoRiposte: a Double Riposte (223) or Give Double Riposte (224) roll adds a second counter, and the skill attack
            if depth != 0 {
                let (swings, skill) = self.riposte_followups(source, target);
                pending.extend(swings.into_iter().map(|w| (source, target, w)));
                skill_ripostes.extend(skill.map(|k| (source, target, k)));
            }
            if !counter {
                break;
            }
            std::mem::swap(&mut source, &mut target);
            hand = SLOT_PRIMARY;
        }
        // NPC::Attack: a player's pet does half to a client, after DoAttack and the hate (attack.cpp:2383-2389), and the hit that
        // tries the procs is the halved one (:2413), so a pet's miss at a client counts
        for (source, target, swing) in pending.iter_mut() {
            swing.0.damage_done = self.pet_swing_pvp_damage(*source, *target, swing.0.damage_done);
        }
        let first_hit = pending.first().is_some_and(|p| p.2.0.damage_done > 0);
        for (i, (source, target, (hit, hate))) in pending.into_iter().enumerate().rev() {
            let damage = hit.damage_done;
            Box::pin(self.deliver_hit(source, target, hit, hate)).await;
            self.melee_life_tap(source, damage).await;
            // Client::Attack / NPC::Attack: CommonBreakInvisibleFromCombat
            self.common_break_invisible_from_combat(source);
            // Client::Attack / NPC::Attack: TriggerDefensiveProcs(other, Hand, true, damage_done)
            if !self.has_died(source) && !self.has_died(target) {
                let hand = if i == 0 { first.2 } else { SLOT_PRIMARY };
                Box::pin(self.defensive_skill_procs(source, target, hand, damage)).await;
            }
        }
        for (source, target, skill) in skill_ripostes.into_iter().rev() {
            if !self.has_died(source) && !self.has_died(target) {
                Box::pin(self.riposte_skill_attack(source, target, skill)).await;
            }
        }
        // NPC::Attack: a landed hit tries the NPC's weapon and buff procs
        if first_hit
            && !b_riposte
            && self.entity.npcs.contains_key(&first.0)
            && self.combat_body(first.1).is_some()
        {
            Box::pin(self.npc_hit_procs(first.0, first.1, first.2)).await;
        }
    }

    /// The tail of an attack: hate and damage credit on an NPC defender (`AddToHateList`), then
    /// the damage itself (`Damage`). Shared by melee swings and the special attacks.
    pub(crate) async fn deliver_hit(
        &mut self,
        source: u16,
        target: u16,
        hit: DamageHitInfo,
        hate: Option<i64>,
    ) {
        // `CommonOutgoingHitSuccess`: a swing that hits, before `Damage` (the attempts are `apply_damage`'s)
        if hit.damage_done > 0 {
            self.check_numhits_type(source, crate::spell_mods::NUMHIT_OUTGOING_HIT_SUCCESS);
        }
        {
            let mut first_hate = false;
            let hate_mod = self.hate_mod(source);
            // a held pet takes nobody onto its list, but AddRampage runs first (attack.cpp:3087, 3109-3118)
            let holds = hate.is_some()
                && self
                    .entity
                    .npcs
                    .get(&target)
                    .is_some_and(|n| Self::pet_holds_off(n, n.combat.hate.contains(source)));
            // (an attacker the target refuses by an immunity: `hate` is None; AddRampage ran before that return too)
            let live = self
                .entity
                .clients
                .get(&source)
                .is_some_and(|c| !c.combat.dead && !c.combat.feigned)
                || self.entity.npcs.contains_key(&source);
            if (holds || (hate.is_none() && live))
                && source != target
                && let Some(n) = self.entity.npcs.get_mut(&target)
            {
                let rampage = n.rampage_ability();
                n.combat.add_rampage(source, rampage);
            }
            if !holds
                && (self
                    .entity
                    .clients
                    .get(&source)
                    .is_some_and(|c| !c.combat.dead && !c.combat.feigned)
                    || self.entity.npcs.contains_key(&source))
                && let Some(hate) = hate
                && let Some(n) = self.entity.npcs.get_mut(&target)
            {
                first_hate = n.combat.hate.is_empty();
                n.ai.quest_sent |= first_hate;
                // on the list the attacker's hate modifier (SE 114) scales the hate (AddToHateList)
                let (hate, initial) = if n.combat.hate.contains(source) {
                    (hate * hate_mod / 100, 0)
                } else if n
                    .pet
                    .as_ref()
                    .is_some_and(|p| p.pet_type == crate::pets::pet_type::CHARMED)
                {
                    (hate, i64::from(self.rules.i("Aggro:InitialPetAggroBonus")))
                } else {
                    (hate, i64::from(self.rules.i("Aggro:InitialAggroBonus")))
                };
                // the initial bonus joins the hate first, then TunnelVision and Improved Taunt scale it
                let hate = crate::aggro::tunnel_vision_hate(
                    n,
                    source,
                    hate + initial,
                    f64::from(self.rules.r("Aggro:TunnelVisionAggroMod")),
                );
                let hate = crate::npc::improved_taunt_hate(n, source, hate);
                let rampage = n.rampage_ability();
                let dmg = hit.damage_done.min(n.current_hp);
                n.combat
                    .add_hate(source, hate + i64::from(hit.damage_done < 0), dmg, rampage);
                // a pet's target hates the pet's owner too (AddToHateList "if other is a pet")
                self.pet_owner_joins_hate(source, target);
                self.merc_owner_joins_hate(source, target);
            }
            if first_hate {
                // EVENT_AGGRO and EVENT_COMBAT (joined) for the NPC that was just drawn into combat; only a client draws
                // EVENT_AGGRO (`IsNPC() && other->IsClient()`, attack.cpp:3294-3300)
                let by_client = self.entity.clients.contains_key(&source);
                let other = Some(if by_client {
                    crate::quest::EntRef::client(u32::from(source))
                } else {
                    crate::quest::EntRef::npc(u32::from(source))
                });
                if by_client {
                    self.quest_event_npc(crate::quest::Event::Aggro, target, other, "1", 0, &[]);
                }
                self.quest_event_npc(crate::quest::Event::Combat, target, other, "1", 0, &[]);
            }
            self.pvp_guard_assist(source, target);
            if self.combat_body(target).is_some()
                && self
                    .entity
                    .clients
                    .get(&target)
                    .is_none_or(|c| !c.combat.dead)
            {
                Box::pin(self.apply_melee_damage(source, target, &hit)).await;
            }
        }
        Box::pin(self.flush_skill_saves()).await;
    }

    /// [`Self::combat_body`], or a corpse (an entity of the list that a resurrection is cast at): where it lies, the
    /// size of its race.
    pub(crate) fn combat_body_or_corpse(&self, id: u16) -> Option<Body> {
        self.combat_body(id).or_else(|| {
            self.entity.corpses.get(&id).map(|c| Body {
                size: c.spawn.spawn.size,
                race: c.spawn.spawn.race as u16,
                ..Body::at(c.position)
            })
        })
    }

    pub(crate) fn combat_body(&self, id: u16) -> Option<Body> {
        self.entity
            .clients
            .get(&id)
            .map(Body::from)
            .or_else(|| self.entity.npcs.get(&id).map(Body::from))
    }

    /// The damage of a weapon for its wielder, as `Mob::GetWeaponDamage` (and `Mob::Attack`) have it: -1 when
    /// the wielder may not use it (`equipable` false: its class or race, or a level below the item's
    /// requirement), the recommended level bonus when the wielder is below the item's recommended level.
    /// Shared by a client's swing and a bot's (`bot_swing`).
    pub(crate) fn weapon_raw_damage(
        &self,
        w: &ItemInstance,
        level: u8,
        equipable: bool,
        client: bool,
    ) -> i64 {
        let damage = i64::from(w.item.Damage)
            + (0..6)
                .filter_map(|i| w.augment(i))
                .map(|a| i64::from(a.item.Damage))
                .sum::<i64>();
        // GetItemRequiredLevel(true): the highest requirement of the item and its augments
        let req = (0..6)
            .filter_map(|i| w.augment(i))
            .map(|a| a.item.ReqLevel)
            .fold(w.item.ReqLevel, u8::max);
        if req > level || !equipable {
            return -1;
        }
        // the recommended level penalty is the client's (attack.cpp:1265)
        if client && level < w.item.RecLevel {
            return i64::from(self.rules.f().calc_recommended_level_bonus(
                level,
                w.item.RecLevel,
                damage as i32,
            ))
            .max(1);
        }
        damage
    }

    /// The damage bonus of the hand (`Mob::Attack`: `GetWeaponDamageBonus` of a warrior class from level 28,
    /// and the off hand's with Sinister Strikes), for the wielder `m`.
    pub(crate) fn weapon_hand_bonus(
        &self,
        m: &Mob,
        level: u8,
        w: Option<&ItemInstance>,
        hand: i32,
    ) -> i64 {
        if hand == SLOT_PRIMARY
            && level >= 28
            && self.rules.f().is_warrior_class(m, &self.rules.formula)
        {
            weapon_damage_bonus(level, w)
        } else if hand == SLOT_SECONDARY
            && (m.aabonuses.more.secondary_dmg_inc
                || m.spellbonuses.more.secondary_dmg_inc
                || m.itembonuses.more.secondary_dmg_inc)
        {
            // Sinister Strikes: the offhand gets a weapon damage bonus too
            weapon_damage_bonus_offhand(
                level,
                w,
                self.rules.b("Skills:UseAltSinisterStrikeFormula"),
            )
        } else {
            0
        }
    }

    /// What a bot's swing takes from its worn weapon (`Mob::Attack` for a bot: `GetBotItem` of the hand, then
    /// `GetWeaponDamage` with the class and race checks that `Bots:AllowBotEquipAnyClassGear` and
    /// `AllowBotEquipAnyRaceGear` relax). The same helpers as a client's swing build it
    /// (`weapon_raw_damage`, `weapon_hand_bonus`); None when the bot or its defender is not in the zone or
    /// the hand holds no weapon that swings.
    #[allow(clippy::type_complexity)]
    fn bot_swing(
        &self,
        source: u16,
        target: u16,
        hand: i32,
    ) -> Option<(
        Mob,
        Mob,
        Body,
        Body,
        i64,
        i64,
        i64,
        usize,
        bool,
        Option<(i64, u8, u8, crate::special_attacks::ItemView)>,
    )> {
        let n = self
            .entity
            .npcs
            .get(&source)
            .filter(|n| n.bot.is_some() && !n.p_depop && n.current_hp > 0)?;
        let b = n.bot.as_deref()?;
        let (d, to, gminvul) = self
            .entity
            .clients
            .get(&target)
            .filter(|c| c.connected() && !c.combat.dead)
            .map(|c| {
                (
                    client_mob(c, &self.combat_data, &self.rules),
                    Body::from(c),
                    c.gminvul,
                )
            })
            .or_else(|| {
                self.entity
                    .npcs
                    .get(&target)
                    .filter(|t| t.id != n.id && !t.p_depop && t.current_hp > 0)
                    .map(|t| {
                        (
                            npc_mob(t, &self.combat_data, &self.rules),
                            Body::from(t),
                            false,
                        )
                    })
            })?;
        let inst = usize::try_from(hand)
            .ok()
            .and_then(|h| n.equipment.get(h))
            .and_then(|e| e.clone())
            .map(|it| ItemInstance::new(it, 0, &mut crate::item_instance::Serials::default()));
        let w = inst.as_ref();
        // Mob::Attack cancels for an item that is no weapon only; a bow or thrown item swings on hand to hand
        if w.is_some_and(|w| !w.is_weapon()) {
            return None;
        }
        let (level, class, race) = (n.level, n.class_, b.base_race);
        let a = npc_mob(n, &self.combat_data, &self.rules);
        let allow_class = self.rules.b("Bots:AllowBotEquipAnyClassGear");
        let allow_race = self.rules.b("Bots:AllowBotEquipAnyRaceGear");
        let equipable = |w: &ItemInstance| {
            w.item.Slots != 0
                && (allow_class
                    || w.item.Classes
                        & u32::from(crate::item_data::player_class_bit(u16::from(class)))
                        != 0)
                && (allow_race
                    || w.item.Races & u32::from(crate::item_data::player_race_bit(race)) != 0)
        };
        let fist = || {
            fist_of(
                (class, level, race),
                i32::from(a.skill[skill::HAND_TO_HAND]),
                // the monk epic counts for a client only (attack.cpp:3497)
                false,
                &self.rules,
            )
            .0
        };
        let raw = w.map_or_else(fist, |w| {
            self.weapon_raw_damage(w, level, equipable(w), false)
        });
        let magical = w.is_some_and(|w| {
            w.item.Magic != 0
                || (0..6)
                    .filter_map(|i| w.augment(i))
                    .any(|a| a.item.Magic != 0)
                || a.spellbonuses.more.magic_weapon
                || a.itembonuses.more.magic_weapon
        }) || (w.is_none()
            // fists of a bot: gloves do not count (a client's only), a monk or beastlord from 30, any other
            // with an owner from `Combat:PetAttackMagicLevel` (attack.cpp:1278-1298)
            && ((level >= 30 && matches!(class, class::MONK | class::BEASTLORD))
                || (!matches!(class, class::MONK | class::BEASTLORD)
                    && b.owner.is_some()
                    && i32::from(level) >= self.rules.i("Combat:PetAttackMagicLevel"))));
        let bonus = self.weapon_hand_bonus(&a, level, w, hand);
        let weapon = w.map(|w| {
            (
                raw,
                level,
                class,
                crate::special_attacks::view_of(w, race, class, 0),
            )
        });
        let skill = w.map_or(skill::HAND_TO_HAND, |w| weapon_skill(w.item.ItemType));
        let base = damage_cap(level, class, raw, &self.rules);
        let hate = w.map_or(raw.max(0), |w| {
            i64::from(w.item.Damage) + i64::from(w.item.ElemDmgAmt)
        }) + bonus;
        Some((
            a,
            d,
            n.into(),
            to,
            if gminvul { -1 } else { base },
            bonus,
            hate,
            skill,
            magical,
            weapon,
        ))
    }

    #[cfg(test)]
    pub(crate) fn single_swing(
        &mut self,
        source: u16,
        target: u16,
        hand: i32,
        riposte: bool,
    ) -> Option<(DamageHitInfo, Option<i64>)> {
        self.single_swing_ex(source, target, hand, riposte, false)
    }

    /// [`Self::single_swing`] with `counter`: the swing is a riposte's counter (`DoRiposte`'s `Attack`), which a spell's own attack does
    /// not exempt from the casting refusal; a script's `Attack(.., from_riposte)` is `riposte` and no counter.
    pub(crate) fn single_swing_ex(
        &mut self,
        source: u16,
        target: u16,
        hand: i32,
        riposte: bool,
        counter: bool,
    ) -> Option<(DamageHitInfo, Option<i64>)> {
        let client = |id| {
            self.entity
                .clients
                .get(&id)
                .filter(|c| c.connected() && !c.combat.dead)
        };
        let npc = |id| {
            self.entity
                .npcs
                .get(&id)
                .filter(|n| !n.p_depop && n.current_hp > 0)
        };
        // the defender of a player's swing: an NPC, or another player (PvP)
        let defender = |id| {
            npc(id)
                .map(|n| (npc_mob(n, &self.combat_data, &self.rules), Body::from(n)))
                .or_else(|| {
                    client(id)
                        .map(|c| (client_mob(c, &self.combat_data, &self.rules), Body::from(c)))
                })
        };
        // a client's weapon: (its damage before bane and elemental, level, class, the weapon)
        let mut client_weapon = None;
        let (mut a, d, from, to, mut base, min, mut hate, s, magical) =
            // the defender's snapshot only for a player's swing: the other two branches build their own
            if let Some((c, (d, to))) = client(source).and_then(|c| Some((c, defender(target)?))) {
                if c.combat_hp() < 0 {
                    return None;
                }
                // `IsCasting() && GetClass() != Class::Bard && !IsFromSpell` (attack.cpp:1578-1587): only a bard swings while it casts, and a
                // spell's own attack (not a riposte's counter-swing) does
                if c.casting.is_casting()
                    && c.class_ != eq_formulas::mob::class::BARD
                    && !(c.combat.attack_from_spell && !counter)
                {
                    return None;
                }
                let w = weapon(c, hand);
                // Mob::Attack cancels for an item that is no weapon only (attack.cpp:1612); a bow or a thrown item
                // swings on hand to hand (AttackAnimation's default)
                if w.is_some_and(|w| !w.is_weapon()) {
                    return None;
                }
                let raw = w.map_or_else(
                    || fist(c, &self.rules).0,
                    |w| {
                        self.weapon_raw_damage(
                            w,
                            c.level,
                            w.is_equipable_by(c.pp.race as u16, u16::from(c.class_), c.class_mask),
                            true,
                        )
                    },
                );
                client_weapon = w.map(|w| {
                    let view = crate::special_attacks::view_of(
                        w,
                        c.pp.race as u16,
                        c.class_,
                        c.class_mask,
                    );
                    (raw, c.level, c.class_, view)
                });
                let s = w.map_or(skill::HAND_TO_HAND, |w| weapon_skill(w.item.ItemType));
                let m = client_mob(c, &self.combat_data, &self.rules);
                // SE_MagicWeapon (117): a spell or worn effect makes the weapon count as magical
                let magical = w.is_some_and(|w| {
                    // GetItemMagical(true): the item or one of its augments
                    w.item.Magic != 0
                        || (0..6)
                            .filter_map(|i| w.augment(i))
                            .any(|a| a.item.Magic != 0)
                        || m.spellbonuses.more.magic_weapon
                        || m.itembonuses.more.magic_weapon
                }) || (w.is_none()
                    && (c.items.inv.get(12).is_some_and(|i| i.item.Magic != 0)
                        || (c.level >= 30
                            && (c.has_class(class::MONK) || c.has_class(class::BEASTLORD)))));
                let bonus = self.weapon_hand_bonus(&m, c.level, w, hand);
                (
                    m,
                    d,
                    c.into(),
                    to,
                    damage_cap(c.level, c.class_, raw, &self.rules),
                    bonus,
                    w.map_or(raw.max(0), |w| {
                        i64::from(w.item.Damage) + i64::from(w.item.ElemDmgAmt)
                    }) + bonus,
                    s,
                    magical,
                )
            } else if let Some((a, d, from, to, base, min, hate, s, magical, weapon)) =
                self.bot_swing(source, target, hand)
            {
                // a bot swings with its worn weapon (bot_swing), not with an NPC type's damage
                client_weapon = weapon;
                (a, d, from, to, base, min, hate, s, magical)
            } else if npc(source).is_some_and(|n| n.bot.is_some()) {
                // a bot whose hand holds nothing that swings does not swing (never with an NPC's damage)
                return None;
            } else if let Some(n) = npc(source)
                && let Some((d, to, gminvul)) = client(target)
                    .map(|c| {
                        (
                            client_mob(c, &self.combat_data, &self.rules),
                            Body::from(c),
                            c.gminvul,
                        )
                    })
                    // an NPC against another NPC: a pet and what fights it
                    .or_else(|| {
                        npc(target).filter(|t| t.id != n.id).map(|t| {
                            (
                                npc_mob(t, &self.combat_data, &self.rules),
                                Body::from(t),
                                false,
                            )
                        })
                    })
            {
                let t = &n.npc_type.combat;
                let low = t.min_damage.min(t.max_damage);
                let high = t.min_damage.max(t.max_damage);
                let base = (f64::from(high - low) / 1.9).round() as i64;
                let min = i64::from(low) - (base as f64 / 10.0).round() as i64;
                // NPC:UseBaneDamage: the weapon's bane damage against the target's body type and race
                // (NPC::Attack's eleBane); only a pet, or any NPC with NPC:UseItemBonusesForNonPets
                let weapon_item = usize::try_from(hand)
                    .ok()
                    .and_then(|h| n.equipment.get(h))
                    .and_then(|w| w.as_ref());
                let ele_bane = match weapon_item {
                    Some(w) if n.pet.is_some() || self.rules.b("NPC:UseItemBonusesForNonPets") => {
                        let mut bane = 0i64;
                        if self.rules.b("NPC:UseBaneDamage") {
                            if w.BaneDmgBody == u32::from(d.bodytype) {
                                bane += i64::from(w.BaneDmgAmt);
                            }
                            if w.BaneDmgRace == u32::from(d.race) {
                                bane += i64::from(w.BaneDmgRaceAmt);
                            }
                        }
                        // the weapon's elemental damage, scaled by the target's resist
                        // (ResistSpell(ElemDmgType, 0, this))
                        if w.ElemDmgAmt != 0 {
                            let mut me = npc_mob(n, &self.combat_data, &self.rules);
                            // ResistSpell's CastingFromRangeImmunity asks the attacker's `CombatRange(this)`
                            me.in_combat_range = d.special_ability(
                                eq_formulas::mob::special::CASTING_FROM_RANGE_IMMUNITY,
                            ) != 0
                                && self.in_combat_range_of(source, target);
                            let mut rng =
                                FormulaRandom(self.zone.as_mut().unwrap().spawns.random.as_mut());
                            let eff = self.rules.f().resist_spell(
                                &d,
                                &self.rules.formula,
                                w.ElemDmgType,
                                0,
                                &eq_formulas::spells::Spell::default(),
                                Some(&me),
                                None,
                                Default::default(),
                                &mut rng,
                            );
                            bane += (f64::from(w.ElemDmgAmt) * f64::from(eff) / 100.0) as i64;
                        }
                        bane
                    }
                    _ => 0,
                };
                let base = base + ele_bane;
                let (texture, skill) = if hand == SLOT_SECONDARY {
                    (n.d_melee_texture2, t.secondary_skill)
                } else {
                    (n.d_melee_texture1, t.skill)
                };
                let s = if texture == 0 || skill > HIGHEST_SKILL {
                    skill::HAND_TO_HAND
                } else {
                    skill
                };
                // NPC::Attack: an equipped weapon (the primary for the primary hand, else the secondary) sets the
                // skill; an off hand item that is no one-handed weapon does not swing
                let s = match npc_swing_weapon_skill(n, hand) {
                    Some(Some(w)) => w,
                    Some(None) => return None,
                    None => s,
                };
                // `GetWeaponDamage(Mob*, const ItemData*)` against a mob that is immune except to magic (attack.cpp:1126-1160): an
                // NPC with the MagicalAttack ability, an NPC from Combat:NPCAttackMagicLevel up, a magic weapon, and a monk or
                // beastlord of 30 and up with its fists hurt it; the rest of them do nothing
                let held = |h: i32| {
                    usize::try_from(h)
                        .ok()
                        .and_then(|h| n.equipment.get(h))
                        .and_then(|w| w.as_ref())
                };
                let weapon = if hand == SLOT_PRIMARY {
                    held(SLOT_PRIMARY).or_else(|| held(SLOT_SECONDARY))
                } else {
                    held(SLOT_SECONDARY)
                };
                let magical = n.ai.special[crate::special_attacks::spec::MAGICAL_ATTACK] != 0
                    || i32::from(n.level) >= self.rules.i("Combat:NPCAttackMagicLevel")
                    // a magic item counts when it is a weapon with damage (1H or 2H) or a piece of armor (attack.cpp:1136-1146)
                    || weapon.is_some_and(|w| {
                        w.Magic != 0
                            && ((w.Damage != 0 && matches!(w.ItemType, 0 | 1 | 2 | 3 | 4 | 35 | 45))
                                || w.ItemType == 10)
                    })
                    || (weapon.is_none() && matches!(n.class_, 7 | 15) && n.level >= 30);
                (
                    npc_mob(n, &self.combat_data, &self.rules),
                    d,
                    n.into(),
                    to,
                    if gminvul { -1 } else { base },
                    min,
                    base + min,
                    s,
                    magical,
                )
            } else {
                return None;
            };
        // no `IsMeleeDisabled` here: only `Client::Process` and `AI_Process` ask it, so a riposte still swings
        if d.special[35] != 0 || (a.is_client && d.special[47] != 0) {
            return None;
        }
        // Client::Attack: `GetWeaponDamage` adds the weapon's bane damage against the target and its elemental
        // damage, scaled by the target's resists, before the damage cap; the bane damage is hate too
        let mut bane = 0;
        if let Some((raw, level, class, w)) = client_weapon
            && raw > 0
        {
            bane = Self::bane_damage(&w, &d);
            let extra = bane + self.weapon_elemental_damage(&d, &w);
            if extra > 0 {
                base = damage_cap(level, class, raw + extra, &self.rules);
                hate += bane;
            }
        }
        // `NPC::Attack`'s `GetWeaponDamage(against, ItemData*)` (attack.cpp:1194): against a target that only bane hurts an NPC
        // gets through with a weapon whose bane damage matches the target's body type or race, or with the BaneAttack special
        let npc_bane = d.special[22] != 0
            && !a.is_client
            && (a.special[9] != 0
                || self
                    .entity
                    .npcs
                    .get(&source)
                    .and_then(|n| n.equipment.get(usize::try_from(hand).ok()?))
                    .and_then(|w| w.as_ref())
                    .is_some_and(|w| {
                        (w.BaneDmgBody == u32::from(d.bodytype) && w.BaneDmgAmt != 0)
                            || (w.BaneDmgRace == u32::from(d.race) && w.BaneDmgRaceAmt != 0)
                    }));
        // a target that only a bane weapon hurts takes the hit of one
        if d.special[19] != 0
            || (d.special[22] != 0 && bane == 0 && !npc_bane)
            || (d.special[23] != 0 && !magical)
        {
            base = -1;
        }
        // only a weapon that can hurt the target trains (`if (my_hit.base_damage > 0)`)
        if base > 0 && self.entity.clients.contains_key(&source) {
            self.check_increase_skill(source, s, Some(target), -15);
            self.check_increase_skill(source, skill::OFFENSE, Some(target), -15);
        }
        if self.attack_ctx != crate::special_attacks::AttackCtx::default() && base > 0 {
            // ExtraAttackOptions (flurry, rampage): damage_percent, then damage_flat
            base =
                (base as f32 * self.attack_ctx.damage_percent) as i64 + self.attack_ctx.damage_flat;
        }
        // ... and hate_percent, then hate_flat (attack.cpp:1708)
        if self.attack_ctx != crate::special_attacks::AttackCtx::default() {
            hate = (hate as f32 * self.attack_ctx.hate_percent) as i64
                + i64::from(self.attack_ctx.hate_flat);
        }
        // ShieldEquipDmgMod (SPA 349): more base damage and hate for a primary hand hit with a shield on
        let shield_inc = a.spellbonuses.more.shield_equip_dmg_mod
            + a.itembonuses.more.shield_equip_dmg_mod
            + a.aabonuses.more.shield_equip_dmg_mod;
        if base > 0 && shield_inc > 0 && a.shield && hand == SLOT_PRIMARY {
            base = base * i64::from(100 + shield_inc) / 100;
            hate = hate * i64::from(100 + shield_inc) / 100;
        }
        a.behind = behind(from, to);
        let hit = DamageHitInfo {
            base_damage: base,
            min_damage: min,
            skill: s,
            hand,
            main_attack: true,
            ..Default::default()
        };
        let mut action = match s {
            _ if hand == SLOT_SECONDARY => 6,
            skill::ONE_HAND_SLASHING | skill::ONE_HAND_BLUNT => 5,
            skill::TWO_HAND_PIERCING => 4,
            skill::TWO_HAND_BLUNT if a.is_client && self.rules.b("Combat:Classic2HBAnimation") => 4,
            skill::TWO_HAND_SLASHING | skill::TWO_HAND_BLUNT => 3,
            skill::ONE_HAND_PIERCING => 2,
            _ => 8,
        };
        let rng = self.zone.as_mut()?.spawns.random.as_mut();
        let animate = if let Some(c) = self.entity.clients.get_mut(&source) {
            let wield = &mut c.combat.same_delay_wield;
            if hand == SLOT_SECONDARY && *wield == 2 {
                *wield = 3;
            } else if hand == SLOT_PRIMARY && *wield != 0 {
                if *wield == 3 && FormulaRandom(&mut *rng).roll(50) {
                    action = 6;
                }
                *wield = 2;
            }
            c.combat.timers.animation.check()
        } else {
            self.entity
                .npcs
                .get_mut(&source)?
                .combat
                .timers
                .animation
                .check()
        };
        let mut ups = Vec::new();
        let (mut hit, stun) = resolve_with(
            self.rules.f(),
            &mut a,
            &d,
            &self.rules.formula,
            hit,
            riposte,
            &mut FormulaRandom(rng),
            &mut ups,
            self.attack_ctx.armor_pen(),
        );
        self.melee_hit_messages(source, target, &hit, stun.is_some());
        // the defender's riposte, block, parry and dodge skill-ups (a client only)
        for up in ups {
            self.check_increase_skill(target, up, Some(source), -10);
        }
        // DoAttack: an NPC of level 5+ that lands a hit on a moving client from behind may stun it
        if hit.damage_done > 0
            && a.is_npc
            && d.is_client
            && a.level >= 5
            && a.behind
            && self
                .entity
                .clients
                .get(&target)
                .is_some_and(|c| c.animation > 0)
        {
            self.npc_behind_stun(target, &d);
        }
        // the rampage damage modifier (CommonOutgoingHitSuccess)
        if hit.damage_done > 0 && self.attack_ctx.spec_mod > 0 {
            hit.damage_done = hit.damage_done * i64::from(self.attack_ctx.spec_mod) / 100;
        }
        // GetSkillDmgTaken: the script's per-skill and all-skill modifiers (percent, at least -100)
        if hit.damage_done > 0 {
            let m = self
                .entity
                .npcs
                .get(&target)
                .map(|n| &n.combat)
                .or_else(|| self.entity.clients.get(&target).map(|c| &c.combat))
                .map_or(0, |c| c.skill_dmg_taken_for(hit.skill));
            // the effects' part (SE 197: item and spell bonuses), the sum at least -100
            let m = (m + self.rules.f().skill_dmg_taken_se(&d, hit.skill)).max(-100);
            // SPA 505 / 506: the position of the attacker against the defender
            let pct = i64::from(m) + eq_formulas::combat::positional_dmg_taken(&d, a.behind);
            hit.damage_done += hit.damage_done * pct / 100
                + eq_formulas::combat::positional_dmg_taken_amt(&d, a.behind);
        }
        // a crippling blow's stun is `defender->Stun()`: OP_Stun to a client, a cast interrupted, a longer stun kept
        if let Some(ms) = stun {
            self.stun_mob(target, ms);
        }
        if animate {
            let packet = Animation_Struct {
                spawnid: source,
                speed: 10,
                action,
            };
            self.queue_melee_near(from, source, source, OP_Animation, pod::bytes(&packet));
        }
        let hate = (!aggro_immune(&a, &d)).then_some(hate);
        Some((hit, hate))
    }

    pub(crate) fn queue_melee_near(
        &mut self,
        from: Body,
        source: u16,
        target: u16,
        op: eq_rof2::EmuOp,
        packet: &[u8],
    ) {
        let range = self.rules.i(if op == OP_Animation {
            "Range:Anims"
        } else {
            "Range:DamageMessages"
        }) as f32;
        for c in self.entity.clients.values_mut() {
            if c.id == source || c.id == target || dist_squared((&*c).into(), from) < range * range
            {
                c.queue_connected(op, packet.to_vec());
            }
        }
    }

    /// The `a->force` of `Mob::CommonDamage` (`Combat:MeleePush`): the hit's push by skill, and for an NPC the
    /// push itself (`ForcedMovement` 3, once per 500 ms). A client moves itself by the force in the packet.
    pub(crate) fn melee_push(
        &mut self,
        source: u16,
        target: u16,
        hit: &DamageHitInfo,
        heading: f32,
    ) -> f32 {
        let target_client = self.entity.clients.contains_key(&target);
        let rooted = self.entity.mob_ref(target).is_some_and(|m| m.is_rooted());
        if !self.rules.b("Combat:MeleePush")
            || hit.damage_done <= 0
            || rooted
            || !(target_client
                || self.roll_percent(i64::from(self.rules.i("Combat:MeleePushChance"))))
        {
            return 0.0;
        }
        let mut force = match hit.skill {
            0 | 1 | 28 | 51 => 0.1,
            2 | 3 | 23 | 30 | 52 | 77 => 0.2,
            7 => 0.15,
            8 | 10 => 0.3,
            21 | 38 => 0.25,
            26 => 0.4,
            36 | 74 => 0.05,
            71 => 2.5,
            _ => 0.0,
        };
        let pct = |s: &Self, rule: &str| s.rules.r(rule);
        if target_client && pct(self, "Combat:MeleePushForceClientPercent") != 0.0 {
            force += force * pct(self, "Combat:MeleePushForceClientPercent");
        }
        let Some(n) = self.entity.npcs.get_mut(&target) else {
            return force;
        };
        let pet_percent = self.rules.r("Combat:MeleePushForcePetPercent");
        // (`IsPet()` of the one pushed: a swarm pet is none, attack.cpp:4535)
        if pet_percent != 0.0 && n.is_pet() {
            force += force * pet_percent;
        }
        // `attacker->IsNPC()`: a bot's push is not disabled (attack.cpp:4540)
        if !self.rules.b("Combat:NPCtoNPCPush")
            && self
                .entity
                .npcs
                .get(&source)
                .is_some_and(|n| n.bot.is_none())
        {
            return 0.0;
        }
        force *= 0.10;
        let n = self.entity.npcs.get_mut(&target).unwrap();
        if n.forced_movement == 0 && force != 0.0 && n.melee_push_timer.check() {
            let h = heading * std::f32::consts::TAU / 512.0;
            n.forced_delta[0] += force * h.sin();
            n.forced_delta[1] += force * h.cos();
            n.forced_movement = 3;
        }
        force
    }

    pub(crate) fn send_melee_damage(
        &mut self,
        source: u16,
        target: u16,
        hit: &DamageHitInfo,
        from: Body,
    ) {
        let packet = CombatDamage_Struct {
            target,
            source: if self
                .entity
                .clients
                .get(&source)
                .is_some_and(|c| c.gm_hide_me)
            {
                0
            } else {
                source
            },
            r#type: damage_type(hit.skill),
            spellid: u16::MAX,
            damage: hit.damage_done as u32,
            force: self.melee_push(source, target, hit, from.pos[3]),
            hit_heading: from.pos[3],
            hit_pitch: 0.0,
            special: u32::from(self.attack_ctx.packet_special()),
        };
        self.send_damage_packet(
            Some(source),
            target,
            pod::bytes(&packet),
            hit.damage_done,
            None,
            hit.skill,
        );
    }

    /// `EntityList::RemoveFromTargets` -> `Mob::RemoveFromHateList` -> `SetTarget(nullptr)` for each client that has `id` targeted
    /// (a client's hate list is empty): the target and the HoTT it holds go with it (the client gets no OP_TargetHoTT, and the
    /// per-tick `refresh_hott` does not send it a cleared one), the raid's assist target and extended targets are refreshed,
    /// and its script gets EVENT_TARGET_CHANGE with nobody. `NPC::Death` does it at attack.cpp:2551, before its slay events.
    /// shortcut: a charmed client under AI control would take the mob it hates most (`GetMobWithMostHateOnList`) as its target,
    /// not nobody; a charmed client has no hate list here.
    pub(crate) fn clients_lose_target(&mut self, id: u16) {
        self.npcs_lose_target(id);
        let lost: Vec<u16> = self
            .entity
            .clients
            .iter()
            .filter(|(_, c)| c.combat.target == Some(id))
            .map(|(&cid, _)| cid)
            .collect();
        for cid in lost {
            if let Some(c) = self.entity.clients.get_mut(&cid) {
                c.combat.target = None;
                c.hott = None;
            }
            self.raid_target_changed(cid);
            if self
                .quests
                .as_ref()
                .is_some_and(|q| q.event_mentioned("target_change"))
            {
                self.quest_event_player_with(
                    crate::quest::Event::TargetChange,
                    cid,
                    "",
                    None,
                    None,
                );
            }
        }
    }

    /// `HateList::GetMobWithMostHateOnList(this)` for the NPC `nid` (the scan's pick, for the entries of its own list
    /// that `filter` takes; `linkdead` as in [`HatePick`]).
    pub(crate) fn mob_with_most_hate(
        &self,
        nid: u16,
        filter: HateFilter,
        linkdead: bool,
    ) -> Option<u16> {
        let n = self.entity.npcs.get(&nid)?;
        let alive: HashMap<u16, Hated> = n
            .combat
            .hate
            .ids()
            .filter_map(|id| Some((id, Hated::of(self.entity.npcs.get(&id)?)?)))
            .collect();
        let mut pick = HatePick::new(&self.entity.clients, &alive, &self.combat_data, &self.rules);
        pick.linkdead = linkdead;
        pick.most_hate_of(n, filter)
    }

    /// The NPCs that have `id` targeted: `Mob::RemoveFromHateList` takes it off their hate lists and `SetTarget(the mob with the
    /// most hate)` makes the next one the target (nobody when the list is empty), and EventMob raises EVENT_TARGET_CHANGE
    /// on the NPC (`other` is the new target) for an NPC whose type has the sub: the killer NPC too, before its slay event.
    /// shortcut: not for a bot or a merc (EventBot, EventMerc), and a pet's owner's MyPetTarget extended target is not updated;
    /// a bot whose list empties runs the NPC's `AI_Event_NoLongerEngaged` here, EVENT_COMBAT 0 included, which a bot is not
    /// sent (mob_ai.cpp:1836-1838).
    fn npcs_lose_target(&mut self, id: u16) {
        let lost: Vec<u16> = self
            .entity
            .npcs
            .iter()
            .filter(|(nid, n)| **nid != id && n.combat.target == Some(id))
            .map(|(&nid, _)| nid)
            .collect();
        for nid in lost {
            self.npc_remove_from_hate_list(nid, id);
        }
    }

    /// `Mob::RemoveFromHateList(who)` of the NPC `nid` (mob.cpp:4945-4963): the entry goes; a list that had somebody on it and is empty
    /// now runs `AI_Event_NoLongerEngaged` (EVENT_COMBAT 0) and `ResetAssistCap`; a target that was `who` becomes the mob with the most
    /// hate that is left (nobody when the list is empty). True when `who` was on the list of an engaged NPC.
    pub(crate) fn npc_remove_from_hate_list(&mut self, nid: u16, who: u16) -> bool {
        let Some(n) = self.entity.npcs.get_mut(&nid) else {
            return false;
        };
        // `if (IsEngaged())` is asked before the removal: only a list that had somebody on it empties into
        // `AI_Event_NoLongerEngaged`; any other list takes `GetMobWithMostHateOnList` (mob.cpp:4949-4963)
        let engaged = !n.mob.combat.hate.is_empty();
        let found = engaged && n.mob.combat.hate.contains(who);
        n.mob.combat.hate.remove(who);
        // (the Rust `AI_Event_NoLongerEngaged` clears the target itself, which C++ leaves to the `GetTarget() == mob` below)
        let target = n.mob.combat.target;
        if engaged && n.mob.combat.hate.is_empty() {
            self.ai_event_no_longer_engaged(nid);
            // `if (IsNPC() && !RuleB(Aggro, AllowTickPulling)) ResetAssistCap()` (mob.cpp:4955-4957; not a bot)
            if !self.rules.b("Aggro:AllowTickPulling")
                && let Some(n) = self.entity.npcs.get_mut(&nid).filter(|n| n.bot.is_none())
            {
                n.ai.assist_cap = 0;
            }
            if let Some(n) = self.entity.npcs.get_mut(&nid) {
                n.mob.combat.target = target;
            }
        }
        if target == Some(who) {
            let next = self.mob_with_most_hate(nid, HateFilter::All, false);
            self.npc_set_target(nid, next);
        }
        found
    }

    /// `NPC::SetTarget(mob)` (npc.cpp:533-538, mob.cpp:5508-5523): nothing for the target it has; a swarm pet locked to another
    /// target leaves; EVENT_TARGET_CHANGE (`other` is the new target) for an NPC whose type has the sub.
    /// shortcut: not for a bot or a merc (EventBot, EventMerc), and a pet's owner's MyPetTarget extended target is not updated
    pub(crate) fn npc_set_target(&mut self, nid: u16, next: Option<u16>) {
        let Some(n) = self.entity.npcs.get_mut(&nid) else {
            return;
        };
        if n.mob.combat.target == next {
            return;
        }
        n.mob.combat.target = next;
        n.try_depop_target_locked();
        let Some(n) = self.entity.npcs.get(&nid) else {
            return;
        };
        let plain = n.bot.is_none() && n.merc.is_none();
        if plain
            && self
                .quests
                .as_ref()
                .is_some_and(|q| q.event_mentioned("target_change"))
        {
            let other = next.and_then(|t| self.mob_entref(t));
            self.quest_event_npc(crate::quest::Event::TargetChange, nid, other, "", 0, &[]);
        }
    }

    pub(crate) fn clear_combat_target(&mut self, id: u16) {
        // FinishTrade and reset for the other side of a give window
        self.trade_npc_removed(id);
        self.clients_lose_target(id);
        for c in self.entity.clients.values_mut() {
            c.dragged_corpses.retain(|(_, cid)| *cid != id);
            c.mob.detach_entity(id);
        }
        for corpse in self.entity.corpses.values_mut() {
            if corpse.loot.being_looted_by == Some(id) {
                corpse.loot.being_looted_by = None;
            }
        }
        self.ai_gates.remove(&id);
        let mut charmed = vec![];
        for n in self.entity.npcs.values_mut() {
            // (`SetTarget` is only called for a pet that has the mob as its target: read before `detach_entity` clears it)
            let had_target = n.combat.target == Some(id) || n.swarm_lock_engaged;
            n.mob.detach_entity(id);
            if n.trade_with == Some(id) {
                n.trade_with = None;
            }
            // NPC::TryDepopTargetLockedPets: a swarm pet that was locked to this target and had it leaves with it (npc.cpp:537: no
            // lock, no depop; a pet that never took it on idles)
            if had_target
                && n.swarm_target_lock == id
                && n.swarm.as_ref().is_some_and(|s| s.target != 0)
            {
                n.p_depop = true;
            }
            // pets: the owner is gone (SetPet(0) depops a normal pet), the target lock is void
            if let Some(p) = n.pet.as_mut() {
                if p.owner == id && p.pet_type == crate::pets::pet_type::CHARMED {
                    // a charmed NPC is let go (the charm fades) instead of depopping
                    charmed.push(n.id);
                } else if p.owner == id {
                    n.p_depop = true;
                    n.pet = None;
                } else if p.target_lock == id {
                    p.target_lock = 0;
                    // a pet of type 5 fights its locked target only and unsummons itself without it
                    if p.pet_type == crate::pets::pet_type::TARGET_LOCK {
                        n.p_depop = true;
                    }
                }
            }
        }
        for npc in charmed {
            self.buff_fade_charm(npc);
        }
    }

    pub(crate) fn scan_npc_aggro(&mut self) {
        let Some(z) = self.zone.as_mut().filter(|z| z.can_combat) else {
            return;
        };
        let r = &self.rules;
        let scanning: Vec<_> = self
            .entity
            .clients
            .values_mut()
            .filter_map(|c| {
                if !c.in_zone() || c.combat.dead || c.zoning || c.pp.gm != 0 || c.combat.feigned {
                    return None;
                }
                let interval = if c.mob.moving {
                    "Aggro:ClientAggroCheckMovingInterval"
                } else {
                    "Aggro:ClientAggroCheckIdleInterval"
                };
                let ms = r.i(interval).max(1) as u32;
                let moving = c.mob.moving;
                let timer = c
                    .mob
                    .combat
                    .aggro_scan
                    .get_or_insert_with(|| Timer::new(ms));
                if timer.duration() != ms {
                    timer.start(ms);
                    if moving {
                        timer.trigger();
                    }
                }
                timer.check().then_some(c.id)
            })
            .collect();
        // NPCs that can be on a hate list (a pet's fight, an NPC that fights NPCs): only looked up when an NPC is
        // a pet or has one on its list. With where each stands (a rooted NPC takes the closest one), whether it is
        // critically wounded and whether it has `SpecialAbility::AllowedToTank`.
        // Nothing looks one up with no client due, nothing hated and no ImprovedTaunt: a quiet or empty zone.
        let quiet = scanning.is_empty()
            && self.entity.npcs.values().all(|n| {
                n.combat.hate.is_empty() && crate::npc::improved_taunt_caster(n).is_none()
            });
        let npc_fights = !quiet
            && self.entity.npcs.values().any(|n| {
                n.pet.is_some()
                    || n.combat
                        .hate
                        .ids()
                        .any(|h| !self.entity.clients.contains_key(&h))
            });
        let alive: std::collections::HashMap<u16, Hated> = if npc_fights {
            self.entity
                .npcs
                .iter()
                .filter_map(|(&id, n)| Some((id, Hated::of(n)?)))
                .collect()
        } else {
            Default::default()
        };
        let mut taunt_fades: Vec<(u16, i32)> = vec![];
        // a client's health is the same for every NPC that hates it: its `Mob` is made once a scan
        let pick = HatePick::new(&self.entity.clients, &alive, &self.combat_data, r);
        // the rules do not change during a scan: read once, not once per NPC (a rule read hashes its name)
        let hitbox = r.r("Combat:HitBoxMod");
        // With many clients due for a scan, the NPCs look the clients up in a grid: the pair test below
        // refuses a client farther than the NPC's aggro range, and the grid hands over those near enough
        // in id order (the order of `scanning`). Nothing in the scan moves a client.
        let client_grid = (scanning.len() >= 32).then(|| {
            crate::spatial_grid::SpatialGrid::from_positions(
                100.0,
                scanning
                    .iter()
                    .filter_map(|id| self.entity.clients.get(id))
                    .map(|c| (c.id, c.position)),
            )
        });
        // the mobs with an owner in the zone, asked before the NPCs are borrowed to change; only a client
        // due for a scan makes anyone ask
        let owned: std::collections::HashSet<u16> = self
            .entity
            .npcs
            .values()
            .filter(|n| !scanning.is_empty() && self.entity.aggro_owner_of(n).is_some())
            .map(|n| n.id)
            .collect();
        for n in self
            .entity
            .npcs
            .values_mut()
            // (the target is picked in AI_Process: not for a sleeping NPC)
            .filter(|n| {
                n.spawned && !n.p_depop && !n.asleep && n.current_hp > 0 && n.aura.is_none()
            })
        {
            // no client to scan, no one hated, no target to drop and no taunt: nothing below would change it
            if scanning.is_empty()
                && n.combat.hate.is_empty()
                && n.combat.target.is_none()
                && crate::npc::improved_taunt_caster(n).is_none()
            {
                continue;
            }
            let a: Body = (&*n).into();
            let radius = n.aggro_range();
            // CheckWillAggro (aggro.cpp:396-398): a mob with an owner never aggros on a client by itself
            let npc_owned = owned.contains(&n.id);
            let near: Vec<u16>;
            let scan_clients: &[u16] = if npc_owned {
                &[]
            } else if let Some(g) = &client_grid {
                near = g.near(a.pos, radius);
                &near
            } else {
                scanning.as_slice()
            };
            for c in scan_clients
                .iter()
                .filter_map(|id| self.entity.clients.get(id))
            {
                let b: Body = c.into();
                if n.combat.hate.contains(c.id) || dist_squared(a, b) > radius * radius {
                    continue;
                }
                // CheckWillAggro: an underwater-only NPC leaves a client out of the water alone
                if n.npc_type.underwater && c.last_region != eq_map::water::RegionType::WATER.0 {
                    continue;
                }
                // CheckWillAggro(client) then AddToHateList(client, 25); an NPC that cannot be
                // drawn into a fight by a client (AggroImmunity, ClientAggroImmunity) stops the scan
                let special = &n.ai.special;
                if special[24] != 0 || special[49] != 0 {
                    break;
                }
                let target_in_reach = n.combat.target.and_then(|t| {
                    self.entity
                        .clients
                        .get(&t)
                        .map(Body::from)
                        .or_else(|| alive.get(&t).map(|o| o.body))
                });
                let w = crate::aggro::WillAggro {
                    victim_client: true,
                    victim_blocked: !c.connected()
                        || crate::spell_invis::is_invisible(
                            &c.mob,
                            c.combat.hidden,
                            &n.mob,
                            if c.combat.improved_hidden {
                                n.npc_type.see_improved_hide != 0
                            } else {
                                n.npc_type.see_hide != 0 || n.npc_type.see_improved_hide != 0
                            },
                            c.combat.sneaking && behind(b, a),
                        ),
                    npc_owned,
                    victim_pet_exempt: false,
                    victim_npc_immune: false,
                    victim_is_owner: false,
                    axis: std::array::from_fn(|i| (b.pos[i] - a.pos[i]).abs()),
                    dist2: dist_squared(a, b),
                    aggro_range: radius,
                    engaged: !n.combat.hate.is_empty(),
                    proximity_aggro: special[PROXIMITY_AGGRO] != 0,
                    undead: n.bodytype == 3,
                    frustrated: n.is_rooted()
                        && target_in_reach.is_none_or(|t| !in_range(a, t, hitbox, true)),
                    in_combat_range: in_range(a, b, hitbox, true),
                    npc_level: n.level,
                    npc_int: n.npc_type.combat.intelligence,
                    always_aggro: n.npc_type.combat.always_aggro,
                    victim_sitting: c.combat.sitting(),
                    con: self.rules.f().level_con(&r.formula, c.level, n.level),
                    victim_faction: 0,
                    npc_faction: self.combat_data.primary_faction(n.npc_type.combat.faction),
                };
                let npc_faction = w.npc_faction;
                let combat_data = &self.combat_data;
                let rules = crate::aggro::AggroRules::from(r);
                if w.pass(
                    &rules,
                    // mob->GetReverseFactionCon(this): the client's standing with the NPC
                    || {
                        crate::faction::client_reverse_faction_con(
                            c,
                            n,
                            npc_faction,
                            combat_data,
                            r,
                            z.can_combat,
                        )
                    },
                    || {
                        crate::bonuses::ItemBonuses::calc(c, r)
                            .to_stat_bonuses()
                            .heroic_cha
                            / 25
                    },
                    z.spawns.random.as_mut(),
                ) && (z.spawns.map.is_none()
                    || crate::movement::check_los_fn(
                        z.spawns.map.as_ref(),
                        n,
                        b.pos[0],
                        b.pos[1],
                        b.pos[2],
                        b.size,
                    ))
                {
                    n.ai.primary_aggro = true;
                    let rampage = n.rampage_ability();
                    let bonus = crate::aggro::initial_aggro_bonus(r, n);
                    n.combat.add_hate(c.id, 25 + bonus, 0, rampage);
                }
            }
            let owner = n.pet.as_ref().map(|p| p.owner);
            // `Mob::AI_Process`: a rooted NPC (without `SpecialAbility::IgnoreRootAggroRules`) or a blind one
            // fights the closest entity of its hate list (`HateList::GetClosestEntOnHateList`: the distance
            // without z; of two at the same distance the later entry), whatever the hate
            if (n.is_rooted() && n.ai.special[IGNORE_ROOT_AGGRO_RULES] == 0)
                || n.mob.buffs.stats.more.is_blind
            {
                let mut closest: Option<(u16, f32)> = None;
                for h in n.combat.hate.ids() {
                    let at = match self.entity.clients.get(&h) {
                        Some(c) if c.connected() && !c.zoning && !c.combat.dead => {
                            Body::from(c).pos
                        }
                        Some(_) => continue,
                        None => match alive.get(&h) {
                            Some(o) if owner != Some(h) => o.body.pos,
                            _ => continue,
                        },
                    };
                    let d = (at[0] - a.pos[0]).powi(2) + (at[1] - a.pos[1]).powi(2);
                    if closest.is_none_or(|(_, best)| d <= best) {
                        closest = Some((h, d));
                    }
                }
                n.combat.target = closest.map(|(h, _)| h);
                continue;
            }
            // a focused pet keeps the target it has and never asks ImprovedTaunt (mob_ai.cpp:1075-1086): only one without a
            // target takes the hate top
            let focused = n
                .pet
                .as_ref()
                .is_some_and(|p| p.focused && p.pet_type != crate::pets::pet_type::SWARM);
            if focused && n.combat.target.is_some() {
                continue;
            }
            // Mob::ImprovedTaunt() (before the hate top is taken): lock on the caster of the taunt buff; a caster
            // that is gone fades the buff
            if !focused && let Some(caster) = crate::npc::improved_taunt_caster(n) {
                if let Some(t) =
                    caster.filter(|t| self.entity.clients.contains_key(t) || alive.contains_key(t))
                {
                    n.combat.target = Some(t);
                    continue;
                }
                taunt_fades.push((n.id, n.buffs.stats.more.improved_taunt[2]));
            }
            n.combat.target = pick.most_hate(n);
        }
        for (id, slot) in taunt_fades {
            if let Ok(slot) = usize::try_from(slot) {
                self.fade_spell_buff(id, slot);
            }
        }
    }
}

pub(crate) fn mob_health(id: u16, current: i64, max: i64) -> Vec<u8> {
    let [lo, hi] = id.to_le_bytes();
    vec![
        lo,
        hi,
        (current.max(0).saturating_mul(100) / max.max(1)).min(100) as u8,
    ]
}

pub(crate) fn weapon_damage_bonus(level: u8, weapon: Option<&ItemInstance>) -> i64 {
    let level = i32::from(level);
    let mut bonus = 1 + (level - 28) / 3;
    let Some(w) = weapon else {
        return i64::from(bonus);
    };
    let delay = i32::from(w.item.Delay);
    let delay_bonus = match delay {
        0..=39 => 0,
        40..=42 => (delay - 40) / 3 + 1,
        43..=44 => (delay - 40) / 3 + 2,
        _ => (delay - 40) / 3 + 3,
    };
    // EQ::ItemData::IsType1HWeapon
    if matches!(w.item.ItemType, 0 | 2 | 3 | 45) {
        return i64::from((bonus + delay_bonus) as u8);
    }
    if delay <= 27 {
        return i64::from((bonus + 1) as u8);
    }
    if level > 29 {
        bonus += (level - 30) / 5 + 1;
        if level > 50 {
            let extra = match level {
                68.. => 5,
                60.. => 4,
                59 => 3,
                57..=58 => 2,
                55..=56 => 1,
                _ => 0,
            };
            bonus += 1 + (level - 50 + extra) * delay / 40;
        }
    }
    i64::from((bonus + delay_bonus) as u8)
}

/// `Mob::GetWeaponDamageBonus(weapon, offhand = true)`: the Sinister Strikes bonus of a one hand weapon (a
/// two hand weapon or no weapon takes the main hand's formula).
pub(crate) fn weapon_damage_bonus_offhand(
    level: u8,
    weapon: Option<&ItemInstance>,
    alt_formula: bool,
) -> i64 {
    let Some(w) = weapon.filter(|w| matches!(w.item.ItemType, 0 | 2 | 3 | 45)) else {
        return weapon_damage_bonus(level, weapon);
    };
    let (level, delay) = (i32::from(level), i32::from(w.item.Delay));
    let scale = (level - 40) / 3 * (delay / 30);
    let bonus = if !alt_formula {
        1 + scale
    } else if delay <= 19 {
        5 + scale
    } else if delay <= 23 {
        6 + scale
    } else {
        7 + scale
    };
    i64::from(bonus as u8)
}

/// `Mob::DoDamageCaps`
fn damage_cap(level: u8, class: u8, base: i64, rules: &Rules) -> i64 {
    let level = i32::from(level);
    let stop = rules.i("Combat:LevelToStopDamageCaps");
    if stop != 0 && stop <= level {
        return base;
    }
    let kind = match class {
        class::CLERIC | class::DRUID | class::SHAMAN => 1,
        class::NECROMANCER | class::WIZARD | class::MAGICIAN | class::ENCHANTER => 2,
        _ => 0,
    };
    let cap = match level {
        125.. => 7 * level,
        110.. => 6 * level,
        90.. => 5 * level,
        70.. => 4 * level,
        40.. => [200, 80, 40][kind],
        30.. => [60, 26, 18][kind],
        20.. => [30, 20, 12][kind],
        10.. => [14, 12, 10][kind],
        _ => [10, 9, 6][kind],
    };
    base.min(i64::from(cap))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `Mob::GetSkillByItemType` (the skill limit of a spell proc): a bow is Archery, a thrown item Throwing,
    /// martial and unknown types Hand to Hand. Before, a ranged weapon's proc was limited as Hand to Hand.
    /// `Mob::DoOffHandAttackRounds` (attack.cpp:6945): an NPC with a weapon in its secondary slot dual wields without
    /// the DualWield ability. Before, only the ability (or live quad) did.
    #[test]
    fn an_npc_with_a_secondary_weapon_dual_wields() {
        let mut n = Npc::new(std::sync::Arc::new(Default::default()), 0, [0.0; 4], None);
        let m = npc_mob(&n, &CombatData::default(), &Rules::default());
        assert!(!npc_dual_wields(&n, &m, true));
        n.equipment[SLOT_SECONDARY as usize] = Some(std::sync::Arc::new(eq_rof2::pod::zeroed()));
        assert!(npc_dual_wields(&n, &m, false));
    }

    /// A level 65 human warrior wearing an item that gives `agi` agility and `atk` attack in the ear slot.
    fn warrior_with(agi: u32, atk: i32) -> (Client, Rules) {
        let rules = Rules::default();
        let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &rules);
        (c.level, c.class_, c.pp.race) = (65, 1, 1);
        let mut d: crate::item_data::ItemData = eq_rof2::pod::zeroed();
        d.ID = 9100;
        d.Slots = 0xffff_ffff;
        d.Races = 0xffff;
        d.Classes = 0xffff;
        d.AAgi = agi as _;
        d.Attack = atk;
        let mut serials = crate::item_instance::Serials::default();
        let inst = ItemInstance::create_base(std::sync::Arc::new(d), 1, &mut serials);
        c.items.inv.put_item(1, inst);
        (c, rules)
    }

    /// `Client::HasSkill` is `GetSkill > 0 && CanHaveSkill` (client.cpp:3171-3187): a skill the class has no cap for at `Character:MaxLevel`
    /// (set by `#setskill`, a script or old data) is not had, so `CanThisClassBlock` and its kin say no (mob.cpp:4694-4727); a
    /// capped skill still at 0 is not had either.
    #[test]
    fn a_skill_the_class_cannot_have_does_not_avoid_hits() {
        // (the class, the skill the avoidance asks for): a warrior parries and blocks, a monk dodges, a rogue ripostes
        for (class, skill_id) in [
            (class::WARRIOR, skill::PARRY),
            (class::MONK, skill::DODGE),
            (class::ROGUE, skill::RIPOSTE),
            (class::PALADIN, skill::BLOCK),
        ] {
            let (mut c, rules) = warrior_with(0, 0);
            c.class_ = class;
            c.pp.skills[skill_id] = 50;
            let max = rules.i("Character:MaxLevel").clamp(0, 255) as u8;
            let can = |c: &Client, db: &CombatData| {
                let m = client_mob(c, db, &rules);
                let f = rules.f();
                match skill_id {
                    skill::PARRY => f.can_this_class_parry(&m),
                    skill::DODGE => f.can_this_class_dodge(&m),
                    skill::RIPOSTE => f.can_this_class_riposte(&m),
                    _ => f.can_this_class_block(&m),
                }
            };
            let mut db = CombatData::default();
            assert!(!can(&c, &db), "class {class} has no cap for {skill_id}");
            db.caps.insert((class, max, skill_id as u8), 200);
            assert!(can(&c, &db), "with a cap");
            c.pp.skills[skill_id] = 0;
            assert!(!can(&c, &db), "a capped skill still at 0");
        }
    }

    /// `CanHaveSkill` goes through every class of the character (`Client::MaxSkill`, `ZoneHooks::class_mask`): a skill another class of a
    /// multiclass character has a cap for is had.
    #[test]
    fn a_multiclass_character_has_the_skills_of_its_other_classes() {
        let (mut c, rules) = warrior_with(0, 0);
        c.class_ = class::WARRIOR;
        c.pp.skills[skill::PARRY] = 50;
        let max = rules.i("Character:MaxLevel").clamp(0, 255) as u8;
        let mut db = CombatData::default();
        db.caps.insert((class::ROGUE, max, skill::PARRY as u8), 200);
        assert!(
            !client_mob(&c, &db, &rules).has_skill[skill::PARRY],
            "one class"
        );
        c.class_mask = (1 << class::WARRIOR) | (1 << class::ROGUE);
        assert!(
            client_mob(&c, &db, &rules).has_skill[skill::PARRY],
            "two classes"
        );
    }

    /// Mob::HasClass with a class mask: a class id of 32 and above (the bare-handed second swing asks for 34,
    /// `MonkGM`) is in no mask. Before, asking for it panicked in debug and answered yes to any Cleric's mask
    /// in release.
    #[test]
    fn a_class_past_the_mask_is_not_in_it() {
        let (mut c, _rules) = warrior_with(0, 0);
        c.class_mask = (1 << class::CLERIC) | (1 << class::WARRIOR);
        assert!(c.has_class(class::CLERIC));
        for k in [32, 34, 255] {
            assert!(!c.has_class(k), "{k}");
        }
    }

    /// `CanThisClassDualWield` asks `HasSkill(DualWield)` (mob.cpp:4636): a Dual Wield value on a class with no cap for it is not a
    /// skill the client has, so it swings one hand.
    #[test]
    fn dual_wield_needs_a_cap_for_the_class_too() {
        let (mut c, rules) = warrior_with(0, 0);
        c.class_ = class::WARRIOR;
        c.pp.skills[skill::DUAL_WIELD] = 50;
        c.items.inv.put_item(
            SLOT_PRIMARY as i16,
            crate::item_instance::ItemInstance::new(
                std::sync::Arc::new(eq_rof2::pod::zeroed()),
                0,
                &mut crate::item_instance::Serials::default(),
            ),
        );
        let max = rules.i("Character:MaxLevel").clamp(0, 255) as u8;
        let mut db = CombatData::default();
        assert!(!can_dual_wield(&c, &db, &rules), "no cap");
        db.caps
            .insert((class::WARRIOR, max, skill::DUAL_WIELD as u8), 200);
        assert!(can_dual_wield(&c, &db, &rules), "a cap");
        c.pp.skills[skill::DUAL_WIELD] = 0;
        assert!(!can_dual_wield(&c, &db, &rules), "a cap, not trained");
    }

    /// `Mob::GetATK()` is `ATK + itembonuses.ATK + spellbonuses.ATK`, and the client's `ATK` field already holds the item and
    /// spell attack (`Client::CalcATK`): they count twice, which `Mob::offense` halves (attack.cpp:1015). A worn 50
    /// attack gave the offense 25, not 50 (found by `diff_stats`: C++ 66, Rust 41).
    #[test]
    fn a_clients_atk_counts_the_item_attack_twice() {
        let (mut c, rules) = warrior_with(0, 50);
        c.calc_bonuses(&CombatData::default(), &rules);
        let m = client_mob(&c, &CombatData::default(), &rules);
        assert_eq!(m.itembonuses.atk, 50);
        assert_eq!(m.atk, 100);
    }

    /// `Client::CalcBonuses` calls `CalcAC()` before `CalcAGI()` (bonuses.cpp:77): an item that adds agility shows in the
    /// mitigation AC (`GetAGI() / 20`) after the next calculation, not at once. Found by `diff_stats`: the stats window
    /// said 30 where upstream said 29 right after the item was put on.
    #[test]
    fn the_mitigation_ac_reads_the_agility_of_the_calculation_before() {
        let (mut c, rules) = warrior_with(0, 0);
        let db = CombatData::default();
        for _ in 0..2 {
            c.calc_bonuses(&db, &rules);
        }
        let before = client_mob(&c, &db, &rules).mitigation_ac;
        let (worn, _) = warrior_with(120, 0);
        c.items = worn.items;
        c.calc_bonuses(&db, &rules);
        assert_eq!(
            client_mob(&c, &db, &rules).mitigation_ac,
            before,
            "the agility is not in the AC yet"
        );
        c.calc_bonuses(&db, &rules);
        assert!(
            client_mob(&c, &db, &rules).mitigation_ac > before,
            "the next calculation has it"
        );
    }

    #[test]
    fn skill_by_item_type_knows_the_ranged_weapons() {
        assert_eq!(skill_by_item_type(5), skill::ARCHERY);
        assert_eq!(skill_by_item_type(7), skill::THROWING);
        assert_eq!(skill_by_item_type(19), skill::THROWING);
        assert_eq!(skill_by_item_type(0), skill::ONE_HAND_SLASHING);
        assert_eq!(skill_by_item_type(45), skill::HAND_TO_HAND);
    }
    use crate::random::Scripted;

    /// `Mob::_appearance` of a client: all five states, from its own packet and from a script
    /// (`SetAppearance`), and others see it when they zone in (FillSpawnStruct StandState).
    #[tokio::test(flavor = "current_thread")]
    async fn a_client_keeps_all_five_appearances() {
        use crate::client::{Client, ClientState};
        let (mut s, _) = crate::itest::server(
            0,
            crate::itest::dead_db(),
            vec![crate::itest::test_zone_row()],
        );
        s.zone = Some(crate::zone::Zone::new(
            &s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0,
        ));
        let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
        c.client_state = ClientState::Connected;
        let id = s.entity.add_client(c);
        let seen = |s: &Server| {
            let c = &s.entity.clients[&id];
            (s.client_info(c).appearance, {
                c.fill_spawn_struct(false).spawn.StandState
            })
        };
        for (value, ea) in [(100u32, 0u8), (110, 1), (111, 2), (115, 3), (105, 4)] {
            let mut b = id.to_le_bytes().to_vec();
            b.extend(14u16.to_le_bytes());
            b.extend(value.to_le_bytes());
            s.animation_appearance(id, value, &b);
            assert_eq!(seen(&s), (ea, value as u8), "packet {value}");
            s.quest_set_appearance(id, 0, true);
            s.quest_set_appearance(id, u32::from(ea), true);
            assert_eq!(seen(&s), (ea, value as u8), "script {ea}");
        }
        // SetAppearance of the appearance it has says nothing (mob.cpp:4448)
        s.cl(id).unwrap().outbox.clear();
        s.quest_set_appearance(id, 4, false);
        assert!(s.entity.clients[&id].outbox.is_empty());
        // ignore_self: the client itself hears only of a change without it
        s.quest_set_appearance(id, 1, true);
        assert!(s.entity.clients[&id].outbox.is_empty());
        s.quest_set_appearance(id, 2, false);
        assert_eq!(s.entity.clients[&id].outbox.len(), 1);
    }

    /// What the client says of itself by OP_SpawnAppearance: an invisibility or a hide it dropped, /anon and
    /// /roleplay (world's who list hears of it), /autosplit, the helm, the corpse consents, a sneak it ended,
    /// and a cast that sitting down breaks. Before, all but stand, sit and /afk were dropped: a player who
    /// came out of hiding stayed hidden for the NPCs.
    #[tokio::test(flavor = "current_thread")]
    async fn the_client_s_own_appearance_packets_reach_the_zone_state() {
        use crate::client::{Client, ClientState, ConnState};
        use crate::servertalk::{LinkEvent, OP_CLIENT_LIST};
        crate::timer::set_for_test(0);
        let (mut s, _) = crate::itest::server(
            0,
            crate::itest::dead_db(),
            vec![crate::itest::test_zone_row()],
        );
        s.zone = Some(crate::zone::Zone::new(
            &s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0,
        ));
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        s.world.on_event(&LinkEvent::Connected(tx));
        let mut ids = vec![];
        for name in ["Hider", "Watcher"] {
            let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
            c.client_state = ClientState::Connected;
            c.conn_state = ConnState::ClientConnectFinished;
            c.name = name.as_bytes().to_vec();
            c.class_ = 9;
            c.account_id = 7;
            c.data_loaded = true;
            ids.push(s.entity.add_client(c));
        }
        let (id, watcher) = (ids[0], ids[1]);
        let packet = |who: u16, ty: u16, parameter: u32| {
            let mut b = who.to_le_bytes().to_vec();
            b.extend(ty.to_le_bytes());
            b.extend(parameter.to_le_bytes());
            b
        };
        // what the watcher was sent of the hider, and nothing goes back to the hider
        let seen = |s: &mut Server| -> Vec<(u16, u32)> {
            assert!(
                !s.entity.clients[&id]
                    .outbox
                    .iter()
                    .any(|(op, _)| *op == OP_SpawnAppearance),
                "the sender is not told its own appearance"
            );
            s.entity
                .clients
                .get_mut(&watcher)
                .unwrap()
                .outbox
                .drain(..)
                .filter(|(op, d)| *op == OP_SpawnAppearance && d[..2] == id.to_le_bytes())
                .map(|(_, d)| {
                    (
                        u16::from_le_bytes([d[2], d[3]]),
                        u32::from_le_bytes([d[4], d[5], d[6], d[7]]),
                    )
                })
                .collect()
        };
        let mut now = 0;
        let mut later = |ms: u32| {
            now += ms;
            crate::timer::set_for_test(now);
        };

        // hidden and invisible without a buff: parameter 1 is not the client's to say, 0 ends both
        let c = s.entity.clients.get_mut(&id).unwrap();
        (c.combat.hidden, c.combat.improved_hidden) = (true, true);
        (c.mob.invisible, c.mob.nobuff_invisible) = (1, 1);
        s.handle_spawn_appearance(id, &packet(id, APPEARANCE_INVISIBILITY, 1));
        assert!(s.entity.clients[&id].combat.hidden);
        assert_eq!(seen(&mut s), []);
        s.handle_spawn_appearance(id, &packet(id, APPEARANCE_INVISIBILITY, 0));
        let c = &s.entity.clients[&id];
        assert!(!c.combat.hidden && !c.combat.improved_hidden);
        assert_eq!((c.mob.invisible, c.mob.nobuff_invisible), (0, 0));
        assert_eq!(seen(&mut s), [(APPEARANCE_INVISIBILITY, 0)]);

        // /anon inside the 250 ms of the toggle timer is dropped; after it the flag, the relay and world
        s.handle_spawn_appearance(id, &packet(id, APPEARANCE_ANONYMOUS, 1));
        assert_eq!({ s.entity.clients[&id].pp.anon }, 0);
        while rx.try_recv().is_ok() {}
        for (parameter, anon) in [(1, 1), (2, 2), (3, 2), (0, 0)] {
            later(300);
            s.handle_spawn_appearance(id, &packet(id, APPEARANCE_ANONYMOUS, parameter));
            assert_eq!({ s.entity.clients[&id].pp.anon }, anon);
            assert_eq!(seen(&mut s), [(APPEARANCE_ANONYMOUS, parameter)]);
            let mut told = 0;
            while let Ok(f) = rx.try_recv() {
                told += usize::from(
                    eq_servertalk::parse_message(&f[5..])
                        .is_some_and(|(op, _)| op == OP_CLIENT_LIST),
                );
            }
            assert_eq!(told, 1, "world's who list hears of /anon {parameter}");
        }
        later(300);
        s.handle_spawn_appearance(id, &packet(id, APPEARANCE_ANONYMOUS, 9));
        assert_eq!(seen(&mut s), []);

        // /autosplit is the client's own business
        s.handle_spawn_appearance(id, &packet(id, APPEARANCE_SPLIT, 1));
        assert_eq!({ s.entity.clients[&id].pp.autosplit }, 1);
        s.handle_spawn_appearance(id, &packet(id, APPEARANCE_SPLIT, 0));
        assert_eq!({ s.entity.clients[&id].pp.autosplit }, 0);
        assert_eq!(seen(&mut s), []);

        // the helm
        later(300);
        s.handle_spawn_appearance(id, &packet(id, APPEARANCE_SHOW_HELM, 1));
        assert_eq!({ s.entity.clients[&id].pp.showhelm }, 1);
        assert_eq!(seen(&mut s), [(APPEARANCE_SHOW_HELM, 1)]);
        s.handle_spawn_appearance(id, &packet(id, APPEARANCE_SHOW_HELM, 0));
        assert_eq!(
            { s.entity.clients[&id].pp.showhelm },
            1,
            "a second toggle inside 250 ms is dropped"
        );

        // the three corpse consents
        for (ty, read) in [
            (APPEARANCE_GROUP_AUTO_CONSENT, 0),
            (APPEARANCE_RAID_AUTO_CONSENT, 1),
            (APPEARANCE_GUILD_AUTO_CONSENT, 2),
        ] {
            let flags = |s: &Server| {
                let pp = &s.entity.clients[&id].pp;
                [pp.groupAutoconsent, pp.raidAutoconsent, pp.guildAutoconsent][read]
            };
            s.handle_spawn_appearance(id, &packet(id, ty, 1));
            assert_eq!(flags(&s), 1);
            s.handle_spawn_appearance(id, &packet(id, ty, 0));
            assert_eq!(flags(&s), 0);
        }
        assert_eq!(seen(&mut s), []);

        // a sneak the client ends; a sneak it claims to start is not taken
        s.handle_spawn_appearance(id, &packet(id, APPEARANCE_SNEAK, 0));
        assert_eq!(seen(&mut s), [], "not sneaking: nothing to end");
        s.entity.clients.get_mut(&id).unwrap().combat.sneaking = true;
        s.handle_spawn_appearance(id, &packet(id, APPEARANCE_SNEAK, 1));
        assert!(s.entity.clients[&id].combat.sneaking);
        s.handle_spawn_appearance(id, &packet(id, APPEARANCE_SNEAK, 0));
        assert!(!s.entity.clients[&id].combat.sneaking);
        assert_eq!(seen(&mut s), [(APPEARANCE_SNEAK, 0)]);

        // a packet about another spawn changes nothing
        later(300);
        s.handle_spawn_appearance(id, &packet(watcher, APPEARANCE_ANONYMOUS, 1));
        assert_eq!({ s.entity.clients[&watcher].pp.anon }, 0);
        assert_eq!({ s.entity.clients[&id].pp.anon }, 0);
    }

    /// Sinister Strikes (SE 249): the offhand bonus of a one hand weapon, both formulas.
    #[test]
    fn sinister_strikes_offhand_bonus() {
        let mut serials = crate::item_instance::Serials::default();
        let mut hand = |delay: u8| {
            ItemInstance::new(
                crate::item_instance::test_item(1, |d| {
                    d.ItemType = 0;
                    d.Delay = delay;
                }),
                0,
                &mut serials,
            )
        };
        // level 52: (52 - 40) / 3 = 4, delay 30 gives a factor of 1
        let w = hand(30);
        assert_eq!(weapon_damage_bonus_offhand(52, Some(&w), false), 5);
        assert_eq!(weapon_damage_bonus_offhand(52, Some(&w), true), 11);
        let slow = hand(20);
        assert_eq!(weapon_damage_bonus_offhand(52, Some(&slow), true), 6);
        // nothing in the hand: the main hand formula
        assert_eq!(
            weapon_damage_bonus_offhand(52, None, false),
            weapon_damage_bonus(52, None)
        );
    }

    #[test]
    fn reach_uses_size_and_upstream_vertical_los_exception() {
        let a = Body {
            pos: [0.0; 4],
            size: 5.0,
            race: 1,
            flying: false,
            fleeing: false,
        };
        let mut b = Body {
            pos: [16.0, 0.0, 25.0, 0.0],
            ..a
        };
        assert!(!in_range(a, b, 1.0, false));
        assert!(in_range(a, b, 1.0, true));
        b.pos[0] = 16.01;
        assert!(!in_range(a, b, 1.0, true));
        b.race = 49;
        assert!(in_range(a, b, 1.0, true));
        // Mob::CombatRange: a fleeing (not blind) target triples the squared reach
        b.race = 1;
        b.pos = [20.0, 0.0, 0.0, 0.0];
        assert!(!in_range(a, b, 1.0, true));
        b.fleeing = true;
        assert!(in_range(a, b, 1.0, true));
    }

    #[test]
    fn facing_preserves_client_heading_wrap() {
        let a = Body {
            pos: [0.0, 0.0, 0.0, 500.0],
            size: 6.0,
            race: 1,
            flying: false,
            fleeing: false,
        };
        let b = Body {
            pos: [0.1, 10.0, 0.0, 0.0],
            ..a
        };
        assert!(is_facing(a, b));
        assert!(!is_facing(
            Body {
                pos: [0.0, 0.0, 0.0, 256.0],
                ..a
            },
            b
        ));
    }

    #[test]
    fn resolver_keeps_protocol_outcome_codes() {
        let mut a = Mob {
            is_npc: true,
            level: 1,
            ..Default::default()
        };
        let d = Mob {
            is_client: true,
            level: 1,
            sitting: true,
            ..Default::default()
        };
        let r = eq_formulas::Rules::default();
        let mut script = Scripted::default();
        let mut rng = FormulaRandom(&mut script);
        let hit = DamageHitInfo {
            base_damage: -1,
            skill: skill::HAND_TO_HAND,
            ..Default::default()
        };
        let (immune, _) = resolve(&eq_formulas::Vanilla, &mut a, &d, &r, hit, false, &mut rng);
        assert_eq!(immune.damage_done, DMG_INVULNERABLE);
        let hit = DamageHitInfo {
            base_damage: 5,
            skill: skill::HAND_TO_HAND,
            ..Default::default()
        };
        let (landed, _) = resolve(&eq_formulas::Vanilla, &mut a, &d, &r, hit, false, &mut rng);
        assert!(landed.damage_done > 0);
        assert_eq!(mob_health(0x1234, 2, 3), [0x34, 0x12, 66]);
    }

    /// NPC::Attack: a looted weapon decides the NPC's skill (a 2H slasher slashes, a bow shoots); the primary
    /// hand falls back to the off hand's weapon, and an off hand item that is no one-handed weapon does not swing.
    #[test]
    fn an_npcs_equipped_weapon_sets_its_skill() {
        use std::sync::Arc;
        let item = |t: u8| {
            let mut w: crate::item_data::ItemData = eq_rof2::pod::zeroed();
            w.ItemType = t;
            Some(Arc::new(w))
        };
        let mut n = Npc::new(Arc::new(Default::default()), 0, [0.0; 4], None);
        assert_eq!(npc_swing_weapon_skill(&n, SLOT_PRIMARY), None);
        n.equipment[SLOT_PRIMARY as usize] = item(1);
        assert_eq!(
            npc_swing_weapon_skill(&n, SLOT_PRIMARY),
            Some(Some(skill::TWO_HAND_SLASHING))
        );
        n.equipment[SLOT_PRIMARY as usize] = None;
        n.equipment[SLOT_SECONDARY as usize] = item(5);
        assert_eq!(
            npc_swing_weapon_skill(&n, SLOT_PRIMARY),
            Some(Some(skill::ARCHERY))
        );
        assert_eq!(npc_swing_weapon_skill(&n, SLOT_SECONDARY), Some(None));
        n.equipment[SLOT_SECONDARY as usize] = item(2);
        assert_eq!(
            npc_swing_weapon_skill(&n, SLOT_SECONDARY),
            Some(Some(skill::ONE_HAND_PIERCING))
        );
    }

    /// DoAttack: a strike through bonus also saves an avoided special attack (not only the auto attack).
    #[test]
    fn a_special_attack_strikes_through_too() {
        let r = eq_formulas::Rules::default();
        // an enraged mob ripostes whatever comes from its front
        let d = Mob {
            is_npc: true,
            level: 50,
            enraged: true,
            ..Default::default()
        };
        let swing = |a: &mut Mob| {
            let mut script = Scripted::default();
            let mut rng = FormulaRandom(&mut script);
            let hit = DamageHitInfo {
                base_damage: 10,
                skill: 30, // kick
                ..Default::default()
            };
            resolve(&eq_formulas::Vanilla, a, &d, &r, hit, false, &mut rng).0
        };
        let mut a = Mob {
            is_npc: true,
            level: 50,
            ..Default::default()
        };
        assert_eq!(
            swing(&mut a).damage_done,
            DMG_RIPOSTED,
            "avoided without the bonus"
        );
        a.spellbonuses.strike_through = 100;
        assert!(swing(&mut a).strike_through);
    }

    /// SE 185 / 186 / 220 in the melee resolver: a damage modifier scales the hit, a minimum raises it, a
    /// flat skill damage adds to it.
    #[test]
    fn hundred_hands_stretches_the_delay_by_its_tenth_percent_or_percent() {
        assert_eq!(hundred_hands_delay(3000, 3000, 0, false), 3000);
        // -50: half the raw delay is taken off the hasted one
        assert_eq!(hundred_hands_delay(3000, 3000, -50, false), 1500);
        assert_eq!(hundred_hands_delay(3000, 3000, -500, true), 1500);
        assert_eq!(hundred_hands_delay(3000, 2000, 100, false), 5000);
    }

    #[test]
    fn spell_damage_effects_change_the_melee_hit() {
        let r = eq_formulas::Rules::default();
        let d = Mob {
            is_client: true,
            level: 1,
            sitting: true,
            ..Default::default()
        };
        let run = |mut a: Mob| {
            let mut script = Scripted::default();
            let mut rng = FormulaRandom(&mut script);
            let hit = DamageHitInfo {
                base_damage: 100,
                skill: skill::HAND_TO_HAND,
                ..Default::default()
            };
            resolve(&eq_formulas::Vanilla, &mut a, &d, &r, hit, false, &mut rng)
                .0
                .damage_done
        };
        let base = Mob {
            is_npc: true,
            level: 1,
            ..Default::default()
        };
        let plain = run(base.clone());
        let mut boosted = base.clone();
        boosted.spellbonuses.damage_modifier[eq_formulas::mob::ALL_SKILLS] = 100;
        assert!(run(boosted) > plain);
        let mut flat = base.clone();
        flat.spellbonuses.skill_damage_amount[skill::HAND_TO_HAND] = 40;
        assert_eq!(run(flat), plain + 40);
        let mut floor = base;
        floor.spellbonuses.min_damage_modifier[eq_formulas::mob::ALL_SKILLS] = 300;
        assert!(run(floor) >= 300);
    }

    // Upstream Client::Process (client_process.cpp:398-440): attack_timer.Check() resets the timer
    // before the range/facing checks, so a failed check loses that round (only the primary hand
    // prints the "too far" message) and the next swing comes on the next ready tick.
    // Mob::AI_Process returns before the attack code while a mob runs from its fear point (reported
    // from a live server: a fleeing monster kept hitting with its back turned). Rooted, it fights.
    #[tokio::test]
    async fn a_fleeing_npc_does_not_swing() {
        use crate::client::{ClientState, ConnState};
        use crate::npc_types::NpcType;
        use std::sync::Arc;

        let (mut s, _) = crate::itest::server(
            0,
            crate::itest::dead_db(),
            vec![crate::itest::test_zone_row()],
        );
        let mut z = crate::zone::Zone::new(&s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0);
        z.can_combat = true;
        s.zone = Some(z);
        crate::timer::set_for_test(1000);
        let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
        c.class_ = 1;
        c.level = 1;
        c.client_state = ClientState::Connected;
        c.conn_state = ConnState::ClientConnectFinished;
        c.position = [1.0, 6.0, 3.0, 0.0];
        c.current_hp = 50;
        let id = s.entity.add_client(c);
        let t = NpcType {
            class_: 1,
            level: 1,
            max_hp: 1000,
            current_hp: 1000,
            // a mobile NPC: a run speed of 0 roots it for good and it fights where it stands
            runspeed: 1.25,
            ..Default::default()
        };
        let npc = s.add_npc(Npc::new(Arc::new(t), 0, [3.0, 6.0, 3.0, 0.0], None));
        let n = s.entity.npcs.get_mut(&npc).unwrap();
        n.combat.target = Some(id);
        n.ai.flee_mode = true;
        n.ai.currently_fleeing = true;
        // the first tick of a fight starts the attack timer and swings: neither happens on the run
        s.npc_melee_tick(npc).await;
        assert!(!s.entity.npcs[&npc].combat.timers.primary.enabled());
        // rooted, the mob fights where it stands
        s.entity.npcs.get_mut(&npc).unwrap().buffs.rooted = true;
        s.npc_melee_tick(npc).await;
        assert!(s.entity.npcs[&npc].combat.timers.primary.enabled());
        // and with fear pathing off the flag stops nothing
        let n = s.entity.npcs.get_mut(&npc).unwrap();
        n.buffs.rooted = false;
        n.combat.timers.primary.disable();
        s.rules.set("Combat:EnableFearPathing", "false");
        s.npc_melee_tick(npc).await;
        assert!(s.entity.npcs[&npc].combat.timers.primary.enabled());
    }

    /// NPC::SetAttackTimer (attack.cpp:6727) sets the timer of `attack_timer(2000)` (mob.cpp:105) with
    /// `SetAtTrigger(speed, true, true)` (timer.cpp:147), which does not restart the clock: an NPC that has just
    /// appeared swings once its delay has run since its making (a swing that shows in the timer's restart), an older
    /// one at its first tick.
    #[tokio::test]
    async fn a_new_npcs_first_swing_waits_for_its_delay() {
        use crate::client::{ClientState, ConnState};
        use crate::npc_types::NpcType;
        use std::sync::Arc;

        let (mut s, _) = crate::itest::server(
            0,
            crate::itest::dead_db(),
            vec![crate::itest::test_zone_row()],
        );
        let mut z = crate::zone::Zone::new(&s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0);
        z.can_combat = true;
        s.zone = Some(z);
        crate::timer::set_for_test(1000);
        let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
        c.class_ = 1;
        c.level = 1;
        c.client_state = ClientState::Connected;
        c.conn_state = ConnState::ClientConnectFinished;
        c.position = [1.0, 6.0, 3.0, 0.0];
        c.current_hp = 50_000;
        let id = s.entity.add_client(c);
        let t = NpcType {
            class_: 1,
            level: 1,
            max_hp: 1000,
            current_hp: 1000,
            runspeed: 1.25,
            ..Default::default()
        };
        let npc = s.add_npc(Npc::new(Arc::new(t), 0, [3.0, 6.0, 3.0, 0.0], None));
        s.entity.npcs.get_mut(&npc).unwrap().combat.target = Some(id);
        // 100 ms after its making: the delay (at least the 400 ms of Combat:MinHastedDelay) has not run
        crate::timer::set_for_test(1100);
        s.npc_melee_tick(npc).await;
        let t = &s.entity.npcs[&npc].combat.timers.primary;
        let delay = t.at_trigger();
        assert!(t.enabled() && delay >= 400);
        assert_eq!(
            t.remaining(),
            delay - 100,
            "no swing yet: the clock was not restarted"
        );
        // once the delay has run since its making it swings and the clock restarts
        crate::timer::set_for_test(1000 + delay + 1);
        s.npc_melee_tick(npc).await;
        assert_eq!(s.entity.npcs[&npc].combat.timers.primary.remaining(), delay);
    }

    /// NPC::SetAttackTimer from CalcBonuses (bonuses.cpp:37, attack.cpp:6727): a slow or a haste on an NPC that already
    /// fights changes the round that is running and the next ones, both hands, and its end gives the old time back.
    #[tokio::test]
    async fn a_slow_on_a_fighting_npc_changes_its_swing_time_at_once() {
        use crate::spell_effects::tests::{spell, zone_fixture};
        let (mut s, client, npc) = zone_fixture();
        let n = s.entity.npcs.get_mut(&npc).unwrap();
        let mut t = (*n.npc_type).clone();
        t.combat.attack_delay = 3000;
        t.level = 60;
        n.npc_type = std::sync::Arc::new(t);
        n.level = 60;
        n.combat.target = Some(client);
        let at = n.position;
        s.entity.clients.get_mut(&client).unwrap().position = at;
        s.entity.clients.get_mut(&client).unwrap().current_hp = 50_000;
        s.npc_melee_tick(npc).await;
        let hands = |s: &Server| {
            let t = &s.entity.npcs[&npc].combat.timers;
            (t.primary.at_trigger(), t.secondary.at_trigger())
        };
        let normal = hands(&s);
        assert!(normal.0 > 0 && normal.1 == normal.0, "{normal:?}");

        // SE_AttackSpeed: 50 is a 50% slow, 150 a 50% haste
        let caster = s.spell_mob(client).unwrap();
        for (id, value) in [(900, 50), (901, 150)] {
            let sp = spell(id, 11, value, 10, value < 100);
            s.spells.insert_for_test(sp.clone());
            s.land_spell(client, npc, &caster, &sp).await;
            let want = f64::from(normal.0) * 100.0 / f64::from(value);
            let now = hands(&s);
            assert!((f64::from(now.0) - want).abs() <= 2.0, "{value}: {now:?}");
            assert_eq!(now.0, now.1, "the off hand too");
            assert_eq!(
                s.entity.npcs[&npc].combat.timers.primary.duration(),
                now.0,
                "the running round too"
            );
            let slot = s.entity.npcs[&npc]
                .buffs
                .slots
                .iter()
                .position(Option::is_some)
                .unwrap();
            s.fade_spell_buff(npc, slot);
            assert_eq!(hands(&s), normal, "{value} has faded");
        }
    }

    /// The same call from a charm that starts and ends (ModifyStatsOnCharm, then CalcBonuses), `ModifyNPCStat` and a new
    /// target (npc.cpp:541): the swing time is the new one before the next round.
    #[tokio::test]
    async fn a_charm_a_changed_stat_and_a_new_target_change_the_swing_time() {
        use crate::spell_effects::tests::zone_fixture;
        let (mut s, client, npc) = zone_fixture();
        let at = s.entity.clients[&client].position;
        let n = s.entity.npcs.get_mut(&npc).unwrap();
        let mut t = (*n.npc_type).clone();
        t.combat.attack_delay = 3000;
        t.combat.charm_attack_delay = 6000;
        n.spawn_type = std::sync::Arc::new(t.clone());
        n.npc_type = std::sync::Arc::new(t);
        n.position = at;
        n.combat.target = Some(client);
        let delay = |s: &Server| s.entity.npcs[&npc].combat.timers.primary.at_trigger();
        s.npc_melee_tick(npc).await;
        assert_eq!(delay(&s), 3000);
        for (remove, want) in [(false, 6000), (true, 3000)] {
            s.modify_stats_on_charm(npc, remove);
            s.npc_melee_tick(npc).await;
            assert_eq!(delay(&s), want, "charm over: {remove}");
        }
        let n = s.entity.npcs.get_mut(&npc).unwrap();
        n.modify_stat("attack_delay", "40");
        s.npc_melee_tick(npc).await;
        assert_eq!(delay(&s), 4000);
        s.entity.npcs.get_mut(&npc).unwrap().buffs.stats.haste = 100;
        s.npc_melee_tick(npc).await;
        assert_eq!(delay(&s), 4000, "nothing asked for a new time");
        // the same target dropped and taken again
        for (target, want) in [(None, 4000), (Some(client), 2000)] {
            s.entity.npcs.get_mut(&npc).unwrap().combat.target = target;
            s.npc_melee_tick(npc).await;
            assert_eq!(delay(&s), want);
        }
        // an item put on (or taken off) with other haste on the NPC
        s.entity.npcs.get_mut(&npc).unwrap().buffs.stats.haste = 0;
        s.npc_melee_tick(npc).await;
        assert_eq!(delay(&s), 2000);
        s.entity.npcs.get_mut(&npc).unwrap().equipment[SLOT_PRIMARY as usize] =
            Some(std::sync::Arc::new(eq_rof2::pod::zeroed()));
        s.refresh_npc_item_bonuses();
        s.npc_melee_tick(npc).await;
        assert_eq!(delay(&s), 4000, "an item put on");
        s.entity.npcs.get_mut(&npc).unwrap().buffs.stats.haste = 100;
        let mut other = s.entity.npcs[&npc].npc_type.as_ref().clone();
        other.npc_id += 1;
        let mut other = Npc::new(std::sync::Arc::new(other), 0, [0.0; 4], None);
        other.position = at;
        let other = s.add_npc(other);
        s.entity.npcs.get_mut(&npc).unwrap().combat.target = Some(other);
        s.npc_melee_tick(npc).await;
        assert_eq!(delay(&s), 2000);
    }

    /// A Hundred Hands bonus larger than the delay gives the least delay, not a wrapped one (`int speed`, attack.cpp:6727)
    #[test]
    fn hundred_hands_never_wraps() {
        assert_eq!(hundred_hands_delay(1000, 500, -200, false), 0);
        assert_eq!(hundred_hands_delay(1000, 500, -2000, true), 0);
    }

    /// Mob::GetHaste (mob.cpp:5463-5473): what a pet gains from haste is capped by its level and its owner's, not by
    /// NPC:NPCHasteCap
    #[tokio::test]
    async fn a_pets_haste_is_capped_by_its_level_and_its_owners() {
        use crate::spell_effects::tests::zone_fixture;
        let (mut s, client, npc) = zone_fixture();
        s.entity.clients.get_mut(&client).unwrap().level = 49;
        let n = s.entity.npcs.get_mut(&npc).unwrap();
        n.level = 40;
        n.buffs.stats.haste = 90;
        let m = npc_mob(n, &s.combat_data, &s.rules);
        assert_eq!(s.haste_owner_level(npc), None);
        assert_eq!(s.hasted_delay(&m, None, 3800), 2000, "90% haste");
        let n = s.entity.npcs.get_mut(&npc).unwrap();
        n.pet = Some(crate::pets::PetState::new(
            client,
            b"Owner".to_vec(),
            0,
            0,
            0,
        ));
        let owner = s.haste_owner_level(npc);
        assert_eq!(owner, Some(49));
        // 10 + 40 + (49 - 39) = 60%
        assert_eq!(s.hasted_delay(&m, owner, 3800), 2375);
    }

    /// A pass with no swing due draws nothing and sends nothing; a hand that is due swings (or is used up) even when
    /// the other is not. The off hand comes with the level (over 3), or below that with the class's dual wield cap.
    #[tokio::test]
    async fn an_npc_between_swings_rolls_nothing_and_each_hand_comes_due_on_its_own() {
        use crate::client::{ClientState, ConnState};
        use crate::npc_types::NpcType;
        use std::sync::Arc;
        use std::sync::atomic::{AtomicU32, Ordering};

        struct Count(Arc<AtomicU32>);
        impl crate::random::ZoneRandom for Count {
            fn int(&mut self, low: i32, _: i32) -> i32 {
                self.0.fetch_add(1, Ordering::Relaxed);
                low
            }
            fn real(&mut self, low: f64, _: f64) -> f64 {
                self.0.fetch_add(1, Ordering::Relaxed);
                low
            }
        }
        for (level, cap, off_hand) in [(1u8, 0u16, false), (2, 10, true), (20, 0, true)] {
            let (mut s, _) = crate::itest::server(
                0,
                crate::itest::dead_db(),
                vec![crate::itest::test_zone_row()],
            );
            let rolls = Arc::new(AtomicU32::new(0));
            let mut z = crate::zone::Zone::new(&s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0);
            z.can_combat = true;
            z.spawns.random = Box::new(Count(rolls.clone()));
            s.zone = Some(z);
            Arc::make_mut(&mut s.combat_data)
                .caps
                .insert((1, level, skill::DUAL_WIELD as u8), cap);
            crate::timer::set_for_test(1000);
            let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
            c.client_state = ClientState::Connected;
            c.conn_state = ConnState::ClientConnectFinished;
            c.position = [1.0, 6.0, 3.0, 0.0];
            c.current_hp = 50_000;
            let id = s.entity.add_client(c);
            let t = NpcType {
                class_: 1,
                level,
                max_hp: 1000,
                current_hp: 1000,
                runspeed: 1.25,
                // SpecialAbility::DualWield: the off hand swings with nothing in it
                special_abilities: "8,1".into(),
                ..Default::default()
            };
            let npc = s.add_npc(Npc::new(Arc::new(t), 0, [3.0, 6.0, 3.0, 0.0], None));
            s.entity.npcs.get_mut(&npc).unwrap().combat.target = Some(id);
            // the first pass starts the timers
            crate::timer::set_for_test(1001);
            s.npc_melee_tick(npc).await;
            let n = &s.entity.npcs[&npc];
            assert_eq!(
                n.combat.timers.secondary.enabled(),
                off_hand,
                "level {level}"
            );

            s.entity.clients.get_mut(&id).unwrap().outbox.clear();
            rolls.store(0, Ordering::Relaxed);
            s.npc_melee_tick(npc).await;
            assert_eq!(rolls.load(Ordering::Relaxed), 0, "level {level}");
            assert!(s.entity.clients[&id].outbox.is_empty(), "level {level}");

            if off_hand {
                let t = &mut s.entity.npcs.get_mut(&npc).unwrap().combat.timers;
                t.secondary.trigger();
                let primary = t.primary.remaining();
                s.npc_melee_tick(npc).await;
                let t = &mut s.entity.npcs.get_mut(&npc).unwrap().combat.timers;
                assert!(t.secondary.waiting(), "level {level}: used up");
                assert_eq!(t.primary.remaining(), primary, "level {level}");
                assert!(rolls.load(Ordering::Relaxed) > 0, "level {level}");
            }
            rolls.store(0, Ordering::Relaxed);
            s.entity
                .npcs
                .get_mut(&npc)
                .unwrap()
                .combat
                .timers
                .primary
                .trigger();
            s.npc_melee_tick(npc).await;
            assert!(
                rolls.load(Ordering::Relaxed) > 0,
                "level {level}: main hand"
            );
        }
    }

    /// `Mob::CheckWillAggro`: an underwater-only NPC does not aggro a client out of the water; in the water it does.
    #[tokio::test]
    async fn an_underwater_only_npc_leaves_a_client_on_land_alone() {
        use crate::client::{ClientState, ConnState};
        use crate::npc_types::NpcType;
        use std::sync::Arc;

        let (mut s, _) = crate::itest::server(
            0,
            crate::itest::dead_db(),
            vec![crate::itest::test_zone_row()],
        );
        let mut z = crate::zone::Zone::new(&s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0);
        z.can_combat = true;
        s.zone = Some(z);
        crate::timer::set_for_test(1000);
        let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
        c.class_ = 1;
        c.level = 10;
        c.client_state = ClientState::Connected;
        c.conn_state = ConnState::ClientConnectFinished;
        c.position = [1.0, 6.0, 3.0, 0.0];
        c.current_hp = 50;
        let id = s.entity.add_client(c);
        let mut t = NpcType {
            class_: 1,
            level: 10,
            max_hp: 1000,
            current_hp: 1000,
            underwater: true,
            aggroradius: 70,
            ..Default::default()
        };
        t.combat.faction = -4; // KOS
        let npc = s.add_npc(Npc::new(Arc::new(t), 0, [3.0, 6.0, 3.0, 0.0], None));
        s.entity.npcs.get_mut(&npc).unwrap().spawned = true;
        let mut t = 1000;
        let mut scan = |s: &mut Server| {
            t += 60_000;
            crate::timer::set_for_test(t);
            s.scan_npc_aggro();
        };
        scan(&mut s);
        assert!(!s.entity.npcs[&npc].combat.hate.contains(id), "on land");
        s.entity.clients.get_mut(&id).unwrap().last_region = eq_map::water::RegionType::WATER.0;
        scan(&mut s);
        assert!(s.entity.npcs[&npc].combat.hate.contains(id), "in the water");
    }

    /// client.cpp:12917 through `Mob::CheckWillAggro` (aggro.cpp:396-398): the player's scan finds no
    /// hostile mob that has an owner. Before, a swarm pet of a bot or NPC, and a merc, attacked a player
    /// on sight. An owner that left the zone is none (mob.cpp:4526-4539).
    #[tokio::test]
    async fn an_owned_mob_does_not_aggro_a_player_by_itself() {
        use crate::client::{ClientState, ConnState};
        use crate::npc_types::NpcType;
        use std::sync::Arc;

        let cases = ["no owner", "swarm pet", "pet", "merc", "owner gone"];
        for who in cases {
            let (mut s, _) = crate::itest::server(
                0,
                crate::itest::dead_db(),
                vec![crate::itest::test_zone_row()],
            );
            let mut z = crate::zone::Zone::new(&s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0);
            z.can_combat = true;
            s.zone = Some(z);
            crate::timer::set_for_test(1000);
            let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
            (c.class_, c.level, c.current_hp) = (1, 10, 50);
            c.client_state = ClientState::Connected;
            c.conn_state = ConnState::ClientConnectFinished;
            c.position = [1.0, 6.0, 3.0, 0.0];
            let id = s.entity.add_client(c);
            let mut t = NpcType {
                class_: 1,
                level: 10,
                max_hp: 1000,
                current_hp: 1000,
                aggroradius: 70,
                ..Default::default()
            };
            t.combat.faction = -4; // KOS
            let npc = s.add_npc(Npc::new(Arc::new(t), 0, [3.0, 6.0, 3.0, 0.0], None));
            let n = s.entity.npcs.get_mut(&npc).unwrap();
            n.spawned = true;
            // an owner that is no client: another NPC, or a bot
            let owner = s.add_npc(Npc::new(Default::default(), 0, [900.0; 4], None));
            let n = s.entity.npcs.get_mut(&npc).unwrap();
            match who {
                "swarm pet" => {
                    n.swarm = Some(crate::pet_kinds::SwarmInfo {
                        owner,
                        owner_bonus: Default::default(),
                        duration: Timer::disabled(),
                        target: 0,
                    })
                }
                "pet" => n.pet = Some(crate::pets::PetState::new(owner, vec![], 2, 0, 0)),
                "merc" => {
                    n.merc = Some(Box::new(crate::merc::MercState {
                        owner,
                        ..Default::default()
                    }))
                }
                "owner gone" => {
                    n.merc = Some(Box::new(crate::merc::MercState {
                        owner: 4000,
                        ..Default::default()
                    }))
                }
                _ => {}
            }
            // the first scan starts the player's scan timer
            for t in [61_000, 121_000] {
                crate::timer::set_for_test(t);
                s.scan_npc_aggro();
            }
            let hated = s.entity.npcs[&npc].combat.hate.contains(id);
            let free = who == "no owner" || who == "owner gone";
            assert_eq!(hated, free, "{who}");
        }
    }

    /// Client::Attack / NPC::Attack under Divine Aura: a player (not a GM) in reach of a target it faces is told DIVINE_AURA_NO_ATK (after
    /// the range, sight and attack checks of the tick) and does not
    /// swing, an NPC does not start to fight.
    #[tokio::test]
    async fn divine_aura_stops_melee() {
        use crate::client::{ClientState, ConnState};
        use crate::npc_types::NpcType;
        use std::sync::Arc;

        let (mut s, _) = crate::itest::server(
            0,
            crate::itest::dead_db(),
            vec![crate::itest::test_zone_row()],
        );
        let mut z = crate::zone::Zone::new(&s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0);
        z.can_combat = true;
        s.zone = Some(z);
        crate::timer::set_for_test(1000);
        let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
        c.class_ = 1;
        c.level = 1;
        c.client_state = ClientState::Connected;
        c.conn_state = ConnState::ClientConnectFinished;
        c.position = [1.0, 6.0, 3.0, 0.0];
        c.current_hp = 50;
        let id = s.entity.add_client(c);
        let t = NpcType {
            class_: 1,
            level: 1,
            max_hp: 1000,
            current_hp: 1000,
            ..Default::default()
        };
        let npc = s.add_npc(Npc::new(Arc::new(t), 0, [1.0, 8.0, 3.0, 0.0], None));
        let c = s.entity.clients.get_mut(&id).unwrap();
        c.combat.target = Some(npc);
        c.combat.auto_attack = true;
        c.buffs.divine_aura = true;
        s.refresh_client_attack_timers(id);
        let delay = s.entity.clients[&id].combat.timers.primary.at_trigger();
        crate::timer::set_for_test(1000 + delay + 1);
        s.client_melee_tick(id).await;
        let out = &s.entity.clients[&id].outbox;
        assert!(!out.iter().any(|(op, _)| *op == OP_Damage));
        assert!(out.iter().any(|(op, p)| *op == OP_SimpleMessage
            && u32::from_le_bytes(p[0..4].try_into().unwrap()) == 12695));
        let n = s.entity.npcs.get_mut(&npc).unwrap();
        n.combat.target = Some(id);
        n.buffs.divine_aura = true;
        s.npc_melee_tick(npc).await;
        assert!(!s.entity.npcs[&npc].combat.timers.primary.enabled());
        s.entity.npcs.get_mut(&npc).unwrap().buffs.divine_aura = false;
        s.npc_melee_tick(npc).await;
        assert!(s.entity.npcs[&npc].combat.timers.primary.enabled());
    }

    /// `Client::SetAttackTimer` (attack.cpp:6668-6680) times a common item with damage and delay only when it is of a weapon type
    /// (up to large throwing, martial, 2H piercing); any other gives the hand to hand delay. Before, any item with a damage and a
    /// delay gave its own.
    #[test]
    fn an_item_of_no_weapon_type_swings_at_the_fist_delay() {
        let (mut s, _) = crate::itest::server(
            0,
            crate::itest::dead_db(),
            vec![crate::itest::test_zone_row()],
        );
        let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
        c.class_ = 1;
        c.level = 20;
        c.combat.auto_attack = true;
        let id = s.entity.add_client(c);
        let mut serials = crate::item_instance::Serials::default();
        // 11: miscellaneous; a 1H slasher (0) for the control
        for (item_type, delay) in [(11, 3500), (45, 2000), (0, 2000)] {
            let item = crate::item_instance::test_item(1, |d| {
                (d.ItemType, d.Damage, d.Delay) = (item_type, 5, 20);
            });
            let c = s.entity.clients.get_mut(&id).unwrap();
            c.items.inv.put_item(
                SLOT_PRIMARY as _,
                crate::item_instance::ItemInstance::new(item, 0, &mut serials),
            );
            s.refresh_client_attack_timers(id);
            let got = s.entity.clients[&id].combat.timers.primary.at_trigger();
            assert_eq!(got, delay, "type {item_type}");
        }
    }

    /// The off hand timer of a two handed NPC is never started, so it must not count as a swing that is due. Before, such an NPC
    /// built the formula snapshot on every pass in reach.
    #[test]
    fn a_two_handed_npc_between_swings_needs_no_snapshot() {
        crate::timer::set_for_test(1000);
        let data = CombatData::default();
        let t = crate::npc_types::NpcType {
            level: 50,
            ..Default::default()
        };
        let mut n = Npc::new(std::sync::Arc::new(t), 0, [0.0; 4], None);
        n.level = 50;
        n.combat.timers.primary.start(5000);
        assert!(!npc_swings_nothing(&mut n, &data), "an off hand to start");
        n.equipment[13] = Some(crate::item_instance::test_item(1, |d| d.ItemType = 1));
        assert!(npc_swings_nothing(&mut n, &data));
    }

    /// `Client::Handle_OP_AutoAttack` + `Client::SetAttackTimer` (client_packet.cpp:3537, attack.cpp:6625): `Timer::SetAtTrigger`
    /// switches the attack timer on without restarting it, so the first swing comes at once when /autoattack is turned
    /// on in a zone the client has been in for more than the 2000 ms the timer was made with (a monk with a fist delay of
    /// 3.5 s swings at once, not 3.5 s later), and turning it off and on again does not hurry the next swing: the
    /// time left of the last one stays. Found by the combat statistics (the first swing of a fight: C++ 0.05 s,
    /// Rust one full delay).
    #[tokio::test]
    async fn the_first_swing_after_auto_attack_comes_at_once() {
        use crate::client::{ClientState, ConnState};

        let (mut s, _) = crate::itest::server(
            0,
            crate::itest::dead_db(),
            vec![crate::itest::test_zone_row()],
        );
        s.zone = Some(crate::zone::Zone::new(
            &s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0,
        ));
        crate::timer::set_for_test(1000);
        let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
        c.class_ = 7;
        c.level = 20;
        c.client_state = ClientState::Connected;
        c.conn_state = ConnState::ClientConnectFinished;
        let id = s.entity.add_client(c);
        // ten seconds in the zone
        crate::timer::set_for_test(11_000);
        s.handle_auto_attack(id, &[1, 0, 0, 0]);
        let t = &s.entity.clients[&id].combat.timers.primary;
        assert!(t.enabled());
        assert_eq!(t.remaining(), 0, "due at once");
        // the swing: the next one is a delay away (a monk's fists, 3.5 s at level 20)
        let t = &mut s.entity.clients.get_mut(&id).unwrap().combat.timers.primary;
        assert!(t.check());
        assert!(t.remaining() > 3000, "{}", t.remaining());
        // off and on again 100 ms later: the rest of the delay, not a new one and not none
        crate::timer::set_for_test(11_100);
        s.handle_auto_attack(id, &[0, 0, 0, 0]);
        assert!(!s.entity.clients[&id].combat.timers.primary.enabled());
        s.handle_auto_attack(id, &[1, 0, 0, 0]);
        let left = s.entity.clients[&id].combat.timers.primary.remaining();
        assert!((3000..3500).contains(&left), "{left}");
    }

    /// `Mob::IsMeleeDisabled` (the flag of Lua `SetDisableMelee`): `Client::Process` does not swing and the NPC's
    /// `AI_Process` does not fight while it is on. Before, only the special ability stopped an NPC and nothing
    /// stopped a client.
    #[tokio::test]
    async fn disabled_melee_stops_clients_and_npcs() {
        use crate::client::{ClientState, ConnState};
        use crate::npc_types::NpcType;
        use std::sync::Arc;

        let (mut s, _) = crate::itest::server(
            0,
            crate::itest::dead_db(),
            vec![crate::itest::test_zone_row()],
        );
        let mut z = crate::zone::Zone::new(&s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0);
        z.can_combat = true;
        s.zone = Some(z);
        crate::timer::set_for_test(1000);
        let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
        c.class_ = 1;
        c.level = 1;
        c.client_state = ClientState::Connected;
        c.conn_state = ConnState::ClientConnectFinished;
        c.position = [1.1, 6.0, 3.0, 256.0];
        c.pp.gm = 1;
        c.current_hp = 50;
        let id = s.entity.add_client(c);
        let t = NpcType {
            class_: 1,
            level: 1,
            max_hp: 1000,
            current_hp: 1000,
            ..Default::default()
        };
        let npc = s.add_npc(Npc::new(Arc::new(t), 0, [1.0, 2.0, 3.0, 0.0], None));
        let c = s.entity.clients.get_mut(&id).unwrap();
        c.combat.target = Some(npc);
        c.combat.auto_attack = true;
        c.combat.melee_disabled = true;
        s.refresh_client_attack_timers(id);
        let delay = s.entity.clients[&id].combat.timers.primary.at_trigger();
        crate::timer::set_for_test(1000 + delay + 1);
        s.client_melee_tick(id).await;
        assert!(
            !s.entity.clients[&id]
                .outbox
                .iter()
                .any(|(op, _)| *op == OP_Damage),
            "no swing with melee disabled"
        );
        let c = s.entity.clients.get_mut(&id).unwrap();
        c.combat.melee_disabled = false;
        // client_process.cpp:337: nor while it lies
        c.combat.appearance = crate::npc::EA_DEAD;
        crate::timer::set_for_test(1000 + 2 * delay + 2);
        s.client_melee_tick(id).await;
        let c = s.entity.clients.get_mut(&id).unwrap();
        assert!(!c.outbox.iter().any(|(op, _)| *op == OP_Damage), "lying");
        c.combat.appearance = crate::npc::EA_STANDING;
        s.client_melee_tick(id).await;
        assert!(
            s.entity.clients[&id]
                .outbox
                .iter()
                .any(|(op, _)| *op == OP_Damage),
            "and a swing without"
        );
        // the NPC
        let n = s.entity.npcs.get_mut(&npc).unwrap();
        n.combat.target = Some(id);
        n.combat.melee_disabled = true;
        s.npc_melee_tick(npc).await;
        assert!(!s.entity.npcs[&npc].combat.timers.primary.enabled());
        s.entity.npcs.get_mut(&npc).unwrap().combat.melee_disabled = false;
        // an NPC a script laid down does not swing either
        s.entity.npcs.get_mut(&npc).unwrap().appearance = crate::npc::EA_DEAD;
        s.npc_melee_tick(npc).await;
        assert!(!s.entity.npcs[&npc].combat.timers.primary.enabled());
        s.entity.npcs.get_mut(&npc).unwrap().appearance = crate::npc::EA_STANDING;
        s.npc_melee_tick(npc).await;
        assert!(s.entity.npcs[&npc].combat.timers.primary.enabled());
        // `Mob::Attack` does not ask (`Mob::DoRiposte` calls it, attack.cpp:5642-5655): a riposte of an NPC with the
        // special ability swings
        let t = NpcType {
            class_: 1,
            level: 1,
            max_hp: 1000,
            current_hp: 1000,
            special_abilities: "39,1".into(),
            ..Default::default()
        };
        let still = s.add_npc(Npc::new(Arc::new(t), 0, [1.0, 2.0, 3.0, 0.0], None));
        assert!(
            s.single_swing_ex(still, id, SLOT_PRIMARY, true, true)
                .is_some(),
            "a counter swing with melee disabled"
        );
    }

    /// `Client::Process`: while the ranged timer of a shot runs, `may_use_attacks` is false and the client does not
    /// swing; when it has run out the melee goes on. Before, a ranger swung between arrows.
    #[tokio::test]
    async fn melee_waits_for_the_ranged_timer() {
        use crate::client::{ClientState, ConnState};
        use crate::npc_types::NpcType;
        use std::sync::Arc;

        let (mut s, _) = crate::itest::server(
            0,
            crate::itest::dead_db(),
            vec![crate::itest::test_zone_row()],
        );
        let mut z = crate::zone::Zone::new(&s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0);
        z.can_combat = true;
        s.zone = Some(z);
        crate::timer::set_for_test(1000);
        let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
        c.class_ = 1;
        c.level = 1;
        c.client_state = ClientState::Connected;
        c.conn_state = ConnState::ClientConnectFinished;
        c.position = [1.1, 6.0, 3.0, 256.0];
        c.pp.gm = 1;
        c.current_hp = 50;
        let id = s.entity.add_client(c);
        let t = NpcType {
            class_: 1,
            level: 1,
            max_hp: 1000,
            current_hp: 1000,
            ..Default::default()
        };
        let npc = s.add_npc(Npc::new(Arc::new(t), 0, [1.0, 2.0, 3.0, 0.0], None));
        let c = s.entity.clients.get_mut(&id).unwrap();
        c.combat.target = Some(npc);
        c.combat.auto_attack = true;
        s.refresh_client_attack_timers(id);
        let delay = s.entity.clients[&id].combat.timers.primary.at_trigger();
        crate::timer::set_for_test(1000 + delay + 1);
        s.entity
            .clients
            .get_mut(&id)
            .unwrap()
            .combat
            .ranged
            .start(60_000);
        s.client_melee_tick(id).await;
        let swings = |s: &crate::Server| {
            s.entity.clients[&id]
                .outbox
                .iter()
                .filter(|(op, _)| *op == OP_Damage)
                .count()
        };
        assert_eq!(swings(&s), 0, "the shot's timer is still running");
        s.entity.clients.get_mut(&id).unwrap().combat.ranged.stop();
        s.client_melee_tick(id).await;
        assert!(swings(&s) > 0, "and a swing once it is over");
    }

    /// `Client::Process`: auto attack with oneself as the target says TRY_ATTACKING_SOMEONE (Chat::TooFarAway) with
    /// every primary tick and never swings. Before, it was silent.
    #[tokio::test]
    async fn auto_attack_on_oneself_says_try_attacking_someone() {
        use crate::client::{ClientState, ConnState};
        use crate::npc_types::NpcType;
        use std::sync::Arc;

        let (mut s, _) = crate::itest::server(
            0,
            crate::itest::dead_db(),
            vec![crate::itest::test_zone_row()],
        );
        let mut z = crate::zone::Zone::new(&s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0);
        z.can_combat = true;
        s.zone = Some(z);
        crate::timer::set_for_test(1000);
        let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
        c.class_ = 1;
        c.level = 1;
        c.client_state = ClientState::Connected;
        c.conn_state = ConnState::ClientConnectFinished;
        c.position = [1.1, 6.0, 3.0, 256.0];
        c.pp.gm = 1;
        c.current_hp = 50;
        let id = s.entity.add_client(c);
        let t = NpcType {
            class_: 1,
            level: 1,
            max_hp: 1000,
            current_hp: 1000,
            ..Default::default()
        };
        let _npc = s.add_npc(Npc::new(Arc::new(t), 0, [1.0, 2.0, 3.0, 0.0], None));
        let c = s.entity.clients.get_mut(&id).unwrap();
        c.combat.target = Some(id);
        c.combat.auto_attack = true;
        s.refresh_client_attack_timers(id);
        let delay = s.entity.clients[&id].combat.timers.primary.at_trigger();
        crate::timer::set_for_test(1000 + delay + 1);
        s.client_melee_tick(id).await;
        let out = &s.entity.clients[&id].outbox;
        assert!(out.iter().any(|(op, p)| *op == OP_SimpleMessage
            && u32::from_le_bytes(p[0..4].try_into().unwrap()) == 12696));
        assert!(!out.iter().any(|(op, _)| *op == OP_Damage));
    }

    #[tokio::test]
    async fn client_attack_timer_is_consumed_by_failed_range_check() {
        use crate::client::{ClientState, ConnState};
        use crate::npc_types::NpcType;
        use std::sync::Arc;

        let (mut s, _) = crate::itest::server(
            0,
            crate::itest::dead_db(),
            vec![crate::itest::test_zone_row()],
        );
        let mut z = crate::zone::Zone::new(&s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0);
        z.can_combat = true;
        s.zone = Some(z);
        crate::timer::set_for_test(1000);
        let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
        c.class_ = 1;
        c.level = 1;
        c.client_state = ClientState::Connected;
        c.conn_state = ConnState::ClientConnectFinished;
        c.position = [1.1, 6.0, 3.0, 256.0];
        c.pp.gm = 1;
        c.current_hp = 50;
        let id = s.entity.add_client(c);
        let t = NpcType {
            class_: 1,
            level: 1,
            max_hp: 1000,
            current_hp: 1000,
            ..Default::default()
        };
        let npc = s.add_npc(Npc::new(Arc::new(t), 0, [500.0, 500.0, 3.0, 0.0], None));
        let c = s.entity.clients.get_mut(&id).unwrap();
        c.combat.target = Some(npc);
        c.combat.auto_attack = true;
        s.refresh_client_attack_timers(id);
        let delay = s.entity.clients[&id].combat.timers.primary.at_trigger();
        let damage = |s: &mut crate::Server| {
            s.entity.clients[&id]
                .outbox
                .iter()
                .filter(|(op, _)| *op == OP_Damage)
                .count()
        };

        // Timer ready but target out of range: no swing, message once, timer consumed.
        crate::timer::set_for_test(1000 + delay + 1);
        s.client_melee_tick(id).await;
        assert_eq!(damage(&mut s), 0);
        assert!(!s.entity.clients[&id].outbox.is_empty());
        assert!(s.entity.clients[&id].combat.timers.primary.remaining() > 0);

        // Target steps into range: nothing until the timer is ready again.
        s.entity.npcs.get_mut(&npc).unwrap().position = [1.0, 2.0, 3.0, 0.0];
        s.entity.clients.get_mut(&id).unwrap().outbox.clear();
        s.client_melee_tick(id).await;
        assert_eq!(damage(&mut s), 0);

        // Next ready tick: the swing happens.
        crate::timer::set_for_test(1000 + 2 * delay + 2);
        s.client_melee_tick(id).await;
        assert!(damage(&mut s) > 0);
    }

    /// The Lua mods' melee hooks (LuaMod::CheckHitChance, AvoidDamage, MeleeMitigation, ApplyDamageTable,
    /// TryCriticalHit, CommonOutgoingHitSuccess): with IgnoreDefault each swing hits for what the mods made of it.
    #[tokio::test]
    async fn lua_mods_take_the_melee_hit_over() {
        use crate::client::{ClientState, ConnState};
        use crate::npc_types::NpcType;
        use std::sync::Arc;

        let (mut s, _) = crate::itest::server(
            0,
            crate::itest::dead_db(),
            vec![crate::itest::test_zone_row()],
        );
        let mut z = crate::zone::Zone::new(&s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0);
        z.can_combat = true;
        s.zone = Some(z);
        crate::timer::set_for_test(1000);
        let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
        c.class_ = 1;
        c.level = 1;
        c.client_state = ClientState::Connected;
        c.conn_state = ConnState::ClientConnectFinished;
        c.position = [1.1, 6.0, 3.0, 256.0];
        c.current_hp = 50;
        let id = s.entity.add_client(c);
        let t = NpcType {
            class_: 1,
            level: 7,
            max_hp: 100_000,
            current_hp: 100_000,
            ..Default::default()
        };
        let npc = s.add_npc(Npc::new(Arc::new(t), 0, [1.0, 2.0, 3.0, 0.0], None));
        let dir = crate::quest::tests::mods_dir(
            "melee",
            "function CheckHitChance(e) return { IgnoreDefault = true, ReturnValue = true } end
             function AvoidDamage(e) return { IgnoreDefault = true, ReturnValue = false } end
             function MeleeMitigation(e)
               e.hit.damage_done = 50
               return { IgnoreDefault = true, hit = e.hit }
             end
             function ApplyDamageTable(e) return { IgnoreDefault = true } end
             function TryCriticalHit(e) return { IgnoreDefault = true } end
             function CommonOutgoingHitSuccess(e)
               e.hit.damage_done = e.hit.damage_done + e.other:GetLevel()
               return { IgnoreDefault = true, hit = e.hit }
             end",
        );
        crate::quest::tests::start_with_mods(&mut s, &dir);
        let c = s.entity.clients.get_mut(&id).unwrap();
        c.combat.target = Some(npc);
        c.combat.auto_attack = true;
        s.refresh_client_attack_timers(id);
        let delay = s.entity.clients[&id].combat.timers.primary.at_trigger();
        crate::timer::set_for_test(1000 + delay + 1);
        s.client_melee_tick(id).await;
        let lost = 100_000 - s.entity.npcs[&npc].current_hp;
        assert!(lost > 0 && lost % 57 == 0, "lost {lost}");
    }

    /// TryDoubleMeleeRoundEffect (SE 471): at 100 percent the primary hand's rounds run twice a tick.
    #[tokio::test]
    async fn a_double_melee_round_swings_the_rounds_twice() {
        use crate::client::{ClientState, ConnState};
        use crate::npc_types::NpcType;
        use std::sync::Arc;

        let (mut s, _) = crate::itest::server(
            0,
            crate::itest::dead_db(),
            vec![crate::itest::test_zone_row()],
        );
        let mut z = crate::zone::Zone::new(&s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0);
        z.can_combat = true;
        s.zone = Some(z);
        crate::timer::set_for_test(1000);
        let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
        c.class_ = 1;
        c.level = 1;
        c.client_state = ClientState::Connected;
        c.conn_state = ConnState::ClientConnectFinished;
        c.position = [1.1, 6.0, 3.0, 256.0];
        c.current_hp = 50;
        let id = s.entity.add_client(c);
        let t = NpcType {
            class_: 1,
            level: 1,
            max_hp: 100_000,
            current_hp: 100_000,
            ..Default::default()
        };
        let npc = s.add_npc(Npc::new(Arc::new(t), 0, [1.0, 2.0, 3.0, 0.0], None));
        let c = s.entity.clients.get_mut(&id).unwrap();
        c.combat.target = Some(npc);
        c.combat.auto_attack = true;
        s.refresh_client_attack_timers(id);
        let delay = s.entity.clients[&id].combat.timers.primary.at_trigger();
        // the client's own swings: Damage_Struct source (offset 2) is the client
        let swings = |s: &mut crate::Server| {
            let c = s.entity.clients.get_mut(&id).unwrap();
            let n = c
                .outbox
                .iter()
                .filter(|(op, p)| *op == OP_Damage && u16::from_le_bytes([p[2], p[3]]) == id)
                .count();
            c.outbox.clear();
            n
        };
        crate::timer::set_for_test(1000 + delay + 1);
        s.client_melee_tick(id).await;
        let once = swings(&mut s);
        assert!(once > 0);
        assert!(!s.entity.clients[&id].combat.double_melee_round);

        let c = s.entity.clients.get_mut(&id).unwrap();
        c.aa.bonuses.more.double_melee_round = [100, 50];
        crate::timer::set_for_test(1000 + 2 * delay + 2);
        s.client_melee_tick(id).await;
        assert_eq!(swings(&mut s), 2 * once);
        assert!(s.entity.clients[&id].combat.double_melee_round);
    }

    /// DoubleRiposte (SE 223, 100 percent) on the riposting NPC: a second counter after the first.
    #[tokio::test]
    async fn a_double_riposte_adds_a_second_counter() {
        use crate::buffs::Buff;
        use crate::client::{ClientState, ConnState};
        use crate::npc_types::NpcType;
        use eq_db_repos::tables::character_buffs::CharacterBuffs;
        use std::sync::Arc;

        let (mut s, _) = crate::itest::server(
            0,
            crate::itest::dead_db(),
            vec![crate::itest::test_zone_row()],
        );
        s.rules.set("Combat:UseLiveRiposteMechanics", "true");
        let mut z = crate::zone::Zone::new(&s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0);
        z.spawns.random = Box::new(Scripted::default());
        s.zone = Some(z);
        let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
        c.class_ = 1;
        c.level = 1;
        c.client_state = ClientState::Connected;
        c.conn_state = ConnState::ClientConnectFinished;
        c.position = [1.1, 6.0, 3.0, 256.0];
        c.combat.client_action(crate::npc::EA_SITTING);
        c.pp.gm = 1;
        c.current_hp = 500;
        let id = s.entity.add_client(c);
        std::sync::Arc::make_mut(&mut s.combat_data)
            .caps
            .insert((1, 1, skill::RIPOSTE as u8), 10);
        let mut t = NpcType {
            class_: 1,
            level: 1,
            max_hp: 100,
            current_hp: 100,
            ..Default::default()
        };
        t.combat.min_damage = 1;
        t.combat.max_damage = 2;
        let npc = s.add_npc(Npc::new(Arc::new(t), 0, [1.0, 2.0, 3.0, 0.0], None));
        s.spells.insert_for_test(crate::spell_effects::tests::spell(
            223, 223, 100, 100, false,
        ));
        let row = CharacterBuffs {
            spell_id: 223,
            caster_level: 30,
            ticsremaining: 50,
            ..Default::default()
        };
        let b = s.buffs_mut(npc).unwrap();
        b.slots.resize_with(4, || None);
        b.slots[0] = Some(Buff { row, caster: 0 });
        s.melee_swing(id, npc, SLOT_PRIMARY).await;
        let counters = s.entity.clients[&id]
            .outbox
            .iter()
            .filter(|(op, _)| *op == OP_Damage)
            .filter_map(|(_, p)| pod::read::<CombatDamage_Struct>(p).ok())
            .filter(|p| p.source == npc && p.target == id)
            .count();
        assert_eq!(counters, 2);
    }

    /// GiveDoubleRiposte with a skill (SE 224, limit value 30: the Return Kick line of AAs) on the riposting
    /// client: a kick after the counter. Without the AA the counter alone.
    #[tokio::test]
    async fn a_riposte_adds_the_skill_attack_of_the_aa() {
        use crate::aa::AaData;
        use crate::client::{ClientState, ConnState};
        use crate::npc_types::NpcType;
        use eq_db_repos::tables::{
            aa_ability::AaAbility, aa_rank_effects::AaRankEffects, aa_ranks::AaRanks,
        };
        use std::sync::Arc;

        for with_aa in [false, true] {
            let (mut s, _) = crate::itest::server(
                0,
                crate::itest::dead_db(),
                vec![crate::itest::test_zone_row()],
            );
            s.rules.set("Combat:UseLiveRiposteMechanics", "true");
            let mut z = crate::zone::Zone::new(&s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0);
            z.spawns.random = Box::new(Scripted::default());
            z.aa = Arc::new(AaData::from_rows(
                vec![AaAbility {
                    id: 10,
                    first_rank_id: 100,
                    ..Default::default()
                }],
                vec![AaRanks {
                    id: 100,
                    cost: 1,
                    next_id: -1,
                    ..Default::default()
                }],
                vec![AaRankEffects {
                    rank_id: 100,
                    slot: 1,
                    effect_id: 224,
                    base1: 100,
                    base2: crate::special_attacks::sk::KICK as i32,
                }],
                vec![],
            ));
            s.zone = Some(z);
            let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
            c.class_ = 1;
            c.level = 1;
            c.client_state = ClientState::Connected;
            c.conn_state = ConnState::ClientConnectFinished;
            c.position = [1.1, 6.0, 3.0, 256.0];
            c.current_hp = 500;
            if with_aa {
                c.aa.ranks.insert(10, (1, 0));
            }
            let id = s.entity.add_client(c);
            let max_level = s.rules.i("Character:MaxLevel") as u8;
            let caps = &mut std::sync::Arc::make_mut(&mut s.combat_data).caps;
            caps.insert((1, 1, skill::RIPOSTE as u8), 10);
            // (`CanHaveSkill` reads the cap at `Character:MaxLevel`)
            caps.insert((1, max_level, skill::RIPOSTE as u8), 10);
            caps.insert((1, 1, crate::special_attacks::sk::KICK as u8), 10);
            let c = s.entity.clients.get_mut(&id).unwrap();
            c.pp.skills[skill::RIPOSTE] = 10;
            c.pp.skills[crate::special_attacks::sk::KICK] = 10;
            let mut t = NpcType {
                class_: 1,
                level: 1,
                max_hp: 1000,
                current_hp: 1000,
                ..Default::default()
            };
            t.combat.min_damage = 1;
            t.combat.max_damage = 2;
            let npc = s.add_npc(Npc::new(Arc::new(t), 0, [1.0, 2.0, 3.0, 0.0], None));
            s.melee_swing(npc, id, SLOT_PRIMARY).await;
            let hits: Vec<u8> = s.entity.clients[&id]
                .outbox
                .iter()
                .filter(|(op, _)| *op == OP_Damage)
                .filter_map(|(_, p)| pod::read::<CombatDamage_Struct>(p).ok())
                .filter(|p| p.source == id && p.target == npc)
                .map(|p| p.r#type)
                .collect();
            assert_eq!(hits.len(), 1 + usize::from(with_aa), "{with_aa}: {hits:?}");
        }
    }

    #[tokio::test]
    async fn npc_riposte_lands_before_riposted_swing_and_respects_invul_not_gm() {
        use crate::client::{ClientState, ConnState};
        use crate::npc_types::NpcType;
        use std::sync::Arc;

        let (mut s, _) = crate::itest::server(
            0,
            crate::itest::dead_db(),
            vec![crate::itest::test_zone_row()],
        );
        s.rules.set("Combat:UseLiveRiposteMechanics", "true");
        let mut z = crate::zone::Zone::new(&s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0);
        z.spawns.random = Box::new(Scripted::default());
        s.zone = Some(z);
        let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
        c.class_ = 1;
        c.level = 1;
        c.client_state = ClientState::Connected;
        c.conn_state = ConnState::ClientConnectFinished;
        c.position = [1.1, 6.0, 3.0, 256.0];
        c.combat.client_action(crate::npc::EA_SITTING);
        c.pp.gm = 1;
        c.current_hp = 50;
        let id = s.entity.add_client(c);
        std::sync::Arc::make_mut(&mut s.combat_data)
            .caps
            .insert((1, 1, skill::RIPOSTE as u8), 10);
        let mut t = NpcType {
            class_: 1,
            level: 1,
            max_hp: 10,
            current_hp: 10,
            ..Default::default()
        };
        t.combat.min_damage = 1;
        t.combat.max_damage = 2;
        let npc = s.add_npc(Npc::new(Arc::new(t), 0, [1.0, 2.0, 3.0, 0.0], None));
        s.melee_swing(id, npc, SLOT_PRIMARY).await;
        let c = &s.entity.clients[&id];
        assert!(c.combat_hp() < 50);
        let hits: Vec<_> = c
            .outbox
            .iter()
            .filter(|(op, _)| *op == OP_Damage)
            .map(|(_, packet)| {
                let packet = pod::read::<CombatDamage_Struct>(packet).unwrap();
                (
                    packet.source,
                    packet.target,
                    i64::from(packet.damage as i32),
                )
            })
            .collect();
        assert_eq!(hits.len(), 2);
        assert_eq!((hits[0].0, hits[0].1), (npc, id));
        assert!(hits[0].2 > 0);
        assert_eq!(hits[1], (id, npc, DMG_RIPOSTED));

        let c = s.entity.clients.get_mut(&id).unwrap();
        let hp = c.combat_hp();
        c.gminvul = true;
        c.outbox.clear();
        s.melee_swing(npc, id, SLOT_PRIMARY).await;
        let c = &s.entity.clients[&id];
        assert_eq!(c.combat_hp(), hp);
        let packet = &c.outbox.iter().find(|(op, _)| *op == OP_Damage).unwrap().1;
        let hit = pod::read::<CombatDamage_Struct>(packet).unwrap();
        assert_eq!(i64::from(hit.damage as i32), DMG_INVULNERABLE);
    }

    /// `Mob::DoRiposte`: a riposter that is not facing the attacker does not counter and is told "You cannot see your target."
    /// (CANT_SEE_TARGET, attack.cpp:5650-5653); one that faces it counters and hears nothing.
    #[tokio::test]
    async fn a_riposter_that_does_not_face_the_attacker_is_told_it_cannot_see() {
        use crate::client::{ClientState, ConnState};
        use crate::npc_types::NpcType;
        use std::sync::Arc;

        let mut outcomes = vec![];
        for heading in [256.0_f32, 150.0, 180.0, 330.0, 360.0, 100.0, 400.0, 0.0] {
            let (mut s, _) = crate::itest::server(
                0,
                crate::itest::dead_db(),
                vec![crate::itest::test_zone_row()],
            );
            s.rules.set("Combat:UseLiveRiposteMechanics", "true");
            let mut z = crate::zone::Zone::new(&s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0);
            z.spawns.random = Box::new(Scripted::default());
            s.zone = Some(z);
            let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
            c.class_ = 1;
            c.level = 1;
            c.client_state = ClientState::Connected;
            c.conn_state = ConnState::ClientConnectFinished;
            c.position = [1.1, 6.0, 3.0, heading];
            c.combat.client_action(crate::npc::EA_STANDING);
            c.pp.skills[skill::RIPOSTE] = 250;
            c.pp.gm = 1;
            c.current_hp = 50;
            let id = s.entity.add_client(c);
            std::sync::Arc::make_mut(&mut s.combat_data)
                .caps
                .insert((1, 1, skill::RIPOSTE as u8), 10);
            // (`CanHaveSkill` reads the cap at `Character:MaxLevel`)
            let max_level = s.rules.i("Character:MaxLevel") as u8;
            std::sync::Arc::make_mut(&mut s.combat_data)
                .caps
                .insert((1, max_level, skill::RIPOSTE as u8), 10);
            let mut t = NpcType {
                class_: 1,
                level: 1,
                max_hp: 10,
                current_hp: 10,
                ..Default::default()
            };
            t.combat.min_damage = 1;
            t.combat.max_damage = 2;
            let npc = s.add_npc(Npc::new(Arc::new(t), 0, [1.0, 2.0, 3.0, 0.0], None));
            s.melee_swing(npc, id, SLOT_PRIMARY).await;
            let c = &s.entity.clients[&id];
            let countered = c.outbox.iter().any(|(op, p)| {
                *op == OP_Damage
                    && pod::read::<CombatDamage_Struct>(p)
                        .is_ok_and(|d| d.source == id && i64::from(d.damage as i32) > 0)
            });
            let told = c.outbox.iter().any(|(op, p)| {
                *op == eq_rof2::ops::OP_SimpleMessage
                    && p.len() >= 4
                    && u32::from_le_bytes(p[0..4].try_into().unwrap()) == 108
            });
            assert!(
                !(countered && told),
                "heading {heading}: countered and told"
            );
            outcomes.push((countered, told));
        }
        // facing: it counters and hears nothing; in front but not facing: no counter and the message
        assert!(outcomes.contains(&(true, false)), "{outcomes:?}");
        assert!(outcomes.contains(&(false, true)), "{outcomes:?}");
    }

    /// `Mob::AI_Process` ends at `if (IsCasting()) return;` (mob_ai.cpp:973): an NPC in the middle of a cast does not swing and does
    /// not walk after its target; the same NPC with no cast does both.
    #[tokio::test]
    async fn an_npc_in_the_middle_of_a_cast_neither_swings_nor_pursues() {
        use crate::client::{ClientState, ConnState};
        use crate::npc_types::NpcType;
        use std::sync::Arc;
        for casting in [false, true] {
            let (mut s, _) = crate::itest::server(
                0,
                crate::itest::dead_db(),
                vec![crate::itest::test_zone_row()],
            );
            let mut z = crate::zone::Zone::new(&s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0);
            z.can_combat = true;
            s.zone = Some(z);
            crate::timer::set_for_test(1000);
            let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
            c.class_ = 1;
            c.level = 1;
            c.client_state = ClientState::Connected;
            c.conn_state = ConnState::ClientConnectFinished;
            c.position = [1.0, 60.0, 3.0, 0.0];
            c.current_hp = 50;
            let id = s.entity.add_client(c);
            let t = NpcType {
                class_: 1,
                level: 1,
                max_hp: 1000,
                current_hp: 1000,
                runspeed: 1.25,
                ..Default::default()
            };
            let npc = s.add_npc(Npc::new(Arc::new(t), 0, [1.0, 6.0, 3.0, 0.0], None));
            let n = s.entity.npcs.get_mut(&npc).unwrap();
            n.combat.hate.add(id, 10, 0);
            n.combat.target = Some(id);
            if casting {
                n.mob.casting.active = Some(crate::spells::Cast::npc(
                    Arc::new(crate::spell_effects::tests::spell(5303, 193, 1, 0, true)),
                    id,
                    30_000,
                    0,
                    0,
                ));
            }
            for step in 0..4u32 {
                crate::timer::set_for_test(1000 + step * 1500);
                let n = s.entity.npcs.get_mut(&npc).unwrap();
                n.ai_think_timer.trigger();
                n.ai_movement_timer.trigger();
                s.npc_process_all().await;
            }
            // (a walk toward the target is queued as movement commands)
            let pursued = !s.entity.npcs[&npc].mv.commands.is_empty();
            assert_eq!(pursued, !casting, "pursuit, casting {casting}");
            // next to the target: the swings
            let n = s.entity.npcs.get_mut(&npc).unwrap();
            n.position = [1.0, 59.0, 3.0, 0.0];
            n.combat.timers.primary.disable();
            s.npc_melee_tick(npc).await;
            assert_eq!(
                s.entity.npcs[&npc].combat.timers.primary.enabled(),
                !casting,
                "the swings, casting {casting}"
            );
        }
    }

    /// `GetWeaponDamage(Mob*, const ItemData*)` against a mob that is melee immune except to magic (attack.cpp:1126-1160): an NPC
    /// below `Combat:NPCAttackMagicLevel` does nothing to it, unless it has MagicalAttack or wields a magic weapon.
    #[tokio::test]
    async fn a_low_level_npc_does_nothing_to_a_mob_that_is_immune_except_to_magic() {
        // (level, MagicalAttack, a magic item as (slot, item type, damage), hurts): a magic weapon with damage, or a piece of armor,
        // counts; a magic item with no damage, or a magic shield in the off hand, does not (attack.cpp:1136-1146)
        for (level, ability, weapon, hurts) in [
            (5, false, None, false),
            (5, true, None, true),
            (5, false, Some((SLOT_PRIMARY, 0, 5)), true),
            (5, false, Some((SLOT_PRIMARY, 0, 0)), false),
            (5, false, Some((SLOT_SECONDARY, 8, 0)), false),
            (5, false, Some((SLOT_PRIMARY, 10, 0)), true),
            (10, false, None, true),
        ] {
            let (mut s, _client, victim) = crate::spell_effects::tests::zone_fixture();
            s.zone.as_mut().unwrap().can_combat = true;
            let v = s.entity.npcs.get_mut(&victim).unwrap();
            v.ai.special[23] = 1;
            let mut vt = (*v.npc_type).clone();
            vt.special_abilities = "23,1".into();
            v.npc_type = std::sync::Arc::new(vt);
            let mut t = crate::npc_types::NpcType {
                level,
                max_hp: 100,
                current_hp: 100,
                ..Default::default()
            };
            t.combat.min_damage = 5;
            t.combat.max_damage = 10;
            let mut n = Npc::new(std::sync::Arc::new(t), 0, [1.0, 0.0, 0.0, 0.0], None);
            n.ai.special[crate::special_attacks::spec::MAGICAL_ATTACK] = i32::from(ability);
            if let Some((slot, item_type, damage)) = weapon {
                let mut item: crate::item_data::ItemData = eq_rof2::pod::zeroed();
                item.ItemType = item_type;
                item.Magic = 1;
                item.Damage = damage;
                item.Delay = 30;
                n.equipment[slot as usize] = Some(std::sync::Arc::new(item));
            }
            let attacker = s.add_npc(n);
            // (a swing can miss: the best of many)
            let damage = (0..60)
                .filter_map(|_| s.single_swing(attacker, victim, SLOT_PRIMARY, false))
                .map(|(h, _)| h.damage_done)
                .max()
                .unwrap_or(0);
            assert_eq!(
                damage > 0,
                hurts,
                "level {level} MagicalAttack {ability} magic item {weapon:?}: {damage}"
            );
        }
    }

    /// Bare hands of a monk or beastlord of level 30 are magic (attack.cpp:1284), asked through `has_class` as
    /// the other class gates are. Before, the swing read the stored class and did a magic-only target nothing.
    #[tokio::test]
    async fn a_client_of_level_30_with_the_monk_class_hurts_a_magic_only_target_bare_handed() {
        for (mask, level, hurts) in [
            (0, 30, false),
            (1 << class::WARRIOR | 1 << class::MONK, 29, false),
            (1 << class::WARRIOR | 1 << class::MONK, 30, true),
            (1 << class::WARRIOR | 1 << class::BEASTLORD, 30, true),
        ] {
            let (mut s, client, victim) = crate::spell_effects::tests::zone_fixture();
            s.zone.as_mut().unwrap().can_combat = true;
            let v = s.entity.npcs.get_mut(&victim).unwrap();
            let mut vt = (*v.npc_type).clone();
            vt.special_abilities = "23,1".into();
            v.npc_type = std::sync::Arc::new(vt);
            let c = s.entity.clients.get_mut(&client).unwrap();
            (c.class_, c.class_mask, c.level) = (class::WARRIOR, mask, level);
            c.pp.skills[skill::HAND_TO_HAND] = 100;
            let full = s.entity.npcs[&victim].current_hp;
            // (a swing can miss: many of them)
            for _ in 0..60 {
                s.melee_swing(client, victim, SLOT_PRIMARY).await;
            }
            // (a dead one leaves the list)
            let hp = s.entity.npcs.get(&victim).map_or(0, |n| n.current_hp);
            assert_eq!(
                hp < full,
                hurts,
                "mask {mask:#x} level {level}: {hp}/{full}"
            );
        }
    }

    /// Empty fists dual wield for a client with the monk class (`CanThisClassDualWield`, mob.cpp:4653-4655).
    /// Before, only the stored class counted.
    #[test]
    fn a_client_with_the_monk_class_dual_wields_empty_fists() {
        let (mut c, rules) = warrior_with(0, 0);
        c.class_ = class::WARRIOR;
        c.pp.skills[skill::DUAL_WIELD] = 50;
        let mut db = CombatData::default();
        let max = rules.i("Character:MaxLevel").clamp(0, 255) as u8;
        db.caps
            .insert((class::WARRIOR, max, skill::DUAL_WIELD as u8), 200);
        assert!(!can_dual_wield(&c, &db, &rules), "a warrior");
        c.class_mask = 1 << class::WARRIOR | 1 << class::MONK;
        assert!(can_dual_wield(&c, &db, &rules), "and a monk");
    }

    /// `Mob::Attack` for a bot (attack.cpp:1564-1700, bot.cpp:5800 `Bot::SetAttackTimer`): a bot swings with the
    /// weapon in its hand, with its delay and damage, not with an NPC type's (a bot's has none); with nothing
    /// that swings in the hand it does not swing. The other results of this module (clients and NPCs) are the
    /// proof that the shared path is unchanged for them.
    #[tokio::test]
    async fn a_bot_swings_with_the_delay_and_damage_of_its_weapon() {
        use crate::bot::spawn::bot_from_data;
        use crate::npc_types::NpcType;
        use eq_db_repos::tables::bot_data::BotData;
        use std::sync::Arc;

        let (mut s, _) = crate::itest::server(
            0,
            crate::itest::dead_db(),
            vec![crate::itest::test_zone_row()],
        );
        let mut z = crate::zone::Zone::new(&s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0);
        z.can_combat = true;
        s.zone = Some(z);
        crate::timer::set_for_test(1000);
        let row = BotData {
            bot_id: 7,
            owner_id: 42,
            name: "Warbot".into(),
            race: 1,
            class_: 1,
            level: 20,
            hp: 500,
            ..Default::default()
        };
        let mut bot = bot_from_data(&row, None);
        bot.position = [1.0, 2.0, 3.0, 0.0];
        let id = s.add_bot(bot);
        let t = NpcType {
            class_: 1,
            level: 20,
            max_hp: 100_000,
            current_hp: 100_000,
            ..Default::default()
        };
        let npc = s.add_npc(Npc::new(Arc::new(t), 0, [1.5, 2.0, 3.0, 0.0], None));
        // no weapon in the hand: hand to hand (a warrior's fists)
        // a long sword: delay 30 (3 s), damage 20
        let mut sword: eq_rof2::structs::emu::ItemData = eq_rof2::pod::zeroed();
        sword.ID = 1001;
        sword.ItemClass = 0;
        sword.ItemType = 0;
        sword.Damage = 20;
        sword.Delay = 30;
        sword.Slots = 0xffff_ffff;
        sword.Classes = 0xffff;
        sword.Races = 0xffff;
        s.entity.npcs.get_mut(&id).unwrap().equipment[13] = Some(Arc::new(sword));
        {
            let n = s.entity.npcs.get_mut(&id).unwrap();
            n.combat.target = Some(npc);
            n.combat.hate.add(npc, 1, 1);
            let b = n.bot.as_deref_mut().unwrap();
            b.owner = Some(1);
            // GetDefaultBotBaseSetting: a melee class never stops meleeing (255)
            b.base_settings.stop_melee_level = 255;
            // the AI step reached the swings
            b.process.melee_ok = true;
        }
        crate::timer::set_for_test(1001);
        s.npc_melee_tick(id).await;
        let n = &s.entity.npcs[&id];
        let delay = n.combat.timers.primary.duration();
        assert_eq!(delay, 3000, "the sword's delay of 30 tenths of a second");
        let hp0 = s.entity.npcs[&npc].current_hp;
        for i in 0..60 {
            crate::timer::set_for_test(10_000 + i);
            s.melee_swing(id, npc, SLOT_PRIMARY).await;
        }
        assert!(
            s.entity.npcs[&npc].current_hp < hp0,
            "the bot hurt its target with the sword (an NPC type with no damage deals none)"
        );
        // a hand that holds something that is no weapon (a shield) does not swing, and never with an NPC's damage
        let mut shield: eq_rof2::structs::emu::ItemData = eq_rof2::pod::zeroed();
        shield.ID = 1002;
        shield.ItemType = 8;
        shield.Slots = 0xffff_ffff;
        s.entity.npcs.get_mut(&id).unwrap().equipment[14] = Some(Arc::new(shield));
        assert!(s.single_swing(id, npc, SLOT_SECONDARY, false).is_none());
    }

    /// bot.cpp:2455: a bot swings only where its AI step allowed it (`melee_ok`).
    #[tokio::test]
    async fn a_bot_swings_only_where_the_ai_step_allows() {
        use crate::bot::spawn::bot_from_data;
        use crate::npc_types::NpcType;
        use eq_db_repos::tables::bot_data::BotData;
        use std::sync::Arc;

        let (mut s, _) = crate::itest::server(
            0,
            crate::itest::dead_db(),
            vec![crate::itest::test_zone_row()],
        );
        let mut z = crate::zone::Zone::new(&s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0);
        z.can_combat = true;
        s.zone = Some(z);
        crate::timer::set_for_test(1000);
        let row = BotData {
            bot_id: 7,
            owner_id: 42,
            name: "Warbot".into(),
            race: 1,
            class_: 1,
            level: 20,
            hp: 500,
            ..Default::default()
        };
        let mut bot = bot_from_data(&row, None);
        bot.position = [1.0, 2.0, 3.0, 0.0];
        let id = s.add_bot(bot);
        let t = NpcType {
            class_: 1,
            level: 20,
            max_hp: 100_000,
            current_hp: 100_000,
            ..Default::default()
        };
        let npc = s.add_npc(Npc::new(Arc::new(t), 0, [1.5, 2.0, 3.0, 0.0], None));
        let set = |s: &mut crate::Server, ranged: bool, stop: u8| {
            let n = s.entity.npcs.get_mut(&id).unwrap();
            n.combat.target = Some(npc);
            n.combat.hate.add(npc, 1, 1);
            let b = n.bot.as_deref_mut().unwrap();
            b.owner = Some(1);
            b.base_settings.ranged = ranged;
            b.base_settings.stop_melee_level = stop;
        };
        set(&mut s, false, 255);
        s.npc_melee_tick(id).await;
        assert!(
            !s.entity.npcs[&id].combat.timers.primary.enabled(),
            "the AI step has not allowed the swings"
        );
        s.entity
            .npcs
            .get_mut(&id)
            .unwrap()
            .bot
            .as_deref_mut()
            .unwrap()
            .process
            .melee_ok = true;
        s.npc_melee_tick(id).await;
        assert!(s.entity.npcs[&id].combat.timers.primary.enabled());
    }

    /// attack.cpp:1265-1307: the recommended level penalty is a client's; bot.cpp:5808 and attack.cpp:1612: a bow in a
    /// bot's hand swings on hand to hand (it is no cancelled swing); the monk epic and gloves count for clients only.
    #[test]
    fn the_client_only_weapon_rules_do_not_reach_a_bot() {
        let (s, _) = crate::itest::server(0, crate::itest::dead_db(), vec![]);
        let mut it: eq_rof2::structs::emu::ItemData = eq_rof2::pod::zeroed();
        it.ID = 3001;
        it.Damage = 40;
        it.Delay = 30;
        it.RecLevel = 40;
        let w = ItemInstance::new(
            std::sync::Arc::new(it),
            1,
            &mut crate::item_instance::Serials::default(),
        );
        assert_eq!(
            s.weapon_raw_damage(&w, 20, true, false),
            40,
            "a bot takes no penalty"
        );
        assert!(
            s.weapon_raw_damage(&w, 20, true, true) < 40,
            "a client does"
        );
        assert_eq!(weapon_skill(5), skill::HAND_TO_HAND);
    }

    /// `HateList::GetMobWithMostHateOnList` (hate_list.cpp:348-545), one rule at a time. `hate` is the list of the center
    /// in order: (name of the entry, its hate, a buff of it: "mez", "sanctuary", "flee" (the flee at low HP; NPCs only) or none).
    fn hate_top(
        smart: bool,
        hate: &[(&str, i64, &str)],
        npcs: &[(&str, i64, &str)],
    ) -> Option<String> {
        use crate::client::{ClientState, ConnState};
        use crate::npc_types::NpcType;
        let (mut s, _) = crate::itest::server(0, crate::itest::dead_db(), vec![]);
        s.rules
            .set("Aggro:SmartAggroList", if smart { "true" } else { "false" });
        // (no melee range rule: every mob stands on the same spot here)
        s.rules.set("Aggro:MeleeRangeAggroMod", "0");
        let mut ids = HashMap::new();
        let mut center = Npc::new(std::sync::Arc::new(NpcType::default()), 0, [0.0; 4], None);
        center.max_hp = 100;
        center.current_hp = 100;
        let center = s.add_npc(center);
        let mut add = |s: &mut crate::Server, name: &str, client: bool, buff: &str| {
            let id = if client {
                let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
                c.client_state = if buff == "ld" {
                    ClientState::LinkDead
                } else {
                    ClientState::Connected
                };
                c.conn_state = ConnState::ClientConnectFinished;
                c.name = name.as_bytes().to_vec();
                c.current_hp = 100;
                c.max_hp = 100;
                c.buffs.mezzed = buff == "mez";
                c.buffs.stats.more.sanctuary = buff == "sanctuary";
                s.entity.add_client(c)
            } else {
                let mut n = Npc::new(std::sync::Arc::new(NpcType::default()), 0, [0.0; 4], None);
                n.max_hp = 100;
                n.current_hp = 100;
                n.spawned = true;
                n.buffs.mezzed = buff == "mez";
                n.buffs.stats.more.sanctuary = buff == "sanctuary";
                n.ai.flee_mode = buff == "flee";
                s.add_npc(n)
            };
            ids.insert(id, name.to_string());
            id
        };
        let mut entries = vec![];
        for (name, h, buff) in hate {
            entries.push((add(&mut s, name, true, buff), *h));
        }
        for (name, h, buff) in npcs {
            entries.push((add(&mut s, name, false, buff), *h));
        }
        let list = &mut s.entity.npcs.get_mut(&center).unwrap().combat.hate;
        for (id, h) in entries {
            list.add(id, h, 0);
        }
        s.mob_with_most_hate(center, HateFilter::All, true)
            .map(|id| ids[&id].clone())
    }

    /// A script's hate top takes a linkdead client: `GetMobWithMostHateOnList` does not ask. Before, it was passed
    /// over.
    #[test]
    fn a_scripts_hate_top_may_be_linkdead() {
        for smart in [true, false] {
            assert_eq!(
                hate_top(smart, &[("Gone", 500, "ld"), ("Zed", 10, "")], &[]).as_deref(),
                Some("Gone")
            );
        }
    }

    /// Sanctuary, divine aura, mez and fear apply to every mob on the list, an NPC too (hate_list.cpp:405-425).
    #[test]
    fn a_mezzed_npc_on_the_hate_list_loses_to_an_ordinary_entry() {
        assert_eq!(
            hate_top(true, &[("Zed", 10, "")], &[("Pet", 500, "mez")]).as_deref(),
            Some("Zed")
        );
        assert_eq!(
            hate_top(true, &[("Zed", 10, "")], &[("Pet", 500, "")]).as_deref(),
            Some("Pet")
        );
        // the flee at low HP is `IsFeared()` too
        assert_eq!(
            hate_top(true, &[("Zed", 10, "")], &[("Pet", 500, "flee")]).as_deref(),
            Some("Zed")
        );
    }

    /// Without `Aggro:SmartAggroList` the plain top counts (hate_list.cpp:513-545): no weights, a mezzed entry is not passed over.
    #[test]
    fn without_the_smart_list_the_plain_hate_top_is_taken() {
        assert_eq!(
            hate_top(false, &[("Zed", 10, ""), ("Hero", 300, "mez")], &[]).as_deref(),
            Some("Hero")
        );
        assert_eq!(
            hate_top(true, &[("Zed", 10, ""), ("Hero", 300, "mez")], &[]).as_deref(),
            Some("Zed")
        );
    }

    /// Sanctuary, mez, fear and divine aura only take the top while nothing was taken yet (`hate == -1`): a sanctuary entry
    /// that comes after a mezzed one does not replace it.
    #[test]
    fn sanctuary_only_takes_the_top_when_nothing_was_taken() {
        assert_eq!(
            hate_top(true, &[("Hero", 300, "mez"), ("Zed", 10, "sanctuary")], &[]).as_deref(),
            Some("Hero")
        );
        assert_eq!(
            hate_top(true, &[("Zed", 10, "sanctuary"), ("Hero", 300, "mez")], &[]).as_deref(),
            Some("Zed")
        );
    }
}
