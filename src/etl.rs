//! The ETL half of PlayerEventLogs::ProcessBatchQueue: event_data JSON -> rows for the player_event_* tables.
//!
//! The C++ loads event_data with cereal::JSONInputArchive and swallows the first exception, so a struct is
//! filled field by field (looked up by name, in load order) up to the first missing or mistyped field and the
//! rest stays zero. `J` reproduces that, including its sharp edge: LootItem/Trade events written with
//! CEREAL_NVP_IF_NONZERO omit zero augments, so loading stops there and later fields come out zero.

use crate::sql::{n, q, ts};
use serde_json::Value;
use std::collections::HashMap;

pub const AA_PURCHASE: i32 = 4;
pub const LOOT_ITEM: i32 = 14;
pub const MERCHANT_PURCHASE: i32 = 15;
pub const MERCHANT_SELL: i32 = 16;
pub const NPC_HANDIN: i32 = 22;
pub const TRADE: i32 = 27;
pub const KILLED_NPC: i32 = 44;
pub const KILLED_NAMED_NPC: i32 = 45;
pub const KILLED_RAID_NPC: i32 = 46;
pub const SPEECH: i32 = 54;

/// ETL tables in the C++ flush order, with their InsertMany columns.
pub const TABLES: [(&str, &[&str]); 12] = [
    (
        "player_event_loot_items",
        &[
            "id",
            "item_id",
            "item_name",
            "charges",
            "augment_1_id",
            "augment_2_id",
            "augment_3_id",
            "augment_4_id",
            "augment_5_id",
            "augment_6_id",
            "npc_id",
            "corpse_name",
            "created_at",
        ],
    ),
    (
        "player_event_merchant_sell",
        &[
            "id",
            "npc_id",
            "merchant_name",
            "merchant_type",
            "item_id",
            "item_name",
            "charges",
            "cost",
            "alternate_currency_id",
            "player_money_balance",
            "player_currency_balance",
            "created_at",
        ],
    ),
    (
        "player_event_merchant_purchase",
        &[
            "id",
            "npc_id",
            "merchant_name",
            "merchant_type",
            "item_id",
            "item_name",
            "charges",
            "cost",
            "alternate_currency_id",
            "player_money_balance",
            "player_currency_balance",
            "created_at",
        ],
    ),
    (
        "player_event_npc_handin",
        &[
            "id",
            "npc_id",
            "npc_name",
            "handin_copper",
            "handin_silver",
            "handin_gold",
            "handin_platinum",
            "return_copper",
            "return_silver",
            "return_gold",
            "return_platinum",
            "is_quest_handin",
            "created_at",
        ],
    ),
    (
        "player_event_npc_handin_entries",
        &[
            "id",
            "player_event_npc_handin_id",
            "type",
            "item_id",
            "charges",
            "evolve_level",
            "evolve_amount",
            "augment_1_id",
            "augment_2_id",
            "augment_3_id",
            "augment_4_id",
            "augment_5_id",
            "augment_6_id",
        ],
    ),
    (
        "player_event_trade",
        &[
            "id",
            "char1_id",
            "char2_id",
            "char1_copper",
            "char1_silver",
            "char1_gold",
            "char1_platinum",
            "char2_copper",
            "char2_silver",
            "char2_gold",
            "char2_platinum",
            "created_at",
        ],
    ),
    (
        "player_event_trade_entries",
        &[
            "id",
            "player_event_trade_id",
            "char_id",
            "slot",
            "item_id",
            "charges",
            "augment_1_id",
            "augment_2_id",
            "augment_3_id",
            "augment_4_id",
            "augment_5_id",
            "augment_6_id",
            "in_bag",
            "created_at",
        ],
    ),
    (
        "player_event_speech",
        &[
            "id",
            "to_char_id",
            "from_char_id",
            "guild_id",
            "type",
            "min_status",
            "message",
            "created_at",
        ],
    ),
    (
        "player_event_killed_npc",
        &[
            "id",
            "npc_id",
            "npc_name",
            "combat_time_seconds",
            "total_damage_per_second_taken",
            "total_heal_per_second_taken",
            "created_at",
        ],
    ),
    ("player_event_killed_named_npc", &[]), // never filled: the C++ has no processor for it
    ("player_event_killed_raid_npc", &[]),  // same
    (
        "player_event_aa_purchase",
        &[
            "id",
            "aa_ability_id",
            "cost",
            "previous_id",
            "next_id",
            "created_at",
        ],
    ),
];
const LOOT: usize = 0;
const SELL: usize = 1;
const BUY: usize = 2;
const HANDIN: usize = 3;
const HANDIN_ENTRIES: usize = 4;
const TRADE_T: usize = 5;
const TRADE_ENTRIES: usize = 6;
const SPEECH_T: usize = 7;
const KILLED: usize = 8;
const AA: usize = 11;

/// Event type -> ETL table, as LoadEtlIds and ProcessRetentionTruncation map them.
pub const EVENT_TABLE: [(i32, usize); 10] = [
    (LOOT_ITEM, LOOT),
    (MERCHANT_SELL, SELL),
    (MERCHANT_PURCHASE, BUY),
    (NPC_HANDIN, HANDIN),
    (TRADE, TRADE_T),
    (SPEECH, SPEECH_T),
    (KILLED_NPC, KILLED),
    (KILLED_NAMED_NPC, 9),
    (KILLED_RAID_NPC, 10),
    (AA_PURCHASE, AA),
];

pub type Row = Vec<Vec<u8>>;
type V<'a> = Option<&'a Value>;

/// cereal JSONInputArchive with a sticky failure flag.
struct J {
    ok: bool,
}

impl J {
    fn at<'a>(&mut self, o: V<'a>, name: &str) -> V<'a> {
        if !self.ok {
            return None;
        }
        let v = o.and_then(Value::as_object).and_then(|m| m.get(name));
        self.ok = v.is_some();
        v
    }
    fn conv<T: Default>(&mut self, v: V, f: impl Fn(&Value) -> Option<T>) -> T {
        if !self.ok {
            return T::default();
        }
        match v.and_then(f) {
            Some(x) => x,
            None => {
                self.ok = false;
                T::default()
            }
        }
    }
    // rapidjson GetUint/GetInt/GetUint64/GetInt64/GetBool/GetString type checks; smaller ints are cast.
    fn u32(&mut self, o: V, k: &str) -> u32 {
        let v = self.at(o, k);
        self.conv(v, as_u32)
    }
    fn i32(&mut self, o: V, k: &str) -> i32 {
        let v = self.at(o, k);
        self.conv(v, |v| v.as_i64().and_then(|x| i32::try_from(x).ok()))
    }
    fn i16(&mut self, o: V, k: &str) -> i16 {
        self.i32(o, k) as i16
    }
    fn u16(&mut self, o: V, k: &str) -> u16 {
        self.u32(o, k) as u16
    }
    fn u64(&mut self, o: V, k: &str) -> u64 {
        let v = self.at(o, k);
        self.conv(v, Value::as_u64)
    }
    fn bool(&mut self, o: V, k: &str) -> bool {
        let v = self.at(o, k);
        self.conv(v, Value::as_bool)
    }
    fn s(&mut self, o: V, k: &str) -> Vec<u8> {
        let v = self.at(o, k);
        self.conv(v, |v| v.as_str().map(|s| s.as_bytes().to_vec()))
    }
    /// std::vector: resized to the array length first, then each element loaded in place.
    fn arr<'a>(&mut self, o: V<'a>, k: &str) -> Vec<V<'a>> {
        let v = self.at(o, k);
        if !self.ok {
            return vec![];
        }
        match v.and_then(Value::as_array) {
            Some(a) => a.iter().map(Some).collect(),
            None => {
                self.ok = false;
                vec![]
            }
        }
    }
}

fn as_u32(v: &Value) -> Option<u32> {
    v.as_u64().and_then(|x| u32::try_from(x).ok())
}

/// The fields of PlayerEventLogs the ETL reads and writes.
pub struct Log<'a> {
    pub event_type_id: i32,
    pub event_data: &'a [u8],
    pub created_at: i64,
    pub etl_table_id: &'a mut i64,
}

/// One event_processors lambda. Returns false when the type has no processor ("Non-Implemented ETL routing").
pub fn route(r: Log, next_ids: &mut HashMap<i32, i64>, out: &mut [Vec<Row>; 12]) -> bool {
    // Strings::IsValidJson gate: invalid JSON leaves the struct zeroed but the row is still written
    let doc: Option<Value> = serde_json::from_slice(r.event_data).ok();
    let o = doc.as_ref();
    let mut j = J { ok: true };
    let c = ts(r.created_at);
    let mut assign = |t: i32| {
        if let Some(id) = next_ids.get_mut(&t) {
            *r.etl_table_id = *id;
            *id += 1;
        }
        *r.etl_table_id
    };
    match r.event_type_id {
        LOOT_ITEM => {
            let (item_id, item_name, charges) = (
                j.u32(o, "item_id"),
                j.s(o, "item_name"),
                j.i16(o, "charges"),
            );
            let augs: [u32; 6] =
                std::array::from_fn(|i| j.u32(o, &format!("augment_{}_id", i + 1)));
            let (npc_id, corpse) = (j.u32(o, "npc_id"), j.s(o, "corpse_name"));
            assign(LOOT_ITEM);
            let mut row = vec![n(0), n(item_id), q(&item_name), n(charges as i32)];
            row.extend(augs.map(n));
            row.extend([n(npc_id), q(&corpse), c]);
            out[LOOT].push(row);
        }
        MERCHANT_SELL | MERCHANT_PURCHASE => {
            let row = vec![
                n(0),
                n(j.u32(o, "npc_id")),
                q(&j.s(o, "merchant_name")),
                n(j.u32(o, "merchant_type")),
                n(j.u32(o, "item_id")),
                q(&j.s(o, "item_name")),
                n(j.i16(o, "charges") as i32),
                n(j.u32(o, "cost")),
                n(j.u32(o, "alternate_currency_id")),
                n(j.u64(o, "player_money_balance")),
                n(j.u64(o, "player_currency_balance")),
                c,
            ];
            assign(r.event_type_id);
            out[if r.event_type_id == MERCHANT_SELL {
                SELL
            } else {
                BUY
            }]
            .push(row);
        }
        NPC_HANDIN => {
            let npc_id = j.u32(o, "npc_id");
            let npc_name = j.s(o, "npc_name");
            let handin_items = handin_entries(&mut j, o, "handin_items");
            let hm = handin_money(&mut j, o, "handin_money");
            let return_items = handin_entries(&mut j, o, "return_items");
            let rm = handin_money(&mut j, o, "return_money");
            let quest = j.bool(o, "is_quest_handin");
            let id = assign(NPC_HANDIN);
            let mut row = vec![n(0), n(npc_id), q(&npc_name)];
            row.extend(hm.into_iter().chain(rm).map(|x| n(x as u64)));
            row.extend([n(quest as u8), c]);
            out[HANDIN].push(row);
            for (kind, items) in [(1, handin_items), (2, return_items)] {
                for (item_id, charges) in items {
                    let mut e = vec![
                        n(0),
                        n(id),
                        n(kind),
                        n(item_id),
                        n(charges as i32),
                        n(0),
                        n(0),
                    ];
                    e.extend([0; 6].map(n));
                    out[HANDIN_ENTRIES].push(e);
                }
            }
        }
        TRADE => {
            let c1 = j.u32(o, "character_1_id");
            j.s(o, "character_1_name");
            let c2 = j.u32(o, "character_2_id");
            j.s(o, "character_2_name");
            let m1 = money(&mut j, o, "character_1_give_money");
            let m2 = money(&mut j, o, "character_2_give_money");
            let i1 = trade_items(&mut j, o, "character_1_give_items");
            let i2 = trade_items(&mut j, o, "character_2_give_items");
            let id = assign(TRADE);
            // C++ assigns int32 money to uint64 columns: negatives wrap
            let mut row = vec![n(0), n(c1), n(c2)];
            row.extend(m1.into_iter().chain(m2).map(|x| n(x as u64)));
            row.push(c);
            out[TRADE_T].push(row);
            for (char_id, items) in [(c1, i1), (c2, i2)] {
                for (slot, item_id, charges) in items {
                    let mut e = vec![
                        n(0),
                        n(id),
                        n(char_id),
                        n(slot as i16),
                        n(item_id),
                        n(charges as i16),
                    ];
                    e.extend([0; 7].map(n)); // augments, in_bag: not copied by the C++
                    e.push(ts(0));
                    out[TRADE_ENTRIES].push(e);
                }
            }
        }
        SPEECH => {
            let (to, from) = (j.s(o, "to"), j.s(o, "from"));
            let (guild_id, min_status, kind) = (
                j.u32(o, "guild_id"),
                j.i16(o, "min_status"),
                j.u32(o, "type"),
            );
            let message = j.s(o, "message");
            assign(SPEECH);
            out[SPEECH_T].push(vec![
                n(0),
                q(&to),
                q(&from),
                n(guild_id),
                n(kind),
                n(min_status as u32),
                q(&message),
                c,
            ]);
        }
        KILLED_NPC => {
            let row = vec![
                n(0),
                n(j.u32(o, "npc_id")),
                q(&j.s(o, "npc_name")),
                n(j.u32(o, "combat_time_seconds")),
                n(j.u64(o, "total_damage_per_second_taken")),
                n(j.u64(o, "total_heal_per_second_taken")),
                c,
            ];
            assign(KILLED_NPC);
            out[KILLED].push(row);
        }
        AA_PURCHASE => {
            let aa_id = j.u32(o, "aa_id");
            let rest = [
                j.i32(o, "aa_cost"),
                j.i32(o, "aa_previous_id"),
                j.i32(o, "aa_next_id"),
            ];
            assign(AA_PURCHASE);
            let mut row = vec![n(0), n(aa_id as i32)];
            row.extend(rest.map(n));
            row.push(c);
            out[AA].push(row);
        }
        _ => return false,
    }
    true
}

/// Money {platinum, gold, silver, copper}, returned as copper, silver, gold, platinum (the column order).
fn money(j: &mut J, o: V, k: &str) -> [i32; 4] {
    let m = j.at(o, k);
    let [p, g, s, c] = ["platinum", "gold", "silver", "copper"].map(|f| j.i32(m, f));
    [c, s, g, p]
}

/// HandinMoney {copper, silver, gold, platinum}
fn handin_money(j: &mut J, o: V, k: &str) -> [u32; 4] {
    let m = j.at(o, k);
    ["copper", "silver", "gold", "platinum"].map(|f| j.u32(m, f))
}

/// vector<HandinEntry> -> (item_id, charges)
fn handin_entries(j: &mut J, o: V, k: &str) -> Vec<(u32, u16)> {
    let mut out = vec![];
    for e in j.arr(o, k) {
        let item_id = j.u32(e, "item_id");
        j.s(e, "item_name");
        for a in j.arr(e, "augment_ids") {
            j.conv(a, as_u32);
        }
        for a in j.arr(e, "augment_names") {
            j.conv(a, |v| v.as_str().map(|_| ()));
        }
        let charges = j.u16(e, "charges");
        j.bool(e, "attuned");
        out.push((item_id, charges));
    }
    out
}

/// vector<TradeItemEntry> (load order) -> (slot, item_id, charges)
fn trade_items(j: &mut J, o: V, k: &str) -> Vec<(u16, u32, u16)> {
    let mut out = vec![];
    for e in j.arr(o, k) {
        let slot = j.u16(e, "slot");
        let item_id = j.u32(e, "item_id");
        for i in 1..=6 {
            j.u32(e, &format!("augment_{i}_id"));
            j.s(e, &format!("augment_{i}_name"));
        }
        j.s(e, "item_name");
        let charges = j.u16(e, "charges");
        j.bool(e, "in_bag");
        out.push((slot, item_id, charges));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sql::{Tables, many};

    fn run(t: i32, json: &str, next: i64) -> ([Vec<Row>; 12], i64) {
        let mut ids = HashMap::from([(t, next)]);
        let mut out: [Vec<Row>; 12] = Default::default();
        let mut etl = 0;
        assert!(route(
            Log {
                event_type_id: t,
                event_data: json.as_bytes(),
                created_at: 1700000000,
                etl_table_id: &mut etl
            },
            &mut ids,
            &mut out
        ));
        (out, etl)
    }
    fn sql(out: &[Vec<Row>; 12], i: usize) -> String {
        String::from_utf8(many(
            "INSERT",
            &Tables::REAL.name(TABLES[i].0),
            TABLES[i].1,
            &out[i],
        ))
        .unwrap()
    }

    #[test]
    fn loot_item_full_and_cereal_quirk() {
        let full = r#"{"item_id":1001,"item_name":"Rusty's Sword","charges":-1,"augment_1_id":5,"augment_2_id":0,"augment_3_id":0,"augment_4_id":0,"augment_5_id":0,"augment_6_id":0,"npc_id":77,"corpse_name":"a_rat's corpse"}"#;
        let (out, etl) = run(LOOT_ITEM, full, 41);
        assert_eq!(etl, 41);
        assert_eq!(
            sql(&out, LOOT),
            "INSERT INTO player_event_loot_items (id, item_id, item_name, charges, augment_1_id, augment_2_id, augment_3_id, augment_4_id, augment_5_id, augment_6_id, npc_id, corpse_name, created_at)  VALUES (0,1001,'Rusty\\'s Sword',-1,5,0,0,0,0,0,77,'a_rat\\'s corpse',FROM_UNIXTIME(1700000000))"
        );
        // what zone actually sends (CEREAL_NVP_IF_NONZERO drops zero augments): C++ stops at augment_1_id
        let (out, _) = run(
            LOOT_ITEM,
            r#"{"item_id":1001,"item_name":"Sword","charges":1,"npc_id":77,"corpse_name":"rat"}"#,
            1,
        );
        assert!(
            sql(&out, LOOT)
                .ends_with("VALUES (0,1001,'Sword',1,0,0,0,0,0,0,0,'',FROM_UNIXTIME(1700000000))")
        );
        // invalid JSON: zero row, still written
        let (out, _) = run(LOOT_ITEM, "not json", 1);
        assert!(
            sql(&out, LOOT)
                .ends_with("VALUES (0,0,'',0,0,0,0,0,0,0,0,'',FROM_UNIXTIME(1700000000))")
        );
    }

    #[test]
    fn merchant() {
        let j = r#"{"npc_id":9,"merchant_name":"Bob","merchant_type":0,"item_id":13005,"item_name":"Bread","charges":3,"cost":12,"alternate_currency_id":0,"player_money_balance":5000000000,"player_currency_balance":0}"#;
        let (out, _) = run(MERCHANT_SELL, j, 1);
        assert!(sql(&out, SELL).ends_with(
            "VALUES (0,9,'Bob',0,13005,'Bread',3,12,0,5000000000,0,FROM_UNIXTIME(1700000000))"
        ));
        let (out, _) = run(MERCHANT_PURCHASE, j, 1);
        assert_eq!(out[BUY].len(), 1);
        // a mistyped field (string cost) stops loading there
        let (out, _) = run(
            MERCHANT_SELL,
            &j.replace(r#""cost":12"#, r#""cost":"12""#),
            1,
        );
        assert!(
            sql(&out, SELL).ends_with(
                "VALUES (0,9,'Bob',0,13005,'Bread',3,0,0,0,0,FROM_UNIXTIME(1700000000))"
            )
        );
    }

    #[test]
    fn npc_handin_with_entries() {
        let j = r#"{"npc_id":5,"npc_name":"Guard","handin_items":[{"item_id":10,"item_name":"a","augment_ids":[],"augment_names":[],"charges":2,"attuned":false}],"handin_money":{"copper":1,"silver":2,"gold":3,"platinum":4},"return_items":[{"item_id":11,"item_name":"b","augment_ids":[0],"augment_names":[""],"charges":1,"attuned":true}],"return_money":{"copper":0,"silver":0,"gold":0,"platinum":9},"is_quest_handin":true}"#;
        let (out, etl) = run(NPC_HANDIN, j, 300);
        assert_eq!(etl, 300);
        assert!(
            sql(&out, HANDIN)
                .ends_with("VALUES (0,5,'Guard',1,2,3,4,0,0,0,9,1,FROM_UNIXTIME(1700000000))")
        );
        assert!(
            sql(&out, HANDIN_ENTRIES)
                .ends_with("VALUES (0,300,1,10,2,0,0,0,0,0,0,0,0),(0,300,2,11,1,0,0,0,0,0,0,0,0)")
        );
    }

    #[test]
    fn trade_with_entries() {
        let item = r#"{"slot":3000,"item_id":20,"augment_1_id":0,"augment_1_name":"","augment_2_id":0,"augment_2_name":"","augment_3_id":0,"augment_3_name":"","augment_4_id":0,"augment_4_name":"","augment_5_id":0,"augment_5_name":"","augment_6_id":0,"augment_6_name":"","item_name":"x","charges":1,"in_bag":false}"#;
        let j = format!(
            r#"{{"character_1_id":1,"character_1_name":"A","character_2_id":2,"character_2_name":"B","character_1_give_money":{{"platinum":4,"gold":3,"silver":2,"copper":1}},"character_2_give_money":{{"platinum":-1,"gold":0,"silver":0,"copper":0}},"character_1_give_items":[{item}],"character_2_give_items":[]}}"#
        );
        let (out, etl) = run(TRADE, &j, 7);
        assert_eq!(etl, 7);
        assert!(sql(&out, TRADE_T).ends_with(
            "VALUES (0,1,2,1,2,3,4,0,0,0,18446744073709551615,FROM_UNIXTIME(1700000000))"
        ));
        assert!(
            sql(&out, TRADE_ENTRIES)
                .ends_with("VALUES (0,7,1,3000,20,1,0,0,0,0,0,0,0,FROM_UNIXTIME(null))")
        );
    }

    #[test]
    fn speech_killed_aa() {
        let (out, _) = run(
            SPEECH,
            r#"{"to":"Bob","from":"Al","guild_id":3,"min_status":-1,"type":7,"message":"hi 'there'"}"#,
            1,
        );
        assert_eq!(
            sql(&out, SPEECH_T),
            "INSERT INTO player_event_speech (id, to_char_id, from_char_id, guild_id, type, min_status, message, created_at)  VALUES (0,'Bob','Al',3,7,4294967295,'hi \\'there\\'',FROM_UNIXTIME(1700000000))"
        );
        let (out, _) = run(
            KILLED_NPC,
            r#"{"npc_id":1,"npc_name":"rat","combat_time_seconds":4,"total_damage_per_second_taken":10,"total_heal_per_second_taken":0}"#,
            1,
        );
        assert!(sql(&out, KILLED).ends_with("VALUES (0,1,'rat',4,10,0,FROM_UNIXTIME(1700000000))"));
        let (out, _) = run(
            AA_PURCHASE,
            r#"{"aa_id":4294967295,"aa_cost":3,"aa_previous_id":-1,"aa_next_id":12}"#,
            1,
        );
        assert!(sql(&out, AA).ends_with("VALUES (0,-1,3,-1,12,FROM_UNIXTIME(1700000000))"));
    }

    #[test]
    fn no_processor_and_no_etl_ids() {
        let mut out: [Vec<Row>; 12] = Default::default();
        let mut etl = 0;
        let log = Log {
            event_type_id: KILLED_NAMED_NPC,
            event_data: b"{}",
            created_at: 0,
            etl_table_id: &mut etl,
        };
        assert!(!route(log, &mut HashMap::new(), &mut out));
        // without LoadEtlIds the row is still queued, with etl_table_id left at 0
        let log = Log {
            event_type_id: AA_PURCHASE,
            event_data: b"[]",
            created_at: 0,
            etl_table_id: &mut etl,
        };
        assert!(route(log, &mut HashMap::new(), &mut out));
        assert_eq!((etl, out[AA].len()), (0, 1));
    }
}
