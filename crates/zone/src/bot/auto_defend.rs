//! `Bot::TryAutoDefend` (zone/bot.cpp:2610): an idle bot whose owner has the auto defend option picks up an enemy
//! that hates its owner (or the group's main assist) and fights it.
//!
//! The haters come in the order of the owner's xtarget auto list (`xtarget_haters`: by the first time one of the
//! group got on the mob's hate list). Raid assisters are the owner's raid's. `Client::GetAssistee` is read.

use crate::Server;

impl Server {
    /// True when the bot has done its turn for this pass (the C++ returns from `DoOutOfCombatChecks`).
    pub(crate) fn bot_try_auto_defend(&mut self, id: u16, leash: f32) -> bool {
        let Some(owner) = self
            .entity
            .npcs
            .get(&id)
            .and_then(|n| n.bot.as_deref())
            .and_then(|b| b.owner)
        else {
            return false;
        };
        let Some(cid) = self.entity.clients.get(&owner).map(|c| c.character_id) else {
            return false;
        };
        // `Bots:AllowOwnerOptionAutoDefend` and `bot_owner->GetBotOption(booAutoDefend)` (the rows are read when the
        // option is asked: the default is the rule's)
        let opt = self
            .bot_commands
            .owner_opts
            .get(&(cid, crate::bot::commands::manage::OPTION_AUTO_DEFEND))
            .copied()
            .unwrap_or_else(|| self.rules.b("Bots:AllowOwnerOptionAutoDefend"));
        if !(self.rules.b("Bots:AllowOwnerOptionAutoDefend") && opt) {
            return false;
        }
        let now = self.zone.as_mut().map(|z| z.spawns.random.int(250, 1250));
        let Some(n) = self.entity.npcs.get_mut(&id) else {
            return false;
        };
        let Some(b) = n.bot.as_deref_mut() else {
            return false;
        };
        if !b.process.auto_defend.enabled() {
            // a random timer simulates awareness
            b.process.auto_defend.start(now.unwrap_or(250) as u32);
            return true;
        }
        if !(b.process.auto_defend.check()
            && !b.orders.hold
            && b.stance != crate::bot::stance::PASSIVE)
        {
            return false;
        }
        // whose haters: the owner's, and the group's main assist's
        // (whose xtarget haters, the member they are checked against): Client::GetAssistee's are the owner's
        let mut assistees: Vec<(u16, u16)> = vec![];
        if self
            .entity
            .clients
            .get(&owner)
            .is_some_and(|c| c.vitals.aggro_count > 0)
        {
            assistees.push((owner, owner));
        }
        // `bot_owner->GetAssistee()` (`^setassistee`): a character in the zone
        let assistee = self
            .entity
            .clients
            .get(&owner)
            .map(|c| c.assistee)
            .filter(|&a| a != 0)
            .and_then(|a| {
                self.entity
                    .clients
                    .values()
                    .find(|c| c.character_id == a)
                    .map(|c| c.id)
            });
        // an assistee in the zone takes the place of the group's and raid's assisters
        if let Some(c) = assistee {
            if self.bot_is_in_group_or_raid(owner, Some(c), false)
                && self
                    .entity
                    .clients
                    .get(&c)
                    .is_some_and(|c| c.vitals.aggro_count > 0)
            {
                assistees.push((owner, c));
            }
        } else if self.rules.b("Bots:AllowCrossGroupRaidAssist") {
            let name = eq_db_repos::latin1_decode(&self.entity.clients[&owner].name);
            // a raid: every client member with an aggro count that is a main assister
            if let Some(r) = self.raids.by_member(&name) {
                for m in r.members.iter().filter(|m| m.main_assister > 0) {
                    if let Some(c) = self.entity.by_name(m.name.as_bytes())
                        && self
                            .entity
                            .clients
                            .get(&c)
                            .is_some_and(|c| c.vitals.aggro_count > 0)
                        && !assistees.contains(&(c, c))
                    {
                        assistees.push((c, c));
                    }
                }
            } else {
                let Some(g) = self.groups.get_group_by_client_name(&name) else {
                    return false;
                };
                let assist = g.roles.main_assist.clone();
                if let Some(m) = g
                    .members
                    .iter()
                    .filter(|m| m.name.eq_ignore_ascii_case(&assist))
                    .find_map(|m| self.entity.by_name(m.name.as_bytes()))
                    && self
                        .entity
                        .clients
                        .get(&m)
                        .is_some_and(|c| c.vitals.aggro_count > 0)
                    && !assistees.contains(&(m, m))
                {
                    assistees.push((m, m));
                }
            }
        }
        let owner_pos = self.entity.clients[&owner].position;
        for &(haters_of, member) in &assistees {
            for hater in self.xtarget_haters(haters_of) {
                // a member that is pulling its own target does not give it to us
                let pulling = self.entity.npcs.values().any(|o| {
                    o.bot.as_deref().is_some_and(|b| {
                        b.owner == Some(member) && (b.orders.pulling || b.orders.returning)
                    })
                }) && self
                    .entity
                    .clients
                    .get(&member)
                    .and_then(|c| c.combat.target)
                    == Some(hater);
                let Some(h) = self.entity.npcs.get(&hater) else {
                    continue;
                };
                let d2 = (h.position[0] - owner_pos[0]).powi(2)
                    + (h.position[1] - owner_pos[1]).powi(2)
                    + (h.position[2] - owner_pos[2]).powi(2);
                if pulling || h.buffs.mezzed || d2 > leash || !h.combat.hate.contains(member) {
                    continue;
                }
                if let Some(n) = self.entity.npcs.get_mut(&id) {
                    n.combat.hate.add(hater, 1, 0);
                    crate::bot::ai::set_target(n, hater);
                    if let Some(b) = n.bot.as_deref_mut() {
                        b.orders.attacking = true;
                        b.process.auto_defend.disable();
                    }
                }
                // HasControllablePet(Attack): the pet joins in
                self.bot_pet_order(id, crate::bot::process::PetAi::Assist(hater));
                return true;
            }
        }
        false
    }
}

#[cfg(test)]
mod tests {
    /// bot.cpp:2610: the first pass only starts the awareness timer; when it is due the bot takes the enemy that hates
    /// its owner and fights it (attacking flag), once.
    #[tokio::test]
    async fn an_idle_bot_defends_its_owner() {
        let (mut s, owner, npc) = crate::spell_effects::tests::zone_fixture();
        s.rules.set("Bots:AllowCrossGroupRaidAssist", "false");
        crate::timer::set_for_test(1000);
        {
            let c = s.entity.clients.get_mut(&owner).unwrap();
            c.character_id = 42;
            c.vitals.aggro_count = 1;
        }
        let owner_pos = s.entity.clients[&owner].position;
        {
            let n = s.entity.npcs.get_mut(&npc).unwrap();
            n.position = owner_pos;
            n.combat.hate.add(owner, 1, 1);
        }
        let row = eq_db_repos::tables::bot_data::BotData {
            bot_id: 8,
            owner_id: 42,
            name: "Guardbot".into(),
            class_: 1,
            race: 1,
            level: 20,
            hp: 500,
            ..Default::default()
        };
        let bot = s
            .bot_spawn(crate::bot::spawn::bot_from_data(&row, None), owner)
            .await
            .unwrap();
        assert!(s.bot_try_auto_defend(bot, 562_500.0), "the timer starts");
        assert!(s.entity.npcs[&bot].combat.target.is_none());
        crate::timer::set_for_test(5000);
        assert!(s.bot_try_auto_defend(bot, 562_500.0));
        let n = &s.entity.npcs[&bot];
        assert_eq!(n.combat.target, Some(npc));
        assert!(n.combat.hate.contains(npc));
        assert!(n.bot.as_deref().unwrap().orders.attacking);
    }

    /// bot.cpp:2640: with `^setassistee` naming a character in the zone (here the owner itself, who is in its own
    /// group) the bot defends from that assistee's aggro even when the cross group rule is off, as the owner's
    /// xtarget haters say; an assistee that is not in the zone is the same as none.
    #[tokio::test]
    async fn the_assistee_of_the_owner_is_read() {
        let (mut s, owner, npc) = crate::spell_effects::tests::zone_fixture();
        s.rules.set("Bots:AllowCrossGroupRaidAssist", "false");
        crate::timer::set_for_test(1000);
        {
            let c = s.entity.clients.get_mut(&owner).unwrap();
            c.character_id = 42;
            c.assistee = 42;
            c.vitals.aggro_count = 1;
        }
        let owner_pos = s.entity.clients[&owner].position;
        {
            let n = s.entity.npcs.get_mut(&npc).unwrap();
            n.position = owner_pos;
            n.combat.hate.add(owner, 1, 1);
        }
        let row = eq_db_repos::tables::bot_data::BotData {
            bot_id: 8,
            owner_id: 42,
            name: "Guardbot".into(),
            class_: 1,
            race: 1,
            level: 20,
            hp: 500,
            ..Default::default()
        };
        let bot = s
            .bot_spawn(crate::bot::spawn::bot_from_data(&row, None), owner)
            .await
            .unwrap();
        assert!(s.bot_try_auto_defend(bot, 562_500.0));
        crate::timer::set_for_test(5000);
        assert!(s.bot_try_auto_defend(bot, 562_500.0));
        assert_eq!(s.entity.npcs[&bot].combat.target, Some(npc));
    }
}
