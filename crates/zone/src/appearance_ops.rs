//! The look opcodes a client sends: client_packet.cpp `Handle_OP_Dye` (`Client::DyeArmor`),
//! `Handle_OP_FaceChange` (`Mob::SetFaceAppearance`) and `Handle_OP_Illusion`, with `Mob::SendWearChange` -
//! upstream 1d9cb5c.

use eq_db_repos::tables::character_material::CharacterMaterial;
use eq_rof2::ops::*;
use eq_rof2::structs::emu::WearChange_Struct;

use crate::Server;
use crate::inventory::{Save, chat_color};
use crate::inventory_profile::{INV_WHERE_PERSONAL, INVALID_INDEX, InventoryProfile};
use crate::structs::emu::Spawn_Struct;

/// `Vial of Prismatic Dye`
const PRISMATIC_DYE: u32 = 32557;
/// `EQ::textures::LastTintableTexture` (the feet)
/// `EQ::textures::materialInvalid`
const INVALID_MATERIAL: u8 = 255;
const LAST_TINTABLE_TEXTURE: usize = 6;
/// `FACE_ACCEPTED`
const FACE_ACCEPTED: u32 = 12028;

impl Server {
    /// `Mob::SendWearChange(material_slot)` for a client or an NPC: the look of one slot to everybody in the zone.
    ///
    /// Mob::SendWearChange (mob_appearance.cpp:375-438) sends a client the look of a slot only when it differs from what
    /// that client was last sent for the slot: the key is the material, the elite flag, the hero forge model, the race
    /// and the color folded to a byte, kept per recipient and slot in the mob's `m_last_seen_wearchange` (an absent entry
    /// reads 0, and the cache is emptied every 10 minutes and when the race changes).
    pub(crate) fn send_wear_change(&mut self, id: u16, slot: usize) {
        self.send_wear_change_to(id, slot, None);
    }

    /// `Mob::SendWearChange(material_slot, one_client)`
    pub(crate) fn send_wear_change_to(&mut self, id: u16, slot: usize, to: Option<u16>) {
        let Some(w) = self
            .wear_change_packet(id, slot)
            .or_else(|| self.npc_wear_change_packet(id, slot as u8, None))
        else {
            return;
        };
        let recipients: Vec<u16> = match to {
            Some(c) => vec![c],
            None => self.entity.clients.keys().copied().collect(),
        };
        let Ok(p) = eq_rof2::pod::read::<WearChange_Struct>(&w) else {
            return;
        };
        let Some(sender) = self.entity.mob_mut(id) else {
            return;
        };
        // NPC::Process (npc.cpp:621) and Client::Process empty the cache on a 10 minute timer; checking the timer here,
        // where the cache is read, sends the same packets
        let race = u64::from(sender.race);
        if sender.clear_wearchange_cache_timer.check() || sender.last_wearchange_race != race {
            sender.last_seen_wearchange.clear();
            sender.last_wearchange_race = race;
        }
        let key = (u64::from(p.material) & 0xFFF)
            | ((u64::from(p.elite_material) & 1) << 12)
            | ((u64::from(p.hero_forge_model) & 0xF_FFFF) << 13)
            | ((race & 0xFFFF) << 33)
            | (((u64::from(p.color.Color) * 17) & 0xFF) << 49);
        for r in recipients {
            let Some(sender) = self.entity.mob_mut(id) else {
                return;
            };
            let last = sender
                .last_seen_wearchange
                .entry(u32::from(r))
                .or_default()
                .entry(slot as u8)
                .or_insert(0);
            if *last == key {
                continue;
            }
            *last = key;
            if let Some(c) = self.entity.clients.get_mut(&r) {
                c.queue_connected(OP_WearChange, w.clone());
            }
        }
    }

    /// `EntityList::SendIllusionWearChange(client)`: a client that zones in is sent the look of every other
    /// mob under an illusion (a buff, an item or an AA with SE_Illusion), slot by slot
    /// (`Mob::SendIllusionWearChange`).
    pub(crate) fn send_illusion_wear_changes(&mut self, to: u16) {
        use crate::spell_illusion::SE_ILLUSION;
        let others: Vec<u16> = self
            .entity
            .clients
            .keys()
            .chain(self.entity.npcs.keys())
            .copied()
            .filter(|&i| i != to)
            .collect();
        let mut packets = vec![];
        for i in others {
            if self.buff_effects(i, SE_ILLUSION).is_empty()
                && self.item_effects(i, SE_ILLUSION).is_empty()
                && self.aa_effects(i, SE_ILLUSION).is_empty()
            {
                continue;
            }
            packets.extend((0..=LAST_TINTABLE_TEXTURE).filter_map(|s| {
                self.npc_wear_change_packet(i, s as u8, None)
                    .or_else(|| self.wear_change_packet(i, s))
            }));
        }
        if let Some(c) = self.entity.clients.get_mut(&to) {
            for w in packets {
                c.queue(OP_WearChange, w);
            }
        }
    }

    /// The OP_WearChange of one material slot of a client.
    pub(crate) fn wear_change_packet(&self, id: u16, slot: usize) -> Option<Vec<u8>> {
        let c = self.entity.clients.get(&id)?;
        let mut s: Spawn_Struct = crate::pod::zeroed();
        c.fill_equipment(&mut s);
        // a slot past the nine looks shows nothing (the augment code sends the invalid slot 255)
        let m = s
            .equipment
            .Slot
            .get(slot)
            .copied()
            .unwrap_or_else(crate::pod::zeroed);
        let mut w: WearChange_Struct = eq_rof2::pod::zeroed();
        w.spawn_id = id;
        w.material = m.Material;
        w.elite_material = m.EliteModel;
        w.hero_forge_model = m.HerosForgeModel;
        w.color.Color = s.equipment_tint.Slot.get(slot).map_or(0, |t| t.Color);
        w.wear_slot_id = slot as u8;
        Some(eq_rof2::pod::bytes(&w).to_vec())
    }

    /// `Client::SetTint(slot, color)` of a script: the profile's tint of the material slot and the
    /// `character_material` row (the C++ stores the inventory slot it was given as the row's slot); no packet.
    pub(crate) async fn quest_set_tint(&mut self, id: u16, slot: i16, color: u32) {
        let mat = InventoryProfile::calc_material_from_slot(slot);
        if mat == INVALID_MATERIAL {
            return;
        }
        let Some(c) = self.entity.clients.get_mut(&id) else {
            return;
        };
        c.pp.item_tint.Slot[usize::from(mat)].Color = color;
        let cid = c.character_id;
        self.save_material_color(cid, slot as u8, color).await;
    }

    /// `Client::DyeArmorBySlot(material slot, r, g, b, use_tint)`: the worn piece (SlotConvert: an unknown slot
    /// reads as the charm slot, as in the C++) takes the color, its row and the item are saved and the tint's
    /// use flag set; the profile's tint gets the color either way and the look is sent. Fixed vs C++: a
    /// material slot past the nine tints does nothing (the C++ writes past `item_tint`).
    pub(crate) async fn quest_dye_armor_by_slot(
        &mut self,
        id: u16,
        slot: u8,
        color: u32,
        use_tint: bool,
    ) {
        use crate::inventory_profile::invslot;
        if usize::from(slot) > LAST_TINTABLE_TEXTURE + 2 {
            return;
        }
        let inv = match slot {
            0 => invslot::slotHead,
            1 => invslot::slotChest,
            2 => invslot::slotArms,
            3 => invslot::slotWrist1,
            4 => invslot::slotHands,
            5 => invslot::slotLegs,
            6 => invslot::slotFeet,
            _ => invslot::slotCharm,
        };
        let Some(c) = self.cl(id) else { return };
        let cid = c.character_id;
        let i = usize::from(slot);
        let worn = c
            .items
            .inv
            .get_mut(inv)
            .map(|inst| inst.color = color)
            .is_some();
        if worn {
            self.save_material_color(cid, slot, color).await;
            self.inv_save(id, Save::Slot(inv)).await;
        }
        if let Some(c) = self.cl(id) {
            let t = c.pp.item_tint.Slot[i].Color;
            let flag = if !worn {
                t & 0xFF00_0000
            } else if use_tint {
                0xFF00_0000
            } else {
                0
            };
            c.pp.item_tint.Slot[i].Color = flag | (color & 0x00FF_FFFF);
        }
        self.send_wear_change(id, i);
    }

    /// `ZoneDatabase::SaveCharacterMaterialColor` (REPLACE: the same row is written over)
    async fn save_material_color(&mut self, cid: u32, slot: u8, color: u32) {
        let Ok(mut conn) = self.db.conn().await else {
            return;
        };
        let repo = self.db.repo::<CharacterMaterial>();
        crate::db::ok(
            repo.delete_where(&mut conn, &format!("id = {cid} AND slot = {slot}"))
                .await,
            "SaveCharacterMaterialColor",
        );
        crate::db::ok(
            repo.insert_many(
                &mut conn,
                &[CharacterMaterial {
                    id: cid,
                    slot,
                    blue: color as u8,
                    green: (color >> 8) as u8,
                    red: (color >> 16) as u8,
                    use_tint: u8::MAX,
                    color,
                }],
            )
            .await,
            "SaveCharacterMaterialColor",
        );
    }

    /// `Client::Undye`: every worn piece gets its item's own color back, the tints are cleared, the looks resent
    /// and the character's rows deleted.
    pub(crate) async fn quest_undye(&mut self, id: u16) {
        for mat in 0..=8u8 {
            let slot = InventoryProfile::calc_slot_from_material(mat);
            let Some(c) = self.entity.clients.get_mut(&id) else {
                return;
            };
            let worn = c.items.inv.get_mut(slot).map(|inst| {
                inst.color = inst.item.Color;
            });
            c.pp.item_tint.Slot[usize::from(mat)].Color = 0;
            if worn.is_some() {
                self.inv_save(id, Save::Slot(slot)).await;
            }
            self.send_wear_change(id, usize::from(mat));
        }
        let Some(cid) = self.entity.clients.get(&id).map(|c| c.character_id) else {
            return;
        };
        if let Ok(mut conn) = self.db.conn().await {
            crate::db::ok(
                self.db
                    .repo::<CharacterMaterial>()
                    .delete_where(&mut conn, &format!("id = {cid}"))
                    .await,
                "DeleteCharacterMaterialColor",
            );
        }
    }

    /// `Handle_OP_Dye`: a TintProfile (nine tints). Each worn armor tint that differs costs a Vial of Prismatic
    /// Dye; without one the dyeing stops there.
    pub(crate) async fn handle_dye(&mut self, id: u16, d: &[u8]) {
        if d.len() != 36 {
            return;
        }
        for i in 0..=LAST_TINTABLE_TEXTURE {
            let new = u32::from_le_bytes(d[i * 4..i * 4 + 4].try_into().unwrap());
            let Some(c) = self.entity.clients.get(&id) else {
                return;
            };
            let old = c.pp.item_tint.Slot[i].Color;
            if (old & 0x00FF_FFFF) == (new & 0x00FF_FFFF) {
                continue;
            }
            let vial = c.items.inv.has_item(PRISMATIC_DYE, 1, INV_WHERE_PERSONAL);
            if vial == INVALID_INDEX {
                if let Some(c) = self.cl(id) {
                    c.message(chat_color::RED, "Could not locate A Vial of Prismatic Dye.");
                }
                return;
            }
            self.delete_item_in_inventory(id, vial, 1, true, true).await;
            let slot = InventoryProfile::calc_slot_from_material(i as u8);
            // Tint_Struct: blue, green, red, use tint
            let (blue, green, red, use_tint) = (
                new as u8,
                (new >> 8) as u8,
                (new >> 16) as u8,
                (new >> 24) as u8,
            );
            let color = (u32::from(red) << 16) | (u32::from(green) << 8) | u32::from(blue);
            let Some(c) = self.cl(id) else { return };
            let cid = c.character_id;
            let worn = c.items.inv.get_mut(slot).map(|inst| {
                inst.color = color;
            });
            if worn.is_some() {
                let tint = c.pp.item_tint.Slot[i].Color;
                c.pp.item_tint.Slot[i].Color =
                    (tint & 0x00FF_FFFF) | if use_tint != 0 { 0xFF00_0000 } else { 0 };
                if let Ok(mut conn) = self.db.conn().await {
                    let repo = self.db.repo::<CharacterMaterial>();
                    crate::db::ok(
                        repo.delete_where(&mut conn, &format!("id = {cid} AND slot = {i}"))
                            .await,
                        "SaveCharacterMaterialColor",
                    );
                    crate::db::ok(
                        repo.insert_many(
                            &mut conn,
                            &[CharacterMaterial {
                                id: cid,
                                slot: i as u8,
                                blue,
                                green,
                                red,
                                use_tint: u8::from(use_tint != 0) * 0xFF,
                                color,
                            }],
                        )
                        .await,
                        "SaveCharacterMaterialColor",
                    );
                }
                self.inv_save(id, Save::Slot(slot)).await;
            }
            if let Some(c) = self.cl(id) {
                let t = c.pp.item_tint.Slot[i].Color;
                c.pp.item_tint.Slot[i].Color = (t & 0xFF00_0000) | color;
            }
            self.send_wear_change(id, i);
        }
        if let Some(c) = self.cl(id) {
            c.queue(OP_Dye, vec![]);
        }
    }

    /// `Handle_OP_FaceChange`: FaceChange_Struct {haircolor, beardcolor, eyecolor1, eyecolor2, hairstyle, beard,
    /// face, pad, drakkin heritage, tattoo, details, entity_id}: the new look to the others, the profile
    /// updated and saved.
    pub(crate) async fn handle_face_change(&mut self, id: u16, d: &[u8]) {
        if d.len() != 24 {
            crate::log!(
                Error,
                "Invalid size for OP_FaceChange: Expected: [24], Got: [{}]",
                d.len()
            );
            return;
        }
        // Mob::SetFaceAppearance: OP_SetFace with the entity id, to everybody else
        let mut out = d.to_vec();
        out[20..24].copy_from_slice(&u32::from(id).to_le_bytes());
        self.entity.queue_clients(Some(id), true, OP_SetFace, &out);
        let Some(c) = self.cl(id) else { return };
        c.pp.haircolor = d[0];
        c.pp.beardcolor = d[1];
        c.pp.eyecolor1 = d[2];
        c.pp.eyecolor2 = d[3];
        c.pp.hairstyle = d[4];
        c.pp.beard = d[5];
        c.pp.face = d[6];
        c.pp.drakkin_heritage = u32::from_le_bytes(d[8..12].try_into().unwrap());
        c.pp.drakkin_tattoo = u32::from_le_bytes(d[12..16].try_into().unwrap());
        c.pp.drakkin_details = u32::from_le_bytes(d[16..20].try_into().unwrap());
        Box::pin(self.client_save(id, 0)).await;
        if let Some(c) = self.cl(id) {
            c.message_string(chat_color::RED, FACE_ACCEPTED);
        }
    }

    /// `Handle_OP_Illusion`: Illusion_Struct (256 bytes; race at 68). A Game Master only: the race changes and
    /// everybody (the sender too) is shown the packet.
    pub(crate) fn handle_illusion(&mut self, id: u16, d: &[u8]) {
        if d.len() != 256 {
            crate::log!(
                Error,
                "Received invalid sized OP_Illusion: got [{}], expected [256]",
                d.len()
            );
            return;
        }
        let Some(c) = self.cl(id) else { return };
        if !c.get_gm() {
            self.pe_possible_hack(id, "OP_Illusion sent by non Game Master");
            return;
        }
        let Some(c) = self.cl(id) else { return };
        c.race = u16::from_le_bytes([d[68], d[69]]);
        self.entity.queue_clients(Some(id), false, OP_Illusion, d);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::client::Client;
    use crate::inventory_profile::invslot;
    use crate::item_data::{DbItems, ItemData};
    use crate::item_instance::ItemInstance;

    fn world() -> (Server, u16, u16) {
        crate::timer::set_for_test(10_000);
        let (mut s, _) = crate::itest::server(0, crate::itest::dead_db(), vec![]);
        let mut ids = vec![];
        for n in 0..2u32 {
            let mut c = Client::new("127.0.0.1:1".parse().unwrap(), 0, &s.rules);
            c.character_id = 5 + n;
            c.client_state = crate::client::ClientState::Connected;
            c.items.loaded = true;
            ids.push(s.entity.add_client(c));
        }
        let mut src = DbItems::default();
        let mut vest: ItemData = eq_rof2::pod::zeroed();
        vest.ID = 1001;
        vest.Material = 7;
        src.insert(vest);
        let mut vial: ItemData = eq_rof2::pod::zeroed();
        vial.ID = PRISMATIC_DYE;
        vial.Stackable = 1;
        vial.StackSize = 20;
        src.insert(vial);
        s.items.source = Box::new(src);
        (s, ids[0], ids[1])
    }

    fn give(s: &mut Server, id: u16, slot: i16, item: u32, charges: i16) {
        let inst =
            ItemInstance::create_base(s.get_item(item).unwrap(), charges, &mut s.items.serials);
        s.cl(id).unwrap().items.inv.put_item(slot, inst);
    }

    fn count(s: &mut Server, id: u16, op: eq_rof2::EmuOp) -> usize {
        s.cl(id)
            .unwrap()
            .outbox
            .iter()
            .filter(|(o, _)| *o == op)
            .count()
    }

    /// SwapItem: wearing a chest piece shows the new look to everybody else; like the C++ (it only looks
    /// at the destination slot), taking it off or a bag-to-bag move sends nothing
    /// `EntityList::SendUntargetable`: a client zoning in hears of each untargetable NPC.
    #[test]
    fn a_zoning_client_hears_of_the_untargetable_npcs() {
        let (mut s, client, npc) = crate::spell_effects::tests::zone_fixture();
        let sent = |s: &mut Server| -> Vec<Vec<u8>> {
            let c = s.cl(client).unwrap();
            let v = c
                .outbox
                .iter()
                .filter(|(o, _)| *o == eq_rof2::ops::OP_Untargetable)
                .map(|(_, b)| b.clone())
                .collect();
            c.outbox.clear();
            v
        };
        s.send_untargetable(client);
        assert!(sent(&mut s).is_empty());
        s.entity.npcs.get_mut(&npc).unwrap().targetable = false;
        s.send_untargetable(client);
        let mut want = u32::from(npc).to_le_bytes().to_vec();
        want.extend(0u32.to_le_bytes());
        assert_eq!(sent(&mut s), [want]);
    }

    /// `EntityList::SendZoneAppearance`: a client zoning in hears the size of each NPC whose size is not its
    /// `npc_types.size` (a size of 0 there becomes the race's height).
    #[test]
    fn a_zoning_client_hears_the_size_of_npcs_not_at_their_base_size() {
        let (mut s, client, npc) = crate::spell_effects::tests::zone_fixture();
        let sent = |s: &mut Server| -> Vec<Vec<u8>> {
            let c = s.cl(client).unwrap();
            let v = c
                .outbox
                .iter()
                .filter(|(o, _)| *o == eq_rof2::ops::OP_SpawnAppearance)
                .map(|(_, b)| b.clone())
                .collect();
            c.outbox.clear();
            v
        };
        s.entity.npcs.get_mut(&npc).unwrap().size = 7.5;
        s.send_zone_appearance(client);
        let got = sent(&mut s);
        assert_eq!(got.len(), 1);
        let sa: crate::structs::emu::SpawnAppearance_Struct = crate::pod::read(&got[0]).unwrap();
        assert_eq!((sa.spawn_id, sa.r#type, sa.parameter), (npc, 29, 7));
        let n = s.entity.npcs.get_mut(&npc).unwrap();
        n.size = n.npc_type.size;
        s.send_zone_appearance(client);
        assert!(sent(&mut s).is_empty());
        // entity.cpp:4763: a mob that does not stand also sends its animation
        s.entity.npcs.get_mut(&npc).unwrap().appearance = crate::npc::EA_CROUCHING;
        s.send_zone_appearance(client);
        let got = sent(&mut s);
        assert_eq!(got.len(), 1);
        let sa: crate::structs::emu::SpawnAppearance_Struct = crate::pod::read(&got[0]).unwrap();
        assert_eq!((sa.spawn_id, sa.r#type, sa.parameter), (npc, 14, 111));
        // and so does a client
        s.entity.npcs.get_mut(&npc).unwrap().appearance = crate::npc::EA_STANDING;
        let mut other = crate::client::Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
        other.combat.client_action(crate::npc::EA_SITTING);
        let other = s.entity.add_client(other);
        s.send_zone_appearance(client);
        let got = sent(&mut s);
        assert_eq!(got.len(), 1);
        let sa: crate::structs::emu::SpawnAppearance_Struct = crate::pod::read(&got[0]).unwrap();
        assert_eq!((sa.spawn_id, sa.r#type, sa.parameter), (other, 14, 110));
    }

    /// Mob::SendWearChange (mob_appearance.cpp:386-428): a look is sent again only when its key changed. Before, every
    /// call went to everybody.
    #[test]
    fn a_wear_change_is_not_sent_twice_to_the_same_client() {
        let (mut s, me, other) = world();
        for id in [me, other] {
            s.cl(id).unwrap().race = 1;
        }
        let sent = |s: &mut Server, id| {
            let n = count(s, id, OP_WearChange);
            s.cl(id).unwrap().outbox.clear();
            n
        };
        s.send_wear_change(me, 7);
        assert_eq!((sent(&mut s, me), sent(&mut s, other)), (1, 1));
        s.send_wear_change(me, 7);
        assert_eq!(
            (sent(&mut s, me), sent(&mut s, other)),
            (0, 0),
            "the same look"
        );
        s.send_wear_change(me, 6);
        assert_eq!(sent(&mut s, other), 1, "another slot");
        s.send_wear_change(me, 1);
        sent(&mut s, other);
        give(&mut s, me, invslot::slotChest, 1001, 1);
        s.send_wear_change(me, 1);
        assert_eq!(sent(&mut s, other), 1, "another material");
        s.cl(me).unwrap().last_seen_wearchange.clear();
        s.send_wear_change(me, 1);
        assert_eq!(sent(&mut s, other), 1, "the cache was emptied");
    }

    #[tokio::test]
    async fn moving_armor_on_and_off_sends_a_wear_change() {
        let (mut s, me, other) = world();
        let mut src = DbItems::default();
        let mut vest: ItemData = eq_rof2::pod::zeroed();
        vest.ID = 1001;
        vest.Material = 7;
        vest.Slots = 1 << invslot::slotChest;
        vest.Races = 65535;
        vest.Classes = 65535;
        src.insert(vest);
        s.items.source = Box::new(src);
        s.cl(me).unwrap().pp.race = 1;
        s.cl(me).unwrap().class_ = 1;
        give(&mut s, me, 23, 1001, 0);
        let mv = |from: u32, to: u32| {
            let mut d = from.to_le_bytes().to_vec();
            d.extend(to.to_le_bytes());
            d.extend(0u32.to_le_bytes());
            d
        };
        s.handle_move_item(me, &mv(23, invslot::slotChest as u32))
            .await;
        assert!(
            s.cl(me)
                .unwrap()
                .items
                .inv
                .get(invslot::slotChest)
                .is_some()
        );
        assert_eq!(count(&mut s, other, OP_WearChange), 1);
        s.handle_move_item(me, &mv(invslot::slotChest as u32, 24))
            .await;
        // the C++ checks only the destination slot, so taking it off sends nothing
        assert_eq!(count(&mut s, other, OP_WearChange), 1, "taking it off");
        s.handle_move_item(me, &mv(24, 25)).await;
        assert_eq!(
            count(&mut s, other, OP_WearChange),
            1,
            "bag to bag: nothing"
        );
        // `Client::SwapItem` ends with `CalcBonuses()` whatever the move (inventory.cpp:2233): the AGI the cached AC
        // reads is the one the calculation before left
        s.cl(me).unwrap().vitals.agi_field = 123;
        s.handle_move_item(me, &mv(25, 26)).await;
        assert_eq!(
            s.cl(me).unwrap().vitals.ac_agi,
            123,
            "a move of no worn item is a calculation too"
        );
    }

    /// Mob::SendWearChange (mob_appearance.cpp:399-438): a client is not sent the look of a slot it was last
    /// sent (material, race, color); wearing the same piece again, or a piece that looks the same as what the slot
    /// showed (a cap of material 0 on a bare head), sends nothing. The bot of the item differential saw it: a
    /// move onto the ammo slot made Rust send the head's wear change again.
    #[tokio::test]
    async fn the_look_of_a_slot_is_sent_once() {
        let (mut s, me, other) = world();
        let mut src = DbItems::default();
        for (id, material, slots) in [
            (1001u32, 7u8, invslot::slotChest),
            (1002, 0, invslot::slotChest),
            (1003, 8, invslot::slotChest),
            (1004, 0, invslot::slotHead),
            (1005, 0, invslot::slotAmmo),
        ] {
            let mut vest: ItemData = eq_rof2::pod::zeroed();
            vest.ID = id;
            vest.Material = material;
            vest.Slots = 1 << slots;
            vest.Races = 65535;
            vest.Classes = 65535;
            src.insert(vest);
        }
        s.items.source = Box::new(src);
        s.cl(me).unwrap().pp.race = 1;
        // the race of the mob (the cache key holds it)
        s.cl(me).unwrap().race = 1;
        s.cl(me).unwrap().class_ = 1;
        for (slot, item) in [(23, 1001), (24, 1002), (25, 1003), (26, 1004), (27, 1005)] {
            give(&mut s, me, slot, item, 0);
        }
        let mv = |from: u32, to: u32| {
            let mut d = from.to_le_bytes().to_vec();
            d.extend(to.to_le_bytes());
            d.extend(0u32.to_le_bytes());
            d
        };
        let chest = invslot::slotChest as u32;
        s.handle_move_item(me, &mv(23, chest)).await;
        assert_eq!(count(&mut s, other, OP_WearChange), 1, "a new look");
        s.handle_move_item(me, &mv(chest, 23)).await;
        s.handle_move_item(me, &mv(23, chest)).await;
        assert_eq!(
            count(&mut s, other, OP_WearChange),
            1,
            "the same piece again"
        );
        s.handle_move_item(me, &mv(chest, 23)).await;
        s.handle_move_item(me, &mv(25, chest)).await;
        assert_eq!(count(&mut s, other, OP_WearChange), 2, "another material");
        // a move onto another worn slot also sends the head's look (SlotConvert2 gives 0 for any slot but armor): once
        // the head was sent, a head that looks as it did is not sent again
        s.handle_move_item(me, &mv(chest, 25)).await;
        s.handle_move_item(me, &mv(26, invslot::slotHead as u32))
            .await;
        assert_eq!(
            count(&mut s, other, OP_WearChange),
            3,
            "the head, first time"
        );
        s.handle_move_item(me, &mv(invslot::slotHead as u32, 26))
            .await;
        s.handle_move_item(me, &mv(27, invslot::slotAmmo as u32))
            .await;
        assert!(s.cl(me).unwrap().items.inv.get(invslot::slotAmmo).is_some());
        assert_eq!(
            count(&mut s, other, OP_WearChange),
            3,
            "the head looks as it did"
        );
        // a new race empties the cache (mob_appearance.cpp:394): the same look is sent again
        s.handle_move_item(me, &mv(invslot::slotAmmo as u32, 27))
            .await;
        s.cl(me).unwrap().race = 2;
        s.handle_move_item(me, &mv(27, invslot::slotAmmo as u32))
            .await;
        assert_eq!(count(&mut s, other, OP_WearChange), 4, "a new race");
    }

    fn dye(chest: u32) -> Vec<u8> {
        let mut d = vec![0u8; 36];
        d[4..8].copy_from_slice(&chest.to_le_bytes());
        d
    }

    /// A new tint on a worn armor piece costs a vial and shows to everybody; with no vial nothing changes
    /// and the player is told; the same tint costs nothing.
    /// Client:DyeArmorBySlot: the worn piece takes the color and the use flag; an empty slot only the
    /// profile's color; a slot past the tints nothing
    #[tokio::test]
    async fn dye_armor_by_slot_colors_the_worn_piece() {
        let (mut s, a, b) = world();
        let chest = InventoryProfile::calc_slot_from_material(1);
        give(&mut s, a, chest, 1001, 1);
        s.quest_dye_armor_by_slot(a, 1, 0x0011_2233, true).await;
        let c = s.cl(a).unwrap();
        assert_eq!(c.items.inv.get(chest).map(|i| i.color), Some(0x0011_2233));
        assert_eq!({ c.pp.item_tint.Slot[1].Color }, 0xFF11_2233);
        assert_eq!(count(&mut s, b, OP_WearChange), 1);
        s.quest_dye_armor_by_slot(a, 2, 0x0044_5566, true).await;
        assert_eq!(
            { s.cl(a).unwrap().pp.item_tint.Slot[2].Color },
            0x0044_5566,
            "no arms worn: no use flag"
        );
        s.quest_dye_armor_by_slot(a, 9, 0x0077_8899, true).await;
        assert_eq!(count(&mut s, b, OP_WearChange), 2, "slot 9 is no tint");
        // Client:SetMaterial: the profile's material of the chest becomes what is worn there
        let worn = s
            .quest_mob_get(a, "GetEquipmentMaterial", [1.0, 0.0])
            .unwrap();
        assert_ne!(worn, 99.0);
        s.cl(a).unwrap().pp.item_material.Slot[1].Material = 99;
        s.quest_mob_set(a, "SetMaterial", [f64::from(chest), 1001.0, 0.0, 0.0]);
        assert_eq!(
            f64::from({ s.cl(a).unwrap().pp.item_material.Slot[1].Material }),
            worn
        );
        s.cl(a).unwrap().pp.item_material.Slot[1].Material = 0;
        s.quest_mob_set(a, "SetMaterial", [f64::from(chest), 999_999.0, 0.0, 0.0]);
        assert_eq!(
            { s.cl(a).unwrap().pp.item_material.Slot[1].Material },
            0,
            "an unknown item: nothing"
        );
        // Client:SetPrimaryWeaponOrnamentation: nothing held, nothing done; held, the model is worn and shown
        s.quest_mob_set_async(a, "SetPrimaryWeaponOrnamentation", [12345.0, 0.0, 0.0, 0.0])
            .await;
        assert_eq!(count(&mut s, b, OP_WearChange), 2);
        give(&mut s, a, invslot::slotPrimary, 1001, 1);
        s.quest_mob_set_async(a, "SetPrimaryWeaponOrnamentation", [12345.0, 0.0, 0.0, 0.0])
            .await;
        assert_eq!(
            s.quest_mob_get(a, "GetEquipmentMaterial", [7.0, 0.0]),
            Some(12345.0)
        );
        assert_eq!(count(&mut s, b, OP_WearChange), 3);
    }

    #[tokio::test]
    async fn dyeing_armor_uses_a_vial_and_shows_the_new_color() {
        let (mut s, a, b) = world();
        let chest = InventoryProfile::calc_slot_from_material(1);
        give(&mut s, a, chest, 1001, 1);
        // blue 0x33, green 0x22, red 0x11, use tint
        let want = 0x0111_2233u32 | 0xFF00_0000;
        s.handle_dye(a, &dye(want)).await;
        assert_eq!(count(&mut s, a, OP_WearChange), 0);
        let told = s
            .cl(a)
            .unwrap()
            .outbox
            .iter()
            .any(|(_, m)| String::from_utf8_lossy(m).contains("Prismatic"));
        assert!(told, "no vial");
        assert_eq!({ s.cl(a).unwrap().pp.item_tint.Slot[1].Color }, 0);
        // with a vial (three of them)
        give(&mut s, a, 23, PRISMATIC_DYE, 3);
        s.handle_dye(a, &dye(want)).await;
        let c = s.cl(a).unwrap();
        assert_eq!(c.items.inv.get(23).map(|i| i.charges), Some(2));
        assert_eq!(c.items.inv.get(chest).map(|i| i.color), Some(0x0011_2233));
        assert_eq!(
            { c.pp.item_tint.Slot[1].Color } & 0x00FF_FFFF,
            0x0011_2233 & 0x00FF_FFFF
        );
        assert_eq!(count(&mut s, a, OP_Dye), 1, "the answer of the dyeing");
        assert_eq!(count(&mut s, a, OP_WearChange), 1);
        assert_eq!(count(&mut s, b, OP_WearChange), 1, "the others see it");
        // the same tint again: no vial, no packet
        let before = count(&mut s, a, OP_WearChange);
        s.handle_dye(a, &dye(want)).await;
        assert_eq!(count(&mut s, a, OP_WearChange), before);
        assert_eq!(
            s.cl(a).unwrap().items.inv.get(23).map(|i| i.charges),
            Some(2)
        );
        // a short packet
        s.handle_dye(a, &[0u8; 8]).await;
    }

    /// A face change reaches the others with the sender's id, updates the profile and answers with the
    /// accepted line; a wrong size does nothing.
    #[tokio::test]
    async fn a_face_change_reaches_the_others_and_the_profile() {
        let (mut s, a, b) = world();
        let mut d = vec![0u8; 24];
        d[0] = 3;
        d[4] = 5;
        d[6] = 7;
        d[8..12].copy_from_slice(&2u32.to_le_bytes());
        s.handle_face_change(a, &d).await;
        let c = s.cl(a).unwrap();
        assert_eq!((c.pp.haircolor, c.pp.hairstyle, c.pp.face), (3, 5, 7));
        assert_eq!({ c.pp.drakkin_heritage }, 2);
        assert_eq!(count(&mut s, b, OP_SetFace), 1);
        assert_eq!(count(&mut s, a, OP_SetFace), 0, "not back to the sender");
        let pkt = s
            .cl(b)
            .unwrap()
            .outbox
            .iter()
            .find(|(o, _)| *o == OP_SetFace)
            .unwrap()
            .1
            .clone();
        assert_eq!(
            u32::from_le_bytes(pkt[20..24].try_into().unwrap()),
            u32::from(a)
        );
        s.handle_face_change(a, &[0u8; 5]).await;
        assert_eq!(count(&mut s, b, OP_SetFace), 1);
    }

    /// Only a Game Master changes race with an illusion, and everybody gets the packet.
    #[test]
    fn illusions_are_for_game_masters() {
        let (mut s, a, b) = world();
        let mut d = vec![0u8; 256];
        d[68..70].copy_from_slice(&75u16.to_le_bytes());
        s.handle_illusion(a, &d);
        assert_eq!(count(&mut s, b, OP_Illusion), 0);
        s.cl(a).unwrap().pp.gm = 1;
        s.handle_illusion(a, &d);
        assert_eq!(s.cl(a).unwrap().race, 75);
        assert_eq!(count(&mut s, b, OP_Illusion), 1);
        assert_eq!(count(&mut s, a, OP_Illusion), 1);
        s.handle_illusion(a, &d[..100]);
        assert_eq!(count(&mut s, b, OP_Illusion), 1);
        let _ = invslot::slotCursor;
    }
}
