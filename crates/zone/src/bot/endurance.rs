//! A bot's endurance: `Bot::SetEndurance` (bot.cpp:6944) and `Bot::DoEnduranceUpkeep` (bot.cpp:6953). Upstream
//! defines the upkeep but nothing calls it (a bot's buffs with an upkeep never drain it), so here too it is a
//! function for whoever calls it.

use crate::Server;

impl Server {
    /// `Bot::SetEndurance(newEnd)`: held between 0 and the maximum.
    pub(crate) fn bot_set_endurance(&mut self, id: u16, new_end: i64) {
        if let Some(n) = self.entity.npcs.get_mut(&id)
            && n.bot.is_some()
        {
            n.mob.endurance = new_end.clamp(0, n.mob.max_end.max(0));
        }
    }

    /// `Bot::DoEnduranceUpkeep`: every buff with an endurance upkeep costs it, less the reduction of the spell and
    /// item bonuses (a buff whose upkeep the reduction covers is free); one the bot cannot pay for fades.
    #[allow(dead_code)] // upstream has no caller either
    pub(crate) fn bot_do_endurance_upkeep(&mut self, id: u16) {
        let Some(n) = self.entity.npcs.get(&id).filter(|n| n.bot.is_some()) else {
            return;
        };
        let reduction = n.mob.buffs.stats.endurance_reduction
            + n.item_bonuses
                .as_deref()
                .map_or(0, |b| b.endurance_reduction);
        let endurance = n.mob.endurance;
        let upkeeps: Vec<(usize, i64)> = n
            .mob
            .buffs
            .slots
            .iter()
            .enumerate()
            .filter_map(|(slot, b)| {
                let u = i64::from(
                    self.spells
                        .get(b.as_ref()?.row.spell_id)?
                        .formula
                        .endurance_upkeep,
                );
                (u > 0).then_some((slot, u))
            })
            .collect();
        let mut sum = 0i64;
        let mut unpaid = vec![];
        for (slot, mut upkeep) in upkeeps {
            if reduction > 0 {
                if upkeep <= reduction {
                    continue;
                }
                upkeep -= reduction;
            }
            if upkeep + sum > endurance {
                unpaid.push(slot);
            } else {
                sum += upkeep;
            }
        }
        for slot in unpaid {
            self.fade_spell_buff(id, slot);
        }
        if sum != 0 {
            self.bot_set_endurance(id, endurance - sum);
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::bot::spawn::bot_from_data;
    use eq_db_repos::tables::bot_data::BotData;

    /// bot.cpp:6944 `SetEndurance`: below 0 is 0, above the maximum is the maximum.
    #[tokio::test]
    async fn the_endurance_of_a_bot_is_held_between_zero_and_its_maximum() {
        let (mut s, _, _) = crate::spell_effects::tests::zone_fixture();
        let row = BotData {
            bot_id: 7,
            owner_id: 42,
            name: "Endbot".into(),
            race: 1,
            class_: 1,
            level: 10,
            ..Default::default()
        };
        let mut bot = bot_from_data(&row, None);
        bot.mob.max_end = 100;
        let id = s.add_bot(bot);
        s.bot_set_endurance(id, 250);
        assert_eq!(s.entity.npcs[&id].mob.endurance, 100);
        s.bot_set_endurance(id, -5);
        assert_eq!(s.entity.npcs[&id].mob.endurance, 0);
        s.bot_set_endurance(id, 40);
        assert_eq!(s.entity.npcs[&id].mob.endurance, 40);
    }
}
