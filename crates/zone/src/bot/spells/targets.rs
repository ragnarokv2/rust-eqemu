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
}
