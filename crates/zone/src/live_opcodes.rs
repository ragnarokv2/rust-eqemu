//! The client opcodes a real RoF2 client sends while playing that had no handler: client_packet.cpp
//! `Handle_OP_SetServerFilter` (`Client::ServerFilter`), `Handle_OP_TGB` (`OPTGB`),
//! `Handle_OP_WearChange`, `Handle_OP_PlayerStateAdd` / `Remove`, `Handle_OP_BoardBoat` /
//! `LeaveBoat`, `Handle_OP_AutoAttack2`, `Handle_OP_MercenaryTimerRequest`,
//! `Handle_OP_QueryUCSServerStatus`, and the tribute lists of
//! `Handle_Connect_OP_SendTributes` / `SendGuildTributes` (tribute.cpp).
//!
//! Opcodes upstream has no handler for (OP_CharInventory, OP_Unknown, OP_WorldObjectsSent after
//! the zone-in, ...) are not logged as unhandled any more (`upstream_opcodes.rs`). OP_FloatListThing
//! goes to upstream's cheat manager (`ProcessMovementHistory`), which is not ported: it is ignored.
//! Not ported: mercenaries. Elsewhere: the chat and combat filters where upstream calls `FilteredMessage*`
//! (filtered_msgs.rs, with the three checks of `MessageString`), tribute itself (tribute.rs), a boat that is
//! controlled by a client (client_process.rs), blocked buffs refusing a buff (`is_blocked_buff`).

use eq_db_repos::tables::{tribute_levels::TributeLevels, tributes::Tributes};
use eq_rof2::ops::*;

use crate::db::ok;
use crate::worldserver::chat;
use crate::{Server, log};

/// eqFilterMode
pub(crate) const HIDE: u8 = 0;
pub(crate) const SHOW: u8 = 1;
pub(crate) const SHOW_GROUP_ONLY: u8 = 2;
pub(crate) const SHOW_SELF_ONLY: u8 = 3;
/// `_FilterCount`
pub const FILTER_COUNT: usize = 29;
const TGB_ON: u32 = 293;
const TGB_OFF: u32 = 294;
/// Race::Boat and Race::Rowboat
pub(crate) const RACE_BOAT: u16 = 141;
pub(crate) const RACE_ROWBOAT: u16 = 502;
/// EQ::textures::weaponPrimary
const WEAPON_PRIMARY: u8 = 7;
pub(crate) const MAX_TRIBUTE_TIERS: usize = 10;

/// One `tributes` row with its `tribute_levels` (ZoneDatabase::LoadTributes).
#[derive(Clone)]
pub(crate) struct TributeData {
    pub id: u32,
    pub unknown: u32,
    pub name: String,
    pub description: String,
    pub is_guild: bool,
    /// (level, cost, item id)
    pub tiers: Vec<(u32, u32, u32)>,
}

impl crate::client::Client {
    /// Client::ServerFilter: the client's filter settings, as the C++ maps each one.
    pub fn apply_server_filter(&mut self, f: &[u32; FILTER_COUNT]) {
        let f0 = |v: u32| if v == 1 { SHOW } else { HIDE };
        let f1 = |v: u32| if v == 0 { SHOW } else { HIDE };
        let t = &mut self.filters;
        for i in [1, 2, 3, 4, 5, 6, 7, 14, 15, 16, 17] {
            t[i] = f0(f[i]);
        }
        t[8] = match f[8] {
            0 => SHOW,
            1 => HIDE,
            _ => SHOW_GROUP_ONLY,
        };
        t[9] = f1(f[9]);
        t[10] = match f[10] {
            0 => SHOW,
            1 => SHOW_SELF_ONLY,
            2 => SHOW_GROUP_ONLY,
            _ => HIDE,
        };
        for i in [11, 12, 13] {
            t[i] = match f[i] {
                0 => SHOW,
                1 => SHOW_SELF_ONLY,
                _ => HIDE,
            };
        }
        t[18] = f1(f[18]);
        // SoD and later (RoF2): the DOT filter has a group only mode
        t[19] = match f[19] {
            0 => SHOW,
            1 => SHOW_SELF_ONLY,
            2 => SHOW_GROUP_ONLY,
            _ => HIDE,
        };
        for i in [20, 21, 22, 23] {
            t[i] = f1(f[i]);
        }
        t[24] = match f[24] {
            0 => SHOW,
            1 => SHOW_SELF_ONLY,
            _ => HIDE,
        };
        for i in [25, 26, 27, 28] {
            t[i] = f1(f[i]);
        }
    }
}

/// MessageString's own filter checks: a hidden spell damage, melee crit, spell crit, damage shield
/// or focus effect message is dropped.
pub(crate) fn message_filtered(filters: &[u8; FILTER_COUNT], typ: u32) -> bool {
    (filters[13] == HIDE && typ == chat::NON_MELEE)
        || (filters[12] == HIDE && typ == chat::MELEE_CRIT)
        || (filters[11] == HIDE && typ == chat::SPELL_CRIT)
        || (filters[18] == HIDE && typ == chat::DAMAGE_SHIELD)
        || (filters[22] == HIDE && typ == chat::FOCUS_EFFECT)
}

impl Server {
    /// Handle_OP_SetServerFilter (connecting and connected)
    pub fn handle_set_server_filter(&mut self, id: u16, d: &[u8]) {
        let Some(f) = crate::client_packet::exact::<crate::structs::emu::SetServerFilter_Struct>(d)
        else {
            log!(
                Error,
                "Received invalid sized OP_SetServerFilter: got [{}], expected [{}]",
                d.len(),
                size_of::<crate::structs::emu::SetServerFilter_Struct>()
            );
            return;
        };
        let filters = f.filters;
        if let Some(c) = self.entity.clients.get_mut(&id) {
            c.apply_server_filter(&filters);
        }
    }

    /// Handle_OP_TGB + Client::OPTGB: 2 asks, 0 and 1 set the target group buff flag.
    pub fn handle_tgb(&mut self, id: u16, d: &[u8]) {
        if !self.rules.b("Character:EnableTGB") || d.len() < 4 {
            return;
        }
        let flag = u32::from_le_bytes([d[0], d[1], d[2], d[3]]);
        if let Some(c) = self.entity.clients.get_mut(&id) {
            if flag == 2 {
                let on = c.tgb;
                c.message_string(chat::WHITE, if on { TGB_ON } else { TGB_OFF });
            } else {
                c.tgb = flag != 0;
            }
        }
    }

    /// Mob::GetHerosForgeModel for a client: the item's (or ornament's) hero forge model of a
    /// worn texture slot, 1..=999 turned into the slot's model.
    fn client_heros_forge_model(&self, id: u16, material_slot: u8) -> u32 {
        if material_slot > WEAPON_PRIMARY {
            return 0;
        }
        // CalcSlotFromMaterial
        let slot = match material_slot {
            0 => 2,
            1 => 17,
            2 => 7,
            3 => 9,
            4 => 12,
            5 => 18,
            6 => 19,
            _ => 13,
        };
        let model = self
            .entity
            .clients
            .get(&id)
            .and_then(|c| c.items.inv.get(slot))
            .map_or(0, |i| {
                let ornament = i.ornament_hero_model;
                if ornament != 0 {
                    ornament
                } else {
                    i.item.HerosForgeModel
                }
            });
        if (1..=999).contains(&model) {
            model * 100 + u32::from(material_slot)
        } else {
            model
        }
    }

    /// Handle_OP_WearChange: the client tells the others how its worn item looks.
    pub fn handle_wear_change(&mut self, id: u16, d: &[u8]) {
        if d.len() != 27 {
            log!(
                Error,
                "Wrong size: OP_WearChange, size={}, expected 27",
                d.len()
            );
            return;
        }
        // WearChange_Struct {spawn_id u16, material u32, unknown06, elite_material, hero_forge_model, unknown18, color, wear_slot_id u8}
        if u16::from_le_bytes([d[0], d[1]]) != id {
            return;
        }
        let mut out = d.to_vec();
        let slot = d[26];
        if slot < WEAPON_PRIMARY {
            // RoF2 sends an incorrect hero forge model
            let m = self.client_heros_forge_model(id, slot);
            out[14..18].copy_from_slice(&m.to_le_bytes());
        }
        self.entity
            .queue_clients(Some(id), true, OP_WearChange, &out);
    }

    /// Handle_OP_PlayerStateAdd / Remove (PlayerState_Struct {spawn_id, state})
    pub fn handle_player_state(&mut self, id: u16, d: &[u8], add: bool) {
        if d.len() != 8 {
            log!(
                Error,
                "Wrong size: OP_PlayerState{}, size={}, expected 8",
                if add { "Add" } else { "Remove" },
                d.len()
            );
            return;
        }
        let state = u32::from_le_bytes([d[4], d[5], d[6], d[7]]);
        if let Some(c) = self.entity.clients.get_mut(&id) {
            if add {
                c.player_state |= state;
            } else {
                c.player_state &= !state;
            }
        }
        let op = if add {
            OP_PlayerStateAdd
        } else {
            OP_PlayerStateRemove
        };
        self.entity.queue_clients(Some(id), true, op, d);
    }

    /// Handle_OP_BoardBoat: the boat is named by its unclean name.
    pub fn handle_board_boat(&mut self, id: u16, d: &[u8]) {
        if d.len() <= 5 || d.len() > 64 {
            log!(
                Error,
                "Size mismatch in OP_BoardBoad. Expected greater than 5 less than 64, got [{}]",
                d.len()
            );
            return;
        }
        let name: Vec<u8> = d.iter().copied().take_while(|b| *b != 0).collect();
        let boat = self
            .entity
            .npcs
            .values()
            .find(|n| {
                n.name.eq_ignore_ascii_case(&name)
                    && (n.race == RACE_BOAT || n.race == RACE_ROWBOAT)
            })
            .map(|n| n.id);
        let Some(boat) = boat else { return };
        if let Some(c) = self.entity.clients.get_mut(&id) {
            c.controlling_boat_id = boat;
            c.message(
                chat::WHITE,
                &format!("Board boat: {}", String::from_utf8_lossy(&name)),
            );
        }
    }

    /// Handle_OP_LeaveBoat: the boat stops targeting the client, and the client no longer controls it.
    pub fn handle_leave_boat(&mut self, id: u16) {
        let boat = self
            .entity
            .clients
            .get(&id)
            .map_or(0, |c| c.controlling_boat_id);
        if let Some(n) = self.entity.npcs.get_mut(&boat)
            && n.combat.target == Some(id)
            && n.combat.hate.hate_of(id) == 0
        {
            n.combat.target = None;
        }
        if let Some(c) = self.entity.clients.get_mut(&id) {
            c.controlling_boat_id = 0;
        }
    }

    /// Handle_OP_MercenaryTimerRequest: a reply only exists with `Mercs:AllowMercs`, and mercenaries
    /// are not ported, so there is never a merc to report.
    pub fn handle_mercenary_timer_request(&mut self, id: u16, d: &[u8]) {
        if d.len() > 1 {
            if let Some(c) = self.entity.clients.get_mut(&id) {
                c.message(
                    chat::RED,
                    &format!(
                        "Size mismatch in OP_MercenaryTimerRequest expected 0 got {}",
                        d.len()
                    ),
                );
            }
            log!(
                Debug,
                "Size mismatch in OP_MercenaryTimerRequest expected 0 got [{}]",
                d.len()
            );
        }
    }

    /// Handle_OP_QueryUCSServerStatus: where the chat server is, once for chat and once for mail.
    pub fn handle_query_ucs_server_status(&mut self, id: u16) {
        if !self.zone.as_ref().is_some_and(|z| z.ucss_available) {
            return;
        }
        self.reconnect_ucs(id);
    }

    /// Client::ReconnectUCS: OP_SetChatServer and OP_SetChatServer2 (ucsRoF2Combined).
    pub fn reconnect_ucs(&mut self, id: u16) {
        let Some(c) = self.entity.clients.get_mut(&id) else {
            return;
        };
        // ucsRoF2Combined
        let buffer = format!(
            "{},{},{}.{},G{}",
            self.cfg.ucs_host,
            self.cfg.ucs_port,
            self.cfg.short_name,
            String::from_utf8_lossy(&c.name),
            c.mail_key
        );
        let mut p = buffer.into_bytes();
        p.push(0);
        c.queue(OP_SetChatServer, p.clone());
        c.queue(OP_SetChatServer2, p);
    }

    /// ZoneDatabase::LoadTributes (read once, when the first client asks)
    pub(crate) async fn tribute_list(&mut self) -> &[TributeData] {
        if self.tributes.is_none() {
            let db = self.db.clone();
            let (rows, levels): (Vec<Tributes>, Vec<TributeLevels>) = ok(
                async {
                    let mut c = db.conn().await?;
                    let rows = db
                        .repo::<Tributes>()
                        .get_where(&mut c, "1 = 1 ORDER BY `id`")
                        .await?;
                    let levels = db
                        .repo::<TributeLevels>()
                        .get_where(&mut c, "1 = 1 ORDER BY `tribute_id`, `level`")
                        .await?;
                    Ok((rows, levels))
                }
                .await,
                "LoadTributes",
            );
            let mut list: Vec<TributeData> = rows
                .into_iter()
                .map(|r| TributeData {
                    id: r.id,
                    unknown: r.unknown,
                    name: r.name,
                    description: r.descr,
                    is_guild: r.isguild != 0,
                    tiers: vec![],
                })
                .collect();
            for l in levels {
                match list.iter_mut().find(|t| t.id == l.tribute_id) {
                    None => log!(
                        Error,
                        "Error in LoadTributes: unknown tribute [{}] in tribute_levels",
                        l.tribute_id
                    ),
                    Some(t) if t.tiers.len() >= MAX_TRIBUTE_TIERS => log!(
                        Error,
                        "Error in LoadTributes: on tribute [{}]: more tiers defined than permitted",
                        l.tribute_id
                    ),
                    Some(t) => t.tiers.push((l.level, l.cost, l.item_id)),
                }
            }
            self.tributes = Some(list);
        }
        self.tributes.as_deref().unwrap_or(&[])
    }

    /// Client::SendTributes: one OP_TributeInfo per tribute that is not a guild tribute (the numbers
    /// are in network byte order, as the C++ sends them; tribute itself is tribute.rs).
    pub async fn send_tributes(&mut self, id: u16) {
        let packets: Vec<Vec<u8>> = self
            .tribute_list()
            .await
            .iter()
            .filter(|t| !t.is_guild)
            .map(|t| {
                let mut p = t.id.to_be_bytes().to_vec();
                // tier_count is the table's `unknown` column
                p.extend(t.unknown.to_be_bytes());
                let mut tiers = vec![0u8; MAX_TRIBUTE_TIERS * 12];
                for (i, (level, cost, item)) in t.tiers.iter().enumerate() {
                    tiers[i * 12..i * 12 + 4].copy_from_slice(&level.to_be_bytes());
                    tiers[i * 12 + 4..i * 12 + 8].copy_from_slice(&item.to_be_bytes());
                    tiers[i * 12 + 8..i * 12 + 12].copy_from_slice(&cost.to_be_bytes());
                }
                p.extend(tiers);
                p.extend(t.name.as_bytes());
                p.push(0);
                p
            })
            .collect();
        if let Some(c) = self.entity.clients.get_mut(&id) {
            for p in packets {
                c.queue(OP_TributeInfo, p);
            }
        }
    }

    /// Client::SendGuildTributes: one OP_SendGuildTributes per guild tribute (upstream keeps the
    /// gaps of tiers above the level cap and cuts the last letter of the name: kept).
    pub async fn send_guild_tributes(&mut self, id: u16) {
        let guild_id = self.entity.clients.get(&id).map_or(0, |c| c.guild_id);
        let cap = self.rules.i("Character:MaxLevel") as u32;
        let use_cap = self.rules.b("Guild:UseCharacterMaxLevelForGuildTributes");
        let packets: Vec<Vec<u8>> = self
            .tribute_list()
            .await
            .iter()
            .filter(|t| t.is_guild)
            .map(|t| {
                // GuildTributeAbility_Struct {guild_id, ability {tribute_id, tier_count, tiers[10], name[]}}
                let mut tier_count = t.tiers.len() as u32;
                let mut gid = 0u32;
                let mut tiers = vec![0u8; MAX_TRIBUTE_TIERS * 12];
                for (i, (level, cost, item)) in t.tiers.iter().enumerate() {
                    if use_cap && *level > cap {
                        tier_count -= 1;
                        continue;
                    }
                    gid = guild_id;
                    tiers[i * 12..i * 12 + 4].copy_from_slice(&level.to_be_bytes());
                    tiers[i * 12 + 4..i * 12 + 8].copy_from_slice(&item.to_be_bytes());
                    tiers[i * 12 + 8..i * 12 + 12].copy_from_slice(&cost.to_be_bytes());
                }
                let mut p = gid.to_le_bytes().to_vec();
                let ability_tier_count = if gid != 0 || !t.tiers.is_empty() {
                    tier_count
                } else {
                    0
                };
                p.extend(t.id.to_be_bytes());
                p.extend(ability_tier_count.to_be_bytes());
                p.extend(tiers);
                // strn0cpy(name, name, len): all but the last letter
                let name = t.name.as_bytes();
                p.extend(&name[..name.len().saturating_sub(1)]);
                p.push(0);
                p
            })
            .collect();
        if let Some(c) = self.entity.clients.get_mut(&id) {
            for p in packets {
                c.queue(OP_SendGuildTributes, p);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::client::{Client, ClientState, ConnState};

    fn fixture() -> (Server, u16, u16) {
        crate::timer::set_for_test(0);
        let (mut s, _) = crate::itest::server(
            0,
            crate::itest::dead_db(),
            vec![crate::itest::test_zone_row()],
        );
        s.zone = Some(crate::zone::Zone::new(
            &s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0,
        ));
        let mk = |s: &mut Server| {
            let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
            c.client_state = ClientState::Connected;
            c.conn_state = ConnState::ClientConnectFinished;
            s.entity.add_client(c)
        };
        let (a, b) = (mk(&mut s), mk(&mut s));
        (s, a, b)
    }

    fn out(s: &mut Server, id: u16, op: eq_rof2::EmuOp) -> Vec<Vec<u8>> {
        let c = s.entity.clients.get_mut(&id).unwrap();
        let (hit, rest): (Vec<_>, Vec<_>) = c.outbox.drain(..).partition(|(o, _)| *o == op);
        c.outbox.extend(rest);
        hit.into_iter().map(|(_, b)| b).collect()
    }

    #[test]
    fn server_filters_follow_the_upstream_mapping() {
        let (mut s, a, _) = fixture();
        let mut f = [0u32; FILTER_COUNT];
        f[1] = 1; // guild chat shown
        f[8] = 2; // pc spells: group only
        f[10] = 1; // bard songs: mine only
        f[13] = 2; // spell damage: hide
        f[19] = 2; // dots: group only
        f[25] = 1; // item speech hidden
        let mut b = Vec::new();
        for v in f {
            b.extend(v.to_le_bytes());
        }
        s.handle_set_server_filter(a, &b);
        let t = s.entity.clients[&a].filters;
        assert_eq!(
            (t[1], t[2], t[8], t[9], t[10], t[13], t[19], t[24], t[25]),
            (
                SHOW,
                HIDE,
                SHOW_GROUP_ONLY,
                SHOW,
                SHOW_SELF_ONLY,
                HIDE,
                SHOW_GROUP_ONLY,
                SHOW,
                HIDE
            )
        );
        // a hidden spell damage message is dropped by MessageString
        assert!(message_filtered(&t, chat::NON_MELEE));
        assert!(!message_filtered(&t, chat::WHITE));
        let mut hidden = [SHOW; FILTER_COUNT];
        hidden[18] = HIDE;
        hidden[22] = HIDE;
        assert!(message_filtered(&hidden, chat::DAMAGE_SHIELD));
        assert!(message_filtered(&hidden, chat::FOCUS_EFFECT));
        assert!(!message_filtered(
            &[SHOW; FILTER_COUNT],
            chat::DAMAGE_SHIELD
        ));
        // a wrong size changes nothing
        s.handle_set_server_filter(a, &[0; 8]);
        assert_eq!(s.entity.clients[&a].filters, t);
    }

    #[test]
    fn opcodes_upstream_does_not_handle_are_not_reported_as_unhandled() {
        use crate::upstream_opcodes::{UPSTREAM_CONNECTED, UPSTREAM_CONNECTING};
        // handled upstream in the connected state, so a missing handler here would be a gap
        for op in [
            "OP_WearChange",
            "OP_PlayerStateAdd",
            "OP_TGB",
            "OP_BoardBoat",
            "OP_GMTraining",
        ] {
            assert!(UPSTREAM_CONNECTED.contains(&op), "{op}");
        }
        // dropped upstream in the state the real client sent them in
        assert!(!UPSTREAM_CONNECTED.contains(&"OP_WorldObjectsSent"));
        assert!(!UPSTREAM_CONNECTED.contains(&"OP_SendExpZonein"));
        assert!(!UPSTREAM_CONNECTING.contains(&"OP_CharInventory"));
        assert!(!UPSTREAM_CONNECTING.contains(&"OP_QueryUCSServerStatus"));
        assert!(UPSTREAM_CONNECTING.contains(&"OP_SendTributes"));
    }

    #[test]
    fn tgb_asks_and_sets() {
        let (mut s, a, _) = fixture();
        s.handle_tgb(a, &1u32.to_le_bytes());
        assert!(s.entity.clients[&a].tgb);
        s.handle_tgb(a, &2u32.to_le_bytes());
        assert_eq!(out(&mut s, a, OP_SimpleMessage).len(), 1);
        s.handle_tgb(a, &0u32.to_le_bytes());
        assert!(!s.entity.clients[&a].tgb);
    }

    #[test]
    fn wear_change_and_player_state_reach_the_other_clients_only() {
        let (mut s, a, b) = fixture();
        let mut wc = vec![0u8; 27];
        wc[0..2].copy_from_slice(&a.to_le_bytes());
        wc[26] = 13;
        s.handle_wear_change(a, &wc);
        assert_eq!(out(&mut s, b, OP_WearChange), vec![wc.clone()]);
        assert!(out(&mut s, a, OP_WearChange).is_empty());
        // another client's id, or a bad size, is not relayed
        wc[0..2].copy_from_slice(&b.to_le_bytes());
        s.handle_wear_change(a, &wc);
        s.handle_wear_change(a, &wc[..10]);
        assert!(out(&mut s, b, OP_WearChange).is_empty());
        let mut ps = u32::from(a).to_le_bytes().to_vec();
        ps.extend(4u32.to_le_bytes());
        s.handle_player_state(a, &ps, true);
        assert_eq!(s.entity.clients[&a].player_state, 4);
        assert_eq!(out(&mut s, b, OP_PlayerStateAdd), vec![ps.clone()]);
        s.handle_player_state(a, &ps, false);
        assert_eq!(s.entity.clients[&a].player_state, 0);
        assert_eq!(out(&mut s, b, OP_PlayerStateRemove), vec![ps]);
    }

    #[test]
    fn leaving_the_zone_and_the_small_replies() {
        let (mut s, a, b) = fixture();
        // a boat that does not exist: nothing happens, and leaving clears the id
        s.entity.clients.get_mut(&a).unwrap().controlling_boat_id = 9;
        s.handle_board_boat(a, b"a_boat006\0");
        s.handle_leave_boat(a);
        assert_eq!(s.entity.clients[&a].controlling_boat_id, 0);
        // the mercenary timer request is quiet (no mercenaries), a bad size is told
        s.handle_mercenary_timer_request(b, &[]);
        assert!(s.entity.clients[&b].outbox.is_empty());
        s.handle_mercenary_timer_request(b, &[0; 4]);
        assert_eq!(s.entity.clients[&b].outbox.len(), 1);
    }

    #[test]
    fn the_chat_server_is_sent_when_the_ucs_is_up() {
        let (mut s, a, _) = fixture();
        s.cfg.ucs_host = "chat.example".into();
        s.cfg.ucs_port = 7778;
        s.cfg.short_name = "world".into();
        {
            let c = s.entity.clients.get_mut(&a).unwrap();
            c.name = b"Tester".to_vec();
            c.mail_key = "ABCD".into();
        }
        s.handle_query_ucs_server_status(a);
        assert!(out(&mut s, a, OP_SetChatServer).is_empty(), "UCS not up");
        s.zone.as_mut().unwrap().ucss_available = true;
        s.handle_query_ucs_server_status(a);
        let want = b"chat.example,7778,world.Tester,GABCD\0".to_vec();
        assert_eq!(out(&mut s, a, OP_SetChatServer), vec![want.clone()]);
        assert_eq!(out(&mut s, a, OP_SetChatServer2), vec![want.clone()]);
        // Client::ReconnectUCS: world's UCS status reaches every client here. Before, only a
        // client that asked was told
        let mut u: crate::structs::emu::UCSServerStatus_Struct = crate::pod::zeroed();
        u.available = 1;
        u.timestamp = 5;
        s.world_handle_message(
            crate::servertalk::OP_UCS_SERVER_STATUS_REPLY,
            crate::pod::bytes(&u),
        );
        assert_eq!(out(&mut s, a, OP_SetChatServer), vec![want]);
    }

    #[tokio::test]
    async fn the_tribute_lists_are_sent_from_the_tables_when_there_are_any() {
        let (mut s, a, _) = fixture();
        s.tributes = Some(vec![
            TributeData {
                id: 7,
                unknown: 2,
                name: "Might".into(),
                description: String::new(),
                is_guild: false,
                tiers: vec![(1, 100, 55)],
            },
            TributeData {
                id: 8,
                unknown: 1,
                name: "Hall".into(),
                description: String::new(),
                is_guild: true,
                tiers: vec![(1, 5, 6)],
            },
        ]);
        s.send_tributes(a).await;
        let t = out(&mut s, a, OP_TributeInfo);
        assert_eq!(t.len(), 1);
        assert_eq!(&t[0][0..4], &7u32.to_be_bytes());
        assert_eq!(&t[0][4..8], &2u32.to_be_bytes());
        assert_eq!(&t[0][8..12], &1u32.to_be_bytes());
        assert_eq!(&t[0][t[0].len() - 6..], b"Might\0");
        s.send_guild_tributes(a).await;
        let g = out(&mut s, a, OP_SendGuildTributes);
        assert_eq!(g.len(), 1);
        assert_eq!(
            &g[0][g[0].len() - 4..],
            b"Hal\0",
            "the last letter is cut, as upstream does"
        );
    }
}
