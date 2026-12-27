//! Tests with a fake zone. Expected behavior comes from upstream zone/quest_parser_collection.cpp,
//! lua_parser.cpp and lua_parser_events.cpp (1d9cb5c); the scripts below are original.

use super::*;
use std::cell::{Cell, RefCell};
use std::fs;
use std::sync::atomic::{AtomicU32, Ordering};

static DIR_N: AtomicU32 = AtomicU32::new(0);

struct Dir(PathBuf);

impl Dir {
    fn new() -> Dir {
        let n = DIR_N.fetch_add(1, Ordering::SeqCst);
        let p = std::env::temp_dir().join(format!("eq-quest-lua-test-{}-{n}", std::process::id()));
        let _ = fs::remove_dir_all(&p);
        fs::create_dir_all(&p).unwrap();
        Dir(p)
    }
    fn put(&self, rel: &str, src: &str) {
        let f = self.0.join(rel);
        fs::create_dir_all(f.parent().unwrap()).unwrap();
        fs::write(f, src).unwrap();
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// a quest_globals row: (name, value, npcid, charid, zoneid)
type QgRow = (String, String, u32, i32, u32);

#[derive(Default)]
struct Fake {
    now: Cell<u64>,
    calls: RefCell<Vec<String>>,
    log: RefCell<Vec<String>>,
    mobs: RefCell<std::collections::HashMap<u32, MobInfo>>,
    actions: RefCell<Vec<HostAction>>,
    instance_log: RefCell<Vec<String>>,
    exp_log: RefCell<Vec<String>>,
    data_log: std::rc::Rc<RefCell<Vec<String>>>,
    sql_ends: Cell<u32>,
    evars: RefCell<std::collections::HashMap<(u32, String), String>>,
    zvars: RefCell<std::collections::BTreeMap<String, String>>,
    rules: RefCell<std::collections::HashMap<String, String>>,
    /// quest_globals rows: (name, value, npcid, charid, zoneid)
    qglobals: RefCell<Vec<QgRow>>,
    /// `spawn_slot`: the next id to reserve (0 = the host reserves none)
    next_spawn: Cell<u32>,
}

impl Fake {
    fn add_mob(&self, id: u32, kind: EntKind, name: &str, pos: [f32; 4]) {
        self.mobs.borrow_mut().insert(
            id,
            MobInfo {
                kind: Some(kind),
                name: name.into(),
                level: 50,
                hp: 40,
                max_hp: 80,
                pos,
                ..Default::default()
            },
        );
    }
    fn actions(&self) -> Vec<HostAction> {
        self.actions.borrow().clone()
    }
    fn calls(&self) -> Vec<String> {
        self.calls.borrow().clone()
    }
    fn rec(&self, s: String) {
        self.calls.borrow_mut().push(s);
    }
}

/// Fails to prepare on `no_table` and to execute on `dup`, else gives two rows.
struct FakeSql(std::rc::Rc<RefCell<Vec<String>>>);

impl crate::SqlSession for FakeSql {
    fn prepare(&self, query: &str) -> Result<(), String> {
        match query.contains("no_table") {
            true => Err(format!("Prepare error: {query}")),
            false => Ok(()),
        }
    }
    fn execute(&self, query: &str, p: Vec<crate::SqlParam>) -> Result<crate::SqlReply, String> {
        use crate::SqlVal::*;
        self.0.borrow_mut().push(format!("{query} {p:?}"));
        if query.contains("dup") {
            return Err("Execute error: (1062) [Duplicate entry]".into());
        }
        Ok(crate::SqlReply {
            columns: vec!["id".into(), "name".into()],
            rows: vec![vec![Num(1.0), Str(b"a".to_vec())], vec![Num(2.0), Null]],
            affected: 3,
            insert_id: 9,
        })
    }
    fn close(&self) {
        self.0.borrow_mut().push("close".into());
    }
}

impl QuestHost for Fake {
    fn sql_end_event(&self) {
        self.sql_ends.set(self.sql_ends.get() + 1);
    }
    fn spawn_slot(&self, npc_type: u32, unique: bool) -> Option<crate::SpawnSlot> {
        // NPC type 200 is mob 8 here
        if unique && npc_type == 200 {
            return Some(crate::SpawnSlot::Existing(8));
        }
        if npc_type == 404 {
            return Some(crate::SpawnSlot::Refused);
        }
        let id = self.next_spawn.get();
        (id != 0).then(|| {
            self.next_spawn.set(id + 1);
            crate::SpawnSlot::Reserved(id)
        })
    }
    fn rule(&self, name: &str) -> Option<String> {
        self.rules.borrow().get(name).cloned()
    }
    fn rule_at(&self, kind: char, index: i64) -> Option<String> {
        // the first rule of each kind in ruletypes.h order
        let v = match (kind, index) {
            ('I', 0) => "65",
            ('R', 0) => "0.5",
            ('B', 0) => "true",
            ('S', 0) => "abc",
            _ => return None,
        };
        Some(v.into())
    }
    fn client_count_item(&self, _client: u32, item_id: u32) -> u32 {
        // the initiator holds 5 of item 31337
        if item_id == 31337 { 5 } else { 0 }
    }
    fn zone_short_name(&self) -> String {
        "testzone".into()
    }
    fn instance_version(&self) -> u32 {
        0
    }
    fn zone_loaded(&self) -> bool {
        true
    }
    // npc type 100 = "Guard`Bob", 200 = "Bystander"; entity 7 -> type 100, entity 8 -> type 200
    fn npc_type_name(&self, id: u32) -> Option<String> {
        match id {
            100 => Some("Guard`Bob".into()),
            200 => Some("Bystander".into()),
            _ => None,
        }
    }
    fn npc_type_id(&self, e: u32) -> u32 {
        match e {
            7 => 100,
            8 => 200,
            9 => 555,
            _ => 0,
        }
    }
    fn now_ms(&self) -> u64 {
        self.now.get()
    }
    fn is_valid_spell(&self, id: u32) -> bool {
        id == 2000 || id == 2049
    }
    fn mob_name(&self, id: u32) -> String {
        format!("mob{id}")
    }
    fn mob_hp(&self, id: u32) -> i64 {
        id as i64 * 10
    }
    fn mob_level(&self, id: u32) -> i32 {
        // the snapshot's level (50 for a mob that did not set one)
        self.mobs
            .borrow()
            .get(&id)
            .map_or(50, |m| if m.level > 0 { m.level } else { 50 })
    }
    fn mob_say(&self, id: u32, msg: &str, lang: Option<u8>) {
        self.rec(format!("say {id} {msg} {lang:?}"));
    }
    fn mob_shout(&self, id: u32, msg: &str, _l: Option<u8>) {
        self.rec(format!("shout {id} {msg}"));
    }
    fn mob_emote(&self, id: u32, msg: &str) {
        self.rec(format!("emote {id} {msg}"));
    }
    fn reserve_entity_id(&self) -> u32 {
        900
    }
    fn mob_message(&self, id: u32, ty: u32, msg: &str) {
        self.rec(format!("message {id} {ty} {msg}"));
    }
    fn client_add_exp(&self, id: u32, exp: u32) {
        self.rec(format!("exp {id} {exp}"));
    }
    fn client_summon_item(&self, id: u32, i: &SummonItem) {
        self.rec(format!(
            "summon {id} {} {} {:?}{}",
            i.item_id,
            i.charges,
            i.augments,
            if i.attuned || i.to_slot != -1 {
                format!(" attuned {} slot {}", i.attuned, i.to_slot)
            } else {
                String::new()
            }
        ));
    }
    fn mob_info(&self, id: u32) -> Option<MobInfo> {
        self.mobs.borrow().get(&id).cloned()
    }
    fn entities(&self, kind: EntKind) -> Vec<EntRef> {
        let mut v: Vec<EntRef> = self
            .mobs
            .borrow()
            .iter()
            .filter(|(_, m)| m.kind == Some(kind))
            .map(|(&id, _)| EntRef { id, kind })
            .collect();
        v.sort_by_key(|r| r.id);
        v
    }
    fn act(&self, a: HostAction) {
        self.actions.borrow_mut().push(a);
    }
    fn client_has_item(&self, id: u32, item: u32) -> bool {
        self.mobs
            .borrow()
            .get(&id)
            .is_some_and(|m| m.items.contains(&item))
    }
    fn zone_ids(&self) -> (u32, u32, String) {
        (77, 3, "Test Zone".into())
    }
    fn task_selector(&self, client_id: u32, mob_id: u32, tasks: &[u32], ignore_cooldown: bool) {
        self.rec(format!(
            "task_selector {client_id} {mob_id} {tasks:?} {ignore_cooldown}"
        ));
    }
    fn assign_task(
        &self,
        client_id: u32,
        mob_id: u32,
        task_id: u32,
        enforce_level_requirement: bool,
    ) {
        self.rec(format!(
            "assign_task {client_id} {mob_id} {task_id} {enforce_level_requirement}"
        ));
    }
    fn log_quest_error(&self, msg: &str) {
        self.log.borrow_mut().push(msg.to_string());
    }
    fn log_debug(&self, level: i32, msg: &str) {
        self.rec(format!("debug {level} {msg}"));
    }
    fn expedition_call(&self, c: crate::ExpCall) -> crate::ExpReply {
        use crate::ExpCall::*;
        self.exp_log.borrow_mut().push(format!("{c:?}"));
        match c {
            Create { .. } => crate::ExpReply { id: 9, info: None },
            Info(9) => crate::ExpReply {
                id: 9,
                info: Some(crate::DzInfo {
                    name: "Test Exp".into(),
                    leader: "Tester".into(),
                    zone_id: 77,
                    instance_id: 3,
                    members: vec![("Tester".into(), 555), ("Other".into(), 556)],
                    lockouts: vec!["Boss".into()],
                    uuid: "u-1".into(),
                    lockout_secs: vec![("Boss".into(), 90)],
                    seconds_remaining: 120,
                    ..Default::default()
                }),
            },
            ByCharacter(555) | ByZoneInstance { .. } | Exists(9) => {
                crate::ExpReply { id: 9, info: None }
            }
            _ => crate::ExpReply::default(),
        }
    }
    fn inventory_calc(&self, kind: u8, a: i32, b: i32) -> i32 {
        a + b + i32::from(kind)
    }
    fn corpse_info(&self, id: u32) -> Option<crate::CorpseInfo> {
        (id == CLIENT).then(|| crate::CorpseInfo {
            char_id: 55,
            db_id: 66,
            owner: "Bob".into(),
            decay_ms: 1500,
            decay_total: 3000,
            locked: true,
            items: vec![(5, -1, 1), (6, 13, 2), (5, -1, 3)],
            looters: vec![9],
            ..Default::default()
        })
    }
    fn object_ids(&self) -> Vec<u32> {
        vec![20, 21]
    }
    fn object_info(&self, id: u32) -> Option<crate::ObjectInfo> {
        (id == 20 || id == 21).then(|| crate::ObjectInfo {
            id,
            db_id: id + 100,
            kind: 5,
            icon: 7,
            item_id: if id == 20 { 1234 } else { 0 },
            model: "IT63_ACTORDEF".into(),
            pos: [1.0, 2.0, 3.0, 4.0],
            ground_spawn: id == 21,
        })
    }
    fn spawn_ids(&self) -> Vec<u32> {
        vec![9, 10]
    }
    fn spawn_info(&self, id: u32) -> Option<crate::SpawnInfo> {
        (id == 9).then_some(crate::SpawnInfo {
            spawn2_id: 9,
            respawn_time: 640,
            variance: 30,
            spawn_group_id: 77,
            current_npc_id: 5,
            condition_id: 2,
            kill_count: 4,
            enabled: true,
            npc_pointer: true,
            pos: [1.5, 2.5, 3.5, 90.0],
        })
    }
    fn door_ids(&self) -> Vec<u32> {
        vec![12, 15]
    }
    fn door_info(&self, door_id: u32) -> Option<crate::DoorInfo> {
        (door_id == 15 || door_id == 12).then(|| crate::DoorInfo {
            entity_id: door_id,
            door_id,
            open_type: 58,
            lockpick: 100,
            pos: [1.0, 2.0, 3.0, 4.0],
            // door 12 stands open
            open: door_id == 12,
            ..Default::default()
        })
    }
    fn client_item_at(&self, client: u32, slot: i16, bag: Option<u8>) -> Option<crate::SlotItem> {
        self.rec(format!("item_at {client} {slot} {bag:?}"));
        let item = |id: u32| ItemInfo {
            id,
            charges: 1,
            name: format!("item{id}"),
            stackable: false,
            ..Default::default()
        };
        // slot 13 holds item 100 with item 300 in its second socket
        (slot == 13 && bag.is_none()).then(|| crate::SlotItem {
            item: item(100),
            augments: vec![None, Some(item(300))],
        })
    }
    fn client_ldon_stats(&self, client: u32) -> Option<crate::LdonStats> {
        (client == CLIENT).then_some(crate::LdonStats {
            wins: [1, 2, 3, 4, 5],
            losses: [0, 0, 0, 0, 7],
            points: [10, 0, 0, 0, -1],
        })
    }
    fn check_los(&self, id: u32, to: crate::LosTarget) -> bool {
        self.rec(format!("los {id} {to:?}"));
        true
    }
    fn client_take_money(&self, client: u32, copper: u64, update_client: bool) -> bool {
        // a purse of 100 copper
        if copper > 100 {
            return false;
        }
        self.act(HostAction::TakeMoneyFromPP {
            client,
            copper,
            update_client,
        });
        true
    }
    fn client_can_have_skill(&self, _client: u32, skill: u32) -> bool {
        // the class can learn every skill but 5
        skill != 5
    }
    fn client_spells(&self, _client: u32) -> crate::ClientSpells {
        let mut book = vec![0; 720];
        book[0] = 200;
        book[1] = 201;
        book[3] = 202;
        let mut mem = vec![0xFFFF_FFFF; 12];
        mem[0] = 200;
        mem[2] = 202;
        crate::ClientSpells {
            book,
            mem,
            disciplines: vec![5000, 0],
        }
    }
    fn client_mod_faction_level(&self, _client: u32, faction: i32) -> i32 {
        faction.wrapping_mul(2)
    }
    fn client_faction_level(&self, client: u32, args: crate::FactionArgs) -> i32 {
        self.rec(format!("faction {client} {args:?}"));
        3
    }
    fn sql_open(
        &self,
        conn: crate::SqlConn,
        own: bool,
    ) -> Result<std::rc::Rc<dyn crate::SqlSession>, String> {
        if matches!(&conn, crate::SqlConn::Custom { host, .. } if host == "down") {
            return Err("Failed to connect to db [down:1]".into());
        }
        let log = self.data_log.clone();
        log.borrow_mut().push(format!("open {conn:?} own={own}"));
        Ok(std::rc::Rc::new(FakeSql(log)))
    }
    fn data_call(&self, c: crate::DataCall) -> Option<String> {
        self.data_log.borrow_mut().push(format!("{c:?}"));
        match c {
            crate::DataCall::Saylink {
                phrase,
                silent,
                link_name,
            } => Some(format!("<{phrase}|{silent}|{link_name}>")),
            crate::DataCall::ItemOnCorpse { item_id, .. } => {
                Some(if item_id == 300 { "1" } else { "0" }.into())
            }
            crate::DataCall::BucketGet { key, .. } if key.contains("_fresh_") => {
                Some(String::new())
            }
            crate::DataCall::BucketGet { key, .. } => Some(format!("got {key}")),
            crate::DataCall::BucketExpires { key, .. } => Some(format!("exp {key}")),
            crate::DataCall::BucketRemaining { key, .. } => Some(format!("rem {key}")),
            crate::DataCall::BucketDelete { .. } => Some("1".into()),
            crate::DataCall::ItemName { item_id } => Some(format!("item{item_id}")),
            crate::DataCall::KeyRingList { .. } => Some("7,11".into()),
            crate::DataCall::GuildPublicNote { char_id } => Some(format!("note{char_id}")),
            crate::DataCall::DzLockouts { char_id } => Some(format!(
                "Exp	Boss	300	u{char_id}
Exp	Add	60	
Two	X	5	"
            )),
            crate::DataCall::KeyRingClear { .. } | crate::DataCall::KeyRingRemove { .. } => {
                Some("1".into())
            }
            crate::DataCall::IpExemption { ip } => (ip == "10.1.2.3").then(|| "4".into()),
            crate::DataCall::NameLookup { what, id, name } if what.starts_with("recipe_") => {
                Some(match what {
                    "recipe_name" => format!("R{id}"),
                    "recipe_made" => "4".into(),
                    "recipe_learned" => "1".into(),
                    "recipe_enable" | "recipe_disable" => "0".into(),
                    w if w.starts_with("recipe_items_") => "11,12".into(),
                    _ => format!("{}", name.parse::<i64>().unwrap_or(0) + 100),
                })
            }
            crate::DataCall::NameLookup { what, id, name } => match what {
                "guild_id" | "group_id" | "raid_id" => Some(id.wrapping_add(1).to_string()),
                "char_id" => Some(name.len().to_string()),
                _ => Some(format!("{what}-{id}")),
            },
            // character 9 has 3 corpses, 2 of them buried; character 4 has one (id 55) to bury
            crate::DataCall::CorpseCount { char_id: 9, buried } => {
                Some(if buried { "2" } else { "3" }.into())
            }
            crate::DataCall::BuryFirstCorpse { char_id } => {
                Some(if char_id == 4 { "55" } else { "0" }.into())
            }
            // the parcel of a character that exists: slot 4 in Bob's mailbox
            crate::DataCall::ParcelInsert { name, .. } => (name == "Bob").then(|| "4	Bob".into()),
            crate::DataCall::LearnRecipe { recipe_id, .. } => {
                (recipe_id == 5).then(|| "Tea".into())
            }
            crate::DataCall::SpawnConditionGet { condition, .. } => {
                Some(format!("{}", condition + 1))
            }
            crate::DataCall::GlobalGet { name, .. } if name == "known" => Some("7".into()),
            // the table, as the zone's SQL does it (no expiry here)
            crate::DataCall::GlobalSet {
                name,
                value,
                npc_id,
                char_id,
                zone_id,
                ..
            } => {
                let mut g = self.qglobals.borrow_mut();
                g.retain(|r| (&r.0, r.2, r.3, r.4) != (&name, npc_id, char_id, zone_id));
                g.push((name, value, npc_id, char_id, zone_id));
                None
            }
            crate::DataCall::GlobalDelete {
                name,
                npc_id,
                char_id,
                zone_id,
            } => {
                self.qglobals.borrow_mut().retain(|r| {
                    !(r.0 == name
                        && (r.2 == 0 || r.2 == npc_id)
                        && (r.3 == 0 || r.3 == char_id)
                        && (r.4 == 0 || r.4 == zone_id))
                });
                None
            }
            crate::DataCall::GlobalsAll {
                npc_id,
                char_id,
                zone_id,
            } => {
                let g = self.qglobals.borrow();
                let mut rows: Vec<_> = g
                    .iter()
                    .filter(|r| {
                        (r.2 == 0 || r.2 == npc_id)
                            && (r.3 == 0 || r.3 == char_id)
                            && (r.4 == 0 || r.4 == zone_id)
                    })
                    .collect();
                rows.sort_by_key(|r| {
                    if r.2 != 0 {
                        0
                    } else if r.3 != 0 {
                        1
                    } else {
                        2
                    }
                });
                Some(
                    rows.iter()
                        .flat_map(|r| [r.0.as_str(), r.1.as_str()])
                        .collect::<Vec<_>>()
                        .join("\0"),
                )
            }
            _ => None,
        }
    }
    fn spell_field(&self, id: u32, name: &str, index: usize) -> Option<crate::ItemVal> {
        use crate::ItemVal::*;
        match name {
            "CastTime" => Some(Int(3000)),
            // 9002: a discipline that only warriors (class index 0) learn
            "Mana" if id == 9002 => Some(Int(0)),
            "EndurCost" if id == 9002 => Some(Int(10)),
            "Classes" if id == 9002 => Some(Int(if index == 0 { 10 } else { 255 })),
            "Base" => Some(Int(-(index as i64) * 10 - i64::from(id))),
            "Name" => Some(Str("Smite".into())),
            "is_stun_spell" if id == 100 => Some(Bool(true)),
            "get_spell_level" if id == 100 => Some(Int(index as i64 + 40)),
            "is_spell_usable_in_this_zone_type" => Some(Bool(index == usize::MAX)),
            _ => None,
        }
    }
    fn stat_bonuses(&self, id: u32, kind: u8) -> Option<std::rc::Rc<eq_formulas::StatBonuses>> {
        // kind 0 = item bonuses, 1 = spell bonuses, 2 = AA bonuses; only the player has any
        (id == CLIENT).then(|| {
            let mut b = eq_formulas::StatBonuses {
                ac: 10 + i32::from(kind),
                ..Default::default()
            };
            b.critical_hit_chance[3] = 7;
            b.skill_damage_amount[eq_formulas::mob::ALL_SKILLS] = 99;
            b.fearless = kind == 1;
            b.aggro_range = 12.5;
            b.more.extra_attack_chance = [4, 5];
            b.more.heal_amt = 31;
            b.more.spell_dmg = 41;
            std::rc::Rc::new(b)
        })
    }
    fn spell_is_beneficial(&self, spell_id: u32) -> bool {
        spell_id == 100
    }
    fn zone_row_field(
        &self,
        zone_id: u32,
        version: i32,
        slot: u8,
        name: &str,
    ) -> Option<crate::ItemVal> {
        use crate::ItemVal::*;
        match name {
            "fog_red" => Some(Int(i64::from(zone_id) * 100
                + i64::from(slot) * 10
                + i64::from(version))),
            "minimum_level" => Some(Int(i64::from(zone_id) * 10 + i64::from(version))),
            "note" => Some(Str(format!("z{zone_id}"))),
            _ => None,
        }
    }
    fn mob_get(&self, id: u32, key: &'static str, args: [f64; 2]) -> Option<f64> {
        // the group and raid reads: the mob id 0 and the group id first
        if id == 0 {
            return match (key, args[0] as u32) {
                ("Group:GetLeader", 5) => Some(f64::from(CLIENT)),
                ("Group:GetMemberRole", 5) => Some(args[1] + 100.0),
                ("Raid:GetLeader", 9) => Some(f64::from(CLIENT)),
                _ => None,
            };
        }
        // an NPC may attack any other mob
        if key == "IsAttackAllowed" {
            return Some(1.0);
        }
        // the bot's list has an entry for spell 200 only (Lua_Bot::HasBotSpellEntry)
        if key == "HasBotSpellEntry" {
            return Some(f64::from(u8::from(args[0] as u32 == 200)));
        }
        // the NPC has Summon (1) and Enrage (2) only
        if id == NPC && key == "GetSpecialAbility" {
            return Some(f64::from(u8::from(matches!(args[0] as u32, 1 | 2))));
        }
        // Mob::GetSkill reads the skill table of the mob
        if key == "GetSkill" {
            return self
                .mobs
                .borrow()
                .get(&id)
                .and_then(|i| i.skills.get(args[0] as usize))
                .map(|v| f64::from(*v));
        }
        if id == CLIENT && key == "GetWID" {
            return Some(42.0);
        }
        if id == CLIENT && key == "GetIP" {
            // 10.1.2.3 as in_addr.s_addr
            return Some(f64::from(u32::from_le_bytes([10, 1, 2, 3])));
        }
        // the profile reads of the raw Inventory mutators: slot 23 exists, 23 and 24 swap
        if id == CLIENT {
            match key {
                "Inv:PutSlot" => return Some(if args[0] == 23.0 { 23.0 } else { -1.0 }),
                "Inv:SwapItem" => {
                    return Some(f64::from(u8::from(args[0] == 23.0 && args[1] == 24.0)));
                }
                _ => {}
            }
        }
        (id == NPC).then_some(())?;
        match key {
            "GetNPCFactionID" => Some(55.0),
            "GetPetType" => Some(5.0),
            "Buff:Max" => Some(3.0),
            "Buff:GetSpellID" => Some(100.0 + args[0]),
            "GetBuffSlotFromType" => Some(-1.0),
            "IsMultiQuestEnabled" => Some(0.0),
            // echoes the first argument back so a test can see what the script passed
            "GetAC" => Some(args[0] + 0.5),
            _ => None,
        }
    }
    fn mob_query(&self, id: u32, q: crate::MobQuery) -> i64 {
        use crate::MobQuery as Q;
        match q {
            Q::CombatRange(o) => i64::from(id == NPC && o == CLIENT),
            Q::FindType {
                kind,
                offensive,
                threshold,
            } => i64::from(kind == 7 && (!offensive || threshold == 50)),
            Q::HateDamageTop => i64::from(CLIENT),
            // the mock's list is in the order of hate
            Q::HateTop(filter) => {
                use crate::HateFilter as F;
                let mobs = self.mobs.borrow();
                let takes = |t: &MobInfo| match filter {
                    F::All => true,
                    F::Bots => t.bot_id != 0,
                    F::Clients => t.kind == Some(EntKind::Client),
                    F::Npcs => t.kind == Some(EntKind::Npc) && t.bot_id == 0,
                };
                mobs.get(&id)
                    .and_then(|m| m.hate_list.iter().find(|t| mobs.get(*t).is_some_and(takes)))
                    .map_or(0, |&t| i64::from(t))
            }
            // the reads of the live zone state: a doubled spell value, half resisted, immune
            Q::ActSpellDamage { value, target, .. } => value * 2 + i64::from(target),
            Q::ResistSpell { .. } => i64::from(50.0f32.to_bits()),
            Q::IsImmuneToSpell { caster, .. } => i64::from(caster == CLIENT),
            Q::UseDiscipline { spell, .. } => i64::from(spell == 900),
            _ => 7,
        }
    }
    fn item_field(&self, item_id: u32, name: &str) -> Option<crate::ItemVal> {
        use crate::ItemVal::*;
        match name {
            "ID" => Some(Int(i64::from(item_id))),
            // 9001: a discipline tome (IsDisciplineTome) of spell 9002
            "Name" if item_id == 9001 => Some(Str("Tome of Fists".into())),
            "ItemType" if item_id == 9001 => Some(Int(20)),
            "Scroll_Effect" if item_id == 9001 => Some(Int(9002)),
            "Name" => Some(Str(format!("Item{item_id}"))),
            "AC" => Some(Int(40)),
            "IsEquipableSlot:13" => Some(Bool(true)),
            "Magic" => Some(Bool(true)),
            "Weight" => Some(Float(1.5)),
            // 500 / 502: a socket of type 7 first (visible), 503 a type 3; 501 is a type 7 augment
            "ItemClass" => Some(Int(0)),
            "AugType" => Some(Int(if item_id == 501 { 1 << 6 } else { 0 })),
            "AugSlotType:0" => Some(Int(match item_id {
                500 | 502 => 7,
                503 => 3,
                _ => 0,
            })),
            "AugSlotVisible:0" => Some(Int(1)),
            n if n.starts_with("AugSlot") => Some(Int(0)),
            _ => None,
        }
    }
    fn zone_var(&self, name: &str) -> Option<String> {
        self.zvars.borrow().get(name).cloned()
    }
    fn set_zone_var(&self, name: &str, value: &str) {
        self.zvars
            .borrow_mut()
            .insert(name.to_string(), value.to_string());
    }
    fn delete_zone_var(&self, name: &str) -> bool {
        self.zvars.borrow_mut().remove(name).is_some()
    }
    fn clear_zone_vars(&self) -> bool {
        let had = !self.zvars.borrow().is_empty();
        self.zvars.borrow_mut().clear();
        had
    }
    fn zone_var_names(&self) -> Vec<String> {
        self.zvars.borrow().keys().cloned().collect()
    }
    fn entity_var(&self, id: u32, name: &str) -> Option<String> {
        self.evars.borrow().get(&(id, name.to_string())).cloned()
    }
    fn set_entity_var(&self, id: u32, name: &str, value: &str) {
        self.evars
            .borrow_mut()
            .insert((id, name.to_string()), value.to_string());
    }
    fn delete_entity_var(&self, id: u32, name: &str) -> bool {
        self.evars
            .borrow_mut()
            .remove(&(id, name.to_string()))
            .is_some()
    }
    fn entity_var_names(&self, id: u32) -> Vec<String> {
        let mut v: Vec<String> = self
            .evars
            .borrow()
            .keys()
            .filter(|k| k.0 == id)
            .map(|k| k.1.clone())
            .collect();
        v.sort();
        v
    }
    fn clear_entity_vars(&self, id: u32) -> bool {
        let mut e = self.evars.borrow_mut();
        let n = e.len();
        e.retain(|k, _| k.0 != id);
        e.len() != n
    }
    fn mob_get_str(&self, id: u32, key: &'static str, args: [f64; 2]) -> Option<String> {
        match (id, key, args[0] as u32) {
            (0, "TaskName", 8) => Some("Eight".into()),
            (0, "Group:GetLeaderName", 5) => Some("Leader".into()),
            (0, "Group:MemberNames", 5) => Some("Leader\nPc".into()),
            (0, "Group:MemberRoles", 5) => Some("Leader\t8\nPc\t2".into()),
            (0, "Raid:GetLeaderName", 9) => Some("Tester".into()),
            (0, "Raid:GetGroupLeaderNames", 9) => Some("Guard_Bob00".into()),
            _ => None,
        }
    }
    fn instance_call(&self, c: crate::InstanceCall) -> u32 {
        use crate::InstanceCall::*;
        self.instance_log.borrow_mut().push(format!("{c:?}"));
        match c {
            Create { .. } => 41,
            // character 0 has no instance (eq.flag_instance_by_group_leader)
            IdOf { character: 0, .. } => 0,
            IdOf { .. } => 41,
            CheckByChar { .. } => 1,
            _ => 0,
        }
    }
}

fn engine(dir: &Dir) -> (QuestEngine, Rc<Fake>) {
    let host = Rc::new(Fake::default());
    let e = QuestEngine::new(
        host.clone(),
        QuestPaths {
            quest_dirs: vec![dir.0.clone()],
            lua_module_dirs: vec![],
        },
    );
    (e, host)
}

const NPC: u32 = 7; // type 100 "Guard`Bob" -> file name "Guard-Bob"
const CLIENT: u32 = 3;

// ---- the broader API (api.rs) ----------------------------------------------------------------------

fn setup(script: &str) -> (QuestEngine, Rc<Fake>, Dir) {
    let d = Dir::new();
    d.put("testzone/Guard-Bob.lua", script);
    let (q, host) = engine(&d);
    host.add_mob(7, EntKind::Npc, "Guard_Bob00", [10.0, 20.0, 30.0, 128.0]);
    host.add_mob(8, EntKind::Npc, "Bystander", [11.0, 21.0, 31.0, 0.0]);
    host.add_mob(3, EntKind::Client, "Tester", [12.0, 22.0, 32.0, 64.0]);
    host.mobs.borrow_mut().get_mut(&3).unwrap().items = vec![1001, 1002];
    (q, host, d)
}

fn item(id: u32, charges: i32) -> ItemInfo {
    ItemInfo {
        id,
        charges,
        name: format!("Thing {id}"),
        stackable: false,
        ..Default::default()
    }
}

/// `quest-examples/SpawnManipulation.lua`: upstream's `utils/scripts/Examples/SpawnManipulation.pl` in
/// Lua. Each of the three words does what the Perl does for it, in the Perl's order of tests ("despawn"
/// before "spawn"); another text does nothing.
#[test]
fn the_spawn_manipulation_example_runs() {
    let (q, host, _d) = setup(include_str!("../quest-examples/SpawnManipulation.lua"));
    use HostAction as A;
    let say = |text: &str| {
        host.actions.borrow_mut().clear();
        host.calls.borrow_mut().clear();
        q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), text, 0, &[]);
        assert!(q.errors().is_empty(), "{:?}", q.errors());
        (host.actions(), host.calls())
    };
    let yes = vec!["say 7 Yes sir! None".to_string()];
    assert_eq!(
        say("Please DESPAWN it"),
        (
            vec![A::Spawn2Enabled {
                spawn2_id: 10842,
                enabled: false
            }],
            yes.clone()
        )
    );
    assert_eq!(
        say("enable"),
        (
            vec![A::Spawn2Enabled {
                spawn2_id: 10842,
                enabled: true
            }],
            yes.clone()
        )
    );
    assert_eq!(
        say("spawn one now"),
        (vec![A::SpawnFromSpawn2 { spawn2_id: 10842 }], yes)
    );
    assert_eq!(say("Hail"), (vec![], vec![]));
}
mod bots;
mod client;
mod database;
mod engine;
mod events;
mod fuzz;
mod groups;
mod handin;
mod items;
mod misc;
mod mobs;
mod real_scripts;
mod spells;
mod tasks;
mod timers;
mod zone;

/// A script's definition in an object's own class table answers instead of the bound method, as in
/// luabind: `Client:HasItem` of the quest library's client_ext.lua looks at augment sockets, bank
/// bags and the hand-in. Before, the bound methods hid these definitions.
#[test]
fn a_scripts_class_method_replaces_the_bound_one() {
    let ext = include_str!("../../eq-bot/tests/diff_death/quests/lua_modules/client_ext.lua");
    let (q, host, _d) = setup(&format!(
        r#"{ext}
function Mob:GetName() return "mob" end
function NPC:GetID() return 99 end
function event_say(e)
  local c = e.other
  local trade = {{ item1 = {{ valid = true, GetID = function() return 4000 end }} }}
  -- the other names we bind that only `client_ext.lua` has upstream: its versions run
  c:Faction(1, 2)
  c:GiveCash(1, 0, 0, 0)
  c:Ding()
  assert(c:CountHateList() == 0)
  e.self:Say(table.concat({{ tostring(c:HasItem(1001)), tostring(c:HasItem(2000)), tostring(c:HasItem(3000)),
    tostring(c:HasItem(4000)), tostring(c:HasItem(4000, trade)), tostring(c:Class()),
    c:GetName(), tostring(c:GetID()), tostring(e.self:GetID()) }}, " "))
end"#
    ));
    {
        let mut mobs = host.mobs.borrow_mut();
        let c = mobs.get_mut(&CLIENT).unwrap();
        c.class = 12;
        // an augment (2000) in a worn item, an item (3000) in the second bank bag: 200 slot ids to a bag
        c.slot_items = vec![(13, 1001, [0, 0, 2000, 0, 0, 0]), (6410, 3000, [0; 6])];
    }
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    assert_eq!(
        host.calls().last().unwrap(),
        // `Mob:GetName` is not the client's: derived classes hold their own copy of a base's methods
        "say 7 true true true false true Wizard mob3 3 99 None"
    );
}
