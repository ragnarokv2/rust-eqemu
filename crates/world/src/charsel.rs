//! Character select: the packets world builds there (world/client.cpp SendCharInfo & co,
//! WorldDatabase::GetCharSelectInfo) and the NMS character sets (cached per client, never written
//! back: WritebackCharacterDataCache is empty in the public tree).

use eq_db_repos::Cells;
use eq_db_repos::tables::character_bind::CharacterBind;
use eq_db_repos::tables::character_data::CharacterData;
use eq_db_repos::tables::character_material::CharacterMaterial;
use eq_db_repos::tables::inventory::Inventory;
use eq_db_repos::tables::start_zones::StartZones;
use rand::Rng;

use crate::pod::{set_cstr, size, to_vec, zeroed};
use crate::structs::emu::*;
use crate::text::bytes;
use crate::who::class_bit;
use crate::world::World;

/// MAX_CHARACTER_SETS / EOM_CURRENCY_ID (world/client.h)
pub const MAX_CHARACTER_SETS: u32 = 64;
pub const EOM_CURRENCY_ID: u32 = 6;
/// RoF2::constants::CHARACTER_CREATION_LIMIT (StaticLookup(RoF2)->CharacterCreationLimit)
pub const CHARACTER_CREATION_LIMIT: usize = 12;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct CharSet {
    pub set_id: u32,
    pub name: String,
}

#[derive(Clone, Debug, Default)]
pub struct SetMeta {
    pub default_set: u32,
    pub eom_sets: u32,
    pub bonus_sets: u32,
    pub eom_slots: u32,
    pub bonus_slots: u32,
}

/// The character-set caches of a Client
#[derive(Clone, Debug, Default)]
pub struct Sets {
    pub sets: Vec<CharSet>,
    /// (set_id, character_id)
    pub members: Vec<(u32, u32)>,
    pub meta: SetMeta,
    pub default_set: u32,
    pub selected_set: u32,
    pub eom_available: u32,
    pub characters: Vec<CharacterData>,
}

impl Sets {
    pub fn ids_for_set(&self, set_id: u32) -> Vec<u32> {
        self.members
            .iter()
            .filter(|m| m.0 == set_id)
            .map(|m| m.1)
            .collect()
    }

    /// AddCharacterToSetInCache: no duplicates, at most CHARACTER_CREATION_LIMIT live members
    pub fn add_to_set(&mut self, set_id: u32, char_id: u32) -> bool {
        if self.members.contains(&(set_id, char_id)) {
            return false;
        }
        let valid: Vec<u32> = self.characters.iter().map(|c| c.id).collect();
        let n = self
            .members
            .iter()
            .filter(|m| m.0 == set_id && valid.contains(&m.1))
            .count();
        if n >= CHARACTER_CREATION_LIMIT {
            return false;
        }
        self.members.push((set_id, char_id));
        true
    }

    /// GetCharactersForSetFromCache: live members, sorted by name
    pub fn characters_for_set(&self, set_id: u32) -> Vec<CharacterData> {
        let ids = self.ids_for_set(set_id);
        let mut v: Vec<CharacterData> = self
            .characters
            .iter()
            .filter(|c| ids.contains(&c.id) && c.deleted_at <= 0)
            .cloned()
            .collect();
        v.sort_by(|a, b| a.name.as_bytes().cmp(b.name.as_bytes()));
        v
    }

    /// CreateCharacterSetInCache
    pub fn create_set(&mut self, name: &str) -> CharSet {
        let next = self
            .sets
            .iter()
            .map(|s| s.set_id + 1)
            .max()
            .unwrap_or(1)
            .max(1);
        let s = CharSet {
            set_id: next,
            name: name.to_string(),
        };
        self.sets.push(s.clone());
        s
    }

    /// DeleteCharacterSet: never the last one
    pub fn delete_set(&mut self, set_id: u32) -> bool {
        if self.sets.len() <= 1 {
            return false;
        }
        self.members.retain(|m| m.0 != set_id);
        let before = self.sets.len();
        self.sets.retain(|s| s.set_id != set_id);
        before != self.sets.len()
    }

    pub fn rename_set(&mut self, set_id: u32, name: &str) -> bool {
        if self
            .sets
            .iter()
            .any(|s| s.set_id != set_id && s.name == name)
        {
            return false;
        }
        match self.sets.iter_mut().find(|s| s.set_id == set_id) {
            Some(s) => {
                s.name = name.to_string();
                true
            }
            None => false,
        }
    }

    pub fn max_sets(&self, base: i32) -> u32 {
        // uint8 arithmetic in the C++
        let total = (base as u32)
            .wrapping_add(self.meta.eom_sets)
            .wrapping_add(self.meta.bonus_sets) as u8 as u32;
        total.min(MAX_CHARACTER_SETS)
    }

    pub fn max_slots(&self, base: i32) -> u32 {
        (base as u32)
            .wrapping_add(self.meta.eom_slots)
            .wrapping_add(self.meta.bonus_slots)
    }

    pub fn can_create_character(&self, base_slots: i32) -> bool {
        let n = self.characters.iter().filter(|c| c.deleted_at <= 0).count() as u32;
        n < self.max_slots(base_slots)
    }

    pub fn available_slot_unlocks(&self, max_eom_slots: i32) -> u32 {
        if max_eom_slots == -1 {
            return 999;
        }
        let m = max_eom_slots as u32;
        m.saturating_sub(self.meta.eom_slots)
    }

    pub fn available_set_unlocks(&self, max_eom_sets: i32, base_sets: i32) -> u32 {
        if max_eom_sets == -1 {
            let cur = self.max_sets(base_sets);
            return MAX_CHARACTER_SETS.saturating_sub(cur);
        }
        let m = max_eom_sets as u32;
        m.saturating_sub(self.meta.eom_sets)
    }

    pub fn delete_character_by_name(&mut self, name: &str) -> bool {
        match self
            .characters
            .iter()
            .position(|c| c.name == name && c.deleted_at <= 0)
        {
            Some(i) => {
                self.characters.remove(i);
                true
            }
            None => false,
        }
    }
}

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
                "SELECT id, itemclass, material, elitematerial, idfile, color, maxcharges, stackable FROM {} WHERE id IN ({})",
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
        let multi = self.rules.b("Custom:MulticlassingEnabled");
        let bucket_rows = |key: &'static str| {
            let sql = format!(
                "SELECT character_id, value FROM {} WHERE `key` = '{key}' AND character_id IN ({ids})",
                self.db.t("data_buckets")
            );
            async move {
                if !multi {
                    return vec![];
                }
                self.db
                    .rows(&sql)
                    .await
                    .iter()
                    .map(|r| (Cells(r).u64(0, 0) as u32, Cells(r).string(1, "")))
                    .collect::<Vec<(u32, String)>>()
            }
        };
        let gestalt = bucket_rows("GestaltClasses").await;
        let attack_mode = bucket_rows("attack_mode").await;
        let item_ids: Vec<u32> = inventories.iter().map(|i| i.item_id).collect();
        let items = self.items_info(&item_ids).await;
        let now = eq_db_repos::now();
        for e in chars {
            let mut cse: CharacterSelectEntry_Struct = zeroed();
            set_cstr(&mut cse.Name, &bytes(&e.name));
            let mut classes = 0u32;
            if multi {
                match gestalt.iter().find(|b| b.0 == e.id) {
                    None => cse.Class = e.class_ as u32,
                    Some(b) => {
                        classes = eq_db_repos::ext::to_int(&b.1) as u32;
                        let ids: Vec<u32> =
                            (1..=16).filter(|i| classes & (1 << (i - 1)) != 0).collect();
                        cse.Class = if ids.is_empty() {
                            0xFFFF
                        } else {
                            ids[rand::rng().random_range(0..ids.len())]
                        };
                        cse.Deity = classes;
                        if classes & class_bit(7) != 0 && (e.race == 1 || e.race == 128) {
                            cse.Class = 7;
                        }
                    }
                }
            } else {
                cse.Class = e.class_ as u32;
                cse.Deity = e.deity;
            }
            cse.Race = e.race as u32;
            cse.Level = e.level as u8;
            cse.ShroudClass = cse.Class as u8;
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
                    println!(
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
            if inv.is_empty() {
                println!("Error loading inventory for {}", e.name);
            } else {
                let (mut attack2, mut ranged_gfx) = (false, 0u32);
                if attack_mode.iter().any(|b| b.0 == e.id && b.1 == "2") {
                    attack2 = true;
                    if let Some(r) = inv.iter().find(|i| i.slot_id == 11)
                        && let Some(it) = items.iter().find(|x| x.id == r.item_id)
                    {
                        if r.ornament_idfile != 0 {
                            ranged_gfx = r.ornament_idfile;
                        } else if it.idfile.len() > 2 {
                            ranged_gfx = idfile_number(&it.idfile);
                        }
                    }
                }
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
                        let hm = row.ornament_hero_model as u32;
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
                if attack2 {
                    cse.Equip[7]._base0.Material = 0;
                    cse.PrimaryIDFile = 0;
                    cse.Equip[8]._base0.Material = ranged_gfx;
                    cse.SecondaryIDFile = ranged_gfx;
                }
            }
            let _ = classes;
            out.extend(to_vec(&cse));
        }
        out
    }

    /// Client::SendCharacterSetInfo: OP_SendCharacterSets
    pub async fn character_set_info(&self, s: &mut Sets) -> Vec<u8> {
        if s.sets.is_empty() {
            let d = s.create_set("Default");
            let ids: Vec<u32> = s.characters.iter().map(|c| c.id).collect();
            for id in ids {
                s.add_to_set(d.set_id, id);
            }
        }
        let mut sets = s.sets.clone();
        let mut chars = s.characters.clone();
        let mut classes = std::collections::HashMap::new();
        if self.rules.b("Custom:MulticlassingEnabled") && !chars.is_empty() {
            let ids: Vec<String> = chars.iter().map(|c| c.id.to_string()).collect();
            for r in self
                .db
                .rows(&format!(
                    "SELECT character_id, value FROM {} WHERE `key` = 'GestaltClasses' AND character_id IN ({})",
                    self.db.t("data_buckets"),
                    ids.join(",")
                ))
                .await
            {
                let c = Cells(&r);
                classes.insert(c.u64(0, 0) as u32, eq_db_repos::ext::to_int(&c.string(1, "")) as u32);
            }
        }
        sets.truncate(MAX_CHARACTER_SETS as usize);
        chars.truncate(1000);
        let base_sets = self.rules.i("Custom:BaseCharacterSets");
        let mut l: CharacterSetList_Struct = zeroed();
        l.selected_set = s.selected_set;
        l.default_set = s.default_set;
        l.set_count = sets.len() as u32;
        l.character_count = chars.len() as u32;
        l.max_character_sets = s.max_sets(base_sets);
        l.max_character_slots = s.max_slots(self.rules.i("Custom:BaseCharacterSlots"));
        l.eom_available = s.eom_available;
        l.character_slot_cost = self.rules.i("Custom:EoMUnlockCharacterSlotCost") as u32;
        l.character_set_cost = self.rules.i("Custom:EoMUnlockCharacterSetCost") as u32;
        l.available_slot_unlocks =
            s.available_slot_unlocks(self.rules.i("Custom:EoMUnlockCharacterSlots"));
        l.available_set_unlocks =
            s.available_set_unlocks(self.rules.i("Custom:EoMUnlockCharacterSets"), base_sets);
        for (i, set) in sets.iter().enumerate() {
            l.sets[i].set_id = set.set_id;
            set_cstr(&mut l.sets[i].name, &bytes(&set.name));
        }
        let mut out = to_vec(&l);
        for ch in &chars {
            let mut e: CharacterEntry_Struct = zeroed();
            e.character_id = ch.id;
            set_cstr(&mut e.name, &bytes(&ch.name));
            e.level = ch.level;
            e.classes = classes.get(&ch.id).copied().unwrap_or(0);
            let mine: Vec<u32> = sets
                .iter()
                .filter(|st| s.members.contains(&(st.set_id, ch.id)))
                .map(|st| st.set_id)
                .collect();
            for (j, id) in mine.iter().take(MAX_CHARACTER_SETS as usize).enumerate() {
                e.assigned_sets[j] = *id;
            }
            out.extend(to_vec(&e));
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

    #[test]
    fn sets_cache() {
        let mut s = Sets::default();
        for i in 1..=13u32 {
            s.characters.push(CharacterData {
                id: i,
                name: format!("C{i:02}"),
                deleted_at: -1,
                ..Default::default()
            });
        }
        let d = s.create_set("Default");
        assert_eq!(d.set_id, 1);
        for i in 1..=13 {
            s.add_to_set(1, i);
        }
        // at most 12 per set
        assert_eq!(s.ids_for_set(1).len(), 12);
        assert!(!s.add_to_set(1, 1));
        assert!(!s.delete_set(1), "never the last set");
        let two = s.create_set("Two");
        assert_eq!(two.set_id, 2);
        assert!(!s.rename_set(2, "Default"));
        assert!(s.rename_set(2, "Raid"));
        assert!(s.delete_set(1));
        assert!(s.ids_for_set(1).is_empty());
        assert_eq!(s.max_sets(2), 2);
        assert_eq!(s.available_set_unlocks(-1, 2), 62);
        assert_eq!(s.available_slot_unlocks(12), 12);
        assert!(s.can_create_character(24));
        assert!(!s.can_create_character(13));
    }
}
