//! Character select: the packets world builds there (world/client.cpp SendCharInfo & co,
//! WorldDatabase::GetCharSelectInfo).

use eq_db_repos::Cells;
use eq_db_repos::tables::character_bind::CharacterBind;
use eq_db_repos::tables::character_data::CharacterData;
use eq_db_repos::tables::character_material::CharacterMaterial;
use eq_db_repos::tables::inventory::Inventory;
use eq_db_repos::tables::start_zones::StartZones;

use crate::pod::{set_cstr, size, to_vec, zeroed};
use crate::structs::emu::*;
use crate::text::bytes;
use crate::world::World;

/// RoF2::constants::CHARACTER_CREATION_LIMIT (StaticLookup(RoF2)->CharacterCreationLimit)
pub const CHARACTER_CREATION_LIMIT: usize = 12;

/// The LogServer packet (Client::SendLogServer)
pub fn log_server(
    short_name: &str,
    mail: bool,
    voice: bool,
    pvp: i32,
    petition: bool,
    fv: bool,
) -> Vec<u8> {
    let mut l: LogServer_Struct = zeroed();
    // memcpy(worldshortname, wsn, strlen(wsn)): no terminator added; bounded here
    let b = bytes(short_name);
    for (d, s) in l.worldshortname.iter_mut().zip(b.iter()) {
        *d = *s as i8;
    }
    if mail {
        l.enablemail = 1;
    }
    if voice {
        l.enablevoicemacros = 1;
    }
    l.enable_pvp = pvp as u8;
    if petition {
        l.enable_petition_wnd = 1;
    }
    if fv {
        l.enable_FV = 1;
    }
    to_vec(&l)
}

/// Client::SendMembership (gold, hardcoded)
pub fn membership() -> Vec<u8> {
    let mut m: Membership_Struct = zeroed();
    m.membership = 2;
    m.races = 0x1ffff;
    m.classes = 0x1ffff;
    m.entrysize = 21;
    let ff = -1i32;
    m.entries = [
        ff, ff, ff, ff, ff, ff, 1, 1, 1, ff, 1, ff, ff, 1, 1, 1, 1, 1, 1, ff, ff,
    ];
    m.exit_url_length = 0;
    to_vec(&m)
}

/// Client::SendMembershipSettings
pub fn membership_details() -> Vec<u8> {
    let mut d: Membership_Details_Struct = zeroed();
    d.membership_setting_count = 66;
    let gold: [i32; 22] = [
        -1, -1, -1, -1, -1, -1, 1, 1, 1, -1, 1, -1, -1, 1, 1, 1, 1, 1, 1, -1, -1, 0,
    ];
    let mut n = 0;
    for (id, v) in gold.iter().enumerate() {
        for idx in 0..3 {
            d.settings[n].setting_index = idx;
            d.settings[n].setting_id = id as u32;
            d.settings[n].setting_value = *v;
            n += 1;
        }
    }
    d.race_entry_count = 15;
    d.class_entry_count = 15;
    let (mut p1, mut p2, mut bit) = (90287u32, 90301u32, 1u32);
    for e in 0..15 {
        if e == 0 {
            d.membership_races[0].purchase_id = 1;
            d.membership_races[0].bitwise_entry = 0x1ffff;
            d.membership_classes[0].purchase_id = 1;
            d.membership_classes[0].bitwise_entry = 0x1ffff;
        } else {
            d.membership_races[e].purchase_id = p1;
            if e < 3 {
                d.membership_classes[e].purchase_id = p1;
            } else {
                d.membership_classes[e].purchase_id = p2;
                p2 += 1;
            }
            if e == 1 || e == 2 {
                d.membership_races[e].bitwise_entry = 4110;
                d.membership_classes[e].bitwise_entry = 4614;
            } else {
                if e == 12 {
                    bit *= 2;
                }
                d.membership_races[e].bitwise_entry = bit;
                d.membership_classes[e].bitwise_entry = bit;
            }
            p1 += 1;
        }
        bit = bit.wrapping_mul(2);
    }
    to_vec(&d)
}

/// The ApproveWorld blob (Client::SendApproveWorld): 544 bytes, the C++ `foo` at unknown544
pub fn approve_world() -> Vec<u8> {
    let mut b = vec![0u8; size::<ApproveWorld_Struct>()];
    let head: [u8; 88] = [
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x37, 0x87, 0x13, 0xbe, 0xc8, 0xa7, 0x77,
        0xcb, 0x27, 0xed, 0xe1, 0xe6, 0x5d, 0x1c, 0xaa, 0xd3, 0x3c, 0x26, 0x3b, 0x6d, 0x8c, 0xdb,
        0x36, 0x8d, 0x91, 0x72, 0xf5, 0xbb, 0xe0, 0x5c, 0x50, 0x6f, 0x09, 0x6d, 0xc9, 0x1e, 0xe7,
        0x2e, 0xf4, 0x38, 0x1b, 0x5e, 0xa8, 0xc2, 0xfe, 0xb4, 0x18, 0x4a, 0xf7, 0x72, 0x85, 0x13,
        0xf5, 0x63, 0x6c, 0x16, 0x69, 0xf4, 0xe0, 0x17, 0xff, 0x87, 0x11, 0xf3, 0x2b, 0xb7, 0x73,
        0x04, 0x37, 0xca, 0xd5, 0x77, 0xf8, 0x03, 0x20, 0x0a, 0x56, 0x8b, 0xfb, 0x35,
    ];
    b[..88].copy_from_slice(&head);
    b[88] = 0xff;
    b[89] = 0x59;
    // row 16 (offset 256): ...0x15 at 268; row 17: 0x53 0xC3 at 280; the last byte of row 33: 0x01
    b[268] = 0x15;
    b[280] = 0x53;
    b[281] = 0xC3;
    b[540] = 0x01;
    b
}

/// The unsupported-client entry (Client::SendUnsupportedClientPacket)
pub fn unsupported_client(message: &str) -> Vec<u8> {
    let mut cs: CharacterSelect_Struct = zeroed();
    cs.CharCount = 1;
    cs.TotalChars = 1;
    let mut e: CharacterSelectEntry_Struct = zeroed();
    set_cstr(&mut e.Name, &bytes(message));
    e.Race = 1;
    e.Class = 1;
    e.Level = 1;
    e.ShroudClass = 1;
    e.ShroudRace = 1;
    e.Zone = u16::MAX;
    let mut b = to_vec(&cs);
    b.extend(to_vec(&e));
    b
}

/// Item fields char select reads (shared memory in the C++; the `items` table here)
#[derive(Clone, Debug, Default)]
pub struct ItemInfo {
    pub id: u32,
    pub item_class: u8,
    pub material: u32,
    pub elite_material: u32,
    pub idfile: Vec<u8>,
    pub color: u32,
    pub max_charges: i32,
    pub stackable: bool,
    pub heros_forge_model: i32,
    /// BagSlots, BagType, ItemType (InventoryProfile::FindFreeSlot)
    pub bag_slots: u8,
    pub bag_type: u8,
    pub item_type: u8,
}

/// EQ::InventoryProfile::CalcSlotFromMaterial for the nine texture slots
fn slot_from_material(m: usize) -> u32 {
    [2, 17, 7, 9, 12, 18, 19, 13, 14][m]
}

/// Strings::ToInt(&IDFile[2]) when the IDFile is longer than 2 ("IT123" -> 123)
fn idfile_number(idfile: &[u8]) -> u32 {
    if idfile.len() <= 2 {
        return 0;
    }
    eq_db_repos::ext::to_int(&crate::text::lossy(&idfile[2..])) as u32
}

impl World {
    /// Database item lookup (GetItem) for a few ids
    pub async fn items_info(&self, ids: &[u32]) -> Vec<ItemInfo> {
        if ids.is_empty() {
            return vec![];
        }
        let list: Vec<String> = ids.iter().map(|i| i.to_string()).collect();
        self.db
            .rows(&format!(
                "SELECT id, itemclass, material, elitematerial, idfile, color, maxcharges, stackable, herosforgemodel, bagslots, bagtype, itemtype FROM {} WHERE id IN ({})",
                self.db.t("items"),
                list.join(",")
            ))
            .await
            .iter()
            .map(|r| {
                let c = Cells(r);
                ItemInfo {
                    id: c.u32(0, 0),
                    item_class: c.u8(1, 0),
                    material: c.u32(2, 0),
                    elite_material: c.u32(3, 0),
                    idfile: c.raw(4).unwrap_or_default().to_vec(),
                    color: c.u32(5, 0),
                    max_charges: c.i32(6, 0),
                    stackable: c.i32(7, 0) != 0,
                    heros_forge_model: c.i32(8, 0),
                    bag_slots: c.u8(9, 0),
                    bag_type: c.u8(10, 0),
                    item_type: c.u8(11, 0),
                }
            })
            .collect()
    }

    /// ContentFilterCriteria::apply(): the expansion and content-flag filter on content tables
    pub fn content_filter(&self) -> String {
        let mut exp = self.rules.i("Expansion:CurrentExpansion");
        if exp == -1 {
            exp = 99;
        }
        let mut s = format!(
            " AND (min_expansion <= {exp} OR min_expansion = -1) AND (max_expansion >= {exp} OR max_expansion = -1)"
        );
        let on: Vec<&str> = self
            .content_flags
            .iter()
            .filter(|f| f.1)
            .map(|f| f.0.as_str())
            .collect();
        let off: Vec<&str> = self
            .content_flags
            .iter()
            .filter(|f| !f.1)
            .map(|f| f.0.as_str())
            .collect();
        let en = if on.is_empty() {
            String::new()
        } else {
            format!(
                " OR CONCAT(',', content_flags, ',') REGEXP ',({}),' ",
                on.join("|")
            )
        };
        let dis = if off.is_empty() {
            String::new()
        } else {
            format!(
                " OR CONCAT(',', content_flags_disabled, ',') REGEXP ',({}),' ",
                off.join("|")
            )
        };
        s.push_str(&format!(
            " AND ((content_flags IS NULL OR content_flags = ''){en}) "
        ));
        s.push_str(&format!(
            " AND ((content_flags_disabled IS NULL OR content_flags_disabled = ''){dis}) "
        ));
        s
    }

    pub fn zone_row(&self, zone_id: u32) -> Option<crate::db::ZoneRow> {
        self.zone_rows
            .iter()
            .find(|z| z.zoneidnumber == zone_id && z.version == 0)
            .cloned()
    }

    /// WorldDatabase::GetCharSelectInfo: the OP_SendCharInfo payload for these characters
    pub async fn char_select_info(&self, characters: &[CharacterData]) -> Vec<u8> {
        let limit = CHARACTER_CREATION_LIMIT;
        let chars: Vec<&CharacterData> = characters.iter().take(limit).collect();
        let mut cs: CharacterSelect_Struct = zeroed();
        cs.CharCount = chars.len() as u32;
        cs.TotalChars = limit as u32;
        let mut out = to_vec(&cs);
        if chars.is_empty() {
            return out;
        }
        let ids: Vec<String> = chars.iter().map(|c| c.id.to_string()).collect();
        let ids = ids.join(",");
        let inventories: Vec<Inventory> = self
            .db
            .get_where(&format!(
                "`character_id` IN ({ids}) AND `slot_id` BETWEEN 2 AND 19"
            ))
            .await;
        let binds: Vec<CharacterBind> = self
            .db
            .get_where(&format!("`id` IN ({ids}) ORDER BY id, slot"))
            .await;
        let materials: Vec<CharacterMaterial> = self
            .db
            .get_where(&format!("`id` IN ({ids}) ORDER BY id, slot"))
            .await;
        let h = self.hooks.clone();
        let ids_u32: Vec<u32> = chars.iter().map(|c| c.id).collect();
        h.char_select_prefetch(self, &ids_u32).await;
        let item_ids: Vec<u32> = inventories.iter().map(|i| i.item_id).collect();
        let items = self.items_info(&item_ids).await;
        let now = eq_db_repos::now();
        for e in chars {
            let mut cse: CharacterSelectEntry_Struct = zeroed();
            set_cstr(&mut cse.Name, &bytes(&e.name));
            cse.Class = e.class_;
            cse.Deity = e.deity;
            h.char_select_entry_start(self, e, &mut cse);
            cse.Race = e.race as u32;
            cse.Level = e.level as u8;
            cse.ShroudClass = cse.Class;
            cse.ShroudRace = cse.Race;
            cse.Zone = e.zone_id as u16;
            cse.Gender = e.gender;
            cse.Face = e.face as u8;
            cse.Unknown15 = 0xFF;
            cse.Unknown19 = 0xFF;
            cse.DrakkinTattoo = e.drakkin_tattoo;
            cse.DrakkinDetails = e.drakkin_details;
            cse.HairColor = e.hair_color;
            cse.BeardColor = e.beard_color;
            cse.EyeColor1 = e.eye_color_1;
            cse.EyeColor2 = e.eye_color_2;
            cse.HairStyle = e.hair_style;
            cse.Beard = e.beard;
            cse.DrakkinHeritage = e.drakkin_heritage;
            cse.Enabled = 1;
            cse.LastLogin = e.last_login;
            if self.rules.b("World:EnableReturnHomeButton")
                && (now as i32).wrapping_sub(e.last_login as i32)
                    >= self.rules.i("World:MinOfflineTimeToReturnHome")
            {
                cse.GoHome = 1;
            }
            if self.rules.b("World:EnableTutorialButton")
                && cse.Level as i32 <= self.rules.i("World:MaxLevelForTutorial")
            {
                cse.Tutorial = 1;
            }
            // binds: fill a missing home/bind from start_zones, then slots 1-3 from home
            let mut home = CharacterBind::default();
            let (mut has_home, mut has_bind, mut bind_count) = (false, false, 0);
            for b in binds.iter().filter(|b| b.id == e.id) {
                if b.slot == 4 {
                    has_home = true;
                    home = b.clone();
                }
                if b.slot == 0 {
                    has_bind = true;
                }
                bind_count += 1;
            }
            if !has_home || !has_bind {
                let sz: Vec<StartZones> = self
                    .db
                    .get_where(&format!(
                        "`player_class` = {} AND `player_deity` = {} AND `player_race` = {} {}",
                        { cse.Class },
                        { cse.Deity },
                        { cse.Race },
                        self.content_filter()
                    ))
                    .await;
                if let Some(s) = sz.first() {
                    home.x = s.x;
                    home.y = s.y;
                    home.z = s.z;
                    home.heading = s.heading;
                    if s.bind_id != 0 {
                        home.zone_id = s.bind_id as u16;
                        if let Some(z) = self.zone_row(home.zone_id as u32) {
                            home.x = z.safe_x;
                            home.y = z.safe_y;
                            home.z = z.safe_z;
                            home.heading = z.safe_heading;
                        }
                    } else {
                        home.zone_id = s.zone_id as u16;
                        if home.x == 0.0
                            && home.y == 0.0
                            && home.z == 0.0
                            && home.heading == 0.0
                            && let Some(z) = self.zone_row(home.zone_id as u32)
                        {
                            home.x = z.safe_x;
                            home.y = z.safe_y;
                            home.z = z.safe_z;
                            home.heading = z.safe_heading;
                        }
                    }
                } else {
                    eq_log::info!(
                        "[charsel] No start zone found for class [{}] deity [{}] race [{}]",
                        { cse.Class },
                        { cse.Deity },
                        { cse.Race }
                    );
                }
                let mut b = home.clone();
                b.id = e.id;
                b.instance_id = 0;
                if !has_home {
                    b.slot = 4;
                    self.db.replace_one(&b).await;
                }
                if !has_bind {
                    b.slot = 0;
                    self.db.replace_one(&b).await;
                }
            }
            if bind_count < 5 {
                // pp.binds[1..4] are always zero here (the profile is memset), so all three are
                // rewritten from home on every char select with fewer than 5 binds (kept)
                let v: Vec<CharacterBind> = (1..4)
                    .map(|i| CharacterBind {
                        id: e.id,
                        slot: i,
                        zone_id: home.zone_id,
                        instance_id: 0,
                        x: home.x,
                        y: home.y,
                        z: home.z,
                        heading: home.heading,
                    })
                    .collect();
                self.db.replace_many(&v).await;
            }
            // tints: Color is written last over the RGB/UseTint union, so UseTint is its top byte
            let mut tint = [0u32; 9];
            for m in materials.iter().filter(|m| m.id == e.id) {
                // the C++ indexes Slot[cm.slot] unchecked
                if let Some(t) = tint.get_mut(m.slot as usize) {
                    *t = m.color;
                }
            }
            let inv: Vec<&Inventory> = inventories
                .iter()
                .filter(|i| i.character_id == e.id && ![3, 4, 5, 6, 8, 15, 16].contains(&i.slot_id))
                .collect();
            // GetCharSelInventory is false when the account's characters wear nothing at all (not when this
            // one is naked), and the C++ says so with a printf: nothing failed, so it is no error line
            if inventories.is_empty() {
                eq_log::info!("Error loading inventory for {}", e.name);
            } else {
                for m in 0..9 {
                    let slot = slot_from_material(m);
                    let Some(row) = inv.iter().find(|i| i.slot_id == slot) else {
                        continue;
                    };
                    let Some(it) = items.iter().find(|x| x.id == row.item_id) else {
                        continue;
                    };
                    if m > 6 {
                        let mut f = 0;
                        if row.ornament_idfile != 0 {
                            f = row.ornament_idfile;
                            cse.Equip[m]._base0.Material = f;
                        } else if it.idfile.len() > 2 {
                            f = idfile_number(&it.idfile);
                            cse.Equip[m]._base0.Material = f;
                        }
                        if m == 7 {
                            cse.PrimaryIDFile = f;
                        } else {
                            cse.SecondaryIDFile = f;
                        }
                    } else {
                        let inst_color = if row.color > 0 {
                            row.color
                        } else if it.item_class == 0 {
                            it.color
                        } else {
                            0
                        };
                        let use_tint = tint[m] >> 24 != 0;
                        let color = if use_tint { tint[m] } else { inst_color };
                        cse.Equip[m]._base0.Material = it.material;
                        cse.Equip[m]._base0.EliteModel = it.elite_material;
                        // no ornament at all: the item's own Hero's Forge model (upstream #4966)
                        let hm = if row.ornament_icon != 0
                            || row.ornament_idfile != 0
                            || row.ornament_hero_model != 0
                        {
                            row.ornament_hero_model
                        } else {
                            it.heros_forge_model.max(0)
                        } as u32;
                        cse.Equip[m]._base0.HerosForgeModel = if hm == 0 {
                            0
                        } else if hm >= 1000 {
                            hm
                        } else {
                            hm * 100 + m as u32
                        };
                        cse.Equip[m]._base20.Color = color;
                    }
                }
                h.char_select_entry_end(self, e, &inv, &items, &mut cse);
            }
            out.extend(to_vec(&cse));
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn approve_world_blob() {
        let b = approve_world();
        assert_eq!(b.len(), 544);
        assert_eq!(&b[8..12], &[0x37, 0x87, 0x13, 0xbe]);
        assert_eq!(&b[86..90], &[0xfb, 0x35, 0xff, 0x59]);
        assert_eq!(b[268], 0x15);
        assert_eq!(&b[280..282], &[0x53, 0xC3]);
        assert_eq!(b[540], 1);
        assert_eq!(
            b.iter().filter(|&&x| x != 0).count(),
            88 - 8 + 2 + 1 + 2 + 1
        );
    }
}
