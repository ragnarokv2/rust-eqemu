//! The bots of the zone and their owners: `EntityList::GetBotByBotID`, `GetBotOwnerByBotEntityID`,
//! `GetBotOwnerByBotID`, `Bot::SpawnedBotCount`, `GetBotByBotClientOwnerAndBotName`, `GetOwner`, `GetOwnerOrSelf`,
//! `SetFollowMob`, `SetLeashOwner`; a client leaving (`ProcessClientZoneChange`, `ProcessBotOwnerRefDelete`) and a bot
//! zoning (`Bot::Zone`, `Bot::Camp`); `ProcessBotInspectionRequest`; `ShowSpawnWindow` is in commands/track.rs.
//!
//! The bot list of the C++ is the NPC list here (a bot is an NPC with `bot` set), so `EntityList::RemoveBot` is
//! the removal of the entity (entity.rs).

use crate::Server;
use crate::inventory_profile::invslot;

/// `InspectResponse_Struct`: {TargetID, playerid, itemnames[23][64], itemicons[23], text[288]}
const INSPECT_RESPONSE: usize = 1860;
const INSPECT_ICONS: usize = 1480;
const INSPECT_TEXT: usize = 1572;

impl Server {
    /// `EntityList::GetBotByBotID(bot_id)`
    #[allow(dead_code)] // the Lua entity list (GetBotOwnerBy*), `GetOwnerOrSelf` and the AI (ai.rs: SetFollowMob, SetLeashOwner): no caller here yet
    pub(crate) fn bot_by_bot_id(&self, bot_id: u32) -> Option<u16> {
        self.entity
            .npcs
            .iter()
            .find(|(_, n)| n.bot.as_deref().is_some_and(|b| b.bot_id == bot_id))
            .map(|(&id, _)| id)
    }

    /// `Bot::GetOwner()` (the client): `_botOwner`, which a bot loses with `ProcessBotOwnerRefDelete`.
    pub(crate) fn bot_get_owner(&self, bot: u16) -> Option<u16> {
        self.entity
            .npcs
            .get(&bot)
            .and_then(|n| n.bot.as_deref())
            .and_then(|b| b.owner)
            .filter(|o| self.entity.clients.contains_key(o))
    }

    /// `Bot::GetOwnerOrSelf()`: the owner, else the bot.
    #[allow(dead_code)] // the Lua entity list (GetBotOwnerBy*), `GetOwnerOrSelf` and the AI (ai.rs: SetFollowMob, SetLeashOwner): no caller here yet
    pub(crate) fn bot_owner_or_self(&self, bot: u16) -> u16 {
        self.bot_get_owner(bot).unwrap_or(bot)
    }

    /// `EntityList::GetBotOwnerByBotEntityID(entity_id)`: the owning client of the bot with this entity id.
    #[allow(dead_code)] // the Lua entity list (GetBotOwnerBy*), `GetOwnerOrSelf` and the AI (ai.rs: SetFollowMob, SetLeashOwner): no caller here yet
    pub(crate) fn bot_owner_by_entity_id(&self, entity_id: u16) -> Option<u16> {
        if entity_id == 0
            || !self
                .entity
                .npcs
                .get(&entity_id)
                .is_some_and(|n| n.bot.is_some())
        {
            return None;
        }
        self.bot_get_owner(entity_id)
    }

    /// `EntityList::GetBotOwnerByBotID(bot_id)`
    #[allow(dead_code)] // the Lua entity list (GetBotOwnerBy*), `GetOwnerOrSelf` and the AI (ai.rs: SetFollowMob, SetLeashOwner): no caller here yet
    pub(crate) fn bot_owner_by_bot_id(&self, bot_id: u32) -> Option<u16> {
        if bot_id == 0 {
            return None;
        }
        self.bot_by_bot_id(bot_id)
            .and_then(|b| self.bot_get_owner(b))
    }

    /// `EntityList::GetBotListByCharacterID(owner, class_id)`: the bots of the owner (who is here), of a class (0 for
    /// all).
    pub(crate) fn bots_of_character(&self, character_id: u32, class_id: u8) -> Vec<u16> {
        if character_id == 0 {
            return vec![];
        }
        let mut v: Vec<u16> = self
            .entity
            .npcs
            .iter()
            .filter(|(id, n)| {
                let id = **id;
                n.bot.as_deref().is_some_and(|b| {
                    b.owner_character_id == character_id
                        && self.bot_get_owner(id).is_some()
                        && (class_id == 0 || n.class_ == class_id)
                })
            })
            .map(|(&id, _)| id)
            .collect();
        v.sort_unstable();
        v
    }

    /// `Bot::SpawnedBotCount(owner_id, class_id)`
    pub(crate) fn bot_spawned_count(&self, owner_id: u32, class_id: u8) -> u32 {
        self.bots_of_character(owner_id, class_id).len() as u32
    }

    /// `Bot::GetBotByBotClientOwnerAndBotName(c, botName)`: the bot of the client with this clean name.
    #[allow(dead_code)] // the Lua entity list (GetBotOwnerBy*), `GetOwnerOrSelf` and the AI (ai.rs: SetFollowMob, SetLeashOwner): no caller here yet
    pub(crate) fn bot_by_client_owner_and_name(&self, client: u16, name: &str) -> Option<u16> {
        let cid = self.entity.clients.get(&client)?.character_id;
        self.bots_of_character(cid, 0)
            .into_iter()
            .find(|&b| self.bot_clean_name(b) == name)
    }

    /// `Bot::SetFollowMob(leash_owner)`: the mob the bot follows (`GetFollowID()` when it is here), else the leash
    /// owner, whom it then follows.
    pub(crate) fn bot_set_follow_mob(&mut self, bot: u16, leash_owner: u16) -> u16 {
        let follow = self.entity.npcs.get(&bot).map_or(0, |n| n.follow_id);
        if follow != 0 && self.entity.mob_ref(follow).is_some() {
            return follow;
        }
        if let Some(n) = self.entity.npcs.get_mut(&bot) {
            n.follow_id = leash_owner;
        }
        leash_owner
    }

    /// `Bot::SetLeashOwner(bot_owner, bot_group, raid, r_group)`: the leader of the raid group when it is a client,
    /// else the leader of the bot's group when it is a client, else the owner.
    pub(crate) fn bot_set_leash_owner(&self, bot: u16, bot_owner: u16) -> u16 {
        let name = self.mob_latin1_name(bot).unwrap_or_default();
        let leader_client = |leader: &str| self.entity.by_name(leader.as_bytes());
        if let Some(r) = self.raids.by_member(&name) {
            let gid = r.group_of(&name);
            if gid < crate::raids::MAX_RAID_GROUPS
                && let Some(l) = r.group_leader(gid)
            {
                return leader_client(&l.name).unwrap_or(bot_owner);
            }
        }
        if let Some(g) = self.groups.get_group_by_client_name(&name) {
            return leader_client(&g.leader_name).unwrap_or(bot_owner);
        }
        bot_owner
    }

    /// `Bot::ProcessBotInspectionRequest(inspectedBot, client)`: the bot's equipment names and icons and its inspect
    /// message, to the client.
    pub(crate) fn bot_inspection_request(&mut self, bot: u16, client: u16) {
        let Some(n) = self.entity.npcs.get(&bot) else {
            return;
        };
        let Some(b) = n.bot.as_deref() else {
            return;
        };
        let mut p = vec![0u8; INSPECT_RESPONSE];
        p[0..4].copy_from_slice(&n.npc_type.npc_id.to_le_bytes());
        p[4..8].copy_from_slice(&u32::from(bot).to_le_bytes());
        for slot in invslot::EQUIPMENT_BEGIN..=invslot::EQUIPMENT_END {
            let i = slot as usize;
            let (name, icon) = b
                .worn
                .iter()
                .find(|w| w.slot == slot)
                .map_or((vec![], 0xFFFF_FFFF), |w| {
                    (crate::pod::cstr(&w.item.Name), w.item.Icon)
                });
            let k = name.len().min(63);
            p[8 + 64 * i..8 + 64 * i + k].copy_from_slice(&name[..k]);
            p[INSPECT_ICONS + 4 * i..INSPECT_ICONS + 4 * i + 4]
                .copy_from_slice(&icon.to_le_bytes());
        }
        let text = &b.orders.inspect_message;
        let k = text.len().min(255);
        p[INSPECT_TEXT..INSPECT_TEXT + k].copy_from_slice(&text[..k]);
        if let Some(c) = self.entity.clients.get_mut(&client) {
            c.queue(eq_rof2::ops::OP_InspectAnswer, p);
        }
    }

    /// `Bot::Zone()`: the group and the raid are told (they keep the bot by name), the bot is saved and goes.
    pub(crate) async fn bot_zone(&mut self, bot: u16) {
        self.bot_save(bot).await;
        self.bot_depop(bot);
    }

    /// `Bot::ProcessClientZoneChange(botOwner)`: the bots of a client that zones go with it when they are in its raid
    /// or its group, and are camped otherwise.
    pub(crate) async fn bot_process_client_zone_change(&mut self, client: u16) {
        let Some(c) = self.entity.clients.get(&client) else {
            return;
        };
        let (cid, owner_name) = (c.character_id, eq_db_repos::latin1_decode(&c.name));
        for b in self.bots_of_character(cid, 0) {
            let name = self.mob_latin1_name(b).unwrap_or_default();
            if self.raid_id_of(&name).is_some() {
                self.bot_zone(b).await;
            } else if let Some(g) = self.groups.get_group_by_client_name(&name) {
                if g.has_member(&owner_name) {
                    // leaders and members alike: the bots of the owner zone with it
                    if self.bot_owner_character_id(b) == cid {
                        self.bot_zone(b).await;
                    } else {
                        self.bot_camp(b, false).await;
                    }
                } else {
                    self.bot_camp(b, false).await;
                }
            } else {
                self.bot_camp(b, false).await;
            }
        }
    }

    /// `Bot::ProcessBotOwnerRefDelete(botOwner)`: the client goes away: its bots lose their target and their owner
    /// and zone.
    pub(crate) async fn bot_process_owner_ref_delete(&mut self, client: u16) {
        let Some(cid) = self.entity.clients.get(&client).map(|c| c.character_id) else {
            return;
        };
        for b in self.bots_of_character(cid, 0) {
            if let Some(n) = self.entity.npcs.get_mut(&b) {
                n.combat.target = None;
                if let Some(s) = n.bot.as_deref_mut() {
                    s.owner = None;
                }
            }
            self.bot_zone(b).await;
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::bot::spells::casting::tests::world;

    /// Death (with a corpse) and Sacrifice give the client a new id: its bots go with it, as they do upstream where
    /// they hold the client by pointer. Before, they kept the old id, which the corpse and then a stranger had: the
    /// bot stayed in the zone when its owner left, and its gear could be had a second time.
    #[tokio::test]
    async fn a_bot_keeps_its_owner_when_the_owner_dies() {
        let (mut s, bot, _npc, owner) = world().await;
        s.entity.npcs.get_mut(&bot).unwrap().follow_id = owner;
        let new = s.entity.rekey_client(owner).unwrap();
        assert_eq!(s.bot_get_owner(bot), Some(new));
        assert_eq!(s.entity.npcs[&bot].follow_id, new);
        assert_eq!(s.spawned_bots_of(new), vec![bot]);
    }

    /// `Bot::Process` returns false for a bot without an owner (bot.cpp:1660) and the zone removes it; the owner's
    /// spawned bots are those that have one (bot.cpp:7580). Before, it stayed for good.
    #[tokio::test]
    async fn a_bot_without_an_owner_leaves_the_zone() {
        let (mut s, bot, _npc, owner) = world().await;
        s.entity
            .npcs
            .get_mut(&bot)
            .unwrap()
            .bot
            .as_deref_mut()
            .unwrap()
            .owner = None;
        assert!(s.spawned_bots_of(owner).is_empty());
        s.bot_process(bot).await;
        assert!(s.entity.npcs[&bot].p_depop);
    }

    /// bot.cpp:3991, 7167, 7503-7545, 3490-3515: the bots of the zone by id, owner and name; the owner of a bot; the
    /// count of an owner's spawned bots (by class); the follow mob and the leash owner.
    #[tokio::test]
    async fn the_bots_of_the_zone_and_their_owners() {
        let (mut s, bot, npc, owner) = world().await;
        s.entity.clients.get_mut(&owner).unwrap().name = b"Owner".to_vec();
        let name = s.bot_clean_name(bot);
        assert_eq!(s.bot_by_bot_id(7), Some(bot));
        assert_eq!(s.bot_by_bot_id(8), None);
        assert_eq!(s.bot_get_owner(bot), Some(owner));
        assert_eq!(s.bot_owner_or_self(bot), owner);
        assert_eq!(s.bot_owner_or_self(npc), npc);
        assert_eq!(s.bot_owner_by_entity_id(bot), Some(owner));
        assert_eq!(s.bot_owner_by_entity_id(npc), None);
        assert_eq!(s.bot_owner_by_entity_id(0), None);
        assert_eq!(s.bot_owner_by_bot_id(7), Some(owner));
        assert_eq!(s.bot_owner_by_bot_id(0), None);
        assert_eq!(s.bot_spawned_count(42, 0), 1);
        assert_eq!(s.bot_spawned_count(42, 1), 1);
        assert_eq!(s.bot_spawned_count(42, 2), 0);
        assert_eq!(s.bot_spawned_count(0, 0), 0);
        assert_eq!(s.bot_by_client_owner_and_name(owner, &name), Some(bot));
        assert_eq!(s.bot_by_client_owner_and_name(owner, "Nobody"), None);
        // the follow mob: the one followed, else the leash owner (who is then followed)
        assert_eq!(s.bot_set_follow_mob(bot, owner), owner);
        assert_eq!(s.entity.npcs[&bot].follow_id, owner);
        s.entity.npcs.get_mut(&bot).unwrap().follow_id = npc;
        assert_eq!(s.bot_set_follow_mob(bot, owner), npc);
        s.entity.npcs.get_mut(&bot).unwrap().follow_id = 999;
        assert_eq!(s.bot_set_follow_mob(bot, owner), owner);
        // the leash owner: the owner alone, or the leader of the group when it is a client
        assert_eq!(s.bot_set_leash_owner(bot, owner), owner);
        let mut g = crate::groups::Group::new(2, "Leader".into());
        g.add_member("Leader".into(), 1, false);
        g.add_member(name, 0, false);
        s.groups.groups.insert(2, g);
        // the leader is no client here: the owner leads the leash
        assert_eq!(s.bot_set_leash_owner(bot, owner), owner);
        s.entity.clients.get_mut(&owner).unwrap().name = b"Leader".to_vec();
        assert_eq!(s.bot_set_leash_owner(bot, 77), owner);
    }

    /// bot.cpp:7317: the inspection of a bot answers with its worn items' names and icons and its inspect text.
    #[tokio::test]
    async fn a_bot_is_inspected() {
        let (mut s, bot, _npc, owner) = world().await;
        let mut sword: eq_rof2::structs::emu::ItemData = eq_rof2::pod::zeroed();
        sword.ID = 5001;
        sword.Icon = 777;
        crate::pod::strcpy(&mut sword.Name, b"Rusty Sword");
        {
            let b = s
                .entity
                .npcs
                .get_mut(&bot)
                .unwrap()
                .bot
                .as_deref_mut()
                .unwrap();
            b.worn.push(crate::bot::WornItem {
                slot: 13,
                item: std::sync::Arc::new(sword),
                color: 0,
                inst: None,
                charges: 1,
            });
            b.orders.inspect_message = b"Hello".to_vec();
        }
        s.entity.clients.get_mut(&owner).unwrap().outbox.clear();
        let mut d = u32::from(bot).to_le_bytes().to_vec();
        d.extend([0, 0]);
        d.truncate(4);
        s.handle_inspect_request(owner, &d).await;
        let (_, p) = s.entity.clients[&owner]
            .outbox
            .iter()
            .find(|(op, _)| *op == eq_rof2::ops::OP_InspectAnswer)
            .expect("an answer")
            .clone();
        assert_eq!(p.len(), 1860);
        assert_eq!(
            u32::from_le_bytes(p[4..8].try_into().unwrap()),
            u32::from(bot)
        );
        assert_eq!(&p[8 + 64 * 13..8 + 64 * 13 + 11], b"Rusty Sword");
        assert_eq!(
            u32::from_le_bytes(p[1480 + 52..1480 + 56].try_into().unwrap()),
            777
        );
        // an empty slot has no name and the icon 0xFFFFFFFF
        assert_eq!(p[8], 0);
        assert_eq!(
            u32::from_le_bytes(p[1480..1484].try_into().unwrap()),
            0xFFFF_FFFF
        );
        assert_eq!(&p[1572..1577], b"Hello");
    }

    /// bot.cpp:7262, 5734, 6981: a client that zones takes its bots of the raid or group with it and camps the
    /// others; a client that goes takes its bots' owner away and zones them.
    #[tokio::test]
    async fn the_bots_follow_a_zoning_owner_or_are_camped() {
        let (mut s, bot, _npc, owner) = world().await;
        s.entity.clients.get_mut(&owner).unwrap().name = b"Owner".to_vec();
        let name = s.bot_clean_name(bot);
        // no group: camped
        s.bot_process_client_zone_change(owner).await;
        assert!(s.entity.npcs[&bot].p_depop);
        s.entity.npcs.get_mut(&bot).unwrap().p_depop = false;
        {
            // Depop forgot the owner
            let b = s
                .entity
                .npcs
                .get_mut(&bot)
                .unwrap()
                .bot
                .as_deref_mut()
                .unwrap();
            b.owner = Some(owner);
            b.owner_character_id = 42;
        }
        // in the group of the owner: zoned (it stays in the group by name)
        let mut g = crate::groups::Group::new(2, "Owner".into());
        g.add_member("Owner".into(), 42, false);
        g.add_member(name.clone(), 0, false);
        s.groups.groups.insert(2, g);
        s.bot_process_client_zone_change(owner).await;
        assert!(s.entity.npcs[&bot].p_depop);
        assert!(s.groups.get_group_by_client_name(&name).is_some());
        // the owner goes: the bots lose it
        s.entity.npcs.get_mut(&bot).unwrap().p_depop = false;
        {
            // Depop forgot the owner
            let b = s
                .entity
                .npcs
                .get_mut(&bot)
                .unwrap()
                .bot
                .as_deref_mut()
                .unwrap();
            b.owner = Some(owner);
            b.owner_character_id = 42;
        }
        s.bot_process_owner_ref_delete(owner).await;
        let n = &s.entity.npcs[&bot];
        assert!(n.p_depop && n.bot.as_deref().unwrap().owner.is_none());
    }
}
