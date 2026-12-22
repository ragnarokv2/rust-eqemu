//! Character creation (world/client.cpp OPCharCreate and helpers, WorldDatabase::GetStartZone,
//! SharedDatabase::SetStartingItems, Database::SaveCharacterCreate, Client::StoreCharacter).

use std::collections::BTreeMap;

use eq_db_repos::Cells;
use eq_db_repos::tables::character_bind::CharacterBind;
use eq_db_repos::tables::character_data::CharacterData;
use eq_db_repos::tables::character_languages::CharacterLanguages;
use eq_db_repos::tables::character_leadership_abilities::CharacterLeadershipAbilities;
use eq_db_repos::tables::character_skills::CharacterSkills;
use eq_db_repos::tables::inventory::Inventory;
use eq_db_repos::tables::starting_items::StartingItems;

use crate::charsel::ItemInfo;
use crate::structs::emu::{CharCreate_Struct, RaceClassAllocation, RaceClassCombos};
use crate::world::World;

pub const MAX_PP_SKILL: usize = 100;
pub const MAX_PP_LANGUAGE: usize = 28;
const LANG_MAX: u8 = 100;
const HIGHEST_SKILL: usize = 77;

// skills (common/skills.h)
const SKILL_BIND_WOUND: usize = 9;
const SKILL_FORAGE: usize = 27;
const SKILL_HIDE: usize = 29;
const SKILL_1H_PIERCING: usize = 36;
const SKILL_SAFE_FALL: usize = 39;
const SKILL_SENSE_HEADING: usize = 40;
const SKILL_SNEAK: usize = 42;
const SKILL_SWIMMING: usize = 50;
const SKILL_FISHING: usize = 55;
const SKILL_TINKERING: usize = 57;
const SKILL_ALCOHOL_TOLERANCE: usize = 66;
const SKILL_2H_PIERCING: usize = 77;

fn is_specialized(s: usize) -> bool {
    (43..=47).contains(&s)
}

fn is_tradeskill(s: usize) -> bool {
    matches!(s, 55..=61 | 63 | 64 | 65 | 68 | 69)
}

// races (common/races.h)
pub const HUMAN: u32 = 1;
pub const BARBARIAN: u32 = 2;
pub const ERUDITE: u32 = 3;
pub const WOOD_ELF: u32 = 4;
pub const HIGH_ELF: u32 = 5;
pub const DARK_ELF: u32 = 6;
pub const HALF_ELF: u32 = 7;
pub const DWARF: u32 = 8;
pub const TROLL: u32 = 9;
pub const OGRE: u32 = 10;
pub const HALFLING: u32 = 11;
pub const GNOME: u32 = 12;
pub const IKSAR: u32 = 128;
pub const VAHSHIR: u32 = 130;
pub const FROGLOK: u32 = 330;
pub const DRAKKIN: u32 = 522;

/// IsPlayerRace
pub fn is_player_race(r: u32) -> bool {
    (1..=12).contains(&r) || matches!(r, IKSAR | VAHSHIR | FROGLOK | DRAKKIN)
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Bind {
    pub zone_id: u32,
    pub instance_id: u32,
    pub x: f32,
    pub y: f32,
    pub z: f32,
    pub heading: f32,
}

/// The PlayerProfile_Struct fields character creation sets (the rest are zero)
#[derive(Clone, Debug)]
pub struct Profile {
    pub name: String,
    pub race: u32,
    pub class_: u32,
    pub gender: u32,
    pub deity: u32,
    pub stats: [u32; 7], // STR STA AGI DEX WIS INT CHA
    pub face: u32,
    pub eyecolor1: u32,
    pub eyecolor2: u32,
    pub hairstyle: u32,
    pub haircolor: u32,
    pub beard: u32,
    pub beardcolor: u32,
    pub drakkin_heritage: u32,
    pub drakkin_tattoo: u32,
    pub drakkin_details: u32,
    pub birthday: u32,
    pub lastlogin: u32,
    pub level: u32,
    pub points: u32,
    pub cur_hp: u32,
    pub hunger: u32,
    pub thirst: u32,
    pub pvp: u8,
    pub zone_id: u32,
    pub x: f32,
    pub y: f32,
    pub z: f32,
    pub heading: f32,
    pub binds: [Bind; 5],
    pub skills: [u32; MAX_PP_SKILL],
    pub languages: [u8; MAX_PP_LANGUAGE],
}

/// One inventory item of the new character (slot -> row)
#[derive(Clone, Debug, PartialEq)]
pub struct InvItem {
    pub item_id: u32,
    pub charges: i16,
    pub color: u32,
    pub augs: [u32; 6],
    pub bag_slots: u8,
}

/// CheckCharCreateInfoSoF: a char_create_combinations row and stats within its allocation
pub fn check_sof(
    cc: &CharCreate_Struct,
    combos: &[RaceClassCombos],
    allocs: &[RaceClassAllocation],
) -> bool {
    let Some(combo) = combos.iter().find(|c| {
        c.Class == cc.class_ && c.Race == cc.race && c.Deity == cc.deity && c.Zone == cc.start_zone
    }) else {
        eq_log::error!("[create] Could not find class/race/deity/start_zone combination");
        return false;
    };
    let Some(a) = allocs.iter().find(|a| a.Index == combo.AllocationIndex) else {
        eq_log::error!(
            "[create] Could not find starting stats for selected character combo, cannot verify stats"
        );
        return false;
    };
    let dpa = a.DefaultPointAllocation;
    let max: u32 = dpa.iter().fold(0u32, |s, v| s.wrapping_add(*v));
    // BaseStats order: STR DEX AGI STA INT WIS CHA
    let st = [cc.STR, cc.DEX, cc.AGI, cc.STA, cc.INT, cc.WIS, cc.CHA];
    let base = a.BaseStats;
    for i in 0..7 {
        if st[i] > base[i].wrapping_add(max) || st[i] < base[i] {
            eq_log::info!("[create] stat {i} out of range");
            return false;
        }
    }
    let cur = (0..7).fold(0u32, |s, i| s.wrapping_add(st[i].wrapping_sub(base[i])));
    if cur > max {
        eq_log::info!("[create] Current Stats > Maximum Stats");
        return false;
    }
    true
}

impl Profile {
    fn new() -> Self {
        Profile {
            name: String::new(),
            race: 0,
            class_: 0,
            gender: 0,
            deity: 0,
            stats: [0; 7],
            face: 0,
            eyecolor1: 0,
            eyecolor2: 0,
            hairstyle: 0,
            haircolor: 0,
            beard: 0,
            beardcolor: 0,
            drakkin_heritage: 0,
            drakkin_tattoo: 0,
            drakkin_details: 0,
            birthday: 0,
            lastlogin: 0,
            level: 0,
            points: 0,
            cur_hp: 0,
            hunger: 0,
            thirst: 0,
            pvp: 0,
            zone_id: 0,
            x: 0.0,
            y: 0.0,
            z: 0.0,
            heading: 0.0,
            binds: [Bind::default(); 5],
            skills: [0; MAX_PP_SKILL],
            languages: [0; MAX_PP_LANGUAGE],
        }
    }

    /// SetRacialLanguages
    fn racial_languages(&mut self, troll: i32, ogre: i32, iksar: i32) {
        let l = &mut self.languages;
        let m = LANG_MAX;
        match self.race {
            HUMAN => l[0] = m,
            BARBARIAN => (l[0], l[1]) = (m, m),
            ERUDITE => (l[0], l[2]) = (m, m),
            WOOD_ELF => (l[0], l[3]) = (m, m),
            HIGH_ELF => (l[0], l[4], l[12], l[3]) = (m, 25, 25, m),
            DARK_ELF => (l[0], l[4], l[23], l[12], l[3]) = (m, m, m, m, 25),
            HALF_ELF => (l[0], l[3]) = (m, m),
            DWARF => (l[0], l[5], l[8]) = (m, m, 25),
            TROLL => (l[0], l[23], l[6]) = (troll as u8, m, m),
            OGRE => (l[0], l[23], l[7]) = (ogre as u8, m, m),
            HALFLING => (l[0], l[9]) = (m, m),
            GNOME => (l[0], l[5], l[8]) = (m, 25, m),
            IKSAR => (l[0], l[23], l[18]) = (iksar as u8, m, m),
            VAHSHIR => (l[0], l[16], l[2], l[24]) = (m, m, 25, m),
            FROGLOK => (l[0], l[13], l[6]) = (m, m, 25),
            DRAKKIN => (l[0], l[22], l[21]) = (m, m, m),
            _ => {}
        }
    }

    /// SetRaceStartingSkills
    fn race_skills(&mut self, swim_start: i32) {
        let s = &mut self.skills;
        match self.race {
            DARK_ELF => s[SKILL_HIDE] = 50,
            FROGLOK => {
                if swim_start < 125 {
                    s[SKILL_SWIMMING] = 125;
                }
            }
            GNOME => s[SKILL_TINKERING] = 50,
            HALFLING => (s[SKILL_HIDE], s[SKILL_SNEAK]) = (50, 50),
            IKSAR => {
                s[SKILL_FORAGE] = 50;
                if swim_start < 100 {
                    s[SKILL_SWIMMING] = 100;
                }
            }
            WOOD_ELF => (s[SKILL_FORAGE], s[SKILL_HIDE]) = (50, 50),
            VAHSHIR => (s[SKILL_SAFE_FALL], s[SKILL_SNEAK]) = (50, 50),
            _ => {}
        }
    }

    /// SetClassStartingSkills: the level-1 cap of the character's class
    fn class_skills(&mut self, caps: &BTreeMap<(u8, u8), u8>, client_version: u8) {
        for i in 0..=HIGHEST_SKILL {
            if self.skills[i] != 0 {
                continue;
            }
            if is_specialized(i)
                || (is_tradeskill(i) && i != SKILL_FISHING)
                || i == SKILL_ALCOHOL_TOLERANCE
                || i == SKILL_BIND_WOUND
            {
                continue;
            }
            self.skills[i] = caps
                .get(&(self.class_ as u8, i as u8))
                .copied()
                .unwrap_or(0) as u32;
        }
        // RoF2 (6) is not below RoF2: the Berserker piercing swap does not apply
        if client_version < 6 && self.class_ == 16 {
            self.skills[SKILL_1H_PIERCING] = self.skills[SKILL_2H_PIERCING];
            self.skills[SKILL_2H_PIERCING] = 0;
        }
    }

    /// SetClassLanguages
    fn class_languages(&mut self) {
        if self.class_ == 9 {
            self.languages[10] = LANG_MAX;
        }
    }
}

/// The skill caps at level 1 (SkillCaps::GetSkillCap(class, skill, 1)), (class, skill) -> cap
pub type SkillCaps = BTreeMap<(u8, u8), u8>;

impl World {
    /// LoadCharacterCreateAllocations / LoadCharacterCreateCombos / SkillCaps level 1 / content flags
    pub async fn load_char_create(&mut self) {
        let mut a = vec![];
        for r in self
            .db
            .rows(&format!(
                "SELECT * FROM {} ORDER BY id",
                self.db.t("char_create_point_allocations")
            ))
            .await
        {
            let c = Cells(&r);
            let i = |n| eq_db_repos::ext::to_int(&c.string(n, "")) as u32;
            let mut x: RaceClassAllocation = crate::pod::zeroed();
            x.Index = i(0);
            x.BaseStats = [i(1), i(3), i(4), i(2), i(5), i(6), i(7)];
            x.DefaultPointAllocation = [i(8), i(10), i(11), i(9), i(12), i(13), i(14)];
            a.push(x);
        }
        let mut combos = vec![];
        for r in self
            .db
            .rows(&format!(
                "SELECT * FROM {} ORDER BY race, class, deity, start_zone",
                self.db.t("char_create_combinations")
            ))
            .await
        {
            let c = Cells(&r);
            let i = |n| eq_db_repos::ext::to_int(&c.string(n, "")) as u32;
            combos.push(RaceClassCombos {
                AllocationIndex: i(0),
                Race: i(1),
                Class: i(2),
                Deity: i(3),
                Zone: i(4),
                ExpansionRequired: i(5),
            });
        }
        let mut caps = SkillCaps::new();
        for r in self
            .db
            .rows(&format!(
                "SELECT class_id, skill_id, cap FROM {} WHERE level = 1",
                self.db.t("skill_caps")
            ))
            .await
        {
            let c = Cells(&r);
            caps.insert((c.u8(0, 0), c.u8(1, 0)), c.u32(2, 0) as u8);
        }
        self.content_flags = self
            .db
            .rows(&format!(
                "SELECT flag_name, enabled FROM {}",
                self.db.t("content_flags")
            ))
            .await
            .iter()
            .map(|r| (Cells(r).string(0, ""), Cells(r).i32(1, 0) != 0))
            .collect();
        self.char_create.allocations = a;
        self.char_create.combos = combos;
        self.char_create.skill_caps = caps;
    }

    /// The OP_CharacterCreateRequest reply payload
    pub fn char_create_request_payload(&self) -> Vec<u8> {
        let mut b = vec![0u8];
        b.extend((self.char_create.allocations.len() as u32).to_le_bytes());
        for a in &self.char_create.allocations {
            b.extend(crate::pod::to_vec(a));
        }
        b.extend((self.char_create.combos.len() as u32).to_le_bytes());
        for c in &self.char_create.combos {
            b.extend(crate::pod::to_vec(c));
        }
        b
    }

    /// WorldDatabase::GetStartZone (SoF+ query by zone_id) + SetSoFDefaultStartZone
    async fn start_zone(&self, pp: &mut Profile, cc: &mut CharCreate_Struct) -> bool {
        pp.x = 0.0;
        pp.y = 0.0;
        pp.z = 0.0;
        pp.heading = 0.0;
        pp.zone_id = 0;
        pp.binds[0] = Bind::default();
        let sql = format!(
            "SELECT x, y, z, heading, start_zone, bind_id, bind_x, bind_y, bind_z FROM {} WHERE zone_id = {} AND player_class = {} AND player_deity = {} AND player_race = {} {}",
            self.db.t("start_zones"),
            cc.start_zone as i32,
            cc.class_ as i32,
            cc.deity as i32,
            cc.race as i32,
            self.content_filter()
        );
        let Some(mut c) = self.db.conn().await else {
            return false;
        };
        let Ok(rows) = eq_db_repos::repo::query_raw(&mut c, &sql).await else {
            return false;
        };
        drop(c);
        if let Some(r) = rows.first() {
            let c = Cells(r);
            let f = |i| crate::rules::to_float(&c.string(i, ""));
            let n = |i| eq_db_repos::ext::to_int(&c.string(i, "")) as u32;
            pp.x = f(0);
            pp.y = f(1);
            pp.z = f(2);
            pp.heading = f(3);
            pp.zone_id = n(4);
            pp.binds[0].zone_id = n(5);
            pp.binds[0].x = f(6);
            pp.binds[0].y = f(7);
            pp.binds[0].z = f(8);
            pp.binds[0].heading = f(3);
        } else {
            eq_log::info!("No start_zones entry in database, using defaults");
            let sof = self.rules.i("World:SoFStartZoneID");
            if sof > 0 {
                pp.zone_id = sof as u32;
                cc.start_zone = pp.zone_id;
            } else if cc.start_zone as i32 == self.rules.i("World:TutorialZoneID") {
                pp.zone_id = cc.start_zone;
            } else {
                pp.x = -51.0;
                pp.y = -20.0;
                pp.z = 0.79;
                pp.heading = 0.0;
                pp.zone_id = 394; // Zones::CRESCENT
                pp.binds[0] = Bind {
                    zone_id: 394,
                    instance_id: 0,
                    x: -51.0,
                    y: -20.0,
                    z: 0.79,
                    heading: 0.0,
                };
            }
        }
        if pp.x == 0.0
            && pp.y == 0.0
            && pp.z == 0.0
            && pp.heading == 0.0
            && let Some(z) = self.zone_row(pp.zone_id)
        {
            (pp.x, pp.y, pp.z, pp.heading) = (z.safe_x, z.safe_y, z.safe_z, z.safe_heading);
        }
        let b = pp.binds[0];
        if b.x == 0.0
            && b.y == 0.0
            && b.z == 0.0
            && b.heading == 0.0
            && let Some(z) = self.zone_row(b.zone_id)
        {
            pp.binds[0].x = z.safe_x;
            pp.binds[0].y = z.safe_y;
            pp.binds[0].z = z.safe_z;
            pp.binds[0].heading = z.safe_heading;
        }
        true
    }

    /// SharedDatabase::SetStartingItems: inventory slot -> item
    /// None when `starting_items` could not be read.
    async fn starting_items(&self, pp: &Profile, class_: u32) -> Option<BTreeMap<i32, InvItem>> {
        let mut inv = BTreeMap::new();
        let l: Vec<StartingItems> = self
            .db
            .get_where_checked(&format!("TRUE {}", self.content_filter()))
            .await?;
        let matches = |list: &str, v: u32| {
            let parts: Vec<&str> = list.split('|').collect();
            parts.first() == Some(&"0") || parts.contains(&v.to_string().as_str())
        };
        let v: Vec<&StartingItems> = l
            .iter()
            .filter(|e| {
                matches(&e.class_list, class_)
                    && matches(&e.deity_list, pp.deity)
                    && matches(&e.race_list, pp.race)
                    && matches(&e.zone_id_list, pp.zone_id)
            })
            .collect();
        let ids: Vec<u32> = v.iter().map(|e| e.item_id).collect();
        let items = self.items_info(&ids).await;
        let hot = {
            let e = self.rules.i("World:ExpansionSettings");
            e == -1 || e & 0x0001_0000 != 0
        };
        for e in v {
            let Some(it) = items.iter().find(|i| i.id == e.item_id) else {
                continue;
            };
            let mut charges = e.item_charges as i16;
            if charges == 0 && it.max_charges == -1 {
                charges = 1;
            }
            if charges <= 0 && it.stackable {
                charges = 1;
            }
            let mut slot = e.inventory_slot;
            if slot < 0 {
                slot = find_free_slot(&inv, &items, if hot { 32 } else { 30 });
            }
            if !slot_accepts(&inv, &items, slot) {
                continue;
            }
            inv.insert(
                slot,
                InvItem {
                    item_id: it.id,
                    charges,
                    color: if it.item_class == 0 { it.color } else { 0 },
                    augs: [
                        e.augment_one,
                        e.augment_two,
                        e.augment_three,
                        e.augment_four,
                        e.augment_five,
                        e.augment_six,
                    ],
                    bag_slots: 0,
                },
            );
        }
        Some(inv)
    }

    /// OPCharCreate: validate, build the profile, store it. false = refuse (world then deletes
    /// the reserved name and answers OP_ApproveName 0).
    pub async fn op_char_create(
        &mut self,
        cid: u64,
        name: &str,
        mut cc: CharCreate_Struct,
    ) -> bool {
        if self.client(cid).is_none() {
            return false;
        }
        let account_id = self.client_account_id(cid);
        let admin = self.client_admin(cid);
        eq_log::info!(
            "[create] Name [{name}] race [{}] class [{}] gender [{}] deity [{}] start_zone [{}] tutorial [{}]",
            { cc.race },
            { cc.class_ },
            { cc.gender },
            { cc.deity },
            { cc.start_zone },
            if cc.tutorial != 0 { "true" } else { "false" }
        );
        if !check_sof(&cc, &self.char_create.combos, &self.char_create.allocations) {
            eq_log::error!(
                "[create] CheckCharCreateInfo did not validate the request (bad race/class/stats)"
            );
            return false;
        }
        let h = self.hooks.clone();
        if !h.allow_create(self, cid, &cc).await {
            eq_log::error!("[create] character creation refused by the server's create hook");
            return false;
        }
        let now = eq_db_repos::now() as u32;
        let mut pp = Profile::new();
        pp.name = name.chars().take(63).collect();
        pp.race = cc.race;
        pp.class_ = cc.class_;
        pp.gender = cc.gender;
        pp.deity = cc.deity;
        pp.stats = [cc.STR, cc.STA, cc.AGI, cc.DEX, cc.WIS, cc.INT, cc.CHA];
        pp.face = cc.face;
        pp.eyecolor1 = cc.eyecolor1;
        pp.eyecolor2 = cc.eyecolor2;
        pp.hairstyle = cc.hairstyle;
        pp.haircolor = cc.haircolor;
        pp.beard = cc.beard;
        pp.beardcolor = cc.beardcolor;
        pp.drakkin_heritage = cc.drakkin_heritage;
        pp.drakkin_tattoo = cc.drakkin_tattoo;
        pp.drakkin_details = cc.drakkin_details;
        pp.birthday = now;
        pp.lastlogin = now;
        pp.level = 1;
        pp.points = 5;
        pp.cur_hp = 1000;
        pp.hunger = 6000;
        pp.thirst = 6000;
        let swim = self.rules.i("Skills:SwimmingStartValue");
        pp.skills[SKILL_SWIMMING] = swim as u32;
        pp.skills[SKILL_SENSE_HEADING] = self.rules.i("Skills:SenseHeadingStartValue") as u32;
        pp.racial_languages(
            self.rules.i("Character:TrollCommonTongue"),
            self.rules.i("Character:OgreCommonTongue"),
            self.rules.i("Character:IksarCommonTongue"),
        );
        pp.race_skills(swim);
        let cv = self
            .client(cid)
            .and_then(|c| c.cle)
            .and_then(|c| self.cle(c))
            .map_or(0, |c| c.client_version);
        pp.class_skills(&self.char_create.skill_caps, cv);
        pp.class_languages();
        pp.pvp = (self
            .variable("ServerType")
            .map_or(0, |v| eq_db_repos::ext::to_uint(&v))
            == 1) as u8;
        if self.rules.i("World:SoFStartZoneID") > 0 {
            pp.zone_id = self.rules.i("World:SoFStartZoneID") as u32;
            cc.start_zone = pp.zone_id;
        }
        if !self.start_zone(&mut pp, &mut cc).await {
            return false;
        }
        if pp.zone_id == 0 {
            pp.zone_id = 1; // Zones::QEYNOS
            pp.x = -1.0;
            pp.y = -1.0;
            pp.z = -1.0;
        }
        for i in 1..5 {
            pp.binds[i] = Bind {
                zone_id: pp.zone_id,
                instance_id: 0,
                x: pp.x,
                y: pp.y,
                z: pp.z,
                heading: pp.heading,
            };
        }
        if cc.tutorial != 0 && self.rules.b("World:EnableTutorialButton") {
            pp.zone_id = self.rules.i("World:TutorialZoneID") as u32;
            if let Some(z) = self.zone_row(pp.zone_id) {
                (pp.x, pp.y, pp.z) = (z.safe_x, z.safe_y, z.safe_z);
            }
        }
        if self.rules.b("World:StartZoneSameAsBindOnCreation") {
            pp.binds[0] = Bind {
                zone_id: pp.zone_id,
                instance_id: 0,
                x: pp.x,
                y: pp.y,
                z: pp.z,
                heading: pp.heading,
            };
        }
        let Some(inv) = self.starting_items(&pp, cc.class_).await else {
            eq_log::error!(
                "[create] the starting items could not be read for [{}]",
                pp.name
            );
            return false;
        };
        h.adjust_new_character(self, &cc, &mut pp);
        let _ = admin;
        let ok = self.store_character(account_id, &mut pp, &inv).await;
        if ok {
            let id = self.db.character_id(&pp.name).await;
            h.after_create(self, cid, id, &cc).await;
        }
        // LogInfo in the C++ for both; a creation that could not be stored is an error here
        if ok {
            eq_log::info!("[create] Character creation succeeded for [{}]", pp.name);
        } else {
            eq_log::error!("[create] Character creation failed for [{}]", pp.name);
        }
        ok
    }

    /// Client::StoreCharacter + Database::SaveCharacterCreate
    pub async fn store_character(
        &self,
        account_id: u32,
        pp: &mut Profile,
        inv: &BTreeMap<i32, InvItem>,
    ) -> bool {
        let id = self.db.character_id(&pp.name).await;
        if id == 0 {
            return false;
        }
        if self.zone_name(pp.zone_id).is_none() {
            pp.zone_id = 1;
        }
        let c = CharacterData {
            id,
            account_id: account_id as i32,
            name: pp.name.clone(),
            gender: pp.gender as u8,
            race: pp.race as u16,
            class_: pp.class_ as u8,
            level: pp.level,
            deity: pp.deity,
            birthday: pp.birthday,
            last_login: pp.lastlogin,
            pvp_status: pp.pvp,
            hair_color: pp.haircolor as u8,
            beard_color: pp.beardcolor as u8,
            eye_color_1: pp.eyecolor1 as u8,
            eye_color_2: pp.eyecolor2 as u8,
            hair_style: pp.hairstyle as u8,
            beard: pp.beard as u8,
            points: pp.points,
            cur_hp: pp.cur_hp,
            str: pp.stats[0],
            sta: pp.stats[1],
            cha: pp.stats[6],
            dex: pp.stats[3],
            int_: pp.stats[5],
            agi: pp.stats[2],
            wis: pp.stats[4],
            face: pp.face,
            y: pp.y,
            x: pp.x,
            z: pp.z,
            heading: pp.heading,
            drakkin_heritage: pp.drakkin_heritage,
            drakkin_tattoo: pp.drakkin_tattoo,
            drakkin_details: pp.drakkin_details,
            hunger_level: pp.hunger,
            thirst_level: pp.thirst,
            zone_id: pp.zone_id,
            ..Self::character_create_defaults()
        };
        // Guard: a row that was not written fails the creation (the caller removes the character
        // and the player is told), rather than a character short of its skills or items
        let mut stored = self.db.replace_one(&c).await > 0;
        let binds: Vec<CharacterBind> = (0..5)
            .map(|i| CharacterBind {
                id,
                slot: i,
                zone_id: pp.binds[i as usize].zone_id as u16,
                instance_id: 0,
                x: pp.binds[i as usize].x,
                y: pp.binds[i as usize].y,
                z: pp.binds[i as usize].z,
                heading: pp.binds[i as usize].heading,
            })
            .collect();
        stored &= self.db.replace_many(&binds).await > 0;
        if self.rules.b("Character:GrantHoTTOnCreate") {
            // LeadershipAbilitySlot::HealthOfTargetsTarget
            stored &= self
                .db
                .replace_one(&CharacterLeadershipAbilities {
                    id,
                    slot: 14,
                    rank_: 1,
                })
                .await
                > 0;
        }
        let skills: Vec<CharacterSkills> = (0..MAX_PP_SKILL)
            .map(|i| CharacterSkills {
                id,
                skill_id: i as u16,
                value: pp.skills[i] as u16,
            })
            .collect();
        stored &= self.db.replace_many(&skills).await > 0;
        let langs: Vec<CharacterLanguages> = (0..MAX_PP_LANGUAGE)
            .map(|i| CharacterLanguages {
                id,
                lang_id: i as u16,
                value: pp.languages[i] as u16,
            })
            .collect();
        stored &= self.db.replace_many(&langs).await > 0;
        let rows: Vec<Inventory> = inv
            .iter()
            .filter(|(s, _)| inventory_slot_stored(**s))
            .map(|(s, it)| Inventory {
                character_id: id,
                slot_id: *s as u32,
                item_id: it.item_id,
                charges: it.charges as u16,
                color: it.color,
                augment_one: it.augs[0],
                augment_two: it.augs[1],
                augment_three: it.augs[2],
                augment_four: it.augs[3],
                augment_five: it.augs[4],
                augment_six: it.augs[5],
                guid: self.next_serial(),
                ..Default::default()
            })
            .collect();
        if !rows.is_empty() {
            stored &= self.db.insert_many(&rows).await > 0;
        }
        stored
    }

    /// CharacterDataRepository::NewEntity (what SaveCharacterCreate does not overwrite)
    fn character_create_defaults() -> CharacterData {
        CharacterData::default()
    }

    /// GetNextItemInstSerialNumber: 1, 2, 3, ... per process
    fn next_serial(&self) -> u64 {
        use std::sync::atomic::{AtomicI32, Ordering};
        static NEXT: AtomicI32 = AtomicI32::new(1);
        let v = NEXT.fetch_add(1, Ordering::Relaxed);
        if v == i32::MAX {
            NEXT.store(1, Ordering::Relaxed);
        }
        v as u64
    }
}

/// The StoreCharacter walk: equipment and general (0..=33), general/cursor bags, bank, bank bags
fn inventory_slot_stored(s: i32) -> bool {
    (0..=33).contains(&s)
        || (4010..=6209).contains(&s)
        || (2000..=2023).contains(&s)
        || (6210..=11009).contains(&s)
}

/// InventoryProfile::FindFreeSlot(for_bag = false, try_cursor = false, min_size 0): the first free general slot
/// up to `last`, else the first free slot inside a bag there (a quiver only when its own ItemType is arrow, as
/// upstream checks the bag), else -1.
fn find_free_slot(inv: &BTreeMap<i32, InvItem>, items: &[ItemInfo], last: i32) -> i32 {
    if let Some(s) = (23..=last).find(|s| !inv.contains_key(s)) {
        return s;
    }
    for g in 23..=last {
        let Some(bag) = inv
            .get(&g)
            .and_then(|b| items.iter().find(|i| i.id == b.item_id))
            .filter(|i| i.item_class == 1)
        else {
            continue;
        };
        // BagTypeQuiver 2, ItemTypeArrow 27
        if bag.bag_type == 2 && bag.item_type != 27 {
            continue;
        }
        let base = 4010 + (g - 23) * 200;
        if let Some(s) = (0..i32::from(bag.bag_slots))
            .map(|j| base + j)
            .find(|s| !inv.contains_key(s))
        {
            return s;
        }
    }
    -1
}

/// InventoryProfile::PutItem: possessions and bank directly; a bag slot needs its bag
fn slot_accepts(inv: &BTreeMap<i32, InvItem>, items: &[ItemInfo], slot: i32) -> bool {
    let parent = if (4010..=6009).contains(&slot) {
        Some(23 + (slot - 4010) / 200)
    } else if (6010..=6209).contains(&slot) {
        Some(33)
    } else if (6210..=11009).contains(&slot) {
        Some(2000 + (slot - 6210) / 200)
    } else {
        None
    };
    match parent {
        None => (0..=33).contains(&slot) || (2000..=2023).contains(&slot),
        Some(p) => inv
            .get(&p)
            .and_then(|b| items.iter().find(|i| i.id == b.item_id))
            .is_some_and(|i| i.item_class == 1),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pod::zeroed;

    fn cc() -> CharCreate_Struct {
        let mut c: CharCreate_Struct = zeroed();
        c.class_ = 1;
        c.race = 1;
        c.deity = 396;
        c.start_zone = 2;
        (c.STR, c.STA, c.AGI, c.DEX, c.WIS, c.INT, c.CHA) = (85, 85, 80, 75, 75, 75, 75);
        c
    }

    #[test]
    fn sof_validation() {
        let combos = [RaceClassCombos {
            ExpansionRequired: 0,
            Race: 1,
            Class: 1,
            Deity: 396,
            AllocationIndex: 7,
            Zone: 2,
        }];
        let mut a: RaceClassAllocation = zeroed();
        a.Index = 7;
        a.BaseStats = [85, 75, 80, 85, 75, 75, 75];
        a.DefaultPointAllocation = [5, 5, 0, 5, 0, 0, 0]; // 15 to spend
        assert!(check_sof(&cc(), &combos, &[a]));
        let mut bad = cc();
        bad.STR = 101; // above base + all points
        assert!(!check_sof(&bad, &combos, &[a]));
        let mut low = cc();
        low.STA = 70;
        assert!(!check_sof(&low, &combos, &[a]));
        let mut other = cc();
        other.deity = 1;
        assert!(!check_sof(&other, &combos, &[a]));
        // 16 points spent of 15
        let mut over = cc();
        (over.STR, over.STA, over.AGI, over.DEX) = (91, 85, 85, 80);
        assert!(!check_sof(&over, &combos, &[a]));
    }

    #[test]
    fn languages_and_skills() {
        let mut p = Profile::new();
        p.race = DARK_ELF;
        p.class_ = 9;
        p.racial_languages(0, 0, 0);
        p.class_languages();
        assert_eq!(&p.languages[..5], &[100, 0, 0, 25, 100]);
        assert_eq!(
            (p.languages[10], p.languages[12], p.languages[23]),
            (100, 100, 100)
        );
        p.race_skills(0);
        assert_eq!(p.skills[SKILL_HIDE], 50);
        let mut caps = SkillCaps::new();
        caps.insert((9, 8), 10); // backstab
        caps.insert((9, 61), 5); // tailoring: a tradeskill, skipped
        p.class_skills(&caps, 6);
        assert_eq!(
            (p.skills[8], p.skills[61], p.skills[SKILL_HIDE]),
            (10, 0, 50)
        );
        assert!(is_player_race(DRAKKIN) && !is_player_race(13));
    }

    /// SetStartingItems' FindFreeSlot: a starting item with no slot goes to the first free general slot, and
    /// with every general slot taken into the first free slot of a bag there. Before, it was dropped.
    #[test]
    fn a_starting_item_falls_into_a_bag_when_the_general_slots_are_full() {
        let it = |id| InvItem {
            item_id: id,
            charges: 1,
            color: 0,
            augs: [0; 6],
            bag_slots: 0,
        };
        let items = vec![
            ItemInfo {
                id: 17005,
                item_class: 1,
                bag_slots: 4,
                ..Default::default()
            },
            ItemInfo {
                id: 17006,
                item_class: 1,
                bag_slots: 4,
                bag_type: 2,
                ..Default::default()
            },
        ];
        let mut inv = BTreeMap::new();
        inv.insert(23, it(1));
        assert_eq!(find_free_slot(&inv, &items, 32), 24);
        for s in 24..=32 {
            inv.insert(s, it(1));
        }
        assert_eq!(find_free_slot(&inv, &items, 32), -1, "no bag: no room");
        inv.insert(24, it(17006));
        assert_eq!(
            find_free_slot(&inv, &items, 32),
            -1,
            "a quiver takes nothing"
        );
        inv.insert(25, it(17005));
        inv.insert(4410, it(2));
        assert_eq!(
            find_free_slot(&inv, &items, 32),
            4411,
            "general 3's bag, slot 1"
        );
    }

    #[test]
    fn bag_slots_need_a_bag() {
        let mut inv = BTreeMap::new();
        let items = vec![ItemInfo {
            id: 17005,
            item_class: 1,
            ..Default::default()
        }];
        assert!(!slot_accepts(&inv, &items, 4010));
        inv.insert(
            23,
            InvItem {
                item_id: 17005,
                charges: 1,
                color: 0,
                augs: [0; 6],
                bag_slots: 0,
            },
        );
        assert!(slot_accepts(&inv, &items, 4010));
        assert!(!slot_accepts(&inv, &items, 4210)); // general 2's bag
        assert!(slot_accepts(&inv, &items, 2000));
        assert!(!slot_accepts(&inv, &items, 34));
    }

    /// A new character whose skills cannot be written is not reported as created.
    #[test]
    fn a_character_stored_only_in_part_is_a_failed_creation() {
        let Ok(dir) = std::env::var("EQEMU_SERVER_DIR") else {
            return;
        };
        crate::run_big_stack(async move {
            use mysql_async::prelude::Queryable;
            let opts =
                eq_db_repos::conn::opts_from_eqemu_config(&format!("{dir}/eqemu_config.json"))
                    .unwrap();
            let pool = mysql_async::Pool::new(opts);
            let Ok(mut c) = pool.get_conn().await else {
                eq_db_repos::conn::database_unreachable("the character store test");
            };
            let p = format!("zz_rustworld_cc{}_", std::process::id());
            const TABLES: [&str; 5] = [
                "character_data",
                "character_bind",
                "character_skills",
                "character_languages",
                "inventory",
            ];
            for t in TABLES {
                c.query_drop(format!("DROP TABLE IF EXISTS {p}{t}"))
                    .await
                    .unwrap();
                c.query_drop(format!("CREATE TABLE {p}{t} LIKE {t}"))
                    .await
                    .unwrap();
            }
            c.query_drop(format!(
                "INSERT INTO {p}character_data (id, account_id, name) VALUES (7, 1, 'Zznew')"
            ))
            .await
            .unwrap();
            let cfg = crate::config::Config::parse(
                r#"{"server":{"world":{"shortname":"tst","longname":"Test","key":"k",
                "address":"10.0.0.1","localaddress":"127.0.0.1","bind_address":"127.0.0.1",
                "loginserver1":{"host":"127.0.0.1","port":"1","account":"a","password":"p"}},
                "zones":{"ports":{"low":"7000","high":"7002"}}}}"#,
            )
            .unwrap();
            let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
            let db = crate::db::Db::with_scratch_prefix(pool.clone(), &p);
            let w = World::new(cfg, crate::rules::Rules::default(), db, tx);
            let mut pp = Profile::new();
            pp.name = "Zznew".into();
            let whole = w.store_character(1, &mut pp, &BTreeMap::new()).await;
            c.query_drop(format!(
                "ALTER TABLE {p}character_skills RENAME COLUMN value TO gone"
            ))
            .await
            .unwrap();
            let part = w.store_character(1, &mut pp, &BTreeMap::new()).await;
            for t in TABLES {
                c.query_drop(format!("DROP TABLE {p}{t}")).await.unwrap();
            }
            assert!(whole);
            assert!(!part);
        });
    }
}
