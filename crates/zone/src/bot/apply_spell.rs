//! `Bot::GetApplySpellList`, `Bot::ApplySpell`, `Bot::SetSpellDuration` (zone/bot.cpp:8546-8640): a bot (or a script
//! through `lua_bot.cpp`) puts a buff on, or sets the buff duration of, itself, its group or its raid group.

use crate::Server;

/// `ApplySpellType`
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ApplySpellType {
    Solo,
    Group,
    Raid,
}

/// `MAX_RAID_GROUPS`
const MAX_RAID_GROUPS: u32 = 12;

impl Server {
    /// `Bot::SendSpellAnim(target_id, spell_id)` (bot.cpp:8699): the spell's cast animation at the target, shown to the
    /// clients near the bot (`Range:SpellParticles`).
    pub fn bot_send_spell_anim(&mut self, bot: u16, target: u16, spell_id: u16) {
        if target == 0 || !self.spells.is_valid(u32::from(spell_id)) {
            return;
        }
        let Some(heading) = self.entity.npcs.get(&bot).map(|n| n.position[3]) else {
            return;
        };
        let mut a: eq_rof2::structs::emu::Action_Struct = eq_rof2::pod::zeroed();
        a.target = target;
        a.source = bot;
        a.r#type = 231;
        a.spell = spell_id;
        a.hit_heading = heading;
        let range = self.rules.i("Range:SpellParticles") as f32;
        self.entity.queue_close_clients(
            bot,
            false,
            range,
            eq_rof2::ops::OP_Action,
            eq_rof2::pod::bytes(&a),
        );
    }

    /// `Bot::GetApplySpellList(apply_type, allow_pets, is_raid_group_only)`: for a raid (the bot in a raid group) the
    /// clients of the raid (of its group only with `is_raid_group_only`), each with its pet and its bots; for a
    /// group the clients of the group likewise; else the bot, its pet and the bots whose owner's character id is the
    /// bot's own `CharacterID()`, which for a bot is its bot id (an upstream quirk, so usually none).
    pub fn bot_get_apply_spell_list(
        &self,
        bot: u16,
        apply_type: ApplySpellType,
        allow_pets: bool,
        is_raid_group_only: bool,
    ) -> Vec<u16> {
        let mut l = vec![];
        let me = self.mob_latin1_name(bot);
        let with = |s: &Self, client: u16, l: &mut Vec<u16>| {
            l.push(client);
            if allow_pets && let Some(p) = s.pet_of(client) {
                l.push(p);
            }
            if let Some(c) = s.entity.clients.get(&client) {
                l.extend(s.bots_of_character(c.character_id, 0));
            }
        };
        if apply_type == ApplySpellType::Raid
            && let Some(raid) = me.as_ref().and_then(|m| self.raids.by_member(m))
            && raid.group_of(me.as_deref().unwrap_or_default()) < MAX_RAID_GROUPS
        {
            let mine = raid.group_of(me.as_deref().unwrap_or_default());
            for m in &raid.members {
                let Some(client) = self
                    .entity
                    .by_name(m.name.as_bytes())
                    .filter(|id| self.entity.clients.contains_key(id))
                else {
                    continue;
                };
                if !is_raid_group_only || raid.group_of(&m.name) == mine {
                    with(self, client, &mut l);
                }
            }
        } else if apply_type == ApplySpellType::Group
            && let Some(g) = me
                .as_ref()
                .and_then(|m| self.groups.get_group_by_client_name(m))
        {
            for m in &g.members {
                if let Some(client) = self
                    .entity
                    .by_name(m.name.as_bytes())
                    .filter(|id| self.entity.clients.contains_key(id))
                {
                    with(self, client, &mut l);
                }
            }
        } else {
            l.push(bot);
            if allow_pets && let Some(p) = self.pet_of(bot) {
                l.push(p);
            }
            let bot_id = self
                .entity
                .npcs
                .get(&bot)
                .and_then(|n| n.bot.as_deref())
                .map_or(0, |b| b.bot_id);
            l.extend(self.bots_of_character(bot_id, 0));
        }
        l
    }

    /// `Bot::ApplySpell(spell_id, duration, level, apply_type, allow_pets, is_raid_group_only)`: each of the list gets
    /// `Mob::ApplySpellBuff`. shortcut: the `level` override of the buff is not passed on (`ActOp::ApplySpellBuff`
    /// has none).
    pub fn bot_apply_spell(
        &mut self,
        bot: u16,
        spell_id: i32,
        duration: i32,
        apply_type: ApplySpellType,
        allow_pets: bool,
        is_raid_group_only: bool,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = ()> + Send + '_>> {
        Box::pin(async move {
            for m in self.bot_get_apply_spell_list(bot, apply_type, allow_pets, is_raid_group_only)
            {
                self.quest_act(
                    m,
                    eq_quest_lua::ActOp::ApplySpellBuff {
                        spell: spell_id,
                        duration,
                    },
                )
                .await;
            }
        })
    }

    /// `Bot::SetSpellDuration(spell_id, duration, level, apply_type, allow_pets, is_raid_group_only)`: each of the list
    /// gets `Mob::SetBuffDuration` (with the level).
    #[allow(clippy::too_many_arguments)] // the C++ signature
    pub fn bot_set_spell_duration(
        &mut self,
        bot: u16,
        spell_id: i32,
        duration: i32,
        level: i32,
        apply_type: ApplySpellType,
        allow_pets: bool,
        is_raid_group_only: bool,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = ()> + Send + '_>> {
        Box::pin(async move {
            for m in self.bot_get_apply_spell_list(bot, apply_type, allow_pets, is_raid_group_only)
            {
                self.quest_act(
                    m,
                    eq_quest_lua::ActOp::SetBuffDuration {
                        spell: spell_id,
                        duration,
                        level,
                    },
                )
                .await;
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bot::spells::casting::tests::world;

    /// bot.cpp:8546: solo is the bot (and its pet), a group is its clients with their bots.
    #[tokio::test]
    async fn the_apply_list_follows_the_type() {
        let (mut s, bot, _npc, owner) = world().await;
        assert_eq!(
            s.bot_get_apply_spell_list(bot, ApplySpellType::Solo, true, true),
            vec![bot]
        );
        // not in a group: the group and raid lists are the solo one
        assert_eq!(
            s.bot_get_apply_spell_list(bot, ApplySpellType::Group, true, true),
            vec![bot]
        );
        let (me, you) = (
            s.mob_latin1_name(bot).unwrap(),
            s.mob_latin1_name(owner).unwrap(),
        );
        let mut g = crate::groups::Group::new(9, you.clone());
        g.add_member(you, 1, false);
        g.add_member(me, 2, false);
        s.groups.groups.insert(9, g);
        let l = s.bot_get_apply_spell_list(bot, ApplySpellType::Group, true, true);
        assert_eq!(l.first(), Some(&owner));
        assert!(
            l.contains(&bot),
            "the owner's bot comes with the owner: {l:?}"
        );
    }

    /// bot.cpp:8699: the animation goes to the clients near the bot, for a valid spell and a target.
    #[tokio::test]
    async fn a_spell_animation_reaches_the_clients_near() {
        let (mut s, bot, npc, owner) = world().await;
        s.spells
            .insert_for_test(crate::spell_effects::tests::spell(7003, 0, -5, 0, true));
        let seen = |s: &Server| {
            s.entity.clients[&owner]
                .outbox
                .iter()
                .any(|(op, _)| *op == eq_rof2::ops::OP_Action)
        };
        s.bot_send_spell_anim(bot, 0, 7003);
        s.bot_send_spell_anim(bot, npc, 9999);
        assert!(!seen(&s), "no target, no spell: nothing");
        s.bot_send_spell_anim(bot, npc, 7003);
        assert!(seen(&s));
    }
}
