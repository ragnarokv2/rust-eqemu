//! The bot's spell target lists (`Bot::GatherSpellTargets` bot.cpp:12803, `GetSpellTargetList`, `GetBuffTargets`) and
//! `Bot::IsTargetAlreadyReceivingSpell` (bot.cpp:10135). Ids are entity ids.

use crate::Server;

impl Server {
    /// The client or bot of the zone with this name (a member of a group or raid).
    fn bot_member_by_name(&self, name: &str) -> Option<u16> {
        let name = name.as_bytes();
        self.entity.by_name(name).or_else(|| {
            self.entity
                .npcs
                .iter()
                .find(|(_, n)| n.bot.is_some() && n.mob.name.eq_ignore_ascii_case(name))
                .map(|(&id, _)| id)
        })
    }

    pub(crate) fn mob_latin1_name(&self, id: u16) -> Option<String> {
        let m = self.entity.mob_ref(id)?;
        Some(eq_db_repos::latin1_decode(&m.name))
    }

    /// `Bot::GatherSpellTargets(entire_raid, target, no_clients, no_bots)`: the clients and bots of the raid (all of
    /// it, or the group of `target`, else of the bot), of the group, else the bot itself.
    pub fn bot_gather_spell_targets(
        &self,
        bot: u16,
        entire_raid: bool,
        target: Option<u16>,
        no_clients: bool,
        no_bots: bool,
    ) -> Vec<u16> {
        let valid = |id: &u16| {
            let is_bot = self.entity.npcs.get(id).is_some_and(|n| n.bot.is_some());
            let is_client = self.entity.clients.contains_key(id);
            (is_client && !no_clients) || (is_bot && !no_bots)
        };
        let Some(me) = self.mob_latin1_name(bot) else {
            return Vec::new();
        };
        if let Some(raid) = self.raids.by_member(&me) {
            let want = if entire_raid {
                None
            } else {
                Some(raid.group_of(&target.and_then(|t| self.mob_latin1_name(t)).unwrap_or(me)))
            };
            return raid
                .members
                .iter()
                .filter(|m| m.group != crate::raids::RAID_GROUPLESS)
                .filter(|m| want.is_none_or(|g| m.group == g))
                .filter_map(|m| self.bot_member_by_name(&m.name))
                .filter(valid)
                .collect();
        }
        if let Some(g) = self.groups.get_group_by_client_name(&me) {
            return g
                .members
                .iter()
                .filter_map(|m| self.bot_member_by_name(&m.name))
                .filter(valid)
                .collect();
        }
        vec![bot]
    }

    /// `Bot::GetSpellTargetList(entire_raid)`: C++ caches the list until a group change clears it; this reads the
    /// membership each time.
    pub fn bot_spell_target_list(&self, bot: u16, entire_raid: bool) -> Vec<u16> {
        self.bot_gather_spell_targets(
            bot,
            entire_raid && self.rules.b("Bots:CrossRaidBuffingAndHealing"),
            None,
            false,
            false,
        )
    }

    /// `Bot::DoFinishedSpellGroupTarget` (bot.cpp:6282) as the list `SpellOnTarget` runs over: the caster first when
    /// the spell was aimed at someone else; for a client or bot as the target, each of `GetBuffTargets(target)` (but
    /// the caster again) with its pet when the pet affinity rule allows; for a pet target, the pet itself.
    pub(crate) fn bot_group_spell_targets(&self, bot: u16, aim: u16) -> Vec<u16> {
        let affinity = |o: u16| {
            self.spell_mob(o).is_some_and(|m| {
                m.aabonuses.more.give_pet_group_target
                    || m.spellbonuses.more.give_pet_group_target
                    || m.itembonuses.more.give_pet_group_target
            })
        };
        let pet_ok = |o: u16| !self.rules.b("Bots:RequirePetAffinity") || affinity(o);
        let mut out = vec![];
        if aim != bot {
            out.push(bot);
        }
        let of_client_bot = self.entity.clients.contains_key(&aim)
            || self.entity.npcs.get(&aim).is_some_and(|n| n.bot.is_some());
        if of_client_bot {
            for m in self.bot_buff_targets(bot, Some(aim)) {
                if m == bot && aim != bot {
                    continue;
                }
                out.push(m);
                if let Some(p) = self.pet_of(m).filter(|_| pet_ok(m)) {
                    out.push(p);
                }
            }
        } else if let Some(p) = self.entity.npcs.get(&aim).and_then(|n| n.pet.as_ref())
            && p.pet_type != crate::pets::pet_type::FAMILIAR
            && self.entity.mob_ref(p.owner).is_some()
            && pet_ok(p.owner)
        {
            out.push(aim);
        }
        out
    }

    /// Whether `Bot::DoFinishedSpellSingleTarget` replaces the landing of a single target spell of `bot` at `aim` (bot.cpp:6190-6196):
    /// not a bard, grouped (or in a raid group), a target that is a client or a bot, and `Bots:GroupBuffing` or `Bots:RaidBuffing`.
    /// `SpellFinished` then leaves its switch with `StopLogic`, past the refusal of a buff that did not take hold (spells.cpp:2570-2575).
    pub(crate) fn bot_single_spread_applies(&self, bot: u16, aim: u16) -> bool {
        let Some(n) = self.entity.npcs.get(&bot).filter(|n| n.bot.is_some()) else {
            return false;
        };
        let me = self.mob_latin1_name(bot);
        let grouped = me.as_ref().is_some_and(|me| {
            self.groups.get_group_by_client_name(me).is_some()
                || self
                    .raids
                    .by_member(me)
                    .is_some_and(|r| r.group_of(me) != crate::raids::RAID_GROUPLESS)
        });
        let of_client_bot = self.entity.clients.contains_key(&aim)
            || self.entity.npcs.get(&aim).is_some_and(|n| n.bot.is_some());
        n.class_ != 8
            && grouped
            && of_client_bot
            && (self.rules.b("Bots:GroupBuffing") || self.rules.b("Bots:RaidBuffing"))
    }

    /// The "GroupBuffing failure" of `Bot::DoFinishedSpellSingleTarget` (bot.cpp:6227-6230), for a bot that `bot_single_spread_applies` to: a spell of the bot's list (or any entry for an
    /// item click) whose first effect is a hit point loss that would take the target below 100 more than its base. It is the one thing
    /// that makes the function (and so `SpellFinished`) answer false; an empty list of buff targets does not.
    /// shortcut: the check is read once, before anything lands; the C++ repeats it for each matching entry after the earlier ones
    /// landed (bot.cpp:6199-6237), so a damage spell that took the target under the limit lands k times and then answers false;
    /// loop it when a bot lists such a spell twice or clicks an item with one (every entry matches an item click).
    pub(crate) fn bot_single_spread_failed(
        &self,
        bot: u16,
        aim: u16,
        spell: &crate::spell_data::SpellData,
    ) -> bool {
        let Some(n) = self.entity.npcs.get(&bot) else {
            return false;
        };
        let Some(b) = n.bot.as_deref() else {
            return false;
        };
        let item_click = n
            .mob
            .casting
            .active
            .as_ref()
            .is_some_and(|c| c.slot == super::cast::ITEM_SLOT);
        b.spell_ai.lists.as_ref().is_some_and(|l| {
            l.spells
                .iter()
                .any(|e| spread_entry_matches(e.spellid, e.r#type, n.class_, item_click, spell))
        }) && self.bot_spread_hp_check_fails(aim, spell)
    }

    /// For a single target spell of `bot` at `aim` (the caller has checked `cast_action` is Single): whether
    /// `DoFinishedSpellSingleTarget` replaces its landing, and whether that gives up (`bot_single_spread_failed`), both read before the
    /// spell lands.
    pub(crate) fn bot_single_spread(
        &self,
        bot: u16,
        aim: u16,
        spell: &crate::spell_data::SpellData,
    ) -> (bool, bool) {
        let applies = self.bot_single_spread_applies(bot, aim);
        (
            applies,
            applies && self.bot_single_spread_failed(bot, aim, spell),
        )
    }

    fn bot_spread_hp_check_fails(&self, aim: u16, spell: &crate::spell_data::SpellData) -> bool {
        let (e0, v0) = (spell.formula.effect_id[0], spell.formula.base_value[0]);
        e0 == 0
            && v0 < 0
            && self
                .mob_hp(aim)
                .is_some_and(|(hp, _)| hp < -i64::from(v0) + 100)
    }

    /// `Bot::DoFinishedSpellSingleTarget` (bot.cpp:6188) as the list `SpellOnTarget` runs over; None when the bot's
    /// own landing is not replaced (not a bot, a bard, not in a group or a raid group, a target that is neither client
    /// nor bot, or `Bots:GroupBuffing` and `Bots:RaidBuffing` both off). Each spell of the bot's list that is this
    /// spell and of a type that buffs the group is one landing on the target (so a spell listed twice lands twice; an
    /// item click lands once per entry of the list, whatever it is), a failed "GroupBuffing" HP check lands nothing;
    /// with no such entry every `GetBuffTargets` member lands it, with its pet, and each of them costs the caster the
    /// mana of the spell for the other members (an upstream quirk, taken once per member).
    pub(crate) fn bot_single_spell_targets(
        &mut self,
        bot: u16,
        aim: u16,
        spell: &crate::spell_data::SpellData,
    ) -> Option<Vec<u16>> {
        let n = self.entity.npcs.get(&bot)?;
        let b = n.bot.as_deref()?;
        if !self.bot_single_spread_applies(bot, aim) {
            return None;
        }
        let item_click = n
            .mob
            .casting
            .active
            .as_ref()
            .is_some_and(|c| c.slot == super::cast::ITEM_SLOT);
        let class = n.class_;
        let mut out = vec![];
        let mut no_group_spell = false;
        let entries: Vec<(u16, u32)> = b
            .spell_ai
            .lists
            .as_ref()
            .map(|l| l.spells.iter().map(|e| (e.spellid, e.r#type)).collect())
            .unwrap_or_default();
        for (id, ty) in entries {
            if !spread_entry_matches(id, ty, class, item_click, spell) {
                continue;
            }
            if self.bot_spread_hp_check_fails(aim, spell) {
                return Some(vec![]);
            }
            out.push(aim);
            no_group_spell = true;
        }
        if !no_group_spell {
            let targets = self.bot_buff_targets(bot, Some(aim));
            let others = targets.len().saturating_sub(1) as i64;
            let cost = self.bot_act_spell_cost(bot, spell);
            for m in targets {
                out.push(m);
                let affinity = self.spell_mob(m).is_some_and(|x| {
                    x.aabonuses.more.give_pet_group_target
                        || x.spellbonuses.more.give_pet_group_target
                        || x.itembonuses.more.give_pet_group_target
                });
                if let Some(p) = self
                    .pet_of(m)
                    .filter(|_| !self.rules.b("Bots:RequirePetAffinity") || affinity)
                {
                    out.push(p);
                }
                if let Some(n) = self.entity.npcs.get_mut(&bot) {
                    n.mob.mana = (n.mob.mana - cost * others).max(0);
                }
            }
        }
        Some(out)
    }

    /// `GetActSpellCost(spell_id, spells[spell_id].mana)` of the bot.
    fn bot_act_spell_cost(&mut self, bot: u16, spell: &crate::spell_data::SpellData) -> i64 {
        let Some(m) = self.spell_mob(bot) else {
            return 0;
        };
        let Some(z) = self.zone.as_mut() else {
            return 0;
        };
        let mut rng = crate::combat::FormulaRandom(z.spawns.random.as_mut());
        i64::from(self.rules.f().act_spell_cost(
            &m,
            spell.id,
            &spell.formula,
            spell.formula.mana,
            false,
            &mut rng,
        ))
    }

    /// `Bot::SpellOnTarget` (bot.cpp:5980): a bot's detrimental spell never lands on a client or a bot (a resurrection
    /// effect excepted), and an illusion never lands on a pet.
    pub(crate) fn bot_spell_on_target_refused(
        &self,
        caster: u16,
        target: u16,
        spell: &crate::spell_data::SpellData,
    ) -> bool {
        if self
            .entity
            .npcs
            .get(&caster)
            .is_none_or(|n| n.bot.is_none())
        {
            return false;
        }
        let client_or_bot = self.entity.clients.contains_key(&target)
            || self
                .entity
                .npcs
                .get(&target)
                .is_some_and(|n| n.bot.is_some());
        if !spell.is_beneficial()
            && client_or_bot
            && !self.bot_spell_is("is_resurrection_effects", spell.id)
        {
            return true;
        }
        const SE_ILLUSION: i32 = 58;
        self.entity
            .npcs
            .get(&target)
            .is_some_and(|n| n.pet.is_some())
            && spell.formula.effect_id.contains(&SE_ILLUSION)
    }

    /// `Bot::SpellEffect` (bot.cpp:5879) after `Mob::SpellEffect`: a grouped bot's health goes to the clients of its
    /// group (`CreateHPPacket`, OP_MobHealth).
    pub(crate) fn bot_spell_effect_group_hp(&mut self, target: u16) {
        let Some(n) = self.entity.npcs.get(&target).filter(|n| n.bot.is_some()) else {
            return;
        };
        let body = crate::combat::mob_health(target, n.current_hp, n.max_hp);
        let Some(names) = self.mob_latin1_name(target).and_then(|me| {
            self.groups
                .get_group_by_client_name(&me)
                .map(|g| g.members.iter().map(|m| m.name.clone()).collect::<Vec<_>>())
        }) else {
            return;
        };
        for name in names {
            if let Some(c) = self
                .entity
                .by_name(name.as_bytes())
                .and_then(|id| self.entity.clients.get_mut(&id))
            {
                c.queue_connected(eq_rof2::ops::OP_MobHealth, body.clone());
            }
        }
    }

    /// `Bot::GetBuffTargets(spell_target)`
    pub fn bot_buff_targets(&self, bot: u16, spell_target: Option<u16>) -> Vec<u16> {
        if self.rules.b("Bots:RaidBuffing") {
            return self.bot_spell_target_list(bot, true);
        }
        self.bot_gather_spell_targets(bot, false, spell_target, false, false)
    }

    /// `Bot::IsTargetAlreadyReceivingSpell` (bot.cpp:10135): a bot of the list is already casting this spell at the
    /// target (or, for a group spell outside cross raid buffing, at someone in the target's group).
    pub fn bot_is_target_already_receiving_spell(&self, bot: u16, tar: u16, spell_id: u16) -> bool {
        if spell_id == 0 {
            return true;
        }
        let cross = self.rules.b("Bots:CrossRaidBuffingAndHealing");
        let group_spell = self
            .spells
            .get(spell_id)
            .is_some_and(|s| crate::quest_spell_preds::is_group(s));
        for m in self.bot_spell_target_list(bot, cross) {
            if self.entity.npcs.get(&m).is_none_or(|n| n.bot.is_none()) {
                continue;
            }
            let Some(cast) = self
                .entity
                .mob_ref(m)
                .and_then(|x| x.casting.active.as_ref())
                .filter(|c| c.spell.id == spell_id)
            else {
                continue;
            };
            let Some(cast_target) = cast.target.filter(|&t| t != 0) else {
                continue;
            };
            if cast_target == tar {
                return true;
            }
            if !cross
                && group_spell
                && self
                    .bot_gather_spell_targets(bot, false, Some(tar), false, false)
                    .contains(&cast_target)
            {
                return true;
            }
        }
        false
    }
}

/// Whether an entry of the bot's spell list is a landing of `spell` in `DoFinishedSpellSingleTarget` (bot.cpp:6200-6224): the spell, of a
/// type that buffs the group (a heal, escape or pet; a buff of a self spell; a shaman's in-combat buff), or any entry for an item click.
fn spread_entry_matches(
    id: u16,
    ty: u32,
    class: u8,
    item_click: bool,
    spell: &crate::spell_data::SpellData,
) -> bool {
    use crate::bot::spells::types as t;
    let ty = ty as u16;
    let ok = matches!(ty, t::REGULAR_HEAL | t::ESCAPE | t::PET)
        || (ty == t::BUFF && spell.formula.target_type == 6)
        || (ty == t::IN_COMBAT_BUFF && class == 10);
    (id == spell.id || item_click) && (ok || item_click)
}

#[cfg(test)]
mod tests {
    use crate::bot::spells::casting::tests::world;

    /// bot.cpp:12803-12858: a bot with no group or raid is its own only target; nothing casts the spell at the target.
    #[tokio::test]
    async fn an_ungrouped_bot_targets_itself() {
        let (s, bot, npc, owner) = world().await;
        assert_eq!(
            s.bot_gather_spell_targets(bot, false, None, false, false),
            vec![bot]
        );
        assert_eq!(s.bot_buff_targets(bot, Some(owner)), vec![bot]);
        assert!(s.bot_gather_spell_targets(bot, false, None, false, true) == vec![bot]);
        assert!(!s.bot_is_target_already_receiving_spell(bot, npc, 900));
        assert!(s.bot_is_target_already_receiving_spell(bot, npc, 0));
    }

    /// bot.cpp:6282: a bot's group spell touches the bot first when aimed at another, and never the generic group's
    /// members; an ungrouped bot's buff targets are itself.
    #[tokio::test]
    async fn a_bots_group_spell_lands_on_its_buff_targets() {
        let (mut s, bot, _npc, owner) = world().await;
        assert_eq!(s.bot_group_spell_targets(bot, bot), vec![bot]);
        // aimed at the owner: the bot itself, then the targets of the owner (the owner is not in the bot's group)
        let out = s.bot_group_spell_targets(bot, owner);
        assert_eq!(out.first(), Some(&bot));
        let mut sp = crate::spell_effects::tests::spell(600, 0, 1, 0, false);
        sp.formula.target_type = 3;
        s.spells.insert_for_test(sp.clone());
        assert_eq!(s.spell_target_list(bot, bot, &sp), vec![bot]);
    }

    /// bot.cpp:5980: a bot's detrimental spell does not land on a client or a bot, a beneficial one does, and an NPC
    /// is a fair target.
    #[tokio::test]
    async fn a_bots_detrimental_spell_spares_clients_and_bots() {
        let (s, bot, npc, owner) = world().await;
        let nuke = crate::spell_effects::tests::spell(601, 0, -100, 0, true);
        let mut heal = crate::spell_effects::tests::spell(602, 0, 100, 0, false);
        heal.formula.good_effect = 1;
        assert!(s.bot_spell_on_target_refused(bot, owner, &nuke));
        assert!(s.bot_spell_on_target_refused(bot, bot, &nuke));
        assert!(!s.bot_spell_on_target_refused(bot, owner, &heal));
        assert!(!s.bot_spell_on_target_refused(bot, npc, &nuke));
        assert!(
            !s.bot_spell_on_target_refused(npc, owner, &nuke),
            "only a bot caster is held back"
        );
    }

    /// bot.cpp:6188: with `Bots:GroupBuffing` a grouped bot's single target spell lands on each group member and takes
    /// the mana of the spell for each of the other members from each of them (an upstream quirk); an ungrouped bot, or
    /// the rule off, leaves the landing alone.
    #[tokio::test]
    async fn a_grouped_bots_single_spell_lands_on_the_group() {
        let (mut s, bot, _npc, owner) = world().await;
        let mut sp = crate::spell_effects::tests::spell(603, 0, 1, 0, false);
        sp.formula.mana = 10;
        sp.formula.target_type = 5;
        s.spells.insert_for_test(sp.clone());
        s.rules.set("Bots:GroupBuffing", "true");
        assert_eq!(
            s.bot_single_spell_targets(bot, owner, &sp),
            None,
            "not in a group"
        );
        let me = s.mob_latin1_name(bot).unwrap();
        let you = s.mob_latin1_name(owner).unwrap();
        let mut g = crate::groups::Group::new(9, you.clone());
        g.add_member(you, 1, false);
        g.add_member(me, 2, false);
        s.groups.groups.insert(9, g);
        s.entity.npcs.get_mut(&bot).unwrap().mob.mana = 100;
        let out = s.bot_single_spell_targets(bot, owner, &sp).unwrap();
        assert!(out.contains(&bot) && out.contains(&owner), "{out:?}");
        // two members: each costs the spell once for the other member
        assert_eq!(s.entity.npcs[&bot].mob.mana, 80);
        s.rules.set("Bots:GroupBuffing", "false");
        assert_eq!(s.bot_single_spell_targets(bot, owner, &sp), None);
    }

    /// bot.cpp:6188-6280, spells.cpp:2570-2575: a grouped bot's single target spell leaves `SpellFinished`'s switch past the refusal of
    /// a buff that did not take hold (`stopLogic`), so the cast goes on to take its mana and charge; an ungrouped bot's, or any other
    /// caster's, ends at it.
    #[tokio::test]
    async fn a_grouped_bots_buff_that_does_not_land_is_not_refused() {
        use crate::bot::spells::list::{BotSpell, BotSpellLists};
        use crate::bot::spells::types as t;
        for grouped in [true, false] {
            let (mut s, bot, _npc, owner) = world().await;
            s.rules.set("Bots:GroupBuffing", "true");
            let mut buff = crate::spell_effects::tests::spell(604, 4, 5, 100, false);
            buff.formula.detrimental = false;
            buff.formula.good_effect = 1;
            buff.formula.target_type = 5;
            buff.formula.classes = [255; 16];
            buff.formula.classes[0] = 1;
            let mut strong = buff.clone();
            strong.id = 605;
            strong.formula.base_value[0] = 50;
            s.spells.insert_for_test(buff.clone());
            s.spells.insert_for_test(strong.clone());
            // the owner has a stronger buff of the same effect: the buff does not stack
            let row = crate::buffs::Buff {
                row: eq_db_repos::tables::character_buffs::CharacterBuffs {
                    spell_id: 605,
                    caster_level: 30,
                    ticsremaining: 50,
                    ..Default::default()
                },
                caster: 0,
            };
            assert!(s.add_spell_buff(owner, &strong, row).is_some());
            // the spell is one of the bot's own (a heal, escape or pet type), which lands once on the target
            s.spells.records = s.spells.records.max(700);
            let b = s
                .entity
                .npcs
                .get_mut(&bot)
                .unwrap()
                .bot
                .as_deref_mut()
                .unwrap();
            b.spell_ai.lists = Some(BotSpellLists {
                spells: vec![BotSpell {
                    spellid: 604,
                    r#type: u32::from(t::REGULAR_HEAL),
                    ..Default::default()
                }],
                ..Default::default()
            });
            if grouped {
                let (me, you) = (
                    s.mob_latin1_name(bot).unwrap(),
                    s.mob_latin1_name(owner).unwrap(),
                );
                let mut g = crate::groups::Group::new(9, you.clone());
                g.add_member(you, 1, false);
                g.add_member(me, 2, false);
                s.groups.groups.insert(9, g);
            }
            s.entity.npcs.get_mut(&bot).unwrap().mob.mana = 100;
            s.spell_finished(bot, owner, &std::sync::Arc::new(buff))
                .await;
            assert_eq!(s.spell_finished_false, !grouped, "grouped: {grouped}");
        }
    }

    /// bot.cpp:5879: a grouped bot's health goes to the clients of its group after a spell lands on it.
    #[tokio::test]
    async fn a_grouped_bots_health_goes_to_its_group_after_a_spell() {
        let (mut s, bot, _npc, owner) = world().await;
        s.bot_spell_effect_group_hp(bot);
        let told = |s: &crate::Server| {
            s.entity.clients[&owner]
                .outbox
                .iter()
                .any(|(op, _)| *op == eq_rof2::ops::OP_MobHealth)
        };
        assert!(!told(&s), "not in a group");
        let (me, you) = (
            s.mob_latin1_name(bot).unwrap(),
            s.mob_latin1_name(owner).unwrap(),
        );
        let mut g = crate::groups::Group::new(9, you.clone());
        g.add_member(you, 1, false);
        g.add_member(me, 2, false);
        s.groups.groups.insert(9, g);
        s.bot_spell_effect_group_hp(bot);
        assert!(told(&s));
    }
}
