//! WP-BOT3, the differential harness: the same bot scenario against the vanilla upstream C++ servers
//! (built separately, see crates/eq-bot/DIFF.md) and against the Rust servers,
//! then the decoded packets (per opcode) and the database rows the scenario wrote are compared.
//!
//! Needs EQEMU_SERVER_DIR (database credentials, read only), EQBOT_CPP_SRC (the upstream source tree)
//! and EQBOT_CPP_BIN (the folder with the C++
//! world, zone, loginserver and shared_memory programs, `.exe` on Windows); skips without them. Everything runs on
//! 127.0.0.1 with pid-derived or ephemeral ports (never a live port) against one scratch database
//! `test_eqbot_diff_<pid>` (the database user may only create `test_*` databases), dropped at the end.
//! The Rust servers use `zz_rustzone_eqbot<pid>_*` tables inside it; the C++ servers use the plain
//! tables. Nothing of the server folder is started, stopped or written.

mod combatstats;

use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use std::time::Duration;

use eq_bot::diff::{self, Mask, Rows};
use eq_bot::net::{Capture, Captured};
use eq_bot::{Bot, BotError, CharSpec, Config, Event};
use mysql_async::prelude::Queryable;
use rust_world::config::Config as WorldConfig;
use rust_world::db::Db as WorldDb;
use rust_world::rules::Rules;
use rust_world::{World, world};
use tokio::net::{TcpListener, UdpSocket};

mod diff_aamelee;
mod diff_cast;
mod diff_casting;
mod diff_death;
mod diff_economy;
mod diff_fuzz;
mod diff_gm;
mod diff_items;
mod diff_melee;
mod diff_pets;
mod diff_quest;
mod diff_social;
mod diff_spells;
mod diff_stats;
mod diff_trade;
mod diff_world;
mod diff_zoning;

const KEY: &str = "eqbotdiffkey";
const NAME: &str = "Eqbotdiff";

/// Tables created empty in the scratch database (the scenario writes them; no real characters).
const EMPTY_PREFIX: &[&str] = &[
    "character_",
    // the recipes a character has made (diff_items): the C++ run writes it before the Rust tables are copied
    "char_recipe_list",
    "account",
    "inventory",
    "guild",
    "data_buckets",
    "login_",
    "player_event",
    "trader",
    "sharedbank",
    "bot_",
    "group_",
    "raid_",
    "instance_list_player",
    "mail",
    "ucs",
    "petitions",
    "chatchannel",
    "buyer",
    "gm_ips",
    "ip_exemptions",
    "hackers",
    "reports",
    "eventlog",
    "zone_flags",
    "adventure",
    "saylink",
    "completed_tasks",
    "completed_shared",
    "tasks_",
    "shared_task",
    "dynamic_zone",
    "expedition",
    "respawn_times",
    "spawn2_disabled",
    "faction_values",
    "timers",
    "object_contents",
    "quest_",
    "keyring",
    "discovered_items",
    "lfguild",
    "player_titlesets",
    "titles",
    "merchantlist_temp",
    "traps",
    "tradeskill_recipe_entries_temp",
    "zone_state",
];

/// Table row dumps after the scenario: (table, column that identifies the character's rows is not
/// needed: the scratch tables started empty).
const DUMP: &[&str] = &[
    "account",
    "character_data",
    "character_bind",
    "character_skills",
    "character_languages",
    "character_currency",
    "character_material",
    "character_leadership_abilities",
    "character_spells",
    "character_memmed_spells",
    "character_alternate_abilities",
    "inventory",
    "guild_members",
    "character_corpses",
    "character_corpse_items",
    "faction_values",
];

/// Columns that legitimately differ between two runs: ids, timestamps, the session key.
const VOLATILE_COLS: &[&str] = &[
    "id",
    "account_id",
    "lsaccount_id",
    "charid",
    "char_id",
    "character_id",
    "ls_id",
    "time_played",
    // food and water tick with the time the scenario takes
    "hunger_level",
    "thirst_level",
    "lastlogin",
    "last_login",
    "creation_date",
    "birthday",
    "ts",
    "timestamp",
    "time_created",
    "date",
    "ip",
    "last_ip",
    "guid",
    "time_creation",
    "first_login",
    "e_last_invsnapshot",
    "mailkey",
    "forum_id",
    "revoked",
    "suspendeduntil",
    "time_updated",
    "account_creation",
    "created_at",
    "updated_at",
    // a corpse: when it died, and which corpse an item belongs to
    "time_of_death",
    "corpse_id",
];

/// Packet bytes that legitimately differ. Every entry says why; anything else is an unexplained diff.
fn masks() -> Vec<Mask> {
    let m = |op, from, len, after_name, why| Mask {
        op,
        from,
        len,
        after_name,
        custom: None,
        why,
    };
    vec![
        // Group::SendLeadershipAAUpdate (zone/groups.cpp:1085) rewrites yourname / membername of ONE packet for every
        // member and queues it each time; the RoF2 encoder runs later, so the first member's copy goes out with the
        // last member's name. The client takes the ranks from it, not the name. The Rust zone sends each its own name.
        m(
            "OP_GroupUpdate",
            64,
            64,
            false,
            "the leadership AA update: the C++ shares one buffer between the members (the last name wins)",
        ),
        m(
            "login:0x0018",
            10,
            64,
            false,
            "DES(reply): random session key and account id",
        ),
        m(
            "OP_SendLoginInfo",
            0,
            64,
            false,
            "\"<ls account id>\0<session key>\": per run",
        ),
        m(
            "OP_ZoneServerInfo",
            128,
            2,
            false,
            "zone UDP port is assigned per run",
        ),
        Mask {
            op: "OP_ItemPacket",
            from: 0,
            len: 0,
            after_name: false,
            custom: Some(blank_item_serials),
            why: "item serial numbers come from a global counter (one apart between the stacks), and the 4 unused bytes after \
                  an evolving item's block are uninitialised C++ stack (rof2.cpp:6501)",
        },
        m(
            "OP_TargetBuffs",
            4,
            4,
            false,
            "the time left of the 6 second tic: the tic timers of the two servers run in their own phase",
        ),
        m(
            "OP_TimeOfDay",
            0,
            usize::MAX,
            false,
            "world clock, wall time",
        ),
        m("OP_SendCharInfo", 283, 4, false, "LastLogin timestamp"),
        m("OP_CancelTrade", 0, 2, false, "our spawn (entity) id"),
        m("OP_SpawnAppearance", 4, 2, false, "our spawn (entity) id"),
        m(
            "OP_ClientUpdate",
            0,
            usize::MAX,
            false,
            "positions: where the bot and the NPCs walk is timing (which NPC it fought, how long)",
        ),
        m(
            "OP_BuffCreate",
            0,
            8,
            false,
            "entity id, and the ms left to the next buff tic (timing)",
        ),
        m("OP_SendFindableNPCs", 4, 4, false, "spawn (entity) id"),
        Mask {
            op: "OP_MobRename",
            from: 0,
            len: 0,
            after_name: false,
            custom: Some(blank_corpse_ids),
            why: "a corpse name ends in its entity id (Corpse::CalcCorpseName)",
        },
        m("OP_ZoneEntry", 0, 4, true, "spawn (entity) id"),
        m(
            "OP_PlayerProfile",
            0,
            4,
            false,
            "profile checksum (covers the fields below)",
        ),
        // 948 of the profile: cur_hp. After a respawn upstream's profile says -100 (Client::Process holds a dead client at
        // -100 and the state of the old client is saved with it, client_process.cpp:98), Rust's says the restored maximum.
        // A respawned player is at full health either way (CompleteConnect lifts hit points <= 0 to the maximum,
        // client_packet.cpp:1664); only the packet differs. Not traced to its source in the C++.
        m(
            "OP_PlayerProfile",
            948,
            4,
            false,
            "cur_hp of a respawned character (-100 upstream, see the comment)",
        ),
        m(
            "OP_PlayerProfile",
            14348,
            12,
            false,
            "birthday and last login timestamps",
        ),
        m(
            "OP_PlayerProfile",
            17421,
            4,
            false,
            "RestTimer: the seconds left of the rest timer, one more or less with the moment of the profile",
        ),
        m(
            "OP_ManaUpdate",
            0,
            4,
            false,
            "current mana: depends on the regen tics so far",
        ),
        m(
            "OP_EnduranceUpdate",
            0,
            4,
            false,
            "current endurance: depends on the regen tics so far",
        ),
        m(
            "OP_ManaChange",
            0,
            8,
            false,
            "current mana and endurance: the regen tics so far",
        ),
        m("OP_ManaUpdate", 8, 2, false, "our spawn (entity) id"),
        m("OP_EnduranceUpdate", 8, 2, false, "our spawn (entity) id"),
        m("OP_HPUpdate", 0, 2, false, "our spawn (entity) id"),
        Mask {
            op: "OP_GroundSpawn",
            from: 0,
            len: 0,
            after_name: false,
            custom: Some(blank_object_ids),
            why: "entity ids, and the C++'s uninitialised tail",
        },
        m(
            "OP_ClickObject",
            0,
            8,
            false,
            "entity ids of the object and the clicker",
        ),
        Mask {
            op: "OP_RespondAA",
            from: 0,
            len: 0,
            after_name: false,
            custom: Some(sort_aa_list),
            why: "the list follows `zone->aa_abilities` (a std::unordered_map): same entries, the library's order",
        },
        Mask {
            op: "OP_CharInventory",
            from: 0,
            len: 0,
            after_name: false,
            custom: Some(blank_item_serials),
            why: "item serial numbers come from a global counter (one apart between the stacks)",
        },
    ]
}

/// OP_RespondAA (RoF2 `AATable_Struct`): 24 bytes of totals, then 300 entries of (AA, value, charges), the unused
/// ones zero at the end. Sorts the used entries by AA.
fn sort_aa_list(b: &mut [u8]) {
    const HEAD: usize = 24;
    if b.len() < HEAD + 12 {
        return;
    }
    let (list, _) = b[HEAD..].as_chunks_mut::<12>();
    list.sort_by_key(|x| {
        let aa = u32::from_le_bytes(x[..4].try_into().unwrap());
        (aa == 0, aa)
    });
}

/// RoF2 item headers start with the serial as 16 ASCII digits and hold the instance id (the same
/// number) 44 bytes in: blank both.
fn blank_item_serials(b: &mut [u8]) {
    let mut i = 0;
    while i + 48 <= b.len() {
        if b[i..i + 16].iter().all(u8::is_ascii_digit) && b[i + 16] == 0 {
            b[i..i + 16].fill(b'0');
            b[i + 44..i + 48].fill(0);
            // `isEvolving` ends the 77 byte header; `EvolvingItem_Struct::unknown005` is its bytes 21 to 24
            if b.get(i + 76).is_some_and(|&e| e != 0)
                && let Some(tail) = b.get_mut(i + 98..i + 102)
            {
                tail.fill(0);
            }
            i += 48;
        } else {
            i += 1;
        }
    }
}

/// An evolving item's `unknown005` is stack the C++ never writes: only those bytes are blanked, and only for one.
#[test]
fn the_unused_tail_of_an_evolving_items_block_is_blanked() {
    for (evolving, tail) in [(1u8, 0u8), (0, 7)] {
        let mut b = vec![7u8; 120];
        b[..16].fill(b'1');
        b[16] = 0;
        b[76] = evolving;
        blank_item_serials(&mut b);
        assert_eq!(
            &b[97..103],
            [7, tail, tail, tail, tail, 7],
            "evolving {evolving}"
        );
    }
}

/// Database differences that are understood: (`table[0].column`, why). Anything else fails the test.
const KNOWN_DB_DIFFS: &[(&str, &str)] = &[
    (
        "character_data[0].cur_hp",
        "the fight's damage rolls decide the HP left (the zone-in HP matches: OP_HPUpdate)",
    ),
    (
        "character_data[0].endurance",
        "regen is per 6 second tic: the number of tics in a run is timing (the zone-in value matches: OP_EnduranceUpdate)",
    ),
    (
        "character_data[1].endurance",
        "the second character of the two-player scenarios: regen tics (timing)",
    ),
    (
        "character_data[0].mana",
        "regen is per 6 second tic (a caster); timing",
    ),
    (
        "character_data[0].exp",
        "which NPC the bot killed (the level, hence the experience, differs); both gained some (asserted)",
    ),
    (
        "character_data[0].RestTimer",
        "when the fight ended relative to the save",
    ),
    ("character_data[0].x", "where the fight ended"),
    ("character_data[0].y", "where the fight ended"),
    ("character_data[0].z", "where the fight ended"),
    ("character_data[0].heading", "where the fight ended"),
];

/// Opcodes compared as sets: the order the zone walks its spawns in is not defined.
const UNORDERED: &[&str] = &[
    // Client::SendAlternateAdvancementTable walks `zone->aa_abilities`, a std::unordered_map: the order is the
    // standard library's, and the client does not depend on it
    "OP_SendAATable",
    "OP_ZoneEntry",
    "OP_WearChange",
    "OP_GroundSpawn",
    "OP_SpawnDoor(door)",
    "OP_SendFindableNPCs",
];

/// OP_GroundSpawn: the drop ids (entity ids) are blanked (a ground spawn's rolled position is compared: both zones
/// draw it from the same seeded sequence). The C++ allocates `name + sizeof(Object_Struct) - 1` bytes and writes less:
/// what follows the object type is uninitialised heap there, so it is blanked as well.
fn blank_object_ids(b: &mut [u8]) {
    let Some(n) = b.get(4..).and_then(|r| r.iter().position(|&c| c == 0)) else {
        return;
    };
    let name_end = 4 + n + 1;
    // zone, instance, drop id, 0, heading, tilt x, tilt y, size, y, x, z, object type
    let end = name_end + 2 + 2 + 4 + 4 + 4 * 4 + 4 * 3 + 4;
    if b.len() < end {
        return;
    }
    b[end..].fill(0);
    b[..4].fill(0);
    b[name_end + 4..name_end + 8].fill(0);
}

/// OP_MobRename: old name, old name again, new name (64 bytes each); a corpse name ends in its entity id.
fn blank_corpse_ids(b: &mut [u8]) {
    for name in b.chunks_mut(64).take(3) {
        let end = name.iter().position(|&c| c == 0).unwrap_or(name.len());
        name[..end]
            .iter_mut()
            .rev()
            .take_while(|c| c.is_ascii_digit())
            .for_each(|c| *c = 0);
    }
}

/// One OP_SpawnDoor entry per door (the packet is a bare array of 100 byte records).
fn split_doors(t: &mut Vec<diff::Entry>) {
    let mut out = Vec::with_capacity(t.len());
    for e in t.drain(..) {
        if e.op == "OP_SpawnDoor" && !e.sent {
            for c in e.body.chunks(100) {
                out.push(diff::Entry {
                    op: "OP_SpawnDoor(door)".into(),
                    body: c.to_vec(),
                    ..e.clone()
                });
            }
        } else {
            out.push(e);
        }
    }
    *t = out;
}

/// Packets of the fight and its aftermath, which depend on the damage rolls.
const COMBAT_OPS: &[&str] = &[
    "OP_Damage",
    "OP_Animation",
    "OP_MobHealth",
    "OP_Death",
    "OP_ExpUpdate",
    "OP_Consider",
    "OP_AutoAttack",
    "OP_AutoAttack2",
    "OP_TargetMouse",
    "OP_TargetCommand",
    "OP_HPUpdate",
    "OP_MoveItem",
    "OP_DeleteSpawn",
    "OP_FormattedMessage",
    "OP_SimpleMessage",
    "OP_SpawnAppearance",
    "OP_BecomeCorpse",
    "OP_ItemPacket",
];

/// Zone packets that depend on timing (NPC movement) and are not compared.
fn timing_only(e: &diff::Entry) -> bool {
    e.link == "zone" && !e.sent && e.op == "OP_ClientUpdate"
}

struct Guard(Child);
impl Drop for Guard {
    fn drop(&mut self) {
        let _ = self.0.kill();
    }
}

fn free_udp() -> u16 {
    std::net::UdpSocket::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port()
}
fn free_tcp() -> u16 {
    std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port()
}

/// A server executable of this workspace (cargo build, then the path cargo reports).
fn rust_binary(name: &str) -> PathBuf {
    let out = Command::new(std::env::var("CARGO").unwrap_or_else(|_| "cargo".into()))
        .args(["build", "-p", name, "--message-format=json"])
        .output()
        .expect("run cargo");
    assert!(out.status.success(), "cargo build -p {name}");
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .filter_map(|l| serde_json::from_str::<serde_json::Value>(l).ok())
        .filter(|j| j["target"]["name"] == name)
        .find_map(|j| j["executable"].as_str().map(Into::into))
        .unwrap_or_else(|| panic!("{name} executable path"))
}

struct Creds {
    host: String,
    port: u16,
    user: String,
    pass: String,
    db: String,
}

fn creds(dir: &str) -> Creds {
    let j: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(format!("{dir}/eqemu_config.json")).unwrap())
            .unwrap();
    let d = &j["server"]["database"];
    let s = |k: &str| d[k].as_str().unwrap_or_default().to_string();
    Creds {
        host: s("host"),
        port: s("port").parse().unwrap_or(3306),
        user: s("username"),
        pass: s("password"),
        db: s("db"),
    }
}

fn pool(c: &Creds, db: &str) -> mysql_async::Pool {
    mysql_async::Pool::new(eq_db_repos::conn::opts(
        &c.host, c.port, &c.user, &c.pass, db,
    ))
}

/// Create the scratch database and copy the schema and content of the source one into it.
async fn seed_database(admin: &mysql_async::Pool, src: &str, scratch: &str, all_items: bool) {
    assert!(scratch.starts_with("test_eqbot_diff_"));
    let mut c = admin.get_conn().await.unwrap();
    c.query_drop(format!("DROP DATABASE IF EXISTS {scratch}"))
        .await
        .unwrap();
    c.query_drop(format!("CREATE DATABASE {scratch}"))
        .await
        .unwrap();
    c.query_drop("SET SESSION foreign_key_checks = 0")
        .await
        .unwrap();
    let tables: Vec<String> = c
        .query(format!(
            "SELECT table_name FROM information_schema.tables WHERE table_schema='{src}' AND table_type='BASE TABLE' AND table_name NOT LIKE 'zz%'"
        ))
        .await
        .unwrap();
    for t in tables {
        c.query_drop(format!("CREATE TABLE {scratch}.`{t}` LIKE {src}.`{t}`"))
            .await
            .unwrap();
        let empty = t.ends_with("_reference") || EMPTY_PREFIX.iter().any(|p| t.starts_with(p));
        if empty {
            continue;
        }
        let filter = if t == "items" && !all_items {
            format!(
                " WHERE id IN (SELECT item_id FROM {src}.starting_items) OR id IN (SELECT item FROM {src}.ground_spawns) OR id IN (SELECT itemid FROM {src}.object)"
            )
        } else {
            String::new()
        };
        c.query_drop(format!(
            "INSERT INTO {scratch}.`{t}` SELECT * FROM {src}.`{t}`{filter}"
        ))
        .await
        .unwrap();
    }
}

/// Where to stand to fight an NPC: `gap` units short of it on the line from `me` (here when already that close).
/// Never onto the NPC: the zone does not swing at a target exactly where the attacker stands.
fn stand_before(me: (f32, f32), npc: (f32, f32), gap: f32) -> (f32, f32) {
    let (dx, dy) = (npc.0 - me.0, npc.1 - me.1);
    let d = dx.hypot(dy);
    if d <= gap {
        return me;
    }
    let walk = d - gap;
    (me.0 + dx / d * walk, me.1 + dy / d * walk)
}

/// The character to create on both stacks: the first start zone (in a fixed order) that has NPCs.
async fn pick_spec(c: &mut mysql_async::Conn, class: u32) -> (CharSpec, String) {
    let r: (u32, u32, u32, u32, u32, u32, u32, u32, u32, u32, u32, String) = c
        .query_first(
            format!("SELECT c.race, c.class, c.deity, c.start_zone, a.base_str, a.base_dex, a.base_agi, a.base_sta, \
             a.base_int, a.base_wis, a.base_cha, z.short_name \
             FROM char_create_combinations c \
             JOIN char_create_point_allocations a ON a.id = c.allocation_id \
             JOIN zone z ON z.zoneidnumber = c.start_zone AND z.version = 0 \
             WHERE (SELECT COUNT(*) FROM spawn2 s WHERE s.zone = z.short_name AND s.version = 0) > 5 \
             AND ({any_start} OR EXISTS (SELECT 1 FROM start_zones t WHERE t.zone_id = c.start_zone AND t.player_race = c.race \
               AND t.player_class = c.class AND t.player_deity = c.deity AND t.start_zone <> 0 AND (t.x <> 0 OR t.y <> 0))) \
             ORDER BY (c.class = {class}) DESC, c.race, c.class, c.deity, c.start_zone LIMIT 1", any_start = if AA_CLASS.load(std::sync::atomic::Ordering::SeqCst) == 0 { "1 = 1" } else { "1 = 0" }),
        )
        .await
        .unwrap()
        .expect("a start zone with spawns");
    (
        CharSpec {
            name: NAME.into(),
            race: r.0,
            class: r.1,
            deity: r.2,
            start_zone: r.3,
            gender: 0,
            stats: [r.4, r.5, r.6, r.7, r.8, r.9, r.10],
        },
        r.11,
    )
}

/// What the optional steps did on one stack (None = ok).
type Steps = Vec<(&'static str, Option<String>)>;

/// The scenario: log in, create the character, zone in, wait for NPCs, say, move, then (soft steps,
/// recorded and not fatal) pick the first inventory item up and put it back, fight the nearest weak
/// NPC to its death, and camp.
async fn run_bot(
    mut cfg: Config,
    spec: &CharSpec,
    kind: &str,
    db: (mysql_async::Pool, String),
) -> (Vec<Captured>, Option<String>, Steps) {
    let cfg_b = cfg.clone();
    let cap = Capture::default();
    cfg.capture = Some(cap.clone());
    cfg.timeout = Duration::from_secs(30);
    cfg.request_aa = matches!(kind, "aa" | "aabuy");
    let mut steps: Steps = vec![];
    let mut plan = AaPlan::default();
    let err = async {
        let mut bot = Bot::connect(cfg)
            .await
            .map_err(|e| format!("connect: {e}"))?;
        bot.login("botuser", "botpass")
            .await
            .map_err(|e| format!("login: {e}"))?;
        bot.create_character(spec)
            .await
            .map_err(|e| format!("create: {e}"))?;
        // rows the scenario needs, before the character enters the world
        {
            let mut c = db.0.get_conn().await.map_err(|e| format!("db: {e}"))?;
            for q in seed_sql(kind, &db.1, &spec.name) {
                c.query_drop(q).await.map_err(|e| format!("seed: {e}"))?;
            }
            if kind == "aa" {
                for q in passive_aa_seed(&mut c, &db.1, spec).await? {
                    c.query_drop(q).await.map_err(|e| format!("seed: {e}"))?;
                }
            }
            if kind == "aabuy" {
                plan = aabuy_plan(&mut c, &db.1, spec).await?;
                for q in aabuy_seed(&db.1, &spec.name, &plan) {
                    c.query_drop(q).await.map_err(|e| format!("seed: {e}"))?;
                }
            }
        }
        bot.enter_world(&spec.name)
            .await
            .map_err(|e| format!("enter_world: {e}"))?;
        bot.wait_until(
            |m| m.spawns.values().any(|s| s.info.is_npc),
            Duration::from_secs(15),
        )
        .await
        .map_err(|e| format!("npcs: {e}"))?;
        tokio::time::sleep(Duration::from_secs(1)).await;
        bot.say("hello from eq-bot");
        tokio::time::sleep(Duration::from_millis(500)).await;
        let (x, y, z) = bot.with_model(|m| (m.me.x, m.me.y, m.me.z));
        bot.move_to_and_wait(x + 12.0, y, z, Duration::from_secs(10))
            .await
            .map_err(|e| format!("move: {e}"))?;
        tokio::time::sleep(Duration::from_millis(300)).await;

        if kind != "basic" {
            diff_death::set_db(&db);
            diff_aamelee::set_db(&db);
            diff_economy::set_db(&db);
            diff_zoning::set_db(&db);
            diff_casting::set_db(&db);
            diff_quest::set_db(&db);
            scenario_steps(&mut bot, kind, &mut steps, cfg_b, spec, &plan, cap.clone(), !db.1.is_empty(), &db).await;
        } else {
        // inventory: the first item to the cursor and back
        let first = bot.with_model(|m| m.inventory.and_then(|i| i.1));
        steps.push((
            "inventory",
            match first {
                Some((t, slot)) => {
                    let (t, slot) = (t as i16, slot as i16);
                    bot.move_item((t, slot), (0, 33), 1);
                    tokio::time::sleep(Duration::from_millis(500)).await;
                    bot.move_item((0, 33), (t, slot), 1);
                    tokio::time::sleep(Duration::from_millis(500)).await;
                    None
                }
                None => Some("no inventory item seen".to_string()),
            },
        ));

        // doors: click the nearest ones (not teleports) until one moves
        let r = async {
            let (mx, my) = bot.with_model(|m| (m.me.x, m.me.y));
            let mut doors: Vec<_> = bot.with_model(|m| {
                m.doors
                    .values()
                    .filter(|d| !matches!(d.open_type, 57 | 58))
                    .cloned()
                    .collect()
            });
            if doors.is_empty() {
                return Err("no doors seen".to_string());
            }
            doors.sort_by(|a, b| {
                let d = |x: &eq_bot::wire::DoorInfo| (x.x - mx).powi(2) + (x.y - my).powi(2);
                d(a).total_cmp(&d(b))
            });
            for d in doors.iter().take(40) {
                let mut ev = bot.events();
                bot.click_door(d.id);
                let moved = ev
                    .wait_for(
                        |e| matches!(e, Event::DoorMoved { id, .. } if *id == d.id),
                        Duration::from_millis(1500),
                    )
                    .await;
                let (bx, by, bz) = bot.with_model(|m| (m.me.x, m.me.y, m.me.z));
                eprintln!(
                    "diff_cpp doors: door {} (open type {}) at ({:.1}, {:.1}): {}; the bot is at ({bx:.1}, {by:.1}, {bz:.1})",
                    d.id,
                    d.open_type,
                    d.x,
                    d.y,
                    if moved.is_ok() { "moved" } else { "no move seen" }
                );
                if moved.is_ok() {
                    return Ok(());
                }
            }
            Err("no door opened".to_string())
        }
        .await;
        steps.push(("doors", r.err()));

        // combat: the nearest NPCs of level <= 3, one after the other until one dies
        let r = async {
            let mut tried: Vec<u16> = vec![];
            let mut last = String::from("no NPC of level <= 3");
            // every failed try, so the first one (a fight lost, an NPC that fled) is not hidden by the later ones
            let mut all: Vec<String> = vec![];
            for _ in 0..4 {
                let Some((id, nx, ny, nz)) = bot.with_model(|m| {
                    let me = m.me.clone();
                    m.spawns
                        .values()
                        .filter(|s| {
                            s.info.is_npc
                                && s.info.level <= 3
                                && !tried.contains(&(s.info.id as u16))
                        })
                        .min_by(|a, b| {
                            let d = |s: &eq_bot::model::Spawn| {
                                (s.info.x - me.x).powi(2) + (s.info.y - me.y).powi(2)
                            };
                            d(a).total_cmp(&d(b))
                        })
                        .map(|s| (s.info.id as u16, s.info.x, s.info.y, s.info.z))
                }) else {
                    break;
                };
                tried.push(id);
                // the straight walk takes distance / speed (28 units a second) and some slack
                let dist =
                    bot.with_model(|m| ((nx - m.me.x).powi(2) + (ny - m.me.y).powi(2)).sqrt());
                let walk = Duration::from_secs_f32(dist / 28.0 + 15.0);
                // stand 2 units short of it on the line from here: the last step of the walk then points at the
                // NPC (melee needs the attacker to face its target, within about 56 degrees)
                let (sx, sy) = bot.with_model(|m| stand_before((m.me.x, m.me.y), (nx, ny), 2.0));
                if let Err(e) = bot.move_to_and_wait(sx, sy, nz, walk).await {
                    let (bx, by, bz, dead) = bot.with_model(|m| {
                        (m.me.x, m.me.y, m.me.z, m.dead.contains_key(&m.me.id))
                    });
                    last = format!(
                        "walk to the NPC {id} at ({nx:.1}, {ny:.1}, {nz:.1}), {dist:.0} units away, try {}: the bot ended at ({bx:.1}, {by:.1}, {bz:.1}) (dead: {dead}): {e}",
                        tried.len()
                    );
                    all.push(last.clone());
                    continue;
                }
                bot.face(nx, ny);
                bot.target_id(id);
                tokio::time::sleep(Duration::from_millis(300)).await;
                bot.auto_attack(true);
                // chase: NPCs wander and flee, so walk to where it is now every two seconds
                let mut dead = Err(BotError::from("not started"));
                for _ in 0..22 {
                    dead = bot
                        .wait_until(|m| !m.spawns.contains_key(&id), Duration::from_secs(2))
                        .await;
                    if dead.is_ok() {
                        break;
                    }
                    if let Some((x, y, z)) = bot
                        .with_model(|m| m.spawns.get(&id).map(|s| (s.info.x, s.info.y, s.info.z)))
                    {
                        let (sx, sy) = bot.with_model(|m| stand_before((m.me.x, m.me.y), (x, y), 1.5));
                        let me = bot.with_model(|m| (m.me.x, m.me.y));
                        if (sx - me.0).hypot(sy - me.1) > 0.1 {
                            bot.move_to(sx, sy, z);
                        } else {
                            // close enough: stop and turn toward it (the melee needs the target in front)
                            bot.stop();
                            bot.face(x, y);
                        }
                    }
                }
                bot.auto_attack(false);
                match dead {
                    Ok(()) => return Ok::<(), String>(()),
                    Err(e) => {
                        let dead = bot.with_model(|m| m.dead.contains_key(&m.me.id));
                        last = format!("the NPC {id} did not die, the bot is dead: {dead}: {e}");
                        all.push(last.clone());
                    }
                }
            }
            Err(if all.is_empty() { last } else { all.join(" | ") })
        }
        .await;
        steps.push(("combat", r.err()));

        // the ground spawn (last: the walk to it must not disturb the fight): pick it up (it goes to the cursor, everyone is told it is gone)
        let r = async {
            let obj = bot
                // a ground spawn goes out with object type 0 and a model name ("IT63", or "IT35_ACTORDEF")
                .with_model(|m| {
                    m.objects
                        .values()
                        .find(|o| {
                            o.kind == 0
                                && o.name.starts_with("IT")
                                && !o.name.trim_end_matches("_ACTORDEF").contains('_')
                        })
                        .cloned()
                })
                .ok_or("no ground spawn seen")?;
            // the Rust zone (unlike upstream) refuses a pickup from afar: walk up to it first
            let (sx, sy, sz) = bot.with_model(|m| (m.me.x, m.me.y, m.me.z));
            bot.move_to(obj.x, obj.y, obj.z);
            let near = |m: &eq_bot::Model| {
                ((m.me.x - obj.x).powi(2) + (m.me.y - obj.y).powi(2)).sqrt() < 40.0
            };
            let _ = bot.wait_until(near, Duration::from_secs(30)).await;
            let mut ev = bot.events();
            bot.click_object(obj.drop_id);
            let gone = ev
                .wait_for(
                    |e| matches!(e, Event::ObjectGone(id) if *id == obj.drop_id),
                    Duration::from_secs(3),
                )
                .await
                .map(|_| ())
                .map_err(|e| e.to_string());
            // back where the next step expects the bot
            let _ = bot
                .move_to_and_wait(sx, sy, sz, Duration::from_secs(30))
                .await;
            gone
        }
        .await;
        steps.push(("ground_spawn", r.err()));
        }
        tokio::time::sleep(Duration::from_millis(300)).await;
        tokio::time::sleep(Duration::from_secs(1)).await;
        bot.camp(Duration::from_millis(300))
            .await
            .map_err(|e| format!("camp: {e}"))?;
        tokio::time::sleep(Duration::from_millis(1500)).await;
        Ok::<(), String>(())
    }
    .await
    .err();
    let v = cap.lock().unwrap().clone();
    (v, err, steps)
}

/// `SELECT *` of each dumped table as text, `<db>.<prefix><table>`.
/// EQBOT_DIFF_ORDER=<dir>: the zone packets in arrival order (direction, wire opcode, size, first 40 bytes).
fn dump_order(tag: &str, cap: &[Captured]) {
    let Ok(dir) = std::env::var("EQBOT_DIFF_ORDER") else {
        return;
    };
    let mut o = String::new();
    for c in cap.iter().filter(|c| c.link == "zone") {
        let h: String = c
            .body
            .iter()
            .take(if std::env::var("EQBOT_DIFF_FULL").is_ok() {
                usize::MAX
            } else {
                40
            })
            .map(|b| format!("{b:02x}"))
            .collect();
        o += &format!(
            "{} {:04x} {} {h}
",
            if c.sent { "C>S" } else { "S>C" },
            c.wire,
            c.body.len()
        );
    }
    std::fs::write(Path::new(&dir).join(format!("{tag}.txt")), o).unwrap();
}

async fn dump(pool: &mysql_async::Pool, db: &str, prefix: &str, extra: &[&str]) -> Rows {
    let mut c = pool.get_conn().await.unwrap();
    let mut out = Rows::new();
    for t in DUMP.iter().chain(extra) {
        let rows: Vec<mysql_async::Row> = c
            .query(format!(
                "SELECT * FROM {db}.`{prefix}{t}`{}",
                if *t == "character_data" {
                    " ORDER BY name"
                } else {
                    ""
                }
            ))
            .await
            .unwrap_or_default();
        let v = rows
            .iter()
            .map(|r| {
                r.columns_ref()
                    .iter()
                    .enumerate()
                    .map(|(i, col)| (col.name_str().to_string(), r[i].as_sql(true)))
                    .collect()
            })
            .collect();
        out.insert((*t).to_string(), v);
    }
    out
}

fn wait_log(path: &Path, needle: &str, secs: u64) -> bool {
    wait_log_n(path, needle, 1, secs)
}

/// The log holds `needle` at least `n` times.
fn wait_log_n(path: &Path, needle: &str, n: usize, secs: u64) -> bool {
    let end = std::time::Instant::now() + Duration::from_secs(secs);
    while std::time::Instant::now() < end {
        if std::fs::read_to_string(path).is_ok_and(|s| s.matches(needle).count() >= n) {
            return true;
        }
        std::thread::sleep(Duration::from_millis(200));
    }
    false
}

/// async: blocking a worker would strand a task spawned last (tokio's LIFO slot)
async fn wait_log_async(path: &Path, needle: &str, secs: u64) -> bool {
    let end = std::time::Instant::now() + Duration::from_secs(secs);
    while std::time::Instant::now() < end {
        if std::fs::read_to_string(path).is_ok_and(|s| s.contains(needle)) {
            return true;
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    false
}

/// The C++ stack's logs (`*.log` of its temporary directory and its `logs/` tree: world, zone, zone2, the file logs of
/// the log categories that are on) next to the report, the last 8 MB of each: the artifact of the job.
fn keep_cpp_logs(tmp: &Path, report: &Path, kind: &str) {
    const KEEP: u64 = 8 << 20;
    let Some(dir) = report.parent().map(|d| d.join(format!("cpp-logs-{kind}"))) else {
        return;
    };
    let mut todo = vec![(tmp.to_path_buf(), false)];
    while let Some((d, in_logs)) = todo.pop() {
        let Ok(rd) = std::fs::read_dir(&d) else {
            continue;
        };
        for e in rd.flatten() {
            let p = e.path();
            if p.is_dir() {
                if in_logs || p.file_name().is_some_and(|n| n == "logs") {
                    todo.push((p, true));
                }
                continue;
            }
            if p.extension().is_none_or(|x| x != "log") {
                continue;
            }
            let Ok(bytes) = std::fs::read(&p) else {
                continue;
            };
            let from = bytes.len().saturating_sub(KEEP as usize);
            let rel = p
                .strip_prefix(tmp)
                .unwrap_or(&p)
                .to_string_lossy()
                .replace('/', "_");
            // the lines about a pet, and the end of the second zone's log, go to the job log too: the artifact of a job
            // is not readable from everywhere
            if kind == "pzone" {
                let text = String::from_utf8_lossy(&bytes[from..]);
                for l in text
                    .lines()
                    .filter(|l| l.to_ascii_lowercase().contains("pet"))
                    .take(400)
                {
                    eprintln!("CPPLOG {kind} {rel} {l}");
                }
                if rel.contains("zone2") {
                    let lines: Vec<&str> = text.lines().collect();
                    for l in &lines[lines.len().saturating_sub(120)..] {
                        eprintln!("CPPLOG-TAIL {kind} {rel} {l}");
                    }
                }
            }
            let _ = std::fs::create_dir_all(&dir);
            let _ = std::fs::write(dir.join(rel), &bytes[from..]);
        }
    }
}

struct CppStack {
    cfg: Config,
    _procs: Vec<Guard>,
}

/// Start the C++ loginserver, world and a dynamic zone on loopback test ports.
fn start_cpp(
    bin: &Path,
    tmp: &Path,
    c: &Creds,
    scratch: &str,
    patches: &Path,
    zones: usize,
    ucs: bool,
) -> CppStack {
    std::fs::create_dir_all(tmp.join("logs")).unwrap();
    for f in std::fs::read_dir(patches).unwrap().flatten() {
        let n = f.file_name();
        if n.to_string_lossy().ends_with(".conf") {
            std::fs::copy(f.path(), tmp.join(n)).unwrap();
        }
    }
    // the zone refuses to start without a quest plugin that mentions CheckHandin (even with no Lua/Perl)
    for d in [
        "lua_modules",
        "plugins",
        "quests/plugins",
        "quests/lua_modules",
    ] {
        std::fs::create_dir_all(tmp.join(d)).unwrap();
        std::fs::write(tmp.join(d).join("stub.txt"), "CheckHandin").unwrap();
    }
    let (ltcp, sod, udp, wtcp, ports) =
        (free_tcp(), free_udp(), free_udp(), free_tcp(), free_udp());
    let dbj = serde_json::json!({"host": c.host, "port": c.port.to_string(), "username": c.user,
        "password": c.pass, "db": scratch});
    let cfg = serde_json::json!({"server": {
        "zones": {"defaultstatus": "0", "ports": {"low": ports.to_string(), "high": (ports + 9).to_string()}},
        "world": {"address": "127.0.0.1", "localaddress": "127.0.0.1",
                  "tcp": {"ip": "127.0.0.1", "port": wtcp.to_string()},
                  "telnet": {"ip": "127.0.0.1", "port": free_tcp().to_string(), "enabled": "false"},
                  "api": {"enabled": false}, "key": KEY, "shortname": "tst", "longname": "Bot Test World",
                  "loginserver1": {"host": "127.0.0.1", "port": ltcp.to_string(), "account": "", "password": "", "legacy": "0"}},
        "database": dbj, "qsdatabase": dbj,
        "ucs": {"host": "127.0.0.1", "port": free_tcp().to_string()},
        "directories": {"shared_memory": "shared/", "logs": "logs/", "maps": "maps/", "quests": "quests/"}}});
    std::fs::write(tmp.join("eqemu_config.json"), cfg.to_string()).unwrap();
    let login = serde_json::json!({
        "database": {"host": c.host, "port": c.port, "db": scratch, "user": c.user, "password": c.pass},
        "account": {"auto_create_accounts": true},
        "worldservers": {"unregistered_allowed": true},
        "web_api": {"enabled": false},
        "security": {"mode": 14},
        "general": {"listen_port": ltcp},
        "client_configuration": {"titanium_port": free_udp(), "sod_port": sod, "larion_port": free_udp(),
                                 "display_expansions": true, "max_expansions_mask": 524287}});
    std::fs::write(tmp.join("login.json"), login.to_string()).unwrap();
    let sodconf = include_str!("../../loginserver/tests/sod_opcodes.conf");
    for f in [
        "login_opcodes.conf",
        "login_opcodes_sod.conf",
        "login_opcodes_larion.conf",
    ] {
        std::fs::write(tmp.join(f), sodconf).unwrap();
    }
    // shared memory (items, spells) from the scratch database
    let st = Command::new(bin.join(format!("shared_memory{}", std::env::consts::EXE_SUFFIX)))
        .current_dir(tmp)
        .stdout(Stdio::from(
            std::fs::File::create(tmp.join("shared_memory.log")).unwrap(),
        ))
        .stderr(Stdio::null())
        .status()
        .expect("run shared_memory.exe");
    assert!(
        st.success(),
        "shared_memory.exe (see {}/shared_memory.log)",
        tmp.display()
    );
    let spawn = |exe: &str, args: &[&str], env: Option<u16>| {
        // a second zone process logs to zone2.log
        let tag = if args.first().is_some_and(|a| a.ends_with('2')) {
            "2"
        } else {
            ""
        };
        let log = std::fs::File::create(tmp.join(format!("{exe}{tag}.log"))).unwrap();
        let mut cmd = Command::new(bin.join(format!("{exe}{}", std::env::consts::EXE_SUFFIX)));
        cmd.args(args)
            .current_dir(tmp)
            .stdout(Stdio::from(log.try_clone().unwrap()))
            .stderr(Stdio::from(log));
        if let Some(p) = env {
            cmd.env("EQEMU_WORLD_UDP_PORT", p.to_string());
        }
        // the C++ side of the seeded draws (eqbot-rng-seed.patch): only for a scenario that compares the two stacks packet
        // by packet. The statistical ones (diff_world, combatstats, ...) sample many zone boots and fights: a seed would
        // give every boot of a C++ zone the same draws (`zone->random` is made again with each Zone)
        if SEEDED.load(std::sync::atomic::Ordering::SeqCst) {
            cmd.env(
                "EQBOT_RNG_SEED",
                SEED.load(std::sync::atomic::Ordering::SeqCst).to_string(),
            );
        } else {
            cmd.env_remove("EQBOT_RNG_SEED");
        }
        Guard(cmd.spawn().unwrap_or_else(|e| panic!("start {exe}: {e}")))
    };
    let mut procs = vec![spawn("loginserver", &[], None)];
    std::thread::sleep(Duration::from_secs(3));
    procs.push(spawn("world", &[], Some(udp)));
    assert!(
        wait_log(&tmp.join("world.log"), "Connected to Loginserver", 90),
        "C++ world did not start (see {}/world.log)",
        tmp.display()
    );
    procs.push(spawn("zone", &["dynamic_eqbot"], None));
    // the zone process is free for world to boot a zone on once it was given its port
    assert!(
        wait_log(&tmp.join("world.log"), "Auto zone port configuration", 90),
        "C++ zone did not register with world (see {}/zone.log)",
        tmp.display()
    );
    if zones > 1 {
        procs.push(spawn("zone", &["dynamic_eqbot2"], None));
        assert!(
            wait_log_n(
                &tmp.join("world.log"),
                "Auto zone port configuration",
                2,
                90
            ),
            "the second C++ zone did not register with world (see {}/zone2.log)",
            tmp.display()
        );
    }
    if ucs {
        procs.push(spawn("ucs", &[], None));
        assert!(
            wait_log(&tmp.join("world.log"), "New UCS Server connection from", 90),
            "C++ ucs did not reach world (see {}/ucs.log)",
            tmp.display()
        );
    }
    std::thread::sleep(Duration::from_secs(2));
    let mut cfg = Config::new(SocketAddr::from(([127, 0, 0, 1], udp)));
    cfg.login_addr = Some(SocketAddr::from(([127, 0, 0, 1], sod)));
    CppStack { cfg, _procs: procs }
}

#[test]
fn cpp_and_rust_servers_agree_on_the_scenario() {
    agree("basic");
}

#[test]
fn cpp_and_rust_agree_on_a_merchant() {
    agree("merchant");
}

#[test]
fn cpp_and_rust_agree_on_the_inventory() {
    agree("inventory");
}

#[test]
fn cpp_and_rust_agree_on_a_group() {
    agree("group");
}

#[test]
fn cpp_and_rust_agree_on_a_quest() {
    agree("quest");
}

#[test]
fn cpp_and_rust_agree_on_spells() {
    agree("spells");
}

#[test]
fn cpp_and_rust_agree_on_a_kill_and_its_loot() {
    agree("kill");
}

#[test]
fn cpp_and_rust_agree_on_skill_ups() {
    agree("skillup");
}

#[test]
fn cpp_and_rust_agree_on_a_death_and_respawn() {
    agree("death");
}

#[test]
fn cpp_and_rust_agree_on_zoning() {
    agree("zoning");
}

#[test]
fn cpp_and_rust_agree_on_a_trade() {
    agree("trade");
}

/// Death, experience, faction and quest hand-ins (`diff_death`, DIFF_DEATH.md): `EQBOT_DEATH=1` to run them (eight
/// scenarios of a few minutes each on both stacks).
fn agree_death(kind: &'static str) {
    if std::env::var("EQBOT_DEATH").is_err() {
        eprintln!("EQBOT_DEATH not set: skipping {kind}");
        return;
    }
    agree(kind);
}

#[test]
fn diff_death_experience_of_a_kill_at_every_level_gap() {
    agree_death("dxp");
}

#[test]
fn diff_death_experience_of_a_group_and_a_raid() {
    agree_death("dgroup");
}

#[test]
fn diff_death_experience_loss_and_the_corpse() {
    agree_death("ddeath");
}

#[test]
fn diff_death_resurrection_by_spell() {
    agree_death("drez");
}

#[test]
fn diff_death_faction_hits_and_cons() {
    agree_death("dfaction");
}

#[test]
fn diff_death_quest_hand_ins() {
    agree_death("dhandin");
}

#[test]
fn diff_death_corpse_drag_and_consent() {
    agree_death("dcorpse");
}

#[test]
fn diff_death_aa_experience_from_kills() {
    agree_death("dxpaa");
}

/// Casting mechanics and focus effects (`diff_casting`, DIFF_CASTING.md): `EQBOT_CASTING=1` to run them (nine
/// scenarios of a few minutes each on both stacks).
fn agree_casting(kind: &'static str) {
    if std::env::var("EQBOT_CASTING").is_err() {
        eprintln!("EQBOT_CASTING not set: skipping {kind}");
        return;
    }
    agree_class(kind, diff_casting::class_of(kind));
}

#[test]
fn diff_casting_memorize_and_scribe() {
    agree_casting("cmem");
}

#[test]
fn diff_casting_refusals_and_interruptions() {
    agree_casting("crefuse");
}

#[test]
fn diff_casting_mana_cost() {
    agree_casting("cmana");
}

#[test]
fn diff_casting_item_clicks() {
    agree_casting("cclick");
}

#[test]
fn diff_casting_bard_songs() {
    agree_casting("cbard");
}

#[test]
fn diff_casting_focus_effects() {
    agree_casting("cfocus");
}

#[test]
fn diff_casting_fizzle_rate() {
    agree_casting("cfizzle");
}

#[test]
fn diff_casting_channeling_rate() {
    agree_casting("cchannel");
}

#[test]
fn diff_casting_skill_up_rate() {
    agree_casting("cskill");
}

/// Pets (`diff_pets`, DIFF_PETS.md): `EQBOT_PETS=1` to run them (a few minutes each on both stacks).
fn agree_pets(kind: &'static str) {
    if std::env::var("EQBOT_PETS").is_err() {
        eprintln!("EQBOT_PETS not set: skipping {kind}");
        return;
    }
    agree_class(kind, diff_pets::class_of(kind));
}

#[test]
fn diff_pets_magician_pets() {
    agree_pets("pmage");
}

#[test]
fn diff_pets_necromancer_pets() {
    agree_pets("pnec");
}

#[test]
fn diff_pets_beastlord_warders() {
    agree_pets("pbst");
}

#[test]
fn diff_pets_enchanter_animations() {
    agree_pets("penc");
}

#[test]
fn diff_pets_commands() {
    agree_pets("pcmd");
}

#[test]
fn diff_pets_items_given_to_a_pet() {
    agree_pets("pgive");
}

#[test]
fn diff_pets_buffs_and_the_buff_window() {
    agree_pets("pbuff");
}

#[test]
fn diff_pets_zoning_and_the_suspended_minion() {
    agree_pets("pzone");
}

#[test]
fn diff_pets_charm() {
    agree_pets("pcharm");
}

#[test]
fn diff_pets_familiar_and_mount() {
    agree_pets("pfam");
}

/// Inventory, tradeskills and doors (`diff_items`, DIFF_ITEMS.md): one script of operations per kind.
#[test]
fn cpp_and_rust_agree_on_item_moves() {
    agree("itgen");
}

#[test]
fn cpp_and_rust_agree_on_bags() {
    agree("itbag");
}

#[test]
fn cpp_and_rust_agree_on_the_bank() {
    agree("itbank");
}

#[test]
fn cpp_and_rust_agree_on_coin() {
    agree("itcoin");
}

#[test]
fn cpp_and_rust_agree_on_augments() {
    agree("augment");
}

#[test]
fn cpp_and_rust_agree_on_tradeskill_combines() {
    agree("tskill");
}

/// Success and skill-up rates of a combine (`EQBOT_TSRATE=<combines per stack>`, minutes per stack).
#[test]
fn cpp_and_rust_agree_on_tradeskill_rates() {
    if diff_items::rate_combines().is_some() {
        // EQBOT_TSKINDS=tslow,tsup: only these
        let only = std::env::var("EQBOT_TSKINDS").unwrap_or_default();
        for kind in ["tsrate", "tslow", "tsup"] {
            if only.is_empty() || only.split(',').any(|k| k == kind) {
                agree(kind);
            }
        }
    }
}

#[test]
fn cpp_and_rust_agree_on_auto_combines() {
    agree("tsauto");
}

#[test]
fn cpp_and_rust_agree_on_doors() {
    agree("doors");
}

/// The classic door rule: the key must be on the cursor.
#[test]
fn cpp_and_rust_agree_on_doors_with_the_key_on_the_cursor() {
    agree("doorsc");
}

#[test]
fn cpp_and_rust_agree_on_object_pickups() {
    agree("objs");
}

/// The quest system (`diff_quest`, DIFF_QUEST.md): `EQBOT_QUEST=1` to run them (four scenarios of a minute or two on
/// each stack); `EQBOT_RUST_ONLY=1` runs the Rust stack alone and prints what its scripts logged.
fn agree_quest(kind: &'static str) {
    if std::env::var("EQBOT_QUEST").is_err() {
        eprintln!("EQBOT_QUEST not set: skipping {kind}");
        return;
    }
    agree(kind);
}

#[test]
fn diff_quest_read_after_write() {
    agree_quest("qorder");
}

#[test]
fn diff_quest_event_coverage() {
    agree_quest("qevents");
}

#[test]
fn diff_quest_api_return_values() {
    agree_quest("qapi");
}

#[test]
fn diff_quest_timers_signals_buckets_spawns_globals() {
    agree_quest("qdata");
}

/// The activated AAs of a caster class (`EQBOT_AA=1` to run them: a class takes minutes on each stack): a
/// level 100 character of the class owns every AA of the class that casts a spell, at its last rank, and
/// activates each in turn against a target dummy, a group member and its pet; what both bots saw is compared
/// AA by AA (see `aa_step`).
fn agree_aa(class: u32) {
    if std::env::var("EQBOT_AA").is_err() {
        eprintln!("EQBOT_AA not set: skipping the activated AAs of class {class}");
        return;
    }
    agree_class("aacast", class);
}

#[test]
fn cpp_and_rust_agree_on_cleric_aas() {
    agree_aa(2);
}

#[test]
fn cpp_and_rust_agree_on_druid_aas() {
    agree_aa(6);
}

#[test]
fn cpp_and_rust_agree_on_shaman_aas() {
    agree_aa(10);
}

#[test]
fn cpp_and_rust_agree_on_necromancer_aas() {
    agree_aa(11);
}

#[test]
fn cpp_and_rust_agree_on_wizard_aas() {
    agree_aa(12);
}

#[test]
fn cpp_and_rust_agree_on_magician_aas() {
    agree_aa(13);
}

#[test]
fn cpp_and_rust_agree_on_enchanter_aas() {
    agree_aa(14);
}

#[test]
fn cpp_and_rust_agree_on_beastlord_aas() {
    agree_aa(15);
}

/// One test per class: a level 70 character that owns every AA its class can train, at the top rank
/// (docs: DIFF.md, "AA scenarios"). The class numbers are upstream's `Class::Warrior`... `Class::Berserker`.
macro_rules! passive_aa_tests {
    ($($name:ident: $class:expr,)*) => {
        $(
            #[test]
            fn $name() {
                agree_class("aa", $class);
            }
        )*
    };
}

passive_aa_tests! {
    cpp_and_rust_agree_on_the_passive_aas_of_a_warrior: 1,
    cpp_and_rust_agree_on_the_passive_aas_of_a_cleric: 2,
    cpp_and_rust_agree_on_the_passive_aas_of_a_paladin: 3,
    cpp_and_rust_agree_on_the_passive_aas_of_a_ranger: 4,
    cpp_and_rust_agree_on_the_passive_aas_of_a_shadow_knight: 5,
    cpp_and_rust_agree_on_the_passive_aas_of_a_druid: 6,
    cpp_and_rust_agree_on_the_passive_aas_of_a_monk: 7,
    cpp_and_rust_agree_on_the_passive_aas_of_a_bard: 8,
    cpp_and_rust_agree_on_the_passive_aas_of_a_rogue: 9,
    cpp_and_rust_agree_on_the_passive_aas_of_a_shaman: 10,
    cpp_and_rust_agree_on_the_passive_aas_of_a_necromancer: 11,
    cpp_and_rust_agree_on_the_passive_aas_of_a_wizard: 12,
    cpp_and_rust_agree_on_the_passive_aas_of_a_magician: 13,
    cpp_and_rust_agree_on_the_passive_aas_of_an_enchanter: 14,
    cpp_and_rust_agree_on_the_passive_aas_of_a_beastlord: 15,
    cpp_and_rust_agree_on_the_passive_aas_of_a_berserker: 16,
}

/// AA purchases (OP_AAAction buy): a plain rank, the next rank, one already owned, a rank without its
/// predecessor, the level requirement's edge on both sides, a missing prerequisite (then met), an ability the
/// class cannot use, one rank past the maximum, a rank that costs more than the points left.
#[test]
fn cpp_and_rust_agree_on_buying_aas_as_a_warrior() {
    agree_class("aabuy", 1);
}

#[test]
fn cpp_and_rust_agree_on_buying_aas_as_a_wizard() {
    agree_class("aabuy", 12);
}

/// Zoning, binding, teleport spells, death and respawn, camping and instances (`diff_zoning`, DIFF_ZONING.md):
/// `EQBOT_ZONING=1` to run them (a few minutes each on both stacks).
fn agree_zoning(kind: &'static str) {
    if std::env::var("EQBOT_ZONING").is_err() {
        eprintln!("EQBOT_ZONING not set: skipping {kind}");
        return;
    }
    agree(kind);
}

#[test]
fn diff_zoning_through_a_zone_line_and_back() {
    agree_zoning("zline");
}

#[test]
fn diff_zoning_a_zone_the_character_is_too_low_for() {
    agree_zoning("zrestrict");
}

#[test]
fn diff_zoning_bind_affinity() {
    agree_zoning("zbind");
}

#[test]
fn diff_zoning_gate_succor_evacuate_translocate_teleport() {
    agree_zoning("zspell");
}

#[test]
fn diff_zoning_death_and_respawn_at_the_bind_point() {
    agree_zoning("zdeath");
}

#[test]
fn diff_zoning_the_hover_timer_runs_out() {
    agree_zoning("zhover");
}

#[test]
fn diff_zoning_death_without_a_hover_window() {
    agree_zoning("zdeath0");
}

#[test]
fn diff_zoning_camp_and_log_in_at_the_saved_spot() {
    agree_zoning("zcamp");
}

#[test]
fn diff_zoning_resurrection_from_another_zone() {
    agree_zoning("zrez");
}

#[test]
fn diff_zoning_expedition_instance() {
    agree_zoning("zinst");
}

#[test]
fn diff_zoning_summon_corpse_and_drag_across_a_zone_line() {
    agree_zoning("zcorpse");
}

/// Player economy and instances (`diff_economy`, DIFF_ECONOMY.md): `EQBOT_ECONOMY=1` to run them (a few minutes each on
/// both stacks).
fn agree_economy(kind: &'static str) {
    if std::env::var("EQBOT_ECONOMY").is_err() {
        eprintln!("EQBOT_ECONOMY not set: skipping {kind}");
        return;
    }
    agree(kind);
}

#[test]
fn diff_economy_player_trade_window() {
    agree_economy("etrade");
}

#[test]
fn diff_economy_bazaar_trader_mode() {
    agree_economy("ebazaar");
}

#[test]
fn diff_economy_buyer_mode() {
    agree_economy("ebuyer");
}

#[test]
fn diff_economy_parcels() {
    agree_economy("eparcel");
}

#[test]
fn diff_economy_expedition_and_instance() {
    agree_economy("edz");
}

#[test]
fn diff_economy_who() {
    agree_economy("ewho");
}

/// Merchants and tradeskills (`diff_trade`, DIFF_TRADE.md): `EQBOT_TRADE=1` to run them.
fn agree_trade(kind: &'static str) {
    if std::env::var("EQBOT_TRADE").is_err() {
        eprintln!("EQBOT_TRADE not set: skipping {kind}");
        return;
    }
    agree(kind);
}

#[test]
fn diff_trade_merchant_window() {
    agree_trade("tmerch");
}

#[test]
fn diff_trade_alternate_currency_merchant() {
    agree_trade("tmerchx");
}

#[test]
fn diff_trade_merchant_classic_prices() {
    agree_trade("tmerchc");
}

#[test]
fn diff_trade_merchant_price_rules() {
    agree_trade("tmerchm");
}

#[test]
fn diff_trade_recipes_and_world_container() {
    agree_trade("trecipe");
}

/// The activated AAs of the melee and hybrid classes (`diff_aamelee`): a level 70 character of the class owns every
/// activatable AA of it at the top rank, each is activated on the same script on both stacks and the packets of the
/// next seconds, and of a second activation inside the recast, are compared one AA at a time.
/// EQBOT_AA_ONCE: no second try (a run takes minutes; for working on a difference).
fn agree_melee_aas(class: u32) {
    agree_class("aamelee", class);
}

#[test]
fn cpp_and_rust_agree_on_the_activated_aas_of_a_warrior() {
    agree_melee_aas(1);
}

#[test]
fn cpp_and_rust_agree_on_the_activated_aas_of_a_paladin() {
    agree_melee_aas(3);
}

#[test]
fn cpp_and_rust_agree_on_the_activated_aas_of_a_ranger() {
    agree_melee_aas(4);
}

#[test]
fn cpp_and_rust_agree_on_the_activated_aas_of_a_shadow_knight() {
    agree_melee_aas(5);
}

#[test]
fn cpp_and_rust_agree_on_the_activated_aas_of_a_monk() {
    agree_melee_aas(7);
}

#[test]
fn cpp_and_rust_agree_on_the_activated_aas_of_a_bard() {
    agree_melee_aas(8);
}

#[test]
fn cpp_and_rust_agree_on_the_activated_aas_of_a_rogue() {
    agree_melee_aas(9);
}

#[test]
fn cpp_and_rust_agree_on_the_activated_aas_of_a_beastlord() {
    agree_melee_aas(15);
}

#[test]
fn cpp_and_rust_agree_on_the_activated_aas_of_a_berserker() {
    agree_melee_aas(16);
}

/// The melee scenarios of `diff_melee` (see its header): one test each, in the order a player meets them.
fn agree_melee(kind: &'static str) {
    agree_class(kind, diff_melee::class_of(kind));
}

#[test]
fn cpp_and_rust_agree_on_melee_hit_counter() {
    agree_melee("m_hit_counter");
}

#[test]
fn cpp_and_rust_agree_on_melee_1h_slash() {
    agree_melee("m_1h_slash");
}

#[test]
fn cpp_and_rust_agree_on_melee_2h_slash() {
    agree_melee("m_2h_slash");
}

#[test]
fn cpp_and_rust_agree_on_melee_1h_blunt() {
    agree_melee("m_1h_blunt");
}

#[test]
fn cpp_and_rust_agree_on_melee_2h_blunt() {
    agree_melee("m_2h_blunt");
}

#[test]
fn cpp_and_rust_agree_on_melee_1h_pierce() {
    agree_melee("m_1h_pierce");
}

#[test]
fn cpp_and_rust_agree_on_melee_2h_pierce() {
    agree_melee("m_2h_pierce");
}

#[test]
fn cpp_and_rust_agree_on_melee_hand_to_hand() {
    agree_melee("m_hand_to_hand");
}

#[test]
fn cpp_and_rust_agree_on_melee_dual_wield() {
    agree_melee("m_dual_wield");
}

#[test]
fn cpp_and_rust_agree_on_melee_double_attack() {
    agree_melee("m_double_attack");
}

#[test]
fn cpp_and_rust_agree_on_melee_kick() {
    agree_melee("m_kick");
}

#[test]
fn cpp_and_rust_agree_on_melee_bash_shield() {
    agree_melee("m_bash_shield");
}

#[test]
fn cpp_and_rust_agree_on_melee_bash_2h() {
    agree_melee("m_bash_2h");
}

#[test]
fn cpp_and_rust_agree_on_melee_backstab_behind() {
    agree_melee("m_backstab_behind");
}

#[test]
fn cpp_and_rust_agree_on_melee_backstab_front() {
    agree_melee("m_backstab_front");
}

#[test]
fn cpp_and_rust_agree_on_melee_round_kick() {
    agree_melee("m_round_kick");
}

#[test]
fn cpp_and_rust_agree_on_melee_tiger_claw() {
    agree_melee("m_tiger_claw");
}

#[test]
fn cpp_and_rust_agree_on_melee_eagle_strike() {
    agree_melee("m_eagle_strike");
}

#[test]
fn cpp_and_rust_agree_on_melee_dragon_punch() {
    agree_melee("m_dragon_punch");
}

#[test]
fn cpp_and_rust_agree_on_melee_flying_kick() {
    agree_melee("m_flying_kick");
}

#[test]
fn cpp_and_rust_agree_on_melee_rounds() {
    agree_melee("m_rounds");
}

#[test]
fn cpp_and_rust_agree_on_melee_frenzy() {
    agree_melee("m_frenzy");
}

#[test]
fn cpp_and_rust_agree_on_melee_taunt() {
    agree_melee("m_taunt");
}

#[test]
fn cpp_and_rust_agree_on_melee_in_a_zone_that_does_no_combat() {
    agree_melee("m_no_combat");
}

#[test]
fn cpp_and_rust_agree_on_melee_disarm() {
    agree_melee("m_disarm");
}

#[test]
fn cpp_and_rust_agree_on_melee_intimidation() {
    agree_melee("m_intimidation");
}

#[test]
fn cpp_and_rust_agree_on_melee_archery() {
    agree_melee("m_archery");
}

#[test]
fn cpp_and_rust_agree_on_melee_throwing() {
    agree_melee("m_throwing");
}

/// The spell scenarios of `diff_cast`.
fn agree_cast(kind: &'static str) {
    agree_class(kind, diff_cast::class_of(kind));
}

#[test]
fn cpp_and_rust_agree_on_a_nuke_and_a_damage_over_time_landing_and_resisted() {
    agree_cast("c_nuke_dot");
}

#[test]
fn cpp_and_rust_agree_on_a_buff_landing_and_fading() {
    agree_cast("c_buff_fade");
}

#[test]
fn cpp_and_rust_agree_on_a_buff_carried_through_a_zone_line() {
    agree_cast("c_buff_zoning");
}

#[test]
fn cpp_and_rust_agree_on_a_pet_summoned_and_sent_to_attack() {
    agree_cast("c_pet");
}

fn agree(kind: &'static str) {
    agree_class(kind, 0);
}

/// The seed both stacks draw their random numbers from (`crates/eq-bot/diff/eqbot-rng-seed.patch` for the C++ side,
/// `rust_zone::random` for the Rust one). `EQBOT_RNG_SEED=<n>` runs another sequence; `EQBOT_RNG_TRACE=<file>` logs
/// the Rust zone's draws there and the C++ zone's go to `<file>.cpp` (`EQBOT_RNG_CALLERS=1` adds who drew).
const RNG_SEED: u32 = 20261215;

/// The seed of the run in progress (the C++ processes get it in their environment).
static SEED: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(RNG_SEED);

/// Set while `agree_class` runs a scenario: the seeded runs. Anything else (the statistics scenarios) draws at random.
static SEEDED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// A scenario is tried with up to this many seeds (`EQBOT_RNG_ONCE=1` or `EQBOT_AA_ONCE=1`: with the first only; the
/// activated-AA scenarios, which take minutes, get two). The two stacks quantize
/// time into 32 ms frames with their own phase, so two events less than a frame apart (a swing and an NPC's
/// autocast timer, say) can come in one order on one stack and in the other on the other, which moves every draw
/// after it by one; another seed moves the events apart. A real difference shows with every seed.
const TRIES: u32 = 3;

fn agree_class(kind: &'static str, class: u32) {
    let base = std::env::var("EQBOT_RNG_SEED")
        .ok()
        .and_then(|v| v.trim().parse::<u32>().ok())
        .unwrap_or(RNG_SEED);
    let tries = if std::env::var_os("EQBOT_RNG_ONCE").is_some()
        || std::env::var_os("EQBOT_AA_ONCE").is_some()
    {
        1
    } else if matches!(kind, "aacast" | "aamelee") {
        // a run takes minutes
        2
    } else {
        TRIES
    };
    let mut failed = vec![];
    for t in 0..tries {
        let seed = base.wrapping_add(t);
        SEED.store(seed, std::sync::atomic::Ordering::SeqCst);
        SEEDED.store(true, std::sync::atomic::Ordering::SeqCst);
        rust_zone::random::set_seed(Some(seed));
        let res = std::panic::catch_unwind(|| agree_class_seeded(kind, class));
        SEEDED.store(false, std::sync::atomic::Ordering::SeqCst);
        rust_zone::random::set_seed(None);
        match res {
            Ok(()) => {
                if !failed.is_empty() {
                    eprintln!(
                        "diff_cpp {kind}: agreed with seed {seed}; the seeds before it differed: {failed:?}"
                    );
                }
                return;
            }
            Err(e) => {
                let why = e
                    .downcast_ref::<String>()
                    .cloned()
                    .or_else(|| e.downcast_ref::<&str>().map(|s| s.to_string()))
                    .unwrap_or_default();
                eprintln!("diff_cpp {kind}: seed {seed} differed: {why}");
                failed.push((seed, why));
                if t + 1 == tries {
                    std::panic::resume_unwind(e);
                }
            }
        }
    }
}

fn agree_class_seeded(kind: &'static str, class: u32) {
    rust_world::run_big_stack(async move {
        let (Ok(dir), Ok(bin), Ok(_)) = (
            std::env::var("EQEMU_SERVER_DIR"),
            std::env::var("EQBOT_CPP_BIN"),
            std::env::var("EQBOT_CPP_SRC"),
        ) else {
            eprintln!(
                "EQEMU_SERVER_DIR, EQBOT_CPP_BIN and EQBOT_CPP_SRC not all set, skipping the C++ diff"
            );
            return;
        };
        let c = creds(&dir);
        let scratch = format!("test_eqbot_diff_{}_{kind}{class}", std::process::id());
        let admin = pool(&c, &c.db);
        if admin.get_conn().await.is_err() {
            eq_db_repos::conn::database_unreachable("the C++ diff");
        }
        let res = tokio::spawn(run(
            kind,
            class,
            bin,
            c.db.clone(),
            scratch.clone(),
            creds(&std::env::var("EQEMU_SERVER_DIR").unwrap()),
        ))
        .await;
        // EQBOT_KEEP_DB=1: the scratch database is left for a look (drop it by hand)
        if std::env::var_os("EQBOT_KEEP_DB").is_none()
            && let Ok(mut conn) = admin.get_conn().await
        {
            let _ = conn
                .query_drop(format!("DROP DATABASE IF EXISTS {scratch}"))
                .await;
        }
        admin.disconnect().await.ok();
        if let Err(e) = res {
            std::panic::resume_unwind(e.into_panic());
        }
    });
}

/// A scenario that ends in a second zone, the destination of a zone line the run inserts
fn two_zones(kind: &str) -> bool {
    kind == "zoning"
        || diff_fuzz::owns(kind)
        || diff_cast::zones_twice(kind)
        || diff_zoning::owns(kind)
        || diff_pets::zones_twice(kind)
}

/// Everything a Rust stack (login binary, world, zone threads) needs to stay alive while a bot plays.
struct RustStack {
    cfg: Config,
    prefix: String,
    world_task: tokio::task::JoinHandle<World>,
    ztmp: PathBuf,
    _login: Guard,
    _ucs: Option<Guard>,
    /// Dropped with the scenario, which ends the zones: one that runs on in the test process fails the queries of
    /// its spawn timers on the closed pool and takes CPU from the scenarios after it.
    _stop: tokio::sync::watch::Sender<()>,
    _zone_threads: Vec<std::thread::JoinHandle<()>>,
}

/// Copy the scenario's tables to `zz_rustzone_*` copies in the scratch database and start the Rust login, world
/// and zone(s) on them.
#[allow(clippy::too_many_arguments)]
async fn start_rust(
    kind: &str,
    want_class: u32,
    spec: &CharSpec,
    short: &str,
    c: &Creds,
    scratch: &str,
    sp: &mysql_async::Pool,
    conn: &mut mysql_async::Conn,
) -> RustStack {
    // ---- Rust stack (tables with the zz_rustzone_ prefix inside the same scratch database)
    // (a table name is 64 characters at most: "aamelee" and char_create_point_allocations leave 21 for the rest; the
    // combat statistics' kind is "combat" for the same reason)
    let tag = if kind == "aamelee" {
        format!("am{want_class}")
    } else if matches!(kind, "spfx" | "spst") {
        // the longest copied table name leaves 5 characters for a 5 digit process id and the tag
        format!("{}{want_class}", if kind == "spfx" { "sx" } else { "ss" })
    } else if diff_melee::is(kind) {
        diff_melee::tag(kind)
    } else if diff_cast::is(kind) {
        diff_cast::tag(kind)
    } else {
        format!("{kind}{want_class}")
    };
    let prefix = format!("zz_rustzone_eqbot{}{tag}_", std::process::id());
    let mut tables: Vec<String> = vec![];
    for t in [
        "zone",
        "zone_points",
        "start_zones",
        "starting_items",
        "char_create_combinations",
        "char_create_point_allocations",
        "skill_caps",
        "content_flags",
        "name_filter",
        "rule_sets",
        "rule_values",
        "variables",
        "items",
        "spells_new",
        "spawn2",
        "spawngroup",
        "spawnentry",
        "npc_types",
        "npc_types_tint",
        "grid",
        "grid_entries",
        "spawn2_disabled",
        "spawn_conditions",
        "spawn_condition_values",
        "spawn_events",
        "respawn_times",
        "base_data",
        "npc_faction",
        "faction_list",
        "faction_list_mod",
        "doors",
        "object",
        "ground_spawns",
        "banned_ips",
        "adventure_stats",
        "adventure_template",
        "adventure_template_entry",
        "dynamic_zones",
        "faction_association",
        "faction_base_data",
        // the phrases of the say links of a Say (`Saylink::Create`): empty at the start, both stacks fill it
        "saylink",
        "guild_permissions",
        "guild_ranks",
        "items_evolving_details",
        "npc_faction_entries",
        "server_scheduled_events",
        "shared_task_activity_state",
        "shared_task_dynamic_zones",
        "shared_task_members",
        "shared_tasks",
        "task_activities",
        "tasks",
        // diff_items: the combines read the recipes and the ones the character has made
        "tradeskill_recipe",
        "tradeskill_recipe_entries",
        "char_recipe_list",
        // door keys the character opened (Client::KeyRingAdd)
        "keyring",
        // the NPC stat scaling the zone loads at boot: without it the Rust NPCs have no ATK, Accuracy or Avoidance of
        // their level, which the C++ ones take from the table
        "npc_scale_global_base",
        // the zone's experience by level (`Zone:LevelBasedEXPMods` is on in the PEQ rule set)
        "level_exp_mods",
        // the AA tables the zone loads at boot (a table that is missing leaves the Rust zone without any AA)
        "aa_ability",
        "aa_ranks",
        "aa_rank_effects",
        "aa_rank_prereqs",
        // Client::SendAltCurrencies at every zone-in: without the table the Rust zone sends no OP_AltCurrency
        "alternate_currency",
    ] {
        tables.push(t.into());
    }
    for t in [
        "account",
        "character_tribute",
        "faction_values",
        "character_data",
        "character_bind",
        "character_skills",
        "character_languages",
        "character_material",
        "character_leadership_abilities",
        "character_currency",
        "character_spells",
        "character_memmed_spells",
        "character_alternate_abilities",
        "character_bandolier",
        "character_potionbelt",
        "zone_flags",
        "trader",
        "inventory",
        // saved in the inventory's transaction when a world container changes: without the table the whole
        // move is rolled back
        "object_contents",
        "sharedbank",
        "character_item_recast",
        "character_evolving_items",
        "inventory_snapshots",
        "data_buckets",
        "quest_globals",
        "guild_members",
        "guilds",
        "guild_tributes",
        // a guild is not deleted while its bank holds anything: without the table the check fails and so does
        // `#guild delete`
        "guild_bank",
        "tribute_levels",
        "character_pet_name",
        "account_ip",
        "account_alt_currency",
        "group_id",
        "group_leaders",
        "instance_list",
        "instance_list_player",
        "character_instance_safereturns",
        "player_event_log_settings",
        "login_accounts",
        "login_world_servers",
        "login_server_admins",
        "login_api_tokens",
        "raid_details",
        "raid_leaders",
        "raid_members",
        "character_corpses",
        "character_corpse_items",
        "character_expedition_lockouts",
        "character_task_timers",
        "launcher",
        "launcher_zones",
        "eqtime",
        "buyer",
        "buyer_buy_lines",
        "buyer_trade_items",
        "merchantlist_temp",
    ] {
        tables.push(t.into());
    }
    if matches!(kind, "aamelee" | "spfx" | "spst")
        || kind == "c_pet"
        || diff_gm::owns(kind)
        || diff_stats::owns(kind)
        || diff_fuzz::owns(kind)
    {
        // an AA can reach any table the zone reads (pets, mounts, auras, ...): the Rust copy has every table of the
        // scratch database, the character tables empty
        let all: Vec<String> = conn
            .query("SELECT table_name FROM information_schema.tables WHERE table_schema = DATABASE() AND table_type = 'BASE TABLE' AND table_name NOT LIKE 'zz%'")
            .await
            .unwrap();
        for t in all {
            if !tables.contains(&t) {
                tables.push(t);
            }
        }
    }
    if diff_economy::owns(kind) || diff_gm::owns(kind) {
        tables.extend(diff_economy::TABLES.iter().map(|t| t.to_string()));
    }
    if diff_trade::owns(kind) {
        tables.extend(diff_trade::TABLES.iter().map(|t| t.to_string()));
    }
    if diff_zoning::owns(kind) {
        tables.extend(diff_zoning::TABLES.iter().map(|t| t.to_string()));
    }
    if kind == "aacast"
        || kind == "m_hit_counter"
        || diff_death::owns(kind)
        || diff_zoning::owns(kind)
        || diff_quest::owns(kind)
        || diff_casting::owns(kind)
        || diff_pets::owns(kind)
        || diff_stats::owns(kind)
    {
        for t in [
            "character_buffs",
            "character_pet_info",
            "character_pet_buffs",
            "character_pet_inventory",
            "character_exp_modifiers",
            "character_alt_currency",
            "horses",
            // the pets of the class: PetsRepository, the beastlord warder, the equipment of a pet
            "pets",
            "pets_beastlord_data",
            "pets_equipmentset",
            "pets_equipmentset_entries",
            "spell_globals",
            "spell_buckets",
            "blocked_spells",
            "damageshieldtypes",
        ] {
            tables.push(t.into());
        }
    }
    {
        // what NPC casting reads (the spells of the NPC's list), kept whole: the scenario's rows are few. Every
        // scenario has it now: the idle NPCs of the zone cast-check with `zone->random` (NPC::AI_IdleCastCheck), and
        // the seeded draws only line up when both stacks do the same
        for t in [
            "npc_spells",
            "npc_spells_entries",
            "npc_spells_effects",
            "npc_spells_effects_entries",
        ] {
            tables.push(t.into());
        }
    }
    tables.extend(
        diff_social::extra_tables(kind)
            .iter()
            .map(|t| t.to_string()),
    );
    if kind == "world" {
        // diff_world: the skill tables, the timers and the zone state a zone saves when it shuts down
        for t in [
            "forage",
            "fishing",
            "timers",
            "zone_state_spawns",
            // the pets an NPC summons when it is idle (PetsRepository, the equipment of a pet)
            "pets",
            "pets_beastlord_data",
            "pets_equipmentset",
            "pets_equipmentset_entries",
        ] {
            tables.push(t.into());
        }
    }
    // the loot tables whole: the C++ zone rolls every NPC's loot when it spawns (`NPC::AddLootTable`), and the seeded
    // draws of the two stacks only line up when the Rust zone rolls the same ones
    for t in [
        "loottable",
        "loottable_entries",
        "lootdrop",
        "lootdrop_entries",
        // NPC::CheckGlobalLootTables rolls at every spawn too
        "global_loot",
    ] {
        tables.push(t.into());
    }
    if kind != "basic" {
        tables.push("merchantlist".into());
    }
    let content = [
        "spawn2",
        "spawngroup",
        "spawnentry",
        "npc_types",
        "npc_types_tint",
        "grid",
        "grid_entries",
        "spawn2_disabled",
        "spawn_conditions",
        "spawn_condition_values",
        "spawn_events",
        "respawn_times",
        "spells_new",
    ];
    let zid = spec.start_zone;
    // zoning: the destination zone's content too
    let (zones_sql, zids_sql) = match DEST_ZONE.get() {
        Some((id, dest)) if two_zones(kind) => {
            (format!("'{short}', '{dest}'"), format!("{zid}, {id}"))
        }
        _ => (format!("'{short}'"), zid.to_string()),
    };
    let groups = format!("SELECT spawngroupID FROM spawn2 WHERE zone IN ({zones_sql})");
    for t in &tables {
        // a table the port names that this PEQ dump does not have (account_alt_currency): nothing to copy
        let there: Option<String> = conn
            .query_first(format!("SHOW TABLES LIKE '{t}'"))
            .await
            .unwrap();
        if there.is_none() {
            continue;
        }
        let z = format!("{prefix}{t}");
        conn.query_drop(format!("DROP TABLE IF EXISTS {z}"))
            .await
            .unwrap();
        conn.query_drop(format!("CREATE TABLE {z} LIKE {t}"))
            .await
            .unwrap();
        let filter = match t.as_str() {
            "spawn2" | "spawn_conditions" | "spawn_condition_values" | "spawn_events" => {
                Some(format!("zone IN ({zones_sql})"))
            }
            "spawngroup" => Some(format!("id IN ({groups})")),
            "spawnentry" => Some(format!("spawngroupID IN ({groups})")),
            // the NPCs the AAs summon (a pet's type is not in a spawn group of the zone)
            "npc_types"
                if matches!(
                    kind,
                    "aacast" | "aamelee" | "spfx" | "spst" | "c_pet" | "world"
                ) || diff_gm::owns(kind)
                    || diff_pets::owns(kind) =>
            {
                Some("1=1".into())
            }
            "npc_types" => Some(format!(
                "id IN (SELECT npcID FROM spawnentry WHERE spawngroupID IN ({groups}))"
            )),
            "grid" | "grid_entries" if kind == "world" => Some(format!(
                "zoneid IN (SELECT zoneidnumber FROM zone WHERE short_name IN ({zones_sql}))"
            )),
            "grid" | "grid_entries" => Some(format!("zoneid IN ({zids_sql})")),
            "spells_new"
                if matches!(
                    kind,
                    "basic"
                        | "spells"
                        | "aacast"
                        | "aamelee"
                        | "spfx"
                        | "spst"
                        | "world"
                        | "m_hit_counter"
                ) || kind.starts_with("combat")
                    || diff_death::owns(kind)
                    || diff_zoning::owns(kind)
                    || diff_cast::is(kind)
                    || diff_quest::owns(kind)
                    || diff_pets::owns(kind)
                    || diff_casting::owns(kind)
                    || diff_gm::owns(kind)
                    || diff_stats::owns(kind)
                    || diff_fuzz::owns(kind) =>
            {
                Some("1=1".to_string())
            }
            "spells_new" => {
                Some("id = (SELECT m FROM (SELECT MAX(id) AS m FROM spells_new) t)".to_string())
            }
            "spawn2_disabled" | "respawn_times" => None,
            "loottable" | "lootdrop" | "loottable_entries" | "lootdrop_entries" | "global_loot" => {
                Some("1=1".to_string())
            }
            "npc_types_tint" => Some("1=1".into()),
            _ if !content.contains(&t.as_str())
                && !EMPTY_PREFIX.iter().any(|p| t.starts_with(p)) =>
            {
                Some("1=1".into())
            }
            _ => None,
        };
        if let Some(f) = filter {
            conn.query_drop(format!("INSERT INTO {z} SELECT * FROM {t} WHERE {f}"))
                .await
                .unwrap();
        }
    }
    // a world scenario's clock (`diff_world::clock::pre_clock`) means "as of this stack's start": the copy above takes
    // half a minute on a slow runner, and events a few minutes ahead were overdue when the zone booted. Only a clock
    // set just now: the dump's own row is old and both stacks read it as it is.
    if kind == "world" {
        conn.query_drop(format!(
            "UPDATE {prefix}eqtime SET realtime = UNIX_TIMESTAMP() WHERE realtime > UNIX_TIMESTAMP() - 600"
        ))
        .await
        .unwrap();
    }
    let ltcp = free_tcp();
    let sod = free_udp();
    let ztmp = std::env::temp_dir().join(format!(
        "eqbot-rustlogin-{}-{kind}{want_class}",
        std::process::id()
    ));
    std::fs::create_dir_all(&ztmp).unwrap();
    let login = serde_json::json!({
        "database": {"host": c.host, "port": c.port, "db": scratch, "user": c.user, "password": c.pass},
        "account": {"auto_create_accounts": true},
        "worldservers": {"unregistered_allowed": true},
        "web_api": {"enabled": false}, "security": {"mode": 14},
        "general": {"listen_port": ltcp, "bind_address": "127.0.0.1"},
        "client_configuration": {"titanium_port": free_udp(), "sod_port": sod, "larion_port": free_udp(),
                                 "display_expansions": true, "max_expansions_mask": 524287}});
    std::fs::write(ztmp.join("login.json"), login.to_string()).unwrap();
    let sodconf = include_str!("../../loginserver/tests/sod_opcodes.conf");
    for f in [
        "login_opcodes.conf",
        "login_opcodes_sod.conf",
        "login_opcodes_larion.conf",
    ] {
        std::fs::write(ztmp.join(f), sodconf).unwrap();
    }
    let log = std::fs::File::create(ztmp.join("rust-login.log")).unwrap();
    let _login = Guard(
        Command::new(rust_binary("rust-login"))
            .arg(&ztmp)
            .env("RUST_LOGIN_TABLE_PREFIX", &prefix)
            .stdout(Stdio::from(log))
            .spawn()
            .unwrap(),
    );
    assert!(wait_log(
        &ztmp.join("rust-login.log"),
        "[main] server started",
        20
    ));

    let zone_ports = free_udp();
    let ucs_port = free_tcp();
    let wdb = WorldDb::with_scratch_prefix(sp.clone(), &prefix);
    let json = format!(
        r#"{{"server":{{"world":{{"shortname":"tst","longname":"Bot Test World","key":"{KEY}",
        "address":"127.0.0.1","localaddress":"127.0.0.1","bind_address":"127.0.0.1",
        "loginserver1":{{"host":"127.0.0.1","port":"{ltcp}","account":"a","password":"p"}}}},
        "ucs":{{"host":"127.0.0.1","port":"{ucs_port}"}},
        "zones":{{"ports":{{"low":"{zone_ports}","high":"{}"}}}}}}}}"#,
        zone_ports + 8
    );
    let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
    let mut w = World::new(
        WorldConfig::parse(&json).unwrap(),
        Rules::default(),
        wdb,
        tx.clone(),
    );
    // the binary's startup (variables, zones, rule set from the database, char create, ...)
    rust_world::boot(&mut w).await.expect("world boot");
    let udp = Arc::new(UdpSocket::bind("127.0.0.1:0").await.unwrap());
    let world_udp = udp.local_addr().unwrap();
    w.attach_client_socket(udp);
    let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let world_tcp = l.local_addr().unwrap().port();
    tokio::spawn(world::servertalk_server(
        l,
        KEY.as_bytes().to_vec(),
        tx.clone(),
    ));
    tokio::spawn(world::ls_client(0, "127.0.0.1".into(), ltcp, tx.clone()));
    let world_task = tokio::spawn(world::run(w, rx));
    assert!(wait_log_async(&ztmp.join("rust-login.log"), "world registered", 20).await);
    // mail goes through the chat server (diff_fuzz)
    let _ucs = if diff_fuzz::owns(kind) {
        let dir = ztmp.join("ucs");
        std::fs::create_dir_all(&dir).unwrap();
        let cfg = serde_json::json!({"server": {
            "database": {"host": c.host, "port": c.port.to_string(), "username": c.user,
                         "password": c.pass, "db": scratch},
            "world": {"shortname": "tst", "key": KEY,
                      "tcp": {"ip": "127.0.0.1", "port": world_tcp.to_string()}},
            "ucs": {"port": ucs_port.to_string()}}});
        std::fs::write(dir.join("eqemu_config.json"), cfg.to_string()).unwrap();
        let log = std::fs::File::create(ztmp.join("ucs.log")).unwrap();
        let ucs = Guard(
            Command::new(rust_binary("rust-ucs"))
                .arg("--config")
                .arg(dir.join("eqemu_config.json"))
                .arg("--opcodes")
                .arg(
                    Path::new(&std::env::var("EQBOT_CPP_SRC").unwrap())
                        .join("utils/patches/mail_opcodes.conf"),
                )
                .env("RUST_UCS_TABLE_PREFIX", &prefix)
                .stdout(Stdio::from(log))
                .spawn()
                .unwrap(),
        );
        assert!(
            wait_log_async(&ztmp.join("ucs.log"), "Connected to 127.0.0.1", 30).await,
            "rust-ucs did not reach world (see {}/ucs.log)",
            ztmp.display()
        );
        Some(ucs)
    } else {
        None
    };
    write_quests(kind, &ztmp, short);
    if diff_fuzz::owns(kind) {
        diff_fuzz::copy_maps(&ztmp.join("maps"), short);
    }
    if kind == "spfx" {
        diff_spells::write_floor(&ztmp.join("maps"), short);
    }
    // zoning needs a second zone process for the destination, on both stacks
    let mut _zone_threads = vec![];
    let (stop, stopped) = tokio::sync::watch::channel(());
    for n in 0..if two_zones(kind) { 2 } else { 1 } {
        let zcfg = rust_zone::config::Config {
            dir: ztmp.clone(),
            quest_dir: "quests/".into(),
            // the server's `lua_modules` folder, where the C++ zone also finds the PEQ quests' modules
            lua_module_dir: "lua_modules/".into(),
            map_dir: "maps/".into(),
            shared_key: KEY.into(),
            world_ip: "127.0.0.1".into(),
            world_tcp_port: world_tcp,
            qs_host: "127.0.0.1".into(),
            qs_port: 0,
            bind_address: "127.0.0.1".into(),
            ..Default::default()
        };
        let (ztx, zrx) = tokio::sync::mpsc::unbounded_channel();
        let mut s = rust_zone::Server::new(
            zcfg,
            // `with_opts`: the quest engine's thread runs its own runtime and asks for a connection pool of its own
            // (`Db::detached`); without the options it shares this one, and a `Say` with a [link] in it (a saylink row
            // is looked up) blocks that thread for good
            rust_zone::db::Db::with_prefix(sp.clone(), &prefix).with_opts(mysql_async::Opts::from(
                eq_db_repos::conn::opts(&c.host, c.port, &c.user, &c.pass, scratch),
            )),
            ztx,
        );
        s.launcher_name = "NONE".into();
        s.launched_name = if n == 0 {
            "dynamic_eqbot".into()
        } else {
            format!("dynamic_eqbot{}", n + 1)
        };
        s.rules.set("Logging:PlayerEventsQSProcess", "false");
        s.rules.set("Zone:KillProcessOnDynamicShutdown", "false");
        assert!(s.startup().await, "zone startup");
        // the zone's timers use a per-thread clock (the server runs on one thread): give it its own
        // current-thread runtime instead of the shared multi-thread one
        let mut stopped = stopped.clone();
        _zone_threads.push(
            std::thread::Builder::new()
                .stack_size(64 << 20)
                .spawn(move || {
                    tokio::runtime::Builder::new_current_thread()
                        .enable_all()
                        .build()
                        .unwrap()
                        .block_on(async {
                            tokio::select! {
                                _ = rust_zone::serve(s, zrx, ".".into(), 0) => {}
                                _ = stopped.changed() => {}
                            }
                        })
                })
                .unwrap(),
        );
    }
    tokio::time::sleep(Duration::from_millis(500)).await;
    let mut cfg = Config::new(world_udp);
    cfg.login_addr = Some(SocketAddr::from(([127, 0, 0, 1], sod)));
    RustStack {
        cfg,
        prefix,
        world_task,
        ztmp,
        _login,
        _ucs,
        _stop: stop,
        _zone_threads,
    }
}

async fn run(
    kind: &'static str,
    want_class: u32,
    bin: String,
    src: String,
    scratch: String,
    c: Creds,
) {
    // pick_spec: the activated-AA scenario wants a start row with coordinates
    AA_CLASS.store(
        if matches!(kind, "aacast" | "aamelee" | "spfx" | "spst")
            || diff_casting::owns(kind)
            || diff_pets::owns(kind)
        {
            want_class
        } else {
            0
        },
        std::sync::atomic::Ordering::SeqCst,
    );
    let admin = pool(&c, &src);
    seed_database(&admin, &src, &scratch, kind != "basic").await;
    let sp = pool(&c, &scratch);
    let mut conn = sp.get_conn().await.unwrap();
    // spells: the first caster class that has both a self buff and a detrimental spell at level 1
    let mut class = want_class;
    if kind == "aamelee" {
        diff_aamelee::load_rows(&mut conn, class).await;
    }
    if matches!(kind, "spfx" | "spst") {
        diff_spells::load_rows(&mut conn, kind).await;
    }
    if kind == "spells" {
        'classes: for c in [13u32, 12, 11, 6, 2, 5, 3, 4] {
            let mut ids = vec![];
            for (target, good, dur) in [(6, 1, ">"), (5, 0, ">=")] {
                let id: Option<u32> = conn
                    .query_first(format!(
                        "SELECT id FROM spells_new WHERE classes{c} = 1 AND targettype = {target} AND goodEffect = {good} \
                         AND buffduration {dur} 0 AND mana > 0 AND cast_time > 0 AND cast_time <= 4000 \
                         AND resisttype IN (0, 1, 2, 3, 4, 5) AND recovery_time <= 3000 ORDER BY id LIMIT 1"
                    ))
                    .await
                    .unwrap();
                match id {
                    Some(id) => ids.push(id),
                    None => continue 'classes,
                }
            }
            class = c;
            let info: Vec<(u32, String, i32, i32, i32, i32)> = conn
                .query(format!(
                    "SELECT id, name, buffdurationformula, buffduration, mana, cast_time FROM spells_new WHERE id IN ({}, {})",
                    ids[0], ids[1]
                ))
                .await
                .unwrap();
            eprintln!("diff_cpp spells: class {c}, spells {info:?}");
            SPELLS.set(ids).ok();
            break;
        }
        assert!(
            class != 0,
            "no caster class with both a self buff and a detrimental spell"
        );
    }
    if kind == "aacast" {
        aa_prepare(&mut conn, class).await;
    }
    let (spec, short) = pick_spec(&mut conn, class).await;
    eprintln!(
        "start zone {short}, race {} class {}",
        spec.race, spec.class
    );
    // EQBOT_DIFF_POS="x,y,z": the new character starts there (a point without floor, say)
    if let Ok(p) = std::env::var("EQBOT_DIFF_POS") {
        let v: Vec<f32> = p.split(',').map(|n| n.trim().parse().unwrap()).collect();
        conn.query_drop(format!(
            "UPDATE start_zones SET x = {}, y = {}, z = {} WHERE zone_id = {}",
            v[0], v[1], v[2], spec.start_zone
        ))
        .await
        .unwrap();
    }
    // the zone's ground spawns lie 10 units from the start point: the stock ones can be far off, in water
    // with aggressive NPCs (the qcat Rod: sharks killed the bot on its way, so it never camped)
    conn.query_drop(format!(
        "UPDATE ground_spawns g JOIN start_zones s ON s.zone_id = g.zoneid \
         SET g.min_x = s.x + 10, g.max_x = s.x + 10, g.min_y = s.y, g.max_y = s.y, g.max_z = s.z \
         WHERE g.zoneid = {} AND s.player_race = {} AND s.player_class = {} AND s.player_deity = {}",
        spec.start_zone, spec.race, spec.class, spec.deity
    ))
    .await
    .unwrap();

    if kind == "aacast" {
        // the AAs of every expansion: the stock rules stop at Expansion:CurrentExpansion
        conn.query_drop("REPLACE INTO rule_values (ruleset_id, rule_name, rule_value) VALUES (1, 'Expansion:UseCurrentExpansionAAOnly', 'false')")
            .await
            .unwrap();
    }
    if kind == "death" {
        conn.query_drop("REPLACE INTO rule_values (ruleset_id, rule_name, rule_value) VALUES (1, 'Character:RespawnFromHover', 'true')")
            .await
            .unwrap();
    }
    if kind == "m_rounds" {
        // an engaged NPC re-arms its autocast timer with `RandomTimer(min, max)` every 0.5 to 1 s (a draw whether it has
        // spells or not) and two events a frame apart can come in the other order on the other stack, which moves every
        // draw after them: over 40 swings that is certain to happen. With min == max `RandomTimer` makes no draw at all
        // (mob.cpp:4979), which leaves the swings alone in the stream
        for rule in ["AI_EngagedNoSpell", "AI_PursueNoSpell", "AI_IdleNoSpell"] {
            for end in ["MinRecast", "MaxRecast"] {
                conn.query_drop(format!(
                    "REPLACE INTO rule_values (ruleset_id, rule_name, rule_value) VALUES (1, 'Spells:{rule}{end}', '1000')"
                ))
                .await
                .unwrap();
            }
        }
    }
    if kind == "aamelee" {
        // no hit point regen. The 6 s tic has a phase of its own on each stack, and after a buff that raises the maximum
        // (Infusion of the Faithful lands 3 s into its 6 s window) the tic that starts filling it falls inside the window
        // on one stack and after it on the other: one OP_HPUpdate more on either side. Regen is compared by diff_stats
        conn.query_drop("REPLACE INTO rule_values (ruleset_id, rule_name, rule_value) VALUES (1, 'Character:HPRegenMultiplier', '0')")
            .await
            .unwrap();
    }
    if matches!(kind, "spfx" | "spst") {
        // the bot is a wizard: its innate spell crit (`Spells:WizCritLevel` and up, effects.cpp:60-86) is a roll on each
        // stack and multiplies the damage of a nuke (and adds crit lines) on the stack that rolled it. A level above any
        // bot's turns it off, so the damage numbers are compared
        conn.query_drop("REPLACE INTO rule_values (ruleset_id, rule_name, rule_value) VALUES (1, 'Spells:WizCritLevel', '255')")
            .await
            .unwrap();
    }
    if kind == "skillup" {
        // Sense Heading trains on every use with these rules; the skill-up roll itself (`Client::CheckIncreaseSkill`,
        // `zone->random`) is seeded on both stacks: ten times the stock chance so that a run of 30 uses has several
        // skill-ups and several misses to compare
        for (rule, value) in [
            ("Skills:TrainSenseHeading", "true"),
            ("Character:SkillUpModifier", "1000"),
        ] {
            conn.query_drop(format!(
                "REPLACE INTO rule_values (ruleset_id, rule_name, rule_value) VALUES (1, '{rule}', '{value}')"
            ))
            .await
            .unwrap();
        }
    }
    if two_zones(kind) {
        let dest: (u32, String) = conn
            .query_first(
                "SELECT zoneidnumber, short_name FROM zone WHERE short_name = 'qeynos' AND version = 0",
            )
            .await
            .unwrap()
            .expect("the zone qeynos");
        assert_ne!(dest.0, spec.start_zone, "the destination is the start zone");
        // a zone line on the start point to the destination
        conn.query_drop(format!(
            "INSERT INTO zone_points (zone, number, y, x, z, heading, target_zone_id, target_x, target_y, target_z, target_heading, client_version_mask) \
             SELECT '{short}', 90, y, x, z, 0, {}, 10, 10, 3, 0, 4294967295 FROM start_zones \
             WHERE zone_id = {} AND player_race = {} AND player_class = {} AND player_deity = {} LIMIT 1",
            dest.0, spec.start_zone, spec.race, spec.class, spec.deity
        ))
        .await
        .unwrap();
        DEST_ZONE.set(dest).ok();
    }
    if diff_death::owns(kind) {
        diff_death::prepare(&mut conn, &short, &spec, kind)
            .await
            .unwrap();
    }
    if diff_economy::owns(kind) {
        diff_economy::prepare(&mut conn, &short, &spec, kind)
            .await
            .unwrap();
    }
    if diff_trade::owns(kind) {
        diff_trade::prepare(&mut conn, &short, &spec, kind)
            .await
            .unwrap();
    }
    if diff_zoning::owns(kind) {
        diff_zoning::prepare(&mut conn, &short, &spec, kind)
            .await
            .unwrap();
    }
    if diff_casting::owns(kind) {
        diff_casting::prepare(&mut conn, &short, &spec, kind)
            .await
            .unwrap();
    }
    if diff_pets::owns(kind) {
        diff_pets::prepare(&mut conn, &short, &spec, kind)
            .await
            .unwrap();
    }
    if diff_quest::owns(kind) {
        diff_quest::prepare(&mut conn, &short, &spec, kind)
            .await
            .unwrap();
    }
    if diff_fuzz::owns(kind) {
        diff_fuzz::prepare(&mut conn, &short, &spec).await.unwrap();
    }
    if kind != "basic" && !(diff_fuzz::owns(kind) && diff_fuzz::live()) {
        // NPC spell casting is random and the Rust copy has no npc_spells: no NPC casts in these scenarios
        conn.query_drop("UPDATE npc_types SET npc_spells_id = 0")
            .await
            .unwrap();
    }
    if diff_melee::is(kind) {
        diff_melee::prepare(&mut conn, kind, &short, &spec).await;
    }
    if diff_cast::is(kind) {
        diff_cast::prepare(&mut conn, kind, &short, &spec).await;
    }
    if kind.starts_with("aa") || (two_zones(kind) && !diff_fuzz::owns(kind)) {
        // no faction fights between NPCs: the C++ zone here has no map, and a fleeing NPC dereferences it
        // (Mob::CalculateNewFearpoint -> Map::FindCeiling on null), which takes the oracle down. A two-zone scenario
        // stays long enough in its second zone (qeynos) for a fight there to get that far
        conn.query_drop("UPDATE npc_types SET npc_faction_id = 0")
            .await
            .unwrap();
    }
    if matches!(
        kind,
        "quest" | "spells" | "kill" | "death" | "aacast" | "aamelee" | "spfx" | "spst"
    ) {
        let name = match kind {
            "quest" => "Questgiver",
            "death" => "Killer",
            _ => "Dummy",
        };
        make_npc(&mut conn, &short, &spec, name, kind == "kill").await;
        if kind == "aamelee" {
            // an AA scenario runs in a zone with nothing else in it: a taunt or a leap must not bring the neighbours
            conn.query_drop(format!(
                "DELETE FROM spawn2 WHERE zone = '{short}' AND id <> 99990001"
            ))
            .await
            .unwrap();
            // a taunt is a 50 % roll even when it always succeeds (Mob::Taunt): the Dummy is immune, so it never joins a fight.
            // It has 1000 hit points and the damage AAs of one class run on it one after the other: the AA at which it dies
            // (Death, DeleteSpawn, MobRename, XTargetResponse, RestState, and every later AA on a respawned Dummy) was a
            // different one on each stack (class 5: Rust at 486, C++ at 1450); like the spell kinds it has hit points no AA run empties.
            // Nor does it swing (39): once an AA's hate has it fight back, when a swing lands is the stack's own, and with it
            // the character's riposte, hit points and hit counters fall in one stack's AA window and not the other's
            conn.query_drop("UPDATE npc_types SET special_abilities = '28,1^39,1', hp = 100000000 WHERE id = 99990001")
                .await
                .unwrap();
        }
        if matches!(kind, "spfx" | "spst") {
            for q in diff_spells::dummy_sql(&short) {
                conn.query_drop(q).await.unwrap();
            }
        }
        if kind == "aacast" {
            // a dummy that does not fight back (its swings would interrupt a long cast at random) and lasts
            conn.query_drop("UPDATE npc_types SET special_abilities = '39,1', hp = 100000000 WHERE id = 99990001")
                .await
                .unwrap();
        }
    }

    if diff_items::is_kind(kind) {
        diff_items::prepare(kind, &mut conn, &short, &spec).await;
    }

    if kind == "pzone" {
        // C++ has no pet log category: what reaches the zone from the client (OP_PetCommands among it) is logged by
        // `Packet_Client_Server`. The PEQ dump has no `logsys_categories` (the log system creates it and adds every
        // category at its first start), so the table is made here with the one row that is on (console and file, level 3),
        // and the log system adds the rest. Both stacks read the table; the logs are kept with the report (`keep_cpp_logs`)
        let id = eq_log::Category::PacketClientServer as u16;
        let name = eq_log::CATEGORY_NAMES[usize::from(id)];
        for q in [
            "CREATE TABLE IF NOT EXISTS `logsys_categories` (`log_category_id` int(11) NOT NULL, `log_category_description` \
             varchar(150) DEFAULT NULL, `log_to_console` smallint(11) DEFAULT 0, `log_to_file` smallint(11) DEFAULT 0, \
             `log_to_gmsay` smallint(11) DEFAULT 0, `log_to_discord` smallint(11) DEFAULT 0, `discord_webhook_id` \
             int(11) DEFAULT 0, PRIMARY KEY (`log_category_id`)) ENGINE=InnoDB DEFAULT CHARSET=latin1"
                .to_string(),
            format!(
                "REPLACE INTO `logsys_categories` (log_category_id, log_category_description, log_to_console, log_to_file) \
                 VALUES ({id}, '{name}', 3, 3)"
            ),
        ] {
            conn.query_drop(q).await.unwrap();
        }
        eprintln!("diff_cpp {kind}: log category {id} {name:?} turned on");
    }

    // ---- C++ stack
    let tmp = std::env::temp_dir().join(format!(
        "eqbot-cpp-{}-{kind}{want_class}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&tmp);
    std::fs::create_dir_all(&tmp).unwrap();
    let src = std::env::var("EQBOT_CPP_SRC").expect("checked by the caller");
    let patches = Path::new(&src).join("utils/patches");
    write_quests(kind, &tmp, &short);
    if diff_fuzz::owns(kind) {
        diff_fuzz::copy_maps(&tmp.join("maps"), &short);
    }
    if kind == "spfx" {
        diff_spells::write_floor(&tmp.join("maps"), &short);
    }
    // EQBOT_RUST_ONLY: the Rust stack alone, to develop a scenario without the C++ build (diff_quest)
    let rust_only = (diff_quest::owns(kind) || diff_zoning::owns(kind))
        && std::env::var("EQBOT_RUST_ONLY").is_ok();
    let cpp = (!rust_only).then(|| {
        start_cpp(
            Path::new(&bin),
            &tmp,
            &c,
            &scratch,
            &patches,
            if two_zones(kind) { 2 } else { 1 },
            diff_fuzz::owns(kind),
        )
    });
    let extra: &[&str] = if kind == "aacast" {
        &["character_alternate_abilities", "character_buffs"]
    } else if kind == "c_buff_zoning" {
        &["character_buffs"]
    } else {
        &[]
    };
    let (cpp_cap, cpp_err, cpp_steps) = match &cpp {
        Some(cpp) => run_bot(cpp.cfg.clone(), &spec, kind, (sp.clone(), String::new())).await,
        None => Default::default(),
    };
    eprintln!("C++: {} packets, error {cpp_err:?}", cpp_cap.len());
    dump_order("cpp", &cpp_cap);
    let cpp_rows = dump(&sp, &scratch, "", extra).await;
    if std::env::var("EQBOT_DEBUG_SKILLS").is_ok() {
        eprintln!(
            "cpp skills {:?}",
            cpp_rows["character_skills"]
                .iter()
                .map(|r| format!("{}={}", r["skill_id"], r["value"]))
                .collect::<Vec<_>>()
        );
    }
    drop(cpp);
    if diff_fuzz::owns(kind) {
        diff_fuzz::assert_cpp_map_loaded(&tmp, &short);
    }
    // EQBOT_RNG_TRACE=<file>: the Rust zone's draws go there; the C++ zone's `RNG` lines follow in <file>.cpp
    if let Ok(t) = std::env::var("EQBOT_RNG_TRACE") {
        let _ = std::fs::copy(tmp.join("zone.log"), format!("{t}.cpp"));
        let _ = std::fs::copy(tmp.join("zone2.log"), format!("{t}.cpp2"));
    }
    let cpp_segs = std::mem::take(
        &mut *AA_SEGS
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner),
    );

    let rust = start_rust(
        kind, want_class, &spec, &short, &c, &scratch, &sp, &mut conn,
    )
    .await;
    let (rust_cap, rust_err, rust_steps) = run_bot(
        rust.cfg.clone(),
        &spec,
        kind,
        (sp.clone(), rust.prefix.clone()),
    )
    .await;
    eprintln!("Rust: {} packets, error {rust_err:?}", rust_cap.len());
    dump_order("rust", &rust_cap);
    let rust_rows = dump(&sp, &scratch, &rust.prefix, extra).await;
    if std::env::var("EQBOT_DEBUG_SKILLS").is_ok() {
        eprintln!(
            "rust skills {:?}",
            rust_rows["character_skills"]
                .iter()
                .map(|r| format!("{}={}", r["skill_id"], r["value"]))
                .collect::<Vec<_>>()
        );
    }
    rust.world_task.abort();
    let _ = std::fs::remove_dir_all(&rust.ztmp);
    if kind == "aacast" {
        let rust_segs = std::mem::take(
            &mut *AA_SEGS
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner),
        );
        let rows = diff::compare_rows(&cpp_rows, &rust_rows, VOLATILE_COLS);
        aa_finish(
            &cpp_segs,
            &rust_segs,
            &rows,
            (&cpp_err, &rust_err),
            (&cpp_steps, &rust_steps),
        );
        let _ = std::fs::remove_dir_all(&tmp);
        return;
    }

    // ---- compare
    let full_a = diff::trace(&cpp_cap);
    let full_b = diff::trace(&rust_cap);
    let (mut ta, mut tb) = (full_a.clone(), full_b.clone());
    split_doors(&mut ta);
    split_doors(&mut tb);
    ta.retain(|e| !timing_only(e));
    tb.retain(|e| !timing_only(e));
    if kind == "spells" {
        // OP_ManaChange with `keepcasting` 1 is Client::CheckManaEndUpdate's report. The 2 s mana timer makes it, and
        // whether that falls inside a cast or after it is the timer's phase; SetMana, SetEndurance and the regen tick
        // make it too, so this also hides their reports (the ones that end a cast, `keepcasting` 0, are compared, as
        // diff_casting does).
        let timer_report = |e: &diff::Entry| e.op == "OP_ManaChange" && e.body.get(12) == Some(&1);
        ta.retain(|e| !timer_report(e));
        tb.retain(|e| !timer_report(e));
    }
    if std::env::var("EQBOT_DEBUG_PACKETS").is_ok() {
        for (side, t) in [("cpp", &ta), ("rust", &tb)] {
            for e in t.iter().filter(|e| {
                matches!(
                    e.op.as_str(),
                    "OP_EnduranceUpdate"
                        | "OP_ManaChange"
                        | "OP_ManaUpdate"
                        | "OP_HPUpdate"
                        | "OP_GroundSpawn"
                        | "OP_MoveDoor"
                )
            }) {
                let hex: String = e.body.iter().map(|b| format!("{b:02x}")).collect();
                eprintln!("PKT {side} {} {hex}", e.op);
            }
        }
    }
    let spawns = diff::compare_spawns(&ta, &tb);
    // fight packets depend on the damage rolls: counted, not compared byte for byte
    // the AA scenarios have no fight: their HP updates and messages are compared
    let combat_ops: &[&str] =
        if kind.starts_with("aa") || diff_melee::is(kind) || diff_cast::is(kind) {
            &[]
        } else {
            COMBAT_OPS
        };
    let mut counts: std::collections::BTreeMap<String, [usize; 2]> = Default::default();
    for (i, t) in [&ta, &tb].into_iter().enumerate() {
        for e in t.iter().filter(|e| combat_ops.contains(&e.op.as_str())) {
            counts.entry(e.op.clone()).or_default()[i] += 1;
        }
    }
    let combat_counts: serde_json::Value = counts
        .iter()
        .map(|(k, v)| (k.clone(), serde_json::json!({"cpp": v[0], "rust": v[1]})))
        .collect::<serde_json::Map<_, _>>()
        .into();
    ta.retain(|e| !combat_ops.contains(&e.op.as_str()));
    tb.retain(|e| !combat_ops.contains(&e.op.as_str()));
    ta.retain(|e| e.op != "OP_ZoneEntry" || e.sent);
    tb.retain(|e| e.op != "OP_ZoneEntry" || e.sent);
    // the first OP_ZoneEntry is our own spawn: compare it as a normal packet
    let all_masks = masks();
    let report = diff::compare(&ta, &tb, &all_masks, UNORDERED);
    // EQBOT_DIFF_DUMP=<dir>: the first occurrence of every packet with a difference, both sides, as .bin
    if let Ok(d) = std::env::var("EQBOT_DIFF_DUMP") {
        std::fs::create_dir_all(&d).unwrap();
        for (k, od) in &report.ops {
            if od.unexplained.is_empty() {
                continue;
            }
            let n = od.unexplained[0].0;
            let (link, op) = (
                k.split(' ').next().unwrap(),
                k.rsplit(' ')
                    .next()
                    .unwrap()
                    .replace(|c: char| !c.is_ascii_alphanumeric(), "_"),
            );
            for (side, t) in [("cpp", &ta), ("rust", &tb)] {
                let want = |e: &&diff::Entry| {
                    format!("{} {} {}", e.link, if e.sent { ">" } else { "<" }, e.op) == *k
                };
                if let Some(e) = t.iter().filter(want).nth(n) {
                    std::fs::write(format!("{d}/{link}_{op}_{n}_{side}.bin"), &e.body).unwrap();
                }
            }
        }
    }
    let rows = diff::compare_rows(&cpp_rows, &rust_rows, VOLATILE_COLS);
    let out = serde_json::json!({
        "scenario_errors": {"cpp": cpp_err, "rust": rust_err},
        "steps": {"cpp": cpp_steps, "rust": rust_steps},
        "combat_packets": combat_counts,
        "packets": report.to_json(),
        "spawns": {"same": spawns.same, "rng_pick": spawns.rng_pick, "only_cpp": spawns.only_cpp,
                   "only_rust": spawns.only_rust, "unexplained": spawns.unexplained},
        "db_unexplained": rows,
    });
    // the run's log is all CI shows: every op that differs, one line each
    for (k, d) in &report.ops {
        if d.count_a != d.count_b || !d.unexplained.is_empty() {
            eprintln!(
                "diff_cpp {kind}: {k}: C++ {} Rust {} identical {} explained {} unexplained {:?}",
                d.count_a,
                d.count_b,
                d.identical,
                d.explained,
                d.unexplained
                    .iter()
                    .take(2)
                    .map(|(n, off, la, lb, ha, hb)| format!(
                        "#{n} at {off:?} len {la}/{lb} C++ {ha} Rust {hb}"
                    ))
                    .collect::<Vec<_>>()
            );
        }
    }
    // the whole first differing packet of each op, both sides (CI has no other way to show it)
    for (k, od) in &report.ops {
        // a count that differs: every packet of the few there are
        if od.unexplained.is_empty() && od.count_a != od.count_b && od.count_a.max(od.count_b) <= 6
        {
            for (side, t) in [("C++", &ta), ("Rust", &tb)] {
                for e in t.iter().filter(|e| {
                    format!("{} {} {}", e.link, if e.sent { ">" } else { "<" }, e.op) == *k
                }) {
                    let hex: String = e
                        .body
                        .iter()
                        .take(120)
                        .map(|b| format!("{b:02x}"))
                        .collect();
                    eprintln!("diff_cpp {kind}: ALL {k} {side} {hex}");
                }
            }
        }
        let Some((n, ..)) = od.unexplained.first() else {
            continue;
        };
        for (side, t) in [("C++", &ta), ("Rust", &tb)] {
            let want = |e: &&diff::Entry| {
                format!("{} {} {}", e.link, if e.sent { ">" } else { "<" }, e.op) == *k
            };
            if let Some(e) = t.iter().filter(want).nth(*n) {
                let hex: String = e
                    .body
                    .iter()
                    .take(400)
                    .map(|b| format!("{b:02x}"))
                    .collect();
                eprintln!("diff_cpp {kind}: PKT {k} #{n} {side} {hex}");
                // a window around the first differing byte (a long body is cut above)
                if let Some((_, Some(off), ..)) = od.unexplained.first() {
                    let (from, to) = (off.saturating_sub(24), (off + 40).min(e.body.len()));
                    let win: String = e.body[from..to]
                        .iter()
                        .map(|b| format!("{b:02x}"))
                        .collect();
                    eprintln!("diff_cpp {kind}: WIN {k} #{n} {side} from {from}: {win}");
                }
            }
        }
    }
    let path = std::env::var("EQBOT_DIFF_OUT")
        .map(PathBuf::from)
        .unwrap_or_else(|_| std::env::temp_dir().join("eqbot-diff-report.json"))
        .with_file_name(format!("report-{kind}.json"));
    // the folder is made by the Differential scenarios step; a shard without that step (zoning-pets-gm) has none
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).unwrap();
    }
    std::fs::write(&path, serde_json::to_string_pretty(&out).unwrap()).unwrap();
    eprintln!(
        "diff report: {} (unexplained packets {}, db {})",
        path.display(),
        report.unexplained() + spawns.unexplained.len(),
        rows.len()
    );
    keep_cpp_logs(&tmp, &path, kind);
    if matches!(kind, "spfx" | "spst") {
        diff_spells::asserts(kind, &cpp_err, &rust_err);
        let _ = std::fs::remove_dir_all(&tmp);
        return;
    }
    if kind == "aamelee" {
        diff_aamelee::asserts(want_class, &cpp_err, &rust_err);
        let _ = std::fs::remove_dir_all(&tmp);
        return;
    }
    if diff_fuzz::owns(kind) {
        // the results are kept for the driver; what differs is its report's, not an assertion
        diff_fuzz::asserts(&cpp_err, &rust_err);
        // EQBOT_KEEP=1: the C++ servers' folder (their logs) is left for a look
        if std::env::var("EQBOT_KEEP").is_err() {
            let _ = std::fs::remove_dir_all(&tmp);
        }
        return;
    }
    if diff_zoning::owns(kind) {
        diff_zoning::asserts(kind, &cpp_err, &rust_err, &rows, (&cpp_steps, &rust_steps));
        if std::env::var("EQBOT_KEEP").is_err() {
            let _ = std::fs::remove_dir_all(&tmp);
        }
        return;
    }
    if diff_economy::owns(kind) {
        diff_economy::asserts(kind, &cpp_err, &rust_err, &rows, (&cpp_steps, &rust_steps));
        if std::env::var("EQBOT_KEEP").is_err() {
            let _ = std::fs::remove_dir_all(&tmp);
        }
        return;
    }
    if diff_trade::owns(kind) {
        diff_trade::asserts(kind, &cpp_err, &rust_err, &rows, (&cpp_steps, &rust_steps));
        if std::env::var("EQBOT_KEEP").is_err() {
            let _ = std::fs::remove_dir_all(&tmp);
        }
        return;
    }
    if diff_casting::owns(kind) {
        diff_casting::asserts(kind, &cpp_err, &rust_err, &rows, (&cpp_steps, &rust_steps));
        let _ = std::fs::remove_dir_all(&tmp);
        return;
    }
    if diff_pets::owns(kind) {
        diff_pets::asserts(kind, &cpp_err, &rust_err, &rows, (&cpp_steps, &rust_steps));
        if std::env::var("EQBOT_KEEP").is_err() {
            let _ = std::fs::remove_dir_all(&tmp);
        }
        return;
    }
    if diff_quest::owns(kind) {
        diff_quest::asserts(kind, &cpp_err, &rust_err, (&cpp_steps, &rust_steps));
        let _ = std::fs::remove_dir_all(&tmp);
        return;
    }
    if diff_death::owns(kind) {
        diff_death::asserts(kind, &cpp_err, &rust_err, &rows, (&cpp_steps, &rust_steps));
        // EQBOT_KEEP=1: the C++ servers' folder (their logs) is left for a look; a run that fails leaves it anyway
        if std::env::var("EQBOT_KEEP").is_ok() {
            eprintln!("C++ logs kept in {}", tmp.display());
        } else {
            let _ = std::fs::remove_dir_all(&tmp);
        }
        return;
    }
    if diff_items::is_kind(kind) {
        diff_items::asserts(kind, (&cpp_err, &cpp_steps), (&rust_err, &rust_steps));
        // EQBOT_ITEMS_LOG keeps the C++ zone's log folder
        if std::env::var("EQBOT_ITEMS_LOG").is_err() {
            let _ = std::fs::remove_dir_all(&tmp);
        }
        return;
    }
    if kind != "basic" {
        scenario_asserts(
            kind,
            &report,
            &rows,
            &cpp_steps,
            &rust_steps,
            &cpp_err,
            &rust_err,
        );
        let _ = std::fs::remove_dir_all(&tmp);
        return;
    }
    // the vitals must agree: the profile, and the first HP / mana / endurance reports (what the zone
    // sends at zone-in, before any damage roll)
    let first = |t: &[diff::Entry], op: &str| {
        t.iter()
            .find(|e| e.link == "zone" && !e.sent && e.op == op)
            .map(|e| diff::masked(op, &e.body, &masks()))
    };
    for op in [
        "OP_PlayerProfile",
        "OP_HPUpdate",
        "OP_ManaUpdate",
        "OP_EnduranceUpdate",
        "OP_ManaChange",
    ] {
        assert_eq!(
            first(&full_a, op),
            first(&full_b, op),
            "{op}: C++ and Rust differ"
        );
    }
    // both stacks killed something and gave experience for it. The vanilla C++ server is only an oracle: when its
    // own fight or ground spawn step fails (about one run in eight: its bot stops moving and the NPC next to it
    // never dies, with the Rust side fine) the rest of the comparison has nothing to compare against, so that run
    // checks the Rust side alone and says so loudly.
    let mut oracle_flaked = false;
    for (side, steps, rows) in [
        ("C++", &cpp_steps, &cpp_rows),
        ("Rust", &rust_steps, &rust_rows),
    ] {
        if side == "C++"
            && steps.iter().any(|(_, e)| e.is_some())
            && steps
                .iter()
                .all(|(name, e)| e.is_none() || matches!(*name, "combat" | "ground_spawn"))
        {
            eprintln!(
                "WARNING diff_cpp: the C++ oracle failed its fight / ground spawn step ({steps:?}); the Rust side is checked alone and the rest of the comparison is skipped for this run"
            );
            oracle_flaked = true;
            continue;
        }
        assert!(
            steps.iter().all(|(_, e)| e.is_none()),
            "{side} steps: {steps:?}"
        );
        let exp = rows["character_data"][0]["exp"]
            .trim_matches(|c| c == '\'')
            .parse::<u64>()
            .unwrap_or(0);
        assert!(exp > 0, "{side}: the kill gave no experience");
    }
    if oracle_flaked {
        assert!(rust_err.is_none(), "the Rust scenario failed: {rust_err:?}");
        let _ = std::fs::remove_dir_all(&tmp);
        return;
    }
    // doors, world objects and the clicks on them: the same packets in both
    for (k, must_exist) in [
        ("zone < OP_SpawnDoor(door)", true),
        ("zone < OP_GroundSpawn", true),
        ("zone < OP_ClickObject", true),
        ("zone > OP_ClickDoor", true),
    ] {
        let d = report.ops.get(k);
        assert!(
            !must_exist || d.is_some_and(|d| d.count_a > 0),
            "{k}: the C++ sent none"
        );
        if let Some(d) = d {
            assert_eq!(d.count_a, d.count_b, "{k}: counts differ");
            assert!(d.unexplained.is_empty(), "{k}: {:?}", d.unexplained);
        }
    }
    // the find list (merchants, bankers, guildmasters...): the client colours those names from it, so a
    // zone that sends none shows them as plain red. Which NPC a spawn group picks is random (the spawn
    // report's `rng_pick`), so the counts may differ by that many, but never be empty.
    let find = |t: &[diff::Entry]| {
        t.iter()
            .filter(|e| e.link == "zone" && !e.sent && e.op == "OP_SendFindableNPCs")
            .count()
    };
    let (fa, fb) = (find(&full_a), find(&full_b));
    assert!(
        fa > 0 && fb > 0 && fa.abs_diff(fb) <= 5,
        "OP_SendFindableNPCs: C++ {fa}, Rust {fb}"
    );
    // NPCs open doors as they walk, near whoever is within 200 units: how many MoveDoors a bot sees
    // depends on where it went, so only "the click was answered" is compared
    for (side, t) in [("C++", &full_a), ("Rust", &full_b)] {
        assert!(
            t.iter()
                .any(|e| e.link == "zone" && !e.sent && e.op == "OP_MoveDoor"),
            "{side}: no OP_MoveDoor"
        );
    }
    let unexpected: Vec<_> = rows
        .iter()
        .filter(|r| {
            !KNOWN_DB_DIFFS
                .iter()
                .any(|(col, _)| r.starts_with(&format!("{col}:")))
        })
        .collect();
    assert!(
        unexpected.is_empty(),
        "database differences: {unexpected:?}"
    );
    if cpp_err.is_none() {
        let _ = std::fs::remove_dir_all(&tmp);
    } else {
        eprintln!("C++ logs kept in {}", tmp.display());
    }
    assert!(
        cpp_err.is_none() && rust_err.is_none(),
        "scenario failed: {:?} / {:?}",
        cpp_err,
        rust_err
    );
}

#[test]
fn stand_before_ends_short_of_the_npc_on_the_line() {
    // from the west and from the east the bot stops 2 units short, facing it
    assert_eq!(stand_before((0.0, 0.0), (10.0, 0.0), 2.0), (8.0, 0.0));
    assert_eq!(stand_before((20.0, 0.0), (10.0, 0.0), 2.0), (12.0, 0.0));
    // already close, or on top of it: it stays where it is, never onto the NPC
    assert_eq!(stand_before((9.0, 0.0), (10.0, 0.0), 2.0), (9.0, 0.0));
    assert_eq!(stand_before((10.0, 0.0), (10.0, 0.0), 2.0), (10.0, 0.0));
}

/// The ops each scenario is about: their counts and bodies must be equal after the masks.
fn watched(kind: &str) -> &'static [&'static str] {
    match kind {
        // a taunt works or fails on a 50 % roll (Mob::Taunt, special_attacks.cpp:2268), a disarm and an intimidation on a roll
        // too, and the outcome is told in a message: the messages are left out here, what else is sent is compared
        "m_taunt" | "m_disarm" | "m_intimidation" => &["OP_Damage", "OP_Animation"],
        // which hand's swing animation comes first is the phase of the two attack timers, and with equal delays the primary
        // hand's animation is a coin flip (Mob::AttackAnimation, attack.cpp:132): the swings themselves are compared
        // (a monk dual wields from level 1, with fists: the same). Mob::DoAnim lets one animation of a mob through every
        // 100 ms, so which of the two hands' animations is seen is how far apart in time the hands swing
        "m_dual_wield" | "m_hand_to_hand" => &["OP_Damage"],
        // each stack is checked on its own (`diff_melee::check_counter`): swing timing and rolls are its own
        "m_hit_counter" => &[],
        k if diff_melee::is(k) => diff_melee::WATCHED,
        k if diff_cast::is(k) => diff_cast::WATCHED,
        "merchant" => &[
            "OP_ShopRequest",
            "OP_ShopPlayerBuy",
            "OP_ShopPlayerSell",
            "OP_ShopEndConfirm",
            "OP_MoneyUpdate",
            "OP_DeleteItem",
        ],
        "inventory" => &[
            "OP_MoveItem",
            "OP_ItemPacket",
            "OP_DeleteItem",
            "OP_DeleteCharge",
            "OP_SimpleMessage",
        ],
        "group" => &[
            "OP_GroupInvite",
            "OP_GroupFollow",
            "OP_GroupUpdate",
            "OP_GroupDisband",
            "OP_GroupAcknowledge",
            "OP_GroupLeaderChange",
            "OP_ChannelMessage",
        ],
        "quest" => &[
            "OP_ChannelMessage",
            "OP_SpecialMesg",
            "OP_FormattedMessage",
            "OP_TradeRequestAck",
            "OP_FinishTrade",
            "OP_MoneyUpdate",
            "OP_ExpUpdate",
            "OP_DeleteItem",
        ],
        "spells" => &[
            "OP_MemorizeSpell",
            "OP_BeginCast",
            "OP_CastSpell",
            "OP_InterruptCast",
            "OP_Action",
            "OP_Buff",
            "OP_BuffCreate",
            "OP_ManaChange",
            "OP_ColoredText",
            "OP_FormattedMessage",
            "OP_SimpleMessage",
        ],
        "death" => &[
            "OP_Death",
            "OP_RespawnWindow",
            "OP_RequestClientZoneChange",
            "OP_ZoneChange",
            "OP_NewZone",
            "OP_PlayerProfile",
            "OP_ExpUpdate",
            "OP_FormattedMessage",
            "OP_SimpleMessage",
        ],
        "skillup" => &["OP_SkillUpdate", "OP_SimpleMessage", "OP_FormattedMessage"],
        "aa" | "aabuy" => &[
            "OP_SendAATable",
            "OP_RespondAA",
            "OP_AAExpUpdate",
            "OP_PlayerProfile",
            "OP_HPUpdate",
            "OP_ManaUpdate",
            "OP_EnduranceUpdate",
            "OP_ManaChange",
            "OP_OnLevelMessage",
            "OP_SkillUpdate",
            "OP_FormattedMessage",
            "OP_SimpleMessage",
            "OP_SendTitleList",
            "OP_SetTitle",
        ],
        "zoning" => &[
            "OP_ZoneChange",
            "OP_RequestClientZoneChange",
            "OP_NewZone",
            "OP_SendZonepoints",
            "OP_PlayerProfile",
            "OP_ZoneEntry",
            "OP_SpawnDoor",
            "OP_WorldObjectsSent",
            "OP_ClientReady",
        ],
        "kill" => &[
            "OP_LootRequest",
            "OP_MoneyOnCorpse",
            "OP_LootItem",
            "OP_LootComplete",
            "OP_EndLootRequest",
            "OP_ItemPacket",
            "OP_ExpUpdate",
            "OP_Death",
            "OP_DeleteSpawn",
        ],
        "trade" => &[
            "OP_TradeRequest",
            "OP_TradeRequestAck",
            "OP_TradeAcceptClick",
            "OP_FinishTrade",
            "OP_CancelTrade",
            "OP_MoveItem",
            "OP_TradeCoins",
        ],
        _ => &[],
    }
}

/// SQL run on the scratch tables (prefix `p`) after the character is created and before it enters the world.
fn seed_sql(kind: &str, p: &str, name: &str) -> Vec<String> {
    let give = |slot: u32, charges: u32, pick: &str| {
        format!(
            "REPLACE INTO {p}inventory (character_id, slot_id, item_id, charges) \
             SELECT c.id, {slot}, i.id, {charges} FROM {p}character_data c \
             JOIN (SELECT MIN(id) AS id FROM {p}items WHERE {pick}) i ON i.id IS NOT NULL WHERE c.name = '{name}'"
        )
    };
    match kind {
        k if diff_melee::is(k) => diff_melee::seed_sql(k, p, name),
        k if diff_cast::is(k) => diff_cast::seed_sql(k, p, name),
        // money to buy with
        "merchant" => vec![format!(
            "REPLACE INTO {p}character_currency (id, platinum) SELECT id, 10 FROM {p}character_data WHERE name = '{name}'"
        )],
        // a bag in slot 31 and a stack of 20 in slot 30
        "inventory" => vec![
            give(
                31,
                1,
                "itemclass = 1 AND bagslots >= 4 AND bagtype = 0 AND bagsize >= 3 AND nodrop = 1",
            ),
            give(
                30,
                20,
                "stackable = 1 AND stacksize >= 20 AND nodrop = 1 AND itemclass = 0",
            ),
        ],
        // Sense Heading (skill 40) low enough to go up
        "skillup" => vec![format!(
            "REPLACE INTO {p}character_skills (id, skill_id, value) SELECT id, 40, 10 FROM {p}character_data WHERE name = '{name}'"
        )],
        // the item to hand in
        "quest" | "trade" => vec![give(30, 1, LOOT_ITEM)],
        // the two spells in the book and memorised in gems 1 and 2 (picked by the caller)
        "spells" => {
            let ids = SPELLS.get().cloned().unwrap_or_default();
            // level 30: a level 1 spell almost never fizzles (the roll is random and Rust reports a fizzle as an
            // OP_InterruptCast the C++ does not send, DIFF.md)
            let mut v = vec![format!(
                "UPDATE {p}character_data SET level = 30, mana = 9999 WHERE name = '{name}'"
            )];
            // trained casting (4, 5, 13, 14, 18, 25) and the evocation specialization (47; upstream resets all of them to 1 when more than one is above 50, Client::GetMaxSkillAfterSpecializationRules, which the Rust zone does not have yet): the fizzle chance falls with them (2 % is the floor)
            for skill in [4, 5, 13, 14, 18, 25, 47] {
                v.push(format!(
                    "REPLACE INTO {p}character_skills (id, skill_id, value) SELECT id, {skill}, 200 FROM {p}character_data WHERE name = '{name}'"
                ));
            }
            for (i, id) in ids.iter().enumerate() {
                v.push(format!(
                    "REPLACE INTO {p}character_spells (id, slot_id, spell_id) SELECT id, {i}, {id} FROM {p}character_data WHERE name = '{name}'"
                ));
                v.push(format!(
                    "REPLACE INTO {p}character_memmed_spells (id, slot_id, spell_id) SELECT id, {i}, {id} FROM {p}character_data WHERE name = '{name}'"
                ));
            }
            v
        }
        "aamelee" => diff_aamelee::seed_sql(p, name),
        k if diff_death::owns(k) => diff_death::seed_sql(k, p, name),
        k if diff_economy::owns(k) => diff_economy::seed_sql(k, p, name),
        k if diff_trade::owns(k) => diff_trade::seed_sql(k, p, name),
        k if diff_zoning::owns(k) => diff_zoning::seed_sql(k, p, name),
        k if diff_casting::owns(k) => diff_casting::seed_sql(k, p, name),
        k if diff_pets::owns(k) => diff_pets::seed_sql(k, p, name),
        "spfx" | "spst" => diff_spells::seed_sql(p, name),
        k if diff_items::is_kind(k) => diff_items::seed_sql(k, p, name),
        k if diff_quest::owns(k) => diff_quest::seed_sql(k, p, name),
        "aacast" => {
            let mut v = vec![format!(
                "UPDATE {p}character_data SET level = 100, mana = 99999 WHERE name = '{name}'"
            )];
            for skill in [4, 5, 13, 14, 18, 25, 47] {
                v.push(format!(
                    "REPLACE INTO {p}character_skills (id, skill_id, value) SELECT id, {skill}, 250 FROM {p}character_data WHERE name = '{name}'"
                ));
            }
            for r in AA_ROWS
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .iter()
            {
                v.push(format!(
                    "REPLACE INTO {p}character_alternate_abilities (id, aa_id, aa_value, charges) SELECT id, {}, {}, {} FROM {p}character_data WHERE name = '{name}'",
                    r.first, r.ranks, r.charges
                ));
            }
            if let Some(pet) = *AA_PET
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
            {
                for t in ["character_spells", "character_memmed_spells"] {
                    v.push(format!(
                        "REPLACE INTO {p}{t} (id, slot_id, spell_id) SELECT id, 0, {pet} FROM {p}character_data WHERE name = '{name}'"
                    ));
                }
            }
            v
        }
        _ => vec![],
    }
}

/// The spells the spells scenario casts: [self buff, detrimental].
static SPELLS: std::sync::OnceLock<Vec<u32>> = std::sync::OnceLock::new();

/// The quest files of the scenario, in `<dir>/quests/<zone>/`: both stacks run the same Lua.
fn write_quests(kind: &str, dir: &Path, short: &str) {
    diff_death::write_quests(kind, dir, short);
    diff_economy::write_quests(kind, dir, short);
    diff_zoning::write_quests(kind, dir, short);
    diff_quest::write_quests(kind, dir, short);
    diff_fuzz::write_quests(kind, dir, short);
    if kind != "quest" {
        diff_social::write_quests(kind, dir, short);
        return;
    }
    let q = dir.join("quests").join(short);
    std::fs::create_dir_all(&q).unwrap();
    std::fs::write(
        q.join("Questgiver.lua"),
        r#"function event_say(e)
  if e.message:findi("hail") then
    e.self:Say("Greetings, " .. e.other:GetCleanName() .. ". Bring me something and I shall pay.")
  end
end
function event_trade(e)
  if e.trade.item1.valid then
    e.self:Say("Thank you for the " .. e.trade.item1:GetName())
    e.other:Message(15, "handin " .. e.trade.item1:GetID())
    e.other:AddMoneyToPP(0, 0, 0, 1, true)
    e.other:AddEXP(50)
  end
end
"#,
    )
    .unwrap();
}

/// A harmless stationary NPC of level 1 (no damage, no aggro, no resists) 15 units from where the character starts.
async fn make_npc(c: &mut mysql_async::Conn, short: &str, spec: &CharSpec, name: &str, loot: bool) {
    let (x, y, z, h): (f32, f32, f32, f32) = c
        .query_first(format!(
            "SELECT x, y, z, heading FROM start_zones WHERE zone_id = {} AND player_race = {} AND player_class = {} AND player_deity = {} LIMIT 1",
            spec.start_zone, spec.race, spec.class, spec.deity
        ))
        .await
        .unwrap()
        .expect("the start point");
    *diff_spells::START_Z.lock().unwrap() = z;
    // the kill's dummy is a plain row (as the Lua scenarios do) with a gentle 1 point of damage, standing on the bot;
    // the others clone a zone NPC
    let npc_rows: Vec<String> = if name == "Killer" {
        // hits for 500 once it is attacked: the level 1 bot dies
        vec![format!(
            "INSERT INTO npc_types (id, name, level, race, class, hp, gender, bodytype, mindmg, maxdmg) \
                      VALUES (99990001, '{name}', 5, 1, 1, 100000, 0, 1, 500, 500)"
        )]
    } else if loot {
        vec![format!(
            "INSERT INTO npc_types (id, name, level, race, class, hp, gender, bodytype, mindmg, maxdmg, loottable_id) \
                      VALUES (99990001, '{name}', 1, 1, 1, 3, 0, 1, 0, 1, 99990001)"
        )]
    } else {
        vec![
        "CREATE TEMPORARY TABLE t_npc SELECT * FROM npc_types WHERE id = (SELECT MIN(npcID) FROM spawnentry WHERE spawngroupID IN (SELECT spawngroupID FROM spawn2 WHERE zone = 'SHORT' AND version = 0))".to_string(),
        format!("UPDATE t_npc SET id = 99990001, name = '{name}', lastname = '', level = 1, maxlevel = 1, hp = 1000, \
                 special_abilities = '', ac = 0, npc_aggro = 0, aggroradius = 0, assistradius = 0, runspeed = 0, loottable_id = 0, merchant_id = 0, \
                 {} mindmg = 0, maxdmg = 0, MR = 0, CR = 0, DR = 0, FR = 0, PR = 0", if name == "Questgiver" { "npc_faction_id = 0," } else { "" }),
        "INSERT INTO npc_types SELECT * FROM t_npc".to_string(),
        ]
    };
    let mut qs: Vec<String> = npc_rows;
    qs.extend([
        format!("CREATE TEMPORARY TABLE t_sg SELECT * FROM spawngroup WHERE id = (SELECT MIN(spawngroupID) FROM spawn2 WHERE zone = '{short}' AND version = 0)"),
        "UPDATE t_sg SET id = 99990001, name = 'questdiff'".to_string(),
        "INSERT INTO spawngroup SELECT * FROM t_sg".to_string(),
        "INSERT INTO spawnentry (spawngroupID, npcID, chance) VALUES (99990001, 99990001, 100)".to_string(),
        format!("CREATE TEMPORARY TABLE t_sp SELECT * FROM spawn2 WHERE zone = '{short}' AND version = 0 LIMIT 1"),
        format!("UPDATE t_sp SET id = 99990001, spawngroupID = 99990001, x = {x}, y = {}, z = {z}, heading = {h}, respawntime = 6400, variance = 0, pathgrid = 0", if loot { y } else { y + 15.0 }),
        "INSERT INTO spawn2 SELECT * FROM t_sp".to_string(),
    ]);
    if loot {
        // the corpse's loot is rolled when the NPC spawns (`NPC::AddLootTable`), from the seeded generator: coin between
        // 50 and 5000 (average 400: the two-sided `avgcoin` roll), the guaranteed item the step looks for (drop 1), twelve
        // plain items at 12 % with a multiplier of 2 that the loot table rolls twice at 70 % (drop 2), and a drop of
        // six items at 30 % that gives one or two (`droplimit` 2, `mindrop` 1: the weighted pick, drop 3)
        qs.extend([
            "INSERT INTO loottable (id, name, mincash, maxcash, avgcoin) VALUES (99990001, 'diff', 50, 5000, 400)".to_string(),
            "INSERT INTO lootdrop (id, name) VALUES (99990001, 'diff'), (99990002, 'diff pool'), (99990003, 'diff pick')".to_string(),
            format!("INSERT INTO lootdrop_entries (lootdrop_id, item_id, chance) SELECT 99990001, MIN(id), 100 FROM items WHERE {LOOT_ITEM}"),
            "INSERT INTO lootdrop_entries (lootdrop_id, item_id, chance, multiplier) SELECT 99990002, id, 12, 2 FROM items WHERE itemclass = 0 AND price > 0 AND id BETWEEN 1000 AND 20000 ORDER BY id LIMIT 12".to_string(),
            "INSERT INTO lootdrop_entries (lootdrop_id, item_id, chance) SELECT 99990003, id, 30 FROM items WHERE itemclass = 0 AND price > 0 AND id BETWEEN 20001 AND 30000 ORDER BY id LIMIT 6".to_string(),
            "INSERT INTO loottable_entries (loottable_id, lootdrop_id, multiplier, droplimit, mindrop, probability) VALUES \
             (99990001, 99990001, 1, 0, 0, 100), (99990001, 99990002, 2, 0, 0, 70), (99990001, 99990003, 1, 2, 1, 100)".to_string(),
        ]);
    }
    for q in qs {
        let q = q.replace("SHORT", short);
        c.query_drop(&q)
            .await
            .unwrap_or_else(|e| panic!("{q}: {e}"));
    }
}

/// Which item the quest hands in and the kill's corpse holds: the lowest id of a plain tradeable thing.
const LOOT_ITEM: &str =
    "itemclass = 0 AND stackable = 0 AND nodrop = 1 AND price > 0 AND norent = 1 AND weight <= 10";

fn scenario_asserts(
    kind: &str,
    report: &diff::Report,
    rows: &[String],
    cpp_steps: &Steps,
    rust_steps: &Steps,
    cpp_err: &Option<String>,
    rust_err: &Option<String>,
) {
    eprintln!("diff_cpp {kind}: steps C++ {cpp_steps:?} Rust {rust_steps:?}");
    for (side, steps, err) in [("C++", cpp_steps, cpp_err), ("Rust", rust_steps, rust_err)] {
        assert!(
            steps.iter().all(|(_, e)| e.is_none()),
            "{kind}: {side} steps: {steps:?}"
        );
        assert!(err.is_none(), "{kind}: {side} scenario failed: {err:?}");
    }
    let mut bad = vec![];
    for (k, d) in &report.ops {
        if watched(kind).iter().any(|o| k.contains(o))
            && (d.count_a != d.count_b || !d.unexplained.is_empty())
        {
            bad.push(format!(
                "{k}: C++ {} Rust {} {:?}",
                d.count_a, d.count_b, d.unexplained
            ));
        }
    }
    assert!(bad.is_empty(), "{kind}: packet differences: {bad:#?}");
    let seen = |o: &str| {
        report
            .ops
            .iter()
            .any(|(k, d)| k.contains(o) && d.count_a > 0)
    };
    for o in watched(kind) {
        let n: Vec<_> = report
            .ops
            .iter()
            .filter(|(k, _)| k.contains(o))
            .map(|(k, d)| format!("{k}: C++ {} Rust {}", d.count_a, d.count_b))
            .collect();
        eprintln!("diff_cpp {kind}: {o}: {n:?}");
    }
    // (a zone that does no combat and a taunt that failed send none of them: the step asserted what it should)
    assert!(
        matches!(
            kind,
            "m_no_combat" | "m_taunt" | "m_disarm" | "m_intimidation" | "m_hit_counter"
        ) || watched(kind).iter().any(|o| seen(o)),
        "{kind}: the C++ bot saw none of {:?}",
        watched(kind)
    );
    let unexpected: Vec<_> = rows
        .iter()
        .filter(|r| {
            !KNOWN_DB_DIFFS
                .iter()
                .any(|(col, _)| r.starts_with(&format!("{col}:")))
        })
        .collect();
    assert!(
        unexpected.is_empty(),
        "{kind}: database differences: {unexpected:?}"
    );
}

/// The steps of a scenario after zone-in, say and the first move; each is recorded, not fatal.
#[allow(clippy::too_many_arguments)]
async fn scenario_steps(
    bot: &mut Bot,
    kind: &str,
    steps: &mut Steps,
    cfg_b: Config,
    spec: &CharSpec,
    plan: &AaPlan,
    cap: Capture,
    rust: bool,
    db: &(mysql_async::Pool, String),
) {
    match kind {
        k if diff_melee::is(k) => steps.push(("melee", diff_melee::step(bot, k, &cap).await.err())),
        k if diff_cast::is(k) => steps.push(("cast", diff_cast::step(bot, k).await.err())),
        "aamelee" => steps.push((
            "aamelee",
            diff_aamelee::step(bot, &cap, rust, cfg_b, spec).await.err(),
        )),
        k if diff_zoning::owns(k) => steps.push((
            diff_zoning::name(k),
            diff_zoning::step(k, bot, &cap, rust, cfg_b, spec)
                .await
                .err(),
        )),
        k if diff_economy::owns(k) => steps.push((
            diff_economy::name(k),
            diff_economy::step(k, bot, &cap, rust, cfg_b, spec)
                .await
                .err(),
        )),
        k if diff_trade::owns(k) => steps.push((
            diff_trade::name(k),
            diff_trade::step(k, bot, &cap, rust, cfg_b, spec)
                .await
                .err(),
        )),
        k if diff_casting::owns(k) => steps.push((
            diff_casting::name(k),
            diff_casting::step(k, bot, &cap, rust, cfg_b, spec)
                .await
                .err(),
        )),
        k if diff_pets::owns(k) => steps.push((
            diff_pets::name(k),
            diff_pets::step(k, bot, &cap, rust, cfg_b, spec).await.err(),
        )),
        k if diff_fuzz::owns(k) => {
            steps.push(("fuzz", diff_fuzz::step(rust, cfg_b, db).await.err()))
        }
        k if diff_quest::owns(k) => steps.push((
            diff_quest::name(k),
            diff_quest::step(k, bot, &cap, rust).await.err(),
        )),
        k if diff_death::owns(k) => steps.push((
            diff_death::name(k),
            diff_death::step(k, bot, &cap, rust, cfg_b, spec)
                .await
                .err(),
        )),
        "spfx" | "spst" => steps.push((
            "spells",
            diff_spells::step(bot, &cap, kind, rust, cfg_b, spec)
                .await
                .err(),
        )),
        k if diff_items::is_kind(k) => steps.push((
            "items",
            diff_items::step(k, bot, &cap, rust, db).await.err(),
        )),
        "aacast" => steps.push(("aacast", aa_step(bot, cap, cfg_b, spec).await.err())),
        "aa" => steps.push(("aa", stats_window_step(bot).await.err())),
        "aabuy" => steps.push(("aabuy", aabuy_step(bot, plan).await.err())),
        "merchant" => steps.push(("merchant", merchant_step(bot).await.err())),
        "inventory" => steps.push(("inventory", inventory_step(bot).await.err())),
        "quest" => steps.push(("quest", quest_step(bot).await.err())),
        "kill" => steps.push(("kill", kill_step(bot).await.err())),
        "zoning" => steps.push(("zoning", zoning_step(bot).await.err())),
        "skillup" => steps.push(("skillup", skillup_step(bot).await.err())),
        "death" => steps.push(("death", death_step(bot).await.err())),
        "spells" => steps.push(("spells", spells_step(bot).await.err())),
        "group" | "trade" => {
            let r = async {
                let (mut b, name_b) = second_bot(cfg_b, spec).await?;
                let r = if kind == "group" {
                    group_step(bot, &mut b, &name_b).await
                } else {
                    trade_step(bot, &mut b, &name_b).await
                };
                tokio::time::sleep(Duration::from_secs(1)).await;
                let _ = b.camp(Duration::from_millis(300)).await;
                r
            }
            .await;
            steps.push((if kind == "group" { "group" } else { "trade" }, r.err()));
        }
        _ => steps.push(("unknown scenario", Some(kind.to_string()))),
    }
}

/// The AA scenarios' rows: a level 70 character (full health, mana and endurance, so no regen tick races the
/// comparison) that owns every enabled AA its class may have, at the highest rank of the chain. What the zone does
/// with rows it cannot use (level, expansion, shroud, charges) is part of what is compared.
async fn passive_aa_seed(
    c: &mut mysql_async::Conn,
    p: &str,
    spec: &CharSpec,
) -> Result<Vec<String>, String> {
    // the zone shifts the column one bit left on load (the client counts classes from 1)
    let bit = 1u32 << (spec.class - 1);
    let abilities: Vec<(u32, u32, u32)> = c
        .query(format!(
            "SELECT id, first_rank_id, charges FROM {p}aa_ability WHERE enabled = 1 AND (classes & {bit}) != 0 ORDER BY id"
        ))
        .await
        .map_err(|e| format!("aa seed: {e}"))?;
    let next: std::collections::HashMap<u32, i64> = c
        .query::<(u32, i64), _>(format!("SELECT id, next_id FROM {p}aa_ranks"))
        .await
        .map_err(|e| format!("aa seed: {e}"))?
        .into_iter()
        .collect();
    let cid: u32 = c
        .query_first(format!(
            "SELECT id FROM {p}character_data WHERE name = '{}'",
            spec.name
        ))
        .await
        .map_err(|e| format!("aa seed: {e}"))?
        .ok_or("aa seed: no character")?;
    let mut rows = vec![];
    for (_, first, charges) in abilities {
        // the chain: the value stored is the rank's number in it (1 for the first rank)
        let (mut n, mut at) = (1u32, first);
        while let Some(&nx) = next.get(&at) {
            if nx <= 0 || n > 64 {
                break;
            }
            n += 1;
            at = nx as u32;
        }
        if next.contains_key(&first) {
            rows.push(format!("({cid}, {first}, {n}, {charges})"));
        }
    }
    eprintln!(
        "diff_cpp aacast: {} abilities owned by class {}",
        rows.len(),
        spec.class
    );
    let mut v = vec![format!(
        "UPDATE {p}character_data SET level = 70, cur_hp = 999999, mana = 999999, endurance = 999999 WHERE id = {cid}"
    )];
    for chunk in rows.chunks(200) {
        v.push(format!(
            "REPLACE INTO {p}character_alternate_abilities (id, aa_id, aa_value, charges) VALUES {}",
            chunk.join(", ")
        ));
    }
    Ok(v)
}

/// A client asks for its stats window (the stats button: OP_PopupResponse with POPUPID_UPDATE_SHOWSTATSWINDOW,
/// `Mob::SendStatsWindow`): the report carries the computed AC, ATK, regen, resists, haste, HP, mana and endurance.
async fn stats_window_step(bot: &mut Bot) -> Result<(), String> {
    tokio::time::sleep(Duration::from_secs(1)).await;
    let before = bot.op_count(eq_rof2::ops::OP_OnLevelMessage);
    let mut b = vec![];
    b.extend(0u32.to_le_bytes());
    b.extend(1_000_000u32.to_le_bytes());
    bot.send_raw(eq_rof2::ops::OP_PopupResponse, b);
    if !bot
        .wait_op(
            eq_rof2::ops::OP_OnLevelMessage,
            before,
            Duration::from_secs(5),
        )
        .await
    {
        return Err("no stats window".into());
    }
    nap().await;
    Ok(())
}

/// One purchase attempt: what it is for and the rank id sent.
#[derive(Default, Clone)]
struct AaPlan {
    level: u32,
    points: u32,
    buys: Vec<(String, u32)>,
}

/// An `aa_ability` row: (id, first rank id, classes).
type AbilityRow = (u32, u32, u32);

/// The ranks of one ability: (id, cost, level_req, expansion), first to last.
type Chain = Vec<(u32, u32, u32, u32)>;

/// The purchase scenario's plan for the class, from the AA tables. The character's level `level` has an ability
/// whose first rank wants exactly that level and another that wants one more; the points cover exactly the
/// purchases that should succeed, plus one.
async fn aabuy_plan(c: &mut mysql_async::Conn, p: &str, spec: &CharSpec) -> Result<AaPlan, String> {
    let q = |e: mysql_async::Error| format!("aa plan: {e}");
    // the zone shifts the column one bit left on load (the client counts classes from 1)
    let bit = 1u32 << (spec.class - 1);
    // (ability id, first rank id, classes)
    let abilities: Vec<(u32, u32, u32)> = c
        .query(format!(
            "SELECT id, first_rank_id, classes FROM {p}aa_ability \
             WHERE enabled = 1 AND grant_only = 0 AND charges = 0 AND category NOT IN (3, 4) AND races = 65535 AND deities = 131071 \
             AND status = 0 ORDER BY id"
        ))
        .await
        .map_err(q)?;
    let ranks: std::collections::HashMap<u32, (u32, u32, u32, i64)> = c
        .query::<(u32, u32, u32, u32, i64), _>(format!(
            "SELECT id, cost, level_req, expansion, next_id FROM {p}aa_ranks"
        ))
        .await
        .map_err(q)?
        .into_iter()
        .map(|(id, cost, lv, ex, nx)| (id, (cost, lv, ex, nx)))
        .collect();
    // rank id -> [(ability id, points)]
    let mut prereqs: std::collections::HashMap<u32, Vec<(u32, u32)>> = Default::default();
    for (rank, ab, pts) in c
        .query::<(u32, u32, u32), _>(format!(
            "SELECT rank_id, aa_id, points FROM {p}aa_rank_prereqs"
        ))
        .await
        .map_err(q)?
    {
        prereqs.entry(rank).or_default().push((ab, pts));
    }
    let chain = |first: u32| -> Chain {
        let mut v = vec![];
        let mut at = first as i64;
        while let Some(&(cost, lv, ex, nx)) = ranks.get(&(at as u32)) {
            v.push((at as u32, cost, lv, ex));
            if nx <= 0 || v.len() > 64 {
                break;
            }
            at = nx;
        }
        v
    };
    // usable here: every rank within the expansions of the profile (19 bits), no prerequisite on the first rank
    let simple = |first: u32| {
        let ch = chain(first);
        !ch.is_empty()
            && ch.iter().all(|r| r.3 <= 19)
            && prereqs.get(&first).is_none_or(|v| v.is_empty())
    };
    let mine: Vec<&(u32, u32, u32)> = abilities
        .iter()
        .filter(|a| a.2 & bit != 0 && simple(a.1))
        .collect();
    let first_of = |a: &&(u32, u32, u32)| chain(a.1)[0];
    // an ability of the class whose first rank has one prerequisite of one rank, the prerequisite being simple
    let (pre, pre_first) = abilities
        .iter()
        .filter(|a| a.2 & bit != 0)
        .find_map(|a| {
            let ch = chain(a.1);
            if ch.is_empty() || ch.iter().any(|r| r.3 > 19) {
                return None;
            }
            let pr = prereqs.get(&a.1)?;
            if pr.len() != 1 || pr[0].1 != 1 {
                return None;
            }
            let pa = abilities
                .iter()
                .find(|b| b.0 == pr[0].0 && b.2 & bit != 0)?;
            let pch = chain(pa.1);
            simple(pa.1).then_some(((a.0, ch), (pa.0, pch)))
        })
        .ok_or("aa plan: no ability with a prerequisite")?;
    // the level: one where a first rank wants it and another wants one more
    let level = (pre.1[0].2.max(pre_first.1[0].2).max(51)..=100u32)
        .find(|l| {
            mine.iter().any(|a| first_of(a).2 == *l) && mine.iter().any(|a| first_of(a).2 == *l + 1)
        })
        .ok_or("aa plan: no level with an ability at it and one above it")?;
    let mut used = std::collections::HashSet::from([pre.0, pre_first.0]);
    let mut pick = |f: &dyn Fn(&AbilityRow, &Chain) -> bool| -> Option<(u32, Chain)> {
        let a = mine.iter().find(|a| {
            let ch = chain(a.1);
            !used.contains(&a.0) && f(a, &ch)
        })?;
        used.insert(a.0);
        Some((a.0, chain(a.1)))
    };
    let within = |ch: &Chain, n: usize| ch.len() >= n && ch[..n].iter().all(|r| r.2 <= level);
    let a1 = pick(&|_, ch| within(ch, 3)).ok_or("aa plan: no ability with three ranks")?;
    let a2 = pick(&|_, ch| within(ch, 2)).ok_or("aa plan: no ability with two ranks")?;
    let m =
        pick(&|_, ch| ch.len() == 2 && within(ch, 2)).ok_or("aa plan: no ability of two ranks")?;
    let e1 = pick(&|_, ch| ch[0].2 == level).ok_or("aa plan: no ability at the level")?;
    let e2 = pick(&|_, ch| ch[0].2 == level + 1).ok_or("aa plan: no ability above the level")?;
    // the rank that costs more than the one point that is left
    let x = pick(&|_, ch| ch[0].2 <= level && ch[0].1 >= 2).ok_or("aa plan: no costly ability")?;
    // an ability the class cannot use
    let u = abilities
        .iter()
        .filter(|a| a.2 & bit == 0)
        .map(|a| (a.0, chain(a.1)))
        .find(|(_, ch)| !ch.is_empty() && ch[0].2 <= level && ch[0].3 <= 19)
        .ok_or("aa plan: no ability of another class")?;
    let beyond = ranks.keys().max().copied().unwrap_or(0) + 1000;
    let mut buys: Vec<(String, u32)> = vec![];
    let mut cost = 0;
    let mut ok = |label: &str, ch: &Chain, i: usize, buys: &mut Vec<(String, u32)>| {
        cost += ch[i].1;
        buys.push((label.to_string(), ch[i].0));
    };
    ok("first rank", &a1.1, 0, &mut buys);
    ok("second rank", &a1.1, 1, &mut buys);
    buys.push(("a rank already owned".into(), a1.1[1].0));
    // the second rank of another ability without its first
    buys.push(("a rank without its predecessor".into(), a2.1[1].0));
    ok("then its first rank", &a2.1, 0, &mut buys);
    ok("then its second", &a2.1, 1, &mut buys);
    ok("a rank at the level requirement", &e1.1, 0, &mut buys);
    buys.push(("a rank one level above the character".into(), e2.1[0].0));
    buys.push(("a rank without its prerequisite".into(), pre.1[0].0));
    ok("the prerequisite", &pre_first.1, 0, &mut buys);
    ok("now the rank with the prerequisite", &pre.1, 0, &mut buys);
    buys.push(("an ability of another class".into(), u.1[0].0));
    ok("first of two ranks", &m.1, 0, &mut buys);
    ok("last rank", &m.1, 1, &mut buys);
    buys.push(("the last rank again".into(), m.1[1].0));
    buys.push(("a rank past the last one".into(), beyond));
    buys.push((
        "a rank that costs more than the points left".into(),
        x.1[0].0,
    ));
    Ok(AaPlan {
        level,
        points: cost + 1,
        buys,
    })
}

fn aabuy_seed(p: &str, name: &str, plan: &AaPlan) -> Vec<String> {
    vec![format!(
        "UPDATE {p}character_data SET level = {}, aa_points = {}, cur_hp = 999999, mana = 999999, endurance = 999999 WHERE name = '{name}'",
        plan.level, plan.points
    )]
}

/// Each purchase is an `AA_Action` (buy = 3, the rank id): the replies and the saved rows are compared.
async fn aabuy_step(bot: &mut Bot, plan: &AaPlan) -> Result<(), String> {
    tokio::time::sleep(Duration::from_secs(1)).await;
    for (what, rank) in &plan.buys {
        eprintln!("diff_cpp aabuy: {what}: rank {rank}");
        let mut b = vec![];
        for w in [3u32, *rank, 0, 0] {
            b.extend(w.to_le_bytes());
        }
        bot.send_raw(eq_rof2::ops::OP_AAAction, b);
        tokio::time::sleep(Duration::from_millis(600)).await;
    }
    stats_window_step(bot).await
}

/// Walk to the nearest merchant (class 41), open the window, sell the first carried item, buy the first
/// thing on the merchant's list, close.
async fn merchant_step(bot: &mut Bot) -> Result<(), String> {
    let (id, mx, my, mz) = bot
        .with_model(|m| {
            let me = m.me.clone();
            m.spawns
                .values()
                .filter(|s| s.info.is_npc && s.info.class == 41)
                .min_by(|a, b| {
                    let d = |s: &eq_bot::model::Spawn| {
                        (s.info.x - me.x).powi(2) + (s.info.y - me.y).powi(2)
                    };
                    d(a).total_cmp(&d(b))
                })
                .map(|s| (s.info.id as u16, s.info.x, s.info.y, s.info.z))
        })
        .ok_or("no merchant in the zone")?;
    let dist = bot.with_model(|m| ((mx - m.me.x).powi(2) + (my - m.me.y).powi(2)).sqrt());
    let (sx, sy) = bot.with_model(|m| stand_before((m.me.x, m.me.y), (mx, my), 5.0));
    bot.move_to_and_wait(sx, sy, mz, Duration::from_secs_f32(dist / 28.0 + 15.0))
        .await
        .map_err(|e| format!("walk to the merchant {id}: {e}"))?;
    bot.target_id(id);
    tokio::time::sleep(Duration::from_millis(500)).await;
    let since = bot.op_count(eq_rof2::ops::OP_ShopRequest);
    bot.open_shop(u32::from(id));
    if !bot
        .wait_op(eq_rof2::ops::OP_ShopRequest, since, Duration::from_secs(5))
        .await
    {
        return Err("the merchant window did not open".into());
    }
    let item = bot
        .with_model(|m| {
            m.inv
                .iter()
                .find(|(s, _)| (23..=32).contains(*s))
                .map(|(s, _)| *s)
        })
        .ok_or("nothing carried to sell")?;
    let since = bot.op_count(eq_rof2::ops::OP_ShopPlayerSell);
    bot.sell_item(u32::from(id), item as u32);
    bot.wait_op(
        eq_rof2::ops::OP_ShopPlayerSell,
        since,
        Duration::from_secs(5),
    )
    .await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    let since = bot.op_count(eq_rof2::ops::OP_ShopPlayerBuy);
    bot.buy_item(u32::from(id), 1);
    bot.wait_op(
        eq_rof2::ops::OP_ShopPlayerBuy,
        since,
        Duration::from_secs(5),
    )
    .await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    bot.close_shop();
    tokio::time::sleep(Duration::from_millis(500)).await;
    Ok(())
}

/// A second player on its own account, in the same zone (its packets are not captured).
async fn second_bot(cfg: Config, spec: &CharSpec) -> Result<(Bot, String), String> {
    second_bot_capturing(cfg, spec, None).await
}

/// `second_bot`, with what it receives kept in `cap`.
async fn second_bot_capturing(
    mut cfg: Config,
    spec: &CharSpec,
    cap: Option<Capture>,
) -> Result<(Bot, String), String> {
    cfg.capture = cap;
    let mut spec = spec.clone();
    spec.name = format!("{}b", spec.name);
    let mut b = Bot::connect(cfg)
        .await
        .map_err(|e| format!("b connect: {e}"))?;
    b.login("botuser2", "botpass")
        .await
        .map_err(|e| format!("b login: {e}"))?;
    b.create_character(&spec)
        .await
        .map_err(|e| format!("b create: {e}"))?;
    b.enter_world(&spec.name)
        .await
        .map_err(|e| format!("b enter: {e}"))?;
    b.wait_until(
        |m| m.spawns.values().any(|s| s.info.is_npc),
        Duration::from_secs(15),
    )
    .await
    .map_err(|e| format!("b npcs: {e}"))?;
    tokio::time::sleep(Duration::from_secs(1)).await;
    Ok((b, spec.name))
}

async fn nap() {
    tokio::time::sleep(Duration::from_millis(400)).await;
}

/// Equip attempts, a stack split and merge, an item into a bag and out again, all through the cursor like the client.
async fn inventory_step(bot: &mut Bot) -> Result<(), String> {
    let held: Vec<i16> = bot.with_model(|m| {
        m.inv
            .keys()
            .copied()
            .filter(|s| (22..=29).contains(s))
            .collect()
    });
    if held.is_empty() {
        return Err("nothing carried".into());
    }
    for &s in held.iter().take(3) {
        for eq in [13u32, 17, 2] {
            bot.move_item_slot(s as u32, 33, 0);
            nap().await;
            bot.move_item_slot(33, eq, 0);
            nap().await;
            bot.move_item_slot(eq, 33, 0);
            nap().await;
            bot.move_item_slot(33, s as u32, 0);
            nap().await;
        }
    }
    // the stack of 20 in slot 30: five to the cursor and back on it (a merge), five to slot 28 and the whole of that back
    bot.move_item_slot(30, 33, 5);
    nap().await;
    bot.move_item_slot(33, 30, 0);
    nap().await;
    bot.move_item_slot(30, 33, 5);
    nap().await;
    bot.move_item_slot(33, 28, 0);
    nap().await;
    bot.move_item_slot(28, 33, 0);
    nap().await;
    bot.move_item_slot(33, 30, 0);
    nap().await;
    // into the bag in slot 31 (its first sub slot is server slot 4090) and out again
    bot.move_item_to_bag(held[0], 31, 0);
    nap().await;
    bot.move_item_slot(4090, 33, 0);
    nap().await;
    bot.move_item_slot(33, held[0] as u32, 0);
    nap().await;
    Ok(())
}

/// Invite, accept, say something to the group, disband.
async fn group_step(bot: &mut Bot, b: &mut Bot, name_b: &str) -> Result<(), String> {
    let name_a = bot.with_model(|m| m.me.name.clone());
    let mut ev_b = b.events();
    bot.group_invite(name_b);
    ev_b.wait_for(
        |e| matches!(e, Event::GroupInvite { .. }),
        Duration::from_secs(5),
    )
    .await
    .map_err(|e| format!("no invite: {e}"))?;
    b.group_accept(&name_a);
    tokio::time::sleep(Duration::from_millis(1500)).await;
    bot.group_say("hello group");
    tokio::time::sleep(Duration::from_millis(500)).await;
    bot.group_disband();
    tokio::time::sleep(Duration::from_millis(1500)).await;
    Ok(())
}

/// Ask, accept, put the first carried item in the window, both click Accept.
async fn trade_step(bot: &mut Bot, b: &mut Bot, name_b: &str) -> Result<(), String> {
    bot.wait_until(
        |m| m.spawn_by_name(name_b).is_some(),
        Duration::from_secs(10),
    )
    .await
    .map_err(|e| format!("the other player is not in sight: {e}"))?;
    let id_b = bot
        .with_model(|m| m.spawn_by_name(name_b).map(|s| s.info.id))
        .ok_or("no spawn")?;
    let id_a = u32::from(bot.with_model(|m| m.me.id));
    let slot = 30i16; // the seeded tradeable item
    let asked = b.op_count(eq_rof2::ops::OP_TradeRequest);
    bot.trade_request(id_b);
    if !b
        .wait_op(eq_rof2::ops::OP_TradeRequest, asked, Duration::from_secs(5))
        .await
    {
        return Err("the other player was not asked".into());
    }
    b.trade_request_ack(id_a);
    nap().await;
    bot.move_item_slot(slot as u32, 33, 0);
    nap().await;
    bot.move_item_slot(33, 3000, 0);
    nap().await;
    let done = bot.op_count(eq_rof2::ops::OP_FinishTrade);
    bot.trade_accept(id_b);
    nap().await;
    b.trade_accept(id_a);
    if !bot
        .wait_op(eq_rof2::ops::OP_FinishTrade, done, Duration::from_secs(5))
        .await
    {
        return Err("the trade did not finish".into());
    }
    nap().await;
    Ok(())
}

/// Walk up to the NPC called `name` and target it.
async fn walk_to_npc(bot: &mut Bot, name: &str, gap: f32) -> Result<u16, String> {
    bot.wait_until(|m| m.spawn_by_name(name).is_some(), Duration::from_secs(10))
        .await
        .map_err(|e| {
            let seen = bot.with_model(|m| {
                (
                    m.spawns.len(),
                    m.spawns
                        .values()
                        .take(8)
                        .map(|s| s.info.name.clone())
                        .collect::<Vec<_>>(),
                    (m.me.x, m.me.y, m.me.z),
                )
            });
            format!("{name} did not spawn: {e}; {seen:?}")
        })?;
    let (id, x, y, z) = bot
        .with_model(|m| {
            m.spawn_by_name(name)
                .map(|s| (s.info.id as u16, s.info.x, s.info.y, s.info.z))
        })
        .ok_or("no spawn")?;
    let dist = bot.with_model(|m| ((x - m.me.x).powi(2) + (y - m.me.y).powi(2)).sqrt());
    let (sx, sy) = bot.with_model(|m| stand_before((m.me.x, m.me.y), (x, y), gap));
    bot.move_to_and_wait(sx, sy, z, Duration::from_secs_f32(dist / 28.0 + 15.0))
        .await
        .map_err(|e| format!("walk to {name}: {e}"))?;
    bot.face(x, y);
    bot.target_id(id);
    nap().await;
    Ok(id)
}

/// Hail the quest NPC, hand it the seeded item.
async fn quest_step(bot: &mut Bot) -> Result<(), String> {
    let id = walk_to_npc(bot, "Questgiver", 5.0).await?;
    bot.say("Hail, Questgiver");
    tokio::time::sleep(Duration::from_millis(1500)).await;
    let acks = bot.op_count(eq_rof2::ops::OP_TradeRequestAck);
    bot.trade_request(u32::from(id));
    if !bot
        .wait_op(
            eq_rof2::ops::OP_TradeRequestAck,
            acks,
            Duration::from_secs(5),
        )
        .await
    {
        return Err("the NPC did not ack the trade".into());
    }
    bot.move_item_slot(30, 33, 0);
    nap().await;
    bot.move_item_slot(33, 3000, 0);
    nap().await;
    let done = bot.op_count(eq_rof2::ops::OP_FinishTrade);
    bot.trade_accept(u32::from(id));
    if !bot
        .wait_op(eq_rof2::ops::OP_FinishTrade, done, Duration::from_secs(5))
        .await
    {
        return Err("the trade did not finish".into());
    }
    tokio::time::sleep(Duration::from_millis(2000)).await;
    Ok(())
}

/// Cast the self buff, then the detrimental spell at the dummy NPC, and wait for the buff tic.
async fn spells_step(bot: &mut Bot) -> Result<(), String> {
    let ids = SPELLS.get().cloned().unwrap_or_default();
    let me = u32::from(bot.with_model(|m| m.me.id));
    let id = walk_to_npc(bot, "Dummy", 10.0).await?;
    tokio::time::sleep(Duration::from_secs(1)).await;
    bot.cast_spell(ids[0], me, 0);
    tokio::time::sleep(Duration::from_secs(6)).await;
    spell_note(bot, "after the buff");
    bot.target_id(id);
    nap().await;
    bot.cast_spell(ids[1], u32::from(id), 1);
    tokio::time::sleep(Duration::from_secs(6)).await;
    spell_note(bot, "after the detrimental");
    // one buff tic (6 seconds) and the buff window
    tokio::time::sleep(Duration::from_secs(7)).await;
    Ok(())
}

/// Kill the dummy (20 hit points) and take what its corpse holds.
async fn kill_step(bot: &mut Bot) -> Result<(), String> {
    let id = walk_to_npc(bot, "Dummy", 2.0).await?;
    // the dummy stands on the bot: target it and attack once (every OP_AutoAttack restarts the attack timer, so
    // sending it again and again keeps the first swing from ever coming); wait up to 90 s for it to die
    bot.target_id(id);
    nap().await;
    bot.auto_attack(true);
    let dead = bot
        .wait_until(
            |m| m.dead.contains_key(&id) || m.spawns.get(&id).is_none_or(|s| s.info.hp_pct == 0),
            Duration::from_secs(90),
        )
        .await;
    bot.auto_attack(false);
    if let Err(e) = dead {
        let d = bot.with_model(|m| {
            format!(
                "dummy {:?}, me ({:.1}, {:.1}), swings seen {}, texts {:?}",
                m.spawns
                    .get(&id)
                    .map(|s| (s.info.hp_pct, s.info.x, s.info.y)),
                m.me.x,
                m.me.y,
                m.damage_seen.len(),
                m.texts.iter().rev().take(3).collect::<Vec<_>>()
            )
        });
        return Err(format!("the dummy did not die: {e}: {d}"));
    }
    // the corpse keeps the entity id of the NPC that died (upstream AddCorpse(corpse, GetID()))
    let cid = u32::from(id);
    tokio::time::sleep(Duration::from_millis(500)).await;
    bot.loot_request(cid);
    tokio::time::sleep(Duration::from_millis(1500)).await;
    bot.loot_item(cid, 23);
    tokio::time::sleep(Duration::from_millis(1500)).await;
    bot.end_loot(cid);
    tokio::time::sleep(Duration::from_millis(1500)).await;
    Ok(())
}

/// What the bot heard so far (log only): string ids and the interrupts.
fn spell_note(bot: &Bot, when: &str) {
    let (msgs, ints) = bot.with_model(|m| {
        (
            m.messages.clone(),
            m.op_counts
                .get(&eq_rof2::ops::OP_InterruptCast.0)
                .copied()
                .unwrap_or(0),
        )
    });
    eprintln!("diff_cpp spells note {when}: interrupts {ints}, string ids {msgs:?}");
}

/// The zone the zoning scenario goes to (id, short name): Qeynos, which every PEQ database has.
static DEST_ZONE: std::sync::OnceLock<(u32, String)> = std::sync::OnceLock::new();

/// Ask to zone through the line on the start point, wait to be in the destination, say something there.
async fn zoning_step(bot: &mut Bot) -> Result<(), String> {
    let (dest, _) = DEST_ZONE.get().ok_or("no destination")?;
    let dest = *dest as u16;
    // back to the zone line (the common steps moved the bot 12 units): the zone checks the distance to it
    let line = bot
        .with_model(|m| m.zone_points.iter().find(|z| z.zone_id == dest).copied())
        .ok_or("the zone line was not sent")?;
    bot.move_to(line.x, line.y, line.z);
    // (the height the bot settles at is not the line's: close in the plane is enough)
    bot.wait_until(
        |m| (m.me.x - line.x).hypot(m.me.y - line.y) < 3.0,
        Duration::from_secs(20),
    )
    .await
    .map_err(|e| format!("walk to the line: {e}"))?;
    bot.stop();
    bot.zone_to(dest, 0);
    bot.wait_until(
        |m| m.me.zone_id == dest && m.zoned_in(),
        Duration::from_secs(60),
    )
    .await
    .map_err(|e| format!("not in zone {dest}: {e}"))?;
    tokio::time::sleep(Duration::from_secs(3)).await;
    bot.say("hello again");
    tokio::time::sleep(Duration::from_secs(1)).await;
    Ok(())
}

/// Use Sense Heading five times; each raises the skill by one.
async fn skillup_step(bot: &mut Bot) -> Result<(), String> {
    for _ in 0..30 {
        bot.send_raw(eq_rof2::ops::OP_SenseHeading, vec![]);
        tokio::time::sleep(Duration::from_millis(600)).await;
    }
    Ok(())
}

/// Attack the killer standing on the bot until it dies, answer the hover window with the bind point, wait to live.
async fn death_step(bot: &mut Bot) -> Result<(), String> {
    let id = walk_to_npc(bot, "Killer", 2.0).await?;
    let window = bot.op_count(eq_rof2::ops::OP_RespawnWindow);
    bot.target_id(id);
    nap().await;
    bot.auto_attack(true);
    if !bot
        .wait_op(
            eq_rof2::ops::OP_RespawnWindow,
            window,
            Duration::from_secs(60),
        )
        .await
    {
        return Err("the bot did not die: no respawn window".into());
    }
    bot.auto_attack(false);
    tokio::time::sleep(Duration::from_secs(2)).await;
    bot.send_raw(eq_rof2::ops::OP_RespawnWindow, 0u32.to_le_bytes().to_vec());
    bot.wait_until(
        |m| !m.dead.contains_key(&m.me.id) && m.zoned_in(),
        Duration::from_secs(60),
    )
    .await
    .map_err(|e| format!("still dead after the respawn: {e}"))?;
    tokio::time::sleep(Duration::from_secs(3)).await;
    Ok(())
}

// ---------------------------------------------------------------------------------------------------------------------
// The activated AAs of a caster class (`agree_aa`)
// ---------------------------------------------------------------------------------------------------------------------

/// The class (1 = warrior ... 16 = berserker) of the AA scenario.
static AA_CLASS: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

/// One AA of the class at its last rank: the ability, the rank that is activated and what its spell is.
#[derive(Clone, Debug)]
struct AaRow {
    aa: u32,
    name: String,
    rank: u32,
    ranks: u32,
    spell: u32,
    /// the spell's target type, whether it is a good effect, its cast time in ms
    tt: i32,
    good: i32,
    cast_ms: u32,
    charges: u32,
    /// the id of its first rank: what the database keeps in `aa_id`
    first: u32,
}

static AA_ROWS: std::sync::Mutex<Vec<AaRow>> = std::sync::Mutex::new(Vec::new());
/// The pet spell of the class the AAs that act on a pet need (None: the class has none without reagents).
static AA_PET: std::sync::Mutex<Option<u32>> = std::sync::Mutex::new(None);

/// What the bots received during one activation.
#[derive(Clone, Debug)]
struct AaSeg {
    name: String,
    note: String,
    /// the caster, and the group member
    a: Vec<Captured>,
    b: Vec<Captured>,
}
static AA_SEGS: std::sync::Mutex<Vec<AaSeg>> = std::sync::Mutex::new(Vec::new());

/// Find the AAs of the class (every AA of the class with a spell at its last rank) and the pet spell.
async fn aa_prepare(c: &mut mysql_async::Conn, class: u32) {
    /// (aa, name, ranks, rank id, spell, target type, good, cast ms, charges, leaves the zone, first rank id)
    type Row = (u32, String, u32, u32, u32, i32, i32, u32, u32, i32, u32);
    let rows: Vec<Row> = c
        .query(format!(
            "WITH RECURSIVE ch AS ( \
               SELECT a.id aa, a.first_rank_id rid, 1 n FROM aa_ability a \
                 WHERE a.enabled = 1 AND a.grant_only = 0 AND (a.classes & {bit}) > 0 \
               UNION ALL SELECT ch.aa, r.next_id, ch.n + 1 FROM ch JOIN aa_ranks r ON r.id = ch.rid WHERE r.next_id > 0 AND ch.n < 40) \
             SELECT a.id, a.name, ch.n, r.id, r.spell, s.targettype, s.goodEffect, s.cast_time, a.charges, \
               ((s.effectid1 IN (22, 26, 83, 88, 91, 104, 309, 322) OR s.effectid2 IN (22, 26, 83, 88, 91, 104, 309, 322) OR s.effectid3 IN (22, 26, 83, 88, 91, 104, 309, 322)) \
                 OR a.name LIKE '%Charm%' OR a.name LIKE '%Teleport%' OR a.name IN ('Life Burn', 'Crippling Apparition')) AS last, a.first_rank_id \
             FROM ch JOIN aa_ranks r ON r.id = ch.rid JOIN aa_ability a ON a.id = ch.aa JOIN spells_new s ON s.id = r.spell \
             WHERE r.next_id <= 0 AND r.spell > 0 AND r.level_req <= 100 ORDER BY last, a.id",
            bit = 1u32 << (class - 1)
        ))
        .await
        .unwrap();
    // an AA that moves the character to another zone (gate, origin, evacuate, translocate...) ends the scenario for
    // everything after it: not run here (the `last` column is 1 for those and for the charms)
    let (list, skipped): (Vec<_>, Vec<_>) = rows.into_iter().partition(|r| {
        r.9 == 0
            || r.1.contains("Charm")
            || matches!(r.1.trim(), "Life Burn" | "Crippling Apparition")
    });
    eprintln!(
        "diff_cpp aacast: not activated (they leave the zone): {:?}",
        skipped
            .iter()
            .map(|r| format!("{} {}", r.0, r.1.trim()))
            .collect::<Vec<_>>()
    );
    let list: Vec<AaRow> = list
        .into_iter()
        .map(|r| AaRow {
            aa: r.0,
            name: r.1.trim().to_string(),
            ranks: r.2,
            rank: r.3,
            spell: r.4,
            tt: r.5,
            good: r.6,
            cast_ms: r.7,
            charges: r.8,
            first: r.10,
        })
        .collect();
    // EQBOT_AA_ONLY="70,175": just these abilities (a quick look at one)
    let list: Vec<AaRow> = match std::env::var("EQBOT_AA_ONLY") {
        Ok(only) => {
            let ids: Vec<u32> = only
                .split(',')
                .filter_map(|n| n.trim().parse().ok())
                .collect();
            list.into_iter().filter(|r| ids.contains(&r.aa)).collect()
        }
        Err(_) => list,
    };
    eprintln!("diff_cpp aacast: class {class}: {} AAs", list.len());
    *AA_ROWS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner) = list;
    // the pet spell: summons a pet (effect 33 or 71), self target (its reagents are taken off)
    let pet: Option<u32> = c
        .query_first(format!(
            "SELECT id FROM spells_new WHERE classes{class} BETWEEN 1 AND 100 AND effectid1 IN (33, 71) AND targettype = 6 \
             AND mana > 0 AND cast_time <= 8000 ORDER BY classes{class}, id LIMIT 1"
        ))
        .await
        .unwrap();
    if let Some(pet) = pet {
        // no reagent: the bot has none (both stacks read this table)
        c.query_drop(format!(
            "UPDATE spells_new SET components1 = -1, components2 = -1, components3 = -1, components4 = -1 WHERE id = {pet}"
        ))
        .await
        .unwrap();
    }
    eprintln!("diff_cpp aacast: pet spell {pet:?}");
    *AA_PET
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner) = pet;
}

/// Who an AA is aimed at: (spawn id, a word for the log).
fn aa_target(r: &AaRow, me: u16, dummy: u16, member: u16, has_pet: bool) -> (u16, &'static str) {
    match r.tt {
        // single target, area around a target, undead area...
        5 | 8 | 24 | 10 | 44 | 50 | 43 | 9 | 13 | 2 => {
            if r.good == 0 {
                (dummy, "dummy")
            } else if matches!(r.tt, 5 | 43) {
                (member, "group member")
            } else {
                (me, "self")
            }
        }
        // pet
        14 if has_pet => (me, "pet (the server picks it)"),
        _ => (me, "self"),
    }
}

/// The packets of an activation that carry what the AA did, by opcode: bodies with the masks applied and the
/// digits of the messages blanked (a recast time counts down).
fn aa_view(cap: &[Captured]) -> std::collections::BTreeMap<String, Vec<String>> {
    let mut m: std::collections::BTreeMap<String, Vec<String>> = Default::default();
    let ms = masks();
    for e in diff::trace(cap) {
        if e.sent || e.link != "zone" || timing_only(&e) {
            continue;
        }
        // the regeneration tick and the timers of the zone: when they fall is not what an AA does
        if matches!(
            e.op.as_str(),
            "OP_Stamina"
                | "OP_TimeOfDay"
                | "OP_Weather"
                | "OP_EnduranceUpdate"
                | "OP_MobEnduranceUpdate"
                | "OP_ManaUpdate"
                | "OP_MobManaUpdate"
                | "OP_MoveDoor"
                | "OP_AggroMeterTargetInfo"
                | "OP_AggroMeterLockTarget"
                | "OP_AggroMeterUpdate"
                | "OP_MobHealth"
                | "OP_HPUpdate"
        ) || (e.op == "OP_ManaChange" && e.body.get(8..12) == Some(&[0, 0, 0, 0]))
        {
            continue;
        }
        let mut b = diff::masked(&e.op, &e.body, &ms);
        if matches!(e.op.as_str(), "OP_ColoredText" | "OP_SpecialMesg") {
            for x in b.iter_mut().filter(|x| x.is_ascii_digit()) {
                *x = b'#';
            }
        }
        m.entry(e.op)
            .or_default()
            .push(b.iter().map(|x| format!("{x:02x}")).collect());
    }
    for v in m.values_mut() {
        v.sort();
    }
    m
}

/// What the server said in a segment: string ids of the messages, the interrupts' ids, the text lines.
fn aa_notes(cap: &[Captured]) -> String {
    let mut out = vec![];
    for e in diff::trace(cap) {
        if e.sent || e.link != "zone" {
            continue;
        }
        let id = |o: usize| {
            e.body
                .get(o..o + 4)
                .map_or(0, |b| u32::from_le_bytes(b.try_into().unwrap()))
        };
        match e.op.as_str() {
            "OP_SimpleMessage" => out.push(format!("simple {}", id(0))),
            "OP_FormattedMessage" => out.push(format!("formatted {}", id(4))),
            "OP_InterruptCast" => out.push(format!("interrupt {}", id(4))),
            "OP_ColoredText" | "OP_SpecialMesg" => out.push(format!(
                "text {:?}",
                String::from_utf8_lossy(
                    &e.body[e
                        .body
                        .len()
                        .min(if e.op == "OP_SpecialMesg" { 24 } else { 4 })..]
                )
                .trim_end_matches('\0')
            )),
            "OP_BeginCast" => out.push(format!("begincast {}", id(0) & 0xffff)),
            _ => {}
        }
    }
    out.join("; ")
}

/// The counts of the opcodes of a view, as one line.
fn aa_counts(v: &std::collections::BTreeMap<String, Vec<String>>) -> String {
    v.iter()
        .map(|(k, b)| format!("{}={}", k.trim_start_matches("OP_"), b.len()))
        .collect::<Vec<_>>()
        .join(" ")
}

/// The group member joins, the bot walks to the dummy, then every AA is activated, left to run, and activated
/// again (the recast refusal): what each bot received in between is one segment.
async fn aa_step(
    bot: &mut Bot,
    cap: Capture,
    cfg_b: Config,
    spec: &CharSpec,
) -> Result<(), String> {
    let rows = AA_ROWS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .clone();
    let pet = *AA_PET
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let capb = Capture::default();
    let (b, name_b) = second_bot_capturing(cfg_b, spec, Some(capb.clone())).await?;
    let name_a = bot.with_model(|m| m.me.name.clone());
    let mut ev_b = b.events();
    bot.group_invite(&name_b);
    ev_b.wait_for(
        |e| matches!(e, Event::GroupInvite { .. }),
        Duration::from_secs(5),
    )
    .await
    .map_err(|e| format!("no invite: {e}"))?;
    b.group_accept(&name_a);
    tokio::time::sleep(Duration::from_millis(1500)).await;
    let me = bot.with_model(|m| m.me.id);
    let member = bot
        .with_model(|m| m.spawn_by_name(&name_b).map(|s| s.info.id as u16))
        .ok_or("the group member is not in the zone")?;
    let dummy = walk_to_npc(bot, "Dummy", 10.0).await?;
    let mut has_pet = false;
    let mut segs: Vec<AaSeg> = vec![];
    let len = |c: &Capture| c.lock().unwrap().len();
    let take = |c: &Capture, from: usize| c.lock().unwrap()[from..].to_vec();
    if let Some(spell) = pet {
        let (a0, b0) = (len(&cap), len(&capb));
        bot.target_id(me);
        nap().await;
        bot.cast_spell(spell, u32::from(me), 0);
        tokio::time::sleep(Duration::from_secs(10)).await;
        segs.push(AaSeg {
            name: format!("pet spell {spell}"),
            note: String::new(),
            a: take(&cap, a0),
            b: take(&capb, b0),
        });
        has_pet = true;
    }
    for r in &rows {
        let (tid, who) = aa_target(r, me, dummy, member, has_pet);
        let wait = Duration::from_millis(u64::from(r.cast_ms) + 3000);
        for again in [false, true] {
            // the dummy is the one that gets moved around by nothing: face it every time
            let (dx, dy) = bot.with_model(|m| {
                m.spawns
                    .get(&dummy)
                    .map_or((m.me.x, m.me.y), |s| (s.info.x, s.info.y))
            });
            bot.face(dx, dy);
            bot.target_id(tid);
            nap().await;
            let (a0, b0) = (len(&cap), len(&capb));
            bot.aa_activate(r.rank, u32::from(tid));
            // the second activation is refused at once, or casts again for as long as the spell takes
            tokio::time::sleep(if again {
                Duration::from_millis(u64::from(r.cast_ms) + 1500)
            } else {
                wait
            })
            .await;
            segs.push(AaSeg {
                name: format!("{} {}{}", r.aa, r.name, if again { " (again)" } else { "" }),
                note: format!(
                    "rank {} spell {} target type {} good {} cast {} ms, aimed at {who}",
                    r.rank, r.spell, r.tt, r.good, r.cast_ms
                ),
                a: take(&cap, a0),
                b: take(&capb, b0),
            });
            // a spell that takes long to cast is not cast twice in a row
            if r.cast_ms > 10_000 {
                break;
            }
        }
    }
    *AA_SEGS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner) = segs;
    let _ = b.camp(Duration::from_millis(300)).await;
    Ok(())
}

/// Compare the two runs AA by AA, print the table and fail on a difference.
fn aa_finish(
    cpp: &[AaSeg],
    rust: &[AaSeg],
    rows: &[String],
    errs: (&Option<String>, &Option<String>),
    steps: (&Steps, &Steps),
) {
    eprintln!(
        "diff_cpp aacast: steps C++ {:?} Rust {:?}, errors {:?} / {:?}",
        steps.0, steps.1, errs.0, errs.1
    );
    // an AA and its second activation are one group: when a cast ends is not what is compared, what it did is
    let group = |v: &[AaSeg]| -> Vec<AaSeg> {
        let mut out: Vec<AaSeg> = vec![];
        for s in v {
            let base = s.name.trim_end_matches(" (again)").to_string();
            match out.last_mut() {
                Some(l) if l.name == base => {
                    l.a.extend(s.a.clone());
                    l.b.extend(s.b.clone());
                }
                _ => out.push(AaSeg {
                    name: base,
                    ..s.clone()
                }),
            }
        }
        out
    };
    let (cpp, rust) = (&group(cpp), &group(rust));
    let mut bad = vec![];
    for (i, c) in cpp.iter().enumerate() {
        let Some(r) = rust.get(i) else {
            bad.push(format!("{}: the Rust run has no such step", c.name));
            continue;
        };
        let mut diffs = vec![];
        for (who, ca, ra) in [("caster", &c.a, &r.a), ("member", &c.b, &r.b)] {
            let (va, vb) = (aa_view(ca), aa_view(ra));
            for op in va
                .keys()
                .chain(vb.keys())
                .collect::<std::collections::BTreeSet<_>>()
            {
                let (x, y) = (va.get(op), vb.get(op));
                if x != y {
                    let show = |v: Option<&Vec<String>>| {
                        v.map_or("-".to_string(), |v| {
                            format!(
                                "{} [{}]",
                                v.len(),
                                v.iter()
                                    .take(3)
                                    .map(|h| h.chars().take(160).collect::<String>())
                                    .collect::<Vec<_>>()
                                    .join(" | ")
                            )
                        })
                    };
                    diffs.push(format!("{who} {op}: C++ {} / Rust {}", show(x), show(y)));
                }
            }
        }
        eprintln!(
            "diff_cpp aacast: {} {} -- {}\n    caster C++ {{{}}} Rust {{{}}}\n    member C++ {{{}}} Rust {{{}}}",
            c.name,
            if diffs.is_empty() {
                "SAME"
            } else {
                "DIFFERENT"
            },
            c.note,
            aa_counts(&aa_view(&c.a)),
            aa_counts(&aa_view(&r.a)),
            aa_counts(&aa_view(&c.b)),
            aa_counts(&aa_view(&r.b)),
        );
        for d in &diffs {
            eprintln!("    DIFF {d}");
        }
        if !diffs.is_empty() {
            eprintln!(
                "    SAID C++ caster [{}] Rust caster [{}]",
                aa_notes(&c.a),
                aa_notes(&r.a)
            );
        }
        if !diffs.is_empty() {
            bad.push(c.name.clone());
        }
    }
    if rust.len() != cpp.len() {
        bad.push(format!("steps: C++ {} Rust {}", cpp.len(), rust.len()));
    }
    for r in rows {
        eprintln!("diff_cpp aacast: row difference {r}");
    }
    // the camp at the end can time out with a pet out (not what is compared)
    let fatal = |e: &Option<String>| e.as_ref().is_some_and(|e| !e.starts_with("camp:"));
    assert!(
        !fatal(errs.0) && !fatal(errs.1),
        "scenario failed: {:?} / {:?}",
        errs.0,
        errs.1
    );
    assert!(
        steps
            .0
            .iter()
            .chain(steps.1.iter())
            .all(|(_, e)| e.is_none()),
        "aa steps failed: C++ {:?} Rust {:?}",
        steps.0,
        steps.1
    );
    assert!(bad.is_empty(), "diff_cpp aacast: AAs that differ: {bad:#?}");
}

// ---------------------------------------------------------------------------------------------------------------
// The zone's world state and the non-combat skills (diff_world, DIFF_WORLD.md): `EQBOT_WORLD=1` to run them.

#[test]
fn diff_world_spawns_at_boot() {
    let zv = diff_world::zone_list("qeynos,commons,crushbone,southkarana");
    let zones: Vec<&str> = zv.iter().map(|s| s.as_str()).collect();
    let boots = diff_world::env_num("EQBOT_WORLD_BOOTS", 6) as usize;
    let zv2 = zv.clone();
    let Some(r) = diff_world::play(
        "spawns",
        &zones,
        |_| vec![],
        vec![],
        move |side| diff_world::spawns::drive(side, zv2.clone(), boots),
    ) else {
        return;
    };
    let bad = diff_world::spawns::compare(&r.cpp, &r.rust);
    assert!(bad.is_empty(), "spawns differ: {bad:?}");
}

#[test]
fn diff_world_non_combat_skills() {
    if !diff_world::enabled() {
        return;
    }
    // EQBOT_WORLD_BOTS bots per group and EQBOT_WORLD_SECS seconds of attempts; EQBOT_WORLD_SKILLS=hide,sneak: only those
    let per_group = diff_world::env_num("EQBOT_WORLD_BOTS", 2) as usize;
    let secs = diff_world::env_num("EQBOT_WORLD_SECS", 240);
    let only: Vec<String> = std::env::var("EQBOT_WORLD_SKILLS")
        .map(|v| v.split(',').map(|s| s.trim().to_string()).collect())
        .unwrap_or_default();
    // the plans need the skill caps of the scratch database: read from the source one
    let plans = std::sync::Arc::new(std::sync::Mutex::new(vec![]));
    let (pl_prep, pl_drive) = (plans.clone(), plans.clone());
    let Some(r) = diff_world::play(
        "skills",
        &[],
        move |arena| {
            let dir = std::env::var("EQEMU_SERVER_DIR").unwrap();
            let c = creds(&dir);
            let p = rust_world::run_big_stack({
                let (arena, only) = (arena.clone(), only.clone());
                async move {
                    let pool = pool(&c, &c.db);
                    let mut conn = pool.get_conn().await.unwrap();
                    let caps = diff_world::skills::caps(&mut conn).await;
                    diff_world::skills::plans(&caps, &arena, per_group, &only)
                }
            });
            let q = diff_world::skills::prep(arena, &p);
            *pl_prep.lock().unwrap() = p;
            q
        },
        vec![],
        move |side| {
            let p = pl_drive.lock().unwrap().clone();
            diff_world::skills::drive(side, p, secs)
        },
    ) else {
        return;
    };
    let bad = diff_world::skills::compare(&r.cpp, &r.rust);
    assert!(bad.is_empty(), "skills differ: {bad:#?}");
}

#[test]
fn diff_world_respawn_timers() {
    let (n, secs) = (
        diff_world::env_num("EQBOT_WORLD_KILLS", 100) as usize,
        diff_world::env_num("EQBOT_WORLD_SECS", 420),
    );
    let Some(r) = diff_world::play(
        "respawn",
        &[],
        diff_world::respawn::prep,
        vec![],
        move |side| diff_world::respawn::kills(side, n, secs),
    ) else {
        return;
    };
    let bad = diff_world::respawn::compare(&r.cpp, &r.rust);
    assert!(bad.is_empty(), "respawn timers differ: {bad:#?}");
}

#[test]
fn diff_world_respawn_across_a_zone_restart() {
    let Some(r) = diff_world::play("restart", &[], diff_world::respawn::prep, vec![], |side| {
        diff_world::respawn::restart(side, 60)
    }) else {
        return;
    };
    let bad = diff_world::respawn::compare_restart(&r.cpp, &r.rust);
    assert!(bad.is_empty(), "respawn timers differ: {bad:#?}");
}

#[test]
fn diff_world_zone_time_and_weather() {
    let secs = diff_world::env_num("EQBOT_WORLD_WEATHER_SECS", 330);
    let Some(r) = diff_world::play(
        "clock",
        &[],
        diff_world::clock::prep_weather,
        diff_world::clock::pre_clock(17, 30),
        move |side| diff_world::clock::time_and_weather(side, secs),
    ) else {
        return;
    };
    let bad = diff_world::clock::compare(&r.cpp, &r.rust, 17, 30);
    assert!(bad.is_empty(), "the clock or the weather differs: {bad:#?}");
}

#[test]
fn diff_world_day_and_night_spawn_conditions() {
    let secs = diff_world::env_num("EQBOT_WORLD_SECS", 150);
    let Some(r) = diff_world::play(
        "conditions",
        &["southkarana"],
        |_| vec![],
        diff_world::clock::pre_conditions(),
        move |side| diff_world::clock::conditions(side, secs),
    ) else {
        return;
    };
    let bad = diff_world::clock::compare_conditions(&r.cpp, &r.rust);
    assert!(bad.is_empty(), "spawn conditions differ: {bad:#?}");
}

#[test]
fn diff_world_who_hears_a_failed_feign_death() {
    let n = diff_world::env_num("EQBOT_WORLD_ATTEMPTS", 25) as usize;
    let Some(r) = diff_world::play(
        "audience",
        &[],
        |a| diff_world::arena_head(&a.short),
        vec![],
        move |side| diff_world::audience::run(side, n),
    ) else {
        return;
    };
    let bad = diff_world::audience::compare(&r.cpp, &r.rust);
    assert!(
        bad.is_empty(),
        "who hears a failed feign death differs: {bad:#?}"
    );
}

#[test]
fn diff_world_grids_and_wander_types() {
    let secs = diff_world::env_num("EQBOT_WORLD_SECS", 240);
    let Some(r) = diff_world::play("grids", &[], diff_world::grids::prep, vec![], move |side| {
        diff_world::grids::watch(side, secs)
    }) else {
        return;
    };
    let bad = diff_world::grids::compare(&r.cpp, &r.rust);
    assert!(bad.is_empty(), "grids differ: {bad:#?}");
}

#[test]
fn diff_world_zone_state_is_restored_at_boot() {
    let zv = diff_world::zone_list("qeynos,southkarana");
    let zones: Vec<String> = zv.clone();
    let zones: Vec<&str> = zones.iter().map(|s| s.as_str()).collect();
    let Some(r) = diff_world::play(
        "restore",
        &zones,
        |_| vec![],
        vec![],
        move |side| {
            let zv = zv.clone();
            async move { diff_world::spawns::restore(side, zv).await }
        },
    ) else {
        return;
    };
    let bad = diff_world::spawns::compare_restore(&r.cpp, &r.rust);
    assert!(bad.is_empty(), "zone state differs: {bad:#?}");
}

#[test]
fn the_cpp_logs_are_kept_next_to_the_report() {
    let t = std::env::temp_dir().join(format!("eqbot-keep-logs-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&t);
    std::fs::create_dir_all(t.join("tmp/logs/zone")).unwrap();
    std::fs::create_dir_all(t.join("tmp/shared")).unwrap();
    std::fs::write(t.join("tmp/zone2.log"), "pet line").unwrap();
    std::fs::write(t.join("tmp/logs/zone/zone_1.log"), "file log").unwrap();
    std::fs::write(t.join("tmp/shared/x.log"), "not kept").unwrap();
    std::fs::write(t.join("tmp/world.txt"), "not kept").unwrap();
    keep_cpp_logs(&t.join("tmp"), &t.join("out/report-x.json"), "pzone");
    let mut kept: Vec<String> = std::fs::read_dir(t.join("out/cpp-logs-pzone"))
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    kept.sort();
    assert_eq!(kept, ["logs_zone_zone_1.log", "zone2.log"]);
    let _ = std::fs::remove_dir_all(&t);
}
