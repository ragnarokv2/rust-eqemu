//! The solo NPC death and non-hover client death paths from zone/attack.cpp.

use eq_formulas::{
    combat::DamageHitInfo,
    exp::{ExpZone, con},
};
use eq_rof2::ops::*;

use crate::Server;
use crate::client::ZoneMode;
use crate::combat::{client_mob, damage_type, mob_health, npc_mob};
use crate::npc::Npc;
use crate::pod;
use crate::structs::emu::{ExpUpdate_Struct, NewSpawn_Struct};
use crate::timer::Timer;

/// `SpecialAbility::RangedAttackImmunity`
const RANGED_ATTACK_IMMUNITY: usize = 46;

/// A corpse in the zone: an NPC's (loot from the NPC) or a player's (`player`, player_corpse.rs).
pub struct Corpse {
    pub position: [f32; 4],
    pub spawn: NewSpawn_Struct,
    pub(crate) decay: Timer,
    /// the items, coin and loot permissions (corpse.rs)
    pub loot: crate::corpse::CorpseLoot,
    pub player: Option<crate::player_corpse::PlayerCorpseData>,
}

pub type NpcCorpse = Corpse;

impl Corpse {
    pub fn is_player(&self) -> bool {
        self.player.is_some()
    }
}

/// `Client::Death`'s `killed_by` (attack.cpp:1927-1957): a duel's opponent, else a killer that is itself a client (PVP), else the
/// default of an NPC (a pet included, though its kill costs no experience either).
pub(crate) fn killed_by_of(dueled: bool, killer_is_client: bool) -> u8 {
    if dueled {
        crate::player_corpse::killed_by::DUEL
    } else if killer_is_client {
        crate::player_corpse::killed_by::PVP
    } else {
        crate::player_corpse::killed_by::NPC
    }
}

pub(crate) fn death_packet(
    target: u16,
    source: u16,
    bind: u32,
    hit: &DamageHitInfo,
    spell: Option<u16>,
    tick: Option<bool>,
) -> Vec<u8> {
    // Mob::Death: `IsValidSpell(spell)` is false for 0 and SPELL_UNKNOWN: the skill's damage type, no spell. A buff tic's kill
    // has no spell id on the wire, and the skill's damage type unless it is a Tiger Claw or a damage discipline (`tick` = Some(plain))
    // (attack.cpp:1879-1890, 2580-2590)
    let spell = spell.filter(|&s| s != 0 && s != 0xFFFF);
    let (spell_id, attack_skill) = match (spell, tick) {
        (Some(s), None) => (u32::from(s), 0xe7),
        (Some(_), Some(false)) => (u32::MAX, 0xe7),
        _ => (u32::MAX, u32::from(damage_type(hit.skill))),
    };
    [
        u32::from(target),
        u32::from(source),
        u32::from(target),
        bind,
        spell_id,
        attack_skill,
        hit.damage_done as u32,
        0,
    ]
    .into_iter()
    .flat_map(u32::to_le_bytes)
    .collect()
}

/// Corpse::CalcCorpseName for an NPC: RemoveNumbers(name) + "`s_corpse" + id, 63 characters (the client
/// names the corpse the same way, so the rename only lands with the id)
pub(crate) fn corpse_name(n: &Npc, apostrophe: u8) -> Vec<u8> {
    let mut tail = vec![apostrophe];
    tail.extend_from_slice(format!("s_corpse{}", n.id).as_bytes());
    let mut name = crate::npc::remove_numbers(&n.name);
    name.truncate(63 - tail.len());
    name.append(&mut tail);
    name
}

/// Mob::SendRename's MobRename_Struct for the corpse rename at death
fn rename_packet(n: &Npc) -> Vec<u8> {
    let old = corpse_name(n, b'\'');
    let new = corpse_name(n, b'`');
    let mut data = vec![0; 200];
    data[..old.len()].copy_from_slice(&old);
    data[64..64 + old.len()].copy_from_slice(&old);
    data[128..128 + new.len()].copy_from_slice(&new);
    data[196] = 1;
    data
}

impl crate::client::Client {
    /// `Client::GetDelayDeath` (client.h:679): 11 and the Delay Death bonuses of the buffs, AAs and worn effects (`worn`).
    pub(crate) fn delay_death(&self, worn: i64) -> i64 {
        11 + i64::from(self.buffs.stats.delay_death) + i64::from(self.aa.bonuses.delay_death) + worn
    }
}

impl Server {
    /// The members in the zone of the raid of client `id`, or of its group: the party whose damage
    /// counts as one for the kill (`GetRaidByClient` before `GetGroupByMob`).
    fn kill_credit_party(&self, id: u16) -> Option<Vec<u16>> {
        // a client or a bot (`HateList::GetDamageTopOnHateList`: `GetRaidByBot`, `GetGroupByMob`)
        let name = match self.entity.clients.get(&id) {
            Some(c) => eq_db_repos::latin1_decode(&c.name),
            None => {
                let n = self.entity.npcs.get(&id).filter(|n| n.bot.is_some())?;
                eq_db_repos::latin1_decode(&n.name)
            }
        };
        // a member is a client or a bot of the zone
        let in_zone = |n: &str| {
            self.entity.by_name(n.as_bytes()).or_else(|| {
                self.entity
                    .npcs
                    .values()
                    .find(|b| b.bot.is_some() && b.name.eq_ignore_ascii_case(n.as_bytes()))
                    .map(|b| b.id)
            })
        };
        if let Some(r) = self.raids.by_member(&name) {
            return Some(r.members.iter().filter_map(|m| in_zone(&m.name)).collect());
        }
        self.groups
            .get_group_by_client_name(&name)
            .map(|g| g.members.iter().filter_map(|m| in_zone(&m.name)).collect())
    }

    /// `HateList::GetDamageTopOnHateList` with `Raid::GetTotalRaidDamage` and
    /// `Group::GetTotalGroupDamage`: who the kill belongs to. A raid's or a group's members on the list
    /// count with their summed damage, anybody else (a pet too) with their own; of equals the later
    /// entry wins.
    pub(crate) fn hate_damage_top(&self, hate: &crate::hate_list::HateList) -> Option<u16> {
        let damage: std::collections::HashMap<u16, u64> = hate
            .entries()
            .map(|(id, d, _)| (id, d.max(0) as u64))
            .collect();
        let (mut best, mut top) = (None, 0u64);
        for (id, _, _) in hate.entries() {
            let total = match self.kill_credit_party(id) {
                Some(party) => party.iter().filter_map(|m| damage.get(m)).sum(),
                None => damage[&id],
            };
            if total >= top {
                (best, top) = (Some(id), total);
            }
        }
        best
    }

    /// `Mob::GetOwner()` of an entity id: a pet's owner, a swarm pet's owner (from its swarm info), a bot's, a merc's
    /// owner client, the charmer of a charmed client; None when that mob is gone.
    pub(crate) fn mob_owner_of(&self, id: u16) -> Option<u16> {
        let owner = if let Some(c) = self.entity.clients.get(&id) {
            c.charmed_by
        } else {
            let n = self.entity.npcs.get(&id)?;
            n.pet
                .as_ref()
                .map(|p| p.owner)
                .or_else(|| n.bot.as_deref().and_then(|b| b.owner))
                .or_else(|| n.merc.as_deref().map(|m| m.owner))
                .or_else(|| n.swarm.as_ref().map(|s| s.owner))
        };
        owner.filter(|&o| self.mob_exists(o))
    }

    /// `Mob::HasOwner()`: its owner id names a mob that is here. A swarm pet has none (the owner is in its swarm info).
    pub(crate) fn mob_has_owner(&self, id: u16) -> bool {
        if let Some(c) = self.entity.clients.get(&id) {
            return c.charmed_by.is_some_and(|o| self.mob_exists(o));
        }
        self.entity.npcs.get(&id).is_some_and(|n| {
            !n.is_swarm_pet()
                && (n.pet.is_some()
                    || n.bot.as_deref().is_some_and(|b| b.owner.is_some())
                    || n.merc.is_some())
        }) && self.mob_owner_of(id).is_some()
    }

    /// `Mob::GetUltimateOwner()`: the owner's owner's ... up to the first mob with no owner, however many pets deep; the
    /// mob itself without one.
    pub(crate) fn cpp_ultimate_owner(&self, id: u16) -> u16 {
        let Some(mut m) = self.mob_owner_of(id) else {
            return id;
        };
        for _ in 0..32 {
            if !self.mob_has_owner(m) {
                return m;
            }
            match self.mob_owner_of(m) {
                Some(o) => m = o,
                None => return id,
            }
        }
        m
    }

    pub(crate) fn mob_exists(&self, id: u16) -> bool {
        self.entity.clients.contains_key(&id) || self.entity.npcs.contains_key(&id)
    }

    pub(crate) async fn apply_melee_damage(
        &mut self,
        source: u16,
        target: u16,
        hit: &DamageHitInfo,
    ) {
        Box::pin(self.apply_damage(source, target, hit, None, false)).await;
    }

    /// `Mob::Damage(this, amount, 0, SkillEvocation, false)` (spell_effects.cpp:4190, :9747): spell 0 is no spell to
    /// `Damage`, so the hit counters and the melee runes apply
    pub(crate) async fn self_damage(&mut self, id: u16, amount: i64) {
        const EVOCATION: usize = 24;
        let hit = DamageHitInfo {
            damage_done: amount,
            skill: EVOCATION,
            ..Default::default()
        };
        // `avoidable` false, buff slot -1
        let outer = self.damage_opts.replace((false, -1));
        self.apply_melee_damage(id, id, &hit).await;
        self.damage_opts = outer;
    }

    pub(crate) async fn apply_spell_damage(
        &mut self,
        source: u16,
        target: u16,
        amount: i64,
        spell: u16,
        tick: bool,
    ) {
        Box::pin(self.apply_damage(
            source,
            target,
            &DamageHitInfo {
                damage_done: amount,
                ..Default::default()
            },
            Some((spell, tick)),
            tick,
        ))
        .await;
    }

    /// Damage from a damage shield: a direct spell hit that sends no packet (the shield sends its own).
    pub(crate) async fn apply_shield_damage(
        &mut self,
        source: u16,
        target: u16,
        amount: i64,
        spell: u16,
    ) {
        // DamageShield goes through `Damage` with the Abjuration skill (attack.cpp:3374, :3403): the damage credit and no hate
        self.damage_credit(source, target, amount, spell, false, true);
        Box::pin(self.apply_damage(
            source,
            target,
            &DamageHitInfo {
                damage_done: amount,
                ..Default::default()
            },
            Some((spell, true)),
            false,
        ))
        .await;
    }

    /// Mob::CommonDamage: a lifetap spell's damage heals its caster (and the caster's emote "beams a smile"
    /// goes to everyone near the target); `Spells:CompoundLifetapHeals` puts the heal through
    /// `GetActSpellHealing` first.
    async fn lifetap_heal(&mut self, source: u16, target: u16, spell: u16, damage: i64) {
        let Some(sp) = self.spells.get(spell).cloned() else {
            return;
        };
        if source == 0
            || self.entity.mob_ref(source).is_none()
            || !self.rules.f().is_lifetap_spell(spell, &sp.formula)
        {
            return;
        }
        let mut healed = damage;
        if self.rules.b("Spells:CompoundLifetapHeals") {
            healed = self.act_spell_healing(source, &sp, healed, 0);
        }
        // HealDamage(healed) without a healer: the plain heal lines
        Box::pin(self.spell_hit_points(0, source, healed, 0, false)).await;
        let range = self.rules.i("Range:SpellMessages") as f32;
        let attacker = String::from_utf8_lossy(&self.clean_name(source)).into_owned();
        let victim = String::from_utf8_lossy(&self.clean_name(target)).into_owned();
        self.filtered_message_close(
            target,
            false,
            range,
            263, // Chat::Emote
            crate::filtered_msgs::F_SOCIALS,
            &format!("{attacker} beams a smile at {victim}"),
        );
    }

    /// The /shield part of Mob::Damage, out of `apply_damage` so its frame stays small: the
    /// shielder takes its share now, and what is left of the hit is returned.
    async fn shield_split(
        &mut self,
        source: u16,
        target: u16,
        hit: &DamageHitInfo,
        is_spell: bool,
    ) -> Option<DamageHitInfo> {
        // C++ splits in `CommonOutgoingHitSuccess` (attack.cpp:6473), which a hit on oneself never runs
        if is_spell || source == target {
            return None;
        }
        let (shielder, taken, rest) = self.shield_plan(target, hit)?;
        Box::pin(self.apply_melee_damage(source, shielder, &taken)).await;
        Some(rest)
    }

    pub(crate) async fn apply_damage(
        &mut self,
        source: u16,
        target: u16,
        hit: &DamageHitInfo,
        spell: Option<(u16, bool)>,
        dot: bool,
    ) {
        let Some(to) = self.combat_body(target) else {
            return;
        };
        // `Client::Damage` returns for a dead player before anything (attack.cpp:1779)
        if self
            .entity
            .clients
            .get(&target)
            .is_some_and(|c| c.combat.dead)
        {
            return;
        }
        // Mob::CommonDamage's AddToHateList(attacker): a client's list counts while the zone runs it (charmed,
        // link dead)
        if source != target
            && self.entity.mob_ref(source).is_some()
            && let Some(c) = self.entity.clients.get_mut(&target)
            && c.fear_run.is_some()
            && (c.ld_ai || c.charmed_by.is_some())
        {
            c.combat.hate.add(source, 0, hit.damage_done);
        }
        // Client::Damage: a player's hit on another player is cut to 67% (80% for archery and
        // throwing)
        let pvp_hit;
        let hit = match self.pvp_damage(source, target, hit) {
            Some(d) => {
                pvp_hit = DamageHitInfo {
                    damage_done: d,
                    ..hit.clone()
                };
                &pvp_hit
            }
            None => hit,
        };
        // LuaMod::CommonDamage: a Lua mod may set the damage (ignore_default + return_value)
        let mod_hit;
        let hit = {
            use eq_quest_lua::ModVal::{Bool, Num};
            let opts = self.damage_opts;
            let e = |s: &Server| {
                vec![
                    ("self", s.mod_mob(target)),
                    ("attacker", s.mod_mob(source)),
                    ("value", Num(hit.damage_done as f64)),
                    ("spell_id", Num(f64::from(spell.map_or(0, |s| s.0)))),
                    ("skill_used", Num(hit.skill as f64)),
                    ("avoidable", Bool(opts.map_or(spell.is_none(), |o| o.0))),
                    ("buff_slot", Num(opts.map_or(-1.0, |o| f64::from(o.1)))),
                    ("buff_tic", Bool(dot)),
                    ("special", Num(0.0)),
                ]
            };
            match self.mod_hook("CommonDamage", &[target, source], e) {
                Some(o) if o.ignore_default => {
                    mod_hit = DamageHitInfo {
                        damage_done: o.num().unwrap_or(0.0) as i64,
                        ..hit.clone()
                    };
                    &mod_hit
                }
                _ => hit,
            }
        };
        // NPC::Damage: EVENT_ATTACK when 12 seconds passed without a hit (the timer restarts with every one)
        if let Some(n) = self.entity.npcs.get_mut(&target) {
            let first = n.attacked_timer.check();
            n.attacked_timer.start(12000);
            if first
                && self
                    .quests
                    .as_ref()
                    .is_some_and(|q| q.event_mentioned("event_attack"))
            {
                let init = self.mob_entref(source);
                self.quest_event_npc(crate::quest::Event::Attack, target, init, "", 0, &[]);
            }
        }
        // Bot::Damage: the bots of a damaged bot's group take the attacker on their hate lists
        if source != target
            && self
                .entity
                .npcs
                .get(&target)
                .is_some_and(|n| n.bot.is_some())
        {
            self.bot_group_aggro(target, source);
        }
        // Mob::CommonDamage: an invulnerable mob takes the hit as an invulnerable one (`invulnerable_hit`)
        let invul_hit = self.invulnerable_hit(target, hit, spell);
        let hit = invul_hit.as_ref().unwrap_or(hit);
        // `SpecialAbility::RangedAttackImmunity` (Mob::CommonDamage): an arrow or a thrown weapon does nothing
        // to the mob, the hit goes on as an invulnerable one
        let ranged_immune;
        let hit = if matches!(hit.skill, 7 | 51)
            && self
                .entity
                .npcs
                .get(&target)
                .is_some_and(|n| n.ai.special[RANGED_ATTACK_IMMUNITY] != 0)
        {
            ranged_immune = DamageHitInfo {
                damage_done: eq_formulas::combat::DMG_INVULNERABLE,
                ..hit.clone()
            };
            &ranged_immune
        } else {
            hit
        };
        // NPC::Damage on an LDoN chest: a hit on a locked one goes on as an invulnerable one (attack.cpp:2449-2467), a
        // trapped one goes off
        let locked;
        let hit = if self.entity.npcs.contains_key(&target)
            && self.ldon_chest_is_hit(target, source).await
        {
            locked = DamageHitInfo {
                damage_done: eq_formulas::combat::DMG_INVULNERABLE,
                ..hit.clone()
            };
            &locked
        } else {
            hit
        };
        // a /shield takes its share of a hit on the shielded mob
        let shielded = Box::pin(self.shield_split(source, target, hit, spell.is_some())).await;
        let hit = shielded.as_ref().unwrap_or(hit);
        // Mob::Damage: physical damage (not archery or throwing) sets off the damage shield first,
        // whether the hit kills or not
        const ARCHERY: usize = 7;
        const THROWING: usize = 51;
        if spell.is_none()
            && hit.damage_done > 0
            && source != target
            && hit.skill != ARCHERY
            && hit.skill != THROWING
        {
            Box::pin(self.damage_shield(
                target,
                source,
                false,
                hit.hand == eq_formulas::combat::SLOT_SECONDARY,
            ))
            .await;
        }
        // `Mob::CommonDamage` (attack.cpp:4062-4066): an attempt of every hit that is no spell, hit or miss
        if spell.is_none() {
            self.check_numhits_type(target, crate::spell_mods::NUMHIT_INCOMING_HIT_ATTEMPTS);
            self.check_numhits_type(source, crate::spell_mods::NUMHIT_OUTGOING_HIT_ATTEMPTS);
        }
        // shielding and runes take their share first (ReduceDamage, AffectMagicalDamage)
        let kind = match spell {
            None => crate::spell_mods::DamageKind::Melee,
            Some(_) if dot => crate::spell_mods::DamageKind::Dot,
            Some(_) => crate::spell_mods::DamageKind::Spell,
        };
        // the OP_Death of a kill under this call: a buff tic names no spell (plain: the skill's damage type, but for a Tiger Claw
        // and a damage discipline)
        let death_tick = dot.then(|| {
            let discipline_damage = spell.is_some_and(|(id, _)| {
                self.spells.get(id).is_some_and(|sp| {
                    self.rules.f().is_damage_spell(id, &sp.formula)
                        && self.rules.f().is_discipline(id, &sp.formula)
                })
            });
            hit.skill != 52 && !discipline_damage
        });
        // Mob::CommonDamage's `if (damage > 0)` is on the damage before the runes take their share: a hit that a rune eats whole
        // still heals a lifetap, wakes a mez, breaks invisibility, stuns on a bash and sends the pets in (attack.cpp:4086-4497)
        let dealt = hit.damage_done;
        let mut absorbed = self.reduce_damage(target, hit.damage_done, kind);
        // AffectMagicalDamage's result, before ReduceAllDamage: what the Spellshield lines compare (attack.cpp:4175-4195)
        let magical = absorbed;
        if kind == crate::spell_mods::DamageKind::Melee {
            // ReduceAllDamage, TryTriggerThreshHold, then the counted incoming hits
            absorbed = self.reduce_all_damage(target, absorbed);
            Box::pin(self.try_trigger_threshold(
                target,
                absorbed,
                crate::spell_triggers::SE_TRIGGER_MELEE_THRESHOLD,
                source,
            ))
            .await;
            // inside `if (damage > 0)` (attack.cpp:4086, :4173): a miss or an avoided swing is no success
            if dealt > 0 {
                self.check_numhits_type(target, crate::spell_mods::NUMHIT_INCOMING_HIT_SUCCESS);
            }
        } else {
            // a spell's damage goes through ReduceAllDamage and the spell threshold too
            absorbed = self.reduce_all_damage(target, absorbed);
            Box::pin(self.try_trigger_threshold(
                target,
                absorbed,
                crate::spell_triggers::SE_TRIGGER_SPELL_THRESHOLD,
                source,
            ))
            .await;
        }
        if spell.is_some() && magical != dealt && dealt > 0 {
            // (only a mana or endurance absorb of ReduceAllDamage is no Spellshield line; the attacker may hide them: damage shields)
            if let Some(c) = self.entity.clients.get_mut(&source)
                && c.filters[crate::filtered_msgs::F_DAMAGE_SHIELDS] != crate::live_opcodes::HIDE
            {
                c.message(
                    crate::inventory::chat_color::YELLOW,
                    &format!(
                        "The Spellshield absorbed {} of {} points of damage",
                        dealt - magical.max(0),
                        dealt
                    ),
                );
            }
            // a spell the magical skin took whole: the target client hears whose it was
            if magical == 0
                && source != 0
                && self.entity.mob_ref(source).is_some()
                && self.entity.clients.contains_key(&target)
            {
                let name = String::from_utf8_lossy(&self.clean_name(source)).into_owned();
                if let Some(c) = self.entity.clients.get_mut(&target) {
                    c.message(
                        263,
                        &format!(
                            "{name} tries to cast on YOU, but YOUR magical skin absorbs the spell."
                        ),
                    );
                }
            }
        }
        let mut reduced;
        let hit = if absorbed != hit.damage_done {
            reduced = hit.clone();
            reduced.damage_done = absorbed;
            &reduced
        } else {
            hit
        };
        // AddToHateList ran `AI_Event_Engaged` before this damage and its events: a blow that kills before the next AI
        // pass is in the fight's record. Only for the NPCs that pass runs, which is what ends the fight again
        if self.entity.npcs.get(&target).is_some_and(|n| {
            n.spawned
                && !n.p_depop
                && n.pet.is_none()
                && n.bot.is_none()
                && n.merc.is_none()
                && !n.combat.hate.is_empty()
        }) {
            self.npc_combat_event(target, Some(source));
        }
        // EVENT_DAMAGE_GIVEN / EVENT_DAMAGE_TAKEN: the final damage, a script may replace it
        let scripted;
        let hit = if dealt > 0
            && let Some(d) =
                self.quest_damage_events(source, target, hit.damage_done, spell, hit.skill)
        {
            scripted = DamageHitInfo {
                damage_done: d,
                ..hit.clone()
            };
            &scripted
        } else {
            hit
        };
        if dealt > 0
            && let Some((spell_id, _)) = spell
        {
            self.lifetap_heal(source, target, spell_id, dealt).await;
        }
        let from = match self.combat_body(source) {
            Some(from) => from,
            None if spell.is_some() => to,
            None => return,
        };
        let source = if self.combat_body(source).is_some() {
            source
        } else {
            0
        };
        // Client::Damage: a hit that lands on a client can raise Defense
        if hit.damage_done > 0 && spell.is_none() && self.entity.clients.contains_key(&target) {
            self.check_increase_skill(target, eq_formulas::mob::skill::DEFENSE, Some(source), -15);
        }
        let death_spell = spell.map(|(spell, _)| spell);
        let mut targeter_health = None;
        let mut npc_hit = false;
        let mut npc_health: Option<Vec<u8>> = None;
        // SE_DelayDeath (328) of the worn effects (`itembonuses.DelayDeath`)
        let worn_delay: i64 = self
            .item_effects(target, 328)
            .iter()
            .map(|e| i64::from(e.0))
            .sum();
        if let Some(n) = self.entity.npcs.get_mut(&target) {
            let previous = mob_health(target, n.current_hp, n.max_hp);
            // shortcut: a melee hit a rune took whole is DMG_RUNE (-6) here and C++ subtracts it (`SetHP(GetHP() - damage)`, attack.cpp:4265),
            // which gives the mob 6 hit points; this clamps the negative damage at 0. Upgrade with the rune's own quirk
            let new_hp = n.current_hp.saturating_sub(hit.damage_done.max(0));
            // Mob::Damage: a melee hit on a casting mob counts against its concentration (attacked_count)
            if dealt > 0 && spell.is_none() {
                n.mob.casting.hit();
            }
            // a hit that its own death spell deals to the dying NPC does not start its death again (it dies once: one EVENT_DEATH,
            // one corpse), nor reach its combat record. shortcut: C++ casts the death spell with `SpellFinished(spell, this)`, where a
            // caster-centred area spell skips the caster, and a spell that hit its caster there would recurse; `spell_kill` lands
            // it with `spell_on_target`
            if dealt > 0 && new_hp <= 0 && n.combat.dying {
                return;
            }
            n.set_hp_recorded(new_hp);
            // `SetHP`, `HasDied` and `Death` are inside `if (damage > 0)` (attack.cpp:4086, 4265-4290), the damage before the runes: a
            // miss on an NPC an EVENT_DEATH kept at 0 does not kill it (or run the event) again
            if dealt > 0 && n.current_hp <= 0 {
                // shortcut: Bot::Damage still runs SetAppearance(eaDead) and SendHPUpdate() on the dead bot (bot.cpp:5019-5025);
                // `npc_death` removes the bot, so its id no longer resolves here. Upgrade when the update must reach the owner
                n.combat.dying = true;
                // `Mob::TrySpellOnDeath` is `CommonDamage`'s, before `Death` is called (attack.cpp:4274): not a kill by `#kill`, a quest's
                // `Kill()` or an LDoN chest, which call `Death` themselves. It runs again for an NPC that a script kept at 0 hit points
                // and that was hit again, and never saves the mob.
                Box::pin(self.try_spell_on_death(target)).await;
                if let Some(n) = self.entity.npcs.get_mut(&target) {
                    n.combat.dying = false;
                    // `if (died) SetHP(-500)` (attack.cpp:4276-4283), `died` being `!GetDepop()`: EVENT_DEATH sees -500, and a script that
                    // keeps the NPC has it raised to 0 again; `Mob::SetHP` records it in the combat record (spells.cpp:7481-7493), and a
                    // bot is not in it (`Bot::IsNPC()` is false, bot.h:326)
                    if !n.p_depop && n.bot.is_none() {
                        n.set_hp_recorded(-500);
                    }
                }
                Box::pin(self.npc_death(target, source, hit, death_spell, death_tick)).await;
                return;
            }
            let packet = mob_health(target, n.current_hp, n.max_hp);
            if packet != previous {
                npc_health = Some(packet);
                n.last_hp_percent = crate::npc::int_hp_ratio(n.current_hp, n.max_hp);
            }
            npc_hit = true;
        } else if let Some(c) = self.entity.clients.get_mut(&target) {
            if c.combat.dead || (c.gminvul && hit.damage_done > 0) {
                return;
            }
            if dealt > 0 && spell.is_none() {
                c.casting.hit();
            }
            let previous = c.combat_hp();
            // shortcut: the same clamp of a rune's DMG_RUNE as the NPC's above
            let mut current = previous.saturating_sub(hit.damage_done.max(0));
            // a hit that its own death spell deals to the dying player does not start its death again (see the NPC's)
            if hit.damage_done > 0 && c.combat.dying && current <= -c.delay_death(worn_delay) {
                return;
            }
            c.set_combat_hp(current);
            let delay = c.delay_death(worn_delay);
            let max_hp = c.max_hp;
            if current <= -delay && hit.damage_done > 0 {
                // Mob::TryDivineSave
                if Box::pin(self.try_divine_save(target)).await {
                    current = 1;
                } else {
                    // Mob::TrySpellOnDeath, then the killing NPC's TrySpellOnKill
                    if let Some(c) = self.entity.clients.get_mut(&target) {
                        c.combat.dying = true;
                    }
                    Box::pin(self.try_spell_on_death(target)).await;
                    if let Some(c) = self.entity.clients.get_mut(&target) {
                        c.combat.dying = false;
                        // `if (died) SetHP(-500)`, `died` being `CheckIfAlreadyDead()` (attack.cpp:4276-4283)
                        if !c.combat.dead {
                            c.set_combat_hp(-500);
                        }
                    }
                    // (read again: the spell on death ran in between)
                    // `killer->IsNPC()`: a bot is none (attack.cpp:1920)
                    if self
                        .entity
                        .npcs
                        .get(&source)
                        .is_some_and(|n| n.bot.is_none())
                        && let Some(level) = self.entity.clients.get(&target).map(|c| c.level)
                    {
                        Box::pin(self.try_spell_on_kill(source, level, death_spell)).await;
                    }
                    let target = Box::pin(self.client_melee_death(
                        target,
                        source,
                        hit,
                        death_spell,
                        death_tick,
                    ))
                    .await;
                    if self
                        .entity
                        .npcs
                        .get(&source)
                        .is_some_and(|n| n.bot.is_none())
                    {
                        // EVENT_SLAY: an NPC killed a player
                        self.quest_event_npc(
                            crate::quest::Event::Slay,
                            source,
                            Some(crate::quest::EntRef::client(u32::from(target))),
                            "",
                            0,
                            &[],
                        );
                        // upstream raises EVENT_SLAY alone (attack.cpp:1918). Scripts that keep the own names hear a
                        // player's death as `event_npc_slay` too.
                        if self.hooks.lua_own_event_names() {
                            self.quest_event_npc(
                                crate::quest::Event::NpcSlay,
                                source,
                                Some(crate::quest::EntRef::client(u32::from(target))),
                                "",
                                0,
                                &[],
                            );
                        }
                    }
                    return;
                }
            } else if max_hp > 0
                && (current as f64) * 100.0 / (max_hp as f64) < 16.0
                && (previous as f64) * 100.0 / (max_hp as f64) >= 16.0
            {
                // Mob::TryDeathSave: the hit took it under 16% of its hit points
                self.try_death_save(target);
                current = self
                    .entity
                    .clients
                    .get(&target)
                    .map_or(current, |c| c.combat_hp());
            }
            let Some(c) = self.entity.clients.get_mut(&target) else {
                return;
            };
            // Mob::CommonDamage: "let regen handle buff tics unless this tic killed us" (attack.cpp:4489): a buff tic's
            // damage sends no HP update now; hpupdate_timer (2 s) does, as the own OP_HPUpdate has the HP changed
            if current != previous && !dot {
                // Mob::SendHPUpdate: our own OP_HPUpdate, and OP_MobHealth for whoever targets us
                targeter_health = c.send_hp_update(false);
            }
        }
        let is_bot = self
            .entity
            .npcs
            .get(&target)
            .is_some_and(|n| n.bot.is_some());
        if is_bot && dealt > 0 {
            // a bot is no NPC to `Mob::CommonDamage`: a hit of its own sends SendHPUpdate(true) (the percent changed or not,
            // attack.cpp:4489), a buff tic's damage none; then `Bot::Damage` calls SendHPUpdate() whatever came before
            // (bot.cpp:5018-5025), which sends when the percent changed
            if dot {
                self.bot_send_hp_update(target);
            } else {
                self.npc_hp_update(target, true);
            }
        } else if !is_bot && npc_health.is_some() {
            // Mob::CommonDamage: an NPC whose percent changed calls SendHPUpdate(true), a buff tic's damage too: whoever
            // targets it or holds it in an extended target slot, the group health AA, and for a pet its owner's packet
            // and the owner's group and raid
            self.npc_hp_update(target, true);
        }
        if npc_hit {
            // Mob::SendHPUpdate's EVENT_HP
            self.npc_hp_events(target);
        }
        if dealt > 0 && self.entity.clients.contains_key(&target) {
            // Mob::Damage: a pet joins the fight when its owner is attacked
            self.pet_defend_owner(target, source);
        }
        // `AddTempPetsToHateListOnOwnerDamage` (entity.cpp:4364) excludes no owner: an idle swarm pet of one who
        // hurts itself refuses the hate, but still takes it as its target
        if dealt > 0 {
            self.swarm_defend_owner(target, source);
        }
        if let Some(health) = targeter_health {
            self.send_health_to_targeters(target, Some(health));
        }
        if dealt > 0 {
            self.damage_breaks_invis_and_sneak(source, target, spell.is_none());
        }
        // Mob::Damage: the buffs that wait for a requirement (SE 442 / 443) are tried after a hit
        if dealt > 0 {
            Box::pin(self.try_trigger_on_cast_requirement(target)).await;
        }
        if dealt > 0 {
            self.damage_wakes_mez(source, target, to.pos);
        }
        // Mob::CommonDamage: a bash (or a warrior's kick) that did damage may stun
        if dealt > 0 && spell.is_none() && matches!(hit.skill, 10 | 30) {
            self.common_damage_bash_stun(source, target, hit.skill);
        }
        if let Some((spell, tick)) = spell {
            if !tick {
                let packet = eq_rof2::structs::emu::CombatDamage_Struct {
                    target,
                    source,
                    r#type: 0xe7,
                    spellid: spell,
                    damage: hit.damage_done as u32,
                    force: 0.0,
                    hit_heading: from.pos[3],
                    hit_pitch: 0.0,
                    special: 0,
                };
                self.send_damage_packet(
                    Some(source),
                    target,
                    eq_rof2::pod::bytes(&packet),
                    hit.damage_done,
                    Some(spell),
                    hit.skill,
                );
            }
            if dot {
                self.dot_damage_messages(source, target, hit.damage_done, spell);
            }
        } else {
            self.send_melee_damage(source, target, hit, from);
        }
    }

    /// `Client::Death` / `NPC::Death`: the killing blow of a client's or a bot's spell says "%1 hit %2 for %3 points of non-melee
    /// damage." to everybody near the victim (Range:DamageMessages, no filter; attack.cpp:1841-1853, 2517-2530), as the damage
    /// packet of a spell that kills is never sent.
    fn killing_spell_message(&mut self, killer: u16, victim: u16, damage: i64, spell: Option<u16>) {
        const NON_MELEE: u32 = 283;
        let killer_ok = self.entity.clients.contains_key(&killer)
            || self
                .entity
                .npcs
                .get(&killer)
                .is_some_and(|n| n.bot.is_some());
        if !killer_ok || spell.is_none() || damage <= 0 {
            return;
        }
        let Some(from) = self.combat_body(victim) else {
            return;
        };
        let (kn, vn) = (self.clean_name(killer), self.clean_name(victim));
        let range = self.rules.i("Range:DamageMessages") as f32;
        let dmg = damage.to_string();
        self.message_close_string(
            from,
            range,
            NON_MELEE,
            crate::filtered_msgs::HIT_NON_MELEE,
            &[&kn, &vn, dmg.as_bytes()],
        );
    }

    /// `NPC::Death`: `BuffFadeAll` (attack.cpp:2561) ends a charm before anything asks whether the NPC is charmed or owned.
    /// Some: the former owner, and the killer, who is the top damager from before the charm's hate wipe.
    /// shortcut: the other buffs are not faded here, upgrade when one of them matters after its death
    pub(crate) fn end_charm_of_dying_npc(
        &mut self,
        id: u16,
        source: u16,
        hit: &DamageHitInfo,
    ) -> Option<(u16, Option<u16>)> {
        let n = self.entity.npcs.get(&id)?;
        let owner = n
            .pet
            .as_ref()
            .filter(|p| p.pet_type == crate::pets::pet_type::CHARMED)?
            .owner;
        let leader = self.hate_damage_top(&n.combat.hate);
        let slots: Vec<usize> = n
            .mob
            .buffs
            .slots
            .iter()
            .enumerate()
            .filter(|(_, b)| {
                b.as_ref()
                    .and_then(|b| self.spells.get(b.row.spell_id))
                    .is_some_and(|s| Self::is_charm_spell(s))
            })
            .map(|(slot, _)| slot)
            .collect();
        if slots.is_empty() {
            return None;
        }
        // `RemoveFromTargets` (attack.cpp:2551) comes before the fade: the dying NPC is off every list, so the charm's
        // `ReplaceWithTarget` puts its charmer on none of them
        let others: Vec<u16> = self.entity.npcs.keys().copied().collect();
        for other in others.into_iter().filter(|&o| o != id) {
            self.npc_remove_from_hate_list(other, id);
        }
        for slot in slots {
            self.fade_spell_buff(id, slot);
        }
        // the blow that killed is on the list after the wipe (AddEntToHateList: not a dead client), so its faction hits
        // reach the striker
        let dead = |c: &crate::client::Client| c.combat.dead;
        if source != 0
            && !self.entity.clients.get(&source).is_some_and(dead)
            && let Some(n) = self.entity.npcs.get_mut(&id)
        {
            n.combat.hate.add(source, hit.damage_done, 0);
        }
        Some((owner, leader))
    }

    pub(crate) async fn npc_death(
        &mut self,
        target: u16,
        source: u16,
        hit: &DamageHitInfo,
        spell: Option<u16>,
        tick: Option<bool>,
    ) {
        if !self.entity.npcs.contains_key(&target) {
            return;
        }
        let level = self.entity.npcs[&target].level;
        // `owner_or_self`, taken once: `GetOwnerOrSelf()`, the pet itself for a swarm pet, which has no owner id
        // (attack.cpp:2480)
        let slayer = self.owner_or_self(source);
        // NPC::Death starts with EVENT_DEATH (attack.cpp:2492-2504): a script returning non-zero keeps the NPC alive (a negative hit point
        // count is raised to 0, `if (GetHP() < 0) SetHP(0)`), and the rest of the death (the kill spells too) does not run
        if self.quest_npc_death(target, Some(source), hit, spell) != 0 {
            if let Some(n) = self
                .entity
                .npcs
                .get_mut(&target)
                .filter(|n| n.current_hp < 0)
            {
                n.current_hp = 0;
            }
            return;
        }
        // then an NPC resumed from a saved zone state cannot be killed until its protection (10 s) is over; it is left at 0 hp
        if let Some(n) = self
            .entity
            .npcs
            .get_mut(&target)
            .filter(|n| n.resumed_from_suspend)
        {
            n.current_hp = 0;
            return;
        }
        // a pet dies as any NPC does (NPC::Death runs for it: its events, the slay events, no corpse for `HasOwner()`, and
        // experience by `kill_pays_exp`)
        // NPC::Death says the killing spell's damage once EVENT_DEATH has let it die (attack.cpp:2492-2498, 2517)
        self.killing_spell_message(source, target, hit.damage_done, spell);
        // HateList::AddEntToHateList (hate_list.cpp:250) counted the killer in as soon as it hit (`IncrementAggroCount`,
        // client.cpp:5408: OP_RestState 1); the zone brings the counts in line once a cycle, which a one hit kill never
        // reaches, so the combat indicator did not come up before the death
        self.sync_aggro();
        // `entity_list.RemoveFromTargets(this, p_depop)` (attack.cpp:2551): the clients that had it targeted lose it and are told
        // (EVENT_TARGET_CHANGE), before the slay events
        self.clients_lose_target(target);
        // EVENT_NPC_SLAY on the NPC that killed it (a pet's owner)
        // `owner_or_self->IsNPC()`: a bot is none (attack.cpp:2480)
        let slayer_npc = |s: &Self| s.entity.npcs.get(&slayer).is_some_and(|n| n.bot.is_none());
        if slayer_npc(self) && slayer != target {
            self.quest_event_npc(
                crate::quest::Event::NpcSlay,
                slayer,
                Some(crate::quest::EntRef::npc(u32::from(target))),
                "",
                0,
                &[],
            );
        }
        // Bot::Death: what comes after NPC::Death (its save and depop need the bot, which the rest of this flow takes)
        if self
            .entity
            .npcs
            .get(&target)
            .is_some_and(|n| n.bot.is_some())
        {
            // (`Bot::Death` runs `NPC::Death` first, the kill spells with it, then the bot's own events: bot.cpp:4946-4980)
            Box::pin(self.npc_death_kill_spells(source, level, spell)).await;
            Box::pin(self.bot_death(target, source, hit, spell)).await;
        }
        // Merc::Death: a merc makes no corpse; it is saved and suspended, or goes
        if self
            .entity
            .npcs
            .get(&target)
            .is_some_and(|n| n.merc.is_some())
        {
            Box::pin(self.npc_death_kill_spells(source, level, spell)).await;
            Box::pin(self.merc_death(target)).await;
            return;
        }
        let charm = self.end_charm_of_dying_npc(target, source, hit);
        let speaker = self.emote_mob(target);
        let Some(mut n) = self.take_npc(target) else {
            return;
        };
        // the owner of a pet that goes: its sit button is off (`Mob::Damage` of a client's pet, attack.cpp:4114; the
        // `SetPet(0)` of NPC::Death, attack.cpp:2540, is the dying NPC's own pet)
        let pet_owner = n
            .pet
            .as_ref()
            .map(|p| p.owner)
            .or(charm.map(|(owner, _)| owner))
            .filter(|o| self.entity.clients.contains_key(o));
        // a pet's damage and kills belong to its owner (GetUltimateOwner)
        let leader = match charm {
            Some((_, leader)) => leader,
            None => self.hate_damage_top(&n.combat.hate),
        };
        // NPC::Death's corpse (attack.cpp:2780): not for an NPC with an owner (a pet, a bot), a merc or a swarm pet, a
        // merchant only with `Merchant:AllowCorpse`, and only when the mob with the top damage (`killer`) is a client,
        // has an owner whose ultimate owner is a client, or is a swarm pet of a client; or an LDoN chest anybody
        // opened. The kill's XP is a different question: a pet's pet leaves a corpse nobody may loot.
        let is_bot = n.bot.is_some();
        let merchant = matches!(n.class_, 41 | 61) || n.npc_type.merchanttype != 0;
        let has_owner = n.pet.as_ref().is_some_and(|p| self.mob_exists(p.owner));
        let leader_ok = leader.is_some_and(|k| {
            self.entity.clients.contains_key(&k)
                || (self.mob_has_owner(k)
                    && self
                        .entity
                        .clients
                        .contains_key(&self.cpp_ultimate_owner(k)))
                || self
                    .entity
                    .npcs
                    .get(&k)
                    .and_then(|m| m.swarm.as_ref())
                    .is_some_and(|sw| self.entity.clients.contains_key(&sw.owner))
        });
        let killer_mob = self.mob_exists(source).then_some(source);
        let ldon = n.class_ == crate::ldon::CLASS_LDON_TREASURE && killer_mob.is_some();
        let makes_corpse = !is_bot
            && !has_owner
            && n.merc.is_none()
            && n.swarm.is_none()
            && (!merchant || self.rules.b("Merchant:AllowCorpse"))
            && (leader_ok || ldon);
        // NPC::Death: AfterDeath (only when a corpse is made, attack.cpp:2841), OnDeath, then the killer's KilledNPC emote
        if let Some(me) = speaker {
            let emote_id = n.npc_type.emoteid;
            let killer = self.emote_mob(source);
            if makes_corpse && killer.is_some() {
                self.do_npc_emote_as(
                    &me,
                    emote_id,
                    crate::npc_emotes::EMOTE_AFTER_DEATH,
                    killer.as_ref(),
                );
            }
            self.do_npc_emote_as(
                &me,
                emote_id,
                crate::npc_emotes::EMOTE_ON_DEATH,
                killer.as_ref(),
            );
            if let Some(sl) = self.emote_mob(slayer)
                && slayer_npc(self)
                && slayer != target
            {
                let sl_emote = self.entity.npcs[&slayer].npc_type.emoteid;
                self.do_npc_emote_as(
                    &sl,
                    sl_emote,
                    crate::npc_emotes::EMOTE_KILLED_NPC,
                    Some(&me),
                );
            }
        }
        // a multi-quest NPC drops the items its quest kept (NoDrop ones stay with it)
        if let Some(kept) = n.multiquest_items.take() {
            self.load_items(kept.iter().map(|k| k.0).collect()).await;
            for &(item_id, charges) in kept.iter() {
                if let Some(item) = self.get_item(item_id)
                    && item.NoDrop != 0
                {
                    crate::loot::npc_add_item(&mut n, &item, charges as u16, false, [0; 6]);
                }
            }
        }
        n.combat_record.stop(crate::unix_now());
        // an opened LDoN chest plays its animation
        if n.class_ == crate::ldon::CLASS_LDON_TREASURE {
            let a = eq_rof2::structs::emu::Animation_Struct {
                spawnid: target,
                action: 0x0F,
                speed: 10,
            };
            // QueueCloseClients: every client here (the distance is not checked)
            self.entity
                .queue_clients(None, false, OP_Animation, eq_rof2::pod::bytes(&a));
        }
        let credited = leader.map(|id| self.exp_credit_of(id));
        self.entity.queue_clients(
            None,
            false,
            OP_Death,
            &death_packet(target, source, 0, hit, spell, tick),
        );

        let respawn = self.zone.as_mut().and_then(|z| {
            let spawn = z
                .spawns
                .spawn2_list
                .iter_mut()
                .find(|s| s.npc == Some(target))?;
            spawn.death_reset(true, z.spawns.random.as_mut())
        });
        if let Some(seconds) = respawn {
            let seconds = self.mod_respawn_time(&n, seconds);
            self.update_respawn_time(n.spawn2_id, seconds).await;
        }

        // attack.cpp:2969 `WipeHateList()`: an engaged NPC whose hate list empties runs `AI_Event_NoLongerEngaged`; all
        // that is left of it for an NPC that is already gone (no HP, off the entity list) are its two draws
        if !n.combat.hate.is_empty() {
            let _ = self.no_longer_engaged_draws(n.last_fighting_delay_zero);
        }
        // Mob::Death: UpdateFindableNPCState(this, true)
        self.update_findable_npc_state(&n, true);
        // HateList::DoFactionHits: every client on the hate list, when a client got the kill (a
        // merchant too); the merit rule moves the hits to the credited client instead
        if let Some(winner) = credited.filter(|&id| self.entity.clients.contains_key(&id)) {
            if self.rules.b("NPC:EnableMeritBasedFaction") {
                // the killer's raid (not its bots), else its group, else the killer alone
                for id in self.raid_group_or_self_clients(winner) {
                    self.set_faction_level(id, n.npc_type.combat.faction, false)
                        .await;
                }
            } else if !n
                .pet
                .as_ref()
                .is_some_and(|p| p.pet_type == crate::pets::pet_type::CHARMED)
            {
                // NPC::Death: `!IsCharmed()`
                Box::pin(self.do_faction_hits(&n)).await;
            }
        }
        // NPC::Death of a bot: no experience (`!GetOwner()->IsOfClientBot()`, attack.cpp:2752), no task or adventure
        // credit (a bot has no npc type), no corpse (`!HasOwner()`, attack.cpp:2790) and no EVENT_DEATH_COMPLETE
        // of an NPC script (Bot::Death raised the bot's own)
        if let Some(winner) =
            credited.filter(|&id| self.entity.clients.contains_key(&id) && !is_bot)
        {
            if n.npc_type.merchanttype == 0 && n.class_ != 62 {
                if self.kill_pays_exp(winner, &n) {
                    Box::pin(self.award_kill_exp(winner, &n)).await;
                }
                // the XP path's own TrySpellOnKill: after the raid's or the group's split (even one that refused a
                // client's dead NPC), or after the solo award (not for a gray kill, nor for the pet of a player or bot)
                let fire = self.kill_exp_spell_on_kill(winner, source, &n);
                if fire {
                    Box::pin(self.try_spell_on_kill(source, n.level, spell)).await;
                }
            }
            Box::pin(self.handle_task_kill(winner, &n)).await;
        }
        // a pet of a client that goes, a charmed one with its corpse too
        if let Some(o) = pet_owner {
            self.pet_button(o, crate::pets::button::SIT, 0);
        }
        if makes_corpse {
            let mut spawn = n.create_spawn_packet(&self.rules);
            spawn.spawn.NPC = 2;
            spawn.spawn.bodytype = 1; // a corpse is BodyType::Humanoid (corpse.cpp:82)
            spawn.spawn.max_hp = 120;
            spawn.spawn.curHp = 0;
            pod::strn0cpy(&mut spawn.spawn.name, &corpse_name(&n, b'`'));
            // `killer` becomes its owner when that is a client (a pet, a swarm pet, a bot's owner); only a client
            // is given the loot and its trivial-drop check
            let mut killer = leader;
            if let Some(o) = leader
                .and_then(|k| self.mob_owner_of(k))
                .filter(|o| self.entity.clients.contains_key(o))
            {
                killer = Some(o);
            }
            let killer_id = killer.filter(|k| self.entity.clients.contains_key(k));
            let killer_client = killer_id.and_then(|id| self.entity.clients.get(&id));
            if let Some(k) = killer_client.filter(|k| !k.get_gm()) {
                crate::loot::check_trivial_min_max_level_drop(&mut n, u16::from(k.level));
            }
            let times = crate::corpse::decay_times(&self.vars);
            let (mut loot, delay) =
                crate::corpse::CorpseLoot::from_npc(&mut n, &self.rules, &times);
            if let Some(k) = killer_client {
                loot.allow_player_loot(0, k.character_id);
                let kname = String::from_utf8_lossy(&k.name).to_string();
                for (slot, cid) in self.corpse_group_raid_looters(&kname) {
                    loot.allow_player_loot(slot, cid);
                }
            } else if let Some(km) = killer_mob.filter(|_| ldon) {
                // the chest's opener, through its owners
                let owner = self.cpp_ultimate_owner(km);
                if let Some(c) = self.entity.clients.get(&owner) {
                    loot.allow_player_loot(0, c.character_id);
                }
            }
            self.entity.corpses.insert(
                target,
                Corpse {
                    position: n.position,
                    spawn,
                    decay: Timer::new(delay),
                    loot,
                    player: None,
                },
            );
            self.hooks
                .clone()
                .npc_corpse_created(self, target, killer_id)
                .await;
            self.entity
                .queue_clients(None, false, OP_MobRename, &rename_packet(&n));
            // attack.cpp:2859 `SetID(0)`: the NPC object that goes now has id 0. `~NPC` wipes its hate list (each client
            // on it: `DecrementAggroCount`, OP_RestState with the rest timer), and `Mob::~Mob` (mob.cpp:556-559) sends
            // OP_DeleteSpawn for its id, 0, with Decay 1 (the id is no corpse's): upstream's quirk, no client effect
            self.sync_aggro();
            self.entity.queue_clients(
                None,
                false,
                OP_DeleteSpawn,
                pod::bytes(&crate::structs::emu::DeleteSpawn_Struct {
                    spawn_id: 0,
                    Decay: 1,
                }),
            );
            // the killer's spells on kill come after the corpse and before EVENT_KILLED_MERIT (attack.cpp:2946-2987)
            Box::pin(self.npc_death_kill_spells(source, level, spell)).await;
            // attack.cpp:2969 `WipeHateList()`
            self.quest_npc_hate_wiped(&mut n, true);
            if let Some(winner) = credited.filter(|&id| self.entity.clients.contains_key(&id)) {
                self.pe_killed_npc(&n, winner);
                self.quest_npc_killed_merit(&n, winner, true);
            }
            // attack.cpp:2924-2935: a kill adventure counts the corpse's NPC, not every death
            self.adventure_npc_killed(n.npc_type.npc_id).await;
            self.quest_npc_death_complete(&n, Some(source), Some(slayer), hit, Some(target), spell);
            self.quest_flush().await;
            return;
        }
        self.release_entity_id(target, 1);
        if is_bot {
            self.quest_mob_removed(target);
            self.quest_flush().await;
            return;
        }
        Box::pin(self.npc_death_kill_spells(source, level, spell)).await;
        self.quest_npc_hate_wiped(&mut n, false);
        if let Some(winner) = credited.filter(|&id| self.entity.clients.contains_key(&id)) {
            self.pe_killed_npc(&n, winner);
            self.quest_npc_killed_merit(&n, winner, false);
        }
        self.quest_npc_death_complete(&n, Some(source), Some(slayer), hit, None, spell);
        self.quest_flush().await;
    }

    /// The killer's spells on kill at the end of `NPC::Death`'s corpse (attack.cpp:2946-2966), before EVENT_KILLED_MERIT and
    /// EVENT_DEATH_COMPLETE: `TrySpellOnKill` for the killer once when its owner (or it) is an NPC, and once for any killer, so an NPC
    /// that kills rolls twice. (The experience path's own calls are made where the experience is given.)
    /// shortcut: a kill of the NPC by itself (`#kill`, a quest's `Kill()`) casts none, as the NPC is gone from the zone here and C++
    /// runs `TrySpellOnKill` on `this`; and the killer's slay event and the emotes come earlier here than in C++ (slay after the corpse at
    /// :2949, the emotes at :2842, :2942 and :2954); upgrade when a script reads that order
    async fn npc_death_kill_spells(&mut self, source: u16, level: u8, spell: Option<u16>) {
        if !self.mob_exists(source) {
            return;
        }
        // `killer_mob->GetOwnerOrSelf()->IsNPC()`: a bot is none
        let owner_or_self = self.owner_or_self(source);
        if self
            .entity
            .npcs
            .get(&owner_or_self)
            .is_some_and(|n| n.bot.is_none())
        {
            Box::pin(self.try_spell_on_kill(source, level, spell)).await;
        }
        Box::pin(self.try_spell_on_kill(source, level, spell)).await;
    }

    pub(crate) async fn process_corpses(&mut self) {
        let mut expired = Vec::new();
        let ids: Vec<u16> = self.entity.corpses.keys().copied().collect();
        for id in ids {
            let player = self.entity.corpses.get(&id).is_some_and(|c| c.is_player());
            if player {
                if Box::pin(self.process_player_corpse(id)).await {
                    expired.push(id);
                }
            } else if let Some(c) = self.entity.corpses.get_mut(&id)
                && (!c.loot.process() | c.decay.check())
            {
                expired.push(id);
            }
        }
        for id in expired {
            self.remove_entity(id, Some(0));
        }
    }

    /// Whether the kill `winner` was credited with pays experience (the XP path of `NPC::Death`). A raid's or a group's
    /// split (`Raid::SplitExp`, `Group::SplitExp`, exp.cpp:1126 and 1190) refuses only a dead NPC owned by a client
    /// (`GetOwner()->IsClient()`): a bot's dead pet still splits. A solo kill refuses an owner that is a client or a bot
    /// (`GetOwner()->IsOfClientBot()`, attack.cpp:2752).
    fn kill_pays_exp(&self, winner: u16, n: &Npc) -> bool {
        let owner = n.pet.as_ref().map(|p| p.owner);
        if owner.is_some_and(|o| self.entity.clients.contains_key(&o)) {
            return false;
        }
        let wname = self.name_of(winner);
        let in_split = self.raids.by_member(&wname).is_some()
            || self.groups.get_group_by_client_name(&wname).is_some();
        in_split
            || !owner.is_some_and(|o| self.entity.npcs.get(&o).is_some_and(|o| o.bot.is_some()))
    }

    /// Whether the XP path of `NPC::Death` runs the killer's `TrySpellOnKill` for a kill `winner` was credited with:
    /// after the raid's or the group's split when the killer (or its owner) is a member, whatever the dead NPC's owner
    /// (attack.cpp:2690, 2725: the split may have refused a client's pet, the spell has no owner check); after a solo
    /// award that is not gray and not the death of a player's or bot's pet (`kill_pays_exp`).
    fn kill_exp_spell_on_kill(&self, winner: u16, source: u16, n: &Npc) -> bool {
        let wname = self.name_of(winner);
        let killers = [source, self.ultimate_owner(source)];
        let named: Vec<String> = killers
            .iter()
            .filter(|k| self.entity.clients.contains_key(k))
            .map(|&k| self.name_of(k))
            .collect();
        if let Some(rid) = self.raids.by_member(&wname).map(|r| r.id) {
            named
                .iter()
                .any(|k| self.raids.by_member(k).is_some_and(|r| r.id == rid))
        } else if let Some(gid) = self.groups.get_group_by_client_name(&wname).map(|g| g.id) {
            named.iter().any(|k| {
                self.groups
                    .get_group_by_client_name(k)
                    .is_some_and(|g| g.id == gid)
            })
        } else {
            let level = self.entity.clients.get(&winner).map_or(0, |c| c.level);
            let gray = self
                .rules
                .f()
                .level_con(&self.rules.formula, level, n.level)
                == con::GRAY;
            !gray && killers[1] == winner && self.kill_pays_exp(winner, n)
        }
    }

    async fn award_kill_exp(&mut self, id: u16, n: &Npc) {
        let bonus_pct = self.hooks.exp_bonus_percent(self, id);
        let Some(c) = self
            .entity
            .clients
            .get_mut(&id)
            .filter(|c| c.exp_enabled && c.data_loaded)
        else {
            return;
        };
        let cname = String::from_utf8_lossy(&c.name).to_string();
        if let Some(rid) = self.raids.by_member(&cname).map(|r| r.id) {
            let raw = self.rules.f().experience_for_kill(Some(&npc_mob(
                n,
                &self.combat_data,
                &self.rules,
            )));
            self.split_raid_exp(rid, n, raw, EXP_SOURCE_KILL).await;
            return;
        }
        let group_id = self.groups.get_group_by_client_name(&cname).map(|g| g.id);
        if let Some(gid) = group_id {
            let raw = self.rules.f().experience_for_kill(Some(&npc_mob(
                n,
                &self.combat_data,
                &self.rules,
            )));
            Box::pin(self.split_group_exp(gid, n, raw, EXP_SOURCE_KILL)).await;
            return;
        }
        let npc = npc_mob(n, &self.combat_data, &self.rules);
        let consider = self
            .rules
            .f()
            .level_con(&self.rules.formula, c.level, npc.level);
        let mods = self.hooks.kill_exp_mods(self, id, consider as u8);
        let Some(c) = self.entity.clients.get_mut(&id) else {
            return;
        };
        let Some(zone) = &self.zone else { return };
        let z = ExpZone {
            zone_exp_multiplier: zone.newzone_data.zone_exp_multiplier,
            hotzone: zone.is_hotzone,
            ..ExpZone::default()
        };
        let (old_level, old_exp) = (c.level, c.pp.exp);
        let z = zone.exp_zone(&z, c.level);
        if apply_kill_exp(c, &self.combat_data, &self.rules, &z, &npc, bonus_pct, mods) {
            self.client_exp_changed(id, old_level, old_exp).await;
            self.process_evolve_exp(id, Some(n)).await;
            self.flush_client_events(id);
            Box::pin(self.client_save_character_data(id)).await;
        }
        if consider != con::GRAY {
            self.kill_exp_hook(id, consider as u8).await;
        }
    }

    /// Client::XPRate: 100 + the XPRateMod bonus of the client's buffs (100 for no such client)
    pub fn client_xp_rate(&self, id: u16) -> i32 {
        self.fighter(id).map_or(100, |m| m.xp_rate)
    }

    /// ZoneHooks::kill_exp for a client paid kill experience at con level `consider`
    pub(crate) async fn kill_exp_hook(&mut self, id: u16, consider: u8) {
        let xp_rate = self.client_xp_rate(id);
        let hooks = self.hooks.clone();
        hooks.kill_exp(self, id, consider, xp_rate).await;
    }

    /// Client::Death for a client. Returns the client's entity id afterwards: a player who leaves
    /// a corpse hands the id to it (the other clients know the corpse by the player's old id) and
    /// gets a fresh one (Client::SetID(0), then ClearHover's GetFreeID, at once here).
    /// `Client::UnmemSpellAll(update_client)`: every memorized gem is forgotten: `UnmemSpell` deletes the saved row of
    /// the gem at once (a saved gem would come back at the next zone-in), and with `update_client` the client gets
    /// `OP_MemorizeSpell` forget (2) for each.
    pub(crate) async fn unmem_spell_all(&mut self, id: u16, update_client: bool) {
        let Some(c) = self.entity.clients.get(&id) else {
            return;
        };
        let gems = c.pp.mem_spells;
        for (slot, &spell) in gems.iter().enumerate() {
            // `if (IsValidSpell(m_pp.mem_spells[spell_gem]))`
            if !self.spells.is_valid(spell) {
                continue;
            }
            self.db_delete_memmed(id, slot).await;
            let Some(c) = self.entity.clients.get_mut(&id) else {
                return;
            };
            if update_client {
                let mut p = (slot as u32).to_le_bytes().to_vec();
                p.extend(spell.to_le_bytes());
                p.extend(2u32.to_le_bytes());
                p.extend(0u32.to_le_bytes());
                c.queue(OP_MemorizeSpell, p);
            }
            c.pp.mem_spells[slot] = u32::MAX;
        }
    }

    pub(crate) async fn client_melee_death(
        &mut self,
        target: u16,
        source: u16,
        hit: &DamageHitInfo,
        spell: Option<u16>,
        tick: Option<bool>,
    ) -> u16 {
        // EVENT_DEATH: a script returning non-zero keeps the player alive at 0 hp (Client::Death)
        let death_data = format!(
            "{source} {} {} {}",
            hit.damage_done,
            spell.unwrap_or(0xFFFF),
            hit.skill
        );
        // Client::CheckIfAlreadyDead: a client dies once
        if self
            .entity
            .clients
            .get(&target)
            .is_some_and(|c| !c.combat.dead)
        {
            let killer = self.mob_entref(source);
            if self.quest_event_player_with(
                crate::quest::Event::Death,
                target,
                &death_data,
                None,
                killer,
            ) != 0
            {
                if let Some(c) = self.entity.clients.get_mut(&target)
                    && c.combat_hp() < 0
                {
                    c.set_combat_hp(0);
                }
                return target;
            }
        }
        // Client::Death: SetPet(0), so a normal pet depops
        if self
            .entity
            .clients
            .get(&target)
            .is_some_and(|c| !c.combat.dead)
        {
            self.killing_spell_message(source, target, hit.damage_done, spell);
            self.depop_pet_of(target);
            // coin and items in an open trade window go back before the corpse takes the rest
            self.trade_cancel_for_death(target).await;
        }
        // a dead shielder or shielded mob ends the /shield on both sides
        self.shield_clear_variables(target);
        // an NPC that hit the player before its next AI cycle already counts as hating it upstream
        // (hate_list.cpp:250, client.cpp:5408: OP_RestState 1 before the death)
        self.sync_aggro();
        let Some(c) = self
            .entity
            .clients
            .get_mut(&target)
            .filter(|c| !c.combat.dead)
        else {
            return target;
        };
        c.combat.dead = true;
        // a Paladin's Lay on Hands is ready again after dying
        if c.class_ == 3 {
            c.ptimers.clear(PTIMER_LAY_HANDS);
        }
        c.combat.death_timer = Some(Timer::new(5000));
        c.combat.auto_attack = false;
        c.combat.target = None;
        c.moving = false;
        c.clear_dragged_corpses();
        c.send_logout_packets();
        let [x, y, z, _] = c.position;
        let mut become_packet = u32::from(target).to_le_bytes().to_vec();
        become_packet.extend([y, x, z].into_iter().flat_map(f32::to_le_bytes));
        c.queue(OP_BecomeCorpse, become_packet.clone());
        let bind = c.pp.binds[0];
        let m = client_mob(c, &self.combat_data, &self.rules);
        let max_hp = self
            .rules
            .f()
            .calc_max_hp(&m, &self.rules.formula, &self.combat_data.base)
            .max;
        // Save the respawn HP in the unsigned profile while the old mob is dead.
        c.current_hp = -500;
        c.pp.cur_hp = max_hp.clamp(1, i64::from(u32::MAX)) as u32;
        let is_gm = c.get_gm();
        self.entity.queue_clients(
            None,
            false,
            OP_Death,
            &death_packet(target, source, bind.zone_id, hit, spell, tick),
        );
        // who killed the player (a pet counts as its owner)
        let owner = self.ultimate_owner(source);
        // `killer_mob->IsOfClientBot() || killer_mob->GetOwner()->IsOfClientBot()` (attack.cpp:2008-2013)
        let is_client_or_bot = |id: u16| {
            self.entity.clients.contains_key(&id)
                || self.entity.npcs.get(&id).is_some_and(|n| n.bot.is_some())
        };
        let by_client = is_client_or_bot(owner)
            || is_client_or_bot(source)
            || self
                .entity
                .npcs
                .get(&source)
                .and_then(|n| n.pet.as_ref())
                .is_some_and(|p| is_client_or_bot(p.owner));
        // a player who kills itself while dueling ends its own duel and is not a PVP death (attack.cpp:1927-1957)
        let self_duel = source == target && self.entity.clients[&target].dueling;
        // a duel ends with the death; the opponent's win makes it a duel corpse
        let dueled = self.duel_death(target, source);
        // `killer_mob->IsClient()` (attack.cpp:1955): a player's pet is an NPC to the corpse's killed_by, though its kill costs no
        // experience either (`by_client`, attack.cpp:2006-2013)
        let killed_by = killed_by_of(
            dueled,
            !self_duel && self.entity.clients.contains_key(&source),
        );
        self.interrupt_active_spell(target);
        if self
            .hooks
            .clone()
            .client_died(self, target, Some(source))
            .await
        {
            return target;
        }
        // Client::Death: GetMerc()->Suspend(). Here before a corpse takes this id, which the merc's owner is
        if let Some(merc) = self.get_merc(target) {
            crate::client_packet::heap(|| self.merc_suspend(merc)).await;
        }
        // remove ourself from all proximities
        self.quest_clear_all_proximities(target);
        // experience loss, buffs and the corpse: not for a GM
        let mut exp_loss = 0;
        let mut leave_corpse = false;
        let mut illusion_spell = None;
        if !is_gm {
            let c = &self.entity.clients[&target];
            let exp_for_level =
                self.rules
                    .f()
                    .exp_for_level(&m, &self.rules.formula, u16::from(c.level));
            // no loss for a client that became an NPC, nor for a PVP damage over time (a buff of a player's)
            let pvp_dot =
                spell.is_some_and(|sp| {
                    c.buffs.slots.iter().flatten().any(|b| {
                        b.row.spell_id == sp && self.entity.clients.contains_key(&b.caster)
                    })
                });
            exp_loss = crate::player_corpse::death_exp_loss(
                c.level,
                c.pp.exp,
                exp_for_level,
                &self.rules,
                by_client || c.become_npc.is_some() || pvp_dot,
                self.rules.b("Zone:LevelBasedEXPMods").then(|| {
                    self.zone
                        .as_ref()
                        .and_then(|z| z.level_exp_mod.get(&c.level))
                        .map_or(0.0, |e| e.0)
                }),
            );
            let loss = self.mod_value("GetDeathExpLoss", &[target, source], |s| {
                vec![
                    ("self", s.mod_mob(target)),
                    ("other", s.mod_mob(source)),
                    ("exp_loss", eq_quest_lua::ModVal::Num(exp_loss.into())),
                ]
            });
            exp_loss = loss.map_or(exp_loss, |v| v as i32);
            if exp_loss > 0 {
                let c = self.entity.clients.get_mut(&target).unwrap();
                let (old_level, old_exp) = (c.level, c.pp.exp);
                let left = if exp_loss as u32 > c.pp.exp {
                    1
                } else {
                    c.pp.exp - exp_loss as u32
                };
                let span = self
                    .rules
                    .f()
                    .exp_for_level(&m, &self.rules.formula, u16::from(old_level) + 1)
                    .saturating_sub(exp_for_level);
                let lost = u64::from(c.pp.exp.saturating_sub(left));
                set_exp(
                    c,
                    &self.combat_data,
                    &self.rules,
                    u64::from(left),
                    EXP_SOURCE_DEATH,
                );
                if lost > 0 {
                    self.send_exp_lost_message(target, lost, u64::from(span));
                }
                self.client_exp_changed(target, old_level, old_exp).await;
            }
            // spellbonuses.Illusion, before the buffs fade: the last buff with SE_Illusion
            illusion_spell = self.entity.mob_ref(target).and_then(|m| {
                m.buffs
                    .slots
                    .iter()
                    .rev()
                    .flatten()
                    .map(|b| b.row.spell_id)
                    .find(|&sp| {
                        self.spells
                            .get(sp)
                            .is_some_and(|d| d.formula.effect_id.contains(&58))
                    })
            });
            if self.rules.b("Spells:BuffsFadeOnDeath") {
                self.fade_non_persist_buffs(target);
            }
            // Character:UnmemSpellsOnDeath: the gems empty; a client that respawns from hover is told
            // (RoF2 is newer than SoF), else it learns of it when the screen reloads
            if self.rules.b("Character:UnmemSpellsOnDeath") {
                let update_client = self.rules.b("Character:RespawnFromHover");
                self.unmem_spell_all(target, update_client).await;
            }
            let level = i32::from(self.entity.clients[&target].level);
            leave_corpse = (self.rules.b("Character:LeaveCorpses")
                && level >= self.rules.i("Character:DeathItemLossLevel"))
                || self.rules.b("Character:LeaveNakedCorpses");
        }
        if is_gm {
            // Client::Death: a GM keeps everything but the detrimental buffs (BuffFadeDetrimental)
            self.fade_detrimental_buffs(target);
        }
        // ResetOnDeathAlternateAdvancement, and the classic Lay on Hands timer
        self.reset_on_death_aa(target);
        if let Some(c) = self.entity.clients.get_mut(&target)
            && c.class_ == 3
        {
            c.ptimers.clear(PTIMER_LAY_HANDS);
        }
        let mut id = target;
        if leave_corpse {
            // AddCorpse(corpse, GetID()), SetID(0): the corpse takes the old id
            if let Some(new_id) = self.entity.rekey_client(target) {
                id = new_id;
                self.afk_rekey(target, new_id);
                self.quest_client_rekeyed(target, new_id);
                self.gm_tools.rekey(target, new_id);
                self.container_rekey(target, new_id);
                self.clear_combat_target(target);
                if let Some(mut corpse) = self
                    .make_player_corpse(id, target, exp_loss, killed_by)
                    .await
                {
                    let killer = if source == target { id } else { source };
                    self.pvp_corpse_rules(&mut corpse, killer);
                    self.add_player_corpse(corpse, Some(target));
                    Box::pin(self.save_player_corpse(target)).await;
                    // the become corpse packet to everybody else in the zone
                    self.entity
                        .queue_clients(Some(id), true, OP_BecomeCorpse, &become_packet);
                    if let Some(sp) = illusion_spell {
                        self.apply_illusion_to_corpse(sp, target);
                    }
                } else {
                    self.entity.release_id(target);
                }
            }
        }
        // Finally, send em home
        let hover = leave_corpse && self.rules.b("Character:RespawnFromHover");
        if hover {
            if let Some(c) = self.entity.clients.get_mut(&id) {
                c.combat.death_timer = None;
            }
            self.start_hover(id);
        } else if let Some(c) = self.entity.clients.get_mut(&id)
            && bind.zone_id != 0
            && self.store.zone_name(bind.zone_id).is_some()
        {
            let same_zone = self
                .zone
                .as_ref()
                .is_some_and(|z| z.zone_id == bind.zone_id);
            let mut packet = (if same_zone { 0 } else { bind.zone_id as u16 })
                .to_le_bytes()
                .to_vec();
            packet.extend(0u16.to_le_bytes());
            // x, y, z, heading of the bind (ZonePC fills them for ZoneToBindPoint)
            for v in [bind.x, bind.y, bind.z, bind.heading] {
                packet.extend(v.to_le_bytes());
            }
            packet.extend(
                self.store
                    .zone_long_name(bind.zone_id)
                    .unwrap_or_default()
                    .as_bytes(),
            );
            packet.push(0);
            c.pp.zone_id = bind.zone_id as _;
            c.pp.zoneInstance = bind.instance_id as _;
            // ZonePC ZoneToBindPoint: `m_Position.x/y/z` only (zoning.cpp:731), the heading stays
            c.position[..3].copy_from_slice(&[bind.x, bind.y, bind.z]);
            c.zone_mode = ZoneMode::ZoneToBindPoint;
            c.zonesummon_ignorerestrictions = 1;
            c.zone_summon_location = [bind.x, bind.y, bind.z, bind.heading];
            c.zonesummon_id = bind.zone_id as u16;
            c.queue(OP_ZonePlayerToBind, packet);
        }
        if !leave_corpse {
            self.clear_combat_target(id);
        }
        // the NPCs drop the dead player from their hate lists (`DecrementAggroCount`: OP_RestState 0, the rest timer)
        self.sync_aggro();
        self.client_save(id, 0).await;
        // the player killed itself and its corpse has the id now: C++ reads `killer_mob->GetID()` after `SetID(0)`
        let gone_self = source == target && id != target;
        self.pe_death(id, source, gone_self, hit.damage_done, hit.skill, spell);
        let (death_data, killer) = if gone_self {
            let data = death_data.split_once(' ').map_or("", |d| d.1);
            (format!("0 {data}"), None)
        } else {
            (death_data, self.mob_entref(source))
        };
        self.quest_event_player_with(
            crate::quest::Event::DeathComplete,
            id,
            &death_data,
            None,
            killer,
        );
        id
    }
}

/// Client::AddEXP and the XP/AA accounting part of Client::SetEXP.
/// pTimerLayHands
const PTIMER_LAY_HANDS: u32 = 87;

fn apply_kill_exp(
    c: &mut crate::client::Client,
    data: &crate::combat_data::CombatData,
    rules: &crate::rules::Rules,
    z: &ExpZone,
    npc: &eq_formulas::Mob,
    bonus_pct: u32,
    mods: crate::hooks::KillExpMods,
) -> bool {
    let m = client_mob(c, data, rules);
    let consider = rules.f().level_con(&rules.formula, m.level, npc.level);
    if consider == con::GRAY {
        return false;
    }
    // LuaMod::GetExperienceForKill
    let them = [("self", &m), ("other", npc)];
    let raw = match rules
        .formula
        .mods
        .ignore("GetExperienceForKill", &them, &[], None)
    {
        Some(o) => o.ret.unwrap_or(0.0) as u64,
        None => rules.f().experience_for_kill(Some(npc)),
    };
    apply_exp(
        c,
        data,
        rules,
        z,
        raw,
        (EXP_SOURCE_KILL, consider as u8),
        bonus_pct,
        mods,
    )
}

/// The body of Client::AddEXP (every `ExpSource` comes here: `source`, with the con level `consider`): `raw` is
/// the experience to add and `consider` the con level (0xFF = none, a quest's default).
#[allow(clippy::too_many_arguments)]
pub(crate) fn apply_exp(
    c: &mut crate::client::Client,
    data: &crate::combat_data::CombatData,
    rules: &crate::rules::Rules,
    z: &ExpZone,
    raw: u64,
    (source, consider): (u8, u8),
    bonus_pct: u32,
    mods: crate::hooks::KillExpMods,
) -> bool {
    apply_exp_rez(
        c,
        data,
        rules,
        z,
        raw,
        (source, consider),
        bonus_pct,
        mods,
        false,
    )
}

/// [`apply_exp`] with the `resexp` flag of `Client::AddEXP(.., conlevel, resexp)`: resurrection experience skips the
/// rate, the modifiers, the AA split and the leadership share (`CalculateExp`, exp.cpp:402) and is told to `SetEXP` as
/// such.
#[allow(clippy::too_many_arguments)]
pub(crate) fn apply_exp_rez(
    c: &mut crate::client::Client,
    data: &crate::combat_data::CombatData,
    rules: &crate::rules::Rules,
    z: &ExpZone,
    raw: u64,
    (source, consider): (u8, u8),
    bonus_pct: u32,
    mods: crate::hooks::KillExpMods,
    resexp: bool,
) -> bool {
    let r = &rules.formula;
    let (exp_before, aa_before) = (c.pp.exp, (c.pp.aapoints, c.pp.expAA));
    let mut m = client_mob(c, data, rules);
    if c.epp.perAA > 100 {
        c.epp.perAA = 0;
        m.per_aa = 0;
    }
    let required = rules.f().required_aa_experience(&m, r);
    if required == 0 || rules.f().exp_for_level(&m, r, u16::from(m.level)) == u32::MAX {
        return false;
    }
    // CalculateLeadershipExp: a leading group or raid member takes 20% of the kill for leadership exp
    let lead = c.lead_exp.take().filter(|_| {
        matches!(
            u32::from(consider),
            con::DARK_BLUE | con::WHITE | con::YELLOW | con::RED
        )
    });
    let mut lead_zone = z.clone();
    lead_zone.leadership_on = lead.is_some();
    // Zone::GetEXPModifier(client), Zone::GetAAEXPModifier(client)
    (lead_zone.exp_modifier, lead_zone.aa_exp_modifier) = (c.exp_mod.1, c.exp_mod.0);
    let (mut xp, aa) = rules
        .f()
        .calculate_exp(&m, r, &lead_zone, raw, consider, resexp);
    if let Some(ctx) = lead.filter(|_| !resexp) {
        crate::leadership::calculate_leadership_exp(c, rules, ctx);
    }
    // a fork's multiplier scales this kill's gain only, still within the per-kill percent cap
    let had = u64::from(c.pp.exp);
    if mods.multiplier != 1.0 && xp > had {
        let mut gain = ((xp - had) as f64 * mods.multiplier) as u64;
        let cap_pct = rules.i("Character:ExperiencePercentCapPerKill");
        if cap_pct >= 0 {
            let lvl = u16::from(m.level);
            let per_level = u64::from(rules.f().exp_for_level(&m, r, lvl + 1))
                .saturating_sub(u64::from(rules.f().exp_for_level(&m, r, lvl)));
            gain = gain.min((per_level as f64 * (f64::from(cap_pct) / 100.0)).floor() as u64);
        }
        xp = had + gain;
    }
    // the extra experience a hook asks for is a share of this kill's gain (SetEXP's bonus)
    if bonus_pct > 0 && xp > u64::from(c.pp.exp) {
        xp += ((xp - u64::from(c.pp.exp)) as f64 * (f64::from(bonus_pct) / 100.0)) as u64;
    }
    let mut aa = if rules.b("AA:NormalizedAAEnabled") {
        rules
            .f()
            .calculate_normalized_aa_exp(&m, r, aa, consider, resexp)
    } else {
        rules
            .f()
            .calculate_standard_aa_exp(&m, r, &lead_zone, aa, consider, resexp)
    };
    if mods.multiplier != 1.0 {
        aa = (aa as f64 * mods.multiplier) as u64;
    }
    if let Some(cap) = mods.aa_cap {
        let cap = (cap as f64 * mods.multiplier) as i64;
        if cap >= 0 {
            aa = aa.min(cap as u64);
        }
    }
    if aa > 0 && rules.b("AA:ModernAAScalingEnabled") {
        let earned =
            c.pp.aapoints_spent
                .saturating_add(c.pp.aapoints)
                .min(i32::MAX as u32);
        aa = rules
            .f()
            .scale_aa_xp_based_on_current_aa_total(&m, r, earned as i32, aa);
    }
    let per_kill = rules.i("AA:MaxAAEXPPerKill");
    if per_kill >= 0 && mods.aa_cap.is_none() {
        aa = aa.min(per_kill as u64);
    }
    if bonus_pct > 0 {
        aa += (aa as f64 * (f64::from(bonus_pct) / 100.0)) as u64;
    }
    let aa = aa.saturating_add(u64::from(c.pp.expAA));
    // Client::SetEXP from AddEXP: the `ExpSource` the caller gave (Kill, Quest, LDoNChest, Task)
    let (xp, mut aa) = mod_set_exp(
        rules,
        &m,
        source,
        (u64::from(c.pp.exp), xp),
        (u64::from(c.pp.expAA), aa),
        resexp,
    );
    let point_cap = rules.i("AA:UnusedAAPointCap");
    let mut capped = false;
    if point_cap >= 0 && aa > 0 && c.pp.aapoints >= point_cap as u32 {
        // At or past the cap (past it after a reset or a refund) the gain is refused and nothing is taken: the points
        // and what is banked toward the next one stay. The C++ (exp.cpp) cuts the points to the cap and zeroes the
        // bank. AA_CAP, not OVER_AA_CAP, which announces a deletion; only for a kill that added something.
        if aa > u64::from(c.pp.expAA) {
            c.message_string(13, 1000);
        }
        c.epp.perAA = 0;
        aa = u64::from(c.pp.expAA);
        capped = true;
    }
    if c.level <= 50 && c.epp.perAA > 0 {
        c.message(
            15,
            "You are below the level allowed to gain AA Experience. AA Experience set to 0%",
        );
        c.epp.perAA = 0;
        aa = 0;
    }

    // SetEXP's aa_exp_gained, in the raw AA experience units
    let aa_exp_gained = aa.saturating_sub(u64::from(c.pp.expAA));
    let aa = aa.min(u64::from(u32::MAX)) as u32;
    if !capped {
        let before = c.pp.aapoints;
        let mut points = aa / required;
        // only up to the cap; the rest stays banked
        if point_cap >= 0 {
            points = points.min((point_cap as u32).saturating_sub(c.pp.aapoints));
        }
        let rest = aa - points * required;
        c.pp.aapoints = c.pp.aapoints.saturating_add(points);
        // EVENT_AA_EXP_GAIN: the change of the AA experience (unsigned, like the C++)
        if c.pp.expAA != rest {
            let change = rest.wrapping_sub(c.pp.expAA);
            c.pending_events
                .push((crate::quest::Event::AaExpGain, change.to_string()));
        }
        c.pp.expAA = rest;
        let gained = c.pp.aapoints.saturating_sub(before);
        if aa >= required && gained > 0 {
            aa_points_gained(c, rules, gained);
        }
    }
    finish_set_exp(c, data, rules, &m, xp);
    // SetEXP's gain message is sent by `send_exp_message` (it knows the group and the raid)
    let exp_gained = u64::from(c.pp.exp.saturating_sub(exp_before));
    if exp_gained > 0 || aa_exp_gained > 0 {
        c.combat.exp_gain = Some((exp_gained, aa_exp_gained));
    }
    // AddEXP: the gain message branch ends with ProcessEvolvingItem(exp_gained, npc)
    if c.pp.exp > exp_before || (c.pp.aapoints, c.pp.expAA) != aa_before {
        c.evolve_exp_gain = Some(u64::from(c.pp.exp.saturating_sub(exp_before)));
    }
    true
}

/// Client::SetEXP(set_exp) for the experience alone (a death or a resurrection): the level the
/// experience is worth, the cap, then the experience bar.
pub(crate) fn set_exp(
    c: &mut crate::client::Client,
    data: &crate::combat_data::CombatData,
    rules: &crate::rules::Rules,
    xp: u64,
    source: u8,
) {
    let m = client_mob(c, data, rules);
    let aa = u64::from(c.pp.expAA);
    let rezz = source == EXP_SOURCE_RESURRECTION;
    let (xp, _) = mod_set_exp(rules, &m, source, (u64::from(c.pp.exp), xp), (aa, aa), rezz);
    finish_set_exp(c, data, rules, &m, xp);
}

/// `ExpSource` (common/eq_constants.h)
pub(crate) const EXP_SOURCE_QUEST: u8 = 0;
pub(crate) const EXP_SOURCE_GM: u8 = 1;
pub(crate) const EXP_SOURCE_KILL: u8 = 2;
pub(crate) const EXP_SOURCE_DEATH: u8 = 3;
pub(crate) const EXP_SOURCE_RESURRECTION: u8 = 4;
pub(crate) const EXP_SOURCE_LDON_CHEST: u8 = 5;
pub(crate) const EXP_SOURCE_TASK: u8 = 6;
pub(crate) const EXP_SOURCE_SACRIFICE: u8 = 7;

/// `LuaParser::SetEXP` and `SetAAEXP` at the start of `Client::SetEXP` (`LuaMod::SetEXP`, `LuaMod::SetAAEXP`): a
/// Lua mod may set the new experience and AA experience (`ignore_default` + `return_value`).
pub(crate) fn mod_set_exp(
    rules: &crate::rules::Rules,
    m: &eq_formulas::Mob,
    source: u8,
    (current_exp, set_exp): (u64, u64),
    (current_aa_exp, set_aa_exp): (u64, u64),
    rezz: bool,
) -> (u64, u64) {
    let mods = &rules.formula.mods;
    let me = [("self", m)];
    let rez = [("is_rezz_exp", rezz)];
    let src = f64::from(source);
    let nums = [
        ("exp_source", src),
        ("current_exp", current_exp as f64),
        ("set_exp", set_exp as f64),
    ];
    let xp = mods
        .ignore_with("SetEXP", &me, &nums, &rez, None)
        .map_or(set_exp, |o| o.ret.unwrap_or(0.0) as u64);
    let nums = [
        ("exp_source", src),
        ("current_aa_exp", current_aa_exp as f64),
        ("set_aa_exp", set_aa_exp as f64),
    ];
    let aa = mods
        .ignore_with("SetAAEXP", &me, &nums, &rez, None)
        .map_or(set_aa_exp, |o| o.ret.unwrap_or(0.0) as u64);
    (xp, aa)
}

/// Client::SetEXP when ability points were gained: the message (Chat::Experience), the sound,
/// EVENT_AA_GAIN and the player event
pub(crate) fn aa_points_gained(
    c: &mut crate::client::Client,
    rules: &crate::rules::Rules,
    gained: u32,
) {
    let points = c.pp.aapoints;
    let (gained_text, total_text) = (gained.to_string(), points.to_string());
    if gained == 1 && points == 1 {
        c.message_string_args(334, 8019, &[total_text.as_bytes()]);
    } else if gained == 1 && points > 1 {
        c.message_string_args(334, 8020, &[total_text.as_bytes()]);
    } else {
        c.message_string_args(334, 8021, &[gained_text.as_bytes(), total_text.as_bytes()]);
    }
    if rules.b("AA:SoundForAAEarned") {
        // Client::SendSound
        let mut x = vec![0u8; 68];
        x[0] = 0x22;
        x[4..6].fill(0x02);
        x[8..10].fill(0x24);
        x[12..14].fill(0x01);
        x[16] = 0x05;
        for o in [40, 44, 48, 52, 56, 60, 64] {
            x[o..o + 4].fill(0xFF);
        }
        c.queue(eq_rof2::ops::OP_Sound, x);
    }
    c.combat.aa_points_gained = gained;
    c.pending_events
        .push((crate::quest::Event::AaGain, gained.to_string()));
    c.player_event(
        crate::player_events::kind::AA_GAIN,
        || crate::pe_body!("aa_gained" => gained),
    );
}

pub(crate) fn finish_set_exp(
    c: &mut crate::client::Client,
    data: &crate::combat_data::CombatData,
    rules: &crate::rules::Rules,
    m: &eq_formulas::mob::Mob,
    xp: u64,
) {
    let r = &rules.formula;
    let required = rules.f().required_aa_experience(m, r);
    // Client::SetEXP has no cap of its own: the max level logic below clamps (uint64 set_exp, stored as uint32)
    let mut set_exp = xp;
    // Client::SetEXP: the level the experience is worth (gained and lost levels), capped at the
    // maximum level, then SetLevel
    let exp_for = |l: u16| rules.f().exp_for_level(m, r, l);
    let mut check_level = u16::from(c.level) + 1;
    let (mut level_count, mut level_increase) = (0, true);
    while set_exp >= u64::from(exp_for(check_level)) {
        check_level += 1;
        if check_level > 127 {
            check_level = 127;
            break;
        }
        level_count += 1;
    }
    while set_exp < u64::from(exp_for(check_level - 1)) {
        check_level -= 1;
        if check_level < 2 {
            check_level = 2;
            break;
        }
        level_increase = false;
    }
    check_level -= 1;
    // `uint8 max_level = RuleI(Character, MaxExpLevel) + 1;` wraps at 256
    let mut max_level = (rules.i("Character:MaxExpLevel") + 1) as u8;
    if max_level <= 1 {
        max_level = (rules.i("Character:MaxLevel") + 1) as u8;
    }
    if c.client_max_level != 0 {
        max_level = c.client_max_level.wrapping_add(1);
    }
    let max_level = u16::from(max_level);
    if check_level > max_level {
        check_level = max_level;
        set_exp = u64::from(if rules.b("Character:KeepLevelOverMax") {
            exp_for(u16::from(c.level) + 1)
        } else {
            exp_for(max_level)
        });
    }
    let mut set_exp = set_exp as u32;
    // exp.cpp:823 `SetLevel(check_level)` runs before 848 `m_pp.exp = set_exp`: the level update packet's
    // `exp` is made from the experience the character had before this change (see `Client::set_level`)
    if c.level as u16 != check_level && check_level < max_level {
        if level_increase {
            // GAIN_LEVEL for one level, the yellow line for several; CORPSE_EXP_LOST on the first level that costs
            // experience at death (CORPSE_ITEM_LOST is for the Underfoot and earlier clients)
            if level_count == 1 {
                c.message_string_args(334, 447, &[check_level.to_string().as_bytes()]);
            } else {
                c.message(15, &format!("Welcome to level {check_level}!"));
            }
            if i32::from(check_level) == rules.i("Character:DeathExpLossLevel") {
                c.message_string(15, 1229);
            }
        }
        // the who-level appearance goes out from the caller (it needs the entity list)
        c.set_level(check_level as u8, false, exp_for, data, rules);
    }
    // exp.cpp:832: at the top level the experience stops at the next level's
    if c.level as u16 == max_level - 1 {
        set_exp = set_exp.min(exp_for(max_level));
    }
    c.pp.exp = set_exp;
    if c.level >= 51 {
        c.send_aa_stats(required);
    } else {
        // turn off AA exp if they drop below 51
        c.epp.perAA = 0;
    }
    send_exp_bar(c, m, rules);
    // [GM] You have gained %1 AXP and %2 EXP (%3).
    if c.admin >= crate::chat::STATUS_GM_ADMIN && c.pp.gm != 0 {
        let (aa, exp) = (c.pp.expAA, c.pp.exp);
        let (aa, exp, next) = (
            aa.to_string(),
            exp.to_string(),
            exp_for(u16::from(c.level) + 1).to_string(),
        );
        c.message_string_args(334, 1002, &[aa.as_bytes(), exp.as_bytes(), next.as_bytes()]);
    }
}

pub(crate) fn send_exp_bar(
    c: &mut crate::client::Client,
    m: &eq_formulas::mob::Mob,
    rules: &crate::rules::Rules,
) {
    let r = &rules.formula;
    let floor = rules.f().exp_for_level(m, r, u16::from(c.level));
    let next = rules.f().exp_for_level(m, r, u16::from(c.level) + 1);
    if next != floor && next != u32::MAX && floor != u32::MAX {
        // exp.cpp:864: float, not clamped to the level (below it `as u32` gives 0, as C++ does on arm64)
        let exp =
            (330.0 * ((c.pp.exp as f32 - floor as f32) / (next as f32 - floor as f32))) as u32;
        c.queue(
            OP_ExpUpdate,
            pod::to_vec(&ExpUpdate_Struct { exp, aaxp: 0 }),
        );
    }
}

// The side effects of `Mob::CommonDamage`, kept out of `apply_damage` (a deep async frame on the cast and melee
// paths: what is inlined there sits on the stack of every hit).
impl Server {
    /// Mob::CommonDamage: an invulnerable NPC (a script's SetInvul) or a mob under Divine Aura takes nothing, and
    /// the hit goes on as an invulnerable one (-5, the client prints its line); Cazic Touch and the spells that may
    /// be cast while not standing pass.
    #[inline(never)]
    pub(crate) fn invulnerable_hit(
        &self,
        target: u16,
        hit: &DamageHitInfo,
        spell: Option<(u16, bool)>,
    ) -> Option<DamageHitInfo> {
        let ignore_invul = spell.is_some_and(|(id, _)| {
            id == 982 || self.spells.get(id).is_some_and(|e| e.cast_not_standing)
        });
        let invulnerable = self
            .entity
            .npcs
            .get(&target)
            .is_some_and(|n| n.invulnerable)
            || self
                .entity
                .mob_ref(target)
                .is_some_and(|m| m.buffs.divine_aura);
        (!ignore_invul && hit.damage_done > 0 && invulnerable).then(|| DamageHitInfo {
            damage_done: eq_formulas::combat::DMG_INVULNERABLE,
            ..hit.clone()
        })
    }

    /// Mob::CommonDamage: a melee hit breaks a player's invisibility, and a hit ends the sneaking of a player on
    /// either side.
    #[inline(never)]
    fn damage_breaks_invis_and_sneak(&mut self, source: u16, target: u16, melee: bool) {
        if melee && self.entity.clients.contains_key(&target) {
            self.common_break_invisible(target);
        }
        for id in [target, source] {
            if let Some(c) = self.entity.clients.get_mut(&id)
                && c.combat.sneaking
            {
                c.combat.sneaking = false;
                self.send_appearance(id, crate::combat::APPEARANCE_SNEAK, 0, true);
            }
        }
    }

    /// Mob::CommonDamage: a mezzed mob hit by somebody wakes up ("%1 has been awakened by %2." to the players
    /// near it, Chat::SpellWornOff) and the mez fades.
    #[inline(never)]
    fn damage_wakes_mez(&mut self, source: u16, target: u16, at: [f32; 4]) {
        const SPELL_WORN_OFF: u32 = 284;
        const HAS_BEEN_AWAKENED: u32 = 9037;
        if source == 0
            || self.entity.mob_ref(source).is_none()
            || !self.entity.mob_ref(target).is_some_and(|m| m.buffs.mezzed)
        {
            return;
        }
        let (tn, sn) = (self.clean_name(target), self.clean_name(source));
        let range = self.rules.i("Range:SpellMessages") as f32;
        for c in self.entity.clients.values_mut() {
            let d2: f32 = (0..3).map(|k| (c.position[k] - at[k]).powi(2)).sum();
            if c.id != target && d2 <= range * range {
                c.message_string_args(SPELL_WORN_OFF, HAS_BEEN_AWAKENED, &[&tn, &sn]);
            }
        }
        self.buff_fade_by_effect(target, 31, None);
    }
}

#[cfg(test)]
mod tests {
    /// `Client::SetEXP` tells a GM the experience numbers from status 100 (exp.cpp:869, `AccountStatus::GMAdmin`).
    /// Before, from 200.
    #[test]
    fn a_gm_from_status_100_hears_the_experience_numbers() {
        let (mut s, id, _npc) = crate::spell_effects::tests::zone_fixture();
        for (admin, told) in [(80, false), (100, true)] {
            let c = s.entity.clients.get_mut(&id).unwrap();
            let m = crate::combat::client_mob(c, &s.combat_data, &s.rules);
            let floor = s
                .rules
                .f()
                .exp_for_level(&m, &s.rules.formula, u16::from(c.level));
            (c.admin, c.pp.gm) = (admin, 1);
            c.outbox.clear();
            super::set_exp(
                c,
                &s.combat_data,
                &s.rules,
                u64::from(floor),
                super::EXP_SOURCE_GM,
            );
            let said = c
                .outbox
                .iter()
                .any(|(op, _)| *op == eq_rof2::ops::OP_FormattedMessage);
            assert_eq!(said, told, "status {admin}");
        }
    }

    /// `Client::SetEXP` (exp.cpp:856-866) does not clamp the bar to the level: experience past the next level's gives more
    /// than 330. Before, it was cut to 330.
    #[test]
    fn the_exp_bar_is_not_clamped_to_the_level() {
        let (mut s, id, _npc) = crate::spell_effects::tests::zone_fixture();
        let data = &s.combat_data;
        let c = &s.entity.clients[&id];
        let m = crate::combat::client_mob(c, data, &s.rules);
        let (f, r) = (s.rules.f(), s.rules.formula_rules());
        let floor = f.exp_for_level(&m, r, u16::from(c.level));
        let next = f.exp_for_level(&m, r, u16::from(c.level) + 1);
        let rules = s.rules.clone();
        let c = s.entity.clients.get_mut(&id).unwrap();
        c.pp.exp = next + (next - floor);
        c.outbox.clear();
        super::send_exp_bar(c, &m, &rules);
        let bar = u32::from_le_bytes(c.outbox[0].1[..4].try_into().unwrap());
        assert_eq!(bar, 660);
    }

    use super::*;
    use eq_formulas::{Formulas, Vanilla};

    #[test]
    fn an_npc_corpse_is_named_with_its_entity_id() {
        let mut n = Npc::new(
            std::sync::Arc::new(crate::npc_types::NpcType::default()),
            0,
            [0.0; 4],
            None,
        );
        n.name = b"a_rat003".to_vec();
        n.id = 16;
        let p = rename_packet(&n);
        assert!(p[..20].starts_with(b"a_rat's_corpse16\0"));
        assert!(p[64..].starts_with(b"a_rat's_corpse16\0"));
        assert!(p[128..].starts_with(b"a_rat`s_corpse16\0"));
    }

    #[test]
    fn ordinary_melee_death_fields_match_upstream() {
        let hit = DamageHitInfo {
            skill: eq_formulas::mob::skill::ONE_HAND_PIERCING,
            damage_done: 17,
            ..Default::default()
        };
        let packet = death_packet(32, 55, 2, &hit, None, None);
        let (fields, remainder) = packet.as_chunks::<4>();
        assert!(remainder.is_empty());
        let fields: Vec<_> = fields.iter().copied().map(u32::from_le_bytes).collect();
        assert_eq!(fields, [32, 55, 32, 2, u32::MAX, 36, 17, 0]);
    }

    /// `SpecialAbility::RangedAttackImmunity` (46): an arrow or a thrown weapon takes nothing from the NPC and
    /// the damage packet says invulnerable (-5); a sword and an NPC without the ability are as before.
    #[tokio::test]
    async fn an_npc_immune_to_ranged_attacks_takes_nothing_from_an_arrow() {
        let (mut s, client, npc) = crate::spell_effects::tests::zone_fixture();
        let hp = |s: &Server| s.entity.npcs[&npc].current_hp;
        let full = hp(&s);
        let hit = |skill| DamageHitInfo {
            damage_done: 10,
            skill,
            ..Default::default()
        };
        s.apply_damage(client, npc, &hit(7), None, false).await;
        assert_eq!(hp(&s), full - 10, "an arrow without the ability");
        s.entity.npcs.get_mut(&npc).unwrap().ai.special[46] = 1;
        s.entity.clients.get_mut(&client).unwrap().outbox.clear();
        for skill in [7, 51] {
            s.apply_damage(client, npc, &hit(skill), None, false).await;
        }
        assert_eq!(hp(&s), full - 10, "archery and throwing");
        // CombatDamage_Struct: target u16, source u16, type u8, spell u16, damage i32
        let shown: Vec<i32> = s.entity.clients[&client]
            .outbox
            .iter()
            .filter(|(o, _)| *o == OP_Damage)
            .map(|(_, b)| i32::from_le_bytes([b[7], b[8], b[9], b[10]]))
            .collect();
        assert_eq!(shown, [-5, -5]);
        s.apply_damage(client, npc, &hit(1), None, false).await;
        assert_eq!(hp(&s), full - 20, "a sword");
    }

    /// `Mob::CommonDamage` (attack.cpp:4489): "let regen handle buff tics unless this tic killed us". The damage of a buff
    /// tic sends the client no OP_HPUpdate at once (before, it did); the update still waits for the timer, which sends
    /// the own HP as it has changed since the last one. A direct hit sends it at once.
    #[tokio::test]
    async fn a_buff_tics_damage_sends_the_client_its_hp_later_by_the_timer() {
        let (mut s, client, npc) = crate::spell_effects::tests::zone_fixture();
        let hp_updates = |s: &mut Server| -> usize {
            std::mem::take(&mut s.entity.clients.get_mut(&client).unwrap().outbox)
                .iter()
                .filter(|(o, _)| *o == eq_rof2::ops::OP_HPUpdate)
                .count()
        };
        {
            let c = s.entity.clients.get_mut(&client).unwrap();
            c.max_hp = 100;
            c.set_combat_hp(100);
            c.send_hp_update(true);
        }
        hp_updates(&mut s);
        // a tic of a DoT
        s.apply_spell_damage(npc, client, 10, 777, true).await;
        assert_eq!(hp_updates(&mut s), 0, "no update for a buff tic");
        assert_eq!(s.entity.clients[&client].combat_hp(), 90);
        // what the 2 s timer does in `Client::Process`: the own HP, as it differs from the last one sent
        s.entity
            .clients
            .get_mut(&client)
            .unwrap()
            .send_hp_update(false);
        assert_eq!(hp_updates(&mut s), 1, "the timer sends it");
        // a direct spell hit, not a tic: at once
        s.apply_spell_damage(npc, client, 10, 777, false).await;
        assert_eq!(hp_updates(&mut s), 1, "a direct hit sends it at once");
    }

    /// `Mob::CommonDamage` of an NPC whose percent changed: `SendHPUpdate(true)` at once, a buff tic's damage too: a pet's owner
    /// gets its health (mob.cpp:1588-1600), though it does not target the pet. Before, only whoever targeted the NPC did.
    #[tokio::test]
    async fn damage_to_a_pet_tells_its_owner_its_health_even_on_a_tic() {
        let (mut s, owner, pet) = crate::spell_effects::tests::zone_fixture();
        s.entity.npcs.get_mut(&pet).unwrap().pet = Some(crate::pets::PetState::new(
            owner,
            b"Owner".to_vec(),
            crate::pets::pet_type::NORMAL,
            0,
            0,
        ));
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
        s.cl(owner).unwrap().outbox.clear();
        s.apply_spell_damage(0, pet, 10, 777, true).await;
        assert_eq!(health(&mut s), 1, "a tic's damage: the owner is told");
        s.apply_spell_damage(0, pet, 10, 777, false).await;
        assert_eq!(health(&mut s), 1, "a direct hit");
    }

    /// `Mob::SendHPUpdate()` without force (the heal, the regen tic of `NPC::Process`): a pet's owner is told when the percent
    /// changed and not again while it has not.
    #[tokio::test]
    async fn an_unforced_npc_hp_update_tells_the_owner_only_when_the_percent_changed() {
        let (mut s, owner, pet) = crate::spell_effects::tests::zone_fixture();
        s.entity.npcs.get_mut(&pet).unwrap().pet = Some(crate::pets::PetState::new(
            owner,
            b"Owner".to_vec(),
            crate::pets::pet_type::NORMAL,
            0,
            0,
        ));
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
        s.entity.npcs.get_mut(&pet).unwrap().current_hp = 60;
        s.cl(owner).unwrap().outbox.clear();
        s.npc_hp_update(pet, false);
        assert_eq!(health(&mut s), 1);
        s.npc_hp_update(pet, false);
        assert_eq!(health(&mut s), 0, "the percent is the same");
        s.entity.npcs.get_mut(&pet).unwrap().current_hp = 70;
        s.npc_hp_update(pet, false);
        assert_eq!(health(&mut s), 1);
    }

    /// `Bot::Damage` ends in `SendHPUpdate()` (bot.cpp:5018-5025) and a bot's own hit sends `SendHPUpdate(true)` (attack.cpp:4489):
    /// the bot's owner (not targeting it) is told at once, by a buff tic's damage when the percent changed, and by a hit
    /// even when it did not.
    #[tokio::test]
    async fn a_bots_damage_tells_its_owner_at_once_a_tic_when_the_percent_changed() {
        use crate::bot::spawn::bot_from_data;
        use eq_db_repos::tables::bot_data::BotData;
        let (mut s, owner, _npc) = crate::spell_effects::tests::zone_fixture();
        let row = BotData {
            bot_id: 9,
            owner_id: 42,
            name: "Botty".into(),
            race: 1,
            class_: 1,
            level: 20,
            hp: 100,
            ..Default::default()
        };
        let bot = s.add_bot(bot_from_data(&row, None));
        {
            let n = s.entity.npcs.get_mut(&bot).unwrap();
            n.mob.max_hp = 10_000;
            n.mob.current_hp = 4950;
            n.bot.as_deref_mut().unwrap().owner = Some(owner);
        }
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
        s.bot_send_hp_update(bot);
        health(&mut s);
        // a tic that changes the percent (49 to 40): at once
        s.apply_spell_damage(0, bot, 900, 777, true).await;
        assert_eq!(health(&mut s), 1, "a tic, the percent changed");
        // a tic that does not (40 to 40): nothing
        s.apply_spell_damage(0, bot, 1, 777, true).await;
        assert_eq!(health(&mut s), 0, "a tic, the same percent");
        // a hit of its own: forced, the percent the same or not
        s.apply_spell_damage(0, bot, 1, 777, false).await;
        assert_eq!(health(&mut s), 1, "a hit, the same percent");
    }

    fn bot_with_owner(s: &mut Server, owner: u16, hp: i64) -> u16 {
        use crate::bot::spawn::bot_from_data;
        use eq_db_repos::tables::bot_data::BotData;
        let row = BotData {
            bot_id: 11,
            owner_id: 42,
            name: "Botty".into(),
            race: 1,
            class_: 1,
            level: 20,
            hp: 100,
            ..Default::default()
        };
        let bot = s.add_bot(bot_from_data(&row, None));
        let n = s.entity.npcs.get_mut(&bot).unwrap();
        n.mob.max_hp = 10_000;
        n.mob.current_hp = hp;
        n.bot.as_deref_mut().unwrap().owner = Some(owner);
        bot
    }

    fn owner_health(s: &mut Server, owner: u16) -> usize {
        let c = s.cl(owner).unwrap();
        let n = c
            .outbox
            .iter()
            .filter(|(op, _)| *op == eq_rof2::ops::OP_MobHealth)
            .count();
        c.outbox.clear();
        n
    }

    /// `Mob::HealDamage` ends in `SendHPUpdate()` for a bot too (it compares the bot's own last percent): its owner is told
    /// when a heal changed the percent, and not by one that did not.
    #[tokio::test]
    async fn a_healed_bot_tells_its_owner_when_the_percent_changed() {
        let (mut s, owner, _npc) = crate::spell_effects::tests::zone_fixture();
        let bot = bot_with_owner(&mut s, owner, 4950);
        s.bot_send_hp_update(bot);
        owner_health(&mut s, owner);
        s.spell_hit_points(0, bot, 900, 777, false).await;
        assert_eq!(
            owner_health(&mut s, owner),
            1,
            "a heal that changed the percent"
        );
        s.spell_hit_points(0, bot, 1, 777, false).await;
        assert_eq!(owner_health(&mut s, owner), 0, "a heal of the same percent");
    }

    /// `Merc::GetOwner()` is the owning client: the pet block of `SendHPUpdate` sends it the merc's health (mob.cpp:1603).
    #[tokio::test]
    async fn a_mercs_owner_is_told_its_health() {
        let (mut s, owner, npc) = crate::spell_effects::tests::zone_fixture();
        {
            let n = s.entity.npcs.get_mut(&npc).unwrap();
            n.merc = Some(Box::new(crate::merc::MercState {
                owner,
                ..Default::default()
            }));
            n.max_hp = 1000;
            n.current_hp = 500;
        }
        owner_health(&mut s, owner);
        s.merc_send_hp_update(npc);
        assert_eq!(
            owner_health(&mut s, owner),
            1,
            "the owner, not targeting it"
        );
        s.merc_send_hp_update(npc);
        assert_eq!(owner_health(&mut s, owner), 0, "the percent is the same");
    }

    /// A merc has one `last_hp_percent` in the C++: damage sends `SendHPUpdate(true)`, and the timer's unforced call afterwards
    /// (merc.cpp:908-910) says nothing as the percent is the same. Before, the merc's own copy was not set by the damage.
    #[tokio::test]
    async fn a_mercs_timer_update_after_damage_sends_nothing() {
        let (mut s, owner, npc) = crate::spell_effects::tests::zone_fixture();
        {
            let n = s.entity.npcs.get_mut(&npc).unwrap();
            n.merc = Some(Box::new(crate::merc::MercState {
                owner,
                ..Default::default()
            }));
            n.max_hp = 1000;
            n.current_hp = 1000;
        }
        s.merc_send_hp_update(npc);
        owner_health(&mut s, owner);
        s.apply_spell_damage(0, npc, 100, 777, false).await;
        assert_eq!(owner_health(&mut s, owner), 1, "the damage tells the owner");
        s.merc_send_hp_update(npc);
        assert_eq!(
            owner_health(&mut s, owner),
            0,
            "the timer at the same percent"
        );
    }

    /// SE_Duration_HP_Pct of a buff (spell_effects.cpp:4189): `Damage(this, amt, 0, SkillEvocation, false)` is not a tic, so
    /// the client's own HP update goes out with it. Before, it waited for the timer.
    #[tokio::test]
    async fn the_percent_damage_of_a_buff_sends_the_hp_update_at_once() {
        let (mut s, client, _npc) = crate::spell_effects::tests::zone_fixture();
        {
            let c = s.entity.clients.get_mut(&client).unwrap();
            c.max_hp = 100;
            c.set_combat_hp(100);
            c.send_hp_update(true);
        }
        let mut sp = crate::spell_effects::tests::spell(110, 524, -10, 100, false);
        sp.formula.target_type = 6;
        s.spells.insert_for_test(sp.clone());
        let mob = s.spell_mob(client).unwrap();
        s.land_spell(client, client, &mob, &sp).await;
        s.entity.clients.get_mut(&client).unwrap().outbox.clear();
        crate::timer::set_for_test(6001);
        s.process_spell_ticks().await;
        let sent = s.entity.clients[&client]
            .outbox
            .iter()
            .filter(|(op, _)| *op == eq_rof2::ops::OP_HPUpdate)
            .count();
        assert!(s.entity.clients[&client].combat_hp() < 100);
        assert_eq!(sent, 1);
    }

    /// `Mob::CommonDamage`: a hit on an invulnerable NPC (SetInvul) or one under Divine Aura does nothing, and the
    /// attacker is shown the invulnerable hit (-5).
    #[tokio::test]
    async fn a_hit_on_an_invulnerable_mob_shows_as_one() {
        let (mut s, client, npc) = crate::spell_effects::tests::zone_fixture();
        let full = s.entity.npcs[&npc].current_hp;
        let hit = DamageHitInfo {
            damage_done: 10,
            skill: 1,
            ..Default::default()
        };
        let shown = |s: &Server| -> Vec<i32> {
            s.entity.clients[&client]
                .outbox
                .iter()
                .filter(|(o, _)| *o == OP_Damage)
                .map(|(_, b)| i32::from_le_bytes([b[7], b[8], b[9], b[10]]))
                .collect()
        };
        s.entity.npcs.get_mut(&npc).unwrap().invulnerable = true;
        s.entity.clients.get_mut(&client).unwrap().outbox.clear();
        s.apply_damage(client, npc, &hit, None, false).await;
        assert_eq!(s.entity.npcs[&npc].current_hp, full);
        assert_eq!(shown(&s), [-5]);
        let n = s.entity.npcs.get_mut(&npc).unwrap();
        n.invulnerable = false;
        n.buffs.divine_aura = true;
        s.entity.clients.get_mut(&client).unwrap().outbox.clear();
        s.apply_damage(client, npc, &hit, None, false).await;
        assert_eq!(s.entity.npcs[&npc].current_hp, full);
        assert_eq!(shown(&s), [-5]);
    }

    /// `Mob::CommonDamage`: a hit wakes a mezzed NPC (the mez buff fades, "%1 has been awakened by %2." to the
    /// players near it) and ends the attacker's sneaking.
    #[tokio::test]
    async fn a_hit_wakes_a_mezzed_npc_and_ends_sneaking() {
        let (mut s, client, npc) = crate::spell_effects::tests::zone_fixture();
        let mut mez = crate::spell_effects::tests::spell(352, 31, 60, 10, true);
        mez.formula.no_resist = 1;
        mez.formula.max_value[0] = 60;
        s.spells.insert_for_test(mez.clone());
        let m = s.spell_mob(client).unwrap();
        s.land_spell(client, npc, &m, &mez).await;
        assert!(s.entity.npcs[&npc].buffs.mezzed, "mezzed");
        s.entity.clients.get_mut(&client).unwrap().combat.sneaking = true;
        s.entity.clients.get_mut(&client).unwrap().outbox.clear();
        let hit = DamageHitInfo {
            damage_done: 5,
            skill: 1,
            ..Default::default()
        };
        s.apply_damage(client, npc, &hit, None, false).await;
        assert!(!s.entity.npcs[&npc].buffs.mezzed, "awake");
        let c = &s.entity.clients[&client];
        assert!(!c.combat.sneaking);
        let awakened = c.outbox.iter().any(|(o, p)| {
            *o == OP_FormattedMessage
                && p.len() > 12
                && u32::from_le_bytes(p[4..8].try_into().unwrap()) == 9037
        });
        assert!(awakened);
        // BuffFadeBySlot SE_Mez: the Standing animation (14, 100) unfreezes it
        let standing = c.outbox.iter().any(|(o, p)| {
            *o == OP_SpawnAppearance
                && p.len() >= 8
                && u16::from_le_bytes([p[0], p[1]]) == npc
                && u16::from_le_bytes([p[2], p[3]]) == 14
                && u32::from_le_bytes(p[4..8].try_into().unwrap()) == 100
        });
        assert!(standing);
    }

    /// The kill belongs to the party with the most damage together: two grouped players with 30 each
    /// beat a lone player with 40 (before: the lone player, the single highest entry), and a raid's
    /// members count together the same way.
    #[test]
    fn the_kill_belongs_to_the_party_with_the_most_damage_together() {
        use crate::client::{Client, ClientState, ConnState};
        use crate::groups::{Group, GroupMember};
        let (mut s, _) = crate::itest::server(
            0,
            crate::itest::dead_db(),
            vec![crate::itest::test_zone_row()],
        );
        let mut ids = vec![];
        for name in ["Lone", "Bee", "Cee", "Dee"] {
            let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
            c.client_state = ClientState::Connected;
            c.conn_state = ConnState::ClientConnectFinished;
            c.name = name.as_bytes().to_vec();
            c.character_id = ids.len() as u32 + 1;
            ids.push(s.entity.add_client(c));
        }
        let (lone, bee, cee, dee) = (ids[0], ids[1], ids[2], ids[3]);
        let mut hate = crate::hate_list::HateList::default();
        hate.add(bee, 1, 30);
        hate.add(lone, 1, 40);
        hate.add(cee, 1, 30);
        // nobody grouped: the highest entry
        assert_eq!(s.hate_damage_top(&hate), Some(lone));
        let mut g = Group::new(1, "Bee".into());
        for (i, n) in ["Bee", "Cee", "Away"].iter().enumerate() {
            g.members.push(GroupMember {
                name: (*n).into(),
                character_id: i as u32 + 2,
                is_merc: false,
                roles: 0,
            });
        }
        s.groups.groups.insert(1, g);
        // 60 together: the later of the two entries (>=)
        assert_eq!(s.hate_damage_top(&hate), Some(cee));
        // the lone player out-damages the group
        hate.add(lone, 0, 21);
        assert_eq!(s.hate_damage_top(&hate), Some(lone));
        // in a raid with a member who did 1 more: 62 against 60
        let mut r = crate::raids::Raid::new(7, "Lone");
        for n in ["Lone", "Dee"] {
            r.members.push(crate::raids::RaidMember {
                name: n.into(),
                ..Default::default()
            });
        }
        s.raids.raids.insert(7, r);
        hate.add(lone, 0, -21);
        hate.add(dee, 1, 22);
        assert_eq!(s.hate_damage_top(&hate), Some(dee));
    }

    /// `GetDamageTopOnHateList` with a bot in the group: the group's total counts the bot's damage too
    /// (`GetTotalGroupDamage`), and of equal totals the later entry wins, so a bot later on the list takes the kill
    /// and the kill is credited through `exp_credit_of` (the bot's owner, while the bot is in its group).
    #[test]
    fn a_bot_counts_in_its_groups_damage_and_can_take_the_kill() {
        use crate::client::{Client, ClientState, ConnState};
        use crate::groups::{Group, GroupMember};
        let (mut s, _) = crate::itest::server(
            0,
            crate::itest::dead_db(),
            vec![crate::itest::test_zone_row()],
        );
        let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
        c.client_state = ClientState::Connected;
        c.conn_state = ConnState::ClientConnectFinished;
        c.name = b"Owner".to_vec();
        let owner = s.entity.add_client(c);
        let row = eq_db_repos::tables::bot_data::BotData {
            bot_id: 7,
            owner_id: 1,
            name: "Botty".into(),
            race: 1,
            class_: 1,
            level: 10,
            ..Default::default()
        };
        let bot = s.add_bot(crate::bot::spawn::bot_from_data(&row, None));
        let mut g = Group::new(1, "Owner".into());
        for (i, n) in ["Owner", "Botty"].iter().enumerate() {
            g.members.push(GroupMember {
                name: (*n).into(),
                character_id: i as u32,
                is_merc: false,
                roles: 0,
            });
        }
        s.groups.groups.insert(1, g);
        let mut hate = crate::hate_list::HateList::default();
        hate.add(owner, 1, 10);
        hate.add(bot, 1, 5);
        // 15 together for each: the later entry, the bot
        assert_eq!(s.hate_damage_top(&hate), Some(bot));
        // the bot first: the client
        let mut hate = crate::hate_list::HateList::default();
        hate.add(bot, 1, 5);
        hate.add(owner, 1, 10);
        assert_eq!(s.hate_damage_top(&hate), Some(owner));
        // the kill of the bot goes to its owner while the bot is in its group, to nobody when it is not
        s.rules.set("Bots:Enabled", "true");
        s.entity
            .npcs
            .get_mut(&bot)
            .unwrap()
            .bot
            .as_deref_mut()
            .unwrap()
            .owner = Some(owner);
        assert_eq!(s.exp_credit_of(bot), owner);
        s.groups.groups.clear();
        assert_eq!(s.exp_credit_of(bot), 0);
    }

    /// `NPC::Death` with `NPC:EnableMeritBasedFaction`: `SetFactionLevel` for every member of the killer's group
    /// (attack.cpp:2735), not only the killer. Before, only the killer got the faction hits.
    #[tokio::test]
    async fn merit_based_faction_reaches_the_killers_group() {
        use crate::client::{Client, ClientState, ConnState};
        use crate::groups::{Group, GroupMember};
        use crate::itest::{dead_db, server, test_zone_row};
        use crate::npc_types::NpcType;
        use std::sync::Arc;

        let (mut s, _) = server(0, dead_db(), vec![test_zone_row()]);
        s.rules.set("NPC:EnableMeritBasedFaction", "true");
        s.zone = Some(crate::zone::Zone::new(
            &s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0,
        ));
        let mut ids = vec![];
        for (i, name) in ["Kil", "Mate"].iter().enumerate() {
            let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
            c.client_state = ClientState::Connected;
            c.conn_state = ConnState::ClientConnectFinished;
            c.name = name.as_bytes().to_vec();
            c.character_id = i as u32 + 1;
            ids.push(s.entity.add_client(c));
        }
        let mut g = Group::new(1, "Kil".into());
        for (i, n) in ["Kil", "Mate"].iter().enumerate() {
            g.members.push(GroupMember {
                name: (*n).into(),
                character_id: i as u32 + 1,
                is_merc: false,
                roles: 0,
            });
        }
        s.groups.groups.insert(1, g);
        let cd = Arc::make_mut(&mut s.combat_data);
        cd.factions.insert(
            291,
            eq_formulas::faction::Faction {
                base: 0,
                min: -2000,
                max: 2000,
                mods: Default::default(),
            },
        );
        cd.npc_faction_entries.insert(
            5,
            vec![
                eq_db_repos::tables::npc_faction_entries::NpcFactionEntries {
                    npc_faction_id: 5,
                    faction_id: 291,
                    value: -10,
                    npc_value: 0,
                    temp: 0,
                },
            ],
        );
        let mut t = NpcType::default();
        t.combat.faction = 5;
        let mut npc = Npc::new(Arc::new(t), 0, [0.0; 4], None);
        npc.id = 2000;
        npc.combat.hate.add(ids[0], 10, 10);
        s.entity.npcs.insert(2000, npc);
        let hit = DamageHitInfo {
            damage_done: 1_000_000,
            ..Default::default()
        };
        s.apply_melee_damage(ids[0], 2000, &hit).await;
        let mate = &s.entity.clients[&ids[1]];
        let name = b"Faction291";
        assert!(
            mate.outbox
                .iter()
                .any(|(_, b)| b.windows(name.len()).any(|w| w == name)),
            "the group mate hears of the faction hit"
        );
    }

    /// `NPC::Death` (attack.cpp:2657): the faction hits of a kill are skipped for a charmed NPC (`!IsCharmed()`).
    /// Before, killing a charmed NPC gave the faction hits of its kind.
    #[tokio::test]
    async fn a_charmed_npc_gives_no_faction_hits() {
        use crate::client::{Client, ClientState, ConnState};
        use crate::itest::{dead_db, server, test_zone_row};
        use crate::npc_types::NpcType;
        use std::sync::Arc;

        let mut heard = vec![];
        for charmed in [false, true] {
            let (mut s, _) = server(0, dead_db(), vec![test_zone_row()]);
            s.zone = Some(crate::zone::Zone::new(
                &s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0,
            ));
            let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
            c.client_state = ClientState::Connected;
            c.conn_state = ConnState::ClientConnectFinished;
            c.name = b"Kil".to_vec();
            c.character_id = 1;
            let id = s.entity.add_client(c);
            let cd = Arc::make_mut(&mut s.combat_data);
            cd.factions.insert(
                291,
                eq_formulas::faction::Faction {
                    base: 0,
                    min: -2000,
                    max: 2000,
                    mods: Default::default(),
                },
            );
            cd.npc_faction_entries.insert(
                5,
                vec![
                    eq_db_repos::tables::npc_faction_entries::NpcFactionEntries {
                        npc_faction_id: 5,
                        faction_id: 291,
                        value: -10,
                        npc_value: 0,
                        temp: 0,
                    },
                ],
            );
            let mut t = NpcType::default();
            t.combat.faction = 5;
            let mut npc = Npc::new(Arc::new(t), 0, [0.0; 4], None);
            npc.id = 2000;
            npc.combat.hate.add(id, 10, 10);
            if charmed {
                npc.pet = Some(crate::pets::PetState::new(
                    id,
                    "Kil".into(),
                    crate::pets::pet_type::CHARMED,
                    0,
                    0,
                ));
            }
            s.entity.npcs.insert(2000, npc);
            let hit = DamageHitInfo {
                damage_done: 1_000_000,
                ..Default::default()
            };
            s.apply_melee_damage(id, 2000, &hit).await;
            let name = b"Faction291";
            heard.push(
                s.entity.clients[&id]
                    .outbox
                    .iter()
                    .any(|(_, b)| b.windows(name.len()).any(|w| w == name)),
            );
        }
        assert_eq!(heard, [true, false]);
    }

    #[tokio::test]
    async fn client_death_stops_combat_and_sends_bind_transfer() {
        use crate::client::{Client, ClientState, ConnState};
        use crate::itest::{dead_db, server, test_zone_row};
        use crate::npc_types::NpcType;
        use std::sync::Arc;

        let (mut s, _) = server(0, dead_db(), vec![test_zone_row()]);
        let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
        c.client_state = ClientState::Connected;
        c.conn_state = ConnState::ClientConnectFinished;
        c.current_hp = 5;
        c.pp.binds[0].zone_id = 2;
        c.pp.binds[0].x = 10.0;
        c.combat.auto_attack = true;
        c.combat.target = Some(2);
        let client = s.entity.add_client(c);
        let mut npc = Npc::new(Arc::new(NpcType::default()), 0, [0.0; 4], None);
        npc.id = 2;
        npc.combat.hate.add(client, 10, 0);
        npc.combat.target = Some(client);
        s.entity.npcs.insert(2, npc);

        for (damage_done, remaining) in [(5, 0), (1, -1), (9, -10)] {
            let hit = DamageHitInfo {
                damage_done,
                ..Default::default()
            };
            s.apply_melee_damage(2, client, &hit).await;
            let c = &s.entity.clients[&client];
            assert_eq!(c.combat_hp(), remaining);
            assert!(!c.combat.dead);
            assert!(s.entity.npcs[&2].combat.hate.contains(client));
        }
        let hit = DamageHitInfo {
            damage_done: 1,
            ..Default::default()
        };
        s.apply_melee_damage(2, client, &hit).await;
        let c = &s.entity.clients[&client];
        assert_eq!(c.combat_hp(), -500);
        assert!(c.combat.dead && !c.combat.auto_attack);
        assert_eq!(c.combat.target, None);
        assert_eq!(c.position[0], 10.0);
        assert_eq!(s.entity.npcs[&2].combat.hate.target(), None);
        // the NPC that hit the player counts it in at once (OP_RestState 1, before the death: hate_list.cpp:250,
        // client.cpp:5408) and out when the player leaves its hate list (OP_RestState 0 and the rest timer)
        let rest: Vec<_> = c
            .outbox
            .iter()
            .filter(|(op, _)| *op == OP_RestState)
            .collect();
        assert_eq!(
            rest.len(),
            2,
            "{:?}",
            c.outbox.iter().map(|(o, _)| *o).collect::<Vec<_>>()
        );
        assert_eq!(rest[0].1, vec![1u8]);
        assert_eq!((rest[1].1.len(), rest[1].1[0]), (5, 0));
        let ops: Vec<_> = c
            .outbox
            .iter()
            .map(|&(op, _)| op)
            .filter(|op| *op != OP_RestState)
            .collect();
        assert!(ops.ends_with(&[OP_BecomeCorpse, OP_Death, OP_ZonePlayerToBind]));
        // the packet carries the bind point (x, y, z, heading) like ZonePC's
        let (_, body) = c
            .outbox
            .iter()
            .rfind(|(op, _)| *op == OP_ZonePlayerToBind)
            .unwrap();
        assert_eq!(body[4..8], 10.0f32.to_le_bytes());
        assert_eq!(body[8..12], 0.0f32.to_le_bytes());
    }

    /// `Client::Death`: a client that became an NPC (`IsBecomeNPC`) loses no experience when killed, any other
    /// player does. Before, it lost it too.
    #[tokio::test]
    async fn a_become_npc_client_loses_no_experience_at_death() {
        use crate::client::{Client, ClientState, ConnState};
        use crate::itest::{dead_db, server, test_zone_row};
        use crate::npc_types::NpcType;
        use std::sync::Arc;

        let mut left = vec![];
        for npc_cap in [None, Some(30)] {
            let (mut s, _) = server(0, dead_db(), vec![test_zone_row()]);
            let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
            c.client_state = ClientState::Connected;
            c.conn_state = ConnState::ClientConnectFinished;
            c.level = 20;
            c.pp.level = 20;
            c.class_ = 1;
            c.pp.race = 1;
            c.current_hp = 1;
            c.become_npc = npc_cap;
            c.pp.binds[0].zone_id = 2;
            let m = crate::combat::client_mob(&c, &s.combat_data, &s.rules);
            c.pp.exp = s.rules.f().exp_for_level(&m, &s.rules.formula, 20) + 200_000;
            let client = s.entity.add_client(c);
            let mut npc = Npc::new(Arc::new(NpcType::default()), 0, [0.0; 4], None);
            npc.id = 2;
            s.entity.npcs.insert(2, npc);
            let hit = DamageHitInfo {
                damage_done: 50,
                ..Default::default()
            };
            s.apply_melee_damage(2, client, &hit).await;
            let after = s.entity.clients.values().next().unwrap().pp.exp;
            left.push(after);
        }
        let (plain, kept) = (left[0], left[1]);
        assert!(plain < kept, "{plain} vs {kept}");
    }

    /// A death that leaves a corpse gives the client a new entity id (the corpse keeps the old one). What
    /// the zone keeps for the client by id goes with it: its quest entity variables, its last proximity
    /// place and its AFK state.
    #[tokio::test]
    async fn what_is_kept_by_entity_id_follows_a_client_through_its_death() {
        use crate::client::{Client, ClientState, ConnState};
        use crate::itest::{dead_db, server, test_zone_row};
        use crate::npc_types::NpcType;
        use std::sync::Arc;

        let (mut s, _) = server(0, dead_db(), vec![test_zone_row()]);
        s.rules.set("Character:LeaveNakedCorpses", "true");
        s.rules.set("Character:EnableAutoAFK", "true");
        let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
        c.client_state = ClientState::Connected;
        c.conn_state = ConnState::ClientConnectFinished;
        c.character_id = 9;
        c.current_hp = 1;
        let old = s.entity.add_client(c);
        let mut npc = Npc::new(Arc::new(NpcType::default()), 0, [0.0; 4], None);
        npc.id = 900;
        s.entity.npcs.insert(900, npc);
        s.quest_prox
            .npc_vars
            .insert((old, "flag".into()), "set".into());
        s.quest_prox
            .npc_vars
            .insert((900, "flag".into()), "npc".into());
        s.quest_proximity_update(old, [1.0, 2.0, 3.0]);
        // (the /afk toggle is throttled to one in 250 ms)
        crate::timer::set_for_test(10_000);
        s.reset_afk_timer(old);
        crate::timer::set_for_test(11_000);
        s.afk_appearance(old, 1);
        assert!(s.entity.clients[&old].is_afk);

        let hit = DamageHitInfo {
            damage_done: 5000,
            ..Default::default()
        };
        s.apply_melee_damage(900, old, &hit).await;
        assert!(
            !s.entity.clients.contains_key(&old),
            "the corpse keeps the id"
        );
        let new = *s.entity.clients.keys().next().unwrap();
        assert!(s.entity.clients[&new].combat.dead);
        let var = |s: &Server, id: u16| {
            s.quest_prox
                .npc_vars
                .get(&(id, "flag".to_string()))
                .cloned()
        };
        assert_eq!(var(&s, new).as_deref(), Some("set"));
        assert_eq!(var(&s, old), None, "the corpse starts with no variables");
        assert_eq!(var(&s, 900).as_deref(), Some("npc"));
        assert!(s.afk.states.contains_key(&new) && !s.afk.states.contains_key(&old));
        // the /afk toggle of the client still finds its state: off again
        crate::timer::set_for_test(12_000);
        s.afk_appearance(new, 0);
        assert!(!s.entity.clients[&new].is_afk);
    }

    #[tokio::test]
    async fn client_died_hook_sees_the_player_and_the_killer() {
        use crate::client::{Client, ClientState, ConnState};
        use crate::itest::{dead_db, server, test_zone_row};
        use crate::npc_types::NpcType;
        use std::sync::{Arc, Mutex};

        struct Seen(Mutex<Vec<(u16, Option<u16>)>>);
        impl crate::hooks::ZoneHooks for Seen {
            fn client_died<'a>(
                &'a self,
                _z: &'a mut Server,
                client: u16,
                killer: Option<u16>,
            ) -> crate::hooks::Fut<'a, bool> {
                self.0.lock().unwrap().push((client, killer));
                Box::pin(async { true })
            }
        }
        let seen = Arc::new(Seen(Mutex::new(vec![])));
        let (mut s, _) = server(0, dead_db(), vec![test_zone_row()]);
        s.hooks = seen.clone();
        let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
        c.client_state = ClientState::Connected;
        c.conn_state = ConnState::ClientConnectFinished;
        c.current_hp = 1;
        let client = s.entity.add_client(c);
        let mut npc = Npc::new(Arc::new(NpcType::default()), 0, [0.0; 4], None);
        npc.id = 2;
        s.entity.npcs.insert(2, npc);
        let hit = DamageHitInfo {
            damage_done: 600,
            ..Default::default()
        };
        s.apply_melee_damage(2, client, &hit).await;
        assert_eq!(*seen.0.lock().unwrap(), vec![(client, Some(2))]);
        // the hook took the death over: no respawn to the bind point
        assert!(
            s.entity.clients[&client]
                .outbox
                .iter()
                .all(|&(op, _)| op != OP_ZonePlayerToBind)
        );
    }

    /// `NPC::Death` (the XP path): the killer's `TrySpellOnKill` runs after a solo award only for a kill that is not
    /// gray, and not for a player's pet that died. Before, a gray kill and a pet's death ran it too.
    #[tokio::test]
    async fn a_gray_solo_kill_has_no_kill_shot_of_its_own() {
        use crate::client::Client;
        use crate::itest::{dead_db, server, test_zone_row};
        use crate::npc_types::NpcType;
        use std::sync::Arc;
        let (mut s, _) = server(0, dead_db(), vec![test_zone_row()]);
        s.zone = Some(crate::zone::Zone::new(
            &s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0,
        ));
        let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
        c.level = 10;
        let client = s.entity.add_client(c);
        let npc = |level| {
            Npc::new(
                Arc::new(NpcType {
                    level,
                    ..Default::default()
                }),
                0,
                [0.0; 4],
                None,
            )
        };
        assert!(s.kill_exp_spell_on_kill(client, client, &npc(10)));
        assert!(!s.kill_exp_spell_on_kill(client, client, &npc(1)), "gray");
    }

    /// A solo kill tells the kill_exp hook the con level it paid at; a gray kill does not
    #[tokio::test]
    async fn kill_exp_hook_hears_of_a_paid_kill() {
        use crate::client::Client;
        use crate::itest::{dead_db, server, test_zone_row};
        use crate::npc_types::NpcType;
        use std::sync::{Arc, Mutex};

        struct Seen(Mutex<Vec<(u16, u8, i32)>>);
        impl crate::hooks::ZoneHooks for Seen {
            fn kill_exp<'a>(
                &'a self,
                _z: &'a mut Server,
                client: u16,
                consider: u8,
                xp_rate: i32,
            ) -> crate::hooks::Fut<'a, ()> {
                self.0.lock().unwrap().push((client, consider, xp_rate));
                Box::pin(async {})
            }
        }
        let seen = Arc::new(Seen(Mutex::new(vec![])));
        let (mut s, _) = server(0, dead_db(), vec![test_zone_row()]);
        s.zone = Some(crate::zone::Zone::new(
            &s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0,
        ));
        s.hooks = seen.clone();
        let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
        c.level = 10;
        c.class_ = 1;
        c.race = 1;
        c.pp.race = 1;
        c.pp.level = 10;
        c.pp.level2 = 10;
        c.exp_enabled = true;
        c.data_loaded = true;
        let client = s.entity.add_client(c);
        // the gray kill first: a paid kill may change the client's level
        for level in [1, 10] {
            let npc = Npc::new(
                Arc::new(NpcType {
                    level,
                    ..Default::default()
                }),
                0,
                [0.0; 4],
                None,
            );
            s.award_kill_exp(client, &npc).await;
        }
        // the even con (white) is heard, the gray one is not
        assert_eq!(
            *seen.0.lock().unwrap(),
            vec![(client, con::WHITE as u8, 100)]
        );
    }

    /// The Lua mods' experience hooks (LuaMod::GetEXPForLevel, GetRequiredAAExperience, GetExperienceForKill,
    /// SetEXP, SetAAEXP): the level table and the AA point size are the mods', and a kill's new experience is
    /// what SetEXP returns (it sees the kill's source and the experience before).
    #[tokio::test]
    async fn lua_mods_set_the_experience() {
        use crate::client::Client;
        use crate::itest::{dead_db, server, test_zone_row};
        use crate::npc_types::NpcType;
        use std::sync::Arc;

        let (mut s, _) = server(0, dead_db(), vec![test_zone_row()]);
        s.zone = Some(crate::zone::Zone::new(
            &s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0,
        ));
        let dir = crate::quest::tests::mods_dir(
            "exp",
            "function GetEXPForLevel(e) return { IgnoreDefault = true, ReturnValue = e.level * 1000 } end
             function GetRequiredAAExperience(e) return { IgnoreDefault = true, ReturnValue = 777 } end
             function GetExperienceForKill(e)
               return { IgnoreDefault = true, ReturnValue = 1234 + e.other:GetLevel() }
             end
             function SetEXP(e)
               if e.exp_source ~= 2 or e.is_rezz_exp or e.current_exp ~= 10000 then return end
               return { ignore_default = true, return_value = 10000 + 4242 }
             end
             function SetAAEXP(e) return { ignore_default = false, return_value = 1 } end",
        );
        crate::quest::tests::start_with_mods(&mut s, &dir);
        let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
        c.level = 10;
        c.class_ = 1;
        c.race = 1;
        c.pp.race = 1;
        c.pp.level = 10;
        c.pp.level2 = 10;
        c.pp.exp = 10_000;
        c.exp_enabled = true;
        c.data_loaded = true;
        let client = s.entity.add_client(c);
        let m = crate::combat::client_mob(&s.entity.clients[&client], &s.combat_data, &s.rules);
        let (f, r) = (s.rules.f(), &s.rules.formula);
        assert_eq!(f.exp_for_level(&m, r, 5), 5000);
        assert_eq!(f.required_aa_experience(&m, r), 777);
        let npc = Npc::new(
            Arc::new(NpcType {
                level: 10,
                ..Default::default()
            }),
            0,
            [0.0; 4],
            None,
        );
        s.award_kill_exp(client, &npc).await;
        let c = &s.entity.clients[&client];
        assert_eq!((c.pp.exp, c.level), (14_242, 14));
    }

    /// `Client::AddEXP(.., conlevel, resexp)` (lua_client.cpp:281): resurrection experience skips the multipliers of
    /// `CalculateExp` (exp.cpp:402), the experience of the plain call goes through them.
    #[tokio::test]
    async fn resurrection_experience_skips_the_exp_multipliers() {
        use crate::client::Client;
        use crate::itest::{dead_db, server, test_zone_row};

        let (mut s, _) = server(0, dead_db(), vec![test_zone_row()]);
        s.zone = Some(crate::zone::Zone::new(
            &s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0,
        ));
        s.rules.set("Character:ExpMultiplier", "2.0");
        s.zone.as_mut().unwrap().newzone_data.zone_exp_multiplier = 1.0;
        let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
        c.level = 10;
        c.class_ = 1;
        c.race = 1;
        c.pp.race = 1;
        c.pp.level = 10;
        c.pp.level2 = 10;
        c.pp.exp = 10_000;
        c.epp.perAA = 0;
        c.exp_enabled = true;
        c.data_loaded = true;
        let client = s.entity.add_client(c);
        let exp = |s: &crate::Server| s.entity.clients[&client].pp.exp;
        s.client_add_exp_rez(client, 1000, 0xFF, EXP_SOURCE_QUEST, false)
            .await;
        let plain = exp(&s) - 10_000;
        let before = exp(&s);
        s.client_add_exp_rez(client, 1000, 0xFF, EXP_SOURCE_QUEST, true)
            .await;
        let rez = exp(&s) - before;
        assert_eq!(rez, 1000, "resurrection experience is the raw amount");
        // doubled by the multiplier, and the 5% of a warrior (Character:UseRaceClassExpBonuses)
        assert_eq!(plain, 2100, "the plain call goes through the multipliers");
    }

    /// `Client::AddEXP(source, ..)`: Lua mods see the `ExpSource` the caller gave: Quest (0), LDoNChest (5), Task (6),
    /// not one derived from the con level. Before, a chest and a task read as Quest or Kill.
    #[tokio::test]
    async fn lua_mods_see_the_exp_source_of_the_caller() {
        use crate::client::Client;
        use crate::itest::{dead_db, server, test_zone_row};

        let (mut s, _) = server(0, dead_db(), vec![test_zone_row()]);
        s.zone = Some(crate::zone::Zone::new(
            &s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0,
        ));
        let dir = crate::quest::tests::mods_dir(
            "expsource",
            "function GetEXPForLevel(e) return { IgnoreDefault = true, ReturnValue = e.level * 1000 } end
             function SetEXP(e)
               return { ignore_default = true, return_value = 10000 + e.exp_source * 100 }
             end",
        );
        crate::quest::tests::start_with_mods(&mut s, &dir);
        let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
        c.level = 10;
        c.class_ = 1;
        c.race = 1;
        c.pp.race = 1;
        c.pp.level = 10;
        c.pp.level2 = 10;
        c.exp_enabled = true;
        c.data_loaded = true;
        let client = s.entity.add_client(c);
        for (source, con) in [
            (EXP_SOURCE_QUEST, 0xFF),
            (EXP_SOURCE_LDON_CHEST, 3),
            (EXP_SOURCE_TASK, 0xFF),
        ] {
            s.entity.clients.get_mut(&client).unwrap().pp.exp = 10_000;
            s.client_add_exp_con(client, 1, con, source).await;
            assert_eq!(
                { s.entity.clients[&client].pp.exp },
                10_000 + u32::from(source) * 100,
                "source {source}"
            );
        }
    }

    /// attack.cpp:2969 `WipeHateList()` at the end of `NPC::Death`: an engaged NPC runs `AI_Event_NoLongerEngaged`, whose two
    /// draws (the walking timer, the last fighting delay) are in the seeded sequence even though the NPC is gone.
    #[tokio::test]
    async fn an_engaged_npc_that_dies_makes_the_no_longer_engaged_draws() {
        use crate::client::Client;
        use crate::itest::{dead_db, server};
        use crate::npc_types::NpcType;
        use std::sync::Arc;

        let (mut s, _) = server(0, dead_db(), vec![]);
        s.zone = Some(crate::zone::Zone::new(
            &s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0,
        ));
        let log = Arc::new(std::sync::Mutex::new(vec![]));
        s.zone.as_mut().unwrap().spawns.random = Box::new(crate::random::Recorded(log.clone()));
        let c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
        let id = s.entity.add_client(c);
        let npc = s.add_npc(Npc::new(Arc::new(NpcType::default()), 0, [0.0; 4], None));
        let n = s.entity.npcs.get_mut(&npc).unwrap();
        n.current_hp = 1;
        n.combat.hate.add(id, 1, 1);
        let hit = DamageHitInfo {
            damage_done: 1,
            ..Default::default()
        };
        s.apply_melee_damage(id, npc, &hit).await;
        let draws = log.lock().unwrap().clone();
        assert!(draws.contains(&(3000, 20000)), "{draws:?}");
        assert!(s.entity.corpses.contains_key(&npc));
    }

    #[tokio::test]
    async fn npc_death_clears_limit_and_position_without_freeing_corpse_id() {
        use crate::client::Client;
        use crate::itest::{dead_db, server};
        use crate::npc_types::NpcType;
        use std::sync::Arc;

        let (mut s, _) = server(0, dead_db(), vec![]);
        let c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
        let id = s.entity.add_client(c);
        let npc = Npc::new(
            Arc::new(NpcType {
                spawn_limit: 1,
                ..Default::default()
            }),
            0,
            [0.0; 4],
            None,
        );
        let npc = s.add_npc(npc);
        s.npcs.limits.insert(npc, (17, 24));
        let n = s.entity.npcs.get_mut(&npc).unwrap();
        n.current_hp = 1;
        n.combat.hate.add(id, 1, 1);
        s.entity
            .clients
            .get_mut(&id)
            .unwrap()
            .last_seen_mob_position
            .insert(npc, [0.0; 4]);
        let hit = DamageHitInfo {
            damage_done: 1,
            ..Default::default()
        };
        s.apply_melee_damage(id, npc, &hit).await;
        assert!(crate::spawngroup::limit_check_type(&s.npcs.limits, 24, 1));
        assert!(
            !s.entity.clients[&id]
                .last_seen_mob_position
                .contains_key(&npc)
        );
        assert!(s.entity.corpses.contains_key(&npc));
        assert!(!s.entity.free_ids.contains(&npc));
    }

    /// `NPC::Death` -> `RemoveFromTargets` -> `Mob::RemoveFromHateList` -> `SetTarget(nullptr)` for each client that had the
    /// NPC targeted (a client's hate list is empty): the corpse takes the NPC's id, and nobody may keep it as a target.
    #[tokio::test]
    async fn a_client_that_had_a_dying_npc_targeted_has_no_target_after_it() {
        use crate::client::Client;
        use crate::itest::{dead_db, server};
        use crate::npc_types::NpcType;
        use std::sync::Arc;

        let (mut s, _) = server(0, dead_db(), vec![]);
        let mut killer = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
        killer.name = b"Killer".to_vec();
        let killer = s.entity.add_client(killer);
        let mut watcher = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
        watcher.name = b"Watcher".to_vec();
        let watcher = s.entity.add_client(watcher);
        let npc = s.add_npc(Npc::new(Arc::new(NpcType::default()), 0, [0.0; 4], None));
        let n = s.entity.npcs.get_mut(&npc).unwrap();
        n.current_hp = 1;
        n.combat.hate.add(killer, 1, 1);
        for c in [killer, watcher] {
            s.entity.clients.get_mut(&c).unwrap().combat.target = Some(npc);
        }
        let hit = DamageHitInfo {
            damage_done: 1,
            ..Default::default()
        };
        s.apply_melee_damage(killer, npc, &hit).await;
        assert!(s.entity.corpses.contains_key(&npc));
        for c in [killer, watcher] {
            assert_eq!(s.entity.clients[&c].combat.target, None, "client {c}");
        }
    }

    /// A one hit kill: the killer is on the NPC's hate list for the length of one call, and upstream counts it in at
    /// once (`HateList::AddEntToHateList` -> `IncrementAggroCount`: OP_RestState 1) and out when the NPC object goes
    /// (`~NPC` -> `DecrementAggroCount`: OP_RestState 0 and the rest timer), then `Mob::~Mob` sends OP_DeleteSpawn for
    /// the id 0 `NPC::Death` gave it (attack.cpp:2859, mob.cpp:556). DIFF_DEATH.md: the C++ sent all three on every
    /// kill, the Rust zone none of them when the NPC died before its next AI cycle.
    #[tokio::test]
    async fn a_one_hit_kill_raises_and_lowers_the_combat_indicator_and_sends_the_id_zero_delete() {
        use crate::client::Client;
        use crate::itest::{dead_db, server};
        use crate::npc_types::NpcType;
        use std::sync::Arc;

        let (mut s, _) = server(0, dead_db(), vec![]);
        let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
        c.client_state = crate::client::ClientState::Connected;
        let id = s.entity.add_client(c);
        let npc = s.add_npc(Npc::new(Arc::new(NpcType::default()), 0, [0.0; 4], None));
        let n = s.entity.npcs.get_mut(&npc).unwrap();
        n.current_hp = 1;
        n.combat.hate.add(id, 1, 1);
        s.entity.clients.get_mut(&id).unwrap().outbox.clear();
        let hit = DamageHitInfo {
            damage_done: 1,
            ..Default::default()
        };
        s.apply_melee_damage(id, npc, &hit).await;
        let c = &s.entity.clients[&id];
        let ops: Vec<_> = c.outbox.iter().map(|(op, _)| *op).collect();
        let at = |op| {
            ops.iter()
                .position(|o| *o == op)
                .unwrap_or_else(|| panic!("no {op:?} in {ops:?}"))
        };
        let rest: Vec<&Vec<u8>> = c
            .outbox
            .iter()
            .filter(|(op, _)| *op == OP_RestState)
            .map(|(_, b)| b)
            .collect();
        // up before the death, down (0, then the 4 byte rest timer) after it
        assert_eq!(rest.len(), 2, "{ops:?}");
        assert_eq!(rest[0], &vec![1u8]);
        assert_eq!((rest[1].len(), rest[1][0]), (5, 0));
        let first_rest = ops.iter().position(|o| *o == OP_RestState).unwrap();
        assert!(first_rest < at(OP_Death));
        let zero = c
            .outbox
            .iter()
            .filter(|(op, _)| *op == OP_DeleteSpawn)
            .map(|(_, b)| b.clone())
            .collect::<Vec<_>>();
        assert_eq!(zero, vec![vec![0u8, 0, 0, 0, 1]]);
        assert_eq!({ s.entity.clients[&id].vitals.aggro_count }, 0);
    }

    /// NPC::Death only makes a corpse when the top damage dealer (GetHateDamageTop) is a client
    /// or a client's pet: `#kill` of an NPC nobody fought (empty hate list) leaves none, as in
    /// upstream (attack.cpp:2549, 2791).
    #[tokio::test]
    async fn an_npc_nobody_fought_leaves_no_corpse() {
        use crate::itest::{dead_db, server};
        use crate::npc_types::NpcType;
        use std::sync::Arc;

        let (mut s, _) = server(0, dead_db(), vec![]);
        let npc = s.add_npc(Npc::new(Arc::new(NpcType::default()), 0, [0.0; 4], None));
        let hit = DamageHitInfo::default();
        s.npc_death(npc, npc, &hit, None, None).await;
        assert!(!s.entity.npcs.contains_key(&npc), "the NPC is gone");
        assert!(!s.entity.corpses.contains_key(&npc), "and left no corpse");
    }

    /// `Mob::Kill` is `Death(this, 0, SPELL_UNKNOWN, HandtoHand)`: the packet names the mob its own killer, no spell
    /// (`IsValidSpell` is false for SPELL_UNKNOWN), the hand to hand damage type and no damage.
    #[test]
    fn a_kill_without_a_valid_spell_sends_the_skill_damage_type() {
        let hit = DamageHitInfo {
            skill: 28,
            ..Default::default()
        };
        let p = death_packet(3, 3, 0, &hit, Some(0xFFFF), None);
        let word = |i: usize| u32::from_le_bytes(p[i * 4..i * 4 + 4].try_into().unwrap());
        assert_eq!((word(0), word(1), word(2)), (3, 3, 3));
        assert_eq!(word(4), u32::MAX, "spell_id");
        assert_eq!(word(5), 4, "attack_skill is the hand to hand damage type");
        assert_eq!(word(6), 0, "damage");
        assert_eq!(death_packet(3, 3, 0, &hit, None, None), p);
    }

    /// The OP_Death of a buff tic's kill (attack.cpp:1879-1890): no spell id on the wire; the spell damage type for a Tiger Claw or a
    /// damage discipline (`tick` = Some(false)) and the skill's damage type for the rest; a spell that is no tic names itself.
    #[test]
    fn the_death_packet_of_a_buff_tic_names_no_spell() {
        let hit = DamageHitInfo {
            skill: 28,
            ..Default::default()
        };
        let word = |p: &[u8], i: usize| u32::from_le_bytes(p[i * 4..i * 4 + 4].try_into().unwrap());
        let direct = death_packet(3, 3, 0, &hit, Some(5), None);
        assert_eq!((word(&direct, 4), word(&direct, 5)), (5, 0xe7));
        let tiger_claw = death_packet(3, 3, 0, &hit, Some(5), Some(false));
        assert_eq!(
            (word(&tiger_claw, 4), word(&tiger_claw, 5)),
            (u32::MAX, 0xe7)
        );
        let plain = death_packet(3, 3, 0, &hit, Some(5), Some(true));
        assert_eq!((word(&plain, 4), word(&plain, 5)), (u32::MAX, 4));
    }

    #[test]
    fn crossing_level_boundary_applies_set_level() {
        use crate::client::Client;
        let (mut s, _) = crate::itest::server(0, crate::itest::dead_db(), vec![]);
        s.rules.set("Character:ExperiencePercentCapPerKill", "-1");
        let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
        c.level = 1;
        c.class_ = 1;
        c.race = 1;
        c.pp.race = 1;
        c.pp.level = 1;
        c.pp.level2 = 1;
        let m = client_mob(&c, &s.combat_data, &s.rules);
        let threshold = Vanilla.exp_for_level(&m, &s.rules.formula, 2);
        c.pp.exp = threshold - 1;
        let npc = eq_formulas::Mob {
            is_npc: true,
            level: 1,
            ..Default::default()
        };
        assert!(apply_kill_exp(
            &mut c,
            &s.combat_data,
            &s.rules,
            &ExpZone::default(),
            &npc,
            0,
            Default::default(),
        ));
        assert!(c.pp.exp >= threshold);
        // SetLevel applies: the level, the profile and the points follow (5 per level)
        let profile_level = c.pp.level;
        assert_eq!((c.level, profile_level, c.pp.level2), (2, 2, 2));
        assert!(c.outbox.iter().any(|(op, _)| *op == OP_LevelUpdate));
        // the bar is re-based on the new level
        let packet = c.outbox.iter().find(|(op, _)| *op == OP_ExpUpdate).unwrap();
        assert!(u32::from_le_bytes(packet.1[..4].try_into().unwrap()) < 330);
    }

    /// exp.cpp:823 calls `SetLevel` before 848 `m_pp.exp = set_exp`, so the `exp` of the `OP_LevelUpdate` of a level
    /// gained is `330 * (old exp - exp of the new level, as an unsigned 32 bit number) / (next - new level)`: the
    /// differential run (DIFF_DEATH.md) saw 1123969 from a character that was 41,500 short of the new level.
    #[test]
    fn the_level_update_of_a_level_gained_is_made_from_the_experience_before_the_gain() {
        use crate::client::Client;
        let (mut s, _) = crate::itest::server(0, crate::itest::dead_db(), vec![]);
        s.rules.set("Character:ExperiencePercentCapPerKill", "-1");
        let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
        c.level = 20;
        c.class_ = 1;
        c.race = 1;
        c.pp.race = 1;
        c.pp.level = 20;
        c.pp.level2 = 20;
        let m = client_mob(&c, &s.combat_data, &s.rules);
        let f = |l| Vanilla.exp_for_level(&m, &s.rules.formula, l);
        let (floor, next) = (f(21), f(22));
        let before = floor - 41_500;
        c.pp.exp = before;
        set_exp(
            &mut c,
            &s.combat_data,
            &s.rules,
            u64::from(floor + 10_000),
            EXP_SOURCE_KILL,
        );
        assert_eq!(c.level, 21);
        assert_eq!({ c.pp.exp }, floor + 10_000);
        let lu = c
            .outbox
            .iter()
            .find(|(op, _)| *op == OP_LevelUpdate)
            .unwrap();
        let want = (330.0 * (before.wrapping_sub(floor) as f32 / (next - floor) as f32)) as u32;
        assert_eq!(u32::from_le_bytes(lu.1[8..12].try_into().unwrap()), want);
        assert!(
            want > 1_000_000,
            "the wrapped difference, not a percentage: {want}"
        );
    }

    /// `Client::SetEXP` (exp.cpp:693-715) works the level out from the experience whatever the character was: a level 6
    /// character that has the experience of level 2 (4265, what a differential run made of a character set to level 6 with no
    /// experience, after its first kill) is level 2 after the next `SetEXP`, the experience bar and the level update included.
    #[test]
    fn a_character_with_too_little_experience_for_its_level_drops_to_the_level_it_is_worth() {
        let (s, _) = crate::itest::server(0, crate::itest::dead_db(), vec![]);
        let mut c = level_client(&s, 6);
        c.pp.level2 = 6;
        let m = client_mob(&c, &s.combat_data, &s.rules);
        let f = |l| Vanilla.exp_for_level(&m, &s.rules.formula, l);
        assert!(
            f(2) <= 4265 && 4265 < f(3),
            "4265 is level 2's: {} {}",
            f(2),
            f(3)
        );
        set_exp(&mut c, &s.combat_data, &s.rules, 4265, EXP_SOURCE_KILL);
        assert_eq!(c.level, 2);
        assert_eq!({ c.pp.exp }, 4265);
        assert!(c.outbox.iter().any(|(op, _)| *op == OP_LevelUpdate));
    }

    /// `Client::SetEXP` (exp.cpp:~850): a player who ends below level 51 has the AA exp percentage turned off.
    /// Before, a death that dropped a level 51 player to 50 left the slider on.
    #[test]
    fn dropping_below_level_51_turns_the_aa_slider_off() {
        use crate::client::Client;
        let (s, _) = crate::itest::server(0, crate::itest::dead_db(), vec![]);
        let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
        c.class_ = 1;
        c.race = 1;
        c.pp.race = 1;
        c.level = 51;
        c.pp.level = 51;
        c.epp.perAA = 50;
        let m = client_mob(&c, &s.combat_data, &s.rules);
        let base = Vanilla.exp_for_level(&m, &s.rules.formula, 51);
        c.pp.exp = base;
        set_exp(
            &mut c,
            &s.combat_data,
            &s.rules,
            u64::from(base) - 1,
            EXP_SOURCE_DEATH,
        );
        assert_eq!(c.level, 50);
        assert_eq!({ c.epp.perAA }, 0);
    }

    fn level_client(s: &crate::Server, level: u8) -> crate::client::Client {
        let mut c = crate::client::Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
        c.class_ = 1;
        c.race = 1;
        c.pp.race = 1;
        c.level = level;
        c.pp.level = u32::from(level);
        c
    }

    /// `Client::SetEXP` (exp.cpp:~800): a player over the max level with `Character:KeepLevelOverMax` keeps the
    /// level and the experience goes to the start of the next level. Before, the experience was first cut to the
    /// start of the level after the max level.
    #[test]
    fn keep_level_over_max_keeps_the_next_levels_exp() {
        let (mut s, _) = crate::itest::server(0, crate::itest::dead_db(), vec![]);
        s.rules.set("Character:MaxLevel", "60");
        s.rules.set("Character:MaxExpLevel", "0");
        s.rules.set("Character:KeepLevelOverMax", "true");
        let mut c = level_client(&s, 65);
        let m = client_mob(&c, &s.combat_data, &s.rules);
        let f = |l| Vanilla.exp_for_level(&m, &s.rules.formula, l);
        c.pp.exp = f(65);
        set_exp(
            &mut c,
            &s.combat_data,
            &s.rules,
            u64::from(f(65)) + 10,
            EXP_SOURCE_KILL,
        );
        assert_eq!(c.level, 65);
        assert_eq!({ c.pp.exp }, f(66));
    }

    /// `Client::SetEXP`: `uint8 max_level = RuleI(Character, MaxExpLevel) + 1` wraps, so MaxExpLevel 255 means
    /// "unset" and the MaxLevel rule applies. Before, the max level was 256 and the player kept levelling.
    #[test]
    fn max_exp_level_255_wraps_to_the_max_level_rule() {
        let (mut s, _) = crate::itest::server(0, crate::itest::dead_db(), vec![]);
        s.rules.set("Character:MaxLevel", "60");
        s.rules.set("Character:MaxExpLevel", "255");
        let mut c = level_client(&s, 59);
        let m = client_mob(&c, &s.combat_data, &s.rules);
        let f = |l| Vanilla.exp_for_level(&m, &s.rules.formula, l);
        c.pp.exp = f(59);
        set_exp(
            &mut c,
            &s.combat_data,
            &s.rules,
            u64::from(f(65)),
            EXP_SOURCE_KILL,
        );
        assert_eq!(c.level, 59);
        assert_eq!({ c.pp.exp }, f(61));
    }

    #[test]
    fn kill_exp_bonus_percent_adds_a_share_of_the_gain() {
        use crate::client::Client;
        let (mut s, _) = crate::itest::server(0, crate::itest::dead_db(), vec![]);
        s.rules.set("Character:ExperiencePercentCapPerKill", "-1");
        let npc = eq_formulas::Mob {
            is_npc: true,
            level: 1,
            ..Default::default()
        };
        let mut gains = vec![];
        for pct in [0, 100] {
            let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
            c.level = 1;
            c.class_ = 1;
            c.race = 1;
            c.pp.race = 1;
            c.pp.level = 1;
            c.pp.level2 = 1;
            let z = ExpZone::default();
            assert!(apply_kill_exp(
                &mut c,
                &s.combat_data,
                &s.rules,
                &z,
                &npc,
                pct,
                Default::default()
            ));
            gains.push(c.pp.exp);
        }
        assert!(gains[0] > 0 && gains[1] > gains[0], "{gains:?}");
    }

    /// Character:EnableCharacterEXPMods: the character's modifier scales the kill experience
    #[test]
    fn the_character_exp_modifier_scales_kill_exp() {
        use crate::client::Client;
        let (mut s, _) = crate::itest::server(0, crate::itest::dead_db(), vec![]);
        s.rules.set("Character:ExperiencePercentCapPerKill", "-1");
        s.rules.set("Character:EnableCharacterEXPMods", "true");
        let npc = eq_formulas::Mob {
            is_npc: true,
            level: 1,
            ..Default::default()
        };
        let mut gains = vec![];
        for m in [1.0, 2.0] {
            let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
            (c.level, c.class_, c.race, c.pp.race) = (1, 1, 1, 1);
            (c.pp.level, c.pp.level2) = (1, 1);
            c.exp_mod = (1.0, m);
            let z = ExpZone::default();
            assert!(apply_kill_exp(
                &mut c,
                &s.combat_data,
                &s.rules,
                &z,
                &npc,
                0,
                Default::default()
            ));
            gains.push(c.pp.exp);
        }
        assert_eq!(gains[1], gains[0] * 2, "{gains:?}");
    }

    #[test]
    fn kill_exp_mods_scale_the_gain_within_the_percent_cap_and_replace_the_aa_cap() {
        use crate::client::Client;
        use crate::hooks::KillExpMods;
        let (mut s, _) = crate::itest::server(0, crate::itest::dead_db(), vec![]);
        s.rules.set("Character:ExperiencePercentCapPerKill", "-1");
        s.rules.set("AA:ExpPerPoint", "1000000");
        s.rules.set("AA:ModernAAScalingEnabled", "false");
        let npc = eq_formulas::Mob {
            is_npc: true,
            level: 51,
            ..Default::default()
        };
        let kill = |s: &crate::Server, mods: KillExpMods| {
            let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
            c.class_ = 1;
            c.race = 1;
            c.pp.race = 1;
            c.level = 51;
            c.pp.level = 51;
            c.epp.perAA = 50;
            let m = client_mob(&c, &s.combat_data, &s.rules);
            let base = Vanilla.exp_for_level(&m, &s.rules.formula, 51);
            c.pp.exp = base;
            assert!(apply_kill_exp(
                &mut c,
                &s.combat_data,
                &s.rules,
                &ExpZone::default(),
                &npc,
                0,
                mods,
            ));
            (u64::from(c.pp.exp - base), u64::from(c.pp.expAA))
        };
        let (xp, aa) = kill(&s, KillExpMods::default());
        assert!(xp > 0 && aa > 0, "{xp} {aa}");
        let triple = KillExpMods {
            multiplier: 3.0,
            aa_cap: None,
        };
        let (xp3, aa3) = kill(&s, triple);
        assert!(xp3 >= 3 * xp - 1 && xp3 <= 3 * xp + 1, "{xp} {xp3}");
        assert!(aa3 >= 3 * aa - 1 && aa3 <= 3 * aa + 1, "{aa} {aa3}");
        // the fork's cap replaces AA:MaxAAEXPPerKill and is raised by the multiplier
        s.rules.set("AA:MaxAAEXPPerKill", "1");
        let capped = KillExpMods {
            multiplier: 3.0,
            aa_cap: Some(10),
        };
        assert_eq!(kill(&s, capped).1, 30);
        // a negative cap caps nothing
        let uncapped = KillExpMods {
            multiplier: 1.0,
            aa_cap: Some(-5),
        };
        assert_eq!(kill(&s, uncapped).1, aa);
        // the multiplied gain stays within the percent cap of a level
        s.rules.set("Character:ExperiencePercentCapPerKill", "0");
        assert_eq!(kill(&s, triple).0, 0);
    }

    #[test]
    fn solo_aa_gain_converts_points_and_resets_invalid_low_level_allocation() {
        use crate::client::Client;
        let (mut s, _) = crate::itest::server(0, crate::itest::dead_db(), vec![]);
        s.rules.set("AA:ExpPerPoint", "100");
        s.rules.set("AA:MaxAAEXPPerKill", "10");
        let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
        c.class_ = 1;
        c.race = 1;
        c.pp.race = 1;
        c.level = 51;
        c.pp.level = 51;
        c.epp.perAA = 100;
        c.pp.expAA = 95;
        let m = client_mob(&c, &s.combat_data, &s.rules);
        c.pp.exp = Vanilla.exp_for_level(&m, &s.rules.formula, 51);
        let npc = eq_formulas::Mob {
            is_npc: true,
            level: 51,
            ..Default::default()
        };
        assert!(apply_kill_exp(
            &mut c,
            &s.combat_data,
            &s.rules,
            &ExpZone::default(),
            &npc,
            0,
            Default::default(),
        ));
        let (points, xp) = (c.pp.aapoints, c.pp.expAA);
        assert_eq!((points, xp), (1, 5));
        assert!(c.outbox.iter().any(|(op, _)| *op == OP_AAExpUpdate));
        // the quest events: one AA point, and the AA experience went from 95 to 5 (an unsigned change)
        let events: Vec<_> = c
            .pending_events
            .iter()
            .map(|(e, d)| (e.id(), d.clone()))
            .collect();
        assert_eq!(
            events,
            vec![
                (106, 5u32.wrapping_sub(95).to_string()),
                (105, "1".to_string())
            ]
        );

        c.level = 50;
        c.pp.level = 50;
        let m = client_mob(&c, &s.combat_data, &s.rules);
        c.pp.exp = Vanilla.exp_for_level(&m, &s.rules.formula, 50);
        assert!(apply_kill_exp(
            &mut c,
            &s.combat_data,
            &s.rules,
            &ExpZone::default(),
            &npc,
            0,
            Default::default(),
        ));
        let (points, xp, percent) = (c.pp.aapoints, c.pp.expAA, c.epp.perAA);
        assert_eq!((points, xp, percent), (1, 0, 0));
    }

    /// At `AA:UnusedAAPointCap` with AA experience banked, AA_CAP is said for the kill that added something and not
    /// again. Before, every later kill repeated it.
    #[test]
    fn the_point_cap_is_told_once_while_the_banked_experience_stays() {
        use crate::client::Client;
        let (mut s, _) = crate::itest::server(0, crate::itest::dead_db(), vec![]);
        s.rules.set("AA:ExpPerPoint", "100");
        s.rules.set("AA:UnusedAAPointCap", "1");
        let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
        c.class_ = 1;
        c.race = 1;
        c.pp.race = 1;
        c.level = 51;
        c.pp.level = 51;
        c.epp.perAA = 100;
        c.pp.aapoints = 1;
        c.pp.expAA = 40;
        let m = client_mob(&c, &s.combat_data, &s.rules);
        c.pp.exp = Vanilla.exp_for_level(&m, &s.rules.formula, 51);
        let npc = eq_formulas::Mob {
            is_npc: true,
            level: 51,
            ..Default::default()
        };
        for _ in 0..2 {
            apply_kill_exp(
                &mut c,
                &s.combat_data,
                &s.rules,
                &ExpZone::default(),
                &npc,
                0,
                Default::default(),
            );
        }
        assert_eq!((c.pp.aapoints, c.pp.expAA), (1, 40));
        let told = c
            .outbox
            .iter()
            .filter(|(_, b)| b.windows(4).any(|w| w == 1000u32.to_le_bytes()))
            .count();
        assert_eq!(told, 1);
        // a bank of more than a point (AA:ExpPerPoint lowered since it was kept) buys nothing at the cap
        c.pp.expAA = 250;
        apply_kill_exp(
            &mut c,
            &s.combat_data,
            &s.rules,
            &ExpZone::default(),
            &npc,
            0,
            Default::default(),
        );
        assert_eq!((c.pp.aapoints, c.pp.expAA), (1, 250));
        // below the cap again, the bank buys up to the cap and no more: the rest is still there after the next kill
        c.pp.aapoints = 0;
        for _ in 0..2 {
            apply_kill_exp(
                &mut c,
                &s.combat_data,
                &s.rules,
                &ExpZone::default(),
                &npc,
                0,
                Default::default(),
            );
        }
        assert_eq!({ c.pp.aapoints }, 1);
        assert!({ c.pp.expAA } >= 150);
    }

    /// Under a point cap the bank and the points never lose experience: a kill buys up to the cap and the rest
    /// stays banked, over several kills with a point spent. Before, a kill bought points past the cap and the next
    /// kill clamped them away.
    #[test]
    fn experience_past_the_point_cap_is_never_lost() {
        use crate::client::Client;
        let (mut s, _) = crate::itest::server(0, crate::itest::dead_db(), vec![]);
        s.rules.set("AA:ExpPerPoint", "100");
        s.rules.set("AA:UnusedAAPointCap", "1");
        let fresh = |bank| {
            let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
            (c.class_, c.race, c.pp.race, c.level, c.pp.level) = (1, 1, 1, 51, 51);
            (c.epp.perAA, c.pp.expAA) = (100, bank);
            let m = client_mob(&c, &s.combat_data, &s.rules);
            c.pp.exp = Vanilla.exp_for_level(&m, &s.rules.formula, 51);
            c
        };
        let mut c = fresh(90);
        let npc = eq_formulas::Mob {
            is_npc: true,
            level: 51,
            ..Default::default()
        };
        let kill = |c: &mut Client| {
            apply_kill_exp(
                c,
                &s.combat_data,
                &s.rules,
                &ExpZone::default(),
                &npc,
                0,
                Default::default(),
            );
        };
        let total = |c: &Client, spent: u32| (c.pp.aapoints + spent) * 100 + c.pp.expAA;
        // what one kill is worth, seen with no point to reach
        let mut probe = fresh(0);
        kill(&mut probe);
        let one = total(&probe, 0);
        assert!(one >= 110, "a kill is worth {one}");
        kill(&mut c);
        assert_eq!(total(&c, 0), 90 + one);
        kill(&mut c);
        assert_eq!(total(&c, 0), 90 + one, "at the cap");
        // a point is spent and AA experience turned on again (the cap turns it off)
        c.pp.aapoints -= 1;
        c.epp.perAA = 100;
        kill(&mut c);
        assert_eq!(total(&c, 1), 90 + 2 * one);
        // far past the cap, as after a reset handed back 800 spent points: nothing is taken and nothing gained
        let mut c = fresh(90);
        c.pp.aapoints = 800;
        for _ in 0..3 {
            kill(&mut c);
            assert_eq!((c.pp.aapoints, c.pp.expAA, c.epp.perAA), (800, 90, 0));
            c.epp.perAA = 100;
        }
        // all 800 spent: the kills after count again
        c.pp.aapoints = 0;
        kill(&mut c);
        assert_eq!(total(&c, 800), 800 * 100 + 90 + one);
    }

    #[test]
    fn npc_death_flow_fits_a_1mb_stack() {
        crate::itest::small_stack(
            1 << 20,
            npc_death_clears_limit_and_position_without_freeing_corpse_id,
        );
    }

    /// NPC::Death's corpse gate (attack.cpp:2780-2850) and its loot rights, by the mob with the top damage: the pet of a
    /// client's pet leaves a corpse nobody may loot; a client's pet and a client's swarm pet leave one the client may
    /// loot; a swarm pet of a client's pet leaves none (its swarm owner is no client and it has no owner of its own);
    /// a swarm pet that dies leaves none.
    #[tokio::test]
    async fn the_corpse_gate_follows_the_top_damage_dealer() {
        use crate::client::Client;
        use crate::itest::{dead_db, server};
        use crate::npc_types::NpcType;
        use std::sync::Arc;

        let (mut s, _) = server(0, dead_db(), vec![]);
        let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
        c.character_id = 77;
        let owner = s.entity.add_client(c);
        let mk = |s: &mut crate::Server| {
            s.add_npc(Npc::new(Arc::new(NpcType::default()), 0, [0.0; 4], None))
        };
        let pet1 = mk(&mut s);
        s.entity.npcs.get_mut(&pet1).unwrap().pet = Some(crate::pets::PetState::new(
            owner,
            b"Owner".to_vec(),
            0,
            0,
            0,
        ));
        let pet2 = mk(&mut s);
        s.entity.npcs.get_mut(&pet2).unwrap().pet =
            Some(crate::pets::PetState::new(pet1, b"pet".to_vec(), 0, 0, 0));
        let swarm = |s: &mut crate::Server, of: u16| {
            let id = mk(s);
            s.entity.npcs.get_mut(&id).unwrap().swarm = Some(crate::pet_kinds::SwarmInfo {
                owner: of,
                owner_bonus: Default::default(),
                duration: crate::timer::Timer::new(60_000),
                target: 0,
            });
            id
        };
        // a bot of the client (in no group: no XP, but the client's bot still leaves its client the loot)
        let bot = {
            let row = eq_db_repos::tables::bot_data::BotData {
                bot_id: 7,
                owner_id: 77,
                name: "Botty".into(),
                race: 1,
                class_: 1,
                level: 20,
                ..Default::default()
            };
            let mut b = crate::bot::spawn::bot_from_data(&row, None);
            b.bot.as_deref_mut().unwrap().owner = Some(owner);
            s.add_bot(b)
        };
        let swarm_of_client = swarm(&mut s, owner);
        let swarm_of_pet = swarm(&mut s, pet1);
        let hit = DamageHitInfo {
            damage_done: 1,
            ..Default::default()
        };
        // killer, a corpse, who may loot it
        let cases = [
            (pet1, true, 77u32),
            (pet2, true, 0),
            (bot, true, 77),
            (swarm_of_client, true, 77),
            (swarm_of_pet, false, 0),
        ];
        for (killer, corpse, looter) in cases {
            let victim = mk(&mut s);
            let n = s.entity.npcs.get_mut(&victim).unwrap();
            n.current_hp = 1;
            n.combat.hate.add(killer, 1, 1);
            s.apply_melee_damage(killer, victim, &hit).await;
            assert_eq!(
                s.entity.corpses.contains_key(&victim),
                corpse,
                "killer {killer}"
            );
            if let Some(c) = s.entity.corpses.get(&victim) {
                assert_eq!(c.loot.allowed_looters[0], looter, "killer {killer}");
            }
        }
        // a swarm pet that dies leaves no corpse, whoever killed it
        let n = s.entity.npcs.get_mut(&swarm_of_client).unwrap();
        n.current_hp = 1;
        n.combat.hate.add(owner, 1, 1);
        s.apply_melee_damage(owner, swarm_of_client, &hit).await;
        assert!(!s.entity.corpses.contains_key(&swarm_of_client));
    }

    /// `NPC::Death`'s XP path: a group's split (`Group::SplitExp`, exp.cpp:1126) refuses only a dead NPC owned by a
    /// client, so a bot's dead pet still pays the group; a solo kill (`!GetOwner()->IsOfClientBot()`, attack.cpp:2752)
    /// refuses the pet of a bot too. Before, a bot's pet paid nobody.
    #[tokio::test]
    async fn the_dead_pet_of_a_bot_pays_a_group_but_not_a_solo_killer() {
        use crate::leadership_tests::fixture;
        use crate::npc_types::NpcType;
        use std::sync::Arc;
        let row = eq_db_repos::tables::bot_data::BotData {
            bot_id: 7,
            owner_id: 1,
            name: "Botty".into(),
            race: 1,
            class_: 1,
            level: 20,
            hp: 500,
            ..Default::default()
        };
        // (grouped, the owner: a bot, a client, or none, whether the kill pays)
        for (grouped, owner_is_bot, pays) in [
            (true, Some(true), true),
            (true, Some(false), false),
            (false, Some(true), false),
            (false, Some(false), false),
            (true, None, true),
            (false, None, true),
        ] {
            let (mut s, [lead, bee, _], _) = fixture();
            if !grouped {
                s.groups.groups.clear();
            }
            let owner = match owner_is_bot {
                Some(true) => Some(s.add_bot(crate::bot::spawn::bot_from_data(&row, None))),
                Some(false) => Some(lead),
                None => None,
            };
            let mut n = Npc::new(
                Arc::new(NpcType {
                    level: 20,
                    combat: crate::combat_data::NpcCombatData {
                        kill_exp_mod: 100,
                        ..Default::default()
                    },
                    ..Default::default()
                }),
                0,
                [0.0; 4],
                None,
            );
            n.pet = owner.map(|owner| {
                crate::pets::PetState::new(
                    owner,
                    b"Owner".to_vec(),
                    crate::pets::pet_type::NORMAL,
                    0,
                    0,
                )
            });
            assert_eq!(
                s.kill_pays_exp(lead, &n),
                pays,
                "grouped {grouped}, owner is a bot {owner_is_bot:?}"
            );
            // a split's TrySpellOnKill has no owner check; a solo kill's refuses the pet of a client or a bot (an NPC with no owner pays and rolls)
            assert_eq!(
                s.kill_exp_spell_on_kill(lead, lead, &n),
                grouped || pays,
                "grouped {grouped}, owner is a bot {owner_is_bot:?}: the kill's spell"
            );
            // the group pays every member that is near
            if grouped && pays {
                let before = s.entity.clients[&bee].pp.exp;
                s.award_kill_exp(lead, &n).await;
                assert!(s.entity.clients[&bee].pp.exp > before);
            }
        }
    }

    /// `NPC::Death`: the AfterDeath emote and the adventure kill count belong to the corpse block (attack.cpp:2841,
    /// 2924-2935), so a merchant without `Merchant:AllowCorpse`, or a pet, that dies has its OnDeath emote only and counts
    /// for no adventure; an ordinary NPC has both. Before, the AfterDeath emote followed the merchant rule only (a pet
    /// had it), and every kill a client got counted.
    #[tokio::test]
    async fn a_death_without_a_corpse_has_no_after_death_emote_and_no_adventure_count() {
        use crate::npc_emotes::{EMOTE_AFTER_DEATH, EMOTE_ON_DEATH};
        use crate::npc_types::NpcType;
        use eq_formulas::combat::DamageHitInfo;
        use std::sync::Arc;
        for (class_, owned, corpse) in [(41, false, false), (1, true, false), (1, false, true)] {
            let (mut s, _) = crate::itest::server(
                0,
                crate::itest::dead_db(),
                vec![crate::itest::test_zone_row()],
            );
            s.zone = Some(crate::zone::Zone::new(
                &s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0,
            ));
            let row = |event, text: &str| crate::npc_emotes::NpcEmote {
                emoteid: 7,
                event,
                typ: 0,
                text: text.into(),
            };
            s.zone.as_mut().unwrap().spawns.npc_emotes = vec![
                row(EMOTE_AFTER_DEATH, "after"),
                row(EMOTE_ON_DEATH, "ondeath"),
            ];
            // a kill adventure of 5, none counted yet
            let mut adv = vec![0u8; 18];
            adv[6..10].copy_from_slice(&5u32.to_le_bytes());
            adv[10..14].copy_from_slice(&2u32.to_le_bytes());
            s.adv_data = Some(adv);
            let mut c = crate::client::Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
            c.client_state = crate::client::ClientState::Connected;
            c.conn_state = crate::client::ConnState::ClientConnectFinished;
            c.name = b"Hero".to_vec();
            c.current_hp = 100;
            c.max_hp = 100;
            let cid = s.entity.add_client(c);
            let mut n = Npc::new(
                Arc::new(NpcType {
                    name: "a_gnoll".into(),
                    class_,
                    level: 10,
                    emoteid: 7,
                    ..Default::default()
                }),
                0,
                [0.0; 4],
                None,
            );
            n.max_hp = 100;
            n.current_hp = 100;
            n.combat.hate.add(cid, 1, 1);
            if owned {
                // an NPC's pet leaves no corpse (`HasOwner()`)
                let owner = s.add_npc(Npc::new(Arc::new(NpcType::default()), 0, [0.0; 4], None));
                n.pet = Some(crate::pets::PetState::new(
                    owner,
                    vec![],
                    crate::pets::pet_type::NORMAL,
                    0,
                    0,
                ));
            }
            let nid = s.add_npc(n);
            s.entity.clients.get_mut(&cid).unwrap().outbox.clear();
            let kill = DamageHitInfo {
                damage_done: 5000,
                ..Default::default()
            };
            s.apply_damage(cid, nid, &kill, None, false).await;
            let heard: Vec<String> = s.entity.clients[&cid]
                .outbox
                .iter()
                .map(|(_, p)| String::from_utf8_lossy(p).into_owned())
                .collect();
            let said = |t: &str| heard.iter().any(|h| h.contains(t));
            assert!(said("ondeath"), "class {class_}, owned {owned}: {heard:?}");
            assert_eq!(said("after"), corpse, "class {class_}, owned {owned}");
            assert_eq!(s.entity.corpses.contains_key(&nid), corpse);
            let count = u32::from_le_bytes(s.adv_data.as_ref().unwrap()[2..6].try_into().unwrap());
            assert_eq!(count, u32::from(corpse), "class {class_}, owned {owned}");
        }
    }
}
