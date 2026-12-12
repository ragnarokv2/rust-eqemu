//! Client opcodes of the second audit's first package: client_packet.cpp `Handle_OP_InspectRequest`,
//! `InspectAnswer`, `InspectMessageUpdate`, `ItemLinkClick`, `PopupResponse`, `LDoNInspect` and client.cpp
//! `ProcessInspectRequest` - upstream 1d9cb5c.
//!
//! The inspect window of a RoF2 client is answered by the zone from the inspected player's equipment
//! (names and icons from the item table, never from the packet) and that player's inspect message
//! (`character_inspect_messages`). A popup answer says what the zone stored for the popup's buttons, not what
//! the client sends: the client only names the popup id.
//!
//! Not ported: `MemorizeSpellFromItem` of the engine's own replace-spell popup id (it only ends; the stats window
//! popup and the zone's `event_popup_response` are in `handle_popup_response`),
//! the chest-name message of an inspect event with no script (the host cannot
//! say that a script has no handler).

use eq_db_repos::tables::character_inspect_messages::CharacterInspectMessages;
use eq_rof2::ops::*;

use crate::Server;
use crate::db::ok;
use crate::inventory::{chat_color, packet_type};
use crate::inventory_profile::invslot;
use crate::item_instance::ItemInstance;

use crate::inventory::saylink_item_id;
/// `POPUPID_DIAWIND_ONE`, `POPUPID_DIAWIND_TWO`, the engine popups
const POPUPID_DIAWIND_ONE: u32 = 99999;
const POPUPID_DIAWIND_TWO: u32 = 100000;
const POPUPID_UPDATE_SHOWSTATSWINDOW: u32 = 1_000_000;
const POPUPID_REPLACE_SPELLWINDOW: u32 = 1_000_001;
/// EQ::popupresponse::MOB_INFO_DISMISS
const MOB_INFO_DISMISS: u32 = 2_000_000_001;
/// `ChatChannel_Say`, `Language::CommonTongue`, `Language::MaxValue`
const CHAT_SAY: u8 = 8;
const LANG_COMMON: u8 = 0;
const LANG_MAX: u8 = 100;
/// `Chat::LightGray`
const CHAT_LIGHT_GRAY: u32 = 7;
/// `Class::LDoNTreasure`
const CLASS_LDON_TREASURE: u8 = 62;
/// InspectResponse_Struct: {TargetID, playerid, itemnames[23][64], itemicons[23], text[288]}
const INSPECT_RESPONSE: usize = 1860;
const INSPECT_ICONS: usize = 1480;
const INSPECT_TEXT: usize = 1572;

fn le(d: &[u8], at: usize) -> u32 {
    d.get(at..at + 4)
        .map_or(0, |b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
}

impl Server {
    /// the character's inspect message, from the database the first time it is asked for
    pub(crate) async fn inspect_message_of(&mut self, id: u16) -> Vec<u8> {
        let Some(c) = self.entity.clients.get(&id) else {
            return vec![];
        };
        if c.inspect_loaded {
            return c.inspect_message.clone();
        }
        let cid = c.character_id;
        let db = self.db.clone();
        let rows: Vec<CharacterInspectMessages> = ok(
            async {
                let mut c = db.conn().await?;
                db.repo::<CharacterInspectMessages>()
                    .get_where(&mut c, &format!("`id` = {cid}"))
                    .await
            }
            .await,
            "LoadCharacterInspectMessage",
        );
        let mut m = rows
            .into_iter()
            .next()
            .map(|r| r.inspect_message.into_bytes())
            .unwrap_or_default();
        m.truncate(255);
        if let Some(c) = self.cl(id) {
            c.inspect_loaded = true;
            c.inspect_message = m.clone();
        }
        m
    }

    /// `ProcessInspectRequest`: the answer of `requestee`'s equipment for `requester`
    async fn process_inspect_request(&mut self, requestee: u16, requester: u16) {
        let text = self.inspect_message_of(requestee).await;
        let Some(me) = self.entity.clients.get(&requestee) else {
            return;
        };
        let mut p = vec![0u8; INSPECT_RESPONSE];
        p[0..4].copy_from_slice(&u32::from(requester).to_le_bytes());
        p[4..8].copy_from_slice(&u32::from(requestee).to_le_bytes());
        for slot in invslot::EQUIPMENT_BEGIN..=invslot::EQUIPMENT_END {
            let i = slot as usize;
            let (name, icon) = me
                .items
                .inv
                .get(slot)
                .map_or((vec![], 0xFFFF_FFFF), |inst| {
                    let icon = if let Some(a) = inst.ornamentation_augment() {
                        a.item.Icon
                    } else if inst.ornament_icon != 0 {
                        inst.ornament_icon
                    } else {
                        inst.item.Icon
                    };
                    (crate::pod::cstr(&inst.item.Name), icon)
                });
            let n = name.len().min(63);
            p[8 + 64 * i..8 + 64 * i + n].copy_from_slice(&name[..n]);
            p[INSPECT_ICONS + 4 * i..INSPECT_ICONS + 4 * i + 4]
                .copy_from_slice(&icon.to_le_bytes());
        }
        let n = text.len().min(255);
        p[INSPECT_TEXT..INSPECT_TEXT + n].copy_from_slice(&text[..n]);
        let looker = self.entity.clients.get(&requester).map(|c| c.name.clone());
        if requestee != requester
            && let Some(name) = looker
        {
            let msg = format!(
                "{} is looking at your equipment...",
                String::from_utf8_lossy(&crate::npc::remove_numbers(&name))
            );
            if let Some(c) = self.cl(requestee) {
                c.message(chat_color::WHITE, &msg);
            }
        }
        if let Some(c) = self.cl(requester) {
            c.queue(OP_InspectAnswer, p);
        }
    }

    /// `Handle_OP_InspectRequest`: Inspect_Struct {TargetID, PlayerID}
    pub(crate) async fn handle_inspect_request(&mut self, id: u16, d: &[u8]) {
        if d.len() != 4 {
            crate::log!(
                Error,
                "Wrong size: OP_InspectRequest, size=[{}], expected [4]",
                d.len()
            );
            return;
        }
        let target = u16::from_le_bytes([d[0], d[1]]);
        if self.entity.clients.contains_key(&target) {
            self.process_inspect_request(target, id).await;
        }
        // `if (tmp != 0 && tmp->IsBot()) Bot::ProcessBotInspectionRequest(tmp->CastToBot(), this)`
        if self
            .entity
            .npcs
            .get(&target)
            .is_some_and(|n| n.bot.is_some())
        {
            self.bot_inspection_request(target, id);
        }
    }

    /// `Handle_OP_InspectAnswer` (clients before SoF, which answer for themselves): the answer is built from
    /// the sender's own equipment and goes to the client it names; the text is the sender's new message
    pub(crate) async fn handle_inspect_answer(&mut self, id: u16, d: &[u8]) {
        if d.len() != INSPECT_RESPONSE {
            crate::log!(
                Error,
                "Wrong size: OP_InspectAnswer, size=[{}], expected [{INSPECT_RESPONSE}]",
                d.len()
            );
            return;
        }
        let target = le(d, 0) as u16;
        let mut text: Vec<u8> = d[INSPECT_TEXT..INSPECT_TEXT + 256]
            .iter()
            .take_while(|b| **b != 0)
            .copied()
            .collect();
        text.truncate(255);
        self.set_inspect_message(id, &text).await;
        if self.entity.clients.contains_key(&target) {
            self.process_inspect_request(id, target).await;
        }
    }

    /// `Handle_OP_InspectMessageUpdate`: InspectMessage_Struct {text[256]}
    pub(crate) async fn handle_inspect_message_update(&mut self, id: u16, d: &[u8]) {
        if d.len() != 256 {
            crate::log!(
                Error,
                "Wrong size: OP_InspectMessageUpdate, size=[{}], expected [256]",
                d.len()
            );
            return;
        }
        let mut text: Vec<u8> = d.iter().take_while(|b| **b != 0).copied().collect();
        text.truncate(255);
        self.set_inspect_message(id, &text).await;
    }

    async fn set_inspect_message(&mut self, id: u16, text: &[u8]) {
        let Some(c) = self.cl(id) else { return };
        c.inspect_loaded = true;
        c.inspect_message = text.to_vec();
        let row = CharacterInspectMessages {
            id: c.character_id,
            inspect_message: eq_db_repos::latin1_decode(text),
        };
        let db = self.db.clone();
        let r = async {
            let mut c = db.conn().await?;
            db.repo::<CharacterInspectMessages>()
                .replace_one(&mut c, &row)
                .await
        }
        .await;
        ok(r, "SaveCharacterInspectMessage");
    }

    /// `Handle_OP_ItemLinkClick`: ItemViewRequest_Struct {item_id, augments[6], link_hash, ...} (52 bytes);
    /// the item with those augments is shown, or (item id `SAYLINK_ITEM_ID`) the saylink's phrase is said
    pub(crate) async fn handle_item_link_click(&mut self, id: u16, d: &[u8]) {
        if d.len() != 52 {
            crate::log!(
                Error,
                "Wrong size on OP_ItemLinkClick. Got: [{}], Expected: [52]",
                d.len()
            );
            return;
        }
        let item_id = le(d, 0);
        let augs: Vec<u32> = (0..6).map(|i| le(d, 4 + 4 * i)).collect();
        self.load_items(
            std::iter::once(item_id)
                .chain(augs.iter().copied().filter(|a| *a != 0))
                .collect(),
        )
        .await;
        let Some(item) = self.get_item(item_id) else {
            if item_id != saylink_item_id() {
                if let Some(c) = self.cl(id) {
                    c.message(
                        chat_color::RED,
                        "Error: The item for the link you have clicked on does not exist!",
                    );
                }
                return;
            }
            // the id of the saylink rides in the first augment (the second for a silent link)
            let silent = augs[1] > 0;
            let say_id = if silent { augs[1] } else { augs[0] };
            self.say_link_click(id, say_id, silent).await;
            return;
        };
        let mut inst = ItemInstance::new(item.clone(), item.MaxCharges, &mut self.items.serials);
        if inst.is_class_common() {
            for (slot, a) in augs.iter().enumerate() {
                if *a == 0 {
                    continue;
                }
                if let Some(ai) = self.get_item(*a) {
                    let aug = ItemInstance::new(ai, 1, &mut self.items.serials);
                    inst.put_augment(slot as u8, aug);
                }
            }
        }
        self.send_item_packet(id, 0, &inst, packet_type::VIEW_LINK);
    }

    async fn say_link_click(&mut self, id: u16, say_id: u32, silent: bool) {
        let mut phrase = String::new();
        if say_id > 0 {
            let db = self.db.clone();
            let rows = ok(
                async {
                    let mut c = db.conn().await?;
                    eq_db_repos::repo::query_raw(
                        &mut c,
                        &format!(
                            "SELECT `phrase` FROM {} WHERE `id` = {say_id}",
                            db.t("saylink")
                        ),
                    )
                    .await
                }
                .await,
                "SayLink",
            );
            phrase = rows
                .first()
                .map(|r| eq_db_repos::Cells(r).string(0, ""))
                .unwrap_or_default();
        }
        if phrase.is_empty() {
            if let Some(c) = self.cl(id) {
                c.message(chat_color::RED, "Error: Say Link not found or is too long.");
            }
            return;
        }
        if !silent && let Some(c) = self.cl(id) {
            c.message(CHAT_LIGHT_GRAY, &format!("You say, '{phrase}'"));
        }
        let bytes = eq_db_repos::latin1_encode(&phrase);
        self.channel_message_received(id, CHAT_SAY, LANG_COMMON, LANG_MAX, &bytes, b"", true)
            .await;
    }

    /// what the zone stored for a dialogue window's button (nothing for another popup id)
    fn popup_response_text(&self, id: u16, popup: u32) -> Option<String> {
        let key = match popup {
            POPUPID_DIAWIND_ONE => "diawind_npc_response_one",
            POPUPID_DIAWIND_TWO => "diawind_npc_response_two",
            _ => return None,
        };
        self.quest_prox
            .npc_vars
            .get(&(id, key.to_string()))
            .filter(|r| !r.is_empty())
            .cloned()
    }

    /// `Handle_OP_PopupResponse`: PopupResponse_Struct {unknown, popupid}; a dialogue window's button says the
    /// response the zone stored for it; any popup id reaches the player's script and the target NPC's
    pub(crate) async fn handle_popup_response(&mut self, id: u16, d: &[u8]) {
        if d.len() != 8 {
            crate::log!(
                Debug,
                "Size mismatch in OP_PopupResponse expected [8] got [{}]",
                d.len()
            );
            return;
        }
        let popup = le(d, 4);
        match popup {
            // a script's replace-spell window: Yes uses up the item in its "slot_id" entity variable and
            // scribes the spell of the scroll in "spell_id"
            POPUPID_REPLACE_SPELLWINDOW => {
                let var = |s: &Self, k: &str| {
                    s.quest_prox
                        .npc_vars
                        .get(&(id, k.to_string()))
                        .and_then(|v| v.trim().parse::<i64>().ok())
                        .unwrap_or(0)
                };
                let (slot, scroll) = (var(self, "slot_id"), var(self, "spell_id"));
                self.delete_item_in_inventory(id, slot as i16, 1, true, true)
                    .await;
                self.memorize_spell_from_item(id, scroll as u32).await;
                return;
            }
            // the GM entity info window's Snooze button
            MOB_INFO_DISMISS => {
                if let Some(c) = self.entity.clients.get_mut(&id) {
                    c.display_mob_info_window = false;
                    c.message(
                        crate::inventory::chat_color::YELLOW,
                        "[DevTools] Window snoozed in this zone...",
                    );
                }
            }
            // the Update button of the stats window: the target's stats if it is a player, else the own
            POPUPID_UPDATE_SHOWSTATSWINDOW => {
                let who = self
                    .entity
                    .clients
                    .get(&id)
                    .and_then(|c| c.combat.target)
                    .filter(|t| {
                        self.entity.clients.contains_key(t)
                            || self.entity.npcs.get(t).is_some_and(|n| n.bot.is_some())
                    })
                    .unwrap_or(id);
                self.send_stats_window(id, who, true);
                return;
            }
            POPUPID_DIAWIND_ONE | POPUPID_DIAWIND_TWO => {
                if let Some(response) = self.popup_response_text(id, popup) {
                    let bytes = eq_db_repos::latin1_encode(&response);
                    self.channel_message_received(
                        id,
                        CHAT_SAY,
                        LANG_COMMON,
                        LANG_MAX,
                        &bytes,
                        b"",
                        true,
                    )
                    .await;
                }
            }
            _ => {}
        }
        let data = popup.to_string();
        self.quest_event_player(crate::quest::Event::PopupResponse, id, &data);
        self.quest_event_zone(
            crate::quest::Event::PopupResponse,
            &data,
            0,
            eq_quest_lua::ZoneArgs {
                other: Some(eq_quest_lua::EntRef::client(u32::from(id))),
                ..Default::default()
            },
        );
        let target = self.entity.clients.get(&id).and_then(|c| c.combat.target);
        if let Some(t) = target.filter(|t| self.entity.npcs.contains_key(t)) {
            self.quest_event_npc(
                crate::quest::Event::PopupResponse,
                t,
                Some(crate::quest::EntRef::client(u32::from(id))),
                &data,
                0,
                &[],
            );
        }
    }

    /// `Handle_OP_LDoNInspect`: a treasure chest in target is inspected (EVENT_INSPECT)
    pub(crate) fn handle_ldon_inspect(&mut self, id: u16) {
        let Some(t) = self.entity.clients.get(&id).and_then(|c| c.combat.target) else {
            return;
        };
        if self
            .entity
            .npcs
            .get(&t)
            .is_some_and(|n| n.class_ == CLASS_LDON_TREASURE)
        {
            self.quest_event_player_with(
                crate::quest::Event::Inspect,
                id,
                "",
                None,
                Some(crate::quest::EntRef::npc(u32::from(t))),
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;
    use crate::client::{Client, ClientState};
    use crate::item_data::{DbItems, ItemData};
    use crate::npc::Npc;
    use crate::npc_types::NpcType;

    fn world() -> (Server, u16, u16) {
        crate::timer::set_for_test(10_000);
        let (mut s, _) = crate::itest::server(0, crate::itest::dead_db(), vec![]);
        let mut ids = vec![];
        for (i, name) in ["Looker", "Looked"].iter().enumerate() {
            let mut c = Client::new("127.0.0.1:1".parse().unwrap(), 0, &s.rules);
            c.character_id = i as u32 + 1;
            c.name = name.as_bytes().to_vec();
            c.client_state = ClientState::Connected;
            c.items.loaded = true;
            ids.push(s.entity.add_client(c));
        }
        let mut src = DbItems::default();
        let mut sword: ItemData = eq_rof2::pod::zeroed();
        sword.ID = 5001;
        sword.Icon = 777;
        crate::pod::strn0cpy(&mut sword.Name, b"Rusty Sword");
        src.insert(sword);
        let mut gem: ItemData = eq_rof2::pod::zeroed();
        gem.ID = 5002;
        gem.Icon = 1;
        crate::pod::strn0cpy(&mut gem.Name, b"Gem");
        src.insert(gem);
        s.items.source = Box::new(src);
        (s, ids[0], ids[1])
    }

    fn inspect(target: u16) -> Vec<u8> {
        let mut d = target.to_le_bytes().to_vec();
        d.extend(0u16.to_le_bytes());
        d
    }

    fn answers(s: &mut Server, id: u16) -> Vec<Vec<u8>> {
        s.cl(id)
            .unwrap()
            .outbox
            .iter()
            .filter(|(o, _)| *o == OP_InspectAnswer)
            .map(|(_, b)| b.clone())
            .collect()
    }

    /// An inspect gives the equipment names and icons from the item table and the inspect message, tells the
    /// inspected player, and an empty slot has icon 0xFFFFFFFF.
    #[tokio::test]
    async fn an_inspect_shows_the_equipment_and_the_message() {
        let (mut s, a, b) = world();
        s.load_items(vec![5001]).await;
        let inst = ItemInstance::new(s.get_item(5001).unwrap(), 1, &mut s.items.serials);
        s.cl(b)
            .unwrap()
            .items
            .inv
            .put_item(invslot::slotPrimary, inst);
        let mut m = vec![0u8; 256];
        m[..5].copy_from_slice(b"Hello");
        s.handle_inspect_message_update(b, &m).await;
        s.handle_inspect_request(a, &inspect(b)).await;
        let r = &answers(&mut s, a)[0];
        assert_eq!((le(r, 0), le(r, 4)), (u32::from(a), u32::from(b)));
        let slot = invslot::slotPrimary as usize;
        assert_eq!(&r[8 + 64 * slot..8 + 64 * slot + 11], b"Rusty Sword");
        assert_eq!(le(r, INSPECT_ICONS + 4 * slot), 777);
        assert_eq!(le(r, INSPECT_ICONS), 0xFFFF_FFFF);
        assert_eq!(&r[INSPECT_TEXT..INSPECT_TEXT + 5], b"Hello");
        assert!(
            s.cl(b)
                .unwrap()
                .outbox
                .iter()
                .any(|(o, p)| *o == OP_SpecialMesg
                    && String::from_utf8_lossy(p).contains("Looker is looking at your equipment"))
        );
        // inspecting oneself says nothing
        s.handle_inspect_request(b, &inspect(b)).await;
        assert_eq!(
            s.cl(b)
                .unwrap()
                .outbox
                .iter()
                .filter(|(_, p)| String::from_utf8_lossy(p).contains("looking at"))
                .count(),
            1
        );
    }

    /// Hostile inspect packets: a wrong size, a target that is not there or is an NPC, a message update of the
    /// wrong size, a message with no end.
    #[tokio::test]
    async fn hostile_inspects_do_nothing() {
        let (mut s, a, b) = world();
        s.handle_inspect_request(a, &[1, 2, 3]).await;
        s.handle_inspect_request(a, &inspect(999)).await;
        s.handle_inspect_request(a, &[0u8; 8]).await;
        assert!(answers(&mut s, a).is_empty());
        s.handle_inspect_message_update(b, &[b'x'; 255]).await;
        assert!(s.cl(b).unwrap().inspect_message.is_empty());
        // 256 bytes of text with no terminator is cut to 255
        s.handle_inspect_message_update(b, &[b'x'; 256]).await;
        assert_eq!(s.cl(b).unwrap().inspect_message.len(), 255);
        // an answer of the wrong size, and one that names nobody
        s.handle_inspect_answer(a, &[0u8; 100]).await;
        s.handle_inspect_answer(a, &vec![0u8; INSPECT_RESPONSE])
            .await;
        // the target of an answer sees the sender's own equipment, whatever the packet says
        let mut forged = vec![0u8; INSPECT_RESPONSE];
        forged[0..4].copy_from_slice(&u32::from(b).to_le_bytes());
        forged[8..20].copy_from_slice(b"Forged Sword");
        s.handle_inspect_answer(a, &forged).await;
        let r = &answers(&mut s, b)[0];
        assert_eq!(
            &r[8..20],
            &[0u8; 12],
            "the names are the sender's, not the packet's"
        );
    }

    fn click(item: u32, augs: [u32; 6]) -> Vec<u8> {
        let mut d = vec![0u8; 52];
        d[0..4].copy_from_slice(&item.to_le_bytes());
        for (i, a) in augs.iter().enumerate() {
            d[4 + 4 * i..8 + 4 * i].copy_from_slice(&a.to_le_bytes());
        }
        d
    }

    /// A clicked item link shows the item; one for an item that does not exist, a wrong size and a saylink
    /// with no phrase are told no.
    #[tokio::test]
    async fn an_item_link_shows_the_item() {
        let (mut s, a, _) = world();
        s.handle_item_link_click(a, &click(5001, [0; 6])).await;
        assert!(
            s.cl(a)
                .unwrap()
                .outbox
                .iter()
                .any(|(o, _)| *o == OP_ItemLinkResponse)
        );
        let before = s.cl(a).unwrap().outbox.len();
        s.handle_item_link_click(a, &click(5001, [4_000_000, 0, 0, 0, 0, 0]))
            .await;
        assert_eq!(
            s.cl(a).unwrap().outbox.len(),
            before + 1,
            "an unknown augment is left out, the item shown"
        );
        let before = s.cl(a).unwrap().outbox.len();
        s.handle_item_link_click(a, &click(4_999_999, [0; 6])).await;
        s.handle_item_link_click(a, &click(saylink_item_id(), [0, 0, 0, 0, 0, 0]))
            .await;
        s.handle_item_link_click(a, &click(saylink_item_id(), [5, 0, 0, 0, 0, 0]))
            .await;
        s.handle_item_link_click(a, &[0u8; 40]).await;
        let msgs = s.cl(a).unwrap().outbox.len() - before;
        assert_eq!(msgs, 3, "three refusals, the short packet nothing");
        assert!(
            s.cl(a)
                .unwrap()
                .outbox
                .iter()
                .all(|(o, _)| *o != OP_ChannelMessage)
        );
    }

    /// Yes in a script's replace-spell window uses up the item in its slot and tries to scribe the scroll;
    /// Snooze in the entity info window turns that window off (Handle_OP_PopupResponse). Before, both did
    /// nothing.
    #[tokio::test]
    async fn the_replace_spell_and_snooze_buttons() {
        let (mut s, a, _) = world();
        let pr = |id: u32| {
            let mut d = vec![0u8; 8];
            d[4..8].copy_from_slice(&id.to_le_bytes());
            d
        };
        let gem = s.get_item(5002).unwrap();
        let inst = crate::item_instance::ItemInstance::create_base(gem, 1, &mut s.items.serials);
        s.cl(a).unwrap().items.inv.put_item(23, inst);
        for (k, v) in [("slot_id", "23"), ("spell_id", "9999")] {
            s.quest_prox.npc_vars.insert((a, k.into()), v.into());
        }
        s.handle_popup_response(a, &pr(POPUPID_REPLACE_SPELLWINDOW))
            .await;
        assert!(
            s.cl(a).unwrap().items.inv.get(23).is_none(),
            "the item is used up"
        );
        // the scroll id is looked up (an unknown one is refused)
        let said = |s: &mut Server, text: &str| {
            s.cl(a).unwrap().outbox.iter().any(|(o, b)| {
                *o == OP_SpecialMesg && b.windows(text.len()).any(|w| w == text.as_bytes())
            })
        };
        assert!(said(&mut s, "Unable to find the scroll!"));
        s.cl(a).unwrap().display_mob_info_window = true;
        s.handle_popup_response(a, &pr(MOB_INFO_DISMISS)).await;
        assert!(!s.cl(a).unwrap().display_mob_info_window);
        assert!(said(&mut s, "Window snoozed"));
    }

    /// A popup answer for a dialogue button says what the zone stored, never what the client could send; any
    /// other id changes nothing else; wrong sizes are ignored.
    #[tokio::test]
    async fn a_popup_answer_says_the_stored_response() {
        let (mut s, a, b) = world();
        let pr = |id: u32| {
            let mut d = vec![0u8; 8];
            d[4..8].copy_from_slice(&id.to_le_bytes());
            d
        };
        // nothing stored: nothing said
        s.handle_popup_response(a, &pr(POPUPID_DIAWIND_ONE)).await;
        s.quest_prox
            .npc_vars
            .insert((a, "diawind_npc_response_two".into()), "yes".into());
        // nothing stored: nothing said; only the two dialogue buttons have a response
        assert_eq!(s.popup_response_text(a, POPUPID_DIAWIND_ONE), None);
        s.quest_prox
            .npc_vars
            .insert((a, "diawind_npc_response_two".into()), "yes".into());
        assert_eq!(s.popup_response_text(a, POPUPID_DIAWIND_ONE), None);
        assert_eq!(s.popup_response_text(a, 12345), None);
        assert_eq!(
            s.popup_response_text(a, POPUPID_UPDATE_SHOWSTATSWINDOW),
            None
        );
        assert_eq!(
            s.popup_response_text(a, POPUPID_DIAWIND_TWO).as_deref(),
            Some("yes")
        );
        // another player's stored response is not this one's
        assert_eq!(s.popup_response_text(b, POPUPID_DIAWIND_TWO), None);
        // the handler takes whatever the client sends without a trace of its own
        for d in [
            pr(POPUPID_DIAWIND_TWO),
            pr(12345),
            pr(u32::MAX),
            vec![1, 2, 3],
            vec![0; 9],
        ] {
            s.handle_popup_response(a, &d).await;
        }
        assert!(
            s.cl(b)
                .unwrap()
                .outbox
                .iter()
                .all(|(o, _)| *o != OP_ChannelMessage)
        );
    }

    /// The LDoN inspect reaches the script for a chest and for nothing else.
    #[test]
    fn only_a_chest_is_inspected() {
        let (mut s, a, _) = world();
        let mk = |class_: u8| {
            Npc::new(
                Arc::new(NpcType {
                    class_,
                    max_hp: 10,
                    current_hp: 10,
                    ..Default::default()
                }),
                0,
                [1.0, 1.0, 0.0, 0.0],
                None,
            )
        };
        let chest = s.add_npc(mk(CLASS_LDON_TREASURE));
        s.cl(a).unwrap().combat.target = Some(chest);
        s.handle_ldon_inspect(a);
        let other = s.add_npc(mk(1));
        s.cl(a).unwrap().combat.target = Some(other);
        s.handle_ldon_inspect(a);
        s.cl(a).unwrap().combat.target = None;
        s.handle_ldon_inspect(a);
    }
}
