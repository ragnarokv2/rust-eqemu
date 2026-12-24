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
                    members: vec!["Tester".into(), "Other".into()],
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

#[test]
fn say_matches_with_findi_from_script_init() {
    let d = Dir::new();
    // like the real quests tree, findi lives in global/script_init.lua, run before any quest
    d.put(
        "global/script_init.lua",
        "function string.findi(s, pat) return string.find(string.lower(s), string.lower(pat), 1, true) end",
    );
    d.put(
        "testzone/Guard-Bob.lua",
        r#"function event_say(e)
  if e.message:findi("hail") then
    e.self:Say("Greetings, " .. e.other:GetName() .. "! lang=" .. e.language)
    return 5
  end
end"#,
    );
    let (q, host) = engine(&d);
    let r = q.event_npc(
        Event::Say,
        NPC,
        Some(EntRef::client(CLIENT)),
        "Hail, Guard",
        2,
        &[],
    );
    assert_eq!(r, 5);
    assert_eq!(host.calls(), vec!["say 7 Greetings, mob3! lang=2 None"]);
    host.calls.borrow_mut().clear();
    assert_eq!(
        q.event_npc(
            Event::Say,
            NPC,
            Some(EntRef::client(CLIENT)),
            "nothing",
            0,
            &[]
        ),
        0
    );
    assert!(host.calls().is_empty());
    assert!(q.errors().is_empty());
}

#[test]
fn discovery_order_matches_get_qi_by_npc_quest() {
    let d = Dir::new();
    let script = |tag: &str| format!("function event_spawn(e) e.self:Emote('{tag}') end");
    // lowest-precedence first; each step must be beaten by the next file we add
    d.put("global/default.lua", &script("global default"));
    let (q, h) = engine(&d);
    q.event_npc(Event::Spawn, NPC, None, "", 0, &[]);
    assert_eq!(h.calls(), vec!["emote 7 global default"]);

    for (file, tag) in [
        ("testzone/default.lua", "zone default"),
        ("global/Guard-Bob_100.lua", "global id_name"),
        ("global/Guard-Bob.lua", "global name"),
        ("global/100.lua", "global id"),
        ("testzone/Guard-Bob_100.lua", "zone id_name"),
        ("testzone/Guard-Bob.lua", "zone name"),
        ("testzone/100.lua", "zone id"),
        ("testzone/v0/Guard-Bob_100.lua", "v0 id_name"),
        ("testzone/v0/Guard-Bob.lua", "v0 name"),
        ("testzone/v0/100.lua", "v0 id"),
    ] {
        d.put(file, &script(tag));
        let (q, h) = engine(&d);
        q.event_npc(Event::Spawn, NPC, None, "", 0, &[]);
        assert_eq!(
            h.calls().first().map(String::as_str),
            Some(format!("emote 7 {tag}").as_str()),
            "after adding {file}"
        );
    }
}

#[test]
fn global_npc_runs_after_local_and_first_nonzero_return_wins() {
    let d = Dir::new();
    d.put(
        "testzone/Bystander.lua",
        "function event_say(e) e.self:Say('local') return 0 end",
    );
    d.put(
        "global/global_npc.lua",
        "function event_say(e) e.self:Say('global') return 9 end",
    );
    let (q, h) = engine(&d);
    assert_eq!(
        q.event_npc(Event::Say, 8, Some(EntRef::client(1)), "x", 0, &[]),
        9
    );
    assert_eq!(h.calls(), vec!["say 8 local None", "say 8 global None"]);
    // an NPC with no file of its own still gets the global script
    h.calls.borrow_mut().clear();
    assert_eq!(
        q.event_npc(Event::Say, NPC, Some(EntRef::client(1)), "x", 0, &[]),
        9
    );
    assert_eq!(h.calls(), vec!["say 7 global None"]);
}

#[test]
fn spawn_and_death_event_tables() {
    let d = Dir::new();
    d.put(
        "testzone/Guard-Bob.lua",
        r#"function event_spawn(e) e.self:Shout("spawned " .. e.self:GetNPCTypeID() .. " id " .. e.self:GetID() .. " hp " .. e.self:GetHP()) end
function event_death_complete(e) e.self:Emote("dc " .. e.killer_id) end
function event_death(e)
  local s = e.spell
  e.self:Emote(table.concat({e.other:GetName(), e.killer_id, e.damage, tostring(s.valid), s:ID(), e.skill_id,
    e.killed_entity_id, e.combat_start_time, e.combat_end_time, e.damage_received, e.healing_received,
    e.corpse:GetID(), e.killed:GetID()}, ","))
  return 1
end"#,
    );
    let (q, h) = engine(&d);
    q.event_npc(Event::Spawn, NPC, None, "", 0, &[]);
    assert_eq!(h.calls(), vec!["shout 7 spawned 100 id 7 hp 70"]);
    h.calls.borrow_mut().clear();

    // data: killer damage spell skill killed_entity start end dmg_recv heal_recv
    let r = q.event_npc(
        Event::Death,
        NPC,
        Some(EntRef::client(CLIENT)),
        "3 120 2000 7 7 11 22 500 40",
        0,
        &[EntRef::corpse(99), EntRef::npc(7)],
    );
    assert_eq!(r, 1);
    assert_eq!(
        h.calls(),
        vec!["emote 7 mob3,3,120,true,2000,7,7,11,22,500,40,99,7"]
    );
    h.calls.borrow_mut().clear();

    // no corpse/killed pointers, invalid spell, no killer: fields absent / null like upstream
    d.put(
        "testzone/Guard-Bob.lua",
        "function event_death(e) e.self:Emote(tostring(e.corpse) .. tostring(e.killed) .. e.other:GetName() .. e.spell:ID() .. tostring(e.spell.null)) end",
    );
    q.reload_quests(false);
    q.event_npc(Event::Death, NPC, None, "0 0 5", 0, &[]);
    assert_eq!(h.calls(), vec!["emote 7 nilnil0true"]);
}

#[test]
fn timers_fire_repeat_and_stop() {
    let d = Dir::new();
    d.put(
        "testzone/Guard-Bob.lua",
        r#"local n = 0
function event_spawn(e) eq.set_timer("tick", 1000) eq.set_timer("once", 2500) end
function event_timer(e)
  if e.timer == "once" then eq.stop_timer("once") end
  if e.timer == "tick" then n = n + 1 if n == 3 then eq.stop_timer("tick") end end
  e.self:Emote(e.timer .. n)
end"#,
    );
    let (q, h) = engine(&d);
    q.event_npc(Event::Spawn, NPC, None, "", 0, &[]);
    assert_eq!(q.mob_timers(NPC), vec!["tick", "once"]);
    for t in [500, 1000, 2500, 3000, 4000, 9000] {
        h.now.set(t);
        q.process_timers();
    }
    assert_eq!(
        h.calls(),
        vec![
            "emote 7 tick1",
            "emote 7 tick2",
            "emote 7 once2",
            "emote 7 tick3"
        ]
    );
    assert!(q.mob_timers(NPC).is_empty());
    // setting the same name again restarts it instead of adding a second one
    q.event_npc(Event::Spawn, NPC, None, "", 0, &[]);
    q.event_npc(Event::Spawn, NPC, None, "", 0, &[]);
    assert_eq!(q.mob_timers(NPC), vec!["tick", "once"]);
    q.stop_mob_timers(NPC);
    assert!(q.mob_timers(NPC).is_empty());
}

/// `eq.set_timer` of a timer that exists starts a new run of `ms` and leaves the period after it alone
/// (`Timer::Start(ms, false)`, questmgr.cpp:593): found by the quest differential (DIFF_QUEST.md), where the C++ timer
/// set to 60 s and then to 700 ms fired once at 700 ms and then every 60 s.
#[test]
fn setting_a_running_timer_again_keeps_the_period_it_had() {
    let d = Dir::new();
    d.put(
        "testzone/Guard-Bob.lua",
        r#"function event_spawn(e) eq.set_timer("t", 60000) eq.set_timer("t", 700) e.self:Emote("d" .. eq.get_timer_duration("t")) end
function event_timer(e) e.self:Emote("fire " .. eq.get_remaining_time("t") .. " " .. eq.get_timer_duration("t")) end"#,
    );
    let (q, h) = engine(&d);
    q.event_npc(Event::Spawn, NPC, None, "", 0, &[]);
    for t in [500, 700, 1500, 2300, 59_000, 60_800] {
        h.now.set(t);
        q.process_timers();
    }
    assert_eq!(
        h.calls(),
        vec![
            "emote 7 d700",
            "emote 7 fire 60000 60000",
            "emote 7 fire 60000 60000"
        ]
    );
}

#[test]
fn zero_ms_timer_does_not_spin() {
    let d = Dir::new();
    d.put("testzone/Guard-Bob.lua", "function event_spawn(e) eq.set_timer('z', 0) end function event_timer(e) e.self:Emote('z') end");
    let (q, h) = engine(&d);
    q.event_npc(Event::Spawn, NPC, None, "", 0, &[]);
    q.process_timers();
    assert_eq!(h.calls().len(), 1);
}

#[test]
fn reload_forgets_scripts_and_state() {
    let d = Dir::new();
    d.put(
        "testzone/Guard-Bob.lua",
        "counter = (counter or 0) + 1 function event_spawn(e) e.self:Emote('v1 ' .. counter) end",
    );
    let (q, h) = engine(&d);
    q.event_npc(Event::Spawn, NPC, None, "", 0, &[]);
    d.put(
        "testzone/Guard-Bob.lua",
        "function event_spawn(e) e.self:Emote('v2 ' .. tostring(counter)) end",
    );
    // not reloaded yet: still the loaded script
    q.event_npc(Event::Spawn, NPC, None, "", 0, &[]);
    q.reload_quests(false);
    q.event_npc(Event::Spawn, NPC, None, "", 0, &[]);
    assert_eq!(
        h.calls(),
        vec!["emote 7 v1 1", "emote 7 v1 1", "emote 7 v2 nil"]
    );
    // an NPC that had no script gets one after a reload (failed-to-load is cached until then)
    assert_eq!(q.event_npc(Event::Say, 8, None, "", 0, &[]), 0);
    d.put(
        "testzone/Bystander.lua",
        "function event_say(e) return 4 end",
    );
    assert_eq!(q.event_npc(Event::Say, 8, None, "", 0, &[]), 0);
    q.reload_quests(true);
    assert_eq!(q.event_npc(Event::Say, 8, None, "", 0, &[]), 4);
}

#[test]
fn lua_errors_are_logged_not_fatal() {
    let d = Dir::new();
    d.put(
        "testzone/Guard-Bob.lua",
        "function event_say(e) error('boom') end function event_spawn(e) e.self:Nope() end",
    );
    d.put("testzone/Bystander.lua", "this is not lua");
    d.put(
        "global/global_npc.lua",
        "function event_say(e) return 3 end",
    );
    d.put("global/script_init.lua", "error('init failed')");
    let (q, h) = engine(&d);
    // script_init error is recorded at load, the engine still works
    assert_eq!(q.errors().len(), 1);
    // runtime error: event returns 0 from the local script, the global one still answers
    assert_eq!(
        q.event_npc(Event::Say, NPC, Some(EntRef::client(1)), "x", 0, &[]),
        3
    );
    assert_eq!(q.event_npc(Event::Spawn, NPC, None, "", 0, &[]), 0);
    // syntax error: script never becomes loaded, so it has no subs
    assert_eq!(q.event_npc(Event::Say, 8, None, "", 0, &[]), 3);
    assert!(!q.has_npc_sub(200, Event::Say));
    let errs = q.errors();
    assert_eq!(errs.len(), 4, "{errs:?}");
    assert!(errs[1].contains("boom"));
    assert!(errs[2].contains("Nope"));
    assert_eq!(h.log.borrow().len(), 4);
    // the running-quest stack is balanced after errors: timers outside an event have no owner
    q.0.set_timer("t", 5, None);
    assert!(q.0.st.borrow().timers.is_empty());
}

#[test]
fn error_list_is_capped_at_30() {
    let d = Dir::new();
    d.put(
        "testzone/Guard-Bob.lua",
        "function event_say(e) error('x' .. e.message) end",
    );
    let (q, _) = engine(&d);
    for i in 0..40 {
        q.event_npc(
            Event::Say,
            NPC,
            Some(EntRef::client(1)),
            &i.to_string(),
            0,
            &[],
        );
    }
    let errs = q.errors();
    assert_eq!(errs.len(), 30);
    assert!(errs[0].contains("x10") && errs[29].contains("x39"));
}

/// quest_interface.h:377: the list keeps `World:MaximumQuestErrors` errors. Before, always 30.
#[test]
fn error_list_is_capped_by_the_rule() {
    let d = Dir::new();
    d.put(
        "testzone/Guard-Bob.lua",
        "function event_say(e) error('x') end",
    );
    let (q, h) = engine(&d);
    h.rules
        .borrow_mut()
        .insert("World:MaximumQuestErrors".into(), "3".into());
    for _ in 0..5 {
        q.event_npc(Event::Say, NPC, Some(EntRef::client(1)), "", 0, &[]);
    }
    assert_eq!(q.errors().len(), 3);
}

#[test]
fn player_scripts_and_client_bindings() {
    let d = Dir::new();
    d.put(
        "testzone/player.lua",
        r#"function event_enter_zone(e)
  e.self:Message(15, "Welcome, level " .. e.self:GetLevel())
  e.self:AddEXP(250)
  e.self:SummonItem(1001)
  e.self:SummonItem(1002, 5, 7)
  e.self:SummonItem(1003, -1)
  eq.set_timer("pt", 100)
  return 2
end
function event_timer(e) e.self:Message(1, e.timer) end
function event_say(e) e.self:AddEXP(1) end"#,
    );
    d.put(
        "global/global_player.lua",
        "function event_enter_zone(e) e.self:Message(2, 'global') return 8 end",
    );
    let (q, h) = engine(&d);
    assert_eq!(q.event_player(Event::EnterZone, CLIENT, "", 0), 2);
    assert_eq!(
        h.calls(),
        vec![
            "message 3 15 Welcome, level 50",
            "exp 3 250",
            "summon 3 1001 -1 [0, 0, 0, 0, 0]",
            "summon 3 1002 5 [7, 0, 0, 0, 0]",
            "summon 3 1003 -1 [0, 0, 0, 0, 0]",
            "message 3 2 global",
        ]
    );
    h.calls.borrow_mut().clear();
    h.now.set(100);
    q.process_timers();
    assert_eq!(h.calls(), vec!["message 3 1 pt"]);
    // Client-only methods on an NPC are the luabind "nil value" error, logged
    d.put(
        "testzone/Guard-Bob.lua",
        "function event_spawn(e) e.self:AddEXP(5) end",
    );
    q.reload_quests(false);
    q.event_npc(Event::Spawn, NPC, None, "", 0, &[]);
    assert!(q.errors().iter().any(|e| e.contains("AddEXP")));
}

/// A client's death gives it a new entity id (the corpse keeps the old one). Its timers, the running one
/// and the paused one, go with it: they fire for the new id and none is left on the old one.
#[test]
fn a_clients_timers_follow_it_to_its_new_entity_id() {
    let d = Dir::new();
    d.put(
        "testzone/player.lua",
        r#"function event_enter_zone(e)
  eq.set_timer("run", 100)
  eq.set_timer("held", 100)
  eq.pause_timer("held")
end
function event_say(e) eq.resume_timer("held") end
function event_timer(e) e.self:Message(1, e.timer) end"#,
    );
    let (q, h) = engine(&d);
    q.event_player(Event::EnterZone, CLIENT, "", 0);
    assert_eq!(q.mob_timers(CLIENT), vec!["run"]);
    // an NPC timer on another id is not touched
    d.put(
        "testzone/Guard-Bob.lua",
        "function event_spawn(e) eq.set_timer('npc', 5000) end",
    );
    q.event_npc(Event::Spawn, NPC, None, "", 0, &[]);

    const NEW: u32 = 9;
    q.rekey_client(CLIENT, NEW);
    assert!(q.mob_timers(CLIENT).is_empty());
    assert_eq!(q.mob_timers(NEW), vec!["run"]);
    assert_eq!(q.mob_timers(NPC), vec!["npc"]);

    h.calls.borrow_mut().clear();
    h.now.set(100);
    q.process_timers();
    assert_eq!(h.calls(), vec!["message 9 1 run"]);

    // the paused one is the new id's too: resumed there, it runs again
    q.event_player(Event::Say, NEW, "go", 0);
    assert_eq!(q.mob_timers(NEW), vec!["run", "held"]);
}

#[test]
fn aa_events_carry_their_numbers_and_the_grants_are_queued() {
    let d = Dir::new();
    d.put(
        "testzone/player_v0.lua",
        r#"function event_aa_buy(e)
  e.self:Message(1, e.aa_cost .. "," .. e.aa_id .. "," .. e.aa_previous_id .. "," .. e.aa_next_id)
end
function event_aa_gain(e) e.self:Message(2, "gain " .. e.aa_gained) end
function event_aa_loss(e) e.self:Message(3, "loss " .. e.aa_lost) end
function event_aa_exp_gain(e) e.self:Message(4, "exp " .. e.aa_exp_gained) end
function event_enter_zone(e)
  e.self:GrantAlternateAdvancementAbility(1001, 3, true)
  e.self:GrantAllAAPoints(60)
end"#,
    );
    let (q, h) = engine(&d);
    q.event_player(Event::AaBuy, CLIENT, "2 5002 5001 -1", 0);
    q.event_player(Event::AaGain, CLIENT, "3", 0);
    q.event_player(Event::AaLoss, CLIENT, "1", 0);
    q.event_player(Event::AaExpGain, CLIENT, "70", 0);
    assert_eq!(
        h.calls(),
        vec![
            "message 3 1 2,5002,5001,-1",
            "message 3 2 gain 3",
            "message 3 3 loss 1",
            "message 3 4 exp 70"
        ]
    );
    q.event_player(Event::EnterZone, CLIENT, "", 0);
    assert_eq!(
        h.actions(),
        vec![
            HostAction::GrantAa {
                id: CLIENT,
                aa_id: 1001,
                points: 3,
                ignore_cost: true
            },
            HostAction::GrantAllAa {
                id: CLIENT,
                unlock_level: 60,
                skip_grant_only: false
            },
        ]
    );
}

#[test]
fn player_script_is_looked_up_again_until_it_exists() {
    let d = Dir::new();
    let (q, h) = engine(&d);
    assert_eq!(q.event_player(Event::EnterZone, CLIENT, "", 0), 0);
    d.put(
        "testzone/player_v0.lua",
        "function event_enter_zone(e) e.self:Message(1, 'late') end",
    );
    q.event_player(Event::EnterZone, CLIENT, "", 0);
    assert_eq!(h.calls(), vec!["message 3 1 late"]);
}

#[test]
fn encounters_load_register_and_unload() {
    let d = Dir::new();
    d.put(
        "testzone/Guard-Bob.lua",
        "function event_spawn(e) eq.load_encounter_with_data('boss', 'hello') end function event_say(e) eq.unload_encounter('boss') end",
    );
    d.put(
        "global/encounters/boss.lua",
        r#"function event_encounter_load(e)
  eq.register_npc_event(Event.say, 100, function(ev) ev.self:Emote("enc say " .. ev.message) return 6 end)
  eq.register_npc_event(Event.spawn, -1, function(ev) ev.self:Emote("enc spawn") end)
  eq.register_player_event(Event.enter_zone, function(ev) ev.self:Message(9, "enc zone") end)
  eq.set_timer("enc", 50)
  eq.stop_timer("never")
  e.self_data = e.name .. ":" .. e.data
  if e.data ~= "hello" then error("no data") end
end
function event_timer(e) eq.stop_timer("enc") end
function event_encounter_unload(e) eq.register_player_event(Event.say, function() end) end"#,
    );
    let (q, h) = engine(&d);
    q.event_npc(Event::Spawn, NPC, None, "", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    // registered handlers run after the local script: npc id -1 covers every NPC, including the one
    // whose own spawn script just loaded the encounter
    q.event_npc(Event::Spawn, 8, None, "", 0, &[]);
    assert_eq!(h.calls(), vec!["emote 7 enc spawn", "emote 8 enc spawn"]);
    h.calls.borrow_mut().clear();
    // say: the script's own event_say unloads the encounter, but registered handlers were already
    // snapshotted by the dispatch order (local first, then registered) -> registrations are gone
    assert_eq!(
        q.event_npc(Event::Say, NPC, Some(EntRef::client(1)), "hi", 0, &[]),
        0
    );
    assert!(h.calls().is_empty());
    // reload: encounters and their registrations are gone; load again and check the say handler
    q.reload_quests(false);
    d.put(
        "testzone/Guard-Bob.lua",
        "function event_spawn(e) eq.load_encounter_with_data('boss', 'hello') end",
    );
    q.event_npc(Event::Spawn, NPC, None, "", 0, &[]);
    h.calls.borrow_mut().clear();
    assert_eq!(
        q.event_npc(Event::Say, NPC, Some(EntRef::client(1)), "hi", 0, &[]),
        6
    );
    assert_eq!(h.calls(), vec!["emote 7 enc say hi"]);
    assert_eq!(q.event_player(Event::EnterZone, CLIENT, "", 0), 0);
    assert_eq!(h.calls().last().unwrap(), "message 3 9 enc zone");
    // the encounter's timer fires into the encounter and stops itself
    h.now.set(60);
    q.process_timers();
    assert!(q.0.st.borrow().timers.is_empty());
    q.unload_encounter("boss", None);
    assert_eq!(q.event_player(Event::EnterZone, CLIENT, "", 0), 0);
}

/// lua_general.cpp:208-291: a handler that is not a function registers nothing and the script goes on. Before,
/// "register_npc_event: no matching overload" stopped the encounter's load there.
#[test]
fn registering_a_nil_handler_does_nothing() {
    let d = Dir::new();
    d.put(
        "testzone/Guard-Bob.lua",
        "function event_spawn(e) eq.load_encounter('boss') end",
    );
    d.put(
        "global/encounters/boss.lua",
        r#"function event_encounter_load(e)
  eq.register_npc_event(Event.say, 100, nil)
  eq.register_npc_event('boss', Event.say, 100, nil)
  eq.register_item_event(Event.say, 100, nil)
  eq.register_spell_event(Event.say, 100, nil)
  eq.register_player_event(Event.enter_zone, nil)
  eq.register_player_event('boss', Event.enter_zone, 'not a function')
  eq.register_npc_event(Event.spawn, -1, function(ev) ev.self:Emote("still here") end)
end"#,
    );
    let (q, h) = engine(&d);
    q.event_npc(Event::Spawn, NPC, None, "", 0, &[]);
    q.event_npc(Event::Spawn, 8, None, "", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    assert!(h.calls().contains(&"emote 8 still here".to_string()));
    // a handler left out altogether is still no overload
    for call in [
        "eq.register_npc_event('boss', Event.say, 100)",
        "eq.register_player_event('boss', Event.say)",
    ] {
        d.put(
            "global/encounters/boss.lua",
            &format!("function event_encounter_load(e) {call} end"),
        );
        q.reload_quests(false);
        q.event_npc(Event::Spawn, NPC, None, "", 0, &[]);
        assert!(
            q.errors()
                .iter()
                .any(|e| e.contains("no matching overload")),
            "{call}: {:?}",
            q.errors()
        );
    }
}

/// lua_general.cpp's register_*_event take any object as the handler and skip one that is not a
/// function; the ids are `int` and the name is `std::string`, so nil there matches no overload.
/// Before, a nil handler raised and a nil id registered for id 0.
#[test]
fn register_event_skips_a_handler_that_is_not_a_function() {
    let (q, _host, _d) = setup(
        r#"function event_say(e)
  eq.register_npc_event(Event.say, 100, nil)
  eq.register_npc_event("x", Event.say, 100, nil)
  eq.register_item_event(Event.item_click, 5, 7)
  eq.register_spell_event("x", Event.spell_effect, 5, "no")
  eq.register_player_event(Event.enter_zone, nil)
  eq.register_player_event("x", Event.enter_zone, nil)
  for _, f in ipairs({
    function() eq.register_npc_event(nil, 100, print) end,
    function() eq.register_npc_event(Event.say, nil, print) end,
    function() eq.register_npc_event(nil, Event.say, 100, print) end,
    function() eq.register_player_event(nil, print) end,
    function() eq.unregister_npc_event(Event.say, nil) end,
    function() eq.unregister_player_event(nil) end,
  }) do
    assert(not pcall(f))
  end
end"#,
    );
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
}

/// The `luabind::constructor`s of the lua_*.cpp classes: `Spell(id)`, `Item(id)` and
/// `ItemInst(id[, charges])` make the object, the empty forms a null one. Before, only `Client()`,
/// `NPC()`, `Mob()`, `Entity()`, `Merc()`, `Corpse()`, `Packet` and `Database` could be called.
#[test]
fn class_constructors_match_upstream() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  assert(Spell(2000).valid and Spell(2000):ID() == 2000 and Spell(2000):Name() == "Smite")
  assert(Spell(1).null and Spell(-1).null and Spell().null)
  assert(Item(1001):valid() and Item(1001):Name() == "Item1001" and Item():null())
  local i = ItemInst(1001, 3)
  assert(i.valid and i:GetID() == 1001 and i:GetCharges() == 3 and i:GetName() == "Item1001")
  assert(ItemInst(1001):GetCharges() == 0 and ItemInst().null and ItemInst(0).null)
  assert(Bot().null and Group():GroupCount() == 0 and Raid():RaidCount() == 0)
  assert(Buff().null and Object().null and Door().null and Spawn().null)
  assert(StatBonuses().null and Expedition().null and Inventory().null)
  function Door:Hi() return "hi" end
  assert(Door():Hi() == "hi")
  e.self:Say("ok")
end"#,
    );
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    assert!(host.calls()[0].contains("ok"), "{:?}", host.calls());
}

#[test]
fn zone_controller_script_name() {
    let d = Dir::new();
    d.put(
        "testzone/zone_controller.lua",
        "function event_spawn(e) end",
    );
    let (q, _) = engine(&d);
    // npc type 10 has no npc_types row in the fake host; upstream still looks for zone_controller.lua
    assert!(q.0.find_npc_script(10).is_some());
    assert!(q.0.find_npc_script(11).is_none());
}

#[test]
fn event_ids_match_upstream_enum() {
    // event_codes.h QuestEventID, counted from EVENT_SAY = 0
    let want = [
        (0, "event_say"),
        (1, "event_trade"),
        (2, "event_death"),
        (3, "event_spawn"),
        (4, "event_attack"),
        (5, "event_combat"),
        (6, "event_aggro"),
        (7, "event_slay"),
        (8, "event_npc_slay"),
        (9, "event_waypoint_arrive"),
        (10, "event_waypoint_depart"),
        (11, "event_timer"),
        (12, "event_signal"),
        (13, "event_hp"),
        (14, "event_enter"),
        (15, "event_exit"),
        (16, "event_enter_zone"),
        (17, "event_click_door"),
        (18, "event_loot"),
        (19, "event_zone"),
        (20, "event_level_up"),
        (21, "event_killed_merit"),
        (22, "event_cast_on"),
        (23, "event_task_accepted"),
        (24, "event_task_stage_complete"),
        (25, "event_task_update"),
        (26, "event_task_complete"),
        (27, "event_task_fail"),
        (60, "event_duel_win"),
        (61, "event_duel_lose"),
        (32, "event_proximity_say"),
        (62, "event_encounter_load"),
        (63, "event_encounter_unload"),
        (78, "event_death_complete"),
        (87, "event_test_buff"),
        (103, "event_task_before_update"),
        (104, "event_aa_buy"),
        (105, "event_aa_gain"),
        (106, "event_aa_exp_gain"),
        (142, "event_aa_loss"),
        (30, "event_popup_response"),
        (31, "event_environmental_damage"),
        (102, "event_inspect"),
        (129, "event_ldon_points_gain"),
        (130, "event_ldon_points_loss"),
        (80, "event_tick"),
        (39, "event_spell_effect"),
        (40, "event_spell_effect"),
        (41, "event_spell_buff_tic"),
        (42, "event_spell_buff_tic"),
        (43, "event_spell_fade"),
    ];
    let ids: Vec<(i32, &str)> = Event::ALL.iter().map(|e| (e.id(), e.lua_name())).collect();
    // the first entries are the events dispatched first; the rest of upstream's table follows
    assert_eq!(ids[..want.len()], want[..]);
    assert_eq!(ids.len(), 150);
    let mut uniq: Vec<i32> = ids.iter().map(|x| x.0).collect();
    uniq.sort();
    uniq.dedup();
    assert_eq!(uniq.len(), 150);
    assert_eq!(Event::from_id(11), Some(Event::Timer));
    assert_eq!(Event::from_id(200), None);
}

#[test]
fn item_scripts_run_for_a_click_by_script_file_id_or_item_id() {
    let d = Dir::new();
    d.put(
        "global/items/4001.lua",
        "function event_item_click_cast(e) e.owner:Message(9, 'cast ' .. e.self:GetID() .. ' ' .. e.slot_id) return 1 end",
    );
    d.put(
        "global/items/script_30066.lua",
        "function event_item_click(e) e.owner:Message(9, 'script ' .. e.self:GetID()) end",
    );
    let (q, host) = engine(&d);
    host.add_mob(CLIENT, EntKind::Client, "Pc", [0.0; 4]);
    let it = |id| ItemInfo {
        id,
        ..Default::default()
    };
    assert!(q.item_has_sub(4001, "4001", Event::ItemClickCast));
    assert!(!q.item_has_sub(4001, "4001", Event::ItemClick));
    assert!(q.item_has_sub(1, "script_30066", Event::ItemClick));
    assert!(!q.item_has_sub(2, "2", Event::ItemClick));
    let c = Some(EntRef::client(CLIENT));
    assert_eq!(
        q.event_item(Event::ItemClickCast, c, &it(4001), "4001", "", 23, 0, None)
            .0,
        1
    );
    assert_eq!(
        q.event_item(Event::ItemClick, c, &it(1), "script_30066", "", 5, 0, None)
            .0,
        0
    );
    assert_eq!(
        host.calls(),
        vec![
            format!("message {CLIENT} 9 cast 4001 23"),
            format!("message {CLIENT} 9 script 1")
        ]
    );
}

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

#[test]
fn group_levels_heal_and_copy_hate_list_calls() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  local g = e.other:GetGroup()
  e.self:Say(g:GetHighestLevel() .. " " .. g:GetAverageLevel())
  e.self:Heal()
  e.self:CopyHateList(e.self)
  e.self:CopyHateList(e.other)
end"#,
    );
    {
        let mut m = host.mobs.borrow_mut();
        let c = m.get_mut(&3).unwrap();
        c.group_id = 5;
        c.group_members = vec![3, 8];
        c.level = 10;
        m.get_mut(&8).unwrap().level = 21;
        m.get_mut(&7).unwrap().max_hp = 500;
    }
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    assert_eq!(host.calls(), vec!["say 7 21 16 None"]);
    assert_eq!(
        host.actions(),
        vec![
            HostAction::SetHp { id: 7, hp: 500 },
            HostAction::MobOp {
                id: 7,
                op: MobOp::CopyHateList(7)
            },
        ]
    );
}

#[test]
fn buff_fade_by_effect_takes_the_effect_and_an_optional_slot_to_skip() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  e.other:BuffFadeByEffect(22)
  e.other:BuffFadeByEffect(22, 3)
  e.other:BuffFadeByEffect(22, -1)
end"#,
    );
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    let op = |skip| HostAction::MobOp {
        id: 3,
        op: MobOp::BuffFadeByEffect { effect: 22, skip },
    };
    assert_eq!(host.actions(), vec![op(None), op(Some(3)), op(None)]);
}

// the name and the object forms the C++ binds (lua_group.cpp:37-44, 142-149, lua_raid.cpp:92-119,
// lua_iteminst.cpp:76-84)
#[test]
fn group_raid_and_item_calls_take_the_name_and_the_object_forms() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  local g = e.other:GetGroup()
  local r = e.other:GetRaid()
  e.self:Say(table.concat({
    tostring(g:IsGroupMember("Pc")), tostring(g:IsGroupMember("pc")), tostring(g:IsGroupMember(e.other)),
    g:GetMemberRole("pc"), g:GetMemberRole("Leader"), g:GetMemberRole("Nobody"),
    tostring(r:IsLeader(e.other)), tostring(r:IsLeader(e.self)), tostring(r:IsLeader("Tester")),
    tostring(r:IsGroupLeader("Guard_Bob00")), tostring(r:IsGroupLeader(e.other)), tostring(r:IsGroupLeader(e.self)),
  }, " "))
end"#,
    );
    {
        let mut m = host.mobs.borrow_mut();
        let c = m.get_mut(&3).unwrap();
        c.group_id = 5;
        c.group_members = vec![3, 8];
        c.raid_id = 9;
        c.raid_members = vec![("Tester".into(), 3, 0), ("Other".into(), 7, 1)];
    }
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    assert!(
        host.calls()[0].ends_with("true false true 2 8 0 true false true true true false None"),
        "{:?}",
        host.calls()
    );
}

#[test]
fn raid_lookups_and_teleports() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  local r = e.other:GetRaid()
  e.self:Say(table.concat({tostring(r:IsRaidMember("Tester")), tostring(r:IsRaidMember("Nobody")),
    r:GetHighestLevel(), r:GetClientByIndex(0):GetID(), r:GetClientByIndex(5):GetID()}, " "))
  r:TeleportRaid(e.other, 202, 3, 1, 2, 3, 4)
  r:TeleportGroup(e.self, 202, 0, 5, 6, 7, 8, 1)
end"#,
    );
    {
        let mut m = host.mobs.borrow_mut();
        let c = m.get_mut(&3).unwrap();
        c.raid_id = 9;
        c.raid_members = vec![("Tester".into(), 3, 0), ("Guard_Bob00".into(), 7, 1)];
        c.level = 12;
    }
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    assert!(
        host.calls()[0].starts_with("say 7 true false"),
        "{:?}",
        host.calls()
    );
    assert!(host.calls()[0].ends_with(" 3 0 None"), "{:?}", host.calls());
}

/// Raid:TeleportRaid / Raid:TeleportGroup move the sender too (Raid::TeleportRaid has no sender check).
/// Before, the sender stayed behind.
#[test]
fn raid_teleports_move_the_sender_too() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  local r = e.other:GetRaid()
  r:TeleportRaid(e.other, 202, 3, 1, 2, 3, 4)
  r:TeleportGroup(e.other, 202, 0, 5, 6, 7, 8, 0)
end"#,
    );
    {
        let mut m = host.mobs.borrow_mut();
        let c = m.get_mut(&3).unwrap();
        c.raid_id = 9;
        c.raid_members = vec![("Tester".into(), 3, 0), ("Guard_Bob00".into(), 7, 1)];
    }
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    let moved: Vec<(u32, u32)> = host
        .actions()
        .iter()
        .filter_map(|a| match a {
            HostAction::MovePcInstance {
                client,
                instance_id,
                ..
            } => Some((*client, *instance_id)),
            _ => None,
        })
        .collect();
    assert_eq!(moved, vec![(CLIENT, 3), (CLIENT, 0)]);
}

#[test]
fn client_state_reads_and_guild_rank() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  local c = e.other
  e.self:Say(table.concat({tostring(c:IsDead()), tostring(c:IsLD()), tostring(c:IsInAGuild()),
    tostring(c:IsDueling()), tostring(c:IsEXPEnabled()), tostring(c:IsAutoAttackEnabled()),
    tostring(c:IsStanding()), tostring(c:IsCrouching()), c:GuildRank()}, " "))
end"#,
    );
    {
        let mut m = host.mobs.borrow_mut();
        let c = m.get_mut(&3).unwrap();
        c.state = crate::STATE_DEAD | crate::STATE_IN_GUILD | crate::STATE_EXP_ENABLED;
        c.guild_rank = 2;
    }
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    assert_eq!(
        host.calls(),
        vec!["say 7 true false true false true false true false 2 None"]
    );
}

#[test]
fn mob_state_reads_come_from_the_snapshot_bits() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  local m = e.self
  e.other:Message(1, table.concat({tostring(m:IsRooted()), tostring(m:IsStunned()),
    tostring(m:IsFeared()), tostring(m:IsMezzed()), tostring(m:IsSilenced()),
    tostring(m:IsAmnesiad()), tostring(m:DivineAura()), tostring(m:IsEnraged())}, " "))
  e.other:Message(2, table.concat({e.other:GetWeight(), tostring(e.other:Hungry()), tostring(e.other:Thirsty())}, " "))
end"#,
    );
    host.rules
        .borrow_mut()
        .insert("Character:EnableFoodRequirement".into(), "true".into());
    {
        let mut mobs = host.mobs.borrow_mut();
        let c = mobs.get_mut(&3).unwrap();
        (c.weight, c.hunger, c.thirst) = (123, 3000, 3001);
    }
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    host.mobs.borrow_mut().get_mut(&7).unwrap().state =
        crate::STATE_ROOTED | crate::STATE_MEZZED | crate::STATE_ENRAGED;
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    let calls = host.calls();
    assert!(
        calls[0].ends_with("false false false false false false false false"),
        "{calls:?}"
    );
    assert!(
        calls[1].ends_with("123 true false"),
        "weight, hungry at 3000, thirst above it: {calls:?}"
    );
    assert!(
        calls[2].ends_with("true false false true false false false true"),
        "{calls:?}"
    );
}

#[test]
fn mob_reads_come_from_the_snapshot() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  local o = e.other
  e.self:Say(string.format("%d %d %d %d %s %s %s", e.self:GetX(), e.self:GetY(), e.self:GetZ(),
    e.self:GetHeading(), e.self:GetCleanName(), tostring(o:IsClient()), tostring(e.self:IsNPC())))
  e.self:Say(tostring(e.self:GetHPRatio()) .. " " .. e.self:GetMaxHP() .. " " .. tostring(o:HasItem(1002)) ..
    " " .. tostring(o:HasItem(5)))
  e.self:Say(tostring(o:CastToNPC():GetID()) .. " " .. tostring(e.self:CastToClient():IsClient()))
  e.self:Say(string.format("%.1f", e.self:CalculateDistance(10, 20, 33)))
end"#,
    );
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    assert_eq!(
        host.calls(),
        vec![
            "say 7 10 20 30 128 Guard Bob true true None",
            "say 7 50 80 true false None",
            // a client is not an NPC and an NPC is not a client: null objects, ID() 0
            "say 7 0 false None",
            "say 7 3.0 None",
        ]
    );
    assert!(q.errors().is_empty(), "{:?}", q.errors());
}

#[test]
fn new_events_fill_their_arguments() {
    let (q, host, _d) = setup(
        r#"function event_combat(e) e.self:Say("combat " .. tostring(e.joined) .. " " .. e.other:GetName()) end
function event_aggro(e) e.self:Say("aggro " .. e.other:GetName()) end
function event_slay(e) e.self:Say("slay " .. e.other:GetName()) end
function event_signal(e) e.self:Say("signal " .. e.signal) end
function event_waypoint_arrive(e) e.self:Say("wp " .. e.wp) end
function event_hp(e) e.self:Say("hp " .. e.hp_event .. " " .. e.inc_hp_event) end
function event_cast_on(e) e.self:Say("cast " .. e.spell:ID() .. " " .. e.caster_id .. " " .. e.target_id) end"#,
    );
    let c = Some(EntRef::client(CLIENT));
    q.event_npc(Event::Combat, NPC, c, "1", 0, &[]);
    q.event_npc(Event::Combat, NPC, c, "0", 0, &[]);
    // ConvertLuaEvent: no Lua handler runs for EVENT_AGGRO (lua_parser.cpp:1599-1601)
    q.event_npc(Event::Aggro, NPC, c, "", 0, &[]);
    q.event_npc(Event::Slay, NPC, c, "", 0, &[]);
    q.event_npc(Event::Signal, NPC, None, "42", 0, &[]);
    q.event_npc(Event::WaypointArrive, NPC, None, "5", 0, &[]);
    q.event_npc(Event::Hp, NPC, None, "50", 0, &[]);
    q.event_npc(Event::Hp, NPC, None, "75", 1, &[]);
    q.event_npc(Event::CastOn, NPC, c, "2000 3 50 7", 0, &[]);
    assert_eq!(
        host.calls()
            .iter()
            .map(|c| c.trim_end_matches(" None").to_string())
            .collect::<Vec<_>>(),
        vec![
            "say 7 combat true mob3",
            "say 7 combat false mob3",
            "say 7 slay mob3",
            "say 7 signal 42",
            "say 7 wp 5",
            "say 7 hp 50 -1",
            "say 7 hp -1 75",
            "say 7 cast 2000 3 7",
        ]
    );
    assert!(q.errors().is_empty(), "{:?}", q.errors());
}

/// The reward's coin is added with `update_client` false, as `Client::QuestReward`: the reward window carries it.
/// Before, an OP_MoneyUpdate went out too.
#[test]
fn trade_table_has_items_and_coin() {
    let (q, host, _d) = setup(
        r#"function event_trade(e)
  local t = e.trade
  e.self:Say(t.item1:GetID() .. " " .. t.item1:GetCharges() .. " " .. tostring(t.item2.valid) .. " " ..
    tostring(t.item2.null) .. " " .. t.item2:GetID() .. " " .. tostring(t.item5 == nil) .. " " ..
    t.platinum .. "/" .. t.gold .. "/" .. t.silver .. "/" .. t.copper .. " " .. e.other:GetName())
  e.other:SummonItem(t.item1:GetID())
  e.other:QuestReward(e.self, 1, 2, 3, 4, 0, 99)
end"#,
    );
    let trade = TradeData {
        items: vec![Some(item(1001, 3)), None, None, None],
        platinum: 4,
        gold: 3,
        silver: 2,
        copper: 1,
    };
    q.event_npc_trade(NPC, EntRef::client(CLIENT), &trade);
    // the 4 trade slots in order (an empty one is a null ItemInst), then the filled ones again
    // (item5 here), as FinishTrade's item_list; the summoned 1001 and the coin given as reward
    // count as returned by the script, so nothing else goes back
    assert_eq!(
        host.calls(),
        vec![
            "say 7 1001 3 false true 0 false 4/3/2/1 mob3 None",
            "summon 3 1001 -1 [0, 0, 0, 0, 0]",
        ]
    );
    // the experience comes with the reward window (Client::QuestReward)
    assert_eq!(
        host.actions(),
        vec![
            HostAction::AddMoneyToPP {
                client: 3,
                copper: 1,
                silver: 2,
                gold: 3,
                platinum: 4,
                update_client: false
            },
            HostAction::QuestReward {
                client: 3,
                target: NPC,
                coin: [1, 2, 3, 4],
                items: [0; 8],
                exp: 99,
                faction: false,
                reward_faction: (0, 0),
            }
        ]
    );
    assert!(q.errors().is_empty(), "{:?}", q.errors());
}

/// Client:QuestReward(target, table): the items list (up to the first nil) and a {faction, amount} pair go to
/// the reward; the legacy faction flag of the positional form too. Before, the faction and the reward window
/// were left out.
#[test]
fn quest_reward_table_items_and_faction() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  e.other:QuestReward(e.self, {exp = 5, items = {11, 12}, faction = {77, 10}})
  e.other:QuestReward(e.self, 0, 0, 0, 0, 13, 0, true)
end"#,
    );
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    let rewards: Vec<HostAction> = host
        .actions()
        .into_iter()
        .filter(|a| matches!(a, HostAction::QuestReward { .. }))
        .collect();
    assert_eq!(
        rewards,
        vec![
            HostAction::QuestReward {
                client: CLIENT,
                target: NPC,
                coin: [0; 4],
                items: [11, 12, -1, -1, -1, -1, -1, -1],
                exp: 5,
                faction: false,
                reward_faction: (77, 10),
            },
            HostAction::QuestReward {
                client: CLIENT,
                target: NPC,
                coin: [0; 4],
                items: [13, 0, 0, 0, 0, 0, 0, 0],
                exp: 0,
                faction: true,
                reward_faction: (0, 0),
            }
        ]
    );
    // Client::QuestReward puts its items in with SummonItemIntoInventory (charges -1)
    let summoned: Vec<u32> = host
        .actions()
        .into_iter()
        .filter_map(|a| match a {
            HostAction::SummonItemIntoInventory {
                item_id, charges, ..
            } => {
                assert_eq!(charges, -1);
                Some(item_id)
            }
            _ => None,
        })
        .collect();
    assert_eq!(summoned, vec![11, 12, 13]);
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

/// The hand-in helpers of the quests' `lua_modules/items.lua` (check_turn_in / return_items),
/// written out so the test runs the same calls: every `itemN` of the trade, then CheckHandin with
/// item1..item4 (reading `.valid`), and ReturnHandinItems.
const ITEMS_LUA: &str = r#"
local function check_turn_in(trade, trade_check)
  local handin_data = {}
  for key, value in pairs(trade) do
    if string.find(key, "item") then
      local item_id = value:GetID()
      if item_id ~= nil and item_id ~= 0 then
        handin_data[item_id] = (handin_data[item_id] or 0) + 1
      end
    end
  end
  local item_data = {}
  for x = 1, 4 do
    local inst = trade["item" .. x]
    if inst.valid then item_data[x] = inst end
  end
  local required_data = {}
  for i = 1, 4 do
    local item_id = trade_check["item" .. i]
    if item_id ~= nil and item_id ~= 0 then
      required_data[item_id] = (required_data[item_id] or 0) + 1
    end
  end
  for _, c in ipairs({ "platinum", "gold", "silver", "copper" }) do
    if trade_check[c] ~= nil and trade_check[c] ~= 0 then required_data[c] = trade_check[c] end
    if trade[c] ~= nil and trade[c] ~= 0 then handin_data[c] = trade[c] end
  end
  return trade.self:CheckHandin(trade.other, handin_data, required_data, item_data)
end
local function return_items(npc, client) npc:ReturnHandinItems(client) end
"#;

fn trade_of(items: [Option<ItemInfo>; 4], platinum: u32) -> TradeData {
    TradeData {
        items: items.to_vec(),
        platinum,
        ..Default::default()
    }
}

#[test]
fn hand_in_takes_the_required_items_and_returns_the_rest() {
    let (q, host, _d) = setup(&format!(
        r#"{ITEMS_LUA}
function event_trade(e)
  if check_turn_in(e.trade, {{item1 = 1001}}) then
    e.self:Say("thanks")
    e.other:SummonItem(5000)
  end
  return_items(e.self, e.other)
end"#
    ));
    // 1001 in slot 2 (what the quest wants) and 1002 in slot 0 (not wanted)
    let trade = trade_of([Some(item(1002, 0)), None, Some(item(1001, 0)), None], 0);
    q.event_npc_trade(NPC, EntRef::client(CLIENT), &trade);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    assert_eq!(
        host.calls(),
        vec![
            "say 7 thanks None",
            "summon 3 5000 -1 [0, 0, 0, 0, 0]",
            "say 7 I have no need for this mob, you can have it back. None",
        ]
    );
    assert_eq!(
        host.actions(),
        vec![HostAction::ReturnHandin {
            npc: 7,
            client: 3,
            items: vec![(0, None)],
            copper: 0,
            silver: 0,
            gold: 0,
            platinum: 0
        }]
    );
}

#[test]
fn eq_handin_checks_the_running_npc_and_its_initiator() {
    let (q, host, _d) = setup(
        r#"function event_trade(e)
  e.self:Say(tostring(eq.handin({[1001] = 1})) .. " " .. tostring(eq.handin({[1001] = 1}))
    .. " " .. tostring(eq.handin("x")))
end
function event_say(e)
  e.self:Say("say " .. tostring(eq.handin({[1001] = 1})))
end"#,
    );
    let trade = trade_of([Some(item(1002, 0)), None, Some(item(1001, 0)), None], 0);
    q.event_npc_trade(NPC, EntRef::client(CLIENT), &trade);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    let c = host.calls();
    // the second call finds 1001 already taken out of the bucket
    assert_eq!(c[0], "say 7 true false false None");
    // FinishTrade (Items:AlwaysReturnHandins) gives back what was not taken
    assert_eq!(
        host.actions(),
        vec![HostAction::ReturnHandin {
            npc: 7,
            client: 3,
            items: vec![(0, None)],
            copper: 0,
            silver: 0,
            gold: 0,
            platinum: 0
        }]
    );
    // outside a trade nothing was handed in
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "hi", 0, &[]);
    assert_eq!(host.calls().last().unwrap(), "say 7 say false None");
}

#[test]
fn a_failed_hand_in_gives_back_items_and_coin_once() {
    let (q, host, _d) = setup(&format!(
        r#"{ITEMS_LUA}
function event_trade(e)
  if check_turn_in(e.trade, {{item1 = 1001, item2 = 1001}}) then
    e.self:Say("never")
  end
  return_items(e.self, e.other)
end"#
    ));
    let trade = trade_of([None, Some(item(1001, 0)), None, None], 7);
    q.event_npc_trade(NPC, EntRef::client(CLIENT), &trade);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    // returned by the script: FinishTrade does not return again
    assert_eq!(
        host.actions(),
        vec![HostAction::ReturnHandin {
            npc: 7,
            client: 3,
            items: vec![(1, None)],
            copper: 0,
            silver: 0,
            gold: 0,
            platinum: 7
        }]
    );
    assert_eq!(
        host.calls(),
        vec!["say 7 I have no need for this mob, you can have it back. None"]
    );
}

/// Every way a script gives coin ends in Client::AddMoneyToPP, which sets m_external_handin_money_returned:
/// ReturnHandinItems must not pay the handed coin a second time.
#[test]
fn coin_a_script_gave_back_is_not_returned_again() {
    for refund in [
        "AddMoneyToPP(0, 0, 0, 7)",
        "AddMoneyToPP(0, 0, 0, 7, true)",
        "AddPlatinum(7)",
        "AddPlatinum(7, true)",
        "CashReward(0, 0, 0, 7)",
        "GiveCash(0, 0, 0, 7)",
        "QuestReward(e.self, 0, 0, 0, 7)",
    ] {
        let (q, host, _d) = setup(&format!("function event_trade(e) e.other:{refund} end"));
        let trade = trade_of([None, None, None, None], 7);
        q.event_npc_trade(NPC, EntRef::client(CLIENT), &trade);
        assert!(q.errors().is_empty(), "{refund}: {:?}", q.errors());
        let actions = host.actions();
        // QuestReward also sends its reward window
        let n = 1 + usize::from(refund.starts_with("QuestReward"));
        assert_eq!(actions.len(), n, "{refund}: {actions:?}");
        assert!(
            !actions
                .iter()
                .any(|a| matches!(a, HostAction::ReturnHandin { .. })),
            "{refund}: {actions:?}"
        );
    }
    // the note is for this trade only: coin handed to a script that gives nothing comes back
    let (q, host, _d) = setup(
        r#"function event_say(e) e.other:AddMoneyToPP(0, 0, 0, 7) end
function event_trade(e) end"#,
    );
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    let trade = trade_of([None, None, None, None], 7);
    q.event_npc_trade(NPC, EntRef::client(CLIENT), &trade);
    assert!(
        host.actions()
            .iter()
            .any(|a| matches!(a, HostAction::ReturnHandin { platinum: 7, .. }))
    );
}

/// A script that calls return_items twice gets its items and coin back once (npc.cpp:4704-4726: the coin goes back
/// through AddMoneyToPP, which notes it).
#[test]
fn returning_a_hand_in_twice_gives_the_coin_once() {
    let (q, host, _d) = setup(
        r#"function event_trade(e)
  e.self:ReturnHandinItems(e.other)
  e.self:ReturnHandinItems(e.other)
end"#,
    );
    let trade = trade_of([Some(item(1001, 0)), None, None, None], 7);
    for _ in 0..2 {
        let before = host.actions().len();
        q.event_npc_trade(NPC, EntRef::client(CLIENT), &trade);
        assert!(q.errors().is_empty(), "{:?}", q.errors());
        assert_eq!(
            host.actions()[before..],
            [HostAction::ReturnHandin {
                npc: 7,
                client: 3,
                items: vec![(0, None)],
                copper: 0,
                silver: 0,
                gold: 0,
                platinum: 7
            }]
        );
    }
}

#[test]
fn a_script_that_keeps_everything_still_returns_through_finish_trade() {
    // no return_items in the script: FinishTrade returns what no hand-in used
    // (Items:AlwaysReturnHandins, default true)
    let (q, host, _d) = setup(
        r#"function event_trade(e)
  e.self:Say("hm")
end"#,
    );
    let trade = trade_of([Some(item(1001, 0)), None, None, None], 0);
    q.event_npc_trade(NPC, EntRef::client(CLIENT), &trade);
    assert_eq!(
        host.actions(),
        vec![HostAction::ReturnHandin {
            npc: 7,
            client: 3,
            items: vec![(0, None)],
            copper: 0,
            silver: 0,
            gold: 0,
            platinum: 0
        }]
    );

    // with the rule off, what the script leaves is gone
    let (q, host, _d) = setup(
        r#"function event_trade(e)
  e.self:Say("hm")
end"#,
    );
    host.rules
        .borrow_mut()
        .insert("Items:AlwaysReturnHandins".into(), "false".into());
    q.event_npc_trade(NPC, EntRef::client(CLIENT), &trade);
    assert!(host.actions().is_empty());
}

#[test]
fn an_npc_without_event_trade_gives_everything_back() {
    let (q, host, _d) = setup("function event_say(e) end");
    let mut stack = item(13073, 20);
    stack.stackable = true;
    let trade = trade_of([None, None, None, Some(stack)], 2);
    q.event_npc_trade(NPC, EntRef::client(CLIENT), &trade);
    assert_eq!(
        host.actions(),
        vec![HostAction::ReturnHandin {
            npc: 7,
            client: 3,
            items: vec![(3, None)],
            copper: 0,
            silver: 0,
            gold: 0,
            platinum: 2
        }]
    );
}

/// NPC::CheckHandin of a guildmaster: the warrior guildmaster (class 20) trains the warrior the tome it takes
/// and keeps it; to a cleric it says it will not train, the requirement fails and the tome goes back.
#[test]
fn a_guildmaster_trains_a_tome_of_its_own_class() {
    let script = r#"function event_trade(e)
  e.self:Say(tostring(e.self:CheckHandin(e.other, {}, {[9001] = 1}, {e.trade.item1})))
end"#;
    for (client_class, met) in [(1u8, true), (2, false)] {
        let (q, host, _d) = setup(script);
        for (id, kind, class) in [
            (NPC, EntKind::Npc, 20),
            (CLIENT, EntKind::Client, client_class),
        ] {
            host.mobs.borrow_mut().insert(
                id,
                MobInfo {
                    kind: Some(kind),
                    name: "x".into(),
                    class,
                    ..Default::default()
                },
            );
        }
        let trade = trade_of([Some(item(9001, 0)), None, None, None], 0);
        q.event_npc_trade(NPC, EntRef::client(CLIENT), &trade);
        assert!(q.errors().is_empty(), "{:?}", q.errors());
        let calls = host.calls();
        let trained = host.actions().iter().any(|a| {
            matches!(a, HostAction::MobOp { id: CLIENT, op: crate::MobOp::Set { key: "TrainDisc", args } } if args[0] == 9001.0)
        });
        assert_eq!(trained, met, "{:?}", host.actions());
        let returned = host
            .actions()
            .iter()
            .any(|a| matches!(a, HostAction::ReturnHandin { items, .. } if !items.is_empty()));
        assert_eq!(returned, !met, "{:?}", host.actions());
        assert_eq!(
            calls.iter().any(|c| c.contains("I will not train you")),
            !met,
            "{calls:?}"
        );
        assert!(
            calls.iter().any(|c| c.contains(&format!(" {met} "))),
            "{calls:?}"
        );
    }
}

#[test]
fn check_handin_on_a_client_is_a_nil_method() {
    let (q, _host, _d) = setup(
        r#"function event_trade(e)
  e.other:CheckHandin(e.other, {}, {}, {})
end"#,
    );
    q.event_npc_trade(
        NPC,
        EntRef::client(CLIENT),
        &trade_of([None, None, None, None], 0),
    );
    assert!(
        q.errors()
            .iter()
            .any(|e| e.contains("attempt to call method 'CheckHandin' (a nil value)")),
        "{:?}",
        q.errors()
    );
}

#[test]
fn eq_functions_queue_actions_and_answer() {
    let (q, host, _d) = setup(
        r#"function event_spawn(e)
  eq.spawn2(8, 0, 0, 1, 2, 3, 4)
  eq.unique_spawn(8, 0, 0, 5, 6, 7, 8)
  eq.depop_all(8)
  eq.depop_with_timer(8)
  eq.signal(8, 9)
  eq.zone_emote(15, "boom")
  eq.set_next_hp_event(50)
  eq.set_next_inc_hp_event(90)
  eq.set_global("k", "v", 0, "M5")
  e.self:Say(eq.get_qglobals()["k"] .. " " .. eq.commify("1234567") .. " " .. eq.seconds("1h30m") ..
    " " .. eq.get_zone_short_name() .. " " .. eq.get_zone_id() .. " " .. eq.get_zone_instance_id() ..
    " " .. eq.say_link("hello"))
  eq.delete_global("k")
  e.self:Say(tostring(eq.get_qglobals()["k"]) .. " " .. tostring(eq.ChooseRandom(5, 5, 5)))
  local list = eq.get_entity_list()
  e.self:Say(tostring(list:IsMobSpawnedByNpcTypeID(200)) .. " " .. list:GetMobByNpcTypeID(200):GetName() ..
    " " .. #list:GetClientList().entries .. " " .. #list:GetNPCList().entries ..
    " " .. list:GetClientByName("tester"):GetID())
  e.self:Depop()
  e.self:SetHP(10)
  e.other = nil
end"#,
    );
    q.event_npc(Event::Spawn, NPC, None, "", 0, &[]);
    use HostAction as A;
    assert_eq!(
        host.actions(),
        vec![
            A::Spawn {
                npc_type: 8,
                pos: [1.0, 2.0, 3.0, 4.0],
                unique: false,
                grid: 0,
                id: None
            },
            A::Spawn {
                npc_type: 8,
                pos: [5.0, 6.0, 7.0, 8.0],
                unique: true,
                grid: 0,
                id: None
            },
            A::DepopType {
                npc_type: 8,
                start_timer: false,
                all: true
            },
            A::DepopType {
                npc_type: 8,
                start_timer: true,
                all: false
            },
            A::SignalNpcType {
                npc_type: 8,
                signal: 9,
                wait_ms: 0
            },
            A::ZoneEmote {
                color: 15,
                msg: "boom".into()
            },
            A::SetNextHpEvent {
                npc: 7,
                percent: 50,
                inc: false
            },
            A::SetNextHpEvent {
                npc: 7,
                percent: 90,
                inc: true
            },
            A::Depop {
                id: 7,
                start_timer: true
            },
            A::SetHp { id: 7, hp: 10 },
        ]
    );
    assert_eq!(
        host.calls()
            .iter()
            .map(|c| c.trim_end_matches(" None").to_string())
            .collect::<Vec<_>>(),
        vec![
            "say 7 v 1,234,567 5400 testzone 77 3 <hello|false|hello>",
            "say 7 nil 5",
            "say 7 true mob8 1 2 3",
        ]
    );
    assert!(q.errors().is_empty(), "{:?}", q.errors());
}

#[test]
fn hate_list_and_targets() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  local me = e.self
  me:AddToHateList(e.other, 100)
  me:AddToHateList(e.other, 5, 9, false)
  me:WipeHateList()
  e.self:Say(me:GetTarget():GetName() .. " " .. tostring(me:GetHateTop():GetID()) .. " " .. me:CountHateList() ..
    " " .. tostring(me:GetHateRandom():GetID()))
  e.other:MovePC(5, 1, 2, 3, 4)
  e.other:GiveCash(1, 0, 0, 0)
  e.other:Faction(10, 5)
  me:GMMove(9, 8, 7)
end"#,
    );
    {
        let mut m = host.mobs.borrow_mut();
        let n = m.get_mut(&7).unwrap();
        n.target = 3;
        n.hate_list = vec![3];
    }
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    assert_eq!(host.calls(), vec!["say 7 mob3 3 1 3 None"]);
    use HostAction as A;
    assert_eq!(
        host.actions(),
        vec![
            A::AddToHateList {
                npc: 7,
                target: 3,
                hate: 100,
                damage: 0,
                yell: true
            },
            A::AddToHateList {
                npc: 7,
                target: 3,
                hate: 5,
                damage: 9,
                yell: false
            },
            A::WipeHateList { npc: 7 },
            A::MovePc {
                client: 3,
                zone_id: 5,
                pos: [1.0, 2.0, 3.0, 4.0]
            },
            A::GiveCash {
                client: 3,
                copper: 1,
                silver: 0,
                gold: 0,
                platinum: 0
            },
            A::Faction {
                client: 3,
                faction: 10,
                value: 5,
                temp: 0
            },
            // Mob::GMMove(x, y, z): the heading 0.01 and the NPC's guard spot saved (mob.h:734)
            A::Teleport {
                id: 7,
                pos: [9.0, 8.0, 7.0, 0.01]
            },
            A::MobOp {
                id: 7,
                op: MobOp::SaveGuardSpot {
                    pos: Some([9.0, 8.0, 7.0, 0.01]),
                    clear: false
                }
            },
        ]
    );
    assert!(q.errors().is_empty(), "{:?}", q.errors());
}

#[test]
fn player_events_carry_the_door_and_the_loot() {
    let d = Dir::new();
    d.put(
        "testzone/player.lua",
        r#"function event_click_door(e) e.self:Message(1, "door " .. e.door:GetDoorID()) end
function event_loot(e) e.self:Message(1, "loot " .. e.item:GetID() .. " " .. e.corpse:GetID()) end
function event_signal(e) e.self:Message(1, "sig " .. e.signal) end"#,
    );
    let (q, host) = engine(&d);
    q.event_player_with(
        Event::ClickDoor,
        CLIENT,
        "12",
        None,
        Some(EntRef {
            id: 12,
            kind: EntKind::Null,
        }),
    );
    let item = ItemInfo {
        id: 77,
        charges: 1,
        name: "x".into(),
        stackable: false,
        ..Default::default()
    };
    q.event_player_with(
        Event::Loot,
        CLIENT,
        "",
        Some(&item),
        Some(EntRef::corpse(9)),
    );
    q.event_player(Event::Signal, CLIENT, "6", 0);
    assert_eq!(
        host.calls(),
        vec![
            "message 3 1 door 12",
            "message 3 1 loot 77 9",
            "message 3 1 sig 6"
        ]
    );
    assert!(q.errors().is_empty(), "{:?}", q.errors());
}

#[test]
fn task_lua_bindings() {
    let d = Dir::new();
    d.put(
        "testzone/Guard-Bob.lua",
        r#"
function event_say(e)
    if e.message == "tasks" then
        eq.task_selector({101, 102}, true)
    elseif e.message == "assign" then
        eq.assign_task(101)
    elseif e.message == "client_assign" then
        e.other:AssignTask(103, 7, false)
    elseif e.message == "client_selector" then
        e.other:TaskSelector({201, "x", 202})
        e.other:TaskSelector("not a table")
    end
end
"#,
    );
    let (q, h) = engine(&d);
    q.event_npc(Event::Say, 7, Some(EntRef::client(3)), "tasks", 0, &[]);
    assert_eq!(h.calls(), vec!["task_selector 3 7 [101, 102] true"]);
    h.calls.borrow_mut().clear();

    q.event_npc(Event::Say, 7, Some(EntRef::client(3)), "assign", 0, &[]);
    assert_eq!(h.calls(), vec!["assign_task 3 7 101 false"]);
    h.calls.borrow_mut().clear();

    q.event_npc(
        Event::Say,
        7,
        Some(EntRef::client(3)),
        "client_assign",
        0,
        &[],
    );
    assert_eq!(h.calls(), vec!["assign_task 3 7 103 false"]);
    h.calls.borrow_mut().clear();

    // Client:TaskSelector: the client is its own mob; only the numbers of a table count
    q.event_npc(
        Event::Say,
        7,
        Some(EntRef::client(3)),
        "client_selector",
        0,
        &[],
    );
    assert_eq!(h.calls(), vec!["task_selector 3 3 [201, 202] false"]);
}

#[test]
fn class_tables_are_global_and_extend_the_objects() {
    // upstream exposes Client / Mob / NPC ... as globals that modules extend (client_ext.lua)
    let (q, host, _d) = setup(
        r#"function Mob:Twice() return self:GetID() * 2 end
function Client:Hello() return "hi " .. self:GetName() end
function NPC:Tag() return "npc" .. self:Twice() end
function event_say(e)
  e.self:Say(e.other:Hello() .. " " .. e.other:Twice() .. " " .. e.self:Tag())
  e.self:Say(tostring(e.self.Hello) .. " " .. tostring(Spell ~= nil and ItemInst ~= nil and EntityList ~= nil))
end"#,
    );
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    assert_eq!(
        host.calls(),
        vec!["say 7 hi mob3 6 npc14 None", "say 7 nil true None"]
    );
    assert!(q.errors().is_empty(), "{:?}", q.errors());
}

#[test]
fn proximity_anim_running_and_stat_calls_queue_actions() {
    let (q, host, _d) = setup(
        r#"function event_spawn(e)
  eq.set_proximity(1, 2, 3, 4)
  eq.set_proximity(1, 2, 3, 4, 5, 6, true)
  eq.set_anim(200, 1)
  e.self:SetRunning(true)
  e.self:ModifyNPCStat("ac", "50")
  eq.clear_proximity()
  eq.enable_proximity_say()
end
function event_proximity_say(e) e.self:Say("heard " .. e.message) end"#,
    );
    q.event_npc(Event::Spawn, NPC, None, "", 0, &[]);
    assert_eq!(
        host.actions(),
        vec![
            HostAction::SetProximity {
                npc: 7,
                min: [1.0, 3.0, -999999.0],
                max: [2.0, 4.0, 999999.0],
                say: false
            },
            HostAction::SetProximity {
                npc: 7,
                min: [1.0, 3.0, 5.0],
                max: [2.0, 4.0, 6.0],
                say: true
            },
            HostAction::SetAnim {
                npc_type: 200,
                anim: 1
            },
            HostAction::SetRunning {
                id: 7,
                running: true
            },
            HostAction::ModifyNpcStat {
                id: 7,
                stat: "ac".into(),
                value: "50".into()
            },
            HostAction::ClearProximity { npc: 7 },
            HostAction::ProximitySay { enable: true },
        ]
    );
    q.event_npc(
        Event::ProximitySay,
        NPC,
        Some(EntRef::client(CLIENT)),
        "hail",
        0,
        &[],
    );
    assert_eq!(host.calls(), vec!["say 7 heard hail None"]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
}

#[test]
fn paused_timers_keep_their_remaining_time() {
    let (q, host, _d) = setup(
        r#"function event_spawn(e)
  eq.set_timer("t", 1000)
end
function event_say(e)
  if e.message == "pause" then eq.pause_timer("t") end
  if e.message == "resume" then eq.resume_timer("t") end
  e.self:Say(tostring(eq.is_paused_timer("t")))
end
function event_timer(e) e.self:Say("tick " .. e.timer) end"#,
    );
    q.event_npc(Event::Spawn, NPC, None, "", 0, &[]);
    host.now.set(400);
    q.event_npc(
        Event::Say,
        NPC,
        Some(EntRef::client(CLIENT)),
        "pause",
        0,
        &[],
    );
    host.now.set(5000);
    q.process_timers();
    assert_eq!(host.calls(), vec!["say 7 true None"]);
    q.event_npc(
        Event::Say,
        NPC,
        Some(EntRef::client(CLIENT)),
        "resume",
        0,
        &[],
    );
    host.now.set(5500);
    q.process_timers();
    assert_eq!(host.calls().len(), 2, "600 ms were left, not due yet");
    host.now.set(5600);
    q.process_timers();
    assert_eq!(host.calls().last().unwrap(), "say 7 tick t None");
    assert!(q.errors().is_empty(), "{:?}", q.errors());
}

#[test]
fn instance_functions_reach_the_host_with_the_initiator() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  local id = eq.create_instance("testzone", 1, 3600)
  eq.assign_to_instance(id)
  eq.assign_to_instance_by_char_id(id, 99)
  e.self:Say(tostring(id) .. " " .. tostring(eq.get_instance_id("testzone", 1)) .. " " ..
    tostring(eq.check_instance_by_char_id(id, 99)))
  eq.update_instance_timer(id, 60)
  eq.remove_all_from_instance(id)
  eq.destroy_instance(id)
end"#,
    );
    host.mobs
        .borrow_mut()
        .get_mut(&CLIENT)
        .unwrap()
        .character_id = 555;
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    assert_eq!(
        host.instance_log.borrow().clone(),
        vec![
            "Create { zone: \"testzone\", version: 1, duration: 3600 }",
            "Assign { instance: 41, character: 555 }",
            "Assign { instance: 41, character: 99 }",
            "IdOf { zone: \"testzone\", character: 555, version: 1 }",
            "CheckByChar { instance: 41, character: 99 }",
            "SetDuration { instance: 41, duration: 60 }",
            "RemoveAll(41)",
            "Destroy(41)",
        ]
    );
    // the id and flags come back as the host answered
    assert_eq!(host.calls(), vec!["say 7 41 41 true None"]);
}

#[test]
fn expedition_objects_read_the_host_and_queue_changes() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  local exp = eq.create_expedition("testzone", 0, 3600, "Test Exp", 1, 6)
  e.self:Say(exp:GetName() .. " " .. exp:GetLeaderName() .. " " .. exp:GetMemberCount() .. " " ..
    exp:GetInstanceID() .. " " .. tostring(exp:HasLockout("Boss")) .. " " .. tostring(exp:HasLockout("x")) ..
    " " .. exp:GetSecondsRemaining())
  exp:AddLockout("Boss2", 60)
  exp:SetCompass("testzone", 1, 2, 3)
  exp:SetLocked(true)
  exp:RemoveAllMembers()
  local again = eq.get_expedition_by_char_id(555)
  e.self:Say(tostring(again:GetID()) .. " " .. tostring(not eq.get_expedition_by_char_id(1).valid))
  e.other:MovePCDynamicZone("testzone")
end"#,
    );
    host.mobs
        .borrow_mut()
        .get_mut(&CLIENT)
        .unwrap()
        .character_id = 555;
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    assert_eq!(
        host.calls(),
        vec![
            "say 7 Test Exp Tester 2 3 true false 120 None",
            "say 7 9 true None"
        ]
    );
    use crate::DzOpKind::*;
    let acts = host.actions();
    assert!(acts.contains(&HostAction::DzOp {
        dz_id: 9,
        op: AddLockout {
            event: "Boss2".into(),
            seconds: 60
        }
    }));
    assert!(acts.contains(&HostAction::DzOp {
        dz_id: 9,
        op: SetCompass {
            zone: "testzone".into(),
            x: 1.0,
            y: 2.0,
            z: 3.0
        }
    }));
    assert!(acts.contains(&HostAction::DzOp {
        dz_id: 9,
        op: SetLocked(true)
    }));
    assert!(acts.contains(&HostAction::DzOp {
        dz_id: 9,
        op: RemoveAllMembers
    }));
    assert!(acts.contains(&HostAction::MovePcDynamicZone {
        client: CLIENT,
        zone: "testzone".into(),
        version: -1,
        msg_if_invalid: false,
    }));
    assert!(host.exp_log.borrow()[0].starts_with("Create { requester: 3, character_id: 555"));
}

#[test]
fn create_task_dynamic_zone_queues_the_description() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  e.other:CreateTaskDynamicZone(77, {
    instance = { zone = "testzone", version = 2 },
    compass = { zone = 4, x = 1, y = 2, z = 3 },
    safereturn = { zone = "qeynos", x = 5, y = 6, z = 7, h = 8 },
    switchid = 9,
  })
  -- no instance table (or no version): nothing happens
  e.other:CreateTaskDynamicZone(78, { switchid = 1 })
  e.other:CreateTaskDynamicZone(79, { instance = { zone = "testzone" } })
  e.other:CreateTaskDynamicZone(80, 5)
end"#,
    );
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    let acts = host.actions();
    let made: Vec<_> = acts
        .iter()
        .filter(|a| matches!(a, HostAction::CreateTaskDynamicZone { .. }))
        .collect();
    assert_eq!(made.len(), 1);
    assert_eq!(
        *made[0],
        HostAction::CreateTaskDynamicZone {
            client: CLIENT,
            task_id: 77,
            zone: "testzone".into(),
            version: 2,
            compass: Some(DzLocArg {
                zone: "4".into(),
                x: 1.0,
                y: 2.0,
                z: 3.0,
                h: 0.0
            }),
            safe_return: Some(DzLocArg {
                zone: "qeynos".into(),
                x: 5.0,
                y: 6.0,
                z: 7.0,
                h: 8.0
            }),
            zone_in: None,
            switch_id: Some(9),
        }
    );
}

#[test]
fn the_constant_tables_exist_like_upstream() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  e.self:Say(MT.Yellow .. " " .. MT.NPCQuestSay .. " " .. MT.SayEcho .. " " .. Class.ROGUE .. " " ..
    Slot.Primary .. " " .. Slot.Cursor .. " " .. Faction.Apprehensive .. " " .. Appearance.Dead .. " " ..
    Zone.qeynos .. " " .. Skill.Brewing .. " " .. Language.Elvish .. " " .. BT.Undead)
end"#,
    );
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    // MT 15/10/307, Class 9, Slot 13/33, Faction 6, Appearance 3, Zone 1, Skill 65, Language 3, BT 3
    assert_eq!(
        host.calls(),
        vec!["say 7 15 10 307 9 13 33 6 3 1 65 3 3 None"]
    );
}

#[test]
fn do_anim_and_create_ground_object_reach_the_host() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  e.self:DoAnim(29)
  e.self:DoAnim(8, 20, true, 0)
  eq.do_anim(36)
  eq.create_ground_object(84090, 1.5, 2.5, 3.5, 4.5, 60000)
  eq.create_ground_object(84091, 5, 6, 7, 8)
end"#,
    );
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    use HostAction as A;
    assert_eq!(
        host.actions(),
        vec![
            A::DoAnim {
                id: 7,
                anim: 29,
                speed: 0
            },
            A::DoAnim {
                id: 7,
                anim: 8,
                speed: 20
            },
            A::DoAnim {
                id: 7,
                anim: 36,
                speed: 0
            },
            A::CreateGroundObject {
                item: 84090,
                pos: [1.5, 2.5, 3.5, 4.5],
                decay_ms: 60000
            },
            A::CreateGroundObject {
                item: 84091,
                pos: [5.0, 6.0, 7.0, 8.0],
                decay_ms: 300_000
            },
        ]
    );
}

#[test]
fn deity_and_base_race_are_readable() {
    // lua_modules/client_ext.lua calls Client:GetDeity() and GetBaseRace()
    let (q, host, _d) = setup(
        r#"function event_say(e)
  e.self:Say(e.other:GetDeity() .. " " .. e.other:GetBaseRace() .. " " .. e.other:GetClassName())
end"#,
    );
    {
        let mut m = host.mobs.borrow_mut();
        let c = m.get_mut(&3).unwrap();
        c.deity = 396;
        c.base_race = 8;
        c.class = 8;
    }
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    assert_eq!(host.calls(), vec!["say 7 396 8 Bard None"]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
}

#[test]
fn mob_state_changes_reach_the_host_as_mob_ops() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  e.self:SetSpecialAbility(5, 1)
  e.self:SetSpecialAbilityParam(5, 1, 20)
  e.self:ModSkillDmgTaken(-1, -20)
  e.self:TempName("Bob")
  e.self:TempName()
  e.self:SetBodyType(3)
  e.self:ChangeSize(8.5, true)
  e.self:SaveGuardSpot()
  e.self:SaveGuardSpot(true)
  e.self:SaveGuardSpot(1, 2, 3, 4)
  eq.get_entity_list():MessageClose(e.self, true, 100, 15, "hi")
  eq.get_entity_list():FilteredMessageClose(e.self, false, 50, 15, 4, "yo")
  e.self:CloneAppearance(e.self, true)
  e.self:Say(tostring(e.self:GetSp2()) .. e.self:GetRaceName() .. e.self:GetClassName())
end"#,
    );
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    use HostAction as A;
    let op = |op| A::MobOp { id: 7, op };
    assert_eq!(
        host.actions(),
        vec![
            op(MobOp::SetSpecialAbility {
                ability: 5,
                level: 1
            }),
            op(MobOp::SetSpecialAbilityParam {
                ability: 5,
                param: 1,
                value: 20
            }),
            op(MobOp::ModSkillDmgTaken {
                skill: -1,
                value: -20
            }),
            op(MobOp::TempName(Some("Bob".into()))),
            op(MobOp::TempName(None)),
            op(MobOp::SetBodyType {
                bodytype: 3,
                overwrite_orig: false
            }),
            op(MobOp::ChangeSize {
                size: 8.5,
                unrestricted: true
            }),
            op(MobOp::SaveGuardSpot {
                pos: None,
                clear: false
            }),
            op(MobOp::SaveGuardSpot {
                pos: None,
                clear: true
            }),
            op(MobOp::SaveGuardSpot {
                pos: Some([1.0, 2.0, 3.0, 4.0]),
                clear: false
            }),
            A::MessageClose {
                sender: 7,
                skip_sender: true,
                dist: 100.0,
                ty: 15,
                msg: "hi".into()
            },
            op(MobOp::FilteredMessageClose {
                skip_sender: false,
                dist: 50.0,
                typ: 15,
                filter: 4,
                text: "yo".into()
            }),
            op(MobOp::CloneAppearance {
                other: 7,
                clone_name: true
            }),
        ]
    );
}

#[test]
fn buckets_globals_zone_and_entity_variables() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  local z = eq.get_zone()
  z:SetVariable("n", 5)
  e.self:Say(z:GetVariable("n") .. "|" .. tostring(z:VariableExists("n")) .. "|" .. z:GetVariable("none") .. "|" .. tostring(z:DeleteVariable("n")) .. "|" .. tostring(z:DeleteVariable("n")))
  e.self:SetEntityVariable("seen", "yes")
  e.self:Say(e.self:GetEntityVariable("seen") .. tostring(e.self:EntityVariableExists("seen")) .. tostring(e.self:DeleteEntityVariable("seen")) .. "[" .. e.self:GetEntityVariable("seen") .. "]")
  e.other:SetBucket("k", "v", "1h")
  e.other:SetAccountBucket("ak", 3)
  e.self:Say(e.other:GetBucket("k") .. "," .. e.other:GetAccountBucket("ak") .. "," .. eq.get_data("g"))
  eq.set_data("g", "x", 60)
  e.other:DeleteBucket("k")
  z:SetBucket("zk", "zv")
  e.other:SetGlobal("quest", "1", 5, "M20")
  e.self:SetGlobal("npcq", "2", 0, "F", e.other)
  e.self:Say(e.other:GetGlobal("known") .. e.other:GetGlobal("other"))
  e.other:DelGlobal("quest")
end"#,
    );
    host.mobs.borrow_mut().insert(
        CLIENT,
        MobInfo {
            kind: Some(EntKind::Client),
            name: "Pc".into(),
            character_id: 55,
            account_id: 9,
            ..Default::default()
        },
    );
    host.mobs.borrow_mut().insert(
        NPC,
        MobInfo {
            kind: Some(EntKind::Npc),
            name: "Npc".into(),
            npc_type_id: 321,
            ..Default::default()
        },
    );
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    let calls = host.calls();
    assert!(calls[0].contains("5|true||true|false"), "{calls:?}");
    assert!(calls[1].contains("yestruetrue[]"), "{calls:?}");
    assert!(calls[2].contains("got k,got ak,got g"), "{calls:?}");
    assert!(calls[3].contains("7Undefined"), "{calls:?}");
    let d = host.data_log.borrow().clone();
    // character scope, account scope, global scope
    assert!(
        d[0].contains("BucketSet")
            && d[0].contains("character_id: 55")
            && d[0].contains("expires: \"1h\""),
        "{d:?}"
    );
    assert!(
        d[1].contains("account_id: 9") && d[1].contains("value: \"3\""),
        "{d:?}"
    );
    assert!(
        d.iter().any(|l| l.contains("BucketSet")
            && l.contains("key: \"g\"")
            && l.contains("expires: \"60\"")),
        "{d:?}"
    );
    assert!(
        d.iter()
            .any(|l| l.contains("BucketDelete") && l.contains("character_id: 55")),
        "{d:?}"
    );
    assert!(
        d.iter()
            .any(|l| l.contains("zone_id: 77") && l.contains("instance_id: 3") && l.contains("zk")),
        "{d:?}"
    );
    // options 5 = no npc, no zone: this client's own, duration kept
    assert!(
        d.iter().any(|l| l.contains("GlobalSet")
            && l.contains("name: \"quest\"")
            && l.contains("npc_id: 0")
            && l.contains("char_id: 55")
            && l.contains("zone_id: 0")
            && l.contains("duration: \"M20\"")),
        "{d:?}"
    );
    // an npc setting one with a client as "other": npc 321 and that character, this zone
    assert!(
        d.iter().any(|l| l.contains("name: \"npcq\"")
            && l.contains("npc_id: 321")
            && l.contains("char_id: 55")
            && l.contains("zone_id: 77")),
        "{d:?}"
    );
    assert!(
        d.iter().any(|l| l.contains("GlobalDelete")
            && l.contains("name: \"quest\"")
            && l.contains("char_id: 55")),
        "{d:?}"
    );
}

#[test]
fn doors_are_found_read_and_changed() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  local el = eq.get_entity_list()
  local d = el:FindDoor(15)
  e.self:Say(d:GetDoorID() .. "," .. d:GetOpenType() .. "," .. d:GetLockPick() .. "," .. d:GetX() .. "," .. d:GetHeading())
  d:SetLockPick(0)
  d:SetKeyItem(9)
  d:ForceOpen(e.self)
  el:GetDoorsByDoorID(15):ForceClose(e.self, true)
  local none = el:FindDoor(99)
  none:SetLockPick(1)
  e.self:Say(none:GetDoorID() .. "," .. none:GetLockPick())
  local ids = {}
  for door in el:GetDoorsList().entries do ids[#ids + 1] = door:GetDoorID() end
  e.self:Say(table.concat(ids, ","))
end"#,
    );
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    let c = host.calls();
    assert!(c[0].contains("15,58,100,1,4"), "{c:?}");
    assert!(c[1].contains("0,0"), "{c:?}");
    assert!(c[2].contains("12,15"), "{c:?}");
    use crate::DoorOp as D;
    let door = |op| HostAction::DoorOp { door_id: 15, op };
    assert_eq!(
        host.actions(),
        vec![
            door(D::SetLockPick(0)),
            door(D::SetKeyItem(9)),
            door(D::ForceOpen {
                sender: 7,
                alt: false
            }),
            door(D::ForceClose {
                sender: 7,
                alt: true
            }),
        ]
    );
}

#[test]
fn task_state_reads_and_update_task_activity() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  local c = e.other
  e.self:Say(tostring(c:IsTaskActive(5)) .. tostring(c:IsTaskActive(6)) ..
    tostring(c:IsTaskCompleted(9)) .. tostring(c:IsTaskCompleted(5)) ..
    tostring(c:IsTaskActivityActive(5, 1)) .. tostring(c:IsTaskActivityActive(5, 0)) .. tostring(c:IsTaskActivityActive(6, 1)))
  c:UpdateTaskActivity(5, 1, 3)
  c:UpdateTaskActivity(5, -1, 3)
end"#,
    );
    host.mobs.borrow_mut().insert(
        CLIENT,
        MobInfo {
            kind: Some(EntKind::Client),
            name: "Pc".into(),
            tasks_active: vec![5],
            task_activities_active: vec![(5, 1)],
            tasks_completed: vec![9],
            ..Default::default()
        },
    );
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    assert!(
        host.calls()[0].contains("truefalsetruefalsetruefalsefalse"),
        "{:?}",
        host.calls()
    );
    assert_eq!(
        host.actions(),
        vec![HostAction::TaskActivity {
            client: 3,
            task_id: 5,
            activity_id: 1,
            count: 3
        }]
    );
}

#[test]
fn initiator_task_checks_and_add_level_based_exp() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  e.self:Say(tostring(eq.is_task_active(5)) .. tostring(eq.is_task_active(6)) ..
    tostring(eq.is_task_activity_active(5, 1)) .. tostring(eq.is_task_activity_active(5, 2)))
  e.other:AddLevelBasedExp(50, 10, true)
  e.other:AddLevelBasedExp()
  e.self:Say(tostring(e.other:GetPVP()))
  e.other:SetPVP(true)
end"#,
    );
    host.mobs.borrow_mut().insert(
        CLIENT,
        MobInfo {
            kind: Some(EntKind::Client),
            name: "Pc".into(),
            tasks_active: vec![5],
            task_activities_active: vec![(5, 1)],
            ..Default::default()
        },
    );
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    assert!(
        host.calls()[0].contains("truefalsetruefalse"),
        "{:?}",
        host.calls()
    );
    assert_eq!(
        host.actions(),
        vec![
            HostAction::AddLevelBasedExp {
                client: 3,
                percent: 50,
                max_level: 10,
                ignore_mods: true
            },
            HostAction::AddLevelBasedExp {
                client: 3,
                percent: 100,
                max_level: 0,
                ignore_mods: false
            },
            HostAction::SetPvp {
                client: 3,
                on: true
            }
        ]
    );
}

#[test]
fn grant_pet_name_change_is_a_host_action() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  e.other:GrantPetNameChange()
  e.other:SendPath(e.self)
end"#,
    );
    host.mobs.borrow_mut().insert(
        CLIENT,
        MobInfo {
            kind: Some(EntKind::Client),
            name: "Pc".into(),
            ..Default::default()
        },
    );
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    assert_eq!(
        host.actions(),
        vec![
            HostAction::GrantPetNameChange { client: 3 },
            HostAction::SendPath {
                client: 3,
                target: Some(NPC)
            }
        ]
    );
}

#[test]
fn learn_recipe_self_cast_and_character_faction() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  e.other:LearnRecipe(5)
  e.other:LearnRecipe(6)
  eq.self_cast(2000)
  e.self:Say(e.other:GetCharacterFactionLevel(404) .. " " .. e.other:GetCharacterFactionLevel(1) .. " " .. e.other:GetModCharacterFactionLevel(4))
end"#,
    );
    host.mobs.borrow_mut().insert(
        CLIENT,
        MobInfo {
            kind: Some(EntKind::Client),
            name: "Pc".into(),
            character_id: 9,
            char_factions: vec![(404, -75)],
            ..Default::default()
        },
    );
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    let calls = host.calls().join("|");
    assert!(calls.contains("-75 0 8"), "{calls}");
    assert_eq!(host.actions().len(), 1, "{:?}", host.actions());
    assert!(
        calls.contains("You have learned the recipe Tea!"),
        "{calls}"
    );
    assert_eq!(calls.matches("learned the recipe").count(), 1, "{calls}");
}

#[test]
fn deity_name_can_have_skill_and_raid_group_number() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  local r = e.other:GetRaid()
  e.self:Say(e.other:GetDeityName() .. " " .. tostring(e.other:CanHaveSkill(4)) .. tostring(e.other:CanHaveSkill(5))
    .. " " .. r:GetGroupNumber(0) .. " " .. r:GetGroupNumber(1) .. " " .. r:GetGroupNumber(99) .. " "
    .. e.self:GetDeityName())
end"#,
    );
    host.mobs.borrow_mut().insert(
        CLIENT,
        MobInfo {
            kind: Some(EntKind::Client),
            name: "Pc".into(),
            deity: 211,
            raid_id: 3,
            raid_members: vec![("Pc".into(), CLIENT, 2), ("Bob".into(), 0, u32::MAX)],
            ..Default::default()
        },
    );
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    assert!(
        host.calls()
            .join("|")
            .contains("Rallos Zek truefalse 2 -1 -1 UNKNOWN DEITY"),
        "{:?}",
        host.calls()
    );
}

#[test]
fn hate_closest_client_and_spell_name_functions() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  local c = e.self:GetHateClosestClient()
  e.self:Say(c:GetName() .. " " .. eq.get_spell_name(5) .. " " .. tostring(eq.is_beneficial_spell(5)))
end"#,
    );
    for (id, x) in [(CLIENT, 50.0), (CLIENT + 1, 10.0)] {
        host.mobs.borrow_mut().insert(
            id,
            MobInfo {
                kind: Some(EntKind::Client),
                name: format!("Pc{id}"),
                pos: [x, 0.0, 0.0, 0.0],
                ..Default::default()
            },
        );
    }
    host.mobs.borrow_mut().insert(
        NPC,
        MobInfo {
            kind: Some(EntKind::Npc),
            hate_list: vec![CLIENT, CLIENT + 1],
            ..Default::default()
        },
    );
    q.event_npc(Event::Say, NPC, None, "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    assert!(
        host.calls().join("|").contains(&format!(
            "mob{} INVALID SPELL ID IN GETSPELLNAME false",
            CLIENT + 1
        )),
        "{:?}",
        host.calls()
    );
}

#[test]
fn spdat_predicates_go_to_the_host_and_default_for_a_missing_spell() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  e.self:Say(table.concat({tostring(eq.is_stun_spell(100)), tostring(eq.is_stun_spell(7)),
    tostring(eq.is_detrimental_spell(7)), eq.get_spell_level(100, 3), eq.get_spell_level(7, 3),
    eq.get_spell_effect_index(7, 1), tostring(eq.is_spell_usable_in_this_zone_type(100)),
    tostring(eq.is_spell_usable_in_this_zone_type(100, 4)),
    tostring(eq.is_effect_ignored_in_stacking(79)), tostring(eq.is_focus_limit(460)),
    tostring(eq.is_bard_only_stack_effect(1)), tostring(eq.get_spell(100).valid)}, ","))
end"#,
    );
    q.event_npc(Event::Say, NPC, None, "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    assert!(
        host.calls()
            .join("|")
            .contains("true,false,true,43,255,-1,true,false,true,true,false,false"),
        "{:?}",
        host.calls()
    );
}

#[test]
fn constant_table_helpers_of_the_eq_table() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  e.self:Say(table.concat({eq.get_class_bitmask(3), eq.get_class_bitmask(17), eq.get_race_bitmask(128),
    eq.get_race_bitmask(330), eq.get_race_bitmask(77), eq.get_deity_bitmask(211), eq.get_deity_bitmask(5),
    eq.get_deity_name(207), eq.get_gender_name(1), eq.get_gender_name(9), eq.get_consider_level_name(5),
    eq.get_consider_level_name(0), eq.get_environmental_damage_name(252)}, ","))
end"#,
    );
    q.event_npc(Event::Say, NPC, None, "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    assert!(
        host.calls().join("|").contains(
            "4,0,4096,16384,0,2048,4294967295,Karana,Female,Unknown,Indifferently,,Falling"
        ),
        "{:?}",
        host.calls()
    );
}

#[test]
fn zone_object_depop_repop_hotzone_and_instance_timer_are_actions() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  local z = eq.get_zone()
  z:Depop(true)
  z:Repop()
  z:SetIsHotzone(true)
  z:SetInstanceTimer(90)
end"#,
    );
    q.event_npc(Event::Say, NPC, None, "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    let a = host.actions();
    assert_eq!(a[0], HostAction::DepopZone { start_timer: true });
    assert_eq!(a[1], HostAction::RepopZone { forced: false });
    assert_eq!(
        a[2],
        HostAction::ZoneSet {
            key: "hotzone",
            value: 1
        }
    );
    assert_eq!(
        a[3],
        HostAction::ZoneSet {
            key: "instance_timer",
            value: 90
        }
    );
}

#[test]
fn spawn_point_position_and_timer() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  local s = eq.get_entity_list():GetSpawnByID(9)
  e.self:Say(s:GetX() .. "," .. s:GetY() .. "," .. s:GetZ() .. "," .. s:GetHeading())
  s:SetTimer(5000)
end"#,
    );
    q.event_npc(Event::Say, NPC, None, "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    assert!(
        host.calls().join("|").contains("1.5,2.5,3.5,90"),
        "{:?}",
        host.calls()
    );
    assert!(host.actions().contains(&HostAction::UpdateSpawnTimer {
        spawn2_id: 9,
        ms: 5000
    }));
}

#[test]
fn eq_task_calls_act_on_the_initiator() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  eq.fail_task(7)
  eq.reset_task_activity(7, 2)
  eq.enable_task({11, 12})
  eq.disable_task({13})
  eq.enable_task(1, {14})
  e.self:Say(tostring(eq.complete_task(8)) .. eq.is_task_completed(8) .. tostring(eq.is_task_enabled(1)) .. eq.get_task_name(3))
end"#,
    );
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    let sets: Vec<_> = host
        .actions()
        .into_iter()
        .filter_map(|a| match a {
            HostAction::MobOp {
                id,
                op: crate::MobOp::Set { key, args },
            } => Some((id, key, args[0] as i64, args[1] as i64)),
            _ => None,
        })
        .collect();
    assert_eq!(
        sets,
        vec![
            (CLIENT, "FailTask", 7, 0),
            (CLIENT, "ResetTaskActivity", 7, 2),
            (CLIENT, "EnableTask", 11, 0),
            (CLIENT, "EnableTask", 12, 0),
            (CLIENT, "DisableTask", 13, 0),
            (CLIENT, "EnableTask", 14, 0),
            (CLIENT, "CompleteTask", 8, 0),
        ]
    );
    // no task active, none completed, the fake host answers no name or enabled flag
    assert!(
        host.calls().join("|").contains("false0false"),
        "{:?}",
        host.calls()
    );
}

#[test]
fn eq_task_set_calls_and_uncomplete() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  eq.task_set_selector(4, true)
  e.self:Say(eq.first_task_in_set(3) .. "|" .. eq.enabled_task_count(3) .. "|" .. tostring(eq.uncomplete_task(9)) ..
    tostring(eq.uncomplete_task(8)) .. "|" .. eq.are_tasks_completed({9}) .. eq.are_tasks_completed({9, 8}) ..
    eq.are_tasks_completed({}) .. tostring(e.other:AreTasksCompleted({9})) .. "|" .. tostring(e.other:UncompleteTask(9)))
end"#,
    );
    host.mobs.borrow_mut().insert(
        CLIENT,
        MobInfo {
            kind: Some(EntKind::Client),
            tasks_completed: vec![9],
            ..Default::default()
        },
    );
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    let sets: Vec<_> = host
        .actions()
        .into_iter()
        .filter_map(|a| match a {
            HostAction::MobOp {
                id,
                op: crate::MobOp::Set { key, args },
            } => Some((id, key, args[0] as i64, args[1] as i64, args[2] as i64)),
            _ => None,
        })
        .collect();
    assert_eq!(
        sets,
        vec![
            (CLIENT, "TaskSetSelector", 4, i64::from(NPC), 1),
            (CLIENT, "UncompleteTask", 9, 0, 0),
            (CLIENT, "UncompleteTask", 8, 0, 0),
            (CLIENT, "UncompleteTask", 9, 0, 0),
        ]
    );
    // the fake host answers none of the set reads: -1 as without the task system
    assert!(
        host.calls()
            .join("|")
            .contains("-1|-1|truefalse|100true|true"),
        "{:?}",
        host.calls()
    );
}

#[test]
fn name_and_id_lookups_go_to_the_database() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  e.self:Say(table.concat({eq.get_char_name_by_id(5), eq.get_char_id_by_name("Bob"), eq.get_guild_id_by_char_id(7),
    eq.get_guild_name_by_id(2), eq.get_group_id_by_char_id(9), eq.get_raid_id_by_char_id(1),
    eq.get_npc_name_by_id(3), eq.get_clean_npc_name_by_id(4), eq.get_skill_name(1), eq.get_language_name(2),
    eq.get_body_type_name(3), eq.get_faction_name(4), eq.get_ldon_theme_name(5), eq.get_hex_color_code("red"),
    eq.seconds_to_time(5), eq.time_to_seconds("1m"), tostring(eq.is_hotzone())}, ","))
  eq.set_hotzone(true)
end"#,
    );
    q.event_npc(Event::Say, NPC, None, "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    assert!(
        host.calls()
            .join("|")
            .contains("char_name-5,3,8,guild_name-2,10,2,npc_name-3,clean_npc_name-4,skill_name-1,language_name-2,body_type_name-3,faction_name-4,ldon_theme_name-5,hex_color-0,seconds_to_time-5,0,false"),
        "{:?}",
        host.calls()
    );
    assert!(host.actions().contains(&HostAction::ZoneSet {
        key: "hotzone",
        value: 1
    }));
}

#[test]
fn entity_list_message_and_marquee_reach_every_client() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  local l = eq.get_entity_list()
  l:Message(0, 15, "hello all")
  l:Message(77, 15, "guild only")
  l:Marquee(10, "big news")
end"#,
    );
    host.add_mob(CLIENT, EntKind::Client, "Pc", [0.0; 4]);
    q.event_npc(Event::Say, NPC, None, "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    let calls = host.calls().join("|");
    assert!(
        calls.contains(&format!("message {CLIENT} 15 hello all")),
        "{calls}"
    );
    // the fake client is in no guild
    assert!(!calls.contains("guild only"), "{calls}");
    assert!(host.actions().iter().any(|a| matches!(
        a,
        HostAction::Marquee { client: CLIENT, typ: 10, priority: 510, duration: 3000, text, .. } if text == "big news"
    )));
}

#[test]
fn memmed_spell_and_discipline_slot_lookups() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  local c = e.other
  e.self:Say(c:GetHealAmount() .. "/" .. c:GetSpellDamage())
  e.self:Say(table.concat({c:FindMemmedSpellBySlot(0), c:FindMemmedSpellBySlot(1), c:FindMemmedSpellBySlot(99),
    c:FindMemmedSpellBySpellID(202), c:FindMemmedSpellBySpellID(5), c:FindEmptyMemSlot(),
    c:GetDiscSlotBySpellID(5000), c:GetDiscSlotBySpellID(1), c:GetNextAvailableDisciplineSlot()}, ","))
end"#,
    );
    host.add_mob(CLIENT, EntKind::Client, "Pc", [0.0; 4]);
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    assert!(
        host.calls().join("|").contains("31/41")
            && host.calls().join("|").contains("200,0,0,2,-1,1,0,-1,1"),
        "{:?}",
        host.calls()
    );
}

/// `Lua_Mob::DeleteBucket` is void (upstream hands the script nothing) and `GetNextAvailableDisciplineSlot(start)`
/// looks from `start` on (spells.cpp:7194); both were found by the quest differential (DIFF_QUEST.md).
#[test]
fn delete_bucket_returns_nothing_and_the_discipline_slot_search_starts_where_asked() {
    let (q, host, _d) = setup(
        r##"function event_say(e)
  local c = e.other
  e.self:Say(select("#", c:DeleteBucket("k")) .. "/" .. c:GetNextAvailableDisciplineSlot() .. "," ..
    c:GetNextAvailableDisciplineSlot(0) .. "," .. c:GetNextAvailableDisciplineSlot(3) .. "," ..
    c:GetNextAvailableDisciplineSlot(99) .. "," .. c:GetNextAvailableDisciplineSlot(100))
end"##,
    );
    host.add_mob(CLIENT, EntKind::Client, "Pc", [0.0; 4]);
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    // the fake host has one discipline of spell 1 in slot 0, the other slots are empty
    let calls = host.calls().join("|");
    assert!(calls.contains("0/1,1,3,99,-1"), "{calls}");
}

#[test]
fn constant_tables_of_exp_source_inventory_where_and_lock_messages() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  local d = eq.get_entity_list():FindDoor(12)
  e.self:Say(tostring(eq.get_entity_list().valid) .. tostring(eq.get_entity_list().null) .. tostring(d.valid) ..
    tostring(eq.get_entity_list():FindDoor(999).null))
  e.self:Say(table.concat({ExpSource.Quest, ExpSource.Sacrifice, ExpSource.Task, InventoryWhere.Personal,
    InventoryWhere.Cursor, ExpeditionLockMessage.None, ExpeditionLockMessage.Begin, Event.aa_gained,
    Event.aa_exp_gained, Event.read, Event.aa_gain}, ","))
end"#,
    );
    q.event_npc(Event::Say, NPC, None, "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    let want = format!(
        "0,7,6,2,32,0,2,{},{},{},{}",
        Event::AaGain.id(),
        Event::AaExpGain.id(),
        Event::ReadItem.id(),
        Event::AaGain.id()
    );
    assert!(host.calls().join("|").contains(&want), "{:?}", host.calls());
    assert!(
        host.calls().join("|").contains("truefalsetruetrue"),
        "{:?}",
        host.calls()
    );
}

#[test]
fn pet_names_and_max_stats_of_an_npc() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  e.self:Say(table.concat({e.self:GetPetTypeName(), eq.get_pet_type_name(255), eq.get_pet_type_name(9),
    eq.get_pet_command_name(4), eq.get_pet_command_name(99), e.self:GetMaxSTR(), tostring(e.self:IsBlind()), tostring(e.self:IsBot()),
    tostring(e.self:IsOfClientBot()), tostring(e.other:IsOfClientBotMerc())}, ","))
end"#,
    );
    q.event_npc(Event::Say, NPC, None, "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    assert!(
        host.calls()
            .join("|")
            .contains("Target Lock,None,UNKNOWN PET TYPE,Follow Me,UNKNOWN PET COMMAND,0,false,false,false,true"),
        "{:?}",
        host.calls()
    );
}

#[test]
fn get_zone_getters_take_the_zone_slot_and_version() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  e.self:Say(table.concat({eq.get_zone_fog_red(5), eq.get_zone_fog_red(5, 2), eq.get_zone_fog_red(5, 2, 1),
    eq.get_zone_minimum_level(5), eq.get_zone_minimum_level(5, 3), eq.get_zone_note(7), eq.get_zone_sky(5)}, ","))
end"#,
    );
    q.event_npc(Event::Say, NPC, None, "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    assert!(
        host.calls().join("|").contains("500,520,521,50,53,z7,0"),
        "{:?}",
        host.calls()
    );
}

#[test]
fn spell_book_gems_disciplines_and_lockouts_of_the_client() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  local c = e.other
  c:AddExpeditionLockout("E", "B", 60)
  local m = c:GetMemmedSpells()
  e.self:Say(c:MemmedCount() .. " " .. #m .. " " .. m[2] .. " " .. c:FindSpellBookSlotBySpellID(202) .. " "
    .. c:FindSpellBookSlotBySpellID(9) .. " " .. tostring(c:HasSpellScribed(201)) .. " "
    .. c:GetNextAvailableSpellBookSlot() .. " " .. c:GetNextAvailableSpellBookSlot(4) .. " "
    .. tostring(c:HasDisciplineLearned(5000)) .. tostring(c:HasDisciplineLearned(0)))
end"#,
    );
    host.mobs.borrow_mut().insert(
        CLIENT,
        MobInfo {
            kind: Some(EntKind::Client),
            name: "Pc".into(),
            ..Default::default()
        },
    );
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    assert!(
        host.calls()
            .join("|")
            .contains("2 2 202 3 -1 true 2 4 truefalse"),
        "{:?}",
        host.calls()
    );
    assert!(matches!(
        host.actions()[0],
        HostAction::MobOp {
            op: MobOp::AddDzLockout { seconds: 60, .. },
            ..
        }
    ));
}

#[test]
fn mob_timer_methods_pause_resume_and_stop_the_mobs_own_timer() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  e.self:SetTimer("t", 5)
  e.self:PauseTimer("t")
  local a = e.self:IsPausedTimer("t")
  e.self:ResumeTimer("t")
  local b = e.self:IsPausedTimer("t")
  e.self:StopTimer("t")
  e.self:Say(tostring(a) .. " " .. tostring(b))
end"#,
    );
    q.event_npc(Event::Say, NPC, None, "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    assert!(host.calls().join("|").contains("true false"));
}

#[test]
fn zone_name_weather_race_and_clock_functions() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  e.self:Say(eq.get_zone_short_name_by_id(5) .. " " .. eq.get_zone_long_name_by_name("x") .. " "
    .. eq.get_zone_weather() .. " [" .. eq.get_race_name(1) .. "] " .. tostring(eq.clock() > 1e9))
end"#,
    );
    q.event_npc(Event::Say, NPC, None, "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    assert!(host.calls().join("|").contains("UNKNOWN UNKNOWN 0 [] true"));
}

#[test]
fn setters_messages_and_message_group_queue_ops() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  e.self:SetFollowID(12)
  e.self:StopNavigation()
  e.self:SetGender(1)
  e.other:SetEndurance(40)
  e.other:SetBaseGender(1)
  e.other:PlayMP3("a.mp3")
  e.other:SendColoredText(15, "hi")
  e.other:Disconnect()
  eq.get_entity_list():MessageGroup(e.other, false, 15, "group")
end"#,
    );
    host.mobs.borrow_mut().insert(
        CLIENT,
        MobInfo {
            kind: Some(EntKind::Client),
            name: "Pc".into(),
            ..Default::default()
        },
    );
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    let ops: Vec<MobOp> = host
        .actions()
        .into_iter()
        .filter_map(|a| match a {
            HostAction::MobOp { op, .. } => Some(op),
            _ => None,
        })
        .collect();
    assert_eq!(
        ops,
        vec![
            MobOp::SetFollowId(12),
            MobOp::StopNavigation,
            MobOp::SetGender(1),
            MobOp::SetEndurance(40),
            MobOp::SetBaseGender(1),
            MobOp::PlayMp3("a.mp3".into()),
            MobOp::ColoredText {
                color: 15,
                msg: "hi".into()
            },
            MobOp::Disconnect,
        ]
    );
}

#[test]
fn profile_getters_hate_list_group_and_corpse_lookups() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  local c = e.other
  local el = eq.get_entity_list()
  e.self:Say(c:GetEyeColor1() .. c:GetEyeColor2() .. " " .. c:GetBeard() .. " " .. c:GetDrakkinHeritage()
    .. c:GetDrakkinTattoo() .. c:GetDrakkinDetails() .. " " .. c:GetSpentAA() .. " " .. c:GetDeityBitmask()
    .. " " .. c:GetRaceBitmask() .. " " .. tostring(e.self:IsRunning()) .. " " .. c:GetLastName()
    .. " " .. tostring(e.self:IsOnHatelist(c)) .. " " .. el:GetGroupByClient(c):GroupCount()
    .. " " .. tostring(el:GetCorpseByOwner(c):IsNPC()))
end"#,
    );
    host.mobs.borrow_mut().insert(
        CLIENT,
        MobInfo {
            kind: Some(EntKind::Client),
            name: "Pc".into(),
            character_id: 9,
            eyes: [1, 2],
            beard: 3,
            drakkin: [4, 5, 6],
            aa_spent: 70,
            deity_bitmask: 8,
            race_bit: 16,
            lastname: "Smith".into(),
            group_id: 2,
            group_members: vec![CLIENT],
            ..Default::default()
        },
    );
    host.mobs.borrow_mut().insert(
        NPC,
        MobInfo {
            kind: Some(EntKind::Npc),
            running: true,
            hate_list: vec![CLIENT],
            ..Default::default()
        },
    );
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    assert!(
        host.calls()
            .join("|")
            .contains("12 3 456 70 8 16 true Smith true 1 false"),
        "{:?}",
        host.calls()
    );
}

#[test]
fn money_vitals_and_sitting_getters_read_the_snapshot() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  local c = e.other
  e.self:Say(c:GetCopper() .. " " .. c:GetSilver() .. " " .. c:GetGold() .. " " .. c:GetPlatinum() .. " "
    .. c:GetCarriedMoney() .. " " .. c:GetAllMoney() .. " " .. c:GetMaxMana() .. " " .. c:GetMaxEndurance()
    .. " " .. tostring(c:IsSitting()))
end"#,
    );
    host.mobs.borrow_mut().insert(
        CLIENT,
        MobInfo {
            kind: Some(EntKind::Client),
            name: "Pc".into(),
            coin: [1, 2, 3, 4],
            carried_money: 4321,
            all_money: 9999,
            max_mana: 500,
            max_end: 300,
            appearance: 0,
            posture: 1,
            ..Default::default()
        },
    );
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    assert!(
        host.calls()
            .join("|")
            .contains("1 2 3 4 4321 9999 500 300 true")
    );
}

/// Lua mods (`LuaMod`): the mods of `mods/load_order.txt` load in order; each one that defines a hook runs,
/// seeing the hit table the one before it left; the ignore flags add up and the last return value wins. The
/// newer hooks read `ignore_default` / `return_value`. Reloading the quests loads them again.
#[test]
fn lua_mods_run_their_hooks_in_load_order() {
    let (q, host, d) = setup("");
    d.put("mods/load_order.txt", "first.lua\r\nsecond.lua extra\n");
    d.put(
        "mods/first.lua",
        r#"function MeleeMitigation(e)
  e.hit.damage_done = e.hit.damage_done * 2
  e.self:Say("mitigating " .. e.other:GetName())
  return { IgnoreDefault = true, hit = e.hit }
end
function SetEXP(e) return { return_value = e.set_exp + 1, ignore_default = false } end"#,
    );
    d.put(
        "mods/second.lua",
        r#"function MeleeMitigation(e)
  e.hit.damage_done = e.hit.damage_done + 1
  return { IgnoreDefault = false, hit = e.hit }
end
function IsImmuneToSpell(e) return { ignore_default = true, return_value = e.spell_id == 13 } end"#,
    );
    q.set_mods_dir(Some(d.0.join("mods")));
    assert_eq!(
        q.mod_hooks(),
        vec!["MeleeMitigation", "IsImmuneToSpell", "SetEXP"]
    );
    let out = q.mod_hook(
        "MeleeMitigation",
        &[
            ("self", ModVal::Mob(EntRef::npc(7))),
            ("other", ModVal::Mob(EntRef::client(3))),
            (
                "hit",
                ModVal::Table(vec![("damage_done".into(), 10.0), ("skill".into(), 1.0)]),
            ),
        ],
    );
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    assert!(out.ignore_default);
    assert_eq!(out.field("hit", "damage_done"), Some(21.0));
    assert_eq!(out.field("hit", "skill"), Some(1.0));
    assert!(
        host.calls().iter().any(|c| c.contains("say 7 mitigating ")),
        "{:?}",
        host.calls()
    );
    let out = q.mod_hook("SetEXP", &[("set_exp", ModVal::Num(41.0))]);
    assert_eq!((out.ignore_default, out.num()), (false, Some(42.0)));
    let out = q.mod_hook("IsImmuneToSpell", &[("spell_id", ModVal::Num(13.0))]);
    assert_eq!((out.ignore_default, out.flag()), (true, Some(true)));
    // a hook no mod defines changes nothing
    assert_eq!(q.mod_hook("HealDamage", &[]), ModOut::default());
    q.reload_quests(false);
    assert_eq!(q.mod_hooks().len(), 3);
}

#[test]
fn kill_group_by_id_and_look_getters() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  local g = eq.get_entity_list():GetGroupByID(5)
  local none = eq.get_entity_list():GetGroupByID(6)
  e.self:Kill()
  e.self:Say(g:GetID() .. " " .. g:GroupCount() .. " " .. none:GetID() .. " " .. e.other:GetHairColor() .. " "
    .. e.other:GetHairStyle() .. " " .. e.other:GetBeardColor() .. " " .. e.other:GetLuclinFace() .. " " .. g:GetLowestLevel() .. " " .. none:GetLowestLevel())
end"#,
    );
    host.mobs.borrow_mut().insert(
        CLIENT,
        MobInfo {
            kind: Some(EntKind::Client),
            name: "Pc".into(),
            group_id: 5,
            group_members: vec![CLIENT],
            look: [1, 2, 3, 4],
            ..Default::default()
        },
    );
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    assert!(host.calls().join("|").contains("5 1 0 1 2 3 4 0 255"));
    assert!(matches!(
        host.actions()[0],
        HostAction::MobOp {
            op: MobOp::Kill,
            ..
        }
    ));
}

#[test]
fn texture_follow_id_and_expedition_lockout_calls() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  e.self:ChangeTexture(3)
  e.self:Say(e.self:GetTexture() .. " " .. e.self:GetHelmTexture() .. " " .. e.self:GetFollowID()
    .. " " .. tostring(e.other:HasExpeditionLockout("Exp", "Boss")))
end"#,
    );
    host.mobs.borrow_mut().insert(
        NPC,
        MobInfo {
            kind: Some(EntKind::Npc),
            texture: 2,
            helmtexture: 5,
            follow_id: 77,
            ..Default::default()
        },
    );
    host.mobs.borrow_mut().insert(
        CLIENT,
        MobInfo {
            kind: Some(EntKind::Client),
            name: "Pc".into(),
            ..Default::default()
        },
    );
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    assert!(host.calls().join("|").contains("2 5 77 false"));
    assert!(matches!(
        host.actions()[0],
        HostAction::MobOp {
            op: MobOp::ChangeTexture(3),
            ..
        }
    ));
}

#[test]
fn npc_stat_and_resist_getters_read_the_type_values() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  e.self:Say(e.self:GetDEX() .. " " .. e.self:GetINT() .. " " .. e.self:GetMR() .. " " .. e.self:GetDR()
    .. " " .. e.self:GetCHA())
end"#,
    );
    host.mobs.borrow_mut().insert(
        NPC,
        MobInfo {
            kind: Some(EntKind::Npc),
            npc_stats: vec![("dex", 90.0), ("int", 70.0), ("mr", 30.0), ("dr", 12.0)],
            ..Default::default()
        },
    );
    q.event_npc(Event::Say, NPC, None, "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    assert!(host.calls().join("|").contains("90 70 30 12 0"));
}

#[test]
fn merchant_shop_wandering_and_navigation_calls_queue_actions() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  eq.merchant_set_item(8014, 13014, 20)
  eq.merchant_set_item(8014, 13015)
  e.self:MerchantCloseShop()
  e.self:MerchantOpenShop()
  e.self:ResumeWandering()
  e.self:NavigateTo(-782, -1319, -43)
  e.self:RunTo(1, 2, 3)
  e.self:WalkTo(1, 2, 3)
  e.self:Say(e.other:GetClientVersion())
end"#,
    );
    host.mobs.borrow_mut().insert(
        CLIENT,
        MobInfo {
            kind: Some(EntKind::Client),
            name: "Pc".into(),
            ..Default::default()
        },
    );
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    assert!(host.calls().join("|").contains('7'));
    let acts = host.actions();
    assert_eq!(acts.len(), 8, "{acts:?}");
    assert_eq!(
        acts[0],
        HostAction::MerchantSetItem {
            npc_type_id: 8014,
            item_id: 13014,
            quantity: 20
        }
    );
    assert!(matches!(
        acts[1],
        HostAction::MerchantSetItem { quantity: 0, .. }
    ));
    assert!(matches!(
        acts[2],
        HostAction::MobOp {
            op: MobOp::MerchantOpen(false),
            ..
        }
    ));
    assert!(matches!(
        acts[3],
        HostAction::MobOp {
            op: MobOp::MerchantOpen(true),
            ..
        }
    ));
    assert!(matches!(
        acts[4],
        HostAction::MobOp {
            op: MobOp::ResumeWandering,
            ..
        }
    ));
    assert!(matches!(
        acts[5],
        HostAction::MobOp {
            op: MobOp::NavigateTo { run: None, .. },
            ..
        }
    ));
    assert!(matches!(
        acts[6],
        HostAction::MobOp {
            op: MobOp::NavigateTo {
                run: Some(true),
                ..
            },
            ..
        }
    ));
    assert!(matches!(
        acts[7],
        HostAction::MobOp {
            op: MobOp::NavigateTo {
                run: Some(false),
                ..
            },
            ..
        }
    ));
}

#[test]
fn waypoint_getters_read_the_snapshot_and_set_current_wp_queues_an_op() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  e.self:SetCurrentWP(4)
  e.self:Say(e.self:GetWaypointX() .. " " .. e.self:GetWaypointY() .. " " .. e.self:GetWaypointZ()
    .. " " .. e.self:GetWaypointH() .. " " .. e.self:GetWaypointID() .. " " .. e.self:GetWaypointPause())
end"#,
    );
    host.mobs.borrow_mut().insert(
        NPC,
        MobInfo {
            kind: Some(EntKind::Npc),
            cur_wp: [1.0, 2.0, 3.0, 4.0],
            cur_wp_id: 7,
            cur_wp_pause: 30,
            ..Default::default()
        },
    );
    q.event_npc(Event::Say, NPC, None, "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    assert!(host.calls().join("|").contains("1 2 3 4 7 30"));
    assert!(matches!(
        host.actions()[0],
        HostAction::MobOp {
            op: MobOp::SetCurrentWP(4),
            ..
        }
    ));
}

#[test]
fn return_item_cash_reward_guild_id_and_max_skill() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  e.other:ReturnItem(1001, 3)
  e.other:CashReward(1, 2, 3, 4)
  e.self:Say(e.other:GuildID() .. " " .. e.other:MaxSkill(5))
end"#,
    );
    host.mobs.borrow_mut().insert(
        CLIENT,
        MobInfo {
            kind: Some(EntKind::Client),
            name: "Pc".into(),
            guild_id: 9,
            ..Default::default()
        },
    );
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    let calls = host.calls().join("|");
    assert!(calls.contains("summon 3 1001 3"), "{calls}");
    assert!(calls.contains("9 0"), "{calls}");
    assert!(host.actions().contains(&HostAction::CashReward {
        client: CLIENT,
        copper: 1,
        silver: 2,
        gold: 3,
        platinum: 4
    }));
}

#[test]
fn client_save_nuke_item_alt_currency_and_class_calls() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  local c = e.other
  c:Save(1)
  c:NukeItem(19720)
  c:NukeItem(5, 2)
  c:AddAlternateCurrencyValue(4, 10)
  c:SetAlternateCurrencyValue(4, 3)
  c:SetBaseRace(1)
  c:SetDeity(396)
  e.self:Say(tostring(c:RemoveAlternateCurrencyValue(4, 1)) .. " " .. c:GetAlternateCurrencyValue(4)
    .. " " .. tostring(c:HasClassID(3)) .. tostring(c:HasClassID(4)))
end"#,
    );
    host.mobs.borrow_mut().insert(
        CLIENT,
        MobInfo {
            kind: Some(EntKind::Client),
            name: "Pc".into(),
            class: 3,
            ..Default::default()
        },
    );
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    // no saved balance (the fake host answers nothing): a removal is refused
    assert!(host.calls().join("|").contains("false 0 truefalse"));
    let ops: Vec<MobOp> = host
        .actions()
        .into_iter()
        .filter_map(|a| match a {
            HostAction::MobOp { op, .. } => Some(op),
            _ => None,
        })
        .collect();
    assert_eq!(
        ops,
        vec![
            MobOp::ClientSave,
            MobOp::NukeItem {
                item_id: 19720,
                wh: 0xFF
            },
            MobOp::NukeItem { item_id: 5, wh: 2 },
            MobOp::AltCurrencyAdd {
                currency: 4,
                amount: 10
            },
            MobOp::AltCurrencySet {
                currency: 4,
                value: 3
            },
            MobOp::SetBaseRace(1),
            MobOp::SetDeity(396),
        ]
    );
}

#[test]
fn race_gender_and_spell_fade_calls_queue_ops_and_owner_id_reads_the_snapshot() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  e.self:ChangeRace(126)
  e.self:ChangeGender(1)
  e.self:BuffFadeBySpellID(200)
  e.self:Say(e.self:GetOwnerID() .. " " .. e.self:GetBaseGender())
end"#,
    );
    host.mobs.borrow_mut().insert(
        NPC,
        MobInfo {
            kind: Some(EntKind::Npc),
            owner: 77,
            gender: 2,
            base_gender: 2,
            ..Default::default()
        },
    );
    q.event_npc(Event::Say, NPC, None, "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    assert!(host.calls().join("|").contains("77 2"));
    let ops: Vec<MobOp> = host
        .actions()
        .into_iter()
        .filter_map(|a| match a {
            HostAction::MobOp { op, .. } => Some(op),
            _ => None,
        })
        .collect();
    assert_eq!(
        ops,
        vec![
            MobOp::ChangeRace(126),
            MobOp::ChangeGender(1),
            MobOp::BuffFadeBySpell(200)
        ]
    );
}

#[test]
fn cross_zone_and_world_wide_functions_queue_one_packet_each() {
    use crate::cz_api::{CzMsg, CzWhat, CzWho};
    let (q, host, _d) = setup(
        r#"function event_spawn(e)
  eq.cross_zone_message_player_by_name(15, "Bob", "hi")
  eq.cross_zone_signal_client_by_char_id(101, 7)
  eq.cross_zone_signal_npc_by_npctype_id(55, 8)
  eq.cross_zone_update_activity_by_group_id(3, 1000, 2, 4)
  eq.cross_zone_move_player_by_guild_id(9, "bazaar", 1, 2, 3)
  eq.world_wide_signal_client(5, 10, 200)
  eq.world_wide_marquee(1, 2, 3, 4, 5, "boom")
  eq.cross_zone_nothing(1)
end"#,
    );
    q.event_npc(Event::Spawn, NPC, None, "", 0, &[]);
    let got: Vec<CzMsg> = host
        .actions()
        .into_iter()
        .filter_map(|a| match a {
            HostAction::CrossZone(m) => Some(m),
            _ => None,
        })
        .collect();
    assert_eq!(got.len(), 7);
    assert_eq!(
        got[0],
        CzMsg {
            who: CzWho::Name("Bob".into()),
            what: CzWhat::Message {
                typ: 15,
                text: "hi".into()
            }
        }
    );
    assert_eq!(got[1].who, CzWho::Character(101));
    assert_eq!(got[2].who, CzWho::Npc(55));
    assert_eq!(got[3].who, CzWho::Group(3));
    assert!(matches!(
        got[3].what,
        CzWhat::Task {
            sub: 1,
            task: 1000,
            sub_id: 2,
            count: 4,
            ..
        }
    ));
    assert_eq!(got[4].who, CzWho::Guild(9));
    assert_eq!(got[5].who, CzWho::Status { min: 10, max: 200 });
    assert!(matches!(got[6].what, CzWhat::Marquee { duration: 5, .. }));
}

#[test]
fn discord_send_and_spawn_from_spawn2_queue_their_host_actions() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  eq.discord_send("ooc", "All hail")
  eq.spawn_from_spawn2(1234)
end"#,
    );
    host.add_mob(CLIENT, EntKind::Client, "Pc", [0.0; 4]);
    host.add_mob(NPC, EntKind::Npc, "Guard", [0.0; 4]);
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    use HostAction as A;
    assert_eq!(
        host.actions(),
        vec![
            A::DiscordSend {
                webhook: "ooc".into(),
                message: "All hail".into()
            },
            A::SpawnFromSpawn2 { spawn2_id: 1234 },
        ]
    );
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

#[test]
fn start_stop_spawn_timers_conditions_quest_say_and_groups() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  eq.start(20)
  eq.stop()
  eq.update_spawn_timer(2623, 1000)
  eq.set_time(300, 5, false)
  eq.remove_title(77)
  eq.check_name_filter("Bobby")
  eq.spawn_condition("qeynos2", 0, 3, 1)
  e.self:QuestSay(e.other, "hello", {speak_mode = 2, message_type = 12})
  local g = e.other:GetGroup()
  local m = g:GetMember(1)
  e.self:Say(g:GetID() .. "," .. g:GroupCount() .. "," .. m:GetName() .. "," .. tostring(g:IsGroupMember(e.other)) .. "," .. tostring(g:GetMember(2):GetID()) .. "," .. #e.other:GetRaidOrGroupOrSelf() .. "," .. e.other:GetRaidOrGroupOrSelf(true)[2]:GetID() .. "," .. #e.other:GetInventorySlots() .. "," .. e.other:GetInventorySlots()[35])
  e.self:Say(tostring(e.self:GetGroup()))
end"#,
    );
    host.mobs.borrow_mut().insert(
        CLIENT,
        MobInfo {
            kind: Some(EntKind::Client),
            name: "Pc".into(),
            group_id: 9,
            group_members: vec![CLIENT, 4, 0],
            ..Default::default()
        },
    );
    host.add_mob(4, EntKind::Client, "Friend", [0.0; 4]);
    host.add_mob(NPC, EntKind::Npc, "Guard", [0.0; 4]);
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    // (GetGroup on an NPC is the luabind "nil value" error: the script stops there)
    use HostAction as A;
    assert_eq!(
        host.actions(),
        vec![
            A::MobOp {
                id: 7,
                op: MobOp::AssignWaypoints(20)
            },
            A::MobOp {
                id: 7,
                op: MobOp::StopWandering
            },
            A::UpdateSpawnTimer {
                spawn2_id: 2623,
                ms: 1000
            },
            A::SetTime {
                hour: 44,
                minute: 5,
                update_world: false
            },
            A::MobOp {
                id: 3,
                op: MobOp::Set {
                    key: "RemoveTitle",
                    args: [77.0, 0.0, 0.0, 0.0]
                }
            },
            A::SpawnCondition {
                zone: "qeynos2".into(),
                instance: 0,
                condition: 3,
                value: 1
            },
            A::QuestSay {
                npc: 7,
                client: 3,
                text: "hello".into(),
                speak_mode: 2,
                journal_mode: 0,
                language: 0,
                msg_type: 12
            },
        ]
    );
    assert!(
        host.calls()[0].contains("9,3,mob4,true,0,2,4,7460,4010"),
        "{:?}",
        host.calls()
    );
}

#[test]
fn send_illusion_packet_reads_its_table() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  e.self:SendIllusionPacket({race = 128, gender = 1, texture = 5, size = 7.5, hairstyle = 2})
  e.self:SendIllusionPacket()
end"#,
    );
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    assert_eq!(
        host.actions(),
        vec![HostAction::Illusion {
            id: 7,
            args: crate::IllusionArgs {
                race: Some(128),
                gender: Some(1),
                texture: Some(5),
                size: Some(7.5),
                hairstyle: Some(2),
                ..Default::default()
            }
        }]
    );
}

#[test]
fn follow_and_stop_follow_reach_the_host() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  eq.follow(e.other:GetID())
  eq.follow(55, 20)
  eq.stop_follow()
end"#,
    );
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    use HostAction as A;
    let op = |op| A::MobOp { id: 7, op };
    assert_eq!(
        host.actions(),
        vec![
            op(MobOp::Follow {
                target: 3,
                distance: 10
            }),
            op(MobOp::Follow {
                target: 55,
                distance: 20
            }),
            op(MobOp::StopFollow),
        ]
    );
}

#[test]
fn expansion_checks_zone_time_target_global_and_attack_npc_type() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  e.self:Say(tostring(eq.is_dragons_of_norrath_enabled()) .. tostring(eq.is_classic_enabled()) ..
    tostring(eq.is_current_expansion_the_serpents_spine()) .. tostring(eq.is_current_expansion_classic()))
  local t = eq.get_zone_time()
  e.self:Say(t.zone_hour .. ":" .. t.zone_minute .. ":" .. t.zone_time)
  eq.target_global("g", 5, "M5", 100, 200, 2)
  eq.attack_npc_type(555)
  eq.attack_npc_type(999)
end"#,
    );
    host.add_mob(9, EntKind::Npc, "Victim", [0.0; 4]);
    host.mobs.borrow_mut().get_mut(&9).unwrap().npc_type_id = 555;
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    let c = host.calls();
    // the fake host has no Expansion rule: everything is on (EXPANSION_ALL), none is the current
    assert!(c[0].contains("truetruefalsefalse"), "{c:?}");
    assert!(c[1].contains("0:0:0"), "{c:?}");
    assert!(
        host.data_log
            .borrow()
            .iter()
            .any(|l| l.contains("GlobalSet")
                && l.contains("npc_id: 100")
                && l.contains("char_id: 200"))
    );
    assert!(
        host.actions()
            .contains(&HostAction::Attack { npc: 7, target: 9 })
    );
    assert!(
        c.iter()
            .any(|l| l.contains("I am unable to locate NPC type 999")),
        "{c:?}"
    );
}

#[test]
fn zone_graveyard_calls_ask_the_graveyard_row() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  local z = eq.get_zone()
  e.self:Say(tostring(z:HasGraveyard()) .. z:GetGraveyardZoneID() .. "," .. z:GetGraveyardX() .. z:GetGraveyardHeading())
end"#,
    );
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    assert!(
        host.data_log
            .borrow()
            .iter()
            .any(|l| l.contains("graveyard"))
    );
    assert!(
        host.calls().join("|").contains("false0,00"),
        "{:?}",
        host.calls()
    );
}

#[test]
fn expedition_lockout_calls() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  local c = e.other
  c:AddExpeditionLockoutDuration("Exp", "Boss", 30, "uu")
  c:RemoveExpeditionLockout("Exp", "Add")
  c:RemoveAllExpeditionLockouts()
  c:RemoveAllExpeditionLockouts("Two")
  eq.add_expedition_lockout_by_char_id(9, "Exp", "Boss", 100, "u")
  eq.add_expedition_lockout_all_clients("Exp", "Boss", 50)
  eq.remove_expedition_lockout_by_char_id(9, "Exp", "Boss")
  eq.remove_all_expedition_lockouts_by_char_id(9)
  eq.remove_all_expedition_lockouts_by_char_id(9, "Two")
  local all, one = c:GetExpeditionLockouts(), c:GetExpeditionLockouts("Exp")
  local by = eq.get_expedition_lockout_by_char_id(9, "Exp", "Boss")
  local many = eq.get_expedition_lockouts_by_char_id(9)
  local ex = eq.get_expedition_lockouts_by_char_id(9, "Two")
  e.self:Say(all.Exp.Boss .. "," .. one.Add .. "," .. c:GetLockoutExpeditionUUID("Exp", "Boss") .. "," ..
    by.remaining .. by.uuid .. "," .. many.Two.X.remaining .. many.Exp.Boss.uuid .. "," .. ex.X.remaining)
end"#,
    );
    host.mobs.borrow_mut().insert(
        CLIENT,
        MobInfo {
            kind: Some(EntKind::Client),
            character_id: 3,
            ..Default::default()
        },
    );
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    let ops: Vec<_> = host
        .actions()
        .into_iter()
        .filter_map(|a| match a {
            HostAction::DzLockoutOp {
                character,
                kind,
                expedition,
                event,
                seconds,
                uuid,
            } => Some((character, kind, expedition, event, seconds, uuid)),
            _ => None,
        })
        .collect();
    let s = |x: &str| x.to_string();
    assert_eq!(
        ops,
        vec![
            (3, 1, s("Exp"), s("Boss"), 30, s("uu")),
            (3, 2, s("Exp"), s("Add"), 0, s("")),
            (3, 3, s(""), s(""), 0, s("")),
            (3, 3, s("Two"), s(""), 0, s("")),
            (9, 0, s("Exp"), s("Boss"), 100, s("u")),
            (0, 4, s("Exp"), s("Boss"), 50, s("")),
            (9, 2, s("Exp"), s("Boss"), 0, s("")),
            (9, 3, s(""), s(""), 0, s("")),
            (9, 3, s("Two"), s(""), 0, s("")),
        ]
    );
    assert!(
        host.calls()
            .join("|")
            .contains("say 7 300,60,u3,300u9,5u9,5"),
        "{:?}",
        host.calls()
    );
}

#[test]
fn client_ldon_aa_and_platinum_calls() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  local c = e.other
  c:AddLDoNWin(1) c:AddLDoNLoss(2) c:RemoveLDoNWin(3) c:RemoveLDoNLoss(4) c:SetLDoNPoints(5, 60)
  c:SetAAEXPPercentage(30)
  e.self:Say(tostring(c:RemoveAAPoints(4)) .. tostring(c:TakePlatinum(5)) .. c:GetAAEXPPercentage())
end"#,
    );
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    let sets: Vec<_> = host
        .actions()
        .into_iter()
        .filter_map(|a| match a {
            HostAction::MobOp {
                op: crate::MobOp::Set { key, args },
                ..
            } => Some((key, args[0] as i64, args[1] as i64)),
            _ => None,
        })
        .collect();
    assert_eq!(
        sets,
        vec![
            ("AddLDoNWin", 1, 0),
            ("AddLDoNLoss", 2, 0),
            ("RemoveLDoNWin", 3, 0),
            ("RemoveLDoNLoss", 4, 0),
            ("SetLDoNPoints", 5, 60),
            ("SetAAEXPPercentage", 30, 0),
        ]
    );
    // the fake host has no AA points and no platinum: both are refused
    assert!(
        host.calls().join("|").contains("falsefalse0"),
        "{:?}",
        host.calls()
    );
}

#[test]
fn eq_world_calls_of_the_initiator_and_zone() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  eq.marquee(4, "Hi")
  eq.marquee(5, 600, 1, 2, 3, "Long")
  eq.zone("qeynos2")
  eq.zone_group("qeynos")
  eq.zone_raid("qeynos3")
  eq.whisper("psst")
  eq.rain(2)
  eq.snow(1)
  eq.set_sky(7)
end"#,
    );
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    let acts = host.actions();
    let marquees: Vec<_> = acts
        .iter()
        .filter_map(|a| match a {
            HostAction::Marquee {
                typ,
                priority,
                fade_in,
                fade_out,
                duration,
                text,
                ..
            } => Some((
                *typ,
                *priority,
                *fade_in,
                *fade_out,
                *duration,
                text.clone(),
            )),
            _ => None,
        })
        .collect();
    assert_eq!(
        marquees,
        vec![
            (4, 510, 0, 3000, 3000, "Hi".to_string()),
            (5, 600, 1, 2, 3, "Long".to_string())
        ]
    );
    let scopes: Vec<_> = acts
        .iter()
        .filter_map(|a| match a {
            HostAction::Act {
                id,
                op: crate::ActOp::MoveZone { zone, scope, .. },
            } => Some((*id, zone.clone(), *scope)),
            _ => None,
        })
        .collect();
    assert_eq!(
        scopes,
        vec![
            (CLIENT, "qeynos2".to_string(), 0),
            (CLIENT, "qeynos".to_string(), 1),
            (CLIENT, "qeynos3".to_string(), 2)
        ]
    );
    let zone_sets: Vec<_> = acts
        .iter()
        .filter_map(|a| match a {
            HostAction::ZoneSet { key, value } => Some((*key, *value)),
            _ => None,
        })
        .collect();
    assert_eq!(zone_sets, vec![("rain", 2), ("rain", 1), ("sky", 7)]);
    assert!(
        host.calls()
            .iter()
            .any(|c| c.contains(&format!("message {CLIENT} 315 Guard Bob whispers, 'psst'"))),
        "{:?}",
        host.calls()
    );
}

#[test]
fn mob_wear_tint_haste_and_pet_state_calls() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  local m = e.self
  m:SetExtraHaste(5)
  m:SetExtraHaste(6, false)
  m:SendWearChange(2)
  m:SetSlotTint(1, 2, 3, 4)
  m:SetPetOrder(1)
  m:SetPetType(5)
  m:Say(m:GetRunspeed() .. "," .. m:GetWalkspeed() .. tostring(m:IsBerserk()) .. tostring(m:IsTargeted()))
end"#,
    );
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    let sets: Vec<_> = host
        .actions()
        .into_iter()
        .filter_map(|a| match a {
            HostAction::MobOp {
                op: crate::MobOp::Set { key, args },
                ..
            } => Some((key, args.map(|a| a as i64))),
            _ => None,
        })
        .collect();
    assert_eq!(
        sets,
        vec![
            ("SetExtraHaste", [5, 1, 0, 0]),
            ("SetExtraHaste", [6, 0, 0, 0]),
            ("SendWearChange", [2, 0, 0, 0]),
            ("SetSlotTint", [1, 2, 3, 4]),
            ("SetPetOrder", [1, 0, 0, 0]),
            ("SetPetType", [5, 0, 0, 0]),
        ]
    );
}

#[test]
fn loot_added_event_gets_the_item_and_its_augments() {
    let (q, host, _d) = setup(
        r#"function event_loot_added(e)
  e.self:Say(e.item_id .. "," .. e.item_name .. "," .. e.item_charges .. "," .. e.augment_one .. e.augment_six .. "," .. e.item:Name())
end"#,
    );
    let it = ItemInfo {
        id: 1001,
        charges: 3,
        name: "Rusty Sword".into(),
        stackable: false,
        ext: None,
    };
    q.event_npc_loot_added(NPC, &it, [11, 0, 0, 0, 0, 66]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    assert!(
        host.calls()
            .iter()
            .any(|c| c.contains("1001,Rusty Sword,3,1166,Item1001")),
        "{:?}",
        host.calls()
    );
}

#[test]
fn eq_small_lookups() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  e.self:Say(eq.convert_money_to_string({platinum = 1500, gold = 2, copper = 3}) .. "|" ..
    eq.convert_money_to_string({silver = 5}) .. "|" .. eq.convert_money_to_string({}) .. "|" ..
    eq.convert_money_to_string({platinum = 1, gold = 1}) .. "|" .. eq.get_item_comment(5) .. "|" ..
    eq.get_item_lore(5) .. "|" .. eq.get_zone_id_by_long_name("North Qeynos") .. "|" ..
    eq.get_zone_short_name_by_long_name("North Qeynos") .. "|" .. eq.get_currency_id(7) .. "|" ..
    eq.get_player_corpse_count_by_zone_id(3, 2) .. tostring(eq.is_content_flag_enabled("x")) ..
    tostring(eq.is_disc_tome(1)) .. eq.get_zone_uptime() .. eq.count_item(9) .. tostring(eq.is_summon_pet_spell(1)))
end"#,
    );
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    let c = host.calls().join("|");
    assert!(
        c.contains("1,500 platinum, 2 gold, and 3 copper|5 silver||1 platinum and 1 gold|INVALID ITEM ID IN GETITEMCOMMENT|INVALID ITEM ID IN GETITEMLORE|"),
        "{c}"
    );
}

#[test]
fn account_calls_go_through_the_database() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  local c = e.other
  c:SetAccountFlag("vip", "gold")
  c:ClearAccountFlag("old")
  e.self:Say(c:GetAccountFlag("vip") .. "|" .. #c:GetAccountFlags() .. "|" .. c:GetAccountAge() .. "|" ..
    c:GetAutoLoginCharacterName() .. tostring(c:SetAutoLoginCharacterName()) ..
    tostring(eq.set_auto_login_character_name_by_account_id(5, "Bo")) .. eq.get_auto_login_character_name_by_account_id(5))
end"#,
    );
    host.mobs.borrow_mut().insert(
        CLIENT,
        MobInfo {
            kind: Some(EntKind::Client),
            account_id: 5,
            name: "Zed".into(),
            ..Default::default()
        },
    );
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    let d = host.data_log.borrow().join("|");
    assert!(
        d.contains("acct_flag_set") && d.contains("vip") && d.contains("acct_flag_clear"),
        "{d}"
    );
    // the default character name is this character's clean name
    assert!(
        d.contains("acct_auto_login_set") && d.contains("name: \"Zed\""),
        "{d}"
    );
}

#[test]
fn peq_zone_flag_calls() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  local c = e.other
  c:SetPEQZoneFlag(5)
  c:ClearPEQZoneFlag(6)
  c:LoadZoneFlags()
  c:LoadPEQZoneFlags()
  c:SendPEQZoneFlagInfo(c)
  c:SendZoneFlagInfo(c)
  e.self:Say(tostring(c:HasPEQZoneFlag(5)) .. #c:GetPEQZoneFlags())
end"#,
    );
    host.mobs.borrow_mut().insert(
        CLIENT,
        MobInfo {
            kind: Some(EntKind::Client),
            character_id: 3,
            ..Default::default()
        },
    );
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    let d = host.data_log.borrow().join("|");
    assert!(
        d.contains("peq_flag_set") && d.contains("peq_flag_clear"),
        "{d}"
    );
    let keys: Vec<_> = host
        .actions()
        .into_iter()
        .filter_map(|a| match a {
            HostAction::MobOp {
                op: crate::MobOp::Set { key, args },
                ..
            } => Some((key, args[0] as u32)),
            _ => None,
        })
        .collect();
    assert_eq!(
        keys,
        vec![
            ("LoadZoneFlags", 0),
            ("SendPEQZoneFlagInfo", CLIENT),
            ("SendZoneFlagInfo", CLIENT)
        ]
    );
}

#[test]
fn exp_modifier_calls() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  local c = e.other
  c:SetEXPModifier(1.5)
  c:SetAAEXPModifier(5, 2.5)
  c:SetEXPModifier(5, 2.5, 3)
  eq.set_exp_modifier_by_char_id(3, 10, 0.5)
  eq.set_aa_exp_modifier_by_char_id(3, 10, 0.25, 2)
  e.self:Say(c:GetEXPModifier() .. "," .. c:GetAAEXPModifier(5) .. "," .. eq.get_exp_modifier_by_char_id(3, 5, 1))
end"#,
    );
    host.mobs.borrow_mut().insert(
        CLIENT,
        MobInfo {
            kind: Some(EntKind::Client),
            character_id: 3,
            ..Default::default()
        },
    );
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    use crate::ExpModScope::*;
    let sets: Vec<_> = host
        .actions()
        .into_iter()
        .filter_map(|a| match a {
            HostAction::ExpModifierSet {
                character,
                zone,
                version,
                value,
                aa,
                scope,
            } => Some((character, zone, version, value, aa, scope)),
            _ => None,
        })
        .collect();
    assert_eq!(
        sets,
        vec![
            (3, 0, -1, 1.5, false, Loaded),
            (3, 5, -1, 2.5, true, Client),
            (3, 5, 3, 2.5, false, Client),
            (3, 10, -1, 0.5, false, Row),
            (3, 10, 2, 0.25, true, Row),
        ]
    );
    // the fake host answers none of the reads: 1.0
    assert!(
        host.calls().join("|").contains("say 7 1,1,1"),
        "{:?}",
        host.calls()
    );
}

#[test]
fn recipe_calls_read_the_database() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  local c = e.other
  local ids = eq.get_recipe_success_item_ids(5)
  e.self:Say(eq.get_recipe_name(5) .. "," .. #ids .. ids[2] .. "," .. #eq.get_recipe_container_item_ids(5) .. "," ..
    eq.get_recipe_fail_count(5, 7) .. "," .. eq.get_recipe_component_count(5, 1) .. "," ..
    eq.get_recipe_made_count(5) .. tostring(eq.has_recipe_learned(5)) .. "," .. c:GetRecipeMadeCount(5) ..
    tostring(c:HasRecipeLearned(5)) .. tostring(eq.enable_recipe(5)) .. tostring(eq.disable_recipe(5)))
end"#,
    );
    host.mobs.borrow_mut().insert(
        CLIENT,
        MobInfo {
            kind: Some(EntKind::Client),
            character_id: 3,
            ..Default::default()
        },
    );
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    let c = host.calls();
    assert!(
        c.iter()
            .any(|l| l.contains("R5,212,2,107,101,4true,4truefalsefalse")),
        "{c:?}"
    );
}

#[test]
fn client_cooldown_calls_go_to_the_zone() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  local c = e.other
  c:SetItemCooldown(77, 30)
  c:ResetItemCooldown(77)
  c:ResetDisciplineTimer(2)
  c:ResetAllDisciplineTimers()
  c:ResetCastbarCooldownBySlot(-1)
  c:ResetAllCastbarCooldowns()
  c:ResetCastbarCooldownBySpellID(200)
  e.self:Say(c:GetItemCooldown(77) .. "," .. c:GetDisciplineTimer(2))
end"#,
    );
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    let keys: Vec<_> = host
        .actions()
        .into_iter()
        .filter_map(|a| match a {
            HostAction::MobOp {
                op: crate::MobOp::Set { key, args },
                ..
            } => Some((key, args[0] as i64, args[1] as i64)),
            _ => None,
        })
        .collect();
    assert_eq!(
        keys,
        vec![
            ("SetItemCooldown", 77, 30),
            ("ResetItemCooldown", 77, 0),
            ("ResetDisciplineTimer", 2, 0),
            ("ResetAllDisciplineTimers", 0, 0),
            ("ResetCastbarCooldownBySlot", -1, 0),
            ("ResetAllCastbarCooldowns", 0, 0),
            ("ResetCastbarCooldownBySpellID", 200, 0),
        ]
    );
}

#[test]
fn a_client_flings_even_with_the_bot_registration_of_the_method() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  e.other:Fling(10, 1, 2, 3)
end"#,
    );
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    assert!(host.actions().iter().any(|a| matches!(
        a,
        HostAction::MobOp {
            id: CLIENT,
            op: crate::MobOp::Fling { value, .. },
        } if *value == 10.0
    )));
}

#[test]
fn key_ring_list_get_remove_clear() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  local c = e.other
  c:KeyRingList()
  e.self:Say(table.concat(c:GetKeyRing(), ",") .. tostring(c:KeyRingRemove(7)) .. tostring(c:KeyRingClear()))
end"#,
    );
    host.mobs.borrow_mut().insert(
        CLIENT,
        MobInfo {
            kind: Some(EntKind::Client),
            character_id: 3,
            ..Default::default()
        },
    );
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    let c = host.calls();
    assert!(
        c.contains(&format!("message {CLIENT} 4 Keys on Keyring:")),
        "{c:?}"
    );
    assert!(c.contains(&format!("message {CLIENT} 4 Item11")), "{c:?}");
    assert!(c.iter().any(|l| l.contains("7,11truetrue")), "{c:?}");
}

#[test]
fn client_items_skills_flags_aa_points_and_key_ring() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  local c = e.other
  c:SetZoneFlag(5)
  c:ClearZoneFlag(6)
  c:AddAAPoints(3)
  c:AddItem({item_id = 1001, charges = 2, augment_two = 77, attuned = true})
  c:AddItem({item_id = 1002, charges = 1, slot_id = 23})
  e.self:Say(tostring(c:HasItemEquippedByID(1001)) .. tostring(c:HasItemEquippedByID(5)) .. "," ..
    c:GetItemIDAt(2) .. "," .. c:GetItemIDAt(3) .. "," .. c:GetAugmentIDAt(2, 1) .. "," ..
    table.concat(c:GetAugmentIDsBySlotID(2), ":") .. "," .. #c:GetAugmentIDsBySlotID(3) .. "," ..
    c:GetSkill(8) .. "," .. c:GetRawSkill(8) .. "," .. c:GetLanguageSkill(1) .. "," .. c:GetDeity() .. "," ..
    tostring(c:HasZoneFlag(5)) .. tostring(c:HasZoneFlag(9)) .. tostring(c:IsGrouped()) .. "," .. c:GetClientVersionBit() ..
    tostring(c:KeyRingCheck(11)) .. tostring(c:KeyRingAdd(12)))
end"#,
    );
    let mut skills = vec![0u32; 100];
    skills[8] = 150;
    host.mobs.borrow_mut().insert(
        CLIENT,
        MobInfo {
            kind: Some(EntKind::Client),
            name: "Pc".into(),
            character_id: 55,
            slot_items: vec![(2, 1001, [0, 77, 0, 0, 0, 0])],
            equipped: vec![1001],
            skills,
            languages: vec![0, 99],
            zone_flags: vec![5],
            deity: 207,
            ..Default::default()
        },
    );
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    let c = host.calls();
    assert!(
        c[0].contains("truefalse,1001,-1,77,0:77:0:0:0:0,0,150,150,99,207,truefalsefalse,64"),
        "{c:?}"
    );
    use HostAction as A;
    let a = host.actions();
    assert_eq!(
        a[0],
        A::ZoneFlag {
            client: 3,
            zone: 5,
            set: true
        }
    );
    assert_eq!(
        a[1],
        A::ZoneFlag {
            client: 3,
            zone: 6,
            set: false
        }
    );
    assert_eq!(
        a[2],
        A::AddAaPoints {
            client: 3,
            points: 3
        }
    );
    assert_eq!(
        a[3],
        A::AddItem {
            client: 3,
            item_id: 1001,
            charges: 2,
            augments: [0, 77, 0, 0, 0, 0],
            attuned: true,
            slot: 33
        }
    );
    assert!(matches!(
        &a[4],
        A::AddItem {
            slot: 23,
            item_id: 1002,
            ..
        }
    ));
    let d = host.data_log.borrow();
    assert!(
        d.iter()
            .any(|l| l.contains("KeyRingCheck") && l.contains("item_id: 11"))
    );
    assert!(
        d.iter()
            .any(|l| l.contains("KeyRingAdd") && l.contains("item_id: 12"))
    );
}

#[test]
fn mob_signal_heading_buffs_camera_grid_pause_roambox_and_char_lookup() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  e.self:Signal(5)
  e.other:Signal(6)
  e.self:SetGrid(12)
  e.self:PauseWandering(0)
  e.self:AI_SetRoambox(40, 10, -10, 20, -20)
  e.self:AI_SetRoambox(40, 10, -10, 20, -20, 3000, 500)
  e.self:BuffFadeAll()
  e.self:CameraEffect(500, 2.5)
  e.self:CameraEffect(100, 1, e.other)
  e.self:Say(tostring(e.other:FindBuff(100)) .. tostring(e.other:FindBuff(100, 8)) .. tostring(e.other:FindBuff(100, 9)) ..
    tostring(e.other:FindBuff(7)) .. "," .. e.self:CalculateHeadingToTarget(1, 2) .. "," ..
    eq.get_entity_list():GetClientByCharID(55):GetName())
end"#,
    );
    host.mobs.borrow_mut().insert(
        CLIENT,
        MobInfo {
            kind: Some(EntKind::Client),
            name: "Pc".into(),
            character_id: 55,
            buffs: vec![(100, 8)],
            ..Default::default()
        },
    );
    host.add_mob(NPC, EntKind::Npc, "Guard", [0.0; 4]);
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    use HostAction as A;
    let op = |op| A::MobOp { id: 7, op };
    assert_eq!(
        host.actions(),
        vec![
            A::SignalNpc { npc: 7, signal: 5 },
            A::SignalClient {
                client: 3,
                signal: 6
            },
            op(MobOp::SetGrid(12)),
            op(MobOp::PauseWandering(0)),
            op(MobOp::SetRoambox {
                distance: 40.0,
                max_x: 10.0,
                min_x: -10.0,
                max_y: 20.0,
                min_y: -20.0,
                delay: 2500,
                min_delay: 1000
            }),
            op(MobOp::SetRoambox {
                distance: 40.0,
                max_x: 10.0,
                min_x: -10.0,
                max_y: 20.0,
                min_y: -20.0,
                delay: 3000,
                min_delay: 500
            }),
            op(MobOp::BuffFadeAll),
            A::CameraEffect {
                client: None,
                duration: 500,
                intensity: 2.5
            },
            A::CameraEffect {
                client: Some(3),
                duration: 100,
                intensity: 1.0
            },
        ]
    );
    let c = host.calls();
    assert!(c[0].contains("truetruefalsefalse,0,mob3"), "{c:?}");
}

#[test]
fn spell_finished_special_abilities_targetable_delete_item_spawn2_and_task_by_character() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  e.self:Say(tostring(e.self:SpellFinished(2000, e.other)) .. tostring(e.self:SpellFinished(1, e.other)) .. tostring(e.self:SpellFinished(2000)))
  e.self:ProcessSpecialAbilities("1,1^6,1")
  e.self:SetTargetable(false)
  e.other:DeleteItemInInventory(23, 1, true)
  e.other:DeleteItemInInventory(24)
  eq.enable_spawn2(77)
  eq.disable_spawn2(78)
  eq.update_task_activity(55, 9, 2, 1)
  eq.update_task_activity(56, 9, 2, 1)
  e.self:Say(e.other:GetClassBitmask() .. "," .. e.self:GetClassBitmask())
end"#,
    );
    host.mobs.borrow_mut().insert(
        CLIENT,
        MobInfo {
            kind: Some(EntKind::Client),
            name: "Pc".into(),
            character_id: 55,
            class: 12,
            ..Default::default()
        },
    );
    host.add_mob(NPC, EntKind::Npc, "Guard", [0.0; 4]);
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    use HostAction as A;
    let a = host.actions();
    assert_eq!(
        a[0],
        A::SpellFinished {
            caster: 7,
            target: 3,
            spell: 2000,
            resist_adjust: 0,
            is_proc: false,
            slot: 22,
            mana_used: 0
        }
    );
    assert_eq!(
        a[1],
        A::MobOp {
            id: 7,
            op: MobOp::ProcessSpecialAbilities("1,1^6,1".into())
        }
    );
    assert_eq!(
        a[2],
        A::MobOp {
            id: 7,
            op: MobOp::SetTargetable(false)
        }
    );
    assert_eq!(
        a[3],
        A::DeleteItem {
            client: 3,
            slot: 23,
            quantity: 1,
            update_client: true
        }
    );
    assert_eq!(
        a[4],
        A::DeleteItem {
            client: 3,
            slot: 24,
            quantity: 0,
            update_client: false
        }
    );
    assert_eq!(
        a[5],
        A::Spawn2Enabled {
            spawn2_id: 77,
            enabled: true
        }
    );
    assert_eq!(
        a[6],
        A::Spawn2Enabled {
            spawn2_id: 78,
            enabled: false
        }
    );
    assert_eq!(
        a[7],
        A::TaskActivity {
            client: 3,
            task_id: 9,
            activity_id: 2,
            count: 1
        }
    );
    assert_eq!(a.len(), 8, "{a:?}");
    let c = host.calls();
    assert!(c[0].contains("truefalsefalse"), "{c:?}");
    assert!(c[1].contains("2048,0"), "{c:?}");
}

#[test]
fn spawn_points_by_id_and_charmed() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  local s = eq.get_entity_list():GetSpawnByID(36831)
  s:Repop(5)
  s:Repop()
  s:Depop()
  s:Reset()
  s:ForceDespawn()
  s:Enable()
  s:Disable()
  e.self:Say(s:GetID() .. tostring(e.self:Charmed()) .. tostring(s.valid) .. tostring(s.null) .. tostring(eq.get_entity_list():GetSpawnByID(9).valid))
end"#,
    );
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    use crate::SpawnOp as S;
    let ops: Vec<S> = host
        .actions()
        .into_iter()
        .map(|a| match a {
            HostAction::SpawnOp {
                spawn2_id: 36831,
                op,
            } => op,
            other => panic!("{other:?}"),
        })
        .collect();
    assert_eq!(
        ops,
        vec![
            S::Repop(5),
            S::Repop(0),
            S::Depop,
            S::Reset,
            S::ForceDespawn,
            S::Enable(true),
            S::Enable(false)
        ]
    );
    assert!(
        host.calls()[0].contains("36831falsefalsetruetrue"),
        "{:?}",
        host.calls()
    );
}

#[test]
fn casting_appearance_npc_stats_and_send_sound() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  e.other:SendSound()
  e.self:Say(tostring(e.self:IsCasting()) .. e.self:GetAppearance() .. "," .. e.self:GetNPCStat("AC") .. "," .. e.self:GetNPCStat("nope"))
end"#,
    );
    host.mobs.borrow_mut().insert(
        NPC,
        MobInfo {
            kind: Some(EntKind::Npc),
            name: "Guard".into(),
            casting: true,
            appearance: 1,
            posture: 1,
            npc_stats: vec![("ac", 120.0)],
            ..Default::default()
        },
    );
    host.add_mob(CLIENT, EntKind::Client, "Pc", [0.0; 4]);
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    assert_eq!(host.actions(), vec![HostAction::SendSound { client: 3 }]);
    assert!(
        host.calls()[0].contains("true1,120,0"),
        "{:?}",
        host.calls()
    );
}

#[test]
fn a_resumed_npc_reports_it_and_spawns_nothing() {
    let (q, host, _d) = setup(
        r#"function event_spawn(e)
  local n = eq.spawn2(1001, 0, 0, 1, 2, 3, 4)
  e.self:Say(tostring(e.self:IsResumedFromZoneSuspend()) .. tostring(n.valid))
end"#,
    );
    host.add_mob(NPC, EntKind::Npc, "Guard", [0.0; 4]);
    host.mobs
        .borrow_mut()
        .get_mut(&NPC)
        .unwrap()
        .resumed_from_suspend = true;
    q.event_npc(Event::Spawn, NPC, None, "", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    assert!(
        !host
            .actions()
            .iter()
            .any(|a| matches!(a, HostAction::Spawn { .. })),
        "{:?}",
        host.actions()
    );
    assert!(host.calls()[0].contains("truefalse"), "{:?}", host.calls());
}

#[test]
fn stop_all_timers_does_not_hold_the_state_borrow() {
    // it panicked with "RefCell already borrowed" (the zone sweep found it in acrylia)
    let (q, host, _d) = setup(
        r#"function event_spawn(e)
  eq.set_timer("a", 1000)
  eq.set_timer("b", 2000)
  eq.stop_all_timers()
  e.self:Say(tostring(eq.has_timer("a")))
end"#,
    );
    q.event_npc(Event::Spawn, NPC, None, "", 0, &[]);
    assert!(q.mob_timers(NPC).is_empty());
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    let _ = host;
}

#[test]
fn npc_add_item_set_heading_fly_mode() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  e.self:AddItem(1001, 3, true)
  e.self:SetHeading(128)
  e.self:SetFlyMode(1)
  e.self:Say(tostring(e.self:IsResumedFromZoneSuspend()) .. #eq.get_characters_in_instance(5))
end"#,
    );
    host.add_mob(NPC, EntKind::Npc, "Guard", [0.0; 4]);
    host.add_mob(CLIENT, EntKind::Client, "Pc", [0.0; 4]);
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    let a = host.actions();
    assert_eq!(a.len(), 3, "{a:?}");
    assert!(matches!(
        a[0],
        HostAction::NpcAddItem {
            item_id: 1001,
            charges: 3,
            equip: true,
            ..
        }
    ));
    assert!(host.calls()[0].contains("false0"), "{:?}", host.calls());
}

#[test]
fn add_item_charges_do_not_wrap() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  e.other:AddItem({item_id = 5, charges = 65536})
end"#,
    );
    host.add_mob(NPC, EntKind::Npc, "Guard", [0.0; 4]);
    host.add_mob(CLIENT, EntKind::Client, "Pc", [0.0; 4]);
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    assert!(matches!(
        host.actions()[0],
        HostAction::AddItem {
            charges: i16::MAX,
            ..
        }
    ));
}

/// The NPC loot calls of the quests in the server's quests dir (`e.self:AddItem(id, charges)`,
/// `npc:AddItem(id, 0, true)`, `spawns[i]:CastToNPC():AddItem(...)`) and the rest of the NPC loot methods.
#[test]
fn npc_loot_methods_reach_the_host() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  e.self:AddItem(60200, 1)
  e.self:AddItem(30149, 0, true)
  e.self:AddItem(5, 3, false, 11, 12)
  e.other:CastToClient()
  e.self:CastToNPC():AddItem(54083, 1)
  e.self:AddItem(0, 1)
  e.self:AddItem("x", -4)
  e.self:AddLootTable()
  e.self:AddLootTable(77)
  e.self:RemoveItem(60200)
  e.self:RemoveItem(5, 2, 9)
  e.self:ClearLootItems()
  e.self:AddLootCash(1, 2, 3, 4)
  e.self:RemoveLootCash()
  e.self:Say(e.self:CountLoot() .. "," .. e.self:GetLoottableID() .. "," ..
    e.self:GetLootItemIDBySlot(4) .. "," .. e.self:GetFirstLootSlotByItemID(5) .. "," ..
    e.self:GetFirstLootSlotByItemID(404) .. "," .. table.concat(e.self:GetLootList().entries, "+") .. "," ..
    tostring(e.self:HasItem(5)) .. "," ..
    tostring(e.self:HasItem(404)) .. "," .. e.self:CountItem(60200) .. "," .. e.self:CountItem(5))
end"#,
    );
    host.mobs.borrow_mut().insert(
        NPC,
        MobInfo {
            kind: Some(EntKind::Npc),
            name: "an_npc".into(),
            loot: vec![(60200, 3), (5, 4), (60200, 5)],
            loot_charges: vec![0, 1, 20],
            loottable_id: 321,
            ..Default::default()
        },
    );
    host.mobs.borrow_mut().insert(
        CLIENT,
        MobInfo {
            kind: Some(EntKind::Client),
            name: "Pc".into(),
            ..Default::default()
        },
    );
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    assert!(
        host.calls()[0].contains("3,321,5,4,0,60200+5,true,false,21,1"),
        "{:?}",
        host.calls()
    );
    use HostAction as A;
    let a = host.actions();
    let n = NPC;
    assert_eq!(
        a[0],
        A::NpcAddItem {
            npc: n,
            item_id: 60200,
            charges: 1,
            equip: true,
            augments: [0; 6]
        }
    );
    assert_eq!(
        a[1],
        A::NpcAddItem {
            npc: n,
            item_id: 30149,
            charges: 0,
            equip: true,
            augments: [0; 6]
        }
    );
    assert_eq!(
        a[2],
        A::NpcAddItem {
            npc: n,
            item_id: 5,
            charges: 3,
            equip: false,
            augments: [11, 12, 0, 0, 0, 0]
        }
    );
    assert_eq!(
        a[3],
        A::NpcAddItem {
            npc: n,
            item_id: 54083,
            charges: 1,
            equip: true,
            augments: [0; 6]
        }
    );
    // an item id of 0 or a text is nothing to add
    assert_eq!(
        a[4],
        A::NpcAddLootTable {
            npc: n,
            table: None
        }
    );
    assert_eq!(
        a[5],
        A::NpcAddLootTable {
            npc: n,
            table: Some(77)
        }
    );
    assert_eq!(
        a[6],
        A::NpcRemoveItem {
            npc: n,
            item_id: 60200,
            quantity: 0,
            slot: 0
        }
    );
    assert_eq!(
        a[7],
        A::NpcRemoveItem {
            npc: n,
            item_id: 5,
            quantity: 2,
            slot: 9
        }
    );
    assert_eq!(a[8], A::NpcClearLoot { npc: n });
    assert_eq!(
        a[9],
        A::NpcLootCash {
            npc: n,
            copper: 1,
            silver: 2,
            gold: 3,
            platinum: 4
        }
    );
    assert_eq!(
        a[10],
        A::NpcLootCash {
            npc: n,
            copper: 0,
            silver: 0,
            gold: 0,
            platinum: 0
        }
    );
    assert_eq!(a.len(), 11);
}

// ---- spell scripts (QuestParserCollection::SpellHasQuestSub / EventSpell, handle_spell_event) -------

#[test]
fn item_scripts_discovery_scale_calc_and_fields() {
    let d = Dir::new();
    // the zone's items dir wins over global; the script name is the charm file or the id
    d.put(
        "testzone/items/CHRMTest.lua",
        r#"function event_scale_calc(e)
  e.self:SetScale(0.5)
  e.owner:Message(1, "calc " .. e.self:GetID() .. " " .. e.self:GetExp())
end
function event_equip_item(e) e.owner:Message(2, "equip " .. e.slot_id) return 4 end"#,
    );
    d.put(
        "global/items/CHRMTest.lua",
        "function event_scale_calc(e) e.owner:Message(9, 'global') end",
    );
    d.put(
        "global/items/default.lua",
        "function event_item_enter_zone(e) e.self:AddExp(7) e.owner:Message(3, 'enter ' .. e.self:GetExp()) end",
    );
    let (q, host) = engine(&d);
    host.add_mob(CLIENT, EntKind::Client, "Pc", [0.0; 4]);
    let item = ItemInfo {
        id: 1234,
        name: "Charm".into(),
        ..Default::default()
    };
    assert_eq!(Event::ScaleCalc.id(), 35);
    assert_eq!(Event::ItemEnterZone.id(), 36);
    assert!(q.item_has_sub(1234, "CHRMTest", Event::ScaleCalc));
    assert!(!q.item_has_sub(1234, "CHRMTest", Event::ItemClick));
    // a second instance of the item id uses the status cached for the id
    let (ret, exp) = q.event_item(
        Event::ScaleCalc,
        Some(EntRef::client(CLIENT)),
        &item,
        "CHRMTest",
        "",
        0,
        100,
        None,
    );
    assert_eq!((ret, exp), (0, 5000));
    assert_eq!(host.calls(), vec!["message 3 1 calc 1234 5000"]);
    host.calls.borrow_mut().clear();
    let (ret, _) = q.event_item(
        Event::EquipItem,
        Some(EntRef::client(CLIENT)),
        &item,
        "CHRMTest",
        "",
        13,
        100,
        None,
    );
    assert_eq!(ret, 4);
    assert_eq!(host.calls(), vec!["message 3 2 equip 13"]);
    host.calls.borrow_mut().clear();
    // another item with no script of its own name: default.lua
    assert!(q.item_has_sub(99, "99", Event::ItemEnterZone));
    let other = ItemInfo {
        id: 99,
        ..Default::default()
    };
    let (_, exp) = q.event_item(
        Event::ItemEnterZone,
        Some(EntRef::client(CLIENT)),
        &other,
        "99",
        "",
        0,
        5,
        None,
    );
    assert_eq!(exp, 12);
    assert_eq!(host.calls(), vec!["message 3 3 enter 12"]);
}

#[test]
fn player_events_with_item_and_recipe_fields() {
    let d = Dir::new();
    d.put(
        "testzone/player.lua",
        r#"function event_combine_success(e) e.self:Message(1, "ok " .. e.recipe_id .. " " .. e.recipe_name) end
function event_combine_validate(e)
  e.self:Message(2, e.recipe_id .. " " .. e.validate_type .. " " .. e.zone_id .. " " .. e.tradeskill_id)
  return 1
end
function event_player_pickup(e) e.self:Message(3, "pick " .. e.item:GetID() .. " " .. e.item:GetName()) end
function event_fish_success(e) e.self:Message(4, "fish " .. e.item:GetID()) end
function event_zone(e) e.self:Message(5, e.from_zone_id .. " " .. e.zone_id .. " " .. e.instance_version) end
function event_level_up(e) e.self:Message(6, "up " .. e.levels_gained) end
function event_memorize_spell(e) e.self:Message(11, e.slot_id .. " " .. e.spell_id .. " " .. e.spell:ID()) end
function event_level_down(e) e.self:Message(12, "down " .. e.levels_lost) end
function event_exp_gain(e) e.self:Message(13, "exp " .. e.exp_gained) end
function event_connect(e) e.self:Message(7, e.last_login .. " " .. e.seconds_since_last_login .. " " .. tostring(e.is_first_login)) end
function event_skill_up(e) e.self:Message(8, e.skill_id .. " " .. e.skill_value .. " " .. e.skill_max .. " " .. e.is_tradeskill) end
function event_language_skill_up(e) e.self:Message(9, e.skill_id .. " " .. e.skill_value .. " " .. e.skill_max) end
function event_consider(e) e.self:Message(10, e.entity_id .. " " .. tostring(e.other:IsNPC())) return 1 end"#,
    );
    let (q, host) = engine(&d);
    host.add_mob(CLIENT, EntKind::Client, "Pc", [0.0; 4]);
    q.event_player_ex(Event::CombineSuccess, CLIENT, "Frying Pan", 77, None, None);
    let r = q.event_player_ex(
        Event::CombineValidate,
        CLIENT,
        "check_zone 202",
        77,
        None,
        None,
    );
    assert_eq!(r, 1);
    let it = ItemInfo {
        id: 55,
        name: "Rock".into(),
        ..Default::default()
    };
    q.event_player_ex(Event::PlayerPickup, CLIENT, "55", 9, Some(&it), None);
    q.event_player_ex(Event::FishSuccess, CLIENT, "", 55, Some(&it), None);
    q.event_player_ex(Event::Zone, CLIENT, "1 0 0 2 0 0", 0, None, None);
    q.event_player_ex(Event::LevelUp, CLIENT, "2", 0, None, None);
    q.event_player_ex(Event::Connect, CLIENT, "1000 50 1", 0, None, None);
    q.event_player_ex(Event::MemorizeSpell, CLIENT, "3 2000", 0, None, None);
    q.event_player_ex(Event::LevelDown, CLIENT, "1", 0, None, None);
    q.event_player_ex(Event::ExpGain, CLIENT, "500", 0, None, None);
    q.event_player_ex(Event::SkillUp, CLIENT, "7 12 200 0", 0, None, None);
    q.event_player_ex(Event::LanguageSkillUp, CLIENT, "3 5 100", 0, None, None);
    let r = q.event_player_ex(
        Event::Consider,
        CLIENT,
        "7",
        0,
        None,
        Some(EntRef::npc(NPC)),
    );
    assert_eq!(r, 1);
    assert_eq!(
        host.calls(),
        vec![
            format!("message {CLIENT} 1 ok 77 Frying Pan"),
            format!("message {CLIENT} 2 77 check_zone 202 -1"),
            format!("message {CLIENT} 3 pick 55 Rock"),
            format!("message {CLIENT} 4 fish 55"),
            format!("message {CLIENT} 5 1 2 0"),
            format!("message {CLIENT} 6 up 2"),
            format!("message {CLIENT} 7 1000 50 true"),
            format!("message {CLIENT} 11 3 2000 2000"),
            format!("message {CLIENT} 12 down 1"),
            format!("message {CLIENT} 13 exp 500"),
            format!("message {CLIENT} 8 7 12 200 0"),
            format!("message {CLIENT} 9 3 5 100"),
            format!("message {CLIENT} 10 7 true"),
        ]
    );
    assert!(q.errors().is_empty(), "{:?}", q.errors());
}

#[test]
fn spell_scripts_discovery_fields_returns_and_encounters() {
    let d = Dir::new();
    // the zone's spells dir wins over global; default.lua answers for any other spell
    d.put(
        "testzone/spells/2000.lua",
        r#"function event_spell_effect(e)
  e.target:Message(1, table.concat({tostring(e.self.valid), e.self:ID(), e.spell_id, e.caster_id,
    e.tics_remaining, e.caster_level, e.buff_slot, e.spell:ID(), tostring(e.target:IsClient())}, " "))
  return 1
end
function event_spell_fade(e) e.target:Message(2, "fade " .. e.buff_slot) end"#,
    );
    d.put(
        "global/spells/2000.lua",
        "function event_spell_effect(e) e.target:Message(9, 'global') end",
    );
    d.put(
        "global/spells/default.lua",
        "function event_spell_buff_tic(e) e.target:Message(3, 'tic ' .. e.spell_id .. ' ' .. tostring(e.self.valid)) end",
    );
    d.put(
        "global/encounters/watch.lua",
        r#"function event_encounter_load(e)
  eq.register_spell_event(Event.spell_effect, -1, function(ev) ev.target:Message(4, "enc " .. ev.spell_id) return 6 end)
end"#,
    );
    let (q, host) = engine(&d);
    host.add_mob(CLIENT, EntKind::Client, "Pc", [0.0; 4]);
    host.add_mob(NPC, EntKind::Npc, "Guard", [0.0; 4]);
    assert_eq!(
        (
            Event::SpellEffectNpc.lua_event(),
            Event::SpellEffectClient.lua_event()
        ),
        (Event::SpellEffectClient, Event::SpellEffectClient)
    );
    assert!(q.spell_has_sub(2000, Event::SpellEffectClient));
    assert!(q.spell_has_sub(2000, Event::SpellEffectNpc));
    assert!(!q.spell_has_sub(2000, Event::SpellEffectBuffTicClient));
    assert!(
        q.spell_has_sub(77, Event::SpellEffectBuffTicNpc),
        "default.lua"
    );
    assert!(!q.spell_has_sub(77, Event::SpellFade));
    let r = q.event_spell(
        Event::SpellEffectClient,
        Some(EntRef::client(CLIENT)),
        2000,
        "9 12 45 3",
    );
    assert_eq!(r, 1);
    assert_eq!(
        host.calls(),
        vec!["message 3 1 true 2000 2000 9 12 45 3 2000 true"]
    );
    host.calls.borrow_mut().clear();
    // an NPC target, a non-buff landing (slot -2), a missing caster
    q.event_spell(
        Event::SpellEffectNpc,
        Some(EntRef::npc(NPC)),
        2000,
        "0 0 0 -2",
    );
    q.event_spell(Event::SpellFade, Some(EntRef::npc(NPC)), 2000, "9 0 45 4");
    q.event_spell(
        Event::SpellEffectBuffTicClient,
        Some(EntRef::client(CLIENT)),
        77,
        "9 3 45 1",
    );
    assert_eq!(
        host.calls(),
        vec![
            "message 7 1 true 2000 2000 0 0 0 -2 2000 false",
            "message 7 2 fade 4",
            "message 3 3 tic 77 false",
        ]
    );
    host.calls.borrow_mut().clear();
    // an encounter handler for spell -1 runs first; the script's non-zero return still wins
    q.load_encounter("watch", None);
    assert!(q.spell_has_sub(55, Event::SpellEffectClient));
    assert!(
        !q.spell_has_sub(55, Event::SpellEffectNpc),
        "HasEncounterSub compares the raw event id"
    );
    assert_eq!(
        q.event_spell(
            Event::SpellEffectClient,
            Some(EntRef::client(CLIENT)),
            55,
            ""
        ),
        6
    );
    assert_eq!(
        q.event_spell(
            Event::SpellEffectClient,
            Some(EntRef::client(CLIENT)),
            2000,
            ""
        ),
        1
    );
    assert_eq!(
        host.calls(),
        vec![
            "message 3 4 enc 55",
            "message 3 4 enc 2000",
            "message 3 1 true 2000 2000 0 0 0 0 2000 true",
        ]
    );
}

#[test]
fn inventory_binds_popup_marquee_zone_store_and_null_group() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  local c = e.other
  local g = c:GetGroup()
  e.self:Say(table.concat({tostring(g.valid), tostring(g.null), g:GroupCount(), tostring(c.valid),
    tostring(e.other:GetTarget().valid), c:GetInventory():HasItem(17899, 1, 2),
    c:GetInventory():HasItem(5), c:GetBindX(), c:GetBindZoneID(), c:GetBindHeading(1),
    eq.get_zone_id_by_name("bazaar"), eq.get_zone_long_name_by_id(151),
    eq.get_zone_safe_x(151), eq.get_zone_safe_heading(151, 2)}, ","))
  c:Popup("T", "body", 58240, 2, 30)
  c:SendMarqueeMessage(13, "hi")
  c:Marquee(1, 2, 3, 4, 5, "m")
end"#,
    );
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    assert_eq!(
        host.calls(),
        vec!["say 7 false,true,0,true,false,-1,-1,0,0,0,0,UNKNOWN,0,0 None"]
    );
    assert_eq!(
        host.actions(),
        vec![
            HostAction::Popup {
                client: CLIENT,
                title: "T".into(),
                text: "body".into(),
                popup_id: 58240,
                negative_id: 2,
                buttons: 30,
                duration: 0,
                button_names: None,
                sound_controls: 0,
            },
            HostAction::Marquee {
                client: CLIENT,
                typ: 13,
                priority: 510,
                fade_in: 0,
                fade_out: 3000,
                duration: 3000,
                text: "hi".into(),
            },
            HostAction::Marquee {
                client: CLIENT,
                typ: 1,
                priority: 2,
                fade_in: 3,
                fade_out: 4,
                duration: 5,
                text: "m".into(),
            },
        ]
    );
}

#[test]
fn admin_feigned_set_race_set_texture_and_npc_wandering_calls() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  e.self:Say(e.other:Admin() .. "," .. tostring(e.other:GetFeigned()) .. "," .. e.self:GetHateListCount())
  e.self:SetRace(126)
  e.self:SetTexture(1)
  e.self:AssignWaypoints(12)
  e.self:StopWandering()
end"#,
    );
    host.mobs.borrow_mut().insert(
        CLIENT,
        MobInfo {
            kind: Some(EntKind::Client),
            name: "Pc".into(),
            admin: 80,
            feigned: true,
            ..Default::default()
        },
    );
    host.add_mob(NPC, EntKind::Npc, "Guard", [0.0; 4]);
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    use HostAction as A;
    let a = host.actions();
    let ops: Vec<_> = a
        .iter()
        .filter_map(|x| match x {
            A::MobOp { op, .. } => Some(op.clone()),
            _ => None,
        })
        .collect();
    assert_eq!(
        ops,
        vec![
            MobOp::SetRace(126),
            MobOp::SetTexture(1),
            MobOp::AssignWaypoints(12),
            MobOp::StopWandering
        ]
    );
    assert!(
        host.calls().iter().any(|s| s.contains("80,true,0")),
        "{:?}",
        host.calls()
    );
}

// ---- the downstream Lua extension -----------------------------------------------------------------

#[test]
fn lua_extension_adds_eq_functions_and_class_methods() {
    let d = Dir::new();
    d.put(
        "testzone/Guard-Bob.lua",
        r#"function event_say(e)
  eq.ext_double(21)
  e.other:ExtMark("a", "b")
  e.self:Say(tostring(eq.ext_sum(2, 3)))
end"#,
    );
    let host = Rc::new(Fake::default());
    host.add_mob(7, EntKind::Npc, "Guard_Bob00", [0.0; 4]);
    host.add_mob(3, EntKind::Client, "Tester", [0.0; 4]);
    let ext: LuaExtension = std::sync::Arc::new(|lua, host| {
        let eq: Table = lua.globals().get("eq").unwrap();
        let h = host.clone();
        eq.set(
            "ext_double",
            lua.create_function(move |_, n: i64| {
                h.act(HostAction::Custom {
                    name: "double".into(),
                    id: 0,
                    args: vec![(n * 2).to_string()],
                });
                Ok(())
            })
            .unwrap(),
        )
        .unwrap();
        eq.set(
            "ext_sum",
            lua.create_function(|_, (a, b): (i64, i64)| Ok(a + b))
                .unwrap(),
        )
        .unwrap();
        let client: Table = lua.globals().get("Client").unwrap();
        let h = host.clone();
        client
            .set(
                "ExtMark",
                lua.create_function(move |_, (me, a, b): (mlua::AnyUserData, String, String)| {
                    let id = entity_ref(&me).map_or(0, |r| r.id);
                    h.act(HostAction::Custom {
                        name: "mark".into(),
                        id,
                        args: vec![a, b],
                    });
                    Ok(())
                })
                .unwrap(),
            )
            .unwrap();
    });
    let q = QuestEngine::with_extension(
        host.clone(),
        QuestPaths {
            quest_dirs: vec![d.0.clone()],
            lua_module_dirs: vec![],
        },
        Some(ext),
    );
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    assert_eq!(
        host.actions(),
        vec![
            HostAction::Custom {
                name: "double".into(),
                id: 0,
                args: vec!["42".into()]
            },
            HostAction::Custom {
                name: "mark".into(),
                id: CLIENT,
                args: vec!["a".into(), "b".into()]
            },
        ]
    );
    assert_eq!(host.calls(), vec!["say 7 5 None"]);
    // a reloaded state gets the extension again
    q.reload_quests(false);
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
}

#[test]
fn quest_globals_are_scoped_like_setglobal() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  eq.set_global("a", "mine", 0, "F")     -- this npc type, this character, this zone
  eq.set_global("b", 5, 7, "M10")        -- everyone everywhere
  eq.set_global("c", "x", 9, "F")        -- bad options: the defaults
  e.self:Say(eq.get_qglobals(e.self, e.other).a .. " " .. eq.get_qglobals().b .. " " ..
    tostring(eq.get_qglobals().a) .. " " .. tostring(eq.get_qglobals(e.other).a) .. " " ..
    eq.get_qglobals(e.self, e.other).z)
  eq.delete_global("a")
  e.self:Say(tostring(eq.get_qglobals(e.self, e.other).a))
end
function event_spawn(e)
  eq.set_global("d", "1", 0, "F")        -- no client: char id is minus the npc type
end"#,
    );
    {
        let mut m = host.mobs.borrow_mut();
        m.get_mut(&NPC).unwrap().npc_type_id = 1234;
        m.get_mut(&CLIENT).unwrap().character_id = 555;
    }
    // the same name at three levels: the zone's row wins, then the character's, then the npc's
    host.qglobals.borrow_mut().extend([
        ("z".to_string(), "zone".to_string(), 0, 0, 77),
        ("z".to_string(), "npc".to_string(), 1234, 555, 77),
        ("z".to_string(), "char".to_string(), 0, 555, 0),
    ]);
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "hi", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    assert_eq!(
        host.calls(),
        vec!["say 7 mine 5 nil nil zone None", "say 7 nil None",]
    );
    q.event_npc(Event::Spawn, NPC, None, "", 0, &[]);
    let rows = host.qglobals.borrow().clone();
    assert!(
        rows.contains(&("b".into(), "5".into(), 0, 0, 0)),
        "{rows:?}"
    );
    assert!(
        rows.contains(&("c".into(), "x".into(), 1234, 555, 77)),
        "{rows:?}"
    );
    assert!(
        rows.contains(&("d".into(), "1".into(), 1234, -1234, 77)),
        "{rows:?}"
    );
    assert!(!rows.iter().any(|r| r.0 == "a"), "{rows:?}");
}

/// `QuestManager::spawn2` makes the NPC at once in the C++: the entity list finds it by the id the script holds
/// (a death script that spawns a marker NPC and takes it back by `GetNPCByID(spawned:GetID())` to set its entity variables).
#[test]
fn an_npc_spawned_in_the_event_is_found_by_its_id_in_that_event() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  local list = eq.get_entity_list()
  if e.message == "later" then
    -- the next event: what the first one spawned is the zone's to list now, not reserved any more
    e.self:Say(tostring(list:IsMobSpawnedByNpcTypeID(8)) .. " " .. eq.count_spawned_npcs({8}) .. " " .. tostring(list:GetNPCByNPCTypeID(8).valid))
    return
  end
  local a = eq.spawn2(8, 0, 0, 1, 2, 3, 4)
  local n = list:GetNPCByID(a:GetID())
  local m = list:GetMobID(a:GetID())
  local g = list:GetMob(a:GetID())
  e.self:Say(tostring(n.valid) .. " " .. n:GetID() .. " " .. tostring(m.valid) .. " " .. tostring(list:GetNPCByID(5555).valid)
    .. " " .. tostring(g.valid))
  e.self:Say(tostring(list:IsMobSpawnedByNpcTypeID(8)) .. " " .. eq.count_spawned_npcs({8}) .. " " .. tostring(eq.is_npc_spawned({8})))
  e.self:Say(tostring(list:GetNPCByNPCTypeID(8).valid) .. " " .. tostring(list:GetMobByNpcTypeID(8):GetID()))
  n:Say("found")
end"#,
    );
    host.next_spawn.set(900);
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "hi", 0, &[]);
    q.event_npc(
        Event::Say,
        NPC,
        Some(EntRef::client(CLIENT)),
        "later",
        0,
        &[],
    );
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    assert_eq!(
        host.calls(),
        vec![
            "say 7 true 900 true false true None",
            "say 7 true 1 true None",
            "say 7 true 900 None",
            "say 900 found None",
            "say 7 false 0 false None"
        ]
    );
}

#[test]
fn spawn2_hands_back_the_reserved_npc_and_walks_the_grid() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  local a = eq.spawn2(8, 12, 0, 1, 2, 3, 4)
  local b = eq.unique_spawn(9, -3, 0, 5, 6, 7, 8)
  local c = eq.unique_spawn(200, 4, 0, 0, 0, 0, 0)
  e.self:Say(a:GetID() .. " " .. tostring(a:IsNPC()) .. " " .. b:GetID() .. " " .. c:GetName())
  a:Say("new")
end"#,
    );
    host.next_spawn.set(900);
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "hi", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    assert_eq!(
        host.actions(),
        vec![
            HostAction::Spawn {
                npc_type: 8,
                pos: [1.0, 2.0, 3.0, 4.0],
                unique: false,
                grid: 12,
                id: Some(900)
            },
            // unique_spawn walks only a positive grid
            HostAction::Spawn {
                npc_type: 9,
                pos: [5.0, 6.0, 7.0, 8.0],
                unique: true,
                grid: 0,
                id: Some(901)
            },
        ]
    );
    // the NPC of type 200 that is there is handed back, nothing is spawned; what the script tells
    // the new NPC goes to its id
    assert_eq!(
        host.calls(),
        vec!["say 7 900 true 901 mob8 None", "say 900 new None"]
    );
}

/// `QuestManager::spawn2` / `unique_spawn` for a type `LoadNPCTypesData` does not give: nil, nothing spawned.
/// Before, the call answered nil and still queued the spawn.
#[test]
fn a_refused_spawn_is_nil_and_not_queued() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  e.self:Say(tostring(eq.spawn2(404, 0, 0, 1, 2, 3, 4).valid) .. tostring(eq.unique_spawn(404, 0, 0, 1, 2, 3, 4).valid))
end"#,
    );
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "hi", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    assert_eq!(host.actions(), vec![]);
    assert_eq!(host.calls(), vec!["say 7 falsefalse None"]);
}

#[test]
fn inventory_augments_faction_and_corpse_items_reach_the_host() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  local inv = e.other:GetInventory()
  local it = inv:GetItem(13)
  local none = inv:GetItem(14)
  local bagged = inv:GetItem(23, 2)
  e.self:Say(it:GetID() .. " " .. tostring(none.valid) .. " " .. tostring(bagged.valid)
    .. " " .. tostring(it:GetAugment(0).valid) .. " " .. it:GetAugment(1):GetID()
    .. " " .. tostring(none:GetAugment(1).valid)
    .. " " .. e.other:GetFactionLevel(555, 0, 1, 2, 3, 77, e.self)
    .. " " .. e.other:GetFactionLevel(555, 0, 1, 2, 3, 77, nil)
    .. " " .. tostring(e.other:HasItemOnCorpse(300)) .. " " .. tostring(e.other:HasItemOnCorpse(301))
    .. " " .. inv:GetSlotByItemInst(it) .. ":" .. inv:GetSlotByItemInst(none) .. ":" .. inv:GetSlotByItemInst(nil))
end"#,
    );
    host.mobs
        .borrow_mut()
        .get_mut(&CLIENT)
        .unwrap()
        .character_id = 555;
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "hi", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    let calls = host.calls();
    assert!(
        calls.contains(&"item_at 3 23 Some(2)".to_string()),
        "{calls:?}"
    );
    assert!(
        calls.contains(
            &"faction 3 FactionArgs { char_id: 555, race: 1, class: 2, deity: 3, faction: 77, npc: Some(7) }"
                .to_string()
        ),
        "{calls:?}"
    );
    assert!(
        calls.iter().any(|c| c.ends_with("npc: None }")),
        "{calls:?}"
    );
    assert_eq!(
        calls.last().unwrap(),
        "say 7 100 false false false 300 false 3 3 true false 13:-1:-1 None"
    );
    let d = host.data_log.borrow();
    assert!(
        d.iter()
            .any(|l| l == "ItemOnCorpse { char_id: 555, item_id: 300 }"),
        "{d:?}"
    );
}

#[test]
fn inventory_and_faction_calls_are_client_only() {
    let (q, _host, _d) = setup(
        r#"function event_say(e)
  e.self:GetFactionLevel(1, 0, 1, 1, 1, 1, nil)
end"#,
    );
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "hi", 0, &[]);
    assert!(
        q.errors().iter().any(|e| e.contains("GetFactionLevel")),
        "{:?}",
        q.errors()
    );
}

#[test]
fn class_constructors_make_null_objects_and_set_ooc_regen_exists() {
    let (q, host, _d) = setup(
        r#"local c = Client()
function event_say(e)
  e.self:SetOOCRegen(5)
  e.self:Say(tostring(c:IsClient()) .. tostring(NPC().valid))
end"#,
    );
    host.add_mob(NPC, EntKind::Npc, "Guard", [0.0; 4]);
    q.event_npc(Event::Say, NPC, None, "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    let set = host.actions().iter().any(|a| {
        matches!(a, HostAction::MobOp { op: crate::MobOp::Set { key: "SetOOCRegen", args }, .. } if args[0] == 5.0)
    });
    assert!(set, "{:?}", host.actions());
    assert!(host.calls()[0].contains("false"), "{:?}", host.calls());
}

#[test]
fn a_corpse_answers_its_npc_type_id() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  local c = eq.get_entity_list():GetCorpseByID(9)
  e.self:Say("type " .. c:GetNPCTypeID())
end"#,
    );
    host.add_mob(9, EntKind::Corpse, "a_rat`s_corpse", [0.0; 4]);
    host.add_mob(NPC, EntKind::Npc, "Guard", [0.0; 4]);
    q.event_npc(Event::Say, NPC, None, "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    assert!(host.calls()[0].contains("type 555"), "{:?}", host.calls());
}

#[test]
fn special_ability_table_and_list_entries_iterate() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  local n = 0
  for c in eq.get_entity_list():GetClientList().entries do n = n + 1 end
  e.self:Say(SpecialAbility.immune_melee .. "," .. n)
  e.self:SetRace(5)
  e.self:SetInvul(true)
  e.self:GotoBind()
  e.self:SetTimer("t", 2)
end"#,
    );
    host.add_mob(NPC, EntKind::Npc, "Guard", [0.0; 4]);
    q.event_npc(Event::Say, NPC, None, "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    assert!(host.calls()[0].contains("19,1"), "{:?}", host.calls());
}

#[test]
fn min_max_dmg_pseudo_root_and_item_scale() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  e.self:SetPseudoRoot(true)
  e.self:Say(e.self:GetMinDMG() .. "-" .. e.self:GetMaxDMG())
end"#,
    );
    host.mobs.borrow_mut().insert(
        NPC,
        MobInfo {
            kind: Some(EntKind::Npc),
            name: "Guard".into(),
            npc_stats: vec![("min_hit", 5.0), ("max_hit", 40.0)],
            ..Default::default()
        },
    );
    q.event_npc(Event::Say, NPC, None, "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    assert!(host.calls()[0].contains("5-40"), "{:?}", host.calls());
}

#[test]
fn raid_object_counts_members_and_groups() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  local r = e.other:GetRaid()
  e.self:Say(tostring(r.valid) .. r:RaidCount() .. r:GroupCount(1) .. r:GetGroup("Bob") .. tostring(e.other:IsRaidGrouped()) .. tostring(r:GetMember(0):IsClient()))
end"#,
    );
    host.add_mob(NPC, EntKind::Npc, "Guard", [0.0; 4]);
    host.mobs.borrow_mut().insert(
        CLIENT,
        MobInfo {
            kind: Some(EntKind::Client),
            name: "Pc".into(),
            raid_id: 4,
            raid_members: vec![("Pc".into(), CLIENT, 1), ("Bob".into(), 0, 1)],
            ..Default::default()
        },
    );
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    assert!(
        host.calls()[0].contains("true221true"),
        "{:?}",
        host.calls()
    );
}

#[test]
fn hate_list_entries_and_set_hate() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  local n = 0
  for h in e.self:GetHateList().entries do
    n = n + h.hate + h.damage
    e.self:SetHate(h.ent, 7, 9)
    if h.valid and not h.null then n = n + 1 end
  end
  e.self:Say(tostring(n) .. "[" .. e.self:GetBucketKey() .. "]" .. tostring((e.self:GetBuffStatValueBySlot(0, "hp"))) .. tostring((e.self:GetBuffStatValueBySpell(1, "hp"))))
end"#,
    );
    host.mobs.borrow_mut().insert(
        NPC,
        MobInfo {
            kind: Some(EntKind::Npc),
            name: "Guard".into(),
            hate_entries: vec![(CLIENT, 30, 100)],
            ..Default::default()
        },
    );
    host.add_mob(CLIENT, EntKind::Client, "Pc", [0.0; 4]);
    q.event_npc(Event::Say, NPC, None, "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    assert!(
        host.calls()[0].contains("131[]nilnil"),
        "{:?}",
        host.calls()
    );
    assert_eq!(
        host.actions(),
        vec![HostAction::MobOp {
            id: NPC,
            op: MobOp::SetHate {
                target: CLIENT,
                hate: 7,
                damage: 9
            }
        }]
    );
}

#[test]
fn say_links_are_made_by_the_zone_with_the_upstream_defaults() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  e.self:Say("[" .. eq.say_link("a") .. "] " .. eq.say_link("b", true) .. " " .. eq.say_link("c", false, "C")
    .. " " .. eq.say_link("d", false, "") .. " " .. eq.silent_say_link("e") .. " " .. eq.silent_say_link("f", "F"))
end"#,
    );
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "hi", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    assert_eq!(
        host.calls().last().unwrap(),
        "say 7 [<a|false|a>] <b|true|b> <c|false|C> <d|false|d> <e|true|e> <f|true|F> None"
    );
}

#[test]
fn get_spawn_condition_and_toggle_spawn_event() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  e.self:Say(eq.get_spawn_condition("cauldron", 0, 1) .. "")
  eq.toggle_spawn_event(5, true)
  eq.toggle_spawn_event(6, false, true, true)
end"#,
    );
    host.add_mob(NPC, EntKind::Npc, "Guard", [0.0; 4]);
    q.event_npc(Event::Say, NPC, None, "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    assert!(host.calls()[0].contains("2"), "{:?}", host.calls());
    assert_eq!(
        host.actions(),
        vec![
            HostAction::ToggleSpawnEvent {
                event_id: 5,
                enabled: true,
                strict: false,
                reset_base: false
            },
            HostAction::ToggleSpawnEvent {
                event_id: 6,
                enabled: false,
                strict: true,
                reset_base: true
            }
        ]
    );
}

#[test]
fn get_owner_default_race_size_and_count_item() {
    let d = Dir::new();
    d.put(
        "testzone/Guard-Bob.lua",
        r#"function event_say(e)
  eq.get_owner():Say("owner " .. e.self:GetDefaultRaceSize(1, 0) .. " " .. e.other:CountItem(5) .. " " .. e.other:GetGMStatus())
end"#,
    );
    let host = Rc::new(Fake::default());
    host.add_mob(7, EntKind::Npc, "Guard_Bob00", [0.0; 4]);
    host.add_mob(3, EntKind::Client, "Tester", [0.0; 4]);
    let q = QuestEngine::new(
        host.clone(),
        QuestPaths {
            quest_dirs: vec![d.0.clone()],
            lua_module_dirs: vec![],
        },
    );
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    assert_eq!(host.calls(), vec!["say 7 owner 6 0 0 None"]);
}

#[test]
fn signal_carries_its_wait() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  eq.signal(8, 1, 2500)
  eq.signal(8, 2, -5)
end"#,
    );
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "hi", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    assert_eq!(
        host.actions(),
        vec![
            HostAction::SignalNpcType {
                npc_type: 8,
                signal: 1,
                wait_ms: 2500
            },
            HostAction::SignalNpcType {
                npc_type: 8,
                signal: 2,
                wait_ms: 0
            },
        ]
    );
}

#[test]
fn skills_money_and_facing_are_queued() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  e.other:SetSkill(10, 70000)
  e.other:SetSkill(78, 1)
  e.other:SetSkill(-1, 1)
  e.other:AddMoneyToPP(1, 2, 3, 4)
  e.other:AddMoneyToPP(5, 0, 0, 0, true)
  e.self:Say(tostring(e.other:TakeMoneyFromPP(40)) .. " " .. tostring(e.other:TakeMoneyFromPP(500, true)))
  e.self:FaceTarget(e.other)
  e.self:FaceTarget()
  e.self:SetSkill(1, 1)
end"#,
    );
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "hi", 0, &[]);
    // SetSkill on an NPC is a client-only error, after everything else ran
    assert_eq!(q.errors().len(), 1, "{:?}", q.errors());
    let a = host.actions();
    let client = CLIENT;
    assert_eq!(
        a[0],
        HostAction::SetSkill {
            client,
            skill: 10,
            value: 70000u32 as u16
        }
    );
    assert_eq!(
        a[1],
        HostAction::AddMoneyToPP {
            client,
            copper: 1,
            silver: 2,
            gold: 3,
            platinum: 4,
            update_client: false
        }
    );
    assert!(matches!(
        a[2],
        HostAction::AddMoneyToPP {
            copper: 5,
            update_client: true,
            ..
        }
    ));
    assert_eq!(
        a[3],
        HostAction::TakeMoneyFromPP {
            client,
            copper: 40,
            update_client: false
        }
    );
    assert!(host.calls().contains(&"say 7 true false None".to_string()));
    let faces: Vec<_> = a
        .iter()
        .filter_map(|x| match x {
            HostAction::MobOp {
                op: MobOp::FaceTarget(t),
                ..
            } => Some(*t),
            _ => None,
        })
        .collect();
    assert_eq!(faces, vec![Some(CLIENT), None]);
}

#[test]
fn popup_goes_to_the_initiator_and_clear_item_list_clears_loot() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  eq.popup("T", "body")
  eq.popup("T2", "b2", 7, 1, 30)
  e.self:ClearItemList()
  e.other:ClearItemList()
end"#,
    );
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "hi", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    assert_eq!(
        host.actions(),
        vec![
            HostAction::PopupToClient {
                client: CLIENT,
                title: "T".into(),
                text: "body".into(),
                popup_id: 0,
                buttons: 0,
                duration: 0
            },
            HostAction::PopupToClient {
                client: CLIENT,
                title: "T2".into(),
                text: "b2".into(),
                popup_id: 7,
                buttons: 1,
                duration: 30
            },
            HostAction::NpcClearLoot { npc: NPC },
        ]
    );
    // no initiator: nothing is sent
    let (q, host, _d) = setup(r#"function event_spawn(e) eq.popup("T", "x") end"#);
    q.event_npc(Event::Spawn, NPC, None, "", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    assert!(host.actions().is_empty());
}

#[test]
fn line_of_sight_asks_the_host() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  e.self:Say(tostring(e.self:CheckLoS(e.other)) .. tostring(e.self:CheckLoS(nil))
    .. tostring(e.self:CheckLoSToLoc(1, 2, 3)) .. tostring(e.self:CheckLoSToLoc(1, 2, 3, 4.5)))
end"#,
    );
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "hi", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    let c = host.calls();
    assert!(c.contains(&format!("los {NPC} Mob({CLIENT})")), "{c:?}");
    assert!(c.contains(&format!(
        "los {NPC} Loc {{ pos: [1.0, 2.0, 3.0], size: 6.0 }}"
    )));
    assert!(c.contains(&format!(
        "los {NPC} Loc {{ pos: [1.0, 2.0, 3.0], size: 4.5 }}"
    )));
    assert!(
        c.contains(&"say 7 truefalsetruetrue None".to_string()),
        "{c:?}"
    );
}

#[test]
fn ldon_counters_points_and_raid_by_client() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  local c = e.other
  e.self:Say(c:GetLDoNWins() .. " " .. c:GetLDoNLosses() .. " " .. c:GetLDoNWinsTheme(2) .. " "
    .. c:GetLDoNLossesTheme(5) .. " " .. c:GetLDoNPointsTheme(1) .. " " .. c:GetLDoNPointsTheme(5)
    .. " " .. c:GetLDoNWinsTheme(0) .. " " .. c:GetLDoNWinsTheme(6) .. " "
    .. tostring(eq.get_entity_list():GetRaidByClient(c).valid) .. " "
    .. tostring(eq.get_entity_list():GetRaidByClient(nil).valid))
  c:UpdateLDoNPoints(3, -4)
  eq.add_ldon_points(0, 25)
  eq.add_ldon_win(1)
  eq.add_ldon_loss(2)
  eq.remove_ldon_win(3)
  eq.remove_ldon_loss(4)
end"#,
    );
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "hi", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    let c = host.calls();
    assert!(
        c.contains(&"say 7 15 7 2 7 10 -1 0 0 false false None".to_string()),
        "{c:?}"
    );
    let client = CLIENT;
    let wl = |theme, win, remove| HostAction::LdonWinLoss {
        client,
        theme,
        win,
        remove,
    };
    assert_eq!(
        host.actions(),
        vec![
            HostAction::LdonPoints {
                client,
                theme: 3,
                points: -4
            },
            HostAction::LdonPoints {
                client,
                theme: 0,
                points: 25
            },
            wl(1, true, false),
            wl(2, false, false),
            wl(3, true, true),
            wl(4, false, true),
        ]
    );
}

#[test]
fn buried_corpses_count_bury_and_summon() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  e.self:Say(eq.get_player_corpse_count(9) .. " " .. eq.get_player_buried_corpse_count(9) .. " "
    .. eq.get_player_buried_corpse_count(0) .. " " .. tostring(eq.bury_player_corpse(4)) .. " "
    .. tostring(eq.bury_player_corpse(5)) .. " " .. tostring(eq.bury_player_corpse(0)) .. " "
    .. select('#', eq.summon_buried_player_corpse(9, 1, 2, 3, 4)))
  eq.summon_buried_player_corpse(0, 1, 2, 3, 4)
end"#,
    );
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "hi", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    let c = host.calls();
    assert!(
        c.contains(&"say 7 3 2 0 true false false 0 None".to_string()),
        "{c:?}"
    );
    assert_eq!(
        host.actions(),
        vec![
            HostAction::DepopBuriedCorpse {
                char_id: 4,
                corpse_id: 55
            },
            HostAction::SummonBuriedCorpse {
                char_id: 9,
                pos: [1.0, 2.0, 3.0, 4.0]
            },
        ]
    );
}

#[test]
fn corpse_lookups_and_mob_list() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  local l = eq.get_entity_list()
  local n = 0
  for c in l:GetCorpseList().entries do n = n + 1 end
  local m = 0
  for x in l:GetMobList().entries do m = m + 1 end
  e.self:Say(n .. " " .. m .. " " .. tostring(l:GetCorpseByID(20):IsPlayerCorpse()) .. " "
    .. tostring(l:GetCorpseByID(21):IsNPCCorpse()) .. " " .. tostring(l:GetCorpseByID(21):IsPlayerCorpse())
    .. " " .. tostring(l:GetCorpseByID(7).null) .. " " .. tostring(e.self:IsPlayerCorpse()))
end"#,
    );
    host.add_mob(20, EntKind::Corpse, "Bob's corpse", [0.0; 4]);
    host.add_mob(21, EntKind::Corpse, "a rat's corpse", [0.0; 4]);
    host.mobs.borrow_mut().get_mut(&20).unwrap().player_corpse = true;
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "hi", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    let mobs = host.entities(EntKind::Npc).len() + host.entities(EntKind::Client).len();
    assert_eq!(
        host.calls().last().unwrap(),
        &format!("say 7 2 {mobs} true true false true false None")
    );
}

#[test]
fn create_and_set_guild_go_to_the_zone() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  eq.create_guild("Name", "Bob")
  eq.set_guild(5, 2)
end"#,
    );
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    let g: Vec<_> = host
        .actions()
        .into_iter()
        .filter_map(|a| match a {
            HostAction::Guild {
                client,
                create,
                guild_id,
                rank,
                name,
                leader,
            } => Some((client, create, guild_id, rank, name, leader)),
            _ => None,
        })
        .collect();
    let s = |x: &str| x.to_string();
    assert_eq!(
        g,
        vec![
            (CLIENT, true, 0, 0, s("Name"), s("Bob")),
            (CLIENT, false, 5, 2, s(""), s(""))
        ]
    );
}

#[test]
fn create_door_and_ground_object_from_model_return_the_reserved_id() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  local a = eq.create_door("DOOR1", 1, 2, 3, 4)
  local b = eq.create_door("DOOR2", 1, 2, 3, 4, 5, 60)
  local c = eq.create_ground_object_from_model("BOX", 5, 6, 7, 8, 2, 1000)
  e.self:Say(a .. "," .. b .. "," .. c)
end"#,
    );
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    let acts = host.actions();
    let doors: Vec<_> = acts
        .iter()
        .filter_map(|a| match a {
            HostAction::CreateDoor {
                entity_id,
                model,
                pos,
                open_type,
                size,
            } => Some((*entity_id, model.clone(), pos[3] as i32, *open_type, *size)),
            _ => None,
        })
        .collect();
    assert_eq!(
        doors,
        vec![
            (900, "DOOR1".to_string(), 4, 58, 100),
            (900, "DOOR2".to_string(), 4, 5, 60)
        ]
    );
    assert!(acts.iter().any(|a| matches!(a, HostAction::CreateModelObject { model, kind: 2, decay_ms: 1000, .. } if model == "BOX")));
    assert!(
        host.calls().join("|").contains("say 7 900,900,900"),
        "{:?}",
        host.calls()
    );
}

/// The spec `eq.create_npc` hands to the zone for a script's table
fn created_npc_spec(table: &str) -> crate::NpcSpec {
    let (q, host, _d) = setup(&format!(
        "function event_say(e)
  eq.create_npc({table}, 1, 2, 3, 4)
end"
    ));
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    host.actions()
        .into_iter()
        .find_map(|a| match a {
            HostAction::CreateNpc { spec, pos } => {
                assert_eq!(pos, [1.0, 2.0, 3.0, 4.0]);
                Some(spec)
            }
            _ => None,
        })
        .expect("create_npc")
}

/// Kept C++ quirk of `LuaCreateNPCParse`: a missing numeric field writes its default into `size`, not into itself
#[test]
fn afk_feigned_max_level_consumption_and_exp_enabled_calls() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  local c = e.other
  c:SetAFK(1) c:SetFeigned(true) c:SetClientMaxLevel(70) c:SetConsumption(1000, 2000) c:SetEXPEnabled(false)
  e.self:Say(c:GetClientMaxLevel())
end"#,
    );
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    let keys: Vec<_> = host
        .actions()
        .into_iter()
        .filter_map(|a| match a {
            HostAction::MobOp {
                op: crate::MobOp::Set { key, args },
                ..
            } => Some((key, args[0] as i64, args[1] as i64)),
            _ => None,
        })
        .collect();
    assert_eq!(
        keys,
        vec![
            ("SetAFK", 1, 0),
            ("SetFeigned", 1, 0),
            ("SetClientMaxLevel", 70, 0),
            ("SetConsumption", 1000, 2000),
            ("SetEXPEnabled", 0, 0),
        ]
    );
}

#[test]
fn entity_list_door_by_entity_id_and_group_by_leader_name() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  local l = eq.get_entity_list()
  local d, none = l:GetDoorsByID(15), l:GetDoorsByID(99)
  e.self:Say(tostring(d.valid) .. tostring(none.null) .. tostring(l:GetGroupByLeaderName("Nobody").valid))
end"#,
    );
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    assert!(
        host.calls().join("|").contains("say 7 truetruefalse"),
        "{:?}",
        host.calls()
    );
}

#[test]
fn client_worn_counts_train_disc_and_special_bind_location() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  local c = e.other
  c:TrainDisc(1234)
  local weight = c:CalcCurrentWeight()
  local z = eq.get_zone()
  e.self:Say(c:CountItemEquippedByID(1001) .. "," .. c:CountAugmentEquippedByID(77) .. "," .. tostring(c:HasAugmentEquippedByID(77)) ..
    tostring(c:HasAugmentEquippedByID(0)) .. "," .. tostring(z:IsSpecialBindLocation(1, 2, 3, 4)))
end"#,
    );
    host.mobs.borrow_mut().insert(
        CLIENT,
        MobInfo {
            kind: Some(EntKind::Client),
            slot_items: vec![
                (2, 1001, [77, 0, 0, 0, 0, 0]),
                (5, 1001, [77, 77, 0, 0, 0, 0]),
                (30, 1001, [77, 0, 0, 0, 0, 0]),
            ],
            ..Default::default()
        },
    );
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    // slot 30 is not a worn slot
    assert!(
        host.calls().join("|").contains("say 7 2,3,truefalse,false"),
        "{:?}",
        host.calls()
    );
    assert!(host.actions().iter().any(|a| matches!(a, HostAction::MobOp { op: crate::MobOp::Set { key: "TrainDisc", args }, .. } if args[0] == 1234.0)));
}

#[test]
fn bind_skill_class_and_corpse_calls() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  local c = e.other
  c:SetBindPoint() c:SetBindPoint(13) c:SetBindPoint(13, 5, 10, 20, 30)
  c:SetSkillPoints(9) c:IncreaseSkill(5) c:IncreaseSkill(5, 3) c:SetBaseClass(4)
  e.self:Say(c:GetCorpseCount() .. "," .. c:GetCorpseID(1))
end"#,
    );
    host.mobs.borrow_mut().insert(
        CLIENT,
        MobInfo {
            kind: Some(EntKind::Client),
            character_id: 3,
            ..Default::default()
        },
    );
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    let keys: Vec<_> = host
        .actions()
        .into_iter()
        .filter_map(|a| match a {
            HostAction::MobOp {
                op: crate::MobOp::Set { key, args },
                ..
            } => Some((key, args[0] as i64, args[1] as i64, args[3] as i64)),
            _ => None,
        })
        .collect();
    assert_eq!(
        keys,
        vec![
            ("SetBindPoint", 0, 0, 0),
            ("SetBindPoint", 14 << 16, 0, 0),
            ("SetBindPoint", 14 << 16 | 5, 10, 30),
            ("SetSkillPoints", 9, 0, 0),
            ("IncreaseSkill", 5, 1, 0),
            ("IncreaseSkill", 5, 3, 0),
            ("SetBaseClass", 4, 0, 0),
        ]
    );
}

#[test]
fn zone_signal_instance_time_and_spawn_timer_calls() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  local z = eq.get_zone()
  z:Signal(7)
  z:SetInstanceTimeRemaining(300)
  z:ClearSpawnTimers()
  z:DisableRespawnTimers()
  eq.clear_spawn_timers()
  e.self:Say(z:GetInstanceTimeRemaining())
end"#,
    );
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    let sets: Vec<_> = host
        .actions()
        .into_iter()
        .filter_map(|a| match a {
            HostAction::ZoneSet { key, value } => Some((key, value)),
            _ => None,
        })
        .collect();
    assert_eq!(
        sets,
        vec![
            ("signal", 7),
            ("instance_time_remaining", 300),
            ("clear_spawn_timers", 0),
            ("disable_respawn_timers", 0),
            ("clear_spawn_timers", 0),
        ]
    );
}

#[test]
fn log_calls_instance_ids_and_spawned_npc_counts() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  eq.log(1, "a") eq.log_combat("b") eq.log_spells("c") eq.debug("d") eq.debug("e", 2)
  local mine, other = eq.get_instance_ids("qeynos2"), eq.get_instance_ids_by_char_id("qeynos2", 5)
  e.self:Say(#mine .. "," .. #other .. "," .. eq.count_spawned_npcs({100, 101}) .. "," .. eq.count_spawned_npcs({}) .. "," ..
    eq.count_spawned_npcs(5))
end"#,
    );
    host.mobs.borrow_mut().insert(
        CLIENT,
        MobInfo {
            kind: Some(EntKind::Client),
            character_id: 3,
            ..Default::default()
        },
    );
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    let d = host.data_log.borrow().join("|");
    assert!(d.contains("instance_ids") && d.contains("qeynos2"), "{d}");
    assert!(host.calls().join("|").contains("debug 1 d|debug 2 e"));
    assert!(
        host.calls().join("|").contains("say 7 0,0,1,0,0"),
        "{:?}",
        host.calls()
    );
}

#[test]
fn create_npc_missing_fields_put_their_defaults_into_size() {
    let num =
        |s: &crate::NpcSpec, k: &str| s.numbers.iter().find(|(n, _)| *n == k).map(|(_, v)| *v);
    // only a few fields: they are set, the rest stays out (0 in the type), size is raid_target's default 0
    let s = created_npc_spec(r#"{name = "Bob", level = 5, max_hp = 100, size = 9}"#);
    assert_eq!(num(&s, "level"), Some(5.0));
    assert_eq!(num(&s, "max_hp"), Some(100.0));
    assert_eq!(
        num(&s, "current_hp"),
        None,
        "30 is not applied to the field"
    );
    assert_eq!(num(&s, "runspeed"), None);
    assert_eq!(
        num(&s, "size"),
        Some(0.0),
        "the table's size 9 is overwritten by the later missing fields"
    );
    assert!(s.strings.contains(&("name", "Bob".to_string())));
    assert!(s.strings.contains(&("lastname", String::new())));
    // every field after attack_delay given: the last missing one is attack_delay, whose default is 30
    let rest = "accuracy_rating = 1, avoidance_rating = 1, findable = true, trackable = true, slow_mitigation = 1,         maxlevel = 1, scalerate = 1, private_corpse = true, unique_spawn_by_name = true, underwater = true,         emoteid = 1, spellscale = 1, healscale = 1, no_target_hotkey = true, raid_target = true";
    let s = created_npc_spec(&format!("{{name = \"Z\", {rest}}}"));
    assert_eq!(num(&s, "size"), Some(30.0));
    // wrong types count as missing; a string field takes only a string
    let s = created_npc_spec(&format!(
        "{{name = 5, level = \"high\", findable = 1, special_abilities = \"1,1\", {rest}}}"
    ));
    assert_eq!(num(&s, "level"), None);
    assert!(
        s.strings.contains(&("name", "_".to_string())),
        "the default text of a non-string name"
    );
    assert!(
        s.strings
            .contains(&("special_abilities", "1,1".to_string()))
    );
    // a number is cast to the field's width: 300 in a uint8
    let s = created_npc_spec(r#"{gender = 300}"#);
    assert_eq!(num(&s, "gender"), Some(44.0));
}

#[test]
fn inventory_read_calls_of_a_null_and_a_real_inventory() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  local inv = e.other:GetInventory()
  e.self:Say(table.concat({tostring(inv:CheckNoDrop(23)), tostring(inv:SupportsContainers(23)), inv:FindFreeSlot(false, true),
    inv:FindFreeSlot(true, false, 3, true), inv:HasItemByUse(5), inv:HasItemByUse(5, 2, 1),
    tostring(inv:HasSpaceForItem(e.self, 1))}, ","))
end"#,
    );
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    assert!(
        host.calls()
            .join("|")
            .contains("say 7 false,false,0,0,0,0,false"),
        "{:?}",
        host.calls()
    );
}

#[test]
fn environment_damage_calls() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  e.other:SetEnvironmentDamageModifier(25)
  e.other:SetInvulnerableEnvironmentDamage(true)
  e.self:Say(e.other:GetEnvironmentDamageModifier() .. tostring(e.other:GetInvulnerableEnvironmentDamage()))
end"#,
    );
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    let n = host
        .actions()
        .iter()
        .filter(|a| matches!(a, HostAction::MobOp { op: crate::MobOp::Set { key, .. }, .. } if key.ends_with("EnvironmentDamage") || key.ends_with("EnvironmentDamageModifier")))
        .count();
    assert_eq!(n, 2);
}

#[test]
fn learnable_and_scribeable_lists_are_tables() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  local c = e.other
  e.self:Say(#c:GetLearnableDisciplines() .. #c:GetLearnableDisciplines(5) .. #c:GetScribeableSpells(1, 60))
end"#,
    );
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    assert!(
        host.calls().join("|").contains("say 7 000"),
        "{:?}",
        host.calls()
    );
}

#[test]
fn popup_html_helpers() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  local c = eq.popup_center_message("<b>abc</b>")
  local _, nb = string.gsub(c, "&nbsp;", "")
  e.self:Say(table.concat({eq.popup_break(), eq.popup_break(2), #eq.popup_indent(), eq.popup_link("a"), eq.popup_link("a", "b"),
    eq.popup_table("x"), eq.popup_table(""), eq.popup_table_cell(), eq.popup_table_cell("y"), eq.popup_table_row("z"),
    eq.popup_color_message("", "m"), eq.popup_color_message("red", "m"), eq.popup_color_message("red", ""), nb}, "|"))
end"#,
    );
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    let expect = "<br>|<br><br>|48|<a href=\"a\">a</a>|<a href=\"a\">b</a>|<table>x</table>||<td></td>|<td>y</td>|<tr>z</tr>|m|<c \"hex_color_exact-0\">m</c>||51";
    assert!(
        host.calls()
            .iter()
            .any(|c| c.ends_with(&format!("{expect} None"))),
        "{:?}",
        host.calls()
    );
}

#[test]
fn corpse_bury_summon_and_entity_list_feign_and_doors() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  local l = eq.get_entity_list()
  local c = l:GetCorpseByID(20)
  c:Bury()
  e.self:Say(tostring(c:Summon(e.other, true, false)) .. tostring(c:Summon(e.self)))
  l:ClearFeignAggro(e.other)
  l:OpenDoorsNear(e.self)
  l:OpenDoorsNear(e.other)
end"#,
    );
    host.add_mob(20, EntKind::Corpse, "Bob's corpse", [0.0; 4]);
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    let acts = host.actions();
    let corpse_ops: Vec<_> = acts
        .iter()
        .filter_map(|a| match a {
            HostAction::CorpseOp { id, op } => Some((*id, op.clone())),
            _ => None,
        })
        .collect();
    assert_eq!(
        corpse_ops,
        vec![
            (20, crate::CorpseOp::Bury),
            (
                20,
                crate::CorpseOp::Summon {
                    client: CLIENT,
                    spell: true,
                    check_distance: false
                }
            ),
        ]
    );
    let sets: Vec<_> = acts
        .iter()
        .filter_map(|a| match a {
            HostAction::MobOp {
                id,
                op: crate::MobOp::Set { key, .. },
            } => Some((*id, *key)),
            _ => None,
        })
        .collect();
    assert_eq!(
        sets,
        vec![(CLIENT, "ClearFeignAggro"), (NPC, "OpenDoorsNear")]
    );
    assert!(
        host.calls().join("|").contains("truefalse"),
        "{:?}",
        host.calls()
    );
}

#[test]
fn event_tick_and_corpse_delete() {
    let (q, host, _d) = setup(
        r#"function event_tick(e)
  eq.get_entity_list():GetCorpseByID(20):Delete()
  e.self:Delete()
end"#,
    );
    host.add_mob(20, EntKind::Corpse, "a rat's corpse", [0.0; 4]);
    assert_eq!(Event::from_id(80), Some(Event::Tick));
    q.event_npc(Event::Tick, NPC, None, "", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    // Delete on a mob that is not a corpse does nothing
    assert_eq!(
        host.actions(),
        vec![HostAction::CorpseDelete { corpse: 20 }]
    );
}

#[test]
fn send_spell_effect_queues_the_effect() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  e.self:SendSpellEffect(5, 6, 7, true, 8)
  e.self:SendSpellEffect(9, 1, 2, false, 3, true, e.other)
end"#,
    );
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    let a = host.actions();
    assert!(
        matches!(
            a[0],
            HostAction::SendSpellEffect {
                id: 7,
                effect: 5,
                duration: 6,
                finish_delay: 7,
                zone_wide: true,
                unk020: 8,
                perm_effect: false,
                client: 0
            }
        ),
        "{a:?}"
    );
    assert!(
        matches!(
            a[1],
            HostAction::SendSpellEffect {
                effect: 9,
                perm_effect: true,
                client: CLIENT,
                ..
            }
        ),
        "{a:?}"
    );
}

#[test]
fn get_initiator_and_new_titles_notice() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  eq.get_initiator():NotifyNewTitlesAvailable()
  e.self:Say(eq.get_initiator():GetName())
end"#,
    );
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    assert!(matches!(
        host.actions()[0],
        HostAction::NotifyNewTitles { client: CLIENT }
    ));
    assert_eq!(host.calls(), vec!["say 7 mob3 None"]);
}

#[test]
fn entity_lookups_initiator_and_has_skill() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  local l = eq.get_entity_list()
  e.self:Say(l:GetNPCByID(8):GetName() .. " " .. tostring(l:GetNPCByID(3).valid) .. " "
    .. l:GetMob(3):GetName() .. " " .. l:GetMobID(8):GetName() .. " " .. l:GetMob("bystander"):GetID() .. " "
    .. l:GetMob("Corpse_Of_Someone"):GetID() .. " " .. tostring(l:GetMob(0).valid) .. " "
    .. eq.get_initiator():GetID() .. " "
    .. tostring(e.other:HasSkill(4)) .. tostring(e.other:HasSkill(5)) .. tostring(e.other:HasSkill(6)))
end
function event_signal(e)
  e.self:Say(tostring(eq.get_initiator().valid))
end"#,
    );
    host.add_mob(40, EntKind::Corpse, "Corpse_of_someone", [0.0; 4]);
    {
        let mut m = host.mobs.borrow_mut();
        let c = m.get_mut(&CLIENT).unwrap();
        c.skills = vec![0, 0, 0, 0, 10, 10, 0];
    }
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "hi", 0, &[]);
    q.event_npc(Event::Signal, NPC, None, "1", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    // skill 4 known and allowed; 5 known but not for the class; 6 not known
    assert_eq!(
        host.calls(),
        vec![
            "say 7 mob8 false mob3 mob8 8 40 false 3 truefalsefalse None",
            "say 7 false None"
        ]
    );
}

#[test]
fn get_class_name_item_link_and_find_ground_z_reach_the_host() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  e.self:Say(eq.get_class_name(1, 70) .. "|" .. eq.item_link(5) .. "|" .. e.self:FindGroundZ(1, 2))
end"#,
    );
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    // the Fake host has no zone: the class name is empty, the item unknown, the z invalid
    assert_eq!(
        host.calls(),
        vec!["say 7 |INVALID ITEM ID IN VARLINK|-999999 None"]
    );
}

#[test]
fn zone_marquee_depop_zone_and_item_name() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  eq.zone_marquee(MT.Yellow, "hi")
  eq.depop_zone(true)
  eq.repop_zone()
  e.self:Say(eq.get_item_name(7))
end"#,
    );
    host.add_mob(NPC, EntKind::Npc, "Guard", [0.0; 4]);
    host.add_mob(CLIENT, EntKind::Client, "Pc", [0.0; 4]);
    q.event_npc(Event::Say, NPC, None, "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    assert!(host.calls()[0].contains("item7"), "{:?}", host.calls());
    let a = host.actions();
    assert!(matches!(
        a[0],
        HostAction::Marquee {
            client: CLIENT,
            priority: 510,
            duration: 3000,
            ..
        }
    ));
    assert_eq!(a[1], HostAction::DepopZone { start_timer: true });
    assert_eq!(a[2], HostAction::RepopZone { forced: false });
}

#[test]
fn reload_file_swaps_one_script_and_keeps_the_rest() {
    let d = Dir::new();
    d.put(
        "testzone/Guard-Bob.lua",
        "n = (n or 0) + 1 function event_spawn(e) e.self:Emote('v1 ' .. n) end function event_timer(e) e.self:Emote('t ' .. n) end",
    );
    let (q, h) = engine(&d);
    q.event_npc(Event::Spawn, NPC, None, "", 0, &[]);
    d.put(
        "testzone/Guard-Bob.lua",
        "function event_spawn(e) e.self:Emote('v2') end",
    );
    assert!(
        q.reload_file(&d.0.join("testzone/Guard-Bob.lua"))
            .is_empty()
    );
    q.event_npc(Event::Spawn, NPC, None, "", 0, &[]);
    assert_eq!(h.calls(), vec!["emote 7 v1 1", "emote 7 v2"]);
    // a broken edit keeps the running version and reports the error
    d.put("testzone/Guard-Bob.lua", "this is not lua");
    let errs = q.reload_file(&d.0.join("testzone/Guard-Bob.lua"));
    assert_eq!(errs.len(), 1);
    q.event_npc(Event::Spawn, NPC, None, "", 0, &[]);
    assert_eq!(h.calls().last().unwrap(), "emote 7 v2");
    // an NPC that had no script picks up a new file
    assert_eq!(q.event_npc(Event::Say, 8, None, "", 0, &[]), 0);
    d.put(
        "testzone/Bystander.lua",
        "function event_say(e) return 4 end",
    );
    q.reload_file(&d.0.join("testzone/Bystander.lua"));
    assert_eq!(q.event_npc(Event::Say, 8, None, "", 0, &[]), 4);
}

#[test]
fn a_hundred_reloads_do_not_grow_the_lua_state_and_a_broken_script_is_an_error_not_a_crash() {
    let d = Dir::new();
    d.put(
        "testzone/Guard-Bob.lua",
        "function event_spawn(e) eq.set_timer('t', 1000) end function event_timer(e) e.self:Emote('t') end",
    );
    let (q, h) = engine(&d);
    q.event_npc(Event::Spawn, NPC, None, "", 0, &[]);
    q.reload_quests(false);
    q.event_npc(Event::Spawn, NPC, None, "", 0, &[]);
    let file = d.0.join("testzone/Guard-Bob.lua");
    let base = q.0.lua().used_memory();
    for i in 0..100 {
        if i % 2 == 0 {
            q.reload_quests(false);
        } else {
            q.reload_file(&file);
        }
        q.event_npc(Event::Spawn, NPC, None, "", 0, &[]);
    }
    assert!(
        q.0.lua().used_memory() < base * 2,
        "{} -> {}",
        base,
        q.0.lua().used_memory()
    );
    // set_timer with the same name replaces it: the timer is not duplicated by reloads
    assert_eq!(q.mob_timers(NPC), vec!["t"]);
    h.now.set(1000);
    h.calls.borrow_mut().clear();
    q.process_timers();
    assert_eq!(h.calls().len(), 1);
    // a script that does not parse: the soft reload leaves the NPC without a script and reports it
    d.put("testzone/Guard-Bob.lua", "function event_spawn(e) ((");
    q.reload_quests(false);
    assert_eq!(q.event_npc(Event::Spawn, NPC, None, "", 0, &[]), 0);
    assert_eq!(q.errors().len(), 1);
}

#[test]
fn ding_sends_the_sound_and_count_hate_list_takes_a_filter() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  e.other:Ding()
  e.self:Say(e.self:CountHateList() .. "," .. e.self:CountHateList(function(ent, hate, damage, frenzy) return hate > 10 end))
end"#,
    );
    host.mobs.borrow_mut().insert(
        NPC,
        MobInfo {
            kind: Some(EntKind::Npc),
            name: "Guard".into(),
            hate_list: vec![CLIENT, 8, 9],
            hate_entries: vec![(CLIENT, 50, 5), (8, 5, 20), (9, 1, 11)],
            ..Default::default()
        },
    );
    host.add_mob(CLIENT, EntKind::Client, "Pc", [0.0; 4]);
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    assert_eq!(
        host.actions(),
        vec![HostAction::SendSound { client: CLIENT }]
    );
    assert!(host.calls()[0].contains("3,2"), "{:?}", host.calls());
}

/// The server's own quest scripts (EQEMU_SERVER_DIR/quests) run through the engine: what they do
/// for an event is what upstream's Lua API would make them do. Skipped without a server tree.
fn real_setup(script: &str) -> Option<(QuestEngine, Rc<Fake>, Dir)> {
    let root = std::path::PathBuf::from(std::env::var("EQEMU_SERVER_DIR").ok()?).join("quests");
    let src = fs::read_to_string(root.join(script)).ok()?;
    let d = Dir::new();
    // findi and the other string helpers live in the tree's global/script_init.lua
    if let Ok(init) = fs::read_to_string(root.join("global/script_init.lua")) {
        d.put("global/script_init.lua", &init);
    }
    d.put("testzone/Guard-Bob.lua", &src);
    let host = Rc::new(Fake::default());
    let q = QuestEngine::new(
        host.clone(),
        QuestPaths {
            quest_dirs: vec![d.0.clone()],
            lua_module_dirs: vec![root.parent()?.join("lua_modules")],
        },
    );
    host.add_mob(7, EntKind::Npc, "Guard_Bob00", [10.0, 20.0, 30.0, 128.0]);
    host.add_mob(3, EntKind::Client, "Tester", [12.0, 22.0, 32.0, 64.0]);
    Some((q, host, d))
}

/// The errors of the script itself (the tree's extension modules have their own, see the sweep).
fn script_errors(q: &QuestEngine) -> Vec<String> {
    q.errors()
        .into_iter()
        .filter(|e| e.contains("Guard-Bob.lua"))
        .collect()
}

#[test]
fn real_script_captain_rohand_answers_keywords_case_insensitively() {
    let Some((q, host, _d)) = real_setup("qeynos/Captain_Rohand.lua") else {
        return;
    };
    for m in ["hail", "FAYDWER", "tell me a story"] {
        q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), m, 0, &[]);
    }
    // "tax collection" needs the quest global: without it nothing is said
    q.event_npc(
        Event::Say,
        NPC,
        Some(EntRef::client(CLIENT)),
        "tax collection",
        0,
        &[],
    );
    assert!(script_errors(&q).is_empty(), "{:?}", q.errors());
    let c = host.calls();
    assert_eq!(c.len(), 3, "{c:?}");
    assert!(c[0].starts_with("say 7 Greetings, friend, and welcome to the Mermaid's Lure."));
    assert!(c[1].starts_with("say 7 I call Faydwer the home of the little people."));
    assert!(c[2].starts_with("say 7 Stories? Stories?"));
    assert!(host.actions().is_empty());
}

#[test]
fn real_script_captain_rohand_tax_collection_gives_the_item_and_faction() {
    let Some((q, host, _d)) = real_setup("qeynos/Captain_Rohand.lua") else {
        return;
    };
    // a quest global of the zone, as the script reads it through eq.get_qglobals(e.other)
    host.qglobals
        .borrow_mut()
        .push(("tax_collection".into(), "1".into(), 0, 0, 0));
    q.event_npc(
        Event::Say,
        NPC,
        Some(EntRef::client(CLIENT)),
        "tax collection",
        0,
        &[],
    );
    assert!(script_errors(&q).is_empty(), "{:?}", q.errors());
    assert!(host.calls()[0].starts_with("say 7 Argh! You curvy sea goblin!"));
    assert_eq!(host.calls()[1], "summon 3 13177 -1 [0, 0, 0, 0, 0]");
    let a = host.actions();
    assert_eq!(
        a[0],
        HostAction::Faction {
            client: 3,
            faction: 291,
            value: -10,
            temp: 0
        }
    );
}

#[test]
fn real_script_warehnn_awlne_checks_the_level_links_phrases_and_sets_a_global_once() {
    let Some((q, host, _d)) = real_setup("qeynos/Warehnn_Awlne.lua") else {
        return;
    };
    // level 50 (the fake's default): say links around the keywords
    q.event_npc(
        Event::Say,
        NPC,
        Some(EntRef::client(CLIENT)),
        "hail",
        0,
        &[],
    );
    assert!(
        host.calls()[0].ends_with("with some [<information|false|information>]. None"),
        "{:?}",
        host.calls()
    );
    // the last topic: the message and the global once, the global's options 5 = this client's
    for _ in 0..2 {
        q.event_npc(
            Event::Say,
            NPC,
            Some(EntRef::client(CLIENT)),
            "interesting ore",
            0,
            &[],
        );
    }
    let c = host.calls();
    let msgs: Vec<_> = c
        .iter()
        .filter(|l| l.starts_with("message 3 15 You have completed"))
        .collect();
    assert_eq!(msgs.len(), 1, "{c:?}");
    assert!(
        host.data_log
            .borrow()
            .iter()
            .any(|l| l.contains("GlobalSet")
                && l.contains("name: \"Wayfarer\"")
                && l.contains("value: \"1\"")
                && l.contains("duration: \"F\""))
    );
    // a low level gets the "not yet ready" line whatever is said
    let Some((q, host, _d2)) = real_setup("qeynos/Warehnn_Awlne.lua") else {
        return;
    };
    host.mobs.borrow_mut().get_mut(&3).unwrap().level = 10;
    q.event_npc(
        Event::Say,
        NPC,
        Some(EntRef::client(CLIENT)),
        "hail",
        0,
        &[],
    );
    assert!(
        host.calls()[0].starts_with("say 7 You show a great deal of courage"),
        "{:?}",
        host.calls()
    );
    assert!(script_errors(&q).is_empty(), "{:?}", q.errors());
}

#[test]
fn real_script_guard_signal_and_donally_timers() {
    let Some((q, host, _d)) = real_setup("qeynos/Guard_Cyrillian.lua") else {
        return;
    };
    q.event_npc(Event::Signal, NPC, None, "1", 0, &[]);
    assert_eq!(host.calls(), vec!["say 7 Yes, sir! None"]);
    let Some((q, host, _d)) = real_setup("qeynos/#Donally_Stultz.lua") else {
        return;
    };
    // spawn: a 30 minute depop timer; the keyword restarts it at 90 s; the timer says and depops
    q.event_npc(Event::Spawn, NPC, None, "", 0, &[]);
    assert_eq!(q.mob_timers(NPC), vec!["depop"]);
    q.event_npc(
        Event::Say,
        NPC,
        Some(EntRef::client(CLIENT)),
        "Bloodsaber",
        0,
        &[],
    );
    host.now.set(89_000);
    q.process_timers();
    assert_eq!(host.calls().len(), 1, "{:?}", host.calls());
    host.now.set(91_000);
    q.process_timers();
    let c = host.calls();
    assert!(
        c[1].starts_with("say 7 You aren't bringing me in alive"),
        "{c:?}"
    );
    assert!(script_errors(&q).is_empty(), "{:?}", q.errors());
}

#[test]
fn cast_spell_queues_the_cast_with_the_target_and_cast_time() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  e.self:Say(tostring(e.self:CastSpell(2000, e.other:GetID())) .. tostring(e.self:CastSpell(2000, e.other:GetID(), 0, 500)) .. tostring(e.self:CastSpell(1, e.other:GetID())))
end"#,
    );
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    assert!(
        host.calls()[0].contains("truetruefalse"),
        "{:?}",
        host.calls()
    );
    assert_eq!(
        host.actions(),
        vec![
            HostAction::CastSpell {
                caster: NPC,
                target: CLIENT,
                spell: 2000,
                cast_time: -1
            },
            HostAction::CastSpell {
                caster: NPC,
                target: CLIENT,
                spell: 2000,
                cast_time: 500
            },
        ]
    );
}

#[test]
fn types_temporary_pets_queues_a_swarm_pet_of_the_npc_type() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  e.self:TypesTemporaryPets(1234, e.other, "Wisp", 30, false, true)
  e.self:TypesTemporaryPets(55)
end"#,
    );
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    assert_eq!(
        host.actions(),
        vec![
            HostAction::TypesTemporaryPets {
                owner: NPC,
                npc_type: 1234,
                target: CLIENT,
                name: "Wisp".into(),
                duration: 30,
                follow: false,
                stick: true
            },
            HostAction::TypesTemporaryPets {
                owner: NPC,
                npc_type: 55,
                target: 0,
                name: String::new(),
                duration: 0,
                follow: true,
                stick: false
            },
        ]
    );
}

#[test]
fn invul_special_abilities_begin_cast_shop_target_and_spawn_lookups() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  e.self:SetInvul(true)
  e.self:ClearSpecialAbilities()
  e.self:SendBeginCast(2000, 1500)
  e.self:MerchantCloseShop()
  e.self:MerchantOpenShop()
  e.self:SetTarget(e.other)
  local list = eq.get_entity_list()
  local found = list:GetNPCBySpawnID(77)
  local none = list:GetNPCBySpawnID(78)
  e.self:Say(tostring(e.self:GetInvul()) .. found:GetID() .. tostring(none.valid) .. tostring(list:GetSpawnByID(9):NPCPointerValid()) .. tostring(list:GetSpawnByID(78):NPCPointerValid()))
end"#,
    );
    host.mobs.borrow_mut().insert(
        NPC,
        MobInfo {
            kind: Some(EntKind::Npc),
            name: "Guard".into(),
            invul: true,
            spawn_group_id: 77,
            spawn_point_id: 77,
            ..Default::default()
        },
    );
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    assert!(
        host.calls()[0].contains("true7falsetruefalse"),
        "{:?}",
        host.calls()
    );
    let a = host.actions();
    assert_eq!(
        a[0],
        HostAction::MobOp {
            id: NPC,
            op: MobOp::SetInvul(true)
        }
    );
    assert_eq!(
        a[1],
        HostAction::MobOp {
            id: NPC,
            op: MobOp::ProcessSpecialAbilities(String::new())
        }
    );
    assert_eq!(
        a[2],
        HostAction::BeginCast {
            id: NPC,
            spell: 2000,
            cast_time: 1500
        }
    );
    assert_eq!(
        a[3],
        HostAction::MobOp {
            id: NPC,
            op: MobOp::MerchantOpen(false)
        }
    );
    assert_eq!(
        a[4],
        HostAction::MobOp {
            id: NPC,
            op: MobOp::MerchantOpen(true)
        }
    );
    assert_eq!(
        a[5],
        HostAction::MobOp {
            id: NPC,
            op: MobOp::SetTarget(CLIENT)
        }
    );
}

#[test]
fn real_script_soulbinder_novalu_casts_bind_affinity_on_the_client() {
    let Some((q, host, _d)) = real_setup("qeynos/Soulbinder_Novalu.lua") else {
        return;
    };
    q.event_npc(
        Event::Say,
        NPC,
        Some(EntRef::client(CLIENT)),
        "bind my soul",
        0,
        &[],
    );
    assert!(script_errors(&q).is_empty(), "{:?}", q.errors());
    assert!(host.calls()[0].starts_with("say 7 Binding your soul."));
    // CastSpell(2049, client id, slot 0, cast time 1)
    assert_eq!(
        host.actions(),
        vec![HostAction::CastSpell {
            caster: 7,
            target: 3,
            spell: 2049,
            cast_time: 1
        }]
    );
}

#[test]
fn real_script_barthal_closes_and_opens_the_shop_on_signals() {
    let Some((q, host, _d)) = real_setup("qeynos/Barthal.lua") else {
        return;
    };
    q.event_npc(Event::Signal, NPC, None, "1", 0, &[]);
    q.event_npc(Event::Signal, NPC, None, "2", 0, &[]);
    q.event_npc(Event::Signal, NPC, None, "3", 0, &[]);
    assert!(script_errors(&q).is_empty(), "{:?}", q.errors());
    let a = host.actions();
    assert!(
        a.contains(&HostAction::MobOp {
            id: 7,
            op: MobOp::MerchantOpen(false)
        }),
        "{a:?}"
    );
    assert!(
        a.contains(&HostAction::MobOp {
            id: 7,
            op: MobOp::MerchantOpen(true)
        }),
        "{a:?}"
    );
    assert!(
        host.calls()
            .last()
            .unwrap()
            .starts_with("say 7 Heh.. Why don't you try Freeport")
    );
}

#[test]
fn real_script_sharvahl_prisoner_whispers_with_the_emote_speak_mode() {
    let Some((q, host, _d)) = real_setup("sharvahl/a_prisoner.lua") else {
        return;
    };
    q.event_npc(
        Event::Say,
        NPC,
        Some(EntRef::client(CLIENT)),
        "hail",
        0,
        &[],
    );
    assert!(script_errors(&q).is_empty(), "{:?}", q.errors());
    // QuestSay(client, text, {speak_mode = SpeakMode.Emote}): Journal::SpeakMode::Emote is 4
    assert!(matches!(
        &host.actions()[0],
        HostAction::QuestSay {
            npc: 7,
            client: 3,
            speak_mode: 4,
            ..
        }
    ));
}

#[test]
fn real_script_wandering_spirit_pauses_and_zombie_guardian_attacks_the_signalled_mob() {
    if let Some((q, host, _d)) = real_setup("qey2hh1/a_wandering_spirit.lua") {
        q.event_npc(
            Event::Say,
            NPC,
            Some(EntRef::client(CLIENT)),
            "hail",
            0,
            &[],
        );
        assert!(script_errors(&q).is_empty(), "{:?}", q.errors());
        // eq.pause(30): the NPC stops wandering for 30 s
        assert!(host.actions().contains(&HostAction::MobOp {
            id: 7,
            op: MobOp::PauseWandering(30)
        }));
    }
    let Some((q, host, _d)) = real_setup("erudsxing/a_zombie_guardian.lua") else {
        return;
    };
    host.add_mob(8, EntKind::Npc, "Victim", [0.0; 4]);
    q.event_npc(Event::Signal, NPC, None, "8", 0, &[]);
    assert!(script_errors(&q).is_empty(), "{:?}", q.errors());
    let a = host.actions();
    assert!(
        a.contains(&HostAction::MobOp {
            id: 7,
            op: MobOp::ProcessSpecialAbilities(String::new())
        }),
        "{a:?}"
    );
    assert!(
        a.contains(&HostAction::Attack { npc: 7, target: 8 }),
        "{a:?}"
    );
}
mod fuzz;

#[test]
fn brackets_in_say_message_and_message_close_become_saylinks_by_their_rules() {
    let script = r#"function event_say(e)
  e.self:Say("a [x] b")
  e.self:Say("a [x] b", 0)
  e.other:Message(15, "a [y] b")
  eq.get_entity_list():MessageClose(e.self, false, 50, 15, "a [z] b")
end"#;
    let run = |rules: &[(&str, &str)]| {
        let (q, host, _d) = setup(script);
        for (k, v) in rules {
            host.rules.borrow_mut().insert(k.to_string(), v.to_string());
        }
        q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "hi", 0, &[]);
        assert!(q.errors().is_empty(), "{:?}", q.errors());
        format!("{:?} {:?}", host.calls(), host.actions())
    };
    let on = run(&[
        ("Chat:AutoInjectSaylinksToSay", "true"),
        ("Chat:AutoInjectSaylinksToClientMessage", "true"),
    ]);
    // Say(msg) is Mob::Say; Say(msg, language) is a channel message: not injected
    assert!(
        on.contains("a [<x|false|x>] b") && on.contains("a [x] b"),
        "{on}"
    );
    assert!(
        on.contains("a [<y|false|y>] b") && on.contains("a [<z|false|z>] b"),
        "{on}"
    );
    // each rule gates its own paths
    let say_only = run(&[("Chat:AutoInjectSaylinksToSay", "true")]);
    assert!(say_only.contains("[<x|") && !say_only.contains("[<y|") && !say_only.contains("[<z|"));
    let msg_only = run(&[("Chat:AutoInjectSaylinksToClientMessage", "true")]);
    assert!(!msg_only.contains("[<x|") && msg_only.contains("[<y|") && msg_only.contains("[<z|"));
}

#[test]
fn spell_getters_read_through_the_host() {
    let (q, host, _d) = setup(
        r#"function event_cast_on(e)
  e.self:Say(e.spell:Name() .. " " .. e.spell:CastTime() .. " " .. e.spell:Base(2) .. " " .. e.spell:Base() .. " " .. e.spell:Mana())
end"#,
    );
    q.event_npc(
        Event::CastOn,
        NPC,
        Some(EntRef::client(CLIENT)),
        "2000 1 10 3",
        0,
        &[],
    );
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    assert_eq!(host.calls(), vec!["say 7 Smite 3000 -2020 -2000 0 None"]);
}

#[test]
fn item_getters_read_through_the_host() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  local it = e.other:GetInventory():GetItem(13):GetItem()
  e.self:Say(it:ID() .. " " .. it:Name() .. " " .. it:AC() .. " " .. tostring(it:Magic()) .. " " .. it:Weight()
    .. " [" .. it:Lore() .. "] " .. it:HP() .. " " .. tostring(it:valid()))
end"#,
    );
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "hi", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    let calls = host.calls();
    assert_eq!(calls[1], "say 7 100 Item100 40 true 1.5 [] 0 true None");
}

#[test]
fn enable_title_set_item_inst_get_item_slot_and_admin() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  local it = e.other:GetInventory():GetItem(13)
  e.other:EnableTitleSet(4)
  e.self:Say(it:GetItem(1):GetID() .. " " .. tostring(it:GetItem(0).valid) .. " " .. tostring(it:GetItem(9).valid)
    .. " " .. it:GetItem():ID() .. " " .. e.other:Admin())
end"#,
    );
    host.mobs
        .borrow_mut()
        .get_mut(&CLIENT)
        .unwrap()
        .character_id = 555;
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "hi", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    assert!(
        host.data_log
            .borrow()
            .contains(&"TitleEnable { char_id: 555, title_set: 4 }".to_string())
    );
    // socket 1 holds item 300, socket 0 is empty (a null instance), the item itself is 100
    assert!(
        host.calls()
            .contains(&"say 7 300 false false 100 0 None".to_string()),
        "{:?}",
        host.calls()
    );
}

#[test]
fn stat_bonuses_object_answers_every_getter() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  local i, s, a = e.other:GetItemBonuses(), e.other:GetSpellBonuses(), e.other:GetAABonuses()
  local n = e.self:GetSpellBonuses()
  e.self:Say(i:AC() .. " " .. s:AC() .. " " .. a:AC() .. " " .. i:CriticalHitChance(3) .. " " .. i:CriticalHitChance(4)
    .. " " .. i:SkillDamageAmount(-1) .. " " .. i:SkillDamageAmount(5) .. " " .. i:SkillDamageAmount(99)
    .. " " .. tostring(i:Fearless()) .. " " .. tostring(s:Fearless()) .. " " .. i:AggroRange() .. " " .. i:ExtraAttackChance()
    .. " " .. n:AC() .. " " .. tostring(n.null) .. " " .. tostring(i.null) .. " " .. i:CriticalHitChance(-1))
end"#,
    );
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "hi", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    assert_eq!(
        host.calls()[0],
        "say 7 10 11 12 7 0 99 0 0 false true 12.5 4 0 true false 0 None"
    );
}

#[test]
fn mob_reads_buff_count_behind_range_find_type_hate_top_item_stat() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  local o, me = e.other, e.self
  me:Say(o:BuffCount() .. o:BuffCount(true, false) .. o:BuffCount(false, true) .. o:BuffCount(false, false)
    .. " " .. tostring(o:BehindMob()) .. tostring(o:BehindMob(me)) .. tostring(me:BehindMob(o, 0, -10))
    .. tostring(me:BehindMob(o, 0, 10)) .. tostring(me:BehindMob(me))
    .. " " .. tostring(me:CombatRange(o)) .. tostring(o:CombatRange(me))
    .. " " .. tostring(o:FindType(7)) .. tostring(o:FindType(8)) .. tostring(o:FindType(7, true, 50))
    .. " " .. me:GetHateDamageTop(o):GetName()
    .. " " .. me:GetItemStat(100, "AC") .. me:GetItemStat(100, "magic") .. me:GetItemStat(100, "nonsense"))
end"#,
    );
    host.mobs.borrow_mut().insert(
        CLIENT,
        MobInfo {
            kind: Some(EntKind::Client),
            name: "Pc".into(),
            buffs: vec![(100, 8), (200, 8)],
            ..Default::default()
        },
    );
    host.add_mob(NPC, EntKind::Npc, "Guard", [0.0; 4]);
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    assert_eq!(
        host.calls()[0],
        "say 7 2110 truefalsetruefalsetrue truefalse truefalsetrue mob3 4010 None"
    );
}

#[test]
fn mob_damage_heal_area_melee_and_nimbus_send_their_ops() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  local o, me = e.other, e.self
  me:Damage(o, 50, 0, 1)
  me:Damage(o, 7, 5, 2, false, 3, true)
  me:HealDamage(9)
  me:HealDamage(7, o)
  me:DamageArea(5)
  me:DamageAreaClients(6, 30)
  me:DamageAreaNPCsPercentage(10, 20)
  me:SetDisableMelee(true)
  me:AddNimbusEffect(11)
  me:RemoveNimbusEffect(11)
  me:RemoveAllNimbusEffects()
  me:Say(tostring(me:IsMeleeDisabled()) .. me:GetNimbusEffect2())
end"#,
    );
    host.add_mob(NPC, EntKind::Npc, "Guard", [0.0; 4]);
    host.mobs.borrow_mut().get_mut(&NPC).unwrap().state = crate::STATE_MELEE_DISABLED;
    host.mobs.borrow_mut().get_mut(&NPC).unwrap().nimbus = [1, 2, 3];
    host.mobs.borrow_mut().insert(
        CLIENT,
        MobInfo {
            kind: Some(EntKind::Client),
            ..Default::default()
        },
    );
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    use HostAction as A;
    let op = |op| A::MobOp { id: NPC, op };
    assert_eq!(
        host.actions(),
        vec![
            op(MobOp::Damage {
                from: CLIENT,
                damage: 50,
                spell_id: 0,
                skill: 1,
                avoidable: true,
                buffslot: -1,
                buff_tic: false
            }),
            op(MobOp::Damage {
                from: CLIENT,
                damage: 7,
                spell_id: 5,
                skill: 2,
                avoidable: false,
                buffslot: 3,
                buff_tic: true
            }),
            op(MobOp::HealDamage {
                amount: 9,
                caster: 0
            }),
            op(MobOp::HealDamage {
                amount: 7,
                caster: CLIENT
            }),
            op(MobOp::DamageArea {
                damage: 5,
                distance: 0,
                filter: 0,
                percent: false
            }),
            op(MobOp::DamageArea {
                damage: 6,
                distance: 30,
                filter: 1,
                percent: false
            }),
            op(MobOp::DamageArea {
                damage: 10,
                distance: 20,
                filter: 2,
                percent: true
            }),
            op(MobOp::SetDisableMelee(true)),
            op(MobOp::Nimbus {
                effect: 11,
                add: true
            }),
            op(MobOp::Nimbus {
                effect: 11,
                add: false
            }),
            op(MobOp::RemoveAllNimbus),
        ]
    );
    assert_eq!(host.calls()[0], "say 7 true2 None");
}

#[test]
fn client_faction_compass_regen_and_cursor_send_their_actions() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  local c = e.other
  c:SetFactionLevel2(5, 101, 1, 1, 1, -30, 1)
  c:SetFactionLevel(5, 77, 1, 1, 1)
  c:RewardFaction(102, 15)
  c:MarkSingleCompassLoc(1, 2, 3)
  c:ClearCompassMark()
  c:EnableAreaRegens(1500)
  c:DisableAreaManaRegen()
  e.self:Say(tostring(c:PushItemOnCursor(c:GetInventory():GetItem(13))))
end"#,
    );
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    use HostAction as A;
    let op = |op| A::MobOp { id: CLIENT, op };
    let mut actions = host.actions();
    let push = actions.pop();
    assert!(
        matches!(
            push,
            Some(A::PushItemOnCursor {
                client: CLIENT,
                item_id: 100,
                charges: 1,
                augments: [0, 300, 0, 0, 0, 0],
                attuned: false,
                data: None,
            })
        ),
        "{push:?}"
    );
    assert_eq!(
        actions,
        vec![
            A::Faction {
                client: CLIENT,
                faction: 101,
                value: -30,
                temp: 1
            },
            A::NpcFactionHits {
                client: CLIENT,
                npc_faction: 77
            },
            A::RewardFaction {
                client: CLIENT,
                faction: 102,
                amount: 15
            },
            op(MobOp::MarkCompass {
                pos: [1.0, 2.0, 3.0],
                count: 1
            }),
            op(MobOp::MarkCompass {
                pos: [0.0; 3],
                count: 0
            }),
            op(MobOp::AreaRegen {
                which: 3,
                value: Some(1500)
            }),
            op(MobOp::AreaRegen {
                which: 1,
                value: None
            }),
        ]
    );
    let calls = host.calls();
    assert_eq!(calls[1], "say 7 true None", "{calls:?}");
}

#[test]
fn objects_spawns_doors_expeditions_and_lockout_checks() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  local out = {}
  for o in eq.get_entity_list():GetObjectList().entries do
    table.insert(out, o:GetID() .. ":" .. o:GetDBID() .. ":" .. o:GetItemID() .. ":" .. o:GetModelName() .. ":" ..
      o:GetX() .. ":" .. tostring(o:IsGroundSpawn()))
  end
  local o = eq.get_entity_list():GetObjectByID(20)
  o:SetLocation(5, 6, 7)
  o:SetX(9)
  o:SetHeading(3)
  o:SetModelName("ABC")
  o:SetItemID(55)
  o:SetType(2)
  o:SetIcon(8)
  o:StartDecay()
  o:Close()
  o:Depop()
  o:SetEntityVariable("k", "v")
  local o2 = eq.get_entity_list():GetObjectByID(21)
  o2:SetEntityVariable("k", "w")
  table.insert(out, table.concat(o2:GetEntityVariables(), ",") .. tostring(o2:ClearEntityVariables())
    .. tostring(o2:ClearEntityVariables()) .. #o2:GetEntityVariables())
  local null = eq.get_entity_list():GetObjectByID(99)
  table.insert(out, tostring(null.valid) .. null:GetItemID() .. tostring(eq.get_entity_list():GetObjectByDBID(121).valid))
  local sp = eq.get_entity_list():GetSpawnList().entries
  for s in sp do
    table.insert(out, s:GetID() .. "/" .. s:RespawnTimer() .. "/" .. s:GetVariance() .. "/" .. s:SpawnGroupID()
      .. "/" .. s:CurrentNPCID() .. "/" .. s:GetSpawnCondition() .. "/" .. s:GetKillCount() .. "/" .. tostring(s:Enabled()))
  end
  local s9 = eq.get_entity_list():GetSpawnByID(9)
  s9:SetVariance(11)
  s9:SetRespawnTimer(12)
  s9:SetCurrentNPCID(13)
  s9:SetNPCPointer(e.self)
  local d = eq.get_entity_list():FindDoor(12)
  d:SetLocation(1, 2, 3)
  d:SetX(4)
  d:SetHeading(90)
  d:SetSize(100)
  d:SetIncline(5)
  d:SetDoorName("DOORX")
  d:SetInvertState(1)
  d:SetNoKeyring(1)
  d:SetDisableTimer(true)
  table.insert(out, d:GetDzSwitchID() .. tostring(d:HasDestinationZone()) .. d:GetDestinationZoneName()
    .. tostring(d:IsLDoNDoor()) .. d:GetGuildID() .. d:GetDestinationX())
  local exp = eq.create_expedition("testzone", 0, 3600, "Test Exp", 1, 6)
  exp:RemoveLockout("Boss")
  exp:UpdateLockoutDuration("Boss", 30, true)
  exp:AddLockoutDuration("Boss", -5)
  exp:SetSwitchID(4)
  exp:RemoveCompass()
  local lk = exp:GetLockouts()
  table.insert(out, exp:GetUUID() .. lk.Boss .. "[" .. exp:GetZoneName() .. "]")
  local g = e.other:GetGroup()
  table.insert(out, tostring(g:DoesAnyMemberHaveExpeditionLockout("Exp", "Boss")))
  e.self:Say(table.concat(out, " "))
end"#,
    );
    host.add_mob(NPC, EntKind::Npc, "Guard", [0.0; 4]);
    host.mobs.borrow_mut().insert(
        CLIENT,
        MobInfo {
            kind: Some(EntKind::Client),
            character_id: 55,
            group_id: 4,
            group_members: vec![CLIENT],
            ..Default::default()
        },
    );
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    let said = host.calls().last().cloned().unwrap();
    assert_eq!(
        said,
        concat!(
            "say 7 20:120:1234:IT63_ACTORDEF:1:false 21:121:0:IT63_ACTORDEF:1:true ktruefalse0 false0true ",
            "9/640/30/77/5/2/4/true 10/0/0/0/0/0/0/false 0falsefalse00 u-190[] false None"
        )
    );
    use crate::{DoorOp, HostAction as A, ObjectOp, SpawnOp};
    let acts = host.actions();
    let pos = |x, y, z, h| A::ObjectOp {
        id: 20,
        op: ObjectOp::Pos { x, y, z, h },
    };
    assert_eq!(
        acts.iter()
            .filter(|a| matches!(a, A::ObjectOp { .. }))
            .cloned()
            .collect::<Vec<_>>(),
        vec![
            pos(Some(5.0), Some(6.0), Some(7.0), None),
            pos(Some(9.0), None, None, None),
            pos(None, None, None, Some(3.0)),
            A::ObjectOp {
                id: 20,
                op: ObjectOp::SetModel("ABC".into())
            },
            A::ObjectOp {
                id: 20,
                op: ObjectOp::SetItemId(55)
            },
            A::ObjectOp {
                id: 20,
                op: ObjectOp::SetType(2)
            },
            A::ObjectOp {
                id: 20,
                op: ObjectOp::SetIcon(8)
            },
            A::ObjectOp {
                id: 20,
                op: ObjectOp::StartDecay
            },
            A::ObjectOp {
                id: 20,
                op: ObjectOp::Close
            },
            A::ObjectOp {
                id: 20,
                op: ObjectOp::Depop
            },
        ]
    );
    let sp = |op| A::SpawnOp { spawn2_id: 9, op };
    assert!(acts.contains(&sp(SpawnOp::SetVariance(11))));
    assert!(acts.contains(&sp(SpawnOp::SetRespawnTimer(12))));
    assert!(acts.contains(&sp(SpawnOp::SetCurrentNpcId(13))));
    assert!(acts.contains(&sp(SpawnOp::SetNpcPointer(NPC))));
    let door = |op| A::DoorOp { door_id: 12, op };
    assert!(acts.contains(&door(DoorOp::SetHeading(90.0))));
    assert!(acts.contains(&door(DoorOp::SetPos {
        x: Some(1.0),
        y: Some(2.0),
        z: Some(3.0)
    })));
    assert!(acts.contains(&door(DoorOp::SetSize(100))));
    assert!(acts.contains(&door(DoorOp::SetName("DOORX".into()))));
    assert!(acts.contains(&door(DoorOp::SetDisableTimer(true))));
    use crate::DzOpKind as K;
    let dz = |op| A::DzOp { dz_id: 9, op };
    assert!(acts.contains(&dz(K::RemoveLockout("Boss".into()))));
    assert!(acts.contains(&dz(K::UpdateLockoutDuration {
        event: "Boss".into(),
        seconds: 30,
        members_only: true
    })));
    assert!(acts.contains(&dz(K::AddLockoutDuration {
        event: "Boss".into(),
        seconds: -5,
        members_only: false
    })));
    assert!(acts.contains(&dz(K::SetSwitchId(4))));
    assert_eq!(
        host.evars
            .borrow()
            .get(&(20, "k".to_string()))
            .map(String::as_str),
        Some("v")
    );
}

#[test]
fn damage_click_object_drop_target_and_skill_events_fill_their_tables() {
    let d = Dir::new();
    d.put(
        "testzone/player.lua",
        r#"function event_damage_taken(e)
  e.self:Message(1, e.entity_id .. " " .. e.damage .. " " .. e.spell_id .. " " .. e.skill_id .. " " .. tostring(e.is_damage_shield)
    .. " " .. tostring(e.is_avoidable) .. " " .. e.buff_slot .. " " .. tostring(e.is_buff_tic) .. " " .. e.special_attack
    .. " " .. e.other:GetID())
  return 4
end
function event_click_object(e) e.self:Message(2, "obj " .. e.object:GetItemID() .. " " .. e.object:GetModelName()) end
function event_drop_item_client(e)
  e.self:Message(3, e.slot_id .. " " .. e.item_id .. " " .. e.item_name .. " " .. e.quantity .. " " .. e.spell_id .. " " .. e.item:AC())
  return 1
end
function event_destroy_item_client(e) e.self:Message(4, e.item_id .. " " .. e.item_name .. " " .. e.quantity .. " " .. e.item:GetID()) end
function event_target_change(e) e.self:Message(5, "t " .. tostring(e.other.valid)) end
function event_use_skill(e) e.self:Message(6, e.skill_id .. " " .. e.skill_level) end"#,
    );
    d.put(
        "testzone/Guard-Bob.lua",
        r#"function event_damage_given(e) e.self:Say("gave " .. e.damage .. " to " .. e.entity_id .. " " .. e.other:GetID()) end
function event_slay(e) e.self:Say("slew " .. e.other:GetID()) end"#,
    );
    let (q, host) = engine(&d);
    host.add_mob(CLIENT, EntKind::Client, "Pc", [0.0; 4]);
    host.add_mob(NPC, EntKind::Npc, "Guard", [0.0; 4]);
    let r = q.event_player_ex(
        Event::DamageTaken,
        CLIENT,
        "7 30 65535 8 0 1 -1 0 0",
        0,
        None,
        Some(EntRef::npc(NPC)),
    );
    assert_eq!(r, 4);
    q.event_player_ex(Event::ClickObject, CLIENT, "20", 3, None, None);
    let it = ItemInfo {
        id: 100,
        name: "Rock".into(),
        charges: 5,
        stackable: true,
        ..Default::default()
    };
    let r = q.event_player_ex(Event::DropItemClient, CLIENT, "13", 13, Some(&it), None);
    assert_eq!(r, 1);
    q.event_player_ex(Event::DestroyItemClient, CLIENT, "", 0, Some(&it), None);
    q.event_player_ex(Event::TargetChange, CLIENT, "", 0, None, None);
    q.event_player_ex(Event::UseSkill, CLIENT, "7 150", 0, None, None);
    q.event_npc(
        Event::DamageGiven,
        NPC,
        Some(EntRef::client(CLIENT)),
        "3 30 0 1 0 1 -1 0 0",
        0,
        &[],
    );
    q.event_npc(
        Event::NpcSlay,
        NPC,
        Some(EntRef::client(CLIENT)),
        "",
        0,
        &[],
    );
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    assert_eq!(
        host.calls(),
        vec![
            format!("message {CLIENT} 1 7 30 65535 8 false true -1 false 0 {NPC}"),
            format!("message {CLIENT} 2 obj 1234 IT63_ACTORDEF"),
            format!("message {CLIENT} 3 13 100 Rock 5 0 40"),
            format!("message {CLIENT} 4 100 Rock 5 100"),
            format!("message {CLIENT} 5 t false"),
            format!("message {CLIENT} 6 7 150"),
            format!("say {NPC} gave 30 to 3 {CLIENT} None"),
            format!("say {NPC} slew {CLIENT} None"),
        ]
    );
}

/// NPC:HasItem / CountItem read the NPC's loot (a stack counts its charges). Before, they reached
/// the Client methods and failed on an NPC.
#[test]
fn npc_has_and_count_item() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  e.self:Say(tostring(e.self:HasItem(5)) .. tostring(e.self:HasItem(7)) .. " " .. e.self:CountItem(5))
end"#,
    );
    host.mobs.borrow_mut().insert(
        NPC,
        MobInfo {
            kind: Some(EntKind::Npc),
            loot: vec![(5, 1), (6, 2), (5, 3)],
            loot_charges: vec![4, 1, 0],
            ..Default::default()
        },
    );
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    assert!(
        host.calls()[0].contains("truefalse 5"),
        "{:?}",
        host.calls()
    );
}

/// Corpse:HasItem / CountItem read the loot (no charges known: each item counts 1) and AddItem changes
/// it. Before, the calls reached the Client methods and failed on a corpse.
#[test]
fn corpse_has_count_and_add_item() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  local c = e.other
  e.self:Say(tostring(c:HasItem(5)) .. tostring(c:HasItem(7)) .. " " .. c:CountItem(5) .. " " .. c:CountItem(7))
  c:AddItem(1001, 2, 22)
end"#,
    );
    host.mobs.borrow_mut().insert(
        CLIENT,
        MobInfo {
            kind: Some(EntKind::Corpse),
            ..Default::default()
        },
    );
    q.event_npc(Event::Say, NPC, Some(EntRef::corpse(CLIENT)), "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    assert!(
        host.calls()[0].contains("truefalse 2 0"),
        "{:?}",
        host.calls()
    );
    assert!(host.actions().contains(&HostAction::CorpseOp {
        id: CLIENT,
        op: crate::CorpseOp::AddItem {
            item_id: 1001,
            charges: 2,
            slot: 22,
            augs: [0; 5],
        },
    }));
}

#[test]
fn corpse_getters_and_changes() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  local c = e.other
  local list = {}
  for id in c:GetLootList().entries do table.insert(list, id) end
  e.self:Say(c:GetCharID() .. " " .. c:GetDBID() .. " " .. c:GetOwnerName() .. " " .. c:GetDecayTime() .. " " ..
    tostring(c:IsRezzed()) .. tostring(c:IsEmpty()) .. " " .. c:CountItems() .. " " .. c:GetWornItem(13) .. " " ..
    c:GetItemIDBySlot(2) .. " " .. c:GetFirstSlotByItemID(5) .. " " .. tostring(c:CanMobLoot(9)) .. tostring(c:CanMobLoot(8))
    .. " " .. table.concat(list, ","))
  e.self:Say("locked " .. tostring(c:IsLocked()))
  c:Lock()
  c:UnLock()
  c:SetDecayTimer(500)
  c:ResetDecayTimer()
  c:SetCash(1, 2, 3, 4)
  c:RemoveCash()
  c:RemoveItemByID(5)
  c:RemoveItemByID(5, 2)
  c:ResetLooter()
  local pc = eq.get_entity_list():GetClientByID(4)
  c:AddLooter(pc)
  c:AllowMobLoot(pc, 4)
end"#,
    );
    host.add_mob(NPC, EntKind::Npc, "Guard", [0.0; 4]);
    host.mobs.borrow_mut().insert(
        CLIENT,
        MobInfo {
            kind: Some(EntKind::Corpse),
            ..Default::default()
        },
    );
    host.mobs.borrow_mut().insert(
        4,
        MobInfo {
            kind: Some(EntKind::Client),
            character_id: 9,
            ..Default::default()
        },
    );
    q.event_npc(Event::Say, NPC, Some(EntRef::corpse(CLIENT)), "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    assert_eq!(
        host.calls()[0],
        "say 7 55 66 Bob 1500 falsefalse 3 6 6 1 truefalse 5,6,5 None"
    );
    use crate::{CorpseOp as C, HostAction as A};
    let op = |op| A::CorpseOp { id: CLIENT, op };
    assert_eq!(
        host.actions(),
        vec![
            op(C::Lock(true)),
            op(C::Lock(false)),
            op(C::SetDecayTimer(500)),
            op(C::ResetDecayTimer),
            op(C::SetCash {
                copper: 1,
                silver: 2,
                gold: 3,
                platinum: 4
            }),
            op(C::RemoveCash),
            op(C::RemoveItemById {
                item_id: 5,
                quantity: 0
            }),
            op(C::RemoveItemById {
                item_id: 5,
                quantity: 2
            }),
            op(C::ResetLooter),
            op(C::AddLooter(9)),
            op(C::AllowLooter {
                slot: 4,
                char_id: 9
            }),
        ]
    );
}

#[test]
fn inventory_slot_arithmetic_and_worn_item_reads() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  local inv = e.other:GetInventory()
  local aug = inv:GetAugmentIDsBySlotID(2)
  e.self:Say(inv:CalcSlotId(23) .. " " .. inv:CalcSlotId(23, 3) .. " " .. inv:CalcBagIdx(4000) .. " " ..
    inv:CalcSlotFromMaterial(1) .. " " .. inv:CalcMaterialFromSlot(17) .. " " ..
    inv:CountItemEquippedByID(900) .. tostring(inv:HasItemEquippedByID(900)) .. tostring(inv:HasItemEquippedByID(5)) .. " " ..
    inv:CountAugmentEquippedByID(77) .. tostring(inv:HasAugmentEquippedByID(77)) .. tostring(inv:HasAugmentEquippedByID(0)) ..
    " " .. #aug .. aug[1] .. aug[2])
end"#,
    );
    host.mobs.borrow_mut().insert(
        CLIENT,
        MobInfo {
            kind: Some(EntKind::Client),
            slot_items: vec![
                (2, 900, [77, 0, 0, 0, 0, 0]),
                (5, 900, [77, 77, 0, 0, 0, 0]),
                // not worn: a bag slot
                (23, 900, [77, 0, 0, 0, 0, 0]),
            ],
            ..Default::default()
        },
    );
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    // the Fake host answers the slot arithmetic with a + b + kind
    assert_eq!(
        host.calls()[0],
        "say 7 23 27 4002 4 21 2truefalse 3truefalse 6770 None"
    );
}

#[test]
fn item_instance_item_id_type_price_and_augments() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  local it = e.other:GetInventory():GetItem(13)
  local ids = it:GetAugmentIDs()
  e.self:Say(it:GetItemID() .. " " .. it:GetItemType() .. " " .. it:GetPrice() .. " " .. it:GetAugmentType() .. " " ..
    tostring(it:IsAugmented()) .. tostring(it:ContainsAugmentByID(300)) .. tostring(it:ContainsAugmentByID(0)) .. " " ..
    it:CountAugmentByID(300) .. " " .. it:GetAugmentItemID(1) .. " " .. #ids .. ids[2])
end"#,
    );
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    // the Fake item answers AC 40 and no other column
    assert_eq!(
        host.calls().last().unwrap(),
        "say 7 100 0 0 0 truetruefalse 1 300 6300 None"
    );
}

#[test]
fn buff_fade_sweeps_and_buff_spell_ids() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  local o = e.other
  local ids = o:GetBuffSpellIDs()
  o:BuffFadeBeneficial()
  o:BuffFadeDetrimental()
  o:BuffFadeSongs()
  o:BuffFadeBySlot(3)
  o:BuffFadeBySlot(-1)
  o:BuffFadeDetrimentalByCaster(e.self)
  e.self:Say(#ids .. ids[1] .. ids[2])
end"#,
    );
    host.mobs.borrow_mut().insert(
        CLIENT,
        MobInfo {
            kind: Some(EntKind::Client),
            buffs: vec![(100, 8), (200, 8)],
            ..Default::default()
        },
    );
    host.add_mob(NPC, EntKind::Npc, "Guard", [0.0; 4]);
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    use crate::{BuffFadeKind as K, HostAction as A, MobOp};
    let op = |k| A::MobOp {
        id: CLIENT,
        op: MobOp::BuffFade(k),
    };
    assert_eq!(
        host.actions(),
        vec![
            op(K::Beneficial),
            op(K::Detrimental),
            op(K::Songs),
            op(K::Slot(3)),
            op(K::DetrimentalByCaster(NPC)),
        ]
    );
    assert_eq!(host.calls()[0], "say 7 2100200 None");
}

#[test]
fn deferred_mob_calls_are_queued_and_npc_flags_read() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  e.self:SetNPCFactionID(12)
  e.self:TryMoveAlong(5.5, 128)
  e.self:TryMoveAlong(1, 0, true)
  e.self:DoMeleeSkillAttackDmg(e.other, 100, 1)
  e.self:DoMeleeSkillAttackDmg(e.other, 100, 8, 20, 30, true)
  e.self:MultiQuestEnable()
  e.self:Say(tostring(e.self:GetNPCFactionID()) .. " " .. tostring(e.self:IsMultiQuestEnabled()))
  e.other:GetNPCFactionID()
end"#,
    );
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "hi", 0, &[]);
    // GetNPCFactionID on a client is the nil-method error, after everything else ran
    assert_eq!(q.errors().len(), 1, "{:?}", q.errors());
    let ops: Vec<MobOp> = host
        .actions()
        .into_iter()
        .filter_map(|x| match x {
            HostAction::MobOp { op, .. } => Some(op),
            _ => None,
        })
        .collect();
    assert_eq!(
        ops,
        vec![
            MobOp::SetNpcFaction(12),
            MobOp::TryMoveAlong {
                distance: 5.5,
                angle: 128.0
            },
            MobOp::TryMoveAlong {
                distance: 1.0,
                angle: 0.0
            },
            MobOp::MeleeSkillAttack {
                target: CLIENT,
                weapon_damage: 100,
                skill: 1,
                chance_mod: 0,
                focus: 0,
                can_riposte: false
            },
            MobOp::MeleeSkillAttack {
                target: CLIENT,
                weapon_damage: 100,
                skill: 8,
                chance_mod: 20,
                focus: 30,
                can_riposte: true
            },
            MobOp::Set {
                key: "MultiQuestEnable",
                args: [0.0; 4]
            },
        ]
    );
    assert!(
        host.calls().iter().any(|c| c.contains("55 false")),
        "{:?}",
        host.calls()
    );
}

#[test]
fn table_getters_and_setters_are_bound_for_npcs_and_error_on_other_kinds() {
    let getters = [
        "GetAccuracyRating",
        "GetAvoidanceRating",
        "GetRawAC",
        "GetAttackDelay",
        "GetAttackSpeed",
        "GetSlowMitigation",
        "GetFollowDistance",
        "GetFollowCanRun",
        "GetKeepsSoldItems",
        "GetNPCAggro",
        "GetNPCSpellsID",
        "GetNPCSpellsEffectsID",
        "GetNPCTintIndex",
        "GetPrimSkill",
        "GetSecSkill",
        "IsAnimal",
        "IsGuarding",
        "IsRaidTarget",
        "IsRareSpawn",
        "IsUnderwaterOnly",
        "GetMaxWp",
        "GetWaypointMax",
        "GetMaxDamage",
        "GetNPCHate",
        "IsLDoNTrapped",
        "GetLDoNTrapType",
        "GetLDoNTrapSpellID",
        "IsLDoNLocked",
        "GetLDoNLockedSkill",
        "IsLDoNTrapDetected",
    ];
    let setters = [
        "SetFollowDistance",
        "SetFollowCanRun",
        "SetKeepsSoldItems",
        "SetPrimSkill",
        "SetSecSkill",
        "SetNPCTintIndex",
        "SetSaveWaypoint",
        "SetCopper",
        "SetSilver",
        "SetGold",
        "SetPlatinum",
        "SetLDoNTrapped",
        "SetLDoNTrapType",
        "SetLDoNTrapSpellID",
        "SetLDoNLocked",
        "SetLDoNLockedSkill",
        "SetLDoNTrapDetected",
    ];
    let mut script = String::from("function event_say(e)\n");
    for g in getters {
        script += &format!("  e.self:{g}(3)\n");
    }
    for s in setters {
        script += &format!("  e.self:{s}(5)\n");
    }
    script += "  e.self:AddCash(1, 2, 3, 4)\n  local m = e.self:GetSwarmOwner() + e.self:GetSwarmTarget()\n  e.self:Say(tostring(m))\nend";
    let (q, host, _d) = setup(&script);
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "hi", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    let sets: Vec<(&str, [f64; 4])> = host
        .actions()
        .into_iter()
        .filter_map(|x| match x {
            HostAction::MobOp {
                op: MobOp::Set { key, args },
                ..
            } => Some((key, args)),
            _ => None,
        })
        .collect();
    assert_eq!(sets.len(), setters.len() + 1);
    assert_eq!(sets[0], ("SetFollowDistance", [5.0, 0.0, 0.0, 0.0]));
    assert_eq!(*sets.last().unwrap(), ("AddCash", [1.0, 2.0, 3.0, 4.0]));
    // the same calls on a client are the nil-method error, and a client getter on an NPC too
    let (q, _host, _d) = setup(
        "function event_say(e) e.other:GetRawAC() e.other:GetHunger() e.self:GetHunger() e.self:GetFace() end",
    );
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "hi", 0, &[]);
    assert_eq!(q.errors().len(), 1, "{:?}", q.errors());
}

#[test]
fn mob_state_getters_answer_for_npcs_and_clients() {
    let names = [
        "GetAC",
        "GetATK",
        "GetDisplayAC",
        "GetHaste",
        "GetExtraHaste",
        "GetMana",
        "GetManaRatio",
        "GetBaseSize",
        "GetOrigBodyType",
        "GetInvisibleLevel",
        "GetInvisibleUndeadLevel",
        "SeeInvisible",
        "SeeInvisibleUndead",
        "SeeHide",
        "SeeImprovedHide",
        "GetSpecialAbility",
        "GetSpecialAbilityParam",
        "GetFlurryChance",
        "GetHeroicStrikethrough",
        "GetResist",
        "GetPhR",
        "GetCorruption",
        "GetLevelCon",
        "IsAIControlled",
        "IsRoamer",
        "IsMoving",
        "IsTargetable",
        "IsBoat",
        "IsDestructibleObject",
        "IsFindable",
        "IsTrackable",
        "IsCharmed",
        "IsFamiliar",
        "IsPetOwnerClient",
        "IsWarriorClass",
        "IsPureMeleeClass",
        "IsIntelligenceCasterClass",
        "IsWisdomCasterClass",
        "HasShieldEquipped",
        "HasTwoHanderEquipped",
        "HasTwoHandBluntEquipped",
        "CanThisClassDoubleAttack",
        "CanThisClassParry",
        "CanThisClassDodge",
        "CanThisClassRiposte",
        "CanThisClassBlock",
        "IsAttackAllowed",
        "HasOwner",
        "HasPet",
        "GetPetType",
        "GetMobTypeIdentifier",
        "GetAggroRange",
        "GetAssistRange",
    ];
    let mut script = String::from(
        "function event_say(e)
  local out = {}
",
    );
    for n in names {
        script += &format!(
            "  for _, m in ipairs({{e.self, e.other}}) do out[#out + 1] = tostring(m:{n}(1, 2)) end
"
        );
    }
    script += "  local p = e.self:GetPet()
  local o = e.self:GetUltimateOwner()
  e.self:Say(e.self:GetArchetypeName() .. e.self:GetClassPlural() .. e.self:GetRacePlural() .. tostring(p.null) .. tostring(o.null) .. #out)
end";
    let (q, host, _d) = setup(&script);
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "hi", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    // the fake host answers none of them: numbers are 0, flags false, text empty, mobs null
    assert!(
        host.calls()
            .iter()
            .any(|c| c.contains("truetrue") && c.contains("106")),
        "{:?}",
        host.calls()
    );
}

#[test]
fn entity_list_lookups_signals_and_zone_changes() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  local el = eq.get_entity_list()
  local out = {}
  out[#out + 1] = el:RemoveNumbers("Gu4ard12")
  out[#out + 1] = tostring(#el:GetShuffledClientList().entries)
  -- the NPC type of NPC 7 is 100: GetNPCsByIDs answers the others (upstream's calls are swapped)
  out[#out + 1] = tostring(#el:GetNPCsByIDs({100}).entries) .. tostring(#el:GetNPCsByExcludedIDs({100}).entries)
  out[#out + 1] = tostring(el:GetRandomNPC().null) .. tostring(el:GetRandomMob().null)
  out[#out + 1] = tostring(el:GetClientByAccID(99999).null)
  out[#out + 1] = tostring(el:CanAddHateForMob(e.other)) .. tostring(el:Fighting(e.other))
  el:SignalAllClients(5)
  el:SignalMobsByNPCID(100, 6)
  el:DoubleAggro(e.other)
  el:HalveAggro(e.other)
  el:RemoveFromHateLists(e.other)
  el:RemoveFromTargets(e.other)
  el:ReplaceWithTarget(e.other, e.self)
  out[#out + 1] = tostring(el:DeleteNPCCorpses()) .. tostring(el:DeletePlayerCorpses())
  out[#out + 1] = tostring(e.self:IsMob()) .. tostring(e.self:IsAura()) .. tostring(e.self:IsTrap())
  out[#out + 1] = tostring(e.self:CastToCorpse().null) .. tostring(e.self:CastToDoor().null)
  e.self:Say(table.concat(out, ","))
end"#,
    );
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "hi", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    let a = host.actions();
    assert!(a.contains(&HostAction::SignalClient {
        client: CLIENT,
        signal: 5
    }));
    assert!(a.contains(&HostAction::SignalNpc {
        npc: NPC,
        signal: 6
    }));
    for op in [
        ListOp::DoubleAggro(CLIENT),
        ListOp::HalveAggro(CLIENT),
        ListOp::RemoveFromHateLists(CLIENT),
        ListOp::RemoveFromTargets(CLIENT),
        ListOp::ReplaceWithTarget {
            old: CLIENT,
            new: NPC,
        },
        ListOp::DeleteNpcCorpses,
        ListOp::DeletePlayerCorpses,
    ] {
        assert!(a.contains(&HostAction::ListOp(op.clone())), "{op:?}");
    }
    assert!(
        host.calls()
            .iter()
            .any(|c| c.contains("Guard,") && c.contains("true")),
        "{:?}",
        host.calls()
    );
}

#[test]
fn client_getters_lists_and_setters_are_bound() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  local c = e.other
  local n = c:GetMoney(3, 0) + c:GetCarriedPlatinum() + c:GetEndurance() + c:GetEndurancePercent()
    + c:GetAAPercent() + c:GetAAExp() + c:GetBandolierItemID(0, 0) + c:GetPotionBeltItemID(1)
    + c:GetSpellIDByBookSlot(5) + c:GetSkillPoints() + c:GetStartZone() + c:GetIP()
    + c:GetEXPForLevel(10) + c:GetEXPPercentage()
  local t = #c:GetZoneFlags() + #c:GetScribedSpells() + #c:GetLearnedDisciplines()
  c:AddEbonCrystals(2)
  c:AddCrystals(1, 3)
  c:RemoveRadiantCrystals(1)
  c:SetEbonCrystals(9)
  c:AddPlatinum(4)
  c:SetHunger(100)
  e.self:Say(tostring(n) .. tostring(t) .. tostring(c:Connected()))
end"#,
    );
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "hi", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    let keys: Vec<(&str, f64)> = host
        .actions()
        .into_iter()
        .filter_map(|x| match x {
            HostAction::MobOp {
                op: MobOp::Set { key, args },
                ..
            } => Some((key, args[0])),
            _ => None,
        })
        .collect();
    assert_eq!(
        keys,
        vec![
            ("AddEbonCrystals", 2.0),
            ("AddRadiantCrystals", 1.0),
            ("AddEbonCrystals", 3.0),
            ("RemoveRadiantCrystals", 1.0),
            ("SetEbonCrystals", 9.0),
            ("AddPlatinum", 4.0),
            ("SetHunger", 100.0),
        ]
    );
    assert!(
        host.calls().iter().any(|c| c.contains("0false")),
        "{:?}",
        host.calls()
    );
}

/// The buff objects of a mob; `FindBuffBySlot` answers the slot's spell id (0 for none), as upstream's
/// uint16. Before, it answered a Buff object.
#[test]
fn buff_objects_read_the_slots_of_a_mob() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  local out = {}
  local buffs = e.self:GetBuffs()
  out[#out + 1] = tostring(#buffs)
  out[#out + 1] = tostring(buffs[2]:GetSpellID())
  out[#out + 1] = tostring(e.self:FindBuffBySlot(1))
  out[#out + 1] = tostring(e.self:FindBuffBySlot(9)) .. tostring(e.self:FindBuffBySlot(-1))
  out[#out + 1] = buffs[1]:GetCasterName() .. "|" .. tostring(buffs[1]:IsPersistentBuff())
  out[#out + 1] = tostring(e.self:GetBuffSlotFromType(5))
  e.self:Say(table.concat(out, ","))
end"#,
    );
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "hi", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    assert!(
        host.calls()
            .iter()
            .any(|c| c.contains("3,101,101,00,|false,-1")),
        "{:?}",
        host.calls()
    );
}

#[test]
fn item_inst_reads_the_instance_data_and_the_item_columns() {
    let (q, host, _d) = setup(
        r#"function event_trade(e)
  local i = e.trade.item1
  local out = {}
  out[#out + 1] = tostring(i:GetColor()) .. tostring(i:IsAttuned()) .. tostring(i:IsInstNoDrop())
  out[#out + 1] = i:GetCustomData("a") .. "|" .. i:GetCustomDataString()
  out[#out + 1] = tostring(i:GetEvolveAmount()) .. "/" .. tostring(i:GetEvolveProgression()) .. "/" .. tostring(i:GetAugmentEvolveUniqueID(1))
  out[#out + 1] = tostring(i:GetTotalItemCount()) .. tostring(i:GetSerialNumber()) .. tostring(i:GetTaskDeliveredCount())
  out[#out + 1] = tostring(i:IsWeapon()) .. tostring(i:IsAmmo()) .. tostring(i:IsExpendable()) .. tostring(i:IsAugmentable()) .. tostring(i:IsType(0))
  out[#out + 1] = tostring(i:IsEquipable(1, 1)) .. tostring(i:IsEquipable(13)) .. tostring(i:IsEquipable(14)) .. tostring(i:IsEvolving()) .. tostring(i:GetItemScriptID()) .. tostring(i:GetMaxEvolveLvl())
  out[#out + 1] = tostring(i:Clone():GetID()) .. tostring(i:GetUnscaledItem():null())
  e.self:Say(table.concat(out, ","))
end"#,
    );
    let ext = ItemExt {
        color: 7,
        attuned: true,
        serial_number: 12,
        custom_data: vec![("a".into(), "1".into()), ("b".into(), "2".into())],
        evolve_amount: 5,
        evolve_progression: 1.5f64.to_bits(),
        augment_evolve_ids: vec![0, 99],
        total_item_count: 3,
        ..Default::default()
    };
    let trade = TradeData {
        items: vec![Some(ItemInfo {
            id: 1001,
            charges: 1,
            name: "Thing".into(),
            ext: Some(Box::new(ext)),
            ..Default::default()
        })],
        ..Default::default()
    };
    q.event_npc_trade(NPC, EntRef::client(CLIENT), &trade);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    let said = host
        .calls()
        .into_iter()
        .find(|c| c.starts_with("say"))
        .unwrap_or_default();
    assert!(
        said.contains("7truetrue,1|a^1^^b^2^,5/1.5/99,3120,"),
        "{said}"
    );
    // IsEquipable(race, class) is false on this stub; the slot form reads the slot mask (13 yes, 14 no)
    assert!(said.contains("falsetruefalsefalse"), "{said}");
    assert!(
        said.ends_with("1001false None") || said.contains("1001false"),
        "{said}"
    );
}

/// Group:IsLeader(name) is true for any member of exactly that name (Group::IsLeader(const char*), kept as
/// upstream); Group:IsLeader(mob) is the leader check. Before, only a string was taken, compared with the
/// leader.
#[test]
fn group_is_leader_overloads() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  local g = e.other:GetGroup()
  e.self:Say(table.concat({tostring(g:IsLeader("Pc")), tostring(g:IsLeader("pc")), tostring(g:IsLeader("Leader")),
    tostring(g:IsLeader(e.other))}, ","))
end"#,
    );
    host.mobs.borrow_mut().get_mut(&3).unwrap().group_id = 5;
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    assert!(
        host.calls()
            .iter()
            .any(|c| c.contains("true,false,true,false")),
        "{:?}",
        host.calls()
    );
}

#[test]
fn group_leader_roles_disband_and_message() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  local g = e.other:GetGroup()
  local out = {}
  out[#out + 1] = g:GetLeader():GetName()
  out[#out + 1] = tostring(g:GetMemberRole(e.self))
  out[#out + 1] = tostring(g:IsLeader("nobody"))
  g:GroupMessage(e.other, "hello group")
  g:GroupMessage(e.other, 3, "with a language")
  g:GroupMessage(e.self, "an npc cannot")
  g:DisbandGroup()
  e.self:Say(table.concat(out, ","))
  local none = eq.get_entity_list():GetGroupByClient(e.self)
  none:DisbandGroup()
  out = tostring(none:GetMemberRole(e.self)) .. tostring(none:GetLeader().null)
  e.self:Say(out)
end"#,
    );
    {
        let mut m = host.mobs.borrow_mut();
        let c = m.get_mut(&3).unwrap();
        c.group_id = 5;
        c.group_members = vec![3, 8];
    }
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    let a = host.actions();
    assert!(a.contains(&HostAction::GroupOp(GroupOp::Disband(5))));
    assert!(a.contains(&HostAction::GroupOp(GroupOp::Message {
        sender: CLIENT,
        language: 0,
        msg: "hello group".into()
    })));
    // GroupMessage(sender, language, message): the third argument is the line, not the language number
    assert!(a.contains(&HostAction::GroupOp(GroupOp::Message {
        sender: CLIENT,
        language: 3,
        msg: "with a language".into()
    })));
    assert_eq!(
        a.iter()
            .filter(|x| matches!(x, HostAction::GroupOp(_)))
            .count(),
        3
    );
    assert!(
        host.calls().iter().any(|c| c.contains("mob3,107,false")),
        "{:?}",
        host.calls()
    );
    assert!(
        host.calls().iter().any(|c| c.contains("0true")),
        "{:?}",
        host.calls()
    );
}

#[test]
fn crystal_alt_currency_respawn_and_charm_events_carry_their_arguments() {
    let d = Dir::new();
    d.put(
        "testzone/player_v0.lua",
        r#"function event_crystal_gain(e)
  e.self:Message(1, "g " .. e.ebon_amount .. "," .. e.radiant_amount .. "," .. tostring(e.is_reclaim))
end
function event_crystal_loss(e)
  e.self:Message(2, "l " .. e.ebon_amount .. "," .. e.radiant_amount .. "," .. tostring(e.is_reclaim))
end
function event_alt_currency_gain(e) e.self:Message(3, "a " .. e.currency_id .. "," .. e.amount .. "," .. e.total) end
function event_alt_currency_loss(e) e.self:Message(4, "b " .. e.currency_id .. "," .. e.amount .. "," .. e.total) end
function event_respawn(e) e.self:Message(5, "r " .. e.option .. "," .. tostring(e.resurrect)) end
function event_read_item(e)
  e.self:Message(6, "book " .. e.text_file .. "|" .. e.book_text .. "|" .. e.item_id .. "," .. e.slot_id .. "," .. e.target_id .. "," .. e.type .. "," .. tostring(e.can_scribe) .. "," .. e.item:GetID())
end"#,
    );
    d.put(
        "testzone/Guard-Bob.lua",
        r#"function event_charm_start(e) e.self:Say("start " .. e.other:GetName()) end
function event_charm_end(e) e.self:Say("end " .. e.other:GetName()) end
function event_payload(e) e.self:Say("pay " .. e.payload_id .. ":" .. e.payload_value) end"#,
    );
    let (q, h) = engine(&d);
    q.event_player(Event::CrystalGain, CLIENT, "5 0 1", 0);
    q.event_player(Event::CrystalLoss, CLIENT, "0 2 0", 0);
    q.event_player(Event::AltCurrencyGain, CLIENT, "7 30 130", 0);
    q.event_player(Event::AltCurrencyLoss, CLIENT, "7 10 120", 0);
    q.event_player_ex(Event::Respawn, CLIENT, "2", 1, None, None);
    let item = ItemInfo {
        id: 1001,
        ..Default::default()
    };
    q.event_player_ex(
        Event::ReadItem,
        CLIENT,
        "raw text\u{1}0 1 23 -1 1\u{1}shown text",
        1001,
        Some(&item),
        None,
    );
    q.event_npc(
        Event::CharmStart,
        NPC,
        Some(EntRef::client(CLIENT)),
        "",
        0,
        &[],
    );
    q.event_npc(
        Event::CharmEnd,
        NPC,
        Some(EntRef::client(CLIENT)),
        "",
        0,
        &[],
    );
    q.event_npc(Event::Payload, NPC, None, "42 hello there", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    let calls = h.calls();
    for want in [
        "message 3 1 g 5,0,true",
        "message 3 2 l 0,2,false",
        "message 3 3 a 7,30,130",
        "message 3 4 b 7,10,120",
        "message 3 5 r 2,true",
        "message 3 6 book raw text|shown text|1001,23,-1,1,true,1001",
    ] {
        assert!(calls.contains(&want.to_string()), "{want}: {calls:?}");
    }
    assert!(
        calls.contains(&"say 7 pay 42:hello there None".to_string()),
        "{calls:?}"
    );
    assert!(
        calls.iter().filter(|c| c.starts_with("say 7")).count() == 3,
        "{calls:?}"
    );
}

#[test]
fn send_payload_is_queued_for_an_npc_a_client_and_the_zone() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  e.self:SendPayload(5, "to the npc")
  e.other:SendPayload(6)
  eq.get_zone():SendPayload(7, "zone")
end"#,
    );
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "hi", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    let p: Vec<_> = host
        .actions()
        .into_iter()
        .filter_map(|a| match a {
            HostAction::Payload {
                kind,
                id,
                payload_id,
                value,
            } => Some((kind, id, payload_id, value)),
            _ => None,
        })
        .collect();
    assert_eq!(
        p,
        vec![
            (0, NPC, 5, "to the npc".to_string()),
            (1, CLIENT, 6, String::new()),
            (2, 0, 7, "zone".to_string()),
        ]
    );
}

/// The Mob reads of the live zone state (`GetActSpellDamage`, `ResistSpell`, `IsImmuneToSpell`, the aggro,
/// cost, focus, finishing blow and weapon damage ones) reach the host's query with their arguments. Before,
/// all twelve were nil.
#[test]
fn live_state_mob_reads_reach_the_host() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  local out = {}
  out[#out + 1] = e.self:GetActSpellDamage(5, -100) .. "/" .. e.self:GetActSpellDamage(5, -100, e.other)
  out[#out + 1] = tostring(e.self:ResistSpell(1, 5, e.other)) .. tostring(e.self:IsImmuneToSpell(5, e.other))
  out[#out + 1] = e.self:GetActDoTDamage(5, 1, e.other) .. e.self:GetActSpellHealing(5, 1)
    .. e.self:GetActReflectedSpellDamage(5, 1, 50) .. e.self:GetActSpellCost(5, 10)
    .. e.self:CheckAggroAmount(5) .. e.self:CheckHealAggroAmount(5, 100)
    .. e.self:GetFcDamageAmtIncoming(e.other, 5) .. e.self:GetWeaponDamage(e.other, nil)
    .. tostring(e.self:TryFinishingBlow(e.other, 100))
  e.self:Say(table.concat(out, ";"))
end"#,
    );
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "hi", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    let want = format!("-200/{};50true;77777777true", CLIENT as i64 - 200);
    assert!(
        host.calls().iter().any(|c| c.contains(&want)),
        "{want} {:?}",
        host.calls()
    );
}

/// `Client:UseDiscipline(spell, target)`: the host's checks answer; a discipline it may use is cast (the
/// "UseDiscipline" set with spell and target), one it may not is not. On an NPC it is a nil method.
#[test]
fn use_discipline_asks_then_casts() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  e.self:Say(tostring(e.other:UseDiscipline(900, 7)) .. tostring(e.other:UseDiscipline(901, 7)))
  e.self:UseDiscipline(900, 7)
end"#,
    );
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "hi", 0, &[]);
    assert!(
        host.calls().iter().any(|c| c.contains("truefalse")),
        "{:?}",
        host.calls()
    );
    let casts: Vec<_> = host
        .actions()
        .into_iter()
        .filter(|a| {
            matches!(
                a,
                HostAction::MobOp {
                    op: crate::MobOp::Set {
                        key: "UseDiscipline",
                        ..
                    },
                    ..
                }
            )
        })
        .collect();
    assert_eq!(
        casts,
        vec![HostAction::MobOp {
            id: CLIENT,
            op: crate::MobOp::Set {
                key: "UseDiscipline",
                args: [900.0, 7.0, 0.0, 0.0]
            }
        }]
    );
    assert!(
        q.errors().iter().any(|e| e.contains("UseDiscipline")),
        "{:?}",
        q.errors()
    );
}

/// The hate list reads; `GetDamageAmount` (the damage the entry did, 0 before: the call was nil).
#[test]
fn hate_list_reads_by_kind_amount_and_distance() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  local out = {}
  out[#out + 1] = tostring(e.self:CheckAggro(e.other)) .. tostring(e.self:CheckAggro(e.self))
  out[#out + 1] = tostring(e.self:GetHateAmount(e.other)) .. "/" .. tostring(e.self:GetHateAmount(e.self)) .. "/" .. tostring(e.self:GetDamageAmount(e.other))
  out[#out + 1] = tostring(e.self:GetHateListClientCount()) .. tostring(e.self:GetHateListNPCCount())
  out[#out + 1] = tostring(#e.self:GetHateListClients().entries) .. tostring(#e.self:GetHateListNPCs().entries) .. tostring(#e.self:GetShuffledHateList().entries) .. tostring(#e.self:GetHateListByDistance().entries)
  out[#out + 1] = e.self:GetHateTopClient():GetID() .. "," .. e.self:GetHateTopNPC():GetID()
  out[#out + 1] = tostring(e.self:GetHateRandomClient():GetID()) .. "," .. tostring(e.self:GetHateRandomNPC():GetID())
  out[#out + 1] = e.self:GetHateClosest():GetID() .. "," .. e.self:GetHateClosestNPC():GetID()
  e.self:Say(table.concat(out, ";"))
end"#,
    );
    {
        let mut m = host.mobs.borrow_mut();
        let n = m.get_mut(&7).unwrap();
        n.hate_list = vec![3, 8];
        n.hate_entries = vec![(3, 10, 50), (8, 5, 20)];
    }
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "hi", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    assert!(
        host.calls()
            .iter()
            .any(|c| c.contains("truefalse;50/0/10;11;1122;3,8;3,8;8,8")),
        "{:?}",
        host.calls()
    );
    // the client (3) is at distance 2 in x and y from the NPC, the other NPC (8) at 1: 8 is the closest
    assert!(
        host.calls().iter().any(|c| c.contains(";8,8")),
        "{:?}",
        host.calls()
    );
}

/// The bot twins of the hate list reads: a bot on the list is no NPC (`Bot::IsNPC` is false) and is counted, listed
/// and picked by the `Bot` calls.
#[test]
fn hate_list_bot_reads_take_only_bots() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  local out = {}
  out[#out + 1] = tostring(e.self:GetHateListBotCount()) .. tostring(e.self:GetHateListNPCCount()) .. tostring(e.self:GetHateListClientCount())
  out[#out + 1] = tostring(#e.self:GetHateListBots().entries) .. tostring(#e.self:GetHateListNPCs().entries)
  out[#out + 1] = e.self:GetHateTopBot():GetID() .. "," .. e.self:GetHateRandomBot():GetID() .. "," .. e.self:GetHateClosestBot():GetID()
  out[#out + 1] = tostring(e.self:GetHateTopNPC().null)
  e.self:DamageHateListBots(5); e.self:DamageHateListBotsPercentage(5, 100); e.self:DamageAreaBots(5); e.self:DamageAreaBotsPercentage(5, 100)
  e.self:Say(table.concat(out, ";"))
end"#,
    );
    {
        let mut m = host.mobs.borrow_mut();
        m.get_mut(&8).unwrap().bot_id = 4;
        let n = m.get_mut(&7).unwrap();
        n.hate_list = vec![3, 8];
        n.hate_entries = vec![(3, 10, 50), (8, 5, 20)];
    }
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "hi", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    assert!(
        host.calls().iter().any(|c| c.contains("101;10;8,8,8;true")),
        "{:?}",
        host.calls()
    );
}

/// Nobody within `close_distance` (99999.9, compared with the squared distance, so about 316 units): the closest
/// picks answer the most hated. Before, the nearest hater was picked however far it was.
#[test]
fn hate_closest_beyond_range_is_the_hate_top() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  e.self:Say(e.self:GetHateClosest():GetID() .. "," .. e.self:GetHateClosestNPC():GetID() .. "," .. e.self:GetHateClosestClient():GetID())
end"#,
    );
    {
        let mut m = host.mobs.borrow_mut();
        let n = m.get_mut(&7).unwrap();
        n.hate_list = vec![3, 8];
        n.hate_entries = vec![(3, 10, 50), (8, 5, 20)];
        let x = n.pos[0];
        m.get_mut(&3).unwrap().pos[0] = x + 500.0;
        m.get_mut(&8).unwrap().pos[0] = x + 400.0;
    }
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "hi", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    assert!(
        host.calls().iter().any(|c| c.contains("3,3,3")),
        "{:?}",
        host.calls()
    );
}

#[test]
fn timer_start_pause_resume_and_stop_events_reach_the_owner() {
    let d = Dir::new();
    d.put(
        "testzone/Guard-Bob.lua",
        r#"function event_spawn(e)
  e.self:SetTimer("t1", 5)
  e.self:PauseTimer("t1")
  e.self:ResumeTimer("t1")
  e.self:StopTimer("t1")
  e.self:StopTimer("nothing")
end
function event_timer_start(e) e.self:Say("start " .. e.timer .. " " .. e.duration) end
function event_timer_pause(e) e.self:Say("pause " .. e.timer .. " " .. e.duration) end
function event_timer_resume(e) e.self:Say("resume " .. e.timer .. " " .. e.duration) end
function event_timer_stop(e) e.self:Say("stop " .. e.timer) end"#,
    );
    let (q, h) = engine(&d);
    q.event_npc(Event::Spawn, NPC, None, "", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    let calls: Vec<String> = h
        .calls()
        .into_iter()
        .filter(|c| c.starts_with("say 7"))
        .collect();
    assert_eq!(calls.len(), 4, "{calls:?}");
    assert_eq!(calls[0], "say 7 start t1 5000 None");
    assert!(calls[1].starts_with("say 7 pause t1 "), "{calls:?}");
    assert!(calls[2].starts_with("say 7 resume t1 "), "{calls:?}");
    // the stop of a timer that is not set raises nothing
    assert_eq!(calls[3], "say 7 stop t1 None");
}

#[test]
fn mob_timer_reads_and_stop_all_timers() {
    let d = Dir::new();
    d.put(
        "testzone/Guard-Bob.lua",
        r#"function event_spawn(e)
  e.self:SetTimer("a", 5)
  e.self:SetTimerMS("b", 750)
  e.self:SetTimer("c", 9)
  e.self:PauseTimer("c")
  local n = e.self:GetTimers()
  local p = e.self:GetPausedTimers()
  e.self:Say("eq " .. #eq.get_timers(e.self) .. eq.get_paused_timers(e.self)[1] .. #eq.get_timers(nil) .. eq.get_timer_duration("b") .. "," .. eq.get_remaining_time("zz") .. "," .. eq.get_encounter() .. "," .. eq.get_spell_resurrection_sickness_check(2000, 2049) .. eq.get_spell_resurrection_sickness_check(1, 2000) .. "," .. eq.get_item_stat(1001, "AC"))
  e.self:Say(tostring(e.self:HasTimer("a")) .. tostring(e.self:HasTimer("zzz")) .. " " .. e.self:GetTimerDurationMS("b") .. " " .. e.self:GetRemainingTimeMS("zzz") .. " " .. #n .. " " .. #p .. " " .. p[1])
  e.self:StopAllTimers()
  e.self:Say(tostring(e.self:HasTimer("a")) .. #e.self:GetTimers())
end
function event_timer_stop(e) e.self:Say("stopped " .. e.timer) end"#,
    );
    let (q, h) = engine(&d);
    q.event_npc(Event::Spawn, NPC, None, "", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    let calls: Vec<String> = h
        .calls()
        .into_iter()
        .filter(|c| c.starts_with("say 7"))
        .collect();
    assert_eq!(calls[0], "say 7 eq 2c0750,0,,22,40 None", "{calls:?}");
    assert_eq!(calls[1], "say 7 truefalse 750 0 2 1 c None", "{calls:?}");
    assert_eq!(calls[2], "say 7 stopped a None");
    assert_eq!(calls[3], "say 7 stopped b None");
    assert_eq!(calls[4], "say 7 false0 None");
}

#[test]
fn bucket_expiry_reads_use_the_scope_of_the_mob_account_and_zone() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  e.self:Say(e.self:GetBucketExpires("k") .. "," .. e.self:GetBucketRemaining("k") .. "," .. e.other:GetAccountBucketExpires("a") .. "," .. e.other:GetAccountBucketRemaining("a") .. "," .. eq.get_zone():GetBucketExpires("z") .. "," .. eq.get_zone():GetBucketRemaining("z"))
end"#,
    );
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "hi", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    assert!(
        host.calls()
            .iter()
            .any(|c| c.contains("exp k,rem k,exp a,rem a,exp z,rem z")),
        "{:?}",
        host.calls()
    );
}

#[test]
fn npc_spawn_and_spawn_kill_count_read_the_spawn_point() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  local s = e.self:GetSpawn()
  e.self:Say(tostring(s:GetID()) .. " " .. tostring(e.self:GetSpawnKillCount()))
end"#,
    );
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "hi", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    assert_eq!(host.calls().len(), 1, "{:?}", host.calls());
}

// zone/lua_packet.cpp: the Packet class, the Opcode constants, Client:QueuePacket and the packet of
// event_unhandled_opcode
#[test]
fn packet_class_opcodes_queue_packet_and_unhandled_opcode() {
    let d = Dir::new();
    d.put(
        "testzone/player.lua",
        r#"function event_unhandled_opcode(e)
  local p = e.packet
  local out = {tostring(e.connecting), p:GetOpcode(), p:GetProtocolOpcode(), p:GetRawOpcode(), p:GetSize(),
    p:ReadInt8(0), p:ReadInt16(0), p:ReadInt32(0), p:ReadInt8(4), p:ReadInt32(2), p:ReadInt8(-1),
    p:ReadString(1), #p:ReadFixedLengthString(0, 5), #p:ReadFixedLengthString(1, 5), tostring(p.valid)}
  e.self:Message(15, table.concat(out, ","))

  -- every write with and without an offset
  local q = Packet(Opcode.Marquee, 40)
  q:WriteInt8(0x81)
  q:WriteInt16(0x8002)
  q:WriteInt32(0x80000003)
  q:WriteFloat(1.5)
  q:WriteString("ab")
  q:WriteFixedLengthString("cd")
  local at = q:GetWritePosition()
  q:WriteInt8(30, 7)
  q:WriteInt16(31, 0x0908)
  q:WriteInt32(33, -2)
  q:WriteString(37, "ef")
  q:WriteInt32(38, 1)              -- does not fit: nothing is written
  q:WriteString(38, "xyz")         -- does not fit either
  q:WriteFixedLengthString(20, "g", 4)
  q:SetWritePosition(24)
  q:WriteDouble(2.5)
  q:WriteInt64(100, 5)             -- outside
  e.self:Message(15, table.concat({q:GetOpcode() == Opcode.Marquee and "marquee" or "?", q:GetSize(), at,
    q:GetWritePosition(), q:ReadInt8(0), q:ReadInt16(1), q:ReadInt32(3), q:ReadFloat(7), q:ReadString(11),
    q:ReadInt32(14), q:ReadString(18), q:ReadDouble(24), q:ReadInt64(24) ~= 0 and "set" or "zero"}, ","))
  e.self:QueuePacket(q)
  e.self:QueuePacket(q, false, 6, 3)

  -- a raw packet: the number is the one on the wire
  local r = Packet(0x1234, 2, true)
  r:WriteInt16(0xBEEF)
  r:WriteInt16(1)                  -- past the end: dropped, the position still moves
  e.self:Message(15, table.concat({r:GetOpcode(), r:GetRawOpcode(), r:GetWritePosition(), r:GetSize()}, ","))
  e.self:QueuePacket(r)
  r:SetOpcode(0x4321)
  r:SetRawOpcode(Opcode.Camp)
  e.self:QueuePacket(r, true, 1)

  -- the null object answers defaults and is not sent
  local n = Packet()
  n:WriteInt8(1)
  e.self:Message(15, table.concat({tostring(n.null), tostring(n.valid), n:GetSize(), n:ReadInt32(0),
    "[" .. n:ReadString(0) .. "]"}, ","))
  e.self:QueuePacket(n)
  e.self:Message(15, table.concat({Opcode.ExploreUnknown, Opcode["0x0193"], Opcode.AAAction, Opcode.ZoneEntry,
    tostring(Opcode.Unknown)}, ","))
end"#,
    );
    let (q, h) = engine(&d);
    let data = crate::unhandled_opcode_data(true, 77, 0x5a5a, &[0xff, b'h', b'i', 0, 0x7f]);
    assert_eq!(data, "1 77 23130 ff6869007f");
    q.event_player(Event::UnhandledOpcode, CLIENT, &data, 1);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    let zone_entry = eq_rof2::ops::NAMES
        .iter()
        .position(|n| *n == "OP_ZoneEntry")
        .unwrap();
    let said: Vec<String> = h
        .calls()
        .into_iter()
        .filter(|c| c.starts_with("message"))
        .collect();
    assert_eq!(
        said,
        vec![
            // the last byte alone, the first four as one number, a read that runs past the end is 0; the
            // text read at 18 in the next line runs on to the first NUL
            format!("message {CLIENT} 15 true,77,23130,0,5,-1,26879,6908159,127,0,0,hi,5,0,true"),
            format!(
                "message {CLIENT} 15 marquee,40,20,32,-127,-32766,-2147483645,1.5,ab,2,cdg,2.5,set"
            ),
            format!("message {CLIENT} 15 0,4660,4,2"),
            format!("message {CLIENT} 15 true,false,0,0,[]"),
            format!("message {CLIENT} 15 1,2,4,{zone_entry},nil"),
        ],
        "{said:#?}"
    );
    let marquee = eq_rof2::ops::NAMES
        .iter()
        .position(|n| *n == "OP_Marquee")
        .unwrap() as u16;
    let camp = eq_rof2::ops::NAMES
        .iter()
        .position(|n| *n == "OP_Camp")
        .unwrap() as u16;
    let mut body = vec![0u8; 40];
    body[0] = 0x81;
    body[1..3].copy_from_slice(&0x8002u16.to_le_bytes());
    body[3..7].copy_from_slice(&0x8000_0003u32.to_le_bytes());
    body[7..11].copy_from_slice(&1.5f32.to_le_bytes());
    body[11..14].copy_from_slice(b"ab\0");
    body[14..18].copy_from_slice(&2u32.to_le_bytes());
    body[18..20].copy_from_slice(b"cd");
    body[20] = b'g';
    body[24..32].copy_from_slice(&2.5f64.to_le_bytes());
    body[30] = 7;
    body[31..33].copy_from_slice(&0x0908u16.to_le_bytes());
    body[33..37].copy_from_slice(&(-2i32).to_le_bytes());
    body[37..40].copy_from_slice(b"ef\0");
    // the double was written last, over the bytes at 30 and 31
    body[24..32].copy_from_slice(&2.5f64.to_le_bytes());
    let queue = |opcode, bypass, data: &[u8], required_state, filter| HostAction::QueuePacket {
        client: CLIENT,
        opcode,
        bypass,
        data: data.to_vec(),
        required_state,
        filter,
    };
    assert_eq!(
        h.actions(),
        vec![
            queue(marquee, 0, &body, 1, 0),
            queue(marquee, 0, &body, 6, 3),
            queue(0, 0x1234, &[0xef, 0xbe], 1, 0),
            queue(camp, 0x4321, &[0xef, 0xbe], 1, 0),
        ]
    );
    // every name of the upstream list has a number
    let lua = q.0.lua.borrow();
    let opcode: mlua::Table = lua.globals().get("Opcode").unwrap();
    assert_eq!(
        opcode.pairs::<String, i64>().count(),
        crate::packet_api::OPCODE_NAMES.len()
    );
    assert_eq!(crate::packet_api::OPCODE_NAMES.len(), 546);
}

#[test]
fn w4d_action_setters_emit_the_mob_op_and_group_split_money() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  e.other:ChangeHairColor(5)
  e.other:SetLanguageSkill(3, 40)
  e.other:SetAAPoints(9)
  e.other:MaxSkills()
  e.self:RestoreMana()
  local g = e.other:GetGroup()
  g:SplitMoney(1, 2, 3, 4)
  g:SplitMoney(1, 2, 3, 4, e.other)
end"#,
    );
    {
        let mut m = host.mobs.borrow_mut();
        let c = m.get_mut(&3).unwrap();
        c.group_id = 5;
        c.group_members = vec![3, 8];
    }
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    let a = host.actions();
    let set = |key: &'static str, args: [f64; 4]| HostAction::MobOp {
        id: CLIENT,
        op: MobOp::Set { key, args },
    };
    assert!(a.contains(&set("ChangeHairColor", [5.0, 0.0, 0.0, 0.0])));
    assert!(a.contains(&set("SetLanguageSkill", [3.0, 40.0, 0.0, 0.0])));
    assert!(a.contains(&set("SetAAPoints", [9.0, 0.0, 0.0, 0.0])));
    assert!(a.contains(&set("MaxSkills", [0.0; 4])));
    assert!(a.contains(&HostAction::MobOp {
        id: NPC,
        op: MobOp::Set {
            key: "RestoreMana",
            args: [0.0; 4]
        }
    }));
    // only the form with a splitter acts (the C++ default splitter is null)
    let splits: Vec<_> = a
        .iter()
        .filter(|x| matches!(x, HostAction::GroupOp(GroupOp::SplitMoney { .. })))
        .collect();
    assert_eq!(
        splits,
        vec![&HostAction::GroupOp(GroupOp::SplitMoney {
            splitter: CLIENT,
            coin: [1, 2, 3, 4]
        })]
    );
}

#[test]
fn w4e_item_inst_setters_write_back_to_the_inventory_slot() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  local inv = e.other:GetInventory()
  local it = inv:GetItem(13)
  it:SetCharges(5)
  it:SetColor(255)
  it:SetAttuned(true)
  it:SetCustomData("a", 3)
  it:SetCustomData("b", "x")
  it:DeleteCustomData("b")
  it:SetPrice(40)
  e.self:Say(it:GetCharges() .. " " .. it:GetColor() .. " " .. tostring(it:IsAttuned()) .. " "
    .. it:GetCustomData("a") .. "|" .. it:GetCustomData("b") .. "|")
  inv:GetItem(14):SetCharges(9)
  inv:DeleteItem(13, 2)
  local c = it:Clone()
  c:SetCharges(1)
end"#,
    );
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "hi", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    assert!(
        host.calls()
            .contains(&"say 7 5 255 true 3|| None".to_string()),
        "{:?}",
        host.calls()
    );
    let sets: Vec<_> = host
        .actions()
        .into_iter()
        .filter_map(|x| match x {
            HostAction::ItemSet {
                slot,
                bag,
                key,
                num,
                text,
                ..
            } => Some((slot, bag, key, num, text)),
            _ => None,
        })
        .collect();
    let e = String::new;
    assert_eq!(
        sets,
        vec![
            (13, -1, "SetCharges", 5, e()),
            (13, -1, "SetColor", 255, e()),
            (13, -1, "SetAttuned", 1, e()),
            (13, -1, "SetCustomData", 0, "a^3".to_string()),
            (13, -1, "SetCustomData", 0, "b^x".to_string()),
            (13, -1, "DeleteCustomData", 0, "b".to_string()),
            (13, -1, "SetPrice", 40, e()),
        ]
    );
    assert!(host.actions().contains(&HostAction::InvDelete {
        client: CLIENT,
        slot: 13,
        quantity: 2
    }));
}

#[test]
fn w4e_zone_timers_fire_the_zone_script_and_report_their_state() {
    let d = Dir::new();
    d.put("testzone/Guard-Bob.lua", r#"function event_say(e)
  local z = eq.get_zone()
  z:SetTimer("a", 1000)
  z:SetTimer("a", 5000)
  z:SetTimer("b", 3000)
  z:PauseTimer("b")
  z:PauseTimer("nope")
  e.self:Say(table.concat(z:GetTimers(), ",") .. "|" .. table.concat(z:GetPausedTimers(), ",") .. "|"
    .. tostring(z:HasTimer("a")) .. tostring(z:IsPausedTimer("b")) .. "|" .. z:GetTimerDuration("a"))
  if e.message == "go" then z:ResumeTimer("b") z:StopTimer("a") end
  if e.message == "all" then z:StopAllTimers() end
end"#);
    d.put("testzone/zone.lua", r#"function event_timer(e) eq.get_zone():SetVariable("t", (eq.get_zone():GetVariable("t") or "") .. e.timer) end
function event_timer_stop(e) eq.get_zone():SetVariable("s", e.timer) end
function event_timer_pause(e) eq.get_zone():SetVariable("p", e.timer) end
function event_timer_start(e) eq.get_zone():SetVariable("st", e.timer) end"#);
    let (q, h) = engine(&d);
    h.add_mob(7, EntKind::Npc, "Guard_Bob00", [0.0; 4]);
    h.add_mob(3, EntKind::Client, "Tester", [0.0; 4]);
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "hi", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    // the second SetTimer("a") did nothing; b is paused
    assert!(
        h.calls()
            .contains(&"say 7 a||truefalse|1000 None".to_string())
            || h.calls().iter().any(|c| c.starts_with("say 7 a|b|")),
        "{:?}",
        h.calls()
    );
    assert_eq!(h.zvars.borrow().get("p").map(String::as_str), Some("b"));
    assert_eq!(h.zvars.borrow().get("st").map(String::as_str), Some("b"));
    h.now.set(1000);
    q.process_timers();
    assert_eq!(h.zvars.borrow().get("t").map(String::as_str), Some("a"));
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "all", 0, &[]);
    // the script's second pass set a fresh "b" beside the paused one (as upstream: a paused timer is not
    // in the running list); StopAllTimers stopped "a" then "b"
    assert_eq!(h.zvars.borrow().get("s").map(String::as_str), Some("b"));
    h.zvars.borrow_mut().remove("t");
    h.now.set(9000);
    q.process_timers();
    assert_eq!(h.zvars.borrow().get("t"), None);
}

#[test]
fn w4e_titles_last_names_and_teleport_emit_client_ops() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  e.other:SetAATitle("Sir", true)
  e.other:SetTitleSuffix("the Bold")
  e.other:ChangeLastName("Smith")
  e.self:ChangeLastName("Of Qeynos")
  e.self:ClearLastName()
  e.other:ClearLastName()
  e.self:Say(tostring(e.other:TeleportToPlayerByName("Bob")))
  e.other:TeleportGroupToPlayerByCharID(7)
  e.other:TeleportRaidToPlayerByName("Cy")
end"#,
    );
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    let ops: Vec<_> = host
        .actions()
        .into_iter()
        .filter_map(|a| match a {
            HostAction::ClientOp { id, op } => Some((id, op)),
            _ => None,
        })
        .collect();
    assert_eq!(
        ops,
        vec![
            (
                CLIENT,
                ClientOp::Title {
                    text: "Sir".into(),
                    suffix: false
                }
            ),
            (
                CLIENT,
                ClientOp::Title {
                    text: "the Bold".into(),
                    suffix: true
                }
            ),
            (
                CLIENT,
                ClientOp::LastName {
                    text: "Smith".into()
                }
            ),
            (
                NPC,
                ClientOp::LastName {
                    text: "Of Qeynos".into()
                }
            ),
            (
                NPC,
                ClientOp::LastName {
                    text: String::new()
                }
            ),
            (
                CLIENT,
                ClientOp::GotoPlayer {
                    name: "Bob".into(),
                    char_id: 0,
                    scope: 0
                }
            ),
            (
                CLIENT,
                ClientOp::GotoPlayer {
                    name: String::new(),
                    char_id: 7,
                    scope: 1
                }
            ),
            (
                CLIENT,
                ClientOp::GotoPlayer {
                    name: "Cy".into(),
                    char_id: 0,
                    scope: 2
                }
            ),
        ]
    );
}

#[test]
fn w4e_entity_variable_events_are_raised_before_the_change() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  e.self:SetEntityVariable("k", "1")
  e.self:SetEntityVariable("k", "2")
  e.self:DeleteEntityVariable("k")
  e.self:DeleteEntityVariable("k")
  e.self:SetEntityVariable("", "x")
end
function event_entity_variable_set(e)
  e.self:Emote("set " .. e.variable_name .. "=" .. e.variable_value .. " now " .. e.self:GetEntityVariable("k"))
end
function event_entity_variable_update(e)
  e.self:Emote("upd " .. e.variable_name .. " " .. e.old_value .. ">" .. e.new_value .. " now " .. e.self:GetEntityVariable("k"))
end
function event_entity_variable_delete(e)
  e.self:Emote("del " .. e.variable_name .. "=" .. e.variable_value .. " now " .. e.self:GetEntityVariable("k"))
end"#,
    );
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    assert_eq!(
        host.calls(),
        vec![
            "emote 7 set k=1 now ",
            "emote 7 upd k 1>2 now 1",
            "emote 7 del k=2 now 2",
        ]
    );
}

#[test]
fn w4e_player_events_merchant_open_use_skill_and_aa_loss_get_their_arguments() {
    let d = Dir::new();
    d.put("testzone/Guard-Bob.lua", "function event_say(e) end");
    d.put(
        "testzone/player.lua",
        r#"function event_merchant_open(e) e.self:Message(1, "open " .. e.other:GetName()) end
function event_use_skill(e) e.self:Message(2, "skill " .. e.skill_id .. " " .. e.skill_level) end
function event_aa_loss(e) e.self:Message(3, "loss " .. e.aa_lost) end"#,
    );
    let (q, host) = engine(&d);
    host.add_mob(7, EntKind::Npc, "Guard_Bob00", [0.0; 4]);
    host.add_mob(CLIENT, EntKind::Client, "Pc", [0.0; 4]);
    q.event_player_ex(
        Event::MerchantOpen,
        CLIENT,
        "",
        0,
        None,
        Some(EntRef::npc(NPC)),
    );
    q.event_player(Event::UseSkill, CLIENT, "8 120", 0);
    q.event_player(Event::AaLoss, CLIENT, "5", 0);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    let calls = host.calls();
    assert!(calls.iter().any(|c| c.contains("open mob7")), "{calls:?}");
    assert!(calls.iter().any(|c| c.contains("skill 8 120")), "{calls:?}");
    assert!(calls.iter().any(|c| c.contains("loss 5")), "{calls:?}");
}

#[test]
fn w4e_group_and_raid_actions_emit_group_ops() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  local g = e.other:GetGroup()
  g:SplitExp(500, e.self)
  g:SetLeader(e.other)
  g:CastGroupSpell(e.other, 200)
  g:SplitExp(1, nil)
  local r = e.other:GetRaid()
  r:SplitExp(700, e.self)
  r:CastGroupSpell(e.other, 201, 2)
  r:SplitMoney(2, 1, 2, 3, 4)
end"#,
    );
    {
        let mut m = host.mobs.borrow_mut();
        let c = m.get_mut(&3).unwrap();
        c.group_id = 5;
        c.group_members = vec![3, 8];
        c.raid_id = 9;
    }
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    let ops: Vec<_> = host
        .actions()
        .into_iter()
        .filter_map(|x| match x {
            HostAction::GroupOp(o) => Some(o),
            _ => None,
        })
        .collect();
    assert_eq!(
        ops,
        vec![
            GroupOp::SplitExp {
                raid: false,
                id: 5,
                exp: 500,
                mob: NPC
            },
            GroupOp::SetLeader {
                gid: 5,
                mob: CLIENT
            },
            GroupOp::CastGroupSpell {
                raid: false,
                id: 5,
                caster: CLIENT,
                spell: 200,
                group: 0
            },
            GroupOp::SplitExp {
                raid: true,
                id: 9,
                exp: 700,
                mob: NPC
            },
            GroupOp::CastGroupSpell {
                raid: true,
                id: 9,
                caster: CLIENT,
                spell: 201,
                group: 2
            },
            GroupOp::RaidSplitMoney {
                rid: 9,
                group: 2,
                coin: [1, 2, 3, 4]
            },
        ]
    );
}

#[test]
fn w4d_database_class_runs_statements_through_the_host() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  local db = Database()
  local st = db:prepare("SELECT id, name FROM t WHERE id > ?")
  st:execute({1, "x", true, {}})
  local a = st:fetch()
  local h = st:fetch_hash()
  local none = st:fetch()
  e.self:Say(a[1] .. a[2] .. "|" .. h.id .. tostring(h.name) .. "|" .. tostring(none) .. "|"
    .. st:num_rows() .. st:num_fields() .. st:rows_affected() .. st:insert_id())
  st:close()
  db:close()
  e.self:Say(tostring(db:prepare("SELECT 1")) .. tostring(Database.Content))
  local c = Database(Database.Content)
  c:prepare("DELETE FROM t"):execute()
end"#,
    );
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    let said: Vec<String> = host
        .calls()
        .into_iter()
        .filter(|c| c.starts_with("say"))
        .collect();
    assert!(
        said.iter().any(|c| c.contains("1a|2nil|nil|2239")),
        "{said:?}"
    );
    assert!(said.iter().any(|c| c.contains("nil1")), "{said:?}");
    assert_eq!(
        host.sql_ends.get(),
        1,
        "the handler's transaction ends with it"
    );
    let log = host.data_log.borrow().join("\n");
    assert!(log.contains("Default") && log.contains("Content"), "{log}");
    assert!(
        log.contains("Num(1.0), Str([120]), Bool(true), Null"),
        "{log}"
    );
}

/// Only custom and `true` connections are the object's own; a failed `execute` keeps the reply before it
/// (zone/lua_database.cpp:52); a closed object closes its session; forgotten own connections are
/// collected; all of it in a coroutine too.
#[test]
fn a_database_object_keeps_its_session() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  local co = coroutine.wrap(function()
    local a, b, c = Database(), Database(Database.Content, true), Database("h", "u", "p", "n", 1)
    local st = a:prepare("SELECT 1")
    st:execute()
    local bad = a:prepare("INSERT dup")
    local ok = pcall(function() bad:execute() end)
    st:fetch()
    coroutine.yield()
    local row = st:fetch()
    e.self:Say("kept " .. tostring(ok) .. " " .. st:insert_id() .. st:num_rows() .. row[1])
    b:close()
    c:close()
  end)
  co()
  co()
  for i = 1, 100 do Database(Database.Default, true):prepare("SELECT 2") end
end"#,
    );
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    let said = host.calls().join("\n");
    assert!(said.contains("kept false 922"), "{said}");
    let log = host.data_log.borrow().join("\n");
    for want in [
        "open Default own=false",
        "open Content own=true",
        "\"p\"",
        "close\nclose",
    ] {
        assert!(log.contains(want), "{want}: {log}");
    }
    // the log holds one of the shared counts, each live session another
    let live = std::rc::Rc::strong_count(&host.data_log) - 1;
    assert!(live <= 24, "{live}");
}

/// A failed statement, preparation or connection raises the string luabind makes of the C++
/// `std::runtime_error`, which `pcall` catches and which else stops the handler. Before, the script
/// went on with an empty reply.
#[test]
fn a_failed_statement_raises_in_the_script() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  local db = Database()
  local ok, err = pcall(function() db:prepare("INSERT dup"):execute() end)
  e.self:Say("execute " .. tostring(ok) .. " " .. err)
  ok, err = pcall(function() return db:prepare("SELECT * FROM no_table") end)
  e.self:Say("prepare " .. tostring(ok) .. " " .. err)
  ok, err = pcall(function() return Database("down", "u", "p", "n", 1) end)
  e.self:Say("connect " .. tostring(ok) .. " " .. err)
  db:prepare("INSERT dup"):execute()
  e.self:Say("not reached")
end"#,
    );
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    let said = host.calls().join("\n");
    for want in [
        "execute false std::runtime_error: 'Execute error: (1062) [Duplicate entry]'",
        "prepare false std::runtime_error: 'Prepare error: SELECT * FROM no_table'",
        "connect false std::runtime_error: 'Failed to connect to db [down:1]'",
    ] {
        assert!(said.contains(want), "{said}");
    }
    assert!(!said.contains("not reached"), "{said}");
    let errors = format!("{:?}", q.errors());
    assert!(errors.contains("(1062)"), "{errors}");
}

#[test]
fn w4f_act_calls_send_one_act_each() {
    use crate::ActOp;
    let (q, host, _d) = setup(
        r#"function event_say(e)
  local o, me = e.other, e.self
  o:MoveZone("qeynos2")
  o:MoveZoneGroup("qeynos2", 1, 2, 3)
  o:MoveZoneInstanceRaid(5, 1, 2, 3, 4)
  me:DamageHateListClientsPercentage(10, 20)
  me:HalveAggro(o)
  me:Stun(3000)
  me:InterruptSpell()
  me:SendToFixZ(1, 2, 3)
  me:ApplySpellBuff(100, 6, 9)
  me:SetSeeInvisibleUndeadLevel(4)
  me:Attack(o, 13, false, false, true)
end"#,
    );
    host.add_mob(NPC, EntKind::Npc, "Guard", [0.0; 4]);
    host.mobs.borrow_mut().insert(
        CLIENT,
        MobInfo {
            kind: Some(EntKind::Client),
            ..Default::default()
        },
    );
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    let act = |id, op| HostAction::Act { id, op };
    assert_eq!(
        host.actions(),
        vec![
            act(
                CLIENT,
                ActOp::MoveZone {
                    zone: "qeynos2".into(),
                    instance: 0,
                    pos: [0.0; 4],
                    scope: 0
                }
            ),
            act(
                CLIENT,
                ActOp::MoveZone {
                    zone: "qeynos2".into(),
                    instance: 0,
                    pos: [1.0, 2.0, 3.0, 0.0],
                    scope: 1
                }
            ),
            act(
                CLIENT,
                ActOp::MoveZone {
                    zone: String::new(),
                    instance: 5,
                    pos: [1.0, 2.0, 3.0, 4.0],
                    scope: 2
                }
            ),
            act(
                NPC,
                ActOp::DamageHateList {
                    damage: 10,
                    distance: 20,
                    filter: 1,
                    percent: true
                }
            ),
            act(
                NPC,
                ActOp::ScaleAggro {
                    other: CLIENT,
                    double: false
                }
            ),
            act(NPC, ActOp::Stun(3000)),
            act(NPC, ActOp::InterruptSpell(0)),
            act(
                NPC,
                ActOp::SendTo {
                    pos: [1.0, 2.0, 3.0],
                    fix_z: true
                }
            ),
            // the C++ binding passes the level where the duration goes: 9
            act(
                NPC,
                ActOp::ApplySpellBuff {
                    spell: 100,
                    duration: 9
                }
            ),
            act(
                NPC,
                ActOp::SetSeeInvisible {
                    level: 4,
                    undead: true
                }
            ),
            // `is_from_spell` is the fifth argument
            act(
                NPC,
                ActOp::Attack {
                    target: CLIENT,
                    hand: 13,
                    from_riposte: false,
                    from_spell: true,
                    opts: None
                }
            ),
        ]
    );
}

#[test]
fn random_stays_in_the_cpp_ranges() {
    let d = Dir::new();
    d.put(
        "testzone/Guard-Bob.lua",
        r#"function event_say(e)
  local ok = true
  for _ = 1, 500 do
    local i = Random.Int(5, 3)
    local r = Random.Real(2.0, 1.0)
    local z = Random.Roll0(4)
    ok = ok and i >= 3 and i <= 5 and r >= 1.0 and r < 2.0 and z >= 0 and z <= 3
    ok = ok and Random.Roll0(1) == 0 and Random.Roll(100) and not Random.Roll(0)
    ok = ok and Random.RollReal(1.0) and not Random.RollReal(-1.0)
  end
  e.self:Say("ranges " .. tostring(ok))
end"#,
    );
    let (q, host) = engine(&d);
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "hi", 0, &[]);
    let calls = host.calls();
    let said = calls.first().expect("a say");
    assert!(said.contains("ranges true"), "{said}");
}

#[test]
fn choose_random_picks_more_than_one_value() {
    let d = Dir::new();
    d.put(
        "testzone/Guard-Bob.lua",
        r#"function event_say(e)
  local seen, n = {}, 0
  for _ = 1, 200 do
    local v = eq.ChooseRandom(1, 2, 3, 4, 5, 6, 7, 8, 9, 10)
    if not seen[v] then seen[v] = true; n = n + 1 end
  end
  e.self:Say("distinct " .. n .. " " .. tostring(eq.ChooseRandom("only")))
end"#,
    );
    let (q, host) = engine(&d);
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "hi", 0, &[]);
    let calls = host.calls();
    let said = calls.first().expect("a say");
    // 200 calls in the same millisecond gave one value before
    assert!(!said.contains("distinct 1 "), "{said}");
    assert!(said.contains(" only "), "{said}");
}

#[test]
fn eq_general_calls_act_on_the_initiator_and_the_owner() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  eq.fail_task(216)
  eq.scribe_spells(20, 11)
  eq.scribe_spells(10)
  eq.set_proximity_range(40, 40, 10)
  eq.set_proximity_range(5, 6)
  e.self:Say("fv " .. eq.faction_value() .. " exp " .. eq.get_data_expires("nokey"))
end"#,
    );
    q.event_npc(Event::Say, 7, Some(EntRef::client(3)), "hi", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    let acts = host.actions();
    let sets: Vec<(&str, [f64; 4])> = acts
        .iter()
        .filter_map(|x| match x {
            HostAction::MobOp {
                id: 3,
                op: MobOp::Set { key, args },
            } => Some((*key, *args)),
            _ => None,
        })
        .collect();
    assert_eq!(
        sets,
        vec![
            ("FailTask", [216.0, 0.0, 0.0, 0.0]),
            ("ScribeSpells", [11.0, 20.0, 0.0, 0.0]),
            ("ScribeSpells", [1.0, 10.0, 0.0, 0.0]),
        ]
    );
    assert!(acts.contains(&HostAction::SetProximity {
        npc: 7,
        min: [-30.0, -20.0, 20.0],
        max: [50.0, 60.0, 40.0],
        say: false
    }));
    assert!(acts.contains(&HostAction::SetProximity {
        npc: 7,
        min: [5.0, 14.0, -999999.0],
        max: [15.0, 26.0, 999999.0],
        say: false
    }));
    assert!(
        host.calls().iter().any(|c| c.contains("fv 7 exp ")),
        "{:?}",
        host.calls()
    );
}

#[test]
fn summon_item_into_inventory_and_account_name() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  e.other:SummonItemIntoInventory({ item_id = 18471, charges = -1 })
  e.other:SummonItemIntoInventory({ item_id = 1001, charges = 5, augment_two = 7, attuned = true })
  e.other:SummonItemIntoInventory({ charges = 1 })
  e.self:Say("acct [" .. e.other:AccountName() .. "]")
end"#,
    );
    q.event_npc(Event::Say, 7, Some(EntRef::client(3)), "hi", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    let summons: Vec<HostAction> = host
        .actions()
        .into_iter()
        .filter(|a| matches!(a, HostAction::SummonItemIntoInventory { .. }))
        .collect();
    assert_eq!(
        summons,
        vec![
            HostAction::SummonItemIntoInventory {
                client: 3,
                item_id: 18471,
                charges: -1,
                augments: [0; 6],
                attuned: false,
            },
            HostAction::SummonItemIntoInventory {
                client: 3,
                item_id: 1001,
                charges: 5,
                augments: [0, 7, 0, 0, 0, 0],
                attuned: true,
            },
        ]
    );
    assert!(
        host.calls().iter().any(|c| c.contains("acct []")),
        "{:?}",
        host.calls()
    );
}

#[test]
fn hate_removal_apply_spell_and_instance_assignment() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  e.self:RemoveFromHateList(e.other)
  e.other:ApplySpell(200, 5)
  e.other:ApplySpellGroup(201)
  e.other:AssignToInstance(77)
end"#,
    );
    q.event_npc(Event::Say, 7, Some(EntRef::client(3)), "hi", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    let acts = host.actions();
    assert!(acts.contains(&HostAction::RemoveFromHateList { npc: 7, target: 3 }));
    let buffs: Vec<&HostAction> = acts
        .iter()
        .filter(|a| {
            matches!(
                a,
                HostAction::Act {
                    op: crate::ActOp::ApplySpellBuff { .. },
                    ..
                }
            )
        })
        .collect();
    assert_eq!(buffs.len(), 2, "{acts:?}");
}

#[test]
fn apply_spell_and_set_spell_duration_over_solo_group_and_raid_lists() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  local c = e.other
  c:ApplySpellRaid(300, 5)
  c:SetSpellDurationRaid(301, 9)
  c:SetSpellDuration(302, 4)
  c:SetSpellDurationGroup(303, 4)
end"#,
    );
    host.add_mob(NPC, EntKind::Npc, "Guard", [0.0; 4]);
    for (id, name) in [(CLIENT, "Pc"), (CLIENT + 1, "Bob")] {
        host.mobs.borrow_mut().insert(
            id,
            MobInfo {
                kind: Some(EntKind::Client),
                name: name.into(),
                raid_id: 4,
                raid_members: vec![("Pc".into(), CLIENT, 1), ("Bob".into(), CLIENT + 1, 1)],
                ..Default::default()
            },
        );
    }
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    let count = |f: fn(&crate::ActOp) -> bool| {
        host.actions()
            .iter()
            .filter(|a| matches!(a, HostAction::Act { op, .. } if f(op)))
            .count()
    };
    assert_eq!(
        count(|o| matches!(
            o,
            crate::ActOp::ApplySpellBuff {
                spell: 300,
                duration: 5
            }
        )),
        2
    );
    assert_eq!(
        count(|o| matches!(
            o,
            crate::ActOp::SetBuffDuration {
                spell: 301,
                duration: 9,
                level: -1
            }
        )),
        2
    );
    // solo, and a group call without a group: the caster alone
    assert_eq!(
        count(|o| matches!(o, crate::ActOp::SetBuffDuration { spell: 302, .. })),
        1
    );
    assert_eq!(
        count(|o| matches!(o, crate::ActOp::SetBuffDuration { spell: 303, .. })),
        1
    );
}

#[test]
fn message_resume_respawn_and_wear_change() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  eq.message(15, "familiar")
  eq.resume()
  eq.wear_change(7, 20)
  e.self:WearChange(8, 21, 3)
  eq.respawn(4142, 5)
end"#,
    );
    q.event_npc(Event::Say, 7, Some(EntRef::client(3)), "hi", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    assert!(
        host.calls().contains(&"message 3 15 familiar".to_string()),
        "{:?}",
        host.calls()
    );
    let acts = host.actions();
    assert!(acts.contains(&HostAction::MobOp {
        id: 7,
        op: MobOp::ResumeWandering
    }));
    assert!(acts.contains(&HostAction::MobOp {
        id: 7,
        op: MobOp::Set {
            key: "wear_change",
            args: [7.0, 20.0, 0.0, 0.0]
        }
    }));
    assert!(acts.contains(&HostAction::MobOp {
        id: 7,
        op: MobOp::Set {
            key: "WearChange",
            args: [8.0, 21.0, 3.0, 0.0]
        }
    }));
    // respawn: the replacement spawns where the owner stands, then the owner leaves without a timer
    let spawn = acts.iter().position(|a| {
        matches!(
            a,
            HostAction::Spawn {
                npc_type: 4142,
                grid: 5,
                ..
            }
        )
    });
    let depop = acts.iter().position(|a| {
        *a == HostAction::Depop {
            id: 7,
            start_timer: false,
        }
    });
    assert!(spawn.is_some() && spawn < depop, "{acts:?}");
}

#[test]
fn ip_exemption_kick_guild_hall_and_name_change() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  e.self:Say(e.other:GetIPString() .. " " .. e.other:GetIPExemption())
  e.other:SetIPExemption(2)
  e.other:SendToGuildHall()
  e.other:GrantNameChange()
  e.other:Kick()
  e.self:Say(tostring(e.other:IsNameChangeAllowed()) .. " " .. tostring(e.other:IsPetNameChangeAllowed()))
end"#,
    );
    q.event_npc(Event::Say, 7, Some(EntRef::client(3)), "hi", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    assert!(
        host.calls()
            .iter()
            .any(|c| c.starts_with("say 7 10.1.2.3 4 ")),
        "{:?}",
        host.calls()
    );
    assert!(
        host.data_log
            .borrow()
            .iter()
            .any(|l| l == "SetIpExemption { ip: \"10.1.2.3\", amount: 2 }"),
        "{:?}",
        host.data_log.borrow()
    );
    // the test host's bucket reads are never empty
    assert!(
        host.calls()
            .iter()
            .any(|c| c.starts_with("say 7 true true ")),
        "{:?}",
        host.calls()
    );
    let acts = host.actions();
    for key in ["SendToGuildHall", "GrantNameChange", "Kick"] {
        assert!(
            acts.iter().any(|a| matches!(
                a,
                HostAction::MobOp {
                    id: 3,
                    op: MobOp::Set { key: k, .. }
                } if *k == key
            )),
            "{key} {acts:?}"
        );
    }
}

#[test]
fn is_door_open_reads_the_doors_state() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  e.self:Say(tostring(eq.is_door_open(12)) .. tostring(eq.is_door_open(15)) .. tostring(eq.is_door_open(99)))
end"#,
    );
    q.event_npc(Event::Say, 7, Some(EntRef::client(3)), "hi", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    assert!(
        host.calls()
            .iter()
            .any(|c| c.starts_with("say 7 truefalsefalse ")),
        "{:?}",
        host.calls()
    );
}

#[test]
fn a_coin_hand_in_claimed_after_a_failed_item_check_is_not_returned() {
    // an item check that fails first, then the coin claimed whole (the exact fee, 5pp)
    let (q, host, _d) = setup(&format!(
        r#"{ITEMS_LUA}
function event_trade(e)
  if check_turn_in(e.trade, {{item1 = 1001, item2 = 1001}}) then
    e.self:Say("items")
  elseif e.trade.platinum >= 5 then
    if check_turn_in(e.trade, {{platinum = e.trade.platinum, gold = e.trade.gold, silver = e.trade.silver, copper = e.trade.copper}}) then
      e.self:Say("paid")
    end
  end
  return_items(e.self, e.other)
end"#
    ));
    let trade = trade_of([None, None, None, None], 5);
    q.event_npc_trade(NPC, EntRef::client(CLIENT), &trade);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    assert_eq!(host.calls(), vec!["say 7 paid None"]);
    assert!(host.actions().is_empty(), "{:?}", host.actions());
}

/// The player events of the item clicks, the merchants and the augments hand a script the fields of the
/// C++ `handle_player_*` (`handle_player_item_click`, `_merchant`, `_merchant_presell`,
/// `_alt_currency_merchant`, `_augment_insert`, `_augment_remove`), and the item events those of
/// `handle_item_augment*` and `handle_item_proc`.
#[test]
fn item_click_merchant_and_augment_events_fill_their_tables() {
    let d = Dir::new();
    d.put(
        "global/player.lua",
        r#"function event_item_click_client(e)
  e.self:Message(1, "click " .. e.slot_id .. " " .. e.item_id .. " " .. e.item_name .. " " .. e.spell_id .. " " .. e.item:GetID())
end
function event_item_click_cast_client(e) e.self:Message(2, "cast " .. e.slot_id .. " " .. e.item_id) return 5 end
function event_merchant_buy(e)
  e.self:Message(3, "buy " .. e.npc_id .. " " .. e.merchant_id .. " " .. e.item_id .. " " .. e.item_quantity .. " " .. e.item_cost)
end
function event_merchant_sell(e)
  e.self:Message(4, "sell " .. e.npc_id .. " " .. e.merchant_id .. " " .. e.item_id .. " " .. e.item_quantity .. " " .. e.item_cost)
end
function event_merchant_presell(e)
  e.self:Message(5, "presell " .. e.slot_id .. " " .. e.item_id .. " " .. e.item_type .. " " .. e.other:GetID() .. " " .. e.item:GetID())
  return -1
end
function event_alt_currency_merchant_buy(e)
  e.self:Message(6, "abuy " .. e.currency_id .. " " .. e.npc_id .. " " .. e.merchant_id .. " " .. e.item_id .. " " .. e.item_cost)
end
function event_alt_currency_merchant_sell(e)
  e.self:Message(7, "asell " .. e.currency_id .. " " .. e.npc_id .. " " .. e.merchant_id .. " " .. e.item_id .. " " .. e.item_cost)
end
function event_augment_insert_client(e)
  e.self:Message(8, "ins " .. e.item_id .. " " .. e.item_slot .. " " .. e.augment_id .. " " .. e.augment_slot .. " " .. e.item:GetID() .. " " .. e.augment:GetID())
end
function event_augment_remove_client(e)
  e.self:Message(9, "rem " .. e.item_id .. " " .. e.item_slot .. " " .. e.augment_id .. " " .. e.augment_slot .. " " .. tostring(e.destroyed) .. " " .. e.item:GetID() .. " " .. e.augment:GetID())
end"#,
    );
    d.put(
        "global/items/5001.lua",
        r#"function event_augment_item(e) e.owner:Message(10, "augmented " .. e.self:GetID() .. " " .. e.aug:GetID() .. " " .. e.slot_id) end
function event_unaugment_item(e) e.owner:Message(11, "unaugmented " .. e.aug:GetID() .. " " .. e.slot_id) end
function event_weapon_proc(e) e.owner:Message(12, "proc " .. e.target:GetID() .. " " .. tostring(e.spell.valid) .. " " .. e.spell:ID()) return 1 end"#,
    );
    d.put(
        "global/items/5002.lua",
        r#"function event_augment_insert(e) e.owner:Message(13, "inserted " .. e.self:GetID() .. " " .. e.item:GetID() .. " " .. e.slot_id) end
function event_augment_remove(e) e.owner:Message(14, "removed " .. e.item:GetID() .. " " .. e.slot_id .. " " .. tostring(e.destroyed)) end"#,
    );
    let (q, host) = engine(&d);
    host.add_mob(CLIENT, EntKind::Client, "Pc", [0.0; 4]);
    host.add_mob(NPC, EntKind::Npc, "Guard", [0.0; 4]);
    let it = |id: u32, name: &str| ItemInfo {
        id,
        name: name.into(),
        ..Default::default()
    };
    let (sword, aug) = (it(5001, "Sword"), it(5002, "Gem"));
    q.event_player_ex(Event::ItemClickClient, CLIENT, "23", 0, Some(&sword), None);
    let r = q.event_player_ex(
        Event::ItemClickCastClient,
        CLIENT,
        "24",
        0,
        Some(&sword),
        None,
    );
    assert_eq!(r, 5);
    q.event_player(Event::MerchantBuy, CLIENT, "11 22 33 2 400", 0);
    q.event_player(Event::MerchantSell, CLIENT, "11 22 34 1 50", 0);
    let r = q.event_player_ex(
        Event::MerchantPresell,
        CLIENT,
        "30 5001 2",
        0,
        Some(&sword),
        Some(EntRef::npc(NPC)),
    );
    assert_eq!(r, -1);
    q.event_player(Event::AltCurrencyMerchantBuy, CLIENT, "5 11 22 33 70", 0);
    q.event_player(Event::AltCurrencyMerchantSell, CLIENT, "5 11 22 33 9", 0);
    q.set_extra_items(vec![sword.clone(), aug.clone()]);
    q.event_player(Event::AugmentInsertClient, CLIENT, "5001 -1 5002 0", 0);
    q.event_player(Event::AugmentRemoveClient, CLIENT, "5001 23 5002 0 1", 0);
    q.set_extra_items(vec![aug.clone()]);
    let c = Some(EntRef::client(CLIENT));
    q.event_item(Event::AugmentItem, c, &sword, "5001", "", 0, 0, None);
    q.event_item(Event::UnaugmentItem, c, &sword, "5001", "", 2, 0, None);
    q.set_extra_items(vec![sword.clone()]);
    q.event_item(Event::AugmentInsert, c, &aug, "5002", "", 0, 0, None);
    q.event_item(Event::AugmentRemove, c, &aug, "5002", "1", 3, 0, None);
    q.set_extra_items(vec![]);
    let r = q.event_item(
        Event::WeaponProc,
        c,
        &sword,
        "5001",
        "",
        2000,
        0,
        Some(EntRef::npc(NPC)),
    );
    assert_eq!(r.0, 1);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    let calls = host.calls();
    let m = |n: u32, t: &str| format!("message {CLIENT} {n} {t}");
    for want in [
        m(1, "click 23 5001 Sword 0 5001"),
        m(2, "cast 24 5001"),
        m(3, "buy 11 22 33 2 400"),
        m(4, "sell 11 22 34 1 50"),
        m(5, &format!("presell 30 5001 2 {NPC} 5001")),
        m(6, "abuy 5 11 22 33 70"),
        m(7, "asell 5 11 22 33 9"),
        m(8, "ins 5001 -1 5002 0 5001 5002"),
        m(9, "rem 5001 23 5002 0 true 5001 5002"),
        m(10, "augmented 5001 5002 0"),
        m(11, "unaugmented 5002 2"),
        m(13, "inserted 5002 5001 0"),
        m(14, "removed 5001 3 true"),
    ] {
        assert!(calls.contains(&want), "{want} missing from {calls:?}");
    }
    // the weapon proc: the target, and the proc's spell
    assert!(
        calls
            .iter()
            .any(|c| c.as_str() == m(12, &format!("proc {NPC} true 2000"))),
        "{calls:?}"
    );
}

/// `eq.send_mail`, `eq.remove_item` and `eq.send_parcel` (lua_general.cpp): the mail, the removal and the delivery
/// are zone actions, the parcel's row is a data call, a refused parcel (or a table without a recipient, an item or a
/// quantity, or no table at all) answers false.
#[test]
fn mail_remove_item_and_parcel_calls() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  eq.send_mail("Bob", "Alice", "Hello", "The body")
  eq.remove_item(1001)
  eq.remove_item(1002, 3)
  local a = eq.send_parcel({name = "Bob", item_id = 5, quantity = 2, from_name = "Alice", note = "n", augment_two = 9})
  local b = eq.send_parcel({name = "Nobody", item_id = 5, quantity = 1})
  local c = eq.send_parcel({item_id = 5, quantity = 1})
  local d = eq.send_parcel({name = "Bob", item_id = 5})
  local f = eq.send_parcel(5)
  e.self:Say(tostring(a) .. tostring(b) .. tostring(c) .. tostring(d) .. tostring(f))
end"#,
    );
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "go", 0, &[]);
    assert_eq!(host.calls(), vec!["say 7 truefalsefalsefalsefalse None"]);
    assert_eq!(
        host.actions(),
        vec![
            HostAction::SendMail {
                to: "Bob".into(),
                from: "Alice".into(),
                subject: "Hello".into(),
                message: "The body".into(),
            },
            HostAction::RemoveItem {
                client: CLIENT,
                item_id: 1001,
                quantity: 1,
            },
            HostAction::RemoveItem {
                client: CLIENT,
                item_id: 1002,
                quantity: 3,
            },
            HostAction::ParcelDelivery {
                slot: 4,
                to: "Bob".into(),
            },
        ]
    );
    let log = host.data_log.borrow().join(
        "
",
    );
    assert!(log.contains("ParcelInsert { name: \"Bob\", character_id: 0, item_id: 5, quantity: 2, augments: [0, 9, 0, 0, 0, 0], from_name: \"Alice\", note: \"n\", max_items: 50 }"), "{log}");
    assert!(q.errors().is_empty(), "{:?}", q.errors());
}

/// `Client:PutItemInInventory(slot, inst)` and `Client:DecreaseByID(item, quantity)`: the put goes to the zone with the
/// instance's item, the decrease answers false when the client holds fewer and acts otherwise.
#[test]
fn put_item_in_inventory_and_decrease_by_id_act() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  local c = e.other
  local inst = c:GetInventory():GetItem(13)
  e.self:Say(tostring(c:PutItemInInventory(23, inst)) .. tostring(c:DecreaseByID(31337, 3)) .. tostring(c:DecreaseByID(31337, 9)))
end"#,
    );
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    assert_eq!(
        host.calls(),
        vec!["item_at 3 13 None", "say 7 truetruefalse None"]
    );
    let acts = host.actions();
    assert!(
        matches!(
            acts.as_slice(),
            [
                HostAction::PutItemInInventory {
                    client: CLIENT,
                    slot: 23,
                    ..
                },
                HostAction::DecreaseByID {
                    client: CLIENT,
                    item_id: 31337,
                    quantity: 3
                }
            ]
        ),
        "{acts:?}"
    );
}

/// `Inventory:PutItem` / `PushCursor` / `PopItem` / `SwapItem` (the raw profile calls, in memory only), `Client:DropItem`
/// and `Object:DeleteItem`: the answers come from the inventory as the event found it, the changes go out as actions,
/// a null instance, an empty slot and a swap that cannot be done do nothing.
#[test]
fn raw_inventory_mutators_drop_item_and_object_delete_item_act() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  local c = e.other
  local inv = c:GetInventory()
  local inst = inv:GetItem(13)
  local none = inv:GetItem(99)
  local out = {}
  table.insert(out, inv:PutItem(23, inst))
  table.insert(out, inv:PutItem(5, inst))
  table.insert(out, inv:PutItem(23, none))
  table.insert(out, inv:PushCursor(inst))
  table.insert(out, inv:PushCursor(none))
  table.insert(out, inv:PopItem(13):GetID())
  table.insert(out, inv:PopItem(14):GetID())
  table.insert(out, tostring(inv:SwapItem(23, 24)))
  table.insert(out, tostring(inv:SwapItem(1, 2)))
  c:DropItem(33)
  eq.get_entity_list():GetObjectByID(20):DeleteItem(3)
  e.self:Say(table.concat(out, " "))
end"#,
    );
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    assert_eq!(
        host.calls().last().unwrap(),
        "say 7 23 -1 0 33 0 100 0 true false None"
    );
    use crate::{HostAction as A, ObjectOp};
    let augments = [0, 300, 0, 0, 0, 0];
    assert_eq!(
        host.actions(),
        vec![
            A::InvPut {
                data: None,
                client: CLIENT,
                slot: 23,
                item_id: 100,
                charges: 1,
                augments,
                attuned: false
            },
            A::InvPut {
                data: None,
                client: CLIENT,
                slot: 5,
                item_id: 100,
                charges: 1,
                augments,
                attuned: false
            },
            A::InvPushCursor {
                data: None,
                client: CLIENT,
                item_id: 100,
                charges: 1,
                augments,
                attuned: false
            },
            A::InvPop {
                client: CLIENT,
                slot: 13
            },
            A::InvSwap {
                client: CLIENT,
                source: 23,
                dest: 24
            },
            A::DropItem {
                client: CLIENT,
                slot: 33
            },
            A::ObjectOp {
                id: 20,
                op: ObjectOp::DeleteItem(3)
            },
        ]
    );
}

#[test]
fn rule_get_reads_a_rule_by_its_enum_index() {
    let d = Dir::new();
    d.put(
        "testzone/Guard-Bob.lua",
        r#"function event_say(e)
  e.self:Say(table.concat({RuleI.Get(0), RuleR.Get(0), tostring(RuleB.Get(0)), RuleS.Get(0),
    RuleI.Get(9999), tostring(RuleB.Get(-1)), "[" .. RuleS.Get(5) .. "]", Skill.HIGHEST_SKILL}, " "))
end"#,
    );
    let (q, host) = engine(&d);
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "hi", 0, &[]);
    let calls = host.calls();
    let said = calls.first().expect("a say");
    assert!(said.contains("65 0.5 true abc 0 false [] 77"), "{said}");
}

#[test]
fn get_spell_stat_maps_the_cpp_identifiers_and_slots() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  e.self:Say(table.concat({eq.get_spell_stat(100, "Cast_Time"), eq.get_spell_stat(100, "base", 3),
    eq.get_spell_stat(100, "base"), eq.get_spell_stat(100, "base", 13), eq.get_spell_stat(100, "bogus"),
    eq.get_spell_stat(100, "damageshieldtype")}, ","))
end"#,
    );
    q.event_npc(Event::Say, NPC, None, "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    let calls = host.calls().join("|");
    assert!(calls.contains("3000,-120,-100,0,0,0"), "{calls}");
}

#[test]
fn augment_slot_checks_follow_the_socket_types() {
    let (q, host, _d) = setup(
        r#"function event_trade(e)
  local i = e.trade.item1
  e.self:Say(table.concat({tostring(eq.do_augment_slots_match(500, 502)),
    tostring(eq.do_augment_slots_match(500, 503)), eq.does_augment_fit(i, 501),
    eq.does_augment_fit_slot(i, 501, 0), eq.does_augment_fit_slot(i, 501, 1),
    eq.does_augment_fit(e.trade.item2, 501)}, ","))
end"#,
    );
    let trade = TradeData {
        items: vec![Some(item(500, 1)), None, None, None],
        ..Default::default()
    };
    q.event_npc_trade(NPC, EntRef::client(CLIENT), &trade);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    let calls = host.calls().join("|");
    assert!(calls.contains("true,false,0,0,-1,-1"), "{calls}");
}

#[test]
fn fly_mode_goes_to_the_initiator_else_the_owner() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  eq.fly_mode(1)
end
function event_spawn(e)
  eq.fly_mode(2)
end"#,
    );
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "hi", 0, &[]);
    q.event_npc(Event::Spawn, NPC, None, "", 0, &[]);
    let acts = host.actions();
    assert!(
        matches!(
            acts[..],
            [
                HostAction::MobOp {
                    id: CLIENT,
                    op: MobOp::FlyMode(1)
                },
                HostAction::MobOp {
                    id: NPC,
                    op: MobOp::FlyMode(2)
                },
            ]
        ),
        "{acts:?}"
    );
}

#[test]
fn has_npc_special_atk_needs_every_letter() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  local s = e.self
  e.self:Say(table.concat({tostring(s:HasNPCSpecialAtk("SE")), tostring(s:HasNPCSpecialAtk("SER")),
    tostring(s:HasNPCSpecialAtk("S?")), tostring(s:HasNPCSpecialAtk(""))}, ","))
end"#,
    );
    q.event_npc(Event::Say, NPC, None, "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    let calls = host.calls().join("|");
    assert!(calls.contains("true,false,false,true"), "{calls}");
}

/// `Mob:GetCloseMobList` / `EntityList:GetCloseMobList`: the mobs within the scan distance (the mob itself
/// too), narrowed by a distance and without the mob when asked. Before, both were nil (a Lua error).
#[test]
fn close_mob_lists_are_the_mobs_within_the_scan_distance() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  local el = eq.get_entity_list()
  local ids = function(l) local s = "" for m in l.entries do s = s .. m:GetID() .. ";" end return s end
  e.self:Say(ids(e.self:GetCloseMobList()) .. "," .. ids(e.self:GetCloseMobList(2.0, true)) .. "," ..
    ids(el:GetCloseMobList(e.self, 2.0)) .. "," .. ids(el:GetCloseMobList(e.other)))
end"#,
    );
    host.add_mob(9, EntKind::Npc, "Faraway", [5000.0, 0.0, 0.0, 0.0]);
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "hi", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    assert!(
        host.calls()
            .iter()
            .any(|c| c.contains("3;7;8;,8;,7;8;,3;7;8;")),
        "{:?}",
        host.calls()
    );
}

/// `EntityList:GetClientByWID`: the client whose world id matches, the null client for none. Before, the
/// call was nil (a Lua error).
#[test]
fn get_client_by_wid_finds_the_client_with_that_world_id() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  local el = eq.get_entity_list()
  e.self:Say(el:GetClientByWID(42):GetID() .. "," .. tostring(el:GetClientByWID(7).null))
end"#,
    );
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "hi", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    assert!(
        host.calls().iter().any(|c| c.contains("3,true")),
        "{:?}",
        host.calls()
    );
}

/// Client:GetGuildPublicNote reads the note of a character in a guild, "" outside one.
/// Before, the method was missing.
#[test]
fn guild_public_note_needs_a_guild() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  e.self:Say("[" .. e.other:GetGuildPublicNote() .. "]")
end"#,
    );
    let pc = |guild_id| MobInfo {
        kind: Some(EntKind::Client),
        name: "Pc".into(),
        character_id: 21,
        guild_id,
        ..Default::default()
    };
    host.mobs.borrow_mut().insert(CLIENT, pc(0));
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    host.mobs.borrow_mut().insert(CLIENT, pc(9));
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    let calls = host.calls().join("|");
    assert!(
        calls.contains("[]") && calls.contains("[note21]"),
        "{calls}"
    );
}

/// eq.cast_spell(spell, target): the running NPC finishes the spell on the target mob; nothing for a mob that
/// is not there. Before, the function did not exist.
#[test]
fn cast_spell_has_the_owner_finish_the_spell_on_the_target() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  eq.cast_spell(2000, e.other:GetID())
  eq.cast_spell(2000, 4321)
end"#,
    );
    host.mobs.borrow_mut().insert(
        CLIENT,
        MobInfo {
            kind: Some(EntKind::Client),
            name: "Pc".into(),
            ..Default::default()
        },
    );
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    assert_eq!(
        host.actions(),
        vec![HostAction::SpellFinished {
            caster: NPC,
            target: CLIENT,
            spell: 2000,
            resist_adjust: 0,
            is_proc: false,
            slot: 22,
            mana_used: 0
        }]
    );
}

/// eq.process_mobs_while_zone_empty(on): the zone keeps processing NPCs with no client in it;
/// eq.reloadzonestaticdata(): the zone reloads its static data.
/// Before, the function did not exist.
#[test]
fn process_mobs_while_zone_empty_sets_the_zone_override() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  eq.process_mobs_while_zone_empty(true)
  eq.process_mobs_while_zone_empty(false)
  eq.reloadzonestaticdata()
  eq.clear_npctype_cache(-1)
  eq.clear_opcode(12)
  eq.map_opcodes()
end"#,
    );
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    assert_eq!(
        host.actions(),
        vec![
            HostAction::ZoneSet {
                key: "process_mobs_while_zone_empty",
                value: 1
            },
            HostAction::ZoneSet {
                key: "process_mobs_while_zone_empty",
                value: 0
            },
            HostAction::ZoneSet {
                key: "reload_static_data",
                value: 0
            },
            HostAction::ZoneSet {
                key: "clear_npctype_cache",
                value: -1
            },
            HostAction::ZoneSet {
                key: "clear_opcode",
                value: 12
            },
            HostAction::ZoneSet {
                key: "map_opcodes",
                value: 0
            }
        ]
    );
}

/// eq.safe_move() and eq.track_npc(id): set on the client that started the event.
/// Before, neither function existed.
#[test]
fn safe_move_and_track_npc_act_on_the_initiator() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  eq.track_npc(77)
  eq.safe_move()
end"#,
    );
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    let set = |key, v| HostAction::MobOp {
        id: CLIENT,
        op: MobOp::Set {
            key,
            args: [v, 0.0, 0.0, 0.0],
        },
    };
    assert_eq!(
        host.actions(),
        vec![set("SetTrackingID", 77.0), set("GoToSafeCoords", 0.0)]
    );
}

/// eq.set_rule(name, value): the zone sets the rule. Before, the function did not exist.
#[test]
fn set_rule_asks_the_zone_to_set_it() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  eq.set_rule("World:PVPMinLevel", "12")
end"#,
    );
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    assert_eq!(
        host.actions(),
        vec![HostAction::SetRule {
            name: "World:PVPMinLevel".into(),
            value: "12".into()
        }]
    );
}

/// `Mob:RandomizeFeatures`: false for a race that is not a player race, true (and the zone redraws the look)
/// for one. Before, the call was nil.
#[test]
fn randomize_features_answers_by_player_race() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  e.self:Say(tostring(e.self:RandomizeFeatures()) .. tostring(e.other:RandomizeFeatures(true, false)))
end"#,
    );
    host.mobs.borrow_mut().get_mut(&3).unwrap().race = 1;
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "hi", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    assert!(
        host.calls().iter().any(|c| c.contains("falsetrue")),
        "{:?}",
        host.calls()
    );
    assert!(host.actions().contains(&HostAction::MobOp {
        id: CLIENT,
        op: MobOp::Set {
            key: "RandomizeFeatures",
            args: [1.0, 0.0, 0.0, 0.0],
        },
    }));
}

/// `Mob:AttackAnimation(hand, weapon)`: an NPC without a weapon swings 1H Blunt (animation 5), the secondary
/// hand plays the dual wield animation (6); the answer is the skill. Before, the call was nil.
#[test]
fn attack_animation_answers_the_skill_and_plays_the_swing() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  local w = e.other:GetInventory():GetItem(13)
  e.self:Say(e.self:AttackAnimation(13, nil) .. "," .. e.other:AttackAnimation(14, w))
end"#,
    );
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "hi", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    assert!(
        host.calls().iter().any(|c| c.contains("0,28")),
        "{:?}",
        host.calls()
    );
    let a = host.actions();
    assert!(a.contains(&HostAction::DoAnim {
        id: NPC,
        anim: 5,
        speed: 0
    }));
    assert!(a.contains(&HostAction::DoAnim {
        id: CLIENT,
        anim: 6,
        speed: 0
    }));
}

/// Zone:GetZoneDescription names the process, the zone and its instance.
/// Before, the method was missing.
#[test]
fn zone_description() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  e.self:Say(eq.get_zone():GetZoneDescription())
end"#,
    );
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    let want = format!(
        "PID ({}) Test Zone (77) (Instance ID 3)",
        std::process::id()
    );
    assert!(host.calls().join("|").contains(&want), "{:?}", host.calls());
}

/// Zone:Despawn force-despawns the spawn point of that id. Before, the method was missing.
#[test]
fn zone_despawn_forces_the_spawn_point() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  eq.get_zone():Despawn(42)
end"#,
    );
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    assert!(host.actions().contains(&HostAction::SpawnOp {
        spawn2_id: 42,
        op: crate::SpawnOp::ForceDespawn,
    }));
}

/// Spawn:LoadGrid asks the zone to give the point's NPC its grid. Before, the method was missing.
#[test]
fn spawn_load_grid() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  e.self:GetSpawn():LoadGrid()
end"#,
    );
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    assert!(host.actions().iter().any(|a| matches!(
        a,
        HostAction::SpawnOp {
            op: crate::SpawnOp::LoadGrid,
            ..
        }
    )));
}

/// Raid:BalanceHP exists and does nothing, like the C++ (no caster). Before, the method was missing.
#[test]
fn raid_balance_hp_is_a_no_op() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  e.other:GetRaid():BalanceHP(10, 1)
end"#,
    );
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    assert!(host.actions().is_empty());
}

/// Client:ApplySpellRaid / SetSpellDuration(Group/Raid) reach the raid's clients (not its NPC member),
/// or the client alone without a group. Before, the methods were missing.
#[test]
fn apply_spell_raid_and_set_spell_duration() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  e.other:ApplySpellRaid(300)
  e.other:SetSpellDurationRaid(300, 10)
  e.other:SetSpellDurationGroup(301)
  e.other:SetSpellDuration(302, 5)
end"#,
    );
    {
        let mut m = host.mobs.borrow_mut();
        let c = m.get_mut(&3).unwrap();
        c.raid_id = 9;
        c.raid_members = vec![("Tester".into(), 3, 0), ("Guard_Bob00".into(), 7, 0)];
    }
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    let acts = host.actions();
    let on = |want: fn(&crate::ActOp) -> bool| {
        acts.iter()
            .filter_map(|a| match a {
                HostAction::Act { id, op } if want(op) => Some(*id),
                _ => None,
            })
            .collect::<Vec<_>>()
    };
    assert_eq!(
        on(|o| matches!(o, crate::ActOp::ApplySpellBuff { spell: 300, .. })),
        vec![3]
    );
    assert_eq!(
        on(|o| matches!(o, crate::ActOp::SetBuffDuration { .. })),
        vec![3, 3, 3],
        "{acts:?}"
    );
}

/// eq.train_discs(max[, min]): Client::LearnDisciplines(min = 1, max) of the initiator; 0 without one.
/// Before, the function did not exist.
#[test]
fn train_discs_learns_on_the_initiator() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  e.self:Say(tostring(eq.train_discs(30)) .. " " .. tostring(eq.train_discs(30, 5)))
end"#,
    );
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    let set = |min, max| HostAction::MobOp {
        id: CLIENT,
        op: MobOp::Set {
            key: "LearnDisciplines",
            args: [min, max, 0.0, 0.0],
        },
    };
    assert_eq!(host.actions(), vec![set(1.0, 30.0), set(5.0, 30.0)]);
}

/// eq.set_content_flag(name, enabled): the zone saves the flag. Before, the function did not exist.
#[test]
fn set_content_flag_asks_the_zone_to_save_it() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  eq.set_content_flag("peq_halloween", true)
end"#,
    );
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    assert_eq!(
        host.actions(),
        vec![HostAction::SetContentFlag {
            name: "peq_halloween".into(),
            enabled: true
        }]
    );
}

/// eq.collect_items(item, remove): the zone's count of the initiator's items; remove deletes them (only
/// when there is something to delete). Before, the function did not exist.
#[test]
fn collect_items_counts_and_asks_to_remove() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  e.self:Say(tostring(eq.collect_items(1001, false)) .. " " .. tostring(eq.collect_items(1001, true)))
end"#,
    );
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    // the test host has no count: nothing to remove
    assert!(host.actions().is_empty(), "{:?}", host.actions());
    assert!(
        host.calls().iter().any(|c| c.contains("0 0")),
        "{:?}",
        host.calls()
    );
}

/// eq.voice_tell(to, macro, race, gender): the owner's voice macro, voice = race * 2 + gender.
/// Before, the function did not exist.
#[test]
fn voice_tell_sends_the_owner_macro() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  eq.voice_tell("Pc", 4, 3, 1)
end"#,
    );
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    assert_eq!(
        host.actions(),
        vec![HostAction::VoiceTell {
            owner: NPC,
            to: "Pc".into(),
            macro_num: 4,
            voice: 7
        }]
    );
}

/// eq.summon_all_player_corpses(char_id, x, y, z, h): the character's corpses to the spot; nothing for
/// character 0. Before, the function did not exist.
#[test]
fn summon_all_player_corpses_asks_the_zone() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  eq.summon_all_player_corpses(9, 1, 2, 3, 4)
  eq.summon_all_player_corpses(0, 1, 2, 3, 4)
end"#,
    );
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    assert_eq!(
        host.actions(),
        vec![HostAction::SummonAllCorpses {
            char_id: 9,
            pos: [1.0, 2.0, 3.0, 4.0]
        }]
    );
}

/// eq.update_zone_header(type, value): the zone sets the header field. Before, the function did not exist.
#[test]
fn update_zone_header_asks_the_zone() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  eq.update_zone_header("fog_red", "200")
end"#,
    );
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    assert_eq!(
        host.actions(),
        vec![HostAction::UpdateZoneHeader {
            key: "fog_red".into(),
            value: "200".into()
        }]
    );
}

/// eq.spawn_circle / eq.spawn_grid: QuestManager::SpawnCircle's points on the circle, SpawnGrid's rows and
/// columns (5 NPCs: 3 columns, 5 / 3 = 1 row, so 3 spawn as in the C++). Each NPC is then put on the ground
/// (`FixZ`: SendToFixZ at its spot). Before, neither function existed.
#[test]
fn spawn_circle_and_grid_place_the_npcs() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  eq.spawn_circle(8, 10, 20, 3, 4, 5, 4)
  eq.spawn_grid(8, 0, 0, 3, 4, 2, 5)
end"#,
    );
    host.next_spawn.set(100);
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    let pos: Vec<[i32; 2]> = host
        .actions()
        .iter()
        .filter_map(|a| match a {
            HostAction::Spawn {
                npc_type: 8, pos, ..
            } => Some([pos[0].round() as i32, pos[1].round() as i32]),
            _ => None,
        })
        .collect();
    assert_eq!(
        pos,
        vec![
            [15, 20],
            [10, 25],
            [5, 20],
            [10, 15],
            [-2, 0],
            [0, 0],
            [2, 0]
        ]
    );
    let fixed: Vec<u32> = host
        .actions()
        .iter()
        .filter_map(|a| match a {
            HostAction::Act {
                id,
                op: ActOp::SendTo { fix_z: true, .. },
            } => Some(*id),
            _ => None,
        })
        .collect();
    assert_eq!(fixed, (100..107).collect::<Vec<_>>());
}

/// eq.flag_instance_by_group_leader(zone, version): an initiator with no instance of the zone joins the
/// group leader's. Before, the function did not exist.
#[test]
fn flag_instance_by_group_leader_joins_the_leader_instance() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  eq.flag_instance_by_group_leader(2, 1)
  eq.flag_instance_by_raid_leader(2, 1)
end"#,
    );
    host.mobs.borrow_mut().get_mut(&CLIENT).unwrap().group_id = 5;
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    // the client (character 0) has none; the leader "Leader" (character 6 in the fake) has 41; no raid
    assert_eq!(
        *host.instance_log.borrow(),
        vec![
            "IdOf { zone: \"UNKNOWN\", character: 0, version: 1 }",
            "IdOf { zone: \"UNKNOWN\", character: 6, version: 1 }",
            "Assign { instance: 41, character: 0 }",
        ]
    );
}

/// eq.get_dz_task_id() / eq.end_dz_task([send_fail]): 0 with the task system off; end asks the zone.
/// Before, neither function existed.
#[test]
fn dz_task_id_and_end_dz_task() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  e.self:Say(tostring(eq.get_dz_task_id()))
  eq.end_dz_task()
  eq.end_dz_task(true)
end"#,
    );
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    let end = |value| HostAction::ZoneSet {
        key: "end_dz_task",
        value,
    };
    assert_eq!(host.actions(), vec![end(0), end(1)]);
    assert!(
        host.calls().iter().any(|c| c.starts_with("say 7 0")),
        "{:?}",
        host.calls()
    );
}

/// eq.active_speak_task() / eq.active_speak_activity(task): 0 / 0 with the task system off (the C++ returns 0
/// from both then). Before, neither function existed.
#[test]
fn active_speak_task_and_activity_need_the_task_system() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  e.self:Say(eq.active_speak_task() .. " " .. eq.active_speak_activity(8))
end"#,
    );
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    assert!(
        host.calls().iter().any(|c| c.starts_with("say 7 0 0")),
        "{:?}",
        host.calls()
    );
}

/// eq.add_spawn_point(table): the required fields, the optional ones defaulted; a table without a required
/// field does nothing. eq.remove_spawn_point(id) asks the zone. Before, neither function existed.
#[test]
fn add_and_remove_spawn_point_ask_the_zone() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  eq.add_spawn_point({spawn2_id = 9, spawngroup_id = 5, x = 1, y = 2, z = 3, heading = 4, respawn = 60,
    variance = 0, grid = 7, enabled = false})
  eq.add_spawn_point({spawn2_id = 9, spawngroup_id = 5, x = 1, y = 2, z = 3, heading = 4, respawn = 60})
  eq.remove_spawn_point(9)
end"#,
    );
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    assert_eq!(
        host.actions(),
        vec![
            HostAction::AddSpawnPoint {
                spawn2_id: 9,
                spawngroup_id: 5,
                pos: [1.0, 2.0, 3.0, 4.0],
                respawn: 60,
                variance: 0,
                timeleft: 0,
                grid: 7,
                path_when_zone_idle: false,
                condition_id: 0,
                condition_min_value: 0,
                enabled: false,
                animation: 0,
            },
            HostAction::ZoneSet {
                key: "remove_spawn_point",
                value: 9
            }
        ]
    );
}

/// eq.rename(name): the initiator's rename. Before, the function did not exist.
#[test]
fn rename_acts_on_the_initiator() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  eq.rename("Newname")
end"#,
    );
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    assert_eq!(
        host.actions(),
        vec![HostAction::Rename {
            client: CLIENT,
            name: "Newname".into()
        }]
    );
}

/// eq.send_channel_message: the three overloads (no sender, a client sender, a client sender and a target);
/// eq.send_player_handin_event does nothing. Before, neither function existed.
#[test]
fn send_channel_message_overloads() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  eq.send_channel_message(5, 0, 0, 100, "a")
  eq.send_channel_message(e.other, 6, 2, 1, 50, "b")
  eq.send_channel_message(e.other, "Bob", 7, 0, 0, 100, "c")
  eq.send_player_handin_event()
end"#,
    );
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    let m = |from, to: Option<&str>, channel, guild_id, language, language_skill, message: &str| {
        HostAction::SendChannelMessage {
            from,
            to: to.map(Into::into),
            channel,
            guild_id,
            language,
            language_skill,
            message: message.into(),
        }
    };
    assert_eq!(
        host.actions(),
        vec![
            m(0, None, 5, 0, 0, 100, "a"),
            m(CLIENT, None, 6, 2, 1, 50, "b"),
            m(CLIENT, Some("Bob"), 7, 0, 0, 100, "c"),
        ]
    );
}

/// eq.get_quest_item() / eq.get_quest_spell(): the item of the running item event and the spell of the running
/// spell event; null in other events. Before, neither function existed.
#[test]
fn quest_item_and_spell_of_the_running_event() {
    let d = Dir::new();
    d.put(
        "global/items/4001.lua",
        "function event_item_click(e) e.owner:Message(9, 'item ' .. eq.get_quest_item():GetID() .. ' ' .. tostring(eq.get_quest_spell().valid)) end",
    );
    d.put(
        "global/spells/2000.lua",
        "function event_spell_effect(e) e.target:Message(9, 'spell ' .. eq.get_quest_spell():ID() .. ' ' .. tostring(eq.get_quest_item().valid)) return 0 end",
    );
    let (q, host) = engine(&d);
    host.add_mob(CLIENT, EntKind::Client, "Pc", [0.0; 4]);
    let c = Some(EntRef::client(CLIENT));
    let item = ItemInfo {
        id: 4001,
        ..Default::default()
    };
    q.event_item(Event::ItemClick, c, &item, "4001", "", 23, 0, None);
    q.event_spell(Event::SpellEffectClient, c, 2000, "9 12 45 3");
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    let calls = host.calls().join("|");
    assert!(calls.contains("item 4001 false"), "{calls}");
    assert!(calls.contains("spell 2000 false"), "{calls}");
}

/// eq.register_item_event / eq.unregister_item_event: an encounter's handler for an item id runs on that
/// item's event until it is unregistered. Before, neither function existed.
#[test]
fn register_and_unregister_item_event() {
    let d = Dir::new();
    d.put(
        "global/encounters/watch.lua",
        r#"function event_encounter_load(e)
  eq.register_item_event(Event.item_click, 4001, function(ev) ev.owner:Message(4, "enc " .. ev.self:GetID()) return 3 end)
end
function event_encounter_unload(e)
  eq.unregister_item_event(Event.item_click, 4001)
end"#,
    );
    let (q, host) = engine(&d);
    host.add_mob(CLIENT, EntKind::Client, "Pc", [0.0; 4]);
    let c = Some(EntRef::client(CLIENT));
    let item = ItemInfo {
        id: 4001,
        ..Default::default()
    };
    q.load_encounter("watch", None);
    assert_eq!(
        q.event_item(Event::ItemClick, c, &item, "4001", "", 23, 0, None)
            .0,
        3
    );
    q.unload_encounter("watch", None);
    assert_eq!(
        q.event_item(Event::ItemClick, c, &item, "4001", "", 23, 0, None)
            .0,
        0
    );
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    assert_eq!(
        host.calls()
            .iter()
            .filter(|c| c.contains("enc 4001"))
            .count(),
        1
    );
}

/// Client:GetCorpseItemAt asks for the corpse's slot; corpse 0 is 0 without a lookup.
/// Before, the method was missing.
#[test]
fn corpse_item_at_looks_up_the_slot() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  e.self:Say(e.other:GetCorpseItemAt(0, 1) .. " " .. e.other:GetCorpseItemAt(31, 2))
end"#,
    );
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    let log = host.data_log.borrow().join("|");
    assert_eq!(log.matches("corpse_item_at").count(), 1, "{log}");
    assert!(log.contains("id: 31") && log.contains("\"2\""), "{log}");
}

/// Client:SendToInstance reads the instance of its data bucket and moves the client there.
/// Before, the method was missing.
#[test]
fn send_to_instance_uses_the_bucket() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  e.other:SendToInstance("Solo", "qeynos", 0, 1, 2, 3, 4, "abc", 3600)
end"#,
    );
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    let log = host.data_log.borrow().join("|");
    assert!(
        log.contains("solo_") && log.contains("_abc_qeynos"),
        "{log}"
    );
}

/// Client:ShowZoneShardMenu asks the zone for the shard menu. Before, the method was missing.
#[test]
fn show_zone_shard_menu_asks_the_zone() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  e.other:ShowZoneShardMenu()
end"#,
    );
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    assert!(host.actions().contains(&HostAction::MobOp {
        id: CLIENT,
        op: MobOp::ShowZoneShardMenu,
    }));
}

/// Door:CreateDatabaseEntry asks the zone to save the door. Before, the method was missing.
#[test]
fn door_create_database_entry() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  eq.get_entity_list():FindDoor(15):CreateDatabaseEntry()
end"#,
    );
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    assert!(host.actions().contains(&HostAction::DoorOp {
        door_id: 15,
        op: crate::DoorOp::CreateDatabaseEntry,
    }));
}

/// Client:UseAugmentContainer asks the zone to run the sealer bag of that slot. Before, the method was missing.
#[test]
fn use_augment_container_asks_the_zone() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  e.other:UseAugmentContainer(25)
end"#,
    );
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    assert!(host.actions().contains(&HostAction::MobOp {
        id: CLIENT,
        op: MobOp::UseAugmentContainer(25),
    }));
}

/// `Client:CreateExpedition(table)` (the form most quests use, e.g. the Plane of Time portal) creates the expedition
/// from `{expedition, instance}` and sets the safe return and zone-in. Before, the table was read as the zone
/// ("0") and the expedition was never created.
#[test]
fn create_expedition_from_a_table() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  local dz = e.other:CreateExpedition({
    expedition = { name = "The Prison of the Forsaken", min_players = 1, max_players = 72 },
    instance = { zone = "potimeb", version = 255, duration = 604800 },
    safereturn = { zone = "potimea", x = -37, y = -110, z = 6.08, h = 0.0 },
    zonein = { x = -9, y = -2466, z = -79, h = 3 },
    switchid = 4,
  })
  e.other:CreateExpedition({
    expedition = { name = "Quiet", min_players = 1, max_players = 6, disable_messages = true },
    instance = { zone = 77, version = 0, duration = 60 },
  })
  e.other:CreateExpedition("testzone", 0, 3600, "Quiet2", 1, 6, true)
  e.self:Say(tostring(dz.valid) .. " " .. dz:GetID())
  e.self:Say(tostring(e.other:CreateExpedition({}).valid))
end"#,
    );
    host.mobs
        .borrow_mut()
        .get_mut(&CLIENT)
        .unwrap()
        .character_id = 555;
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    assert_eq!(host.calls(), vec!["say 7 true 9 None", "say 7 false None"]);
    let log = host.exp_log.borrow().join("\n");
    assert!(
        log.contains("zone: \"potimeb\", version: 255, duration: 604800, name: \"The Prison of the Forsaken\", min_players: 1, max_players: 72"),
        "{log}"
    );
    assert!(
        log.contains("name: \"Quiet\", min_players: 1, max_players: 6, disable_messages: true"),
        "{log}"
    );
    assert!(
        log.contains("name: \"Quiet2\", min_players: 1, max_players: 6, disable_messages: true"),
        "{log}"
    );
    assert!(log.contains("name: \"The Prison of the Forsaken\", min_players: 1, max_players: 72, disable_messages: false"), "{log}");
    use crate::DzOpKind::*;
    let acts = host.actions();
    for op in [
        SetSafeReturn {
            zone: "potimea".into(),
            x: -37.0,
            y: -110.0,
            z: 6.08,
            heading: 0.0,
        },
        SetZoneIn {
            x: -9.0,
            y: -2466.0,
            z: -79.0,
            heading: 3.0,
        },
        SetSwitchId(4),
    ] {
        assert!(
            acts.contains(&HostAction::DzOp { dz_id: 9, op }),
            "{acts:?}"
        );
    }
}

/// Client:CreateExpeditionFromTemplate asks the zone for an expedition from the template; a refusal is a
/// null expedition. Before, the method was missing.
#[test]
fn create_expedition_from_template() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  e.self:Say(tostring(e.other:CreateExpeditionFromTemplate(12).null))
end"#,
    );
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    assert!(
        host.calls().iter().any(|c| c.contains("true")),
        "{:?}",
        host.calls()
    );
}

/// Client:ReloadDataBuckets is true for a client with a character (no cache to reload in the port).
/// Before, the method was missing.
#[test]
fn reload_data_buckets() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  e.self:Say(tostring(e.other:ReloadDataBuckets()))
end"#,
    );
    host.mobs.borrow_mut().insert(
        CLIENT,
        MobInfo {
            kind: Some(EntKind::Client),
            name: "Pc".into(),
            character_id: 21,
            ..Default::default()
        },
    );
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    assert!(
        host.calls().iter().any(|c| c.contains("true")),
        "{:?}",
        host.calls()
    );
}

/// A number that is too long for 64 bits is the longest time there is, and no overflow.
#[test]
fn seconds_of_a_number_that_does_not_fit() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  e.self:Say(tostring(eq.seconds("99999999999999999999999") > 1e18) .. " " ..
    tostring(eq.seconds("18446744073709551615d5h") > 1e18) .. " " .. eq.seconds("1d1h1m1s"))
end"#,
    );
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    assert_eq!(q.errors(), Vec::<String>::new());
    assert_eq!(host.calls(), vec!["say 7 true true 90061 None"]);
}

/// `Lua_Mob::DoSpecialAttackDamage(other, skill, max_damage)`: the C++ `Mob::DoSpecialAttackDamage` defaults
/// `min_damage` to 0, `hate_override` to -1 and `ReuseTime` to 10. Before, the Lua call left out `min_damage` as 1.
#[test]
fn special_attack_damage_takes_the_cpp_defaults() {
    use crate::ActOp;
    let (q, host, _d) =
        setup("function event_say(e) e.self:DoSpecialAttackDamage(e.other, 8, 10) end");
    host.add_mob(NPC, EntKind::Npc, "Guard", [0.0; 4]);
    host.mobs.borrow_mut().insert(
        CLIENT,
        MobInfo {
            kind: Some(EntKind::Client),
            ..Default::default()
        },
    );
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    assert_eq!(
        host.actions(),
        vec![HostAction::Act {
            id: NPC,
            op: ActOp::SpecialAttackDamage {
                target: CLIENT,
                skill: 8,
                max_damage: 10,
                min_damage: 0,
                hate_override: -1,
                reuse_time: 10,
            }
        }]
    );
}

/// The lists of the entity list are tables that can be called (`for c in list.entries do`). The
/// function behind the call kept a handle to its own table, which kept table, function and handle
/// alive for good; mlua has about 8000 handles on LuaJIT, and with all of them gone every call that
/// needs one stops the thread of the scripts.
#[test]
fn the_lists_of_the_entity_list_are_collected() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  local n = 0
  for round = 1, 12000 do
    for c in eq.get_entity_list():GetClientList().entries do n = n + 1 end
    for m in e.self:GetHateList().entries do n = n + 1 end
    if round % 500 == 0 then collectgarbage("collect") end
  end
  e.self:Say(tostring(n >= 12000))
end"#,
    );
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    assert_eq!(q.errors(), Vec::<String>::new());
    assert_eq!(host.calls(), vec!["say 7 true None"]);
}

#[test]
fn update_task_activity_with_three_arguments_acts_on_the_initiator() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  eq.update_task_activity(9101, 1, 2)
  eq.update_task_activity(55, 9102, 0, 1)
end"#,
    );
    host.mobs.borrow_mut().insert(
        CLIENT,
        MobInfo {
            kind: Some(EntKind::Client),
            name: "Pc".into(),
            character_id: 55,
            ..Default::default()
        },
    );
    host.add_mob(NPC, EntKind::Npc, "Guard", [0.0; 4]);
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    use HostAction as A;
    assert_eq!(
        host.actions(),
        vec![
            A::TaskActivity {
                client: CLIENT,
                task_id: 9101,
                activity_id: 1,
                count: 2
            },
            A::TaskActivity {
                client: CLIENT,
                task_id: 9102,
                activity_id: 0,
                count: 1
            },
        ]
    );
}

#[test]
fn enable_task_reads_one_table_up_to_the_first_nil_and_forty_entries() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  eq.enable_task({21, 22, nil, 24})
  local many = {}
  for i = 1, 50 do many[i] = 100 + i end
  eq.disable_task(many)
end"#,
    );
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    let sets: Vec<(&str, i64)> = host
        .actions()
        .into_iter()
        .filter_map(|a| match a {
            HostAction::MobOp {
                op: crate::MobOp::Set { key, args },
                ..
            } => Some((key, args[0] as i64)),
            _ => None,
        })
        .collect();
    assert_eq!(
        sets.iter().filter(|s| s.0 == "EnableTask").count(),
        2,
        "{sets:?}"
    );
    let disabled: Vec<i64> = sets
        .iter()
        .filter(|s| s.0 == "DisableTask")
        .map(|s| s.1)
        .collect();
    assert_eq!(disabled.len(), 40);
    assert_eq!((disabled[0], disabled[39]), (101, 140));
}

#[test]
fn bot_calls_answer_as_the_cpp_does_with_no_bots() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  local l = eq.get_entity_list()
  e.self:Say(table.concat({
    eq.get_bot_class_by_id(1), eq.get_bot_gender_by_id(1), eq.get_bot_level_by_id(1), eq.get_bot_race_by_id(1),
    "[" .. eq.get_bot_name_by_id(1) .. "]", #eq.get_bot_ids_by_character_id(5), #eq.get_bot_ids_by_character_id(5, 3),
    tostring(l:GetBotByID(1).null), tostring(l:GetBotByName("x").null), #l:GetBotList().entries,
    #l:GetBotListByCharacterID(1, 2).entries, tostring(l:GetBotOwnerByBotID(1).valid), tostring(l:GetRandomBot().null),
    tostring(e.other:CastToBot().null), tostring(e.self:CastToMerc().null),
    e.other:GetBotCreationLimit(), e.other:GetBotRequiredLevel(), e.other:GetBotSpawnLimit(),
    e.other:GetBotCreationLimit(2), e.other:GetBotSpawnLimit(2),
    Event.bot_create, Event.equip_item_bot, Event.unequip_item_bot,
  }, ","))
  l:SignalBotByBotID(1, 2); l:SignalAllBotsByOwnerName("x", 2); e.other:CampAllBots(); e.other:SetBotSpawnLimit(3, 2)
end"#,
    );
    host.rules.borrow_mut().extend(
        [("Bots:CreationLimit", "150"), ("Bots:SpawnLimit", "71")]
            .map(|(k, v)| (k.into(), v.into())),
    );
    host.mobs.borrow_mut().insert(
        CLIENT,
        MobInfo {
            kind: Some(EntKind::Client),
            name: "Pc".into(),
            character_id: 55,
            ..Default::default()
        },
    );
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    let said = host.calls().join("\n");
    assert!(said.contains(",150,0,71,150,71,113,"), "{said}");
    assert!(
        said.contains(
            "0,2,0,0,[],0,0,true,true,0,0,false,true,true,true,150,0,71,150,71,113,116,117"
        ),
        "{said}"
    );
}

#[test]
fn a_bot_in_the_zone_is_a_bot_to_a_script() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  local l = eq.get_entity_list()
  local b = l:GetBotByID(7)
  e.self:Say(table.concat({
    tostring(b.null), tostring(b:IsBot()), tostring(b:CastToBot().null), tostring(b:IsOfClientBot()),
    tostring(e.other:IsBot()), tostring(e.other:CastToBot().null), #l:GetBotList().entries,
    #l:GetBotListByCharacterID(55).entries, #l:GetBotListByCharacterID(56).entries,
    #l:GetBotListByClientName("Pc").entries, tostring(l:GetBotByName("Botty"):GetBotID()),
    l:GetBotOwnerByBotID(7):GetID(), l:GetBotOwnerByBotEntityID(9):GetID(), b:GetOwner():GetID(), b:GetBotID(), b:GetExpansionBitmask(),
    tostring(b:HasBotSpellEntry(200)), tostring(b:HasBotSpellEntry(201)),
    tostring(pcall(function() return e.other:HasBotSpellEntry(200) end)),
  }, ","))
  b:SetExpansionBitmask(5); b:Escape(); b:Sit(); b:Stand(); b:Camp(false); b:OwnerMessage("hi"); b:RaidGroupSay("go"); b:Fling(1, 2, 3)
end"#,
    );
    host.mobs.borrow_mut().insert(
        CLIENT,
        MobInfo {
            kind: Some(EntKind::Client),
            name: "Pc".into(),
            character_id: 55,
            ..Default::default()
        },
    );
    host.mobs.borrow_mut().insert(
        9,
        MobInfo {
            kind: Some(EntKind::Npc),
            name: "Botty".into(),
            bot_id: 7,
            bot_owner_character_id: 55,
            bot_expansion_bitmask: 6,
            ..Default::default()
        },
    );
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    let said = host.calls().join("\n");
    assert!(
        said.contains("false,true,false,true,false,true,1,1,0,1,7,3,3,3,7,6,true,false,false"),
        "{said}"
    );
    assert!(
        host.actions().iter().any(|a| matches!(
            a,
            HostAction::MobOp {
                id: 9,
                op: crate::MobOp::BotSetExpansionBitmask(5)
            }
        )),
        "{:?}",
        host.actions()
    );
}

#[test]
fn a_bot_event_runs_bot_lua_then_global_bot_lua() {
    let d = Dir::new();
    d.put(
        "testzone/bot.lua",
        "function event_level_up(e) e.self:Say('up ' .. e.levels_gained) end\nfunction event_signal(e) e.self:Say('sig ' .. e.signal) return 0 end",
    );
    d.put(
        "global/global_bot.lua",
        "function event_signal(e) e.self:Say('global sig') return 1 end",
    );
    let (q, host) = engine(&d);
    host.add_mob(9, EntKind::Npc, "Botty", [0.0; 4]);
    assert!(q.bot_has_sub(Event::LevelUp));
    assert!(!q.bot_has_sub(Event::Say));
    q.event_bot(Event::LevelUp, 9, None, "3", 0, &[], vec![]);
    let r = q.event_bot(Event::Signal, 9, None, "5", 0, &[], vec![]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    assert_eq!(r, 1);
    let said = host.calls().join("\n");
    assert!(
        said.contains("up 3") && said.contains("sig 5") && said.contains("global sig"),
        "{said}"
    );
}

#[test]
fn bot_trade_and_equip_events_carry_their_items() {
    let d = Dir::new();
    d.put(
        "global/global_bot.lua",
        "function event_trade(e) e.self:Say('trade ' .. tostring(e.trade.item1.null) .. ' ' .. e.trade.item2:GetID() .. ' ' .. e.trade.platinum) end\n\
function event_equip_item_bot(e) e.self:Say('equip ' .. e.item_id .. ' ' .. e.item_quantity .. ' ' .. e.slot_id .. ' ' .. e.item:GetID()) end\n\
function event_unequip_item_bot(e) e.self:Say('unequip ' .. e.slot_id) end",
    );
    d.put("testzone/x.lua", "");
    let (q, host) = engine(&d);
    host.add_mob(9, EntKind::Npc, "Botty", [0.0; 4]);
    host.add_mob(3, EntKind::Client, "Tester", [0.0; 4]);
    let who = Some(EntRef::client(3));
    q.event_bot(
        Event::Trade,
        9,
        who,
        "",
        0,
        &[],
        vec![None, Some(item(77, 1))],
    );
    q.event_bot(
        Event::EquipItemBot,
        9,
        None,
        "1 13",
        77,
        &[],
        vec![Some(item(77, 1))],
    );
    q.event_bot(
        Event::UnequipItemBot,
        9,
        None,
        "1 13",
        77,
        &[],
        vec![Some(item(77, 1))],
    );
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    let said = host.calls().join("\n");
    assert!(
        said.contains("trade true 77 0")
            && said.contains("equip 77 1 13 77")
            && said.contains("unequip 13"),
        "{said}"
    );
}

#[test]
fn is_focus_limit_is_the_whole_cpp_switch() {
    // IsFocusLimit of spdat.cpp: the limit effects 134..=144 and the ones after them
    let (q, host, _d) = setup(
        r#"function event_say(e)
  local t = {}
  for _, id in ipairs({133, 134, 144, 145, 311, 348, 385, 403, 414, 460, 511, 512}) do t[#t + 1] = tostring(eq.is_focus_limit(id)) end
  e.self:Say(table.concat(t, ","))
end"#,
    );
    q.event_npc(Event::Say, NPC, None, "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    assert!(
        host.calls()
            .join("|")
            .contains("false,true,true,false,true,true,true,true,true,true,true,false"),
        "{:?}",
        host.calls()
    );
}

#[test]
fn name_lookups_take_a_negative_id_as_the_unsigned_wrap() {
    // lua_get_faction_name / lua_get_guild_name_by_id: luabind casts the number, so -4 asks for an id no row has
    let (q, host, _d) = setup(
        r#"function event_say(e)
  e.self:Say("[" .. eq.get_faction_name(-4) .. "][" .. eq.get_guild_name_by_id(-1) .. "]")
end"#,
    );
    q.event_npc(Event::Say, NPC, None, "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    // the fake host echoes what it was asked: the unsigned wrap of the number
    assert!(
        host.calls()
            .join("|")
            .contains("[faction_name-4294967292][guild_name-4294967295]"),
        "{:?}",
        host.calls()
    );
}

#[test]
fn get_item_stat_reads_the_augment_slots_of_the_c_item_table() {
    // GetItemStatValue's augslotNtype / augslotNvisible are AugSlotType[N-1] / AugSlotVisible[N-1] (six slots);
    // Lua_Item has no property of those names
    let (q, host, _d) = setup(
        r#"function event_say(e)
  e.self:Say(table.concat({eq.get_item_stat(500, "augslot1type"), eq.get_item_stat(503, "AugSlot1Type"),
    eq.get_item_stat(500, "augslot2type"), eq.get_item_stat(500, "augslot7type"), eq.get_item_stat(500, "augslot0type")}, ","))
end"#,
    );
    q.event_npc(Event::Say, NPC, None, "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    assert!(
        host.calls().join("|").contains("7,3,0,0,0"),
        "{:?}",
        host.calls()
    );
}

/// WriteFixedLengthString padded to the script's length with no limit: a huge length aborted the zone on the allocation.
#[test]
fn a_huge_fixed_string_length_is_capped_not_allocated() {
    let d = Dir::new();
    d.put(
        "testzone/player.lua",
        r#"function event_unhandled_opcode(e)
  local q = Packet(Opcode.Marquee, 8)
  q:WriteFixedLengthString(0, "ab", 2^40)
  q:WriteFixedLengthString(0, "ab", 0x7fffffffffffffff)
  q:WriteFixedLengthString(0, "ab", -5)
  e.self:Message(15, "done " .. q:GetSize())
end"#,
    );
    let (q, h) = engine(&d);
    q.event_player(Event::UnhandledOpcode, CLIENT, "1 77 1 00", 1);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    assert!(h.calls().iter().any(|c| c.ends_with("done 8")));
}

/// `QuestParserCollection::EventMerc` (quest_parser_collection.cpp:916-960): `merc.lua`, then `global_merc.lua`.
#[test]
fn a_merc_event_runs_merc_lua_then_global_merc_lua() {
    let d = Dir::new();
    d.put(
        "testzone/merc.lua",
        "function event_spawn(e) e.self:Say('spawned') end\nfunction event_signal(e) e.self:Say('sig ' .. e.signal) return 0 end",
    );
    d.put(
        "global/global_merc.lua",
        "function event_signal(e) e.self:Say('global sig') return 1 end",
    );
    let (q, host) = engine(&d);
    host.add_mob(9, EntKind::Npc, "Soldier", [0.0; 4]);
    assert!(q.merc_has_sub(Event::Spawn));
    assert!(!q.merc_has_sub(Event::Say));
    q.event_merc(Event::Spawn, 9, None, "", 0, &[]);
    let r = q.event_merc(Event::Signal, 9, None, "5", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    assert_eq!(r, 1);
    let said = host.calls().join("\n");
    assert!(
        said.contains("spawned") && said.contains("sig 5") && said.contains("global sig"),
        "{said}"
    );
}

/// `EventBot` and `EventMerc` are separate parsers (quest_parser_collection.cpp:1810-1880): `bot.lua` never
/// hears a merc's event and `merc.lua` never a bot's.
#[test]
fn a_merc_event_does_not_reach_bot_lua_and_a_bot_event_does_not_reach_merc_lua() {
    let d = Dir::new();
    d.put(
        "testzone/bot.lua",
        "function event_signal(e) e.self:Say('bot lua') return 0 end",
    );
    d.put(
        "testzone/merc.lua",
        "function event_signal(e) e.self:Say('merc lua') return 0 end",
    );
    let (q, host) = engine(&d);
    host.add_mob(9, EntKind::Npc, "Soldier", [0.0; 4]);
    q.event_merc(Event::Signal, 9, None, "1", 0, &[]);
    assert_eq!(host.calls().join("\n").matches("merc lua").count(), 1);
    assert!(!host.calls().join("\n").contains("bot lua"));
    q.event_bot(Event::Signal, 9, None, "1", 0, &[], vec![]);
    let said = host.calls().join("\n");
    assert_eq!(said.matches("merc lua").count(), 1, "{said}");
    assert_eq!(said.matches("bot lua").count(), 1, "{said}");
}

/// Overloads the C++ binds that the Rust took in one form only: `Client:SummonItem` with the attuned flag and the slot
/// (lua_client.cpp:976, 981), `Mob:CalculateDistance(mob)` (lua_mob.cpp:3599), `EntityList:GetRandomClient` with a
/// client to leave out and a spot at 0, 0 meaning the whole zone (lua_entity_list.cpp:923, entity.cpp:1903),
/// `Group:GroupMessage(sender, language, message)` (lua_group.cpp:62) and `Mob:GMMove(x, y, z, heading, save_guard_spot)`.
#[test]
fn overloads_the_cpp_binds_take_every_form() {
    let (q, host, _d) = setup(
        r#"function event_say(e)
  e.other:SummonItem(1001, 1, 0, 0, 0, 0, 0, true, 5)
  local d = e.self:CalculateDistance(e.other)
  local d3 = e.self:CalculateDistance(12, 22, 32)
  local all = eq.get_entity_list():GetRandomClient(0, 0, 0, 1, e.other)
  local other = eq.get_entity_list():GetRandomClient(0, 0, 0, 1)
  e.self:Say(string.format("%.1f %.1f %s %s", d, d3, tostring(all.null), tostring(other.valid)))
  e.self:GMMove(1, 2, 3, 4, false)
  e.other:AddEXP(100)
  e.other:AddEXP(200, 2, false)
  e.other:AddEXP(300, 255, true)
  e.self:SetBuffDuration(5, 10, 33)
  e.self:BuffFadeBySlot(2, false)
  e.self:Attack(e.other)
  e.self:Attack(e.other, 14, true, false, false, {damage_percent = 2, hate_flat = 5, armor_pen_flat = 'x'})
  e.self:BuffFadeBySlot(3)
  e.self:SpellFinished(2000, e.other)
  e.self:SpellFinished(2000, e.other, 10, 5, 0, 77, true)
  e.self:SetBuffDuration(6, 11)
end"#,
    );
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    // the NPC at (10, 20, 30) and the client at (12, 22, 32): 3.5 apart; the lone client is the zone's only one, left out
    // SummonItem(item, charges, aug1 .. aug5, attuned, to_slot): the flag and the slot come through
    assert!(
        host.calls()
            .iter()
            .any(|c| c == "summon 3 1001 1 [0, 0, 0, 0, 0] attuned true slot 5"),
        "{:?}",
        host.calls()
    );
    assert!(
        host.calls().iter().any(|c| c.contains("3.5 3.5 true true")),
        "{:?}",
        host.calls()
    );
    let acts = host.actions();
    // SpellFinished(2000, other, 10, 5, 0, 77, true): the slot and the mana used are kept; the short form has the C++
    // defaults (the item slot 22, no mana)
    assert!(
        acts.iter().any(|a| matches!(
            a,
            HostAction::SpellFinished {
                slot: 10,
                mana_used: 5,
                resist_adjust: 77,
                is_proc: true,
                ..
            }
        )),
        "{acts:?}"
    );
    assert!(
        acts.iter().any(|a| matches!(
            a,
            HostAction::SpellFinished {
                slot: 22,
                mana_used: 0,
                ..
            }
        )),
        "{acts:?}"
    );
    assert!(
        acts.iter().any(
            |a| matches!(a, HostAction::Teleport { id: 7, pos } if *pos == [1.0, 2.0, 3.0, 4.0])
        ),
        "{acts:?}"
    );
    assert!(
        !acts.iter().any(|a| matches!(
            a,
            HostAction::MobOp {
                op: MobOp::SaveGuardSpot { .. },
                ..
            }
        )),
        "no guard spot when the flag is false: {acts:?}"
    );
}

/// `Bot::IsNPC()` is false and a bot is in `mob_list` and `bot_list`, not `npc_list`: `GetNPCList`, `GetNPCByID`,
/// `GetNPCByNPCTypeID` and `IsNPC` leave a bot out, `GetMobList` keeps it (entity.cpp:5092, bot.h:326).
#[test]
fn the_npc_list_and_is_npc_leave_a_bot_out() {
    let d = Dir::new();
    d.put(
        "testzone/Guard-Bob.lua",
        "function event_say(e)
  local l = eq.get_entity_list()
  e.self:Say(#l:GetNPCList().entries .. ' ' .. #l:GetMobList().entries .. ' ' .. tostring(l:GetNPCByID(9).null) ..
    ' ' .. tostring(l:GetMob(9).null) .. ' ' .. tostring(l:GetMob(9):IsNPC()) .. ' ' .. tostring(l:GetMob(8):IsNPC()))
end",
    );
    let (q, host) = engine(&d);
    host.add_mob(NPC, EntKind::Npc, "Tester", [0.0; 4]);
    host.add_mob(8, EntKind::Npc, "Orc", [0.0; 4]);
    host.mobs.borrow_mut().insert(
        9,
        MobInfo {
            kind: Some(EntKind::Npc),
            name: "Botty".into(),
            bot_id: 7,
            ..Default::default()
        },
    );
    q.event_npc(Event::Say, NPC, None, "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    let said = host.calls().join("\n");
    // two NPCs (the speaker and the orc), three mobs, no NPC 9, a mob 9 that is no NPC, an NPC 8
    assert!(said.contains("2 3 true false false true"), "{said}");
}

/// NPC::Death asks `HasQuestSub(EVENT_NPC_SLAY)` before the event (attack.cpp:2948): script files are asked for
/// `event_slay` (`ConvertLuaEvent`), encounter registrations for the id as raised (`NPCHasEncounterSub`). So an
/// `Event.slay` handler alone does not hear an NPC's kill, and does once an `Event.npc_slay` registration or an
/// `event_slay` script opens the event; the `Event.npc_slay` handler itself never runs. Before, the `Event.slay`
/// handler heard every NPC kill.
#[test]
fn an_npcs_kill_reaches_slay_registrations_only_when_the_event_is_asked_for() {
    let run = |npc_slay: &str, script: &str| {
        let d = Dir::new();
        d.put("testzone/Guard-Bob.lua", script);
        d.put(
            "global/encounters/boss.lua",
            &format!(
                "function event_encounter_load(e)\n\
                   eq.register_npc_event(Event.slay, 100, function(ev) ev.self:Say('enc slay') end)\n\
                   {npc_slay}\n\
                 end"
            ),
        );
        let (q, host) = engine(&d);
        host.add_mob(NPC, EntKind::Npc, "Guard", [0.0; 4]);
        q.load_encounter("boss", None);
        let has = q.has_quest_sub(100, Event::NpcSlay);
        q.event_npc(Event::NpcSlay, NPC, None, "", 0, &[]);
        assert!(q.errors().is_empty(), "{:?}", q.errors());
        (has, host.calls().join("|"))
    };
    let (has, said) = run("", "");
    assert!(!has && said.is_empty(), "{said}");
    let (has, said) = run(
        "eq.register_npc_event(Event.npc_slay, 100, function(ev) ev.self:Say('enc npc_slay') end)",
        "",
    );
    assert!(
        has && said.contains("enc slay") && !said.contains("npc_slay"),
        "{said}"
    );
    let (has, said) = run("", "function event_slay(e) e.self:Say('own slay') end");
    assert!(
        has && said.contains("own slay") && said.contains("enc slay"),
        "{said}"
    );
}

/// Bot and merc scripts go through `ConvertLuaEvent` too: an NPC kill runs `event_slay`, a hit runs nothing.
#[test]
fn bot_and_merc_events_are_converted_as_the_npc_ones() {
    let d = Dir::new();
    let script = "function event_slay(e) e.self:Say('slay') end\n\
                  function event_npc_slay(e) e.self:Say('npc_slay') end\n\
                  function event_attack(e) e.self:Say('attack') end";
    d.put("testzone/bot.lua", script);
    d.put("testzone/merc.lua", script);
    let (q, host) = engine(&d);
    host.add_mob(9, EntKind::Npc, "Botty", [0.0; 4]);
    for bot in [true, false] {
        host.calls.borrow_mut().clear();
        let has = |e| {
            if bot {
                q.bot_has_sub(e)
            } else {
                q.merc_has_sub(e)
            }
        };
        assert!(has(Event::NpcSlay) && !has(Event::Attack), "bot {bot}");
        for event in [Event::NpcSlay, Event::Attack] {
            if bot {
                q.event_bot(event, 9, None, "", 0, &[], vec![]);
            } else {
                q.event_merc(event, 9, None, "", 0, &[]);
            }
        }
        let said = host.calls().join("|");
        assert!(
            said.matches("slay").count() == 1
                && !said.contains("npc_slay")
                && !said.contains("attack"),
            "bot {bot}: {said}"
        );
    }
}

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
        // an augment (2000) in a worn item, an item (3000) in a bank bag
        c.slot_items = vec![(13, 1001, [0, 0, 2000, 0, 0, 0]), (4100, 3000, [0; 6])];
    }
    q.event_npc(Event::Say, NPC, Some(EntRef::client(CLIENT)), "x", 0, &[]);
    assert!(q.errors().is_empty(), "{:?}", q.errors());
    assert_eq!(
        host.calls().last().unwrap(),
        // `Mob:GetName` is not the client's: derived classes hold their own copy of a base's methods
        "say 7 true true true false true Wizard mob3 3 99 None"
    );
}
