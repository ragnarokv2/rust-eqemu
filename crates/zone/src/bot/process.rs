//! `Bot::Process` (zone/bot.cpp:1653) for the parts that are not the AI: the 6 second tic (rest state and the
//! regeneration of hit points, mana and endurance), the hit point update, and the autosave.
//! `Bot::AI_Process` is B5b..d.
//!
//! shortcuts: the heroic hit point regen is 0.

use crate::Server;

/// `BOT_KEEP_ALIVE_INTERVAL` (bot.h:35)
const BOT_KEEP_ALIVE_INTERVAL: u32 = 5000;
use crate::stats_window::player_race_bit;
use crate::timer::Timer;

/// What a bot keeps for `Process`: `rest_timer`, `RestRegen*`, `m_auto_save_timer`, `send_hp_update_timer`.
/// What [`Server::bot_regen_totals`] gives.
pub(crate) struct BotRegen {
    pub rows: [crate::stats_window::Regen; 3],
}

#[derive(Clone)]
pub struct ProcessState {
    /// `rest_timer(1)`, disabled by the constructor
    pub rest: Timer,
    /// `RestRegenHP`, `RestRegenMana`, `RestRegenEndurance`
    pub rest_regen: [i64; 3],
    /// `m_auto_save_timer`: a default `Timer` (0 ms), started by `Spawn`
    pub auto_save: Timer,
    /// `send_hp_update_timer(2000)`
    pub hp_update: Timer,
    /// `last_hp_percent`
    pub last_hp_percent: i32,
    /// `BotCastPet` of a wizard: the familiar buff (spell, slot) whose `MakePet` runs in the next `Process`,
    /// which is async (the spell AI is not)
    pub pending_familiar: Option<(u16, usize)>,
    /// `AI_AddBotSpells` after a level change (level.rs), run by the next `Process`
    pub reload_spells: bool,
    /// `is_using_item_click` (`SetIsUsingItemClick`): the cast in progress is an item click
    pub using_item_click: bool,
    /// `m_combat_jitter_timer`: a default `Timer` (0 ms) that `Bot::Bot` (the load constructor) starts
    pub jitter: Timer,
    /// `monkattack_timer(1000)` and `taunt_timer` (started at 1000 by `CalcBotStats`)
    pub monk_attack: Timer,
    pub taunt: Timer,
    /// `m_rogue_evade_timer` and `m_monk_evade_timer` (started by `Bot::Bot` for a rogue and a monk, due at once)
    pub rogue_evade: Timer,
    /// `m_auto_defend_timer`: disabled until `TryAutoDefend` starts it
    pub auto_defend: Timer,
    pub monk_evade: Timer,
    /// what the AI step asks of the server (it has no say or spell of its own)
    pub events: Vec<AiEvent>,
    /// `Bot:Camp(save)` of a script, done by the bot's next `Process`
    pub camp: Option<bool>,
    /// the AI step reached the melee swings (bot.cpp:2455: at combat range, facing, no cast, not ranged, below
    /// the stop melee level): the NPC melee tick swings only then
    pub melee_ok: bool,
    /// `m_combat_round_alert_flag`: the "I do not have any ammo!" and "I can't backstab with this weapon!" lines
    /// are said once a combat round (`BotPullerProcess`, `IsValidTarget` failing and `DoOutOfCombatChecks` clear it)
    pub combat_round_alert: bool,
    /// `m_ping_timer` (`BOT_KEEP_ALIVE_INTERVAL`, 5 s): off while the bot moves
    pub ping: Timer,
    /// `mana_timer` (2 s) of `Mob`, read by the raid packets of `Bot::AI_Process`
    pub mana: Timer,
    /// `last_hp_percent` of the bot's pet (`Mob::SendHPUpdate`)
    pub pet_hp_percent: i32,
}

/// A request of the AI step for the server.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AiEvent {
    /// `RaidGroupSay("Pulling {target}.")`
    Pulling(u16),
    /// `InterruptSpell`
    Interrupt,
    /// `BotMeditate(IsSitting())` of `GetBotTarget`
    Meditate,
    /// `Stand()` of `Bot::RunTo`: the appearance changed in the step, the server tells the clients
    StoodUp,
    /// `SendAddPlayerState(Aggressive)` (true) or `SendRemovePlayerState(Aggressive)` (false), after the state bit changed
    Aggressive(bool),
    /// what the AI does to the bot's pet (bot.cpp: the `GetPet()` lines of `AI_Process`, `SetOwnerTarget`,
    /// `BotPullerProcess`, the flag checks and `IsValidTarget`); the server runs it (`Server::bot_pet_order`)
    Pet(PetAi),
}

/// An order of the AI to the pet of a bot (the pet is a mob of its own: the AI step has no say in it).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PetAi {
    /// `GetPet()->SetPetOrder(PetOrder::Follow)`
    Follow,
    /// `SetPetOrder(Follow)` and `SaveGuardSpot(true)`: the flags of a pull end
    FollowClearGuard,
    /// `HasControllablePet(BackOff)`: `WipeHateList`, `SetTarget(nullptr)`
    BackOff,
    /// `HasPet()`: `WipeHateList`, `SetTarget(nullptr)`
    StandDown,
    /// `HasControllablePet(Attack)`: `WipeHateList`, `AddToHateList(target, 1)`, `SetTarget(target)`
    Attack(u16),
    /// `HasControllablePet(Attack)`: `AddToHateList(target, 1)`, `SetTarget(target)`
    Assist(u16),
    /// `HasControllablePet(Attack)`: `SetTarget(target)` (a hate list that is known to have it)
    Target(u16),
    /// the target is invalid: `RemoveFromHateList(target)`, `SetTarget(nullptr)`
    Drop(u16),
    /// a pull that worked: a pet that is held back forgets the fight, any other joins it
    PullHated(u16),
    /// a pull starts: the pet forgets its fight and, with `HasControllablePet(Guard)`, guards where the bot stands
    PullGuard,
}

/// `Timer t; t.Start();` with the default period of 0: enabled and due at once (`Timer::new(0)` is a disabled one).
fn started() -> Timer {
    let mut t = Timer::new(0);
    t.start(0);
    t
}

impl Default for ProcessState {
    fn default() -> Self {
        let mut rest = Timer::new(1);
        rest.disable();
        let mut auto_save = Timer::new(0);
        auto_save.disable();
        ProcessState {
            rest,
            rest_regen: [0; 3],
            auto_save,
            hp_update: Timer::new(2000),
            last_hp_percent: 0,
            pending_familiar: None,
            reload_spells: false,
            using_item_click: false,
            jitter: started(),
            monk_attack: Timer::new(1000),
            taunt: Timer::new(1000),
            rogue_evade: started(),
            auto_defend: Timer::disabled(),
            monk_evade: started(),
            events: Vec::new(),
            camp: None,
            melee_ok: false,
            combat_round_alert: false,
            ping: Timer::disabled(),
            mana: Timer::new(2000),
            pet_hp_percent: 0,
        }
    }
}

/// `Bot::LevelRegen` (bot.cpp:6703): `bonus_races` is `Character:BaseHPRegenBonusRaces`. (The client's
/// version adds more for a sitting or feigning character above level 50; the bot's does not.)
pub fn level_regen(level: i32, sitting: bool, race: u16, bonus_races: i32) -> i64 {
    let bonus = player_race_bit(race) & (bonus_races as u32) != 0;
    let m1: i32 = if bonus { 2 } else { 1 };
    if level < 51 {
        let base = match level {
            ..=19 => 2,
            20..=49 => 3,
            _ => 4,
        };
        return i64::from(if sitting { base * m1 } else { m1 });
    }
    let (tmp, m2) = match level {
        51..=55 => (2, if bonus { 3.0f32 } else { 1.0 }),
        56..=59 => (3, if bonus { 3.34 } else { 1.0 }),
        60 => (4, if bonus { 3.0 } else { 1.0 }),
        61 | 62 => (5, if bonus { 2.8 } else { 1.0 }),
        63 | 64 => (6, if bonus { 2.67 } else { 1.0 }),
        _ => (7, if bonus { 2.58 } else { 1.0 }),
    };
    (tmp as f32 * m2) as i64
}

/// `Bot::CalcEnduranceRegen` (bot.cpp:6933): `bonus` is the spell and item `EnduranceRegen`.
pub fn endurance_regen(level: i32, bonus: i64, multiplier: i32) -> i64 {
    ((level * 4 / 10 + 2) as i64 + bonus) * i64::from(multiplier) / 100
}

/// `Bot::CalcManaRegen` (bot.cpp:6761). `melee` is `GetArchetype() == Melee`; `heroic` is the heroic INT or WIS part
/// (`HeroicINT * Character:HeroicIntelligenceMultiplier / 25`, a float added to the integer regen); `spell`, `item`,
/// `aa` are the three `ManaRegen` bonuses.
#[allow(clippy::too_many_arguments)]
pub fn mana_regen(
    level: i32,
    class: u8,
    sitting: bool,
    melee: bool,
    meditate: i32,
    (spell, item, aa): (i64, i64, i64),
    heroic: f64,
    multiplier: i32,
    rate: f32,
) -> i64 {
    // a bard: 2 sitting, else 1, plus the item and AA regen (not the spell's), and nothing else
    if class == 8 {
        return (if sitting { 2 } else { 1 }) + item + aa;
    }
    let mut regen: i64 = 2;
    if sitting && !melee {
        regen = i64::from(((meditate / 10) + (level - (level / 4))) / 4 + 4);
    }
    regen += spell + item;
    // `regen += float` truncates the sum
    regen = (regen as f64 + heroic) as i64;
    regen += aa;
    regen = regen * i64::from(multiplier) / 100;
    (regen as f32 * rate) as i64
}

impl Server {
    /// `Bot::Process` without the AI, for the bot `id`: the tic, the hit point update and the autosave.
    pub(crate) async fn bot_process(&mut self, id: u16) {
        let Some(n) = self.entity.npcs.get(&id) else {
            return;
        };
        let Some(b) = n.bot.as_deref() else {
            return;
        };
        // no owner: Process returns false (a depopping bot forgets its owner)
        if b.owner.is_none() {
            return;
        }
        // a script's `Bot:Camp(save)`
        if let Some(save) = b.process.camp {
            if let Some(b) = self
                .entity
                .npcs
                .get_mut(&id)
                .and_then(|n| n.bot.as_deref_mut())
            {
                b.process.camp = None;
            }
            self.bot_camp(id, save).await;
            return;
        }
        let familiar = self
            .entity
            .npcs
            .get_mut(&id)
            .and_then(|n| n.bot.as_deref_mut())
            .and_then(|b| b.process.pending_familiar.take());
        if let Some((spell, slot)) = familiar {
            self.bot_make_familiar(id, spell, slot).await;
        }
        let reload = self
            .entity
            .npcs
            .get_mut(&id)
            .and_then(|n| n.bot.as_deref_mut())
            .is_some_and(|b| std::mem::take(&mut b.process.reload_spells));
        if reload {
            self.bot_load_spell_lists(id).await;
        }
        let Some(n) = self.entity.npcs.get(&id) else {
            return;
        };
        if n.p_depop {
            if let Some(b) = self
                .entity
                .npcs
                .get_mut(&id)
                .and_then(|n| n.bot.as_deref_mut())
            {
                b.owner = None;
                b.owner_character_id = 0;
            }
            return;
        }
        if self
            .entity
            .npcs
            .get_mut(&id)
            .is_some_and(|n| n.regen_tic.check())
        {
            // shortcut: the heroic buckets are read on this tic, not at every `CalcBonuses` (bot.cpp:6322)
            let bot_id = self.bot_id_of_entity(id);
            if self.rules.b("Character:HeroicStatsUseDataBucketsToScale") {
                let buckets = crate::bot::spawn::read_heroic_buckets(self.db.clone(), bot_id).await;
                self.bot_set_heroic_buckets(id, buckets);
            }
            self.bot_tic(id);
        }
        // send_hp_update_timer.Check(false), then SendHPUpdate (which restarts it)
        let hp_due = self
            .entity
            .npcs
            .get_mut(&id)
            .and_then(|n| n.bot.as_deref_mut())
            .is_some_and(|b| b.process.hp_update.check_reset(false));
        if hp_due {
            self.bot_send_hp_update(id);
            // "hack fix until percentage changes can be implemented": the group gets its mana and endurance too
            self.send_bot_group_mana_end(id);
            // `if (HasPet()) GetPet()->SendHPUpdate();`
            self.bot_pet_send_hp_update(id);
        }
        // m_ping_timer: a bot standing still repeats its position to the clients every 5 s (SentPositionPacket, no deltas)
        let ping = self.entity.npcs.get_mut(&id).and_then(|n| {
            let moving = n.moving;
            let b = n.bot.as_deref_mut()?;
            if moving {
                b.process.ping.disable();
                return None;
            }
            if !b.process.ping.enabled() {
                b.process.ping.start(BOT_KEEP_ALIVE_INTERVAL);
            }
            let due = b.process.ping.check();
            let mut u = crate::zone_npcs::npc_position_update(n);
            u.set_delta_x(0);
            u.set_delta_y(0);
            u.set_delta_z(0);
            u.set_delta_heading(0);
            due.then(|| crate::pod::to_vec(&u))
        });
        if let Some(u) = ping {
            self.entity
                .queue_clients(Some(id), true, eq_rof2::ops::OP_ClientUpdate, &u);
        }
        // m_auto_save_timer
        let save_due = self
            .entity
            .npcs
            .get_mut(&id)
            .and_then(|n| n.bot.as_deref_mut())
            .is_some_and(|b| b.process.auto_save.check());
        if save_due {
            let secs = self.rules.i("Bots:AutosaveIntervalSeconds");
            if let Some(b) = self
                .entity
                .npcs
                .get_mut(&id)
                .and_then(|n| n.bot.as_deref_mut())
            {
                b.process.auto_save.start((secs as u32).wrapping_mul(1000));
            }
            self.bot_save(id).await;
        }
        // `Bot::AI_Process` (it runs unless the bot is mezzed or stunned): a bot of a raid tells the raid its health,
        // mana and endurance every 2 s (`mana_timer`, or the hit point update timer coming due)
        let Some(n) = self.entity.npcs.get_mut(&id) else {
            return;
        };
        if n.buffs.mezzed || n.combat.stun.active() {
            return;
        }
        let name = eq_db_repos::latin1_decode(&n.name);
        let Some(b) = n.bot.as_deref_mut() else {
            return;
        };
        let due = b.process.mana.check() || b.process.hp_update.check();
        if due && self.raids.by_member(&name).is_some() {
            self.send_bot_raid_hp_mana_end(id);
        }
    }

    /// `Bot::CalcHPRegen`, `CalcManaRegen` and `CalcEnduranceRegen` with the regeneration caps, as `bot_tic` adds them
    /// (the stats window reads the same numbers). `rows` are health, mana, endurance; the base of mana is 0 there.
    pub(crate) fn bot_regen_totals(&self, id: u16) -> Option<BotRegen> {
        let n = self.entity.npcs.get(&id)?;
        let b = n.bot.as_deref()?;
        let (level, class, sitting) = (i32::from(n.level), n.class_, n.appearance == 1);
        let rules = &self.rules;
        let caps = (
            b.calc.hp_regen_cap,
            b.calc.mana_regen_cap,
            b.calc.endurance_regen_cap,
        );
        let held = |v: i64, cap: i64| if cap == 0 { v } else { v.min(cap) };
        let item = n.item_bonuses.as_deref();
        let ib = |f: fn(&eq_formulas::StatBonuses) -> i64| item.map_or(0, f);
        let ib_i32 = |f: fn(&eq_formulas::StatBonuses) -> i32| item.map_or(0, f);
        let spell = &n.mob.buffs.stats;
        let aa = n.aa.as_ref().map(|a| a.bonuses.clone()).unwrap_or_default();
        let base = level_regen(
            level,
            sitting,
            b.base_race,
            rules.i("Character:BaseHPRegenBonusRaces"),
        );
        let hp = (base
            + held(ib(|b| b.hp_regen), caps.0)
            + spell.hp_regen
            + ib(|b| b.heroic_hp_regen)
            + aa.hp_regen
            + i64::from(self.bot_group_aa_health_regeneration(id)))
            * i64::from(rules.i("Character:HPRegenMultiplier"))
            / 100;
        let heroic = match class {
            5 | 11..=14 => {
                f64::from(ib_i32(|b| b.more.heroic_int))
                    * f64::from(rules.r("Character:HeroicIntelligenceMultiplier"))
                    / 25.0
            }
            2..=4 | 6 | 10 | 15 => {
                f64::from(ib_i32(|b| b.more.heroic_wis))
                    * f64::from(rules.r("Character:HeroicWisdomMultiplier"))
                    / 25.0
            }
            _ => 0.0,
        };
        let meditate = i32::from(self.bot_max_skill(crate::vitals::MEDITATE, n.class_, n.level));
        let mana = mana_regen(
            level,
            class,
            sitting,
            matches!(class, 1 | 7 | 9 | 16),
            meditate,
            (
                spell.more.mana_regen,
                held(ib(|b| b.more.mana_regen), caps.1),
                aa.more.mana_regen,
            ),
            heroic,
            rules.i("Character:ManaRegenMultiplier"),
            rules.r("Bots:ManaRegen").max(0.0),
        );
        let end = endurance_regen(
            level,
            spell.endurance_regen + held(ib(|b| b.endurance_regen), caps.2),
            rules.i("Character:EnduranceRegenMultiplier"),
        );
        use crate::stats_window::Regen;
        Some(BotRegen {
            rows: [
                Regen {
                    base,
                    cap: caps.0,
                    total: hp,
                },
                Regen {
                    base: 0,
                    cap: caps.1,
                    total: mana,
                },
                Regen {
                    base: 0,
                    cap: caps.2,
                    total: end,
                },
            ],
        })
    }

    /// The `tic_timer` block of `Bot::Process`: the rest timer, `CalcRestState`, then the regeneration.
    fn bot_tic(&mut self, id: u16) {
        let rest_enabled = self.rules.b("Character:RestRegenEnabled");
        let rest_secs = self.rules.i("Character:RestRegenTimeToActivate");
        let (hp_mult, mana_mult, end_mult) = (
            self.rules.i("Character:HPRegenMultiplier"),
            self.rules.i("Character:ManaRegenMultiplier"),
            self.rules.i("Character:EnduranceRegenMultiplier"),
        );
        let bonus_races = self.rules.i("Character:BaseHPRegenBonusRaces");
        let rate = self.rules.r("Bots:ManaRegen").max(0.0);
        let heroic_int_mult = f64::from(self.rules.r("Character:HeroicIntelligenceMultiplier"));
        let heroic_wis_mult = f64::from(self.rules.r("Character:HeroicWisdomMultiplier"));
        let fast = self.zone.as_ref().map(|z| {
            [
                i64::from(z.newzone_data.fast_regen_hp).max(1),
                i64::from(z.newzone_data.fast_regen_mana).max(1),
                i64::from(z.newzone_data.fast_regen_endurance).max(1),
            ]
        });
        let group_regen = i64::from(self.bot_group_aa_health_regeneration(id));
        // CalcManaRegen (bot.cpp:6761): a sitting bot below full mana drops the buffs that do not allow sitting
        if self
            .entity
            .npcs
            .get(&id)
            .is_some_and(|n| n.appearance == 1 && n.mob.mana < n.mob.max_mana)
        {
            self.fade_sit_modifier_buffs(id);
        }
        // CalcRestState (bot.cpp:6689): a detrimental buff with tics left that does not allow rest
        let rest_blocked = self.entity.npcs.get(&id).is_some_and(|n| {
            n.mob.buffs.slots.iter().flatten().any(|b| {
                b.row.ticsremaining > 0
                    && self
                        .spells
                        .get(b.row.spell_id)
                        .is_some_and(|s| !s.is_beneficial() && s.extra.ints.allow_rest == 0)
            })
        });
        // GetSkill(Meditate): a bot's skills are the caps of its class and level
        let meditate = self.entity.npcs.get(&id).map_or(0, |n| {
            i32::from(self.bot_max_skill(crate::vitals::MEDITATE, n.class_, n.level))
        });
        let Some(n) = self.entity.npcs.get_mut(&id) else {
            return;
        };
        let engaged = !n.combat.hate.is_empty();
        let sitting = n.appearance == 1;
        let (level, class) = (i32::from(n.level), n.class_);
        let item = n.item_bonuses.clone();
        let caps = n
            .bot
            .as_deref()
            .map(|b| {
                (
                    b.calc.hp_regen_cap,
                    b.calc.mana_regen_cap,
                    b.calc.endurance_regen_cap,
                )
            })
            .unwrap_or_default();
        // ProcessItemCaps: the items' regeneration is held to the caps (0: not worked out yet)
        let held = |v: i64, cap: i64| if cap == 0 { v } else { v.min(cap) };
        let spell = n.mob.buffs.stats.clone();
        // aabonuses (Bot::LoadAAs)
        let aa = n.aa.as_ref().map(|a| a.bonuses.clone()).unwrap_or_default();
        let base_race = n.bot.as_deref().map_or(n.race, |b| b.base_race);
        let Some(b) = n.bot.as_deref_mut() else {
            return;
        };
        // not engaged and no rest timer: start it
        if !engaged && !b.process.rest.enabled() {
            b.process.rest.start((rest_secs as u32).wrapping_mul(1000));
        }
        // CalcRestState
        if rest_enabled {
            b.process.rest_regen = [0; 3];
            if !engaged && sitting && b.process.rest.check_reset(false) && !rest_blocked {
                let f = fast.unwrap_or([1; 3]);
                b.process.rest_regen = [
                    6 * (n.mob.max_hp / f[0]),
                    6 * (n.mob.max_mana / f[1]),
                    6 * (n.mob.max_end / f[2]),
                ];
            }
        }
        let rest = b.process.rest_regen;
        let ib = |f: fn(&eq_formulas::StatBonuses) -> i64| item.as_deref().map_or(0, f);
        let ib_i32 = |f: fn(&eq_formulas::StatBonuses) -> i32| item.as_deref().map_or(0, f);
        if n.mob.current_hp < n.mob.max_hp {
            let heroic_hp_regen = ib(|b| b.heroic_hp_regen);
            let regen = level_regen(level, sitting, base_race, bonus_races)
                + held(ib(|b| b.hp_regen), caps.0)
                + spell.hp_regen
                + heroic_hp_regen
                + aa.hp_regen
                + group_regen;
            let regen = regen * i64::from(hp_mult) / 100;
            n.mob.current_hp = (n.mob.current_hp + regen + rest[0]).clamp(0, n.mob.max_hp);
        }
        if n.mob.mana < n.mob.max_mana {
            // Archetype::Melee: warrior, monk, rogue, berserker
            let melee = matches!(class, 1 | 7 | 9 | 16);
            // IsHeroicINTCasterClass / IsHeroicWISCasterClass (classes.cpp:471)
            let heroic = match class {
                5 | 11..=14 => f64::from(ib_i32(|b| b.more.heroic_int)) * heroic_int_mult / 25.0,
                2..=4 | 6 | 10 | 15 => {
                    f64::from(ib_i32(|b| b.more.heroic_wis)) * heroic_wis_mult / 25.0
                }
                _ => 0.0,
            };
            let regen = mana_regen(
                level,
                class,
                sitting,
                melee,
                meditate,
                (
                    spell.more.mana_regen,
                    held(ib(|b| b.more.mana_regen), caps.1),
                    aa.more.mana_regen,
                ),
                heroic,
                mana_mult,
                rate,
            );
            n.mob.mana = (n.mob.mana + regen + rest[1]).clamp(0, n.mob.max_mana);
        }
        if n.mob.endurance < n.mob.max_end {
            let regen = endurance_regen(
                level,
                spell.endurance_regen + held(ib(|b| b.endurance_regen), caps.2),
                end_mult,
            );
            n.mob.endurance = (n.mob.endurance + regen + rest[2]).clamp(0, n.mob.max_end);
        }
    }

    /// `Mob::SendHPUpdate` for the pet of bot `id` when its health percent changed: whoever targets it, and (a pet of a bot)
    /// the owner of the bot and its group and raid.
    fn bot_pet_send_hp_update(&mut self, id: u16) {
        let Some(pet) = self.pet_of(id) else { return };
        let Some(owner) = self
            .entity
            .npcs
            .get(&id)
            .and_then(|n| n.bot.as_deref())
            .and_then(|b| b.owner)
        else {
            return;
        };
        let Some(p) = self.entity.npcs.get(&pet) else {
            return;
        };
        let pct = (p.current_hp.max(0) * 100 / p.max_hp.max(1)) as i32;
        let packet = crate::combat::mob_health(pet, p.current_hp, p.max_hp);
        let Some(b) = self
            .entity
            .npcs
            .get_mut(&id)
            .and_then(|n| n.bot.as_deref_mut())
        else {
            return;
        };
        if std::mem::replace(&mut b.process.pet_hp_percent, pct) == pct {
            return;
        }
        self.queue_mob_health(pet, &packet);
        self.send_bot_pet_packets(pet, owner);
    }

    /// `Mob::SendHPUpdate` for a bot: the clients that target it, and its group, when the percent changed.
    pub(crate) fn bot_send_hp_update(&mut self, id: u16) {
        let Some(n) = self.entity.npcs.get_mut(&id) else {
            return;
        };
        let pct = (n.current_hp.max(0) * 100 / n.max_hp.max(1)) as i32;
        let (hp, max) = (n.current_hp, n.max_hp);
        let Some(b) = n.bot.as_deref_mut() else {
            return;
        };
        b.process.hp_update.start(0);
        if pct == b.process.last_hp_percent {
            return;
        }
        b.process.last_hp_percent = pct;
        let packet = crate::combat::mob_health(id, hp, max);
        for c in self.entity.clients.values_mut() {
            if c.combat.target == Some(id) {
                c.queue(eq_rof2::ops::OP_MobHealth, packet.clone());
            }
        }
        self.send_hp_packets_from(id);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// bot.cpp:6703-6750: below 51 the level and sitting decide (the bonus races double it), from 51 up
    /// a table with a race multiplier.
    #[test]
    fn level_regen_follows_upstream() {
        assert_eq!(level_regen(10, false, 1, 4352), 1);
        assert_eq!(level_regen(10, true, 1, 4352), 2);
        assert_eq!(level_regen(30, true, 8, 4352), 3); // a dwarf: not a bonus race
        assert_eq!(level_regen(30, true, 9, 4352), 6); // a troll (bit 256) doubles
        assert_eq!(level_regen(30, false, 128, 4352), 2); // an iksar (bit 4096) too
        assert_eq!(level_regen(55, false, 1, 4352), 2);
        assert_eq!(level_regen(58, false, 9, 4352), (3.0f32 * 3.34) as i64);
        assert_eq!(level_regen(70, false, 1, 4352), 7);
    }

    /// bot.cpp:6933-6937 and 6761-6798.
    #[test]
    fn endurance_and_mana_regen() {
        assert_eq!(endurance_regen(20, 3, 100), 13); // 20 * 4 / 10 + 2 + 3
        assert_eq!(endurance_regen(20, 3, 50), 6);
        // a bard sitting
        assert_eq!(
            mana_regen(30, 8, true, false, 0, (9, 1, 1), 0.0, 100, 2.0),
            4
        );
        // a caster standing: 2 + bonuses, times the rate
        assert_eq!(
            mana_regen(30, 12, false, false, 0, (1, 0, 0), 0.0, 100, 2.0),
            6
        );
        // a caster sitting with 100 meditate: ((10 + 30 - 7) / 4) + 4 = 12, times the rate
        assert_eq!(
            mana_regen(30, 12, true, false, 100, (0, 0, 0), 0.0, 100, 2.0),
            24
        );
        // the heroic part is a float added to the integer regen (truncated), the AA part comes after it;
        // a bard takes the item and AA regen only (bot.cpp:6772)
        assert_eq!(
            mana_regen(30, 12, false, false, 0, (1, 1, 2), 3.5, 100, 1.0),
            9
        );
        assert_eq!(
            mana_regen(30, 8, false, false, 0, (50, 1, 2), 3.5, 100, 1.0),
            4
        );
        // a melee class sitting keeps the standing value
        assert_eq!(
            mana_regen(30, 1, true, true, 100, (0, 0, 0), 0.0, 100, 1.0),
            2
        );
    }

    /// bot.cpp:1672-1700 (`Process`): after the 6 s tic a hurt bot regenerates `LevelRegen` (a level 20
    /// warrior, standing: 1), its mana and endurance regenerate, a bot with no owner does nothing.
    #[tokio::test]
    async fn the_tic_regenerates_a_bot() {
        use crate::bot::spawn::bot_from_data;
        use eq_db_repos::tables::bot_data::BotData;
        crate::timer::set_for_test(0);
        let (mut s, _) = crate::itest::server(0, crate::itest::dead_db(), vec![]);
        let row = BotData {
            bot_id: 7,
            owner_id: 42,
            name: "Warbot".into(),
            race: 1,
            class_: 1,
            level: 20,
            hp: 100,
            mana: 1,
            ..Default::default()
        };
        let id = s.add_bot(bot_from_data(&row, None));
        {
            let n = s.entity.npcs.get_mut(&id).unwrap();
            n.mob.max_hp = 100;
            n.mob.current_hp = 50;
            n.mob.max_end = 100;
            n.mob.endurance = 10;
            n.bot.as_deref_mut().unwrap().owner = Some(1);
        }
        crate::timer::set_for_test(6001);
        s.bot_process(id).await;
        let n = &s.entity.npcs[&id];
        assert_eq!(n.mob.current_hp, 51); // LevelRegen 1
        assert_eq!(n.mob.endurance, 10 + 10); // 20 * 4 / 10 + 2
        // no owner: nothing happens
        let other = s.add_bot(bot_from_data(&row, None));
        s.entity.npcs.get_mut(&other).unwrap().mob.current_hp = 5;
        s.entity.npcs.get_mut(&other).unwrap().mob.max_hp = 100;
        crate::timer::set_for_test(12002);
        s.bot_process(other).await;
        assert_eq!(s.entity.npcs[&other].mob.current_hp, 5);
    }

    /// bot.cpp:6689 (`CalcRestState`): a sitting bot gets the rest regeneration unless a detrimental buff with tics
    /// left forbids rest; bot.cpp:6761 (`CalcManaRegen`): a sitting bot below full mana drops its no-sit buffs.
    #[tokio::test]
    async fn a_detrimental_buff_stops_the_bots_rest_regen_and_sitting_drops_no_sit_buffs() {
        use crate::bot::spawn::bot_from_data;
        use crate::spell_effects::tests::{spell, zone_fixture};
        use eq_db_repos::tables::bot_data::BotData;
        let (mut s, caster, npc) = zone_fixture();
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
        let id = s.add_bot(bot_from_data(&row, None));
        {
            let n = s.entity.npcs.get_mut(&id).unwrap();
            n.mob.max_hp = 100;
            n.mob.current_hp = 50;
            n.appearance = 1;
            n.bot.as_deref_mut().unwrap().owner = Some(caster);
            n.bot.as_deref_mut().unwrap().process.rest = crate::timer::Timer::new(1);
            n.combat.hate.clear();
        }
        let mob = s.spell_mob(npc).unwrap();
        let mut dot = spell(106, 0, -1, 5, true);
        s.spells.insert_for_test(dot.clone());
        s.land_spell(npc, id, &mob, &dot).await;
        crate::timer::set_for_test(20_000);
        s.bot_tic(id);
        assert_eq!(
            s.entity.npcs[&id]
                .bot
                .as_deref()
                .unwrap()
                .process
                .rest_regen,
            [0; 3]
        );
        dot.extra.ints.allow_rest = 1;
        s.spells.insert_for_test(dot);
        crate::timer::set_for_test(40_000);
        s.bot_tic(id);
        assert!(
            s.entity.npcs[&id]
                .bot
                .as_deref()
                .unwrap()
                .process
                .rest_regen[0]
                > 0
        );
        // a no-sit buff fades while the bot sits below full mana
        let mut buff = spell(108, 0, 1, 5, false);
        buff.disallow_sit = true;
        s.spells.insert_for_test(buff.clone());
        s.land_spell(caster, id, &mob, &buff).await;
        // buffs landing work the maximum out again (a warrior has no mana): give it some after
        s.entity.npcs.get_mut(&id).unwrap().mob.max_mana = 100;
        assert!(
            s.entity.npcs[&id]
                .mob
                .buffs
                .slots
                .iter()
                .flatten()
                .any(|b| b.row.spell_id == 108)
        );
        s.bot_tic(id);
        assert!(
            !s.entity.npcs[&id]
                .mob
                .buffs
                .slots
                .iter()
                .flatten()
                .any(|b| b.row.spell_id == 108)
        );
    }

    /// bot.cpp:1740-1752: a bot that stands still repeats its position (`OP_ClientUpdate`, no deltas) every 5 s;
    /// a moving bot stops the timer.
    #[tokio::test]
    async fn a_standing_bot_pings_its_position_every_five_seconds() {
        use crate::bot::spawn::bot_from_data;
        use crate::spell_effects::tests::zone_fixture;
        use eq_db_repos::tables::bot_data::BotData;
        let (mut s, owner, _npc) = zone_fixture();
        crate::timer::set_for_test(1000);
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
        s.entity
            .npcs
            .get_mut(&id)
            .unwrap()
            .bot
            .as_deref_mut()
            .unwrap()
            .owner = Some(owner);
        let pings = |s: &mut Server| {
            let c = s.entity.clients.get_mut(&owner).unwrap();
            let n = c
                .outbox
                .iter()
                .filter(|(op, _)| *op == eq_rof2::ops::OP_ClientUpdate)
                .count();
            c.outbox.clear();
            n
        };
        s.bot_process(id).await;
        pings(&mut s);
        crate::timer::set_for_test(4000);
        s.bot_process(id).await;
        assert_eq!(pings(&mut s), 0, "not yet");
        crate::timer::set_for_test(6100);
        s.bot_process(id).await;
        assert_eq!(pings(&mut s), 1, "5 s later");
        // moving: the timer is off
        s.entity.npcs.get_mut(&id).unwrap().moving = true;
        crate::timer::set_for_test(20_000);
        s.bot_process(id).await;
        assert_eq!(pings(&mut s), 0);
    }

    /// bot.cpp:6752 (`CalcHPRegen`): the items' heroic STA / 20 (`SetHeroicStaBonuses`) and the AA hit point regen
    /// join the level regen.
    #[tokio::test]
    async fn heroic_stamina_and_aa_add_to_the_hit_point_regen() {
        use crate::bot::spawn::bot_from_data;
        use eq_db_repos::tables::bot_data::BotData;
        crate::timer::set_for_test(0);
        let (mut s, _) = crate::itest::server(0, crate::itest::dead_db(), vec![]);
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
        {
            let n = s.entity.npcs.get_mut(&id).unwrap();
            n.mob.max_hp = 100;
            n.mob.current_hp = 50;
            n.bot.as_deref_mut().unwrap().owner = Some(1);
            // CalcHeroicBonuses: heroic STA 45 / 20
            let item = eq_formulas::StatBonuses {
                heroic_hp_regen: 2,
                ..Default::default()
            };
            n.item_bonuses = Some(Box::new(item));
            let mut aa = crate::aa::ClientAa::default();
            aa.bonuses.hp_regen = 3;
            n.aa = Some(Box::new(aa));
        }
        crate::timer::set_for_test(6001);
        s.bot_process(id).await;
        assert_eq!(s.entity.npcs[&id].mob.current_hp, 50 + 1 + 2 + 3);
    }

    /// bot.cpp:1713: a bot's pet's health reaches the owner of the bot, and its group, when the percent changes, once.
    #[tokio::test]
    async fn the_pet_of_a_bot_tells_the_owner_its_health_once() {
        use crate::bot::spawn::bot_from_data;
        use crate::spell_effects::tests::zone_fixture;
        use eq_db_repos::tables::bot_data::BotData;
        let (mut s, owner, pet) = zone_fixture();
        let row = BotData {
            bot_id: 7,
            owner_id: 42,
            name: "Botty".into(),
            race: 1,
            class_: 13,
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
        {
            let p = s.entity.npcs.get_mut(&pet).unwrap();
            p.max_hp = 100;
            p.current_hp = 50;
            p.pet = Some(crate::pets::PetState::new(id, b"Botty".to_vec(), 1, 0, 0));
        }
        s.cl(owner).unwrap().outbox.clear();
        s.bot_pet_send_hp_update(id);
        let health = |s: &mut Server| {
            let c = s.cl(owner).unwrap();
            let n = c
                .outbox
                .iter()
                .filter(|(op, _)| *op == eq_rof2::ops::OP_MobHealth)
                .count();
            c.outbox.clear();
            n
        };
        assert_eq!(health(&mut s), 1);
        s.bot_pet_send_hp_update(id);
        assert_eq!(health(&mut s), 0, "the percent has not changed");
        s.entity.npcs.get_mut(&pet).unwrap().current_hp = 40;
        s.bot_pet_send_hp_update(id);
        assert_eq!(health(&mut s), 1);
    }

    /// bot.cpp:6322: new heroic buckets make the bot's item bonuses be worked out again; the same ones do not.
    #[tokio::test]
    async fn changed_heroic_buckets_make_the_item_bonuses_new() {
        use crate::bot::spawn::bot_from_data;
        use eq_db_repos::tables::bot_data::BotData;
        let (mut s, _) = crate::itest::server(0, crate::itest::dead_db(), vec![]);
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
        let b = std::collections::HashMap::from([("HSTA-HPRegen".to_string(), 1.0f32)]);
        s.entity.npcs.get_mut(&id).unwrap().item_key = 5;
        s.bot_set_heroic_buckets(id, b.clone());
        assert_eq!(s.entity.npcs[&id].item_key, 0);
        s.entity.npcs.get_mut(&id).unwrap().item_key = 5;
        s.bot_set_heroic_buckets(id, b);
        assert_eq!(s.entity.npcs[&id].item_key, 5);
    }
}
