//! The SQL each method sends, rendered as the C++ would build it for the same entity.
//! Expected strings are written out from the C++ base repositories
//! (common/repositories/base/base_<table>_repository.h + Strings::Escape + std::to_string).

use eq_db_repos::Repo;
use eq_db_repos::tables::base_data::BaseData;
use eq_db_repos::tables::chatchannels::Chatchannels;
use eq_db_repos::tables::group_leaders::GroupLeaders;
use eq_db_repos::tables::mail::Mail;
use eq_db_repos::tables::player_event_logs::PlayerEventLogs;
use eq_db_repos::tables::rule_values::RuleValues;

fn chan(id: i32, name: &str) -> Chatchannels {
    Chatchannels {
        id,
        name: name.into(),
        owner: "Bob".into(),
        ..Default::default()
    }
}

/// auto_increment int key: UpdateOne leaves the key column out of SET.
#[test]
fn chatchannels_auto_increment_key() {
    let r = Repo::<Chatchannels>::new();
    let e = chan(7, "O'Brien");
    assert_eq!(
        r.find_one_sql(7),
        "SELECT id, name, owner, password, minstatus FROM chatchannels WHERE id = 7 LIMIT 1"
    );
    assert_eq!(r.delete_one_sql(7), "DELETE FROM chatchannels WHERE id = 7");
    assert_eq!(
        r.update_one_stmt(&e).to_cpp_text(),
        r"UPDATE chatchannels SET name = 'O\'Brien', owner = 'Bob', password = '', minstatus = 0 WHERE id = 7"
    );
    assert_eq!(
        r.insert_one_stmt(&e).to_cpp_text(),
        r"INSERT INTO chatchannels (id, name, owner, password, minstatus)  VALUES (7,'O\'Brien','Bob','',0)"
    );
    assert_eq!(
        r.insert_many_stmt(&[e.clone(), chan(8, "x")]).to_cpp_text(),
        r"INSERT INTO chatchannels (id, name, owner, password, minstatus)  VALUES (7,'O\'Brien','Bob','',0),(8,'x','Bob','',0)"
    );
    assert_eq!(
        r.replace_one_stmt(&e).to_cpp_text(),
        r"REPLACE INTO chatchannels (id, name, owner, password, minstatus)  VALUES (7,'O\'Brien','Bob','',0)"
    );
    assert_eq!(
        r.replace_many_stmt(&[chan(1, "a"), chan(2, "b")])
            .to_cpp_text(),
        "REPLACE INTO chatchannels (id, name, owner, password, minstatus)  VALUES (1,'a','Bob','',0),(2,'b','Bob','',0)"
    );
    assert_eq!(
        r.all_sql(),
        "SELECT id, name, owner, password, minstatus FROM chatchannels"
    );
    assert_eq!(
        r.get_where_sql("owner = 'Bob'"),
        "SELECT id, name, owner, password, minstatus FROM chatchannels WHERE owner = 'Bob'"
    );
    assert_eq!(
        r.delete_where_sql("owner = 'Bob'"),
        "DELETE FROM chatchannels WHERE owner = 'Bob'"
    );
    assert_eq!(r.truncate_sql(), "TRUNCATE TABLE chatchannels");
    assert_eq!(
        r.max_id_sql(),
        "SELECT COALESCE(MAX(id), 0) FROM chatchannels"
    );
    assert_eq!(r.count_sql(""), "SELECT COUNT(*) FROM chatchannels ");
    assert_eq!(
        r.count_sql("minstatus > 0"),
        "SELECT COUNT(*) FROM chatchannels WHERE minstatus > 0"
    );
    // values are bound, not inlined
    assert_eq!(
        r.update_one_stmt(&e).sql,
        "UPDATE chatchannels SET name = ?, owner = ?, password = ?, minstatus = ? WHERE id = ?"
    );
    assert_eq!(r.get_entity(&[chan(1, "a"), chan(2, "b")], 2).name, "b");
    assert_eq!(r.get_entity(&[chan(1, "a")], 9), Chatchannels::default());
}

/// No generated table has a string key: the generator (C++ and Rust) takes the first integer
/// PRI column, so rule_values (PRIMARY KEY ruleset_id, rule_name) is keyed on ruleset_id alone,
/// and UpdateOne/DeleteOne touch every rule of that ruleset, exactly as in the C++.
#[test]
fn rule_values_composite_string_key_uses_int_part() {
    let r = Repo::<RuleValues>::new();
    let e = RuleValues {
        ruleset_id: 1,
        rule_name: "World:X".into(),
        rule_value: "true".into(),
        notes: String::new(),
    };
    assert_eq!(r.primary_key(), "ruleset_id");
    assert_eq!(
        r.find_one_sql(1),
        "SELECT ruleset_id, rule_name, rule_value, notes FROM rule_values WHERE ruleset_id = 1 LIMIT 1"
    );
    assert_eq!(
        r.update_one_stmt(&e).to_cpp_text(),
        "UPDATE rule_values SET ruleset_id = 1, rule_name = 'World:X', rule_value = 'true', notes = '' WHERE ruleset_id = 1"
    );
    assert_eq!(
        r.delete_one_sql(1),
        "DELETE FROM rule_values WHERE ruleset_id = 1"
    );
}

/// float (%f), text with quotes, datetime (FROM_UNIXTIME / null, UNIX_TIMESTAMP on select), blob.
#[test]
fn player_event_logs_float_text_datetime_and_blob() {
    let r = Repo::<PlayerEventLogs>::new();
    let e = PlayerEventLogs {
        id: 0,
        account_id: 5,
        character_id: 6,
        zone_id: 1,
        instance_id: 0,
        x: 1.25,
        y: -2.5,
        z: 3.0,
        heading: 128.0,
        event_type_id: 27,
        event_type_name: "Trade".into(),
        event_data: r#"{"character_1_id":1}"#.into(),
        etl_table_id: 50,
        created_at: 1_700_000_000,
    };
    let blank = PlayerEventLogs {
        event_type_id: 9999,
        created_at: 0,
        ..Default::default()
    };
    assert_eq!(
        r.base_select(),
        "SELECT id, account_id, character_id, zone_id, instance_id, x, y, z, heading, event_type_id, event_type_name, \
         event_data, etl_table_id, UNIX_TIMESTAMP(created_at) FROM player_event_logs"
    );
    // same text as rust-queryserv's C++-pinned test (src/events.rs)
    assert_eq!(
        r.insert_many_stmt(&[e.clone(), blank]).to_cpp_text(),
        r#"INSERT INTO player_event_logs (id, account_id, character_id, zone_id, instance_id, x, y, z, heading, event_type_id, event_type_name, event_data, etl_table_id, created_at)  VALUES (0,5,6,1,0,1.250000,-2.500000,3.000000,128.000000,27,'Trade','{\"character_1_id\":1}',50,FROM_UNIXTIME(1700000000)),(0,0,0,0,0,0.000000,0.000000,0.000000,0.000000,9999,'','',0,FROM_UNIXTIME(null))"#
    );
    assert_eq!(
        r.update_one_stmt(&e).to_cpp_text(),
        r#"UPDATE player_event_logs SET account_id = 5, character_id = 6, zone_id = 1, instance_id = 0, x = 1.250000, y = -2.500000, z = 3.000000, heading = 128.000000, event_type_id = 27, event_type_name = 'Trade', event_data = '{\"character_1_id\":1}', etl_table_id = 50, created_at = FROM_UNIXTIME(1700000000) WHERE id = 0"#
    );

    let g = Repo::<GroupLeaders>::new();
    let l = GroupLeaders {
        gid: 3,
        leadername: "Al".into(),
        leadershipaa: b"AB".to_vec(),
        ..Default::default()
    };
    assert_eq!(
        g.insert_one_stmt(&l).to_cpp_text(),
        "INSERT INTO group_leaders (gid, leadername, marknpc, leadershipaa, maintank, assist, puller, mentoree, mentor_percent)  \
         VALUES (3,'Al','','AB','','','','',0)"
    );
}

/// Reserved words: the C++ backticks its own list (`class`, `rank`, ...) - matched exactly. It
/// does not backtick MariaDB reserved words such as mail.from/to, so its mail SQL is a syntax
/// error; the Rust backticks those (the only deliberate text difference).
#[test]
fn reserved_word_columns() {
    let b = Repo::<BaseData>::new();
    assert_eq!(
        b.base_select(),
        "SELECT level, `class`, hp, mana, end, hp_regen, end_regen, hp_fac, mana_fac, end_fac FROM base_data"
    );
    let e = BaseData {
        level: 60,
        class_: 1,
        hp: 1.5,
        ..Default::default()
    };
    assert_eq!(
        b.update_one_stmt(&e).to_cpp_text(),
        "UPDATE base_data SET level = 60, `class` = 1, hp = 1.500000, mana = 0.000000, end = 0.000000, hp_regen = 0.000000, \
         end_regen = 0.000000, hp_fac = 0.000000, mana_fac = 0.000000, end_fac = 0.000000 WHERE level = 60"
    );

    let m = Repo::<Mail>::new();
    let mail = Mail {
        msgid: 1,
        charid: 2,
        timestamp: 3,
        from: "Al".into(),
        subject: "hi".into(),
        body: "b".into(),
        to: "Bob".into(),
        status: 1,
    };
    let cpp = "INSERT INTO mail (msgid, charid, timestamp, from, subject, body, to, status)  VALUES (1,2,3,'Al','hi','b','Bob',1)";
    let rust = m.insert_one_stmt(&mail).to_cpp_text();
    assert_eq!(
        rust,
        "INSERT INTO mail (msgid, charid, timestamp, `from`, subject, body, `to`, status)  VALUES (1,2,3,'Al','hi','b','Bob',1)"
    );
    assert_eq!(rust.replace("`from`", "from").replace("`to`", "to"), cpp);
}

#[test]
fn new_entity_defaults() {
    let e = Repo::<PlayerEventLogs>::new().new_entity();
    assert_eq!((e.id, e.x, e.created_at), (0, 0.0, 0));
    // NewEntity sets `updated_at = std::time(nullptr)` where the column defaults to current_timestamp()
    let a = Repo::<eq_db_repos::tables::login_accounts::LoginAccounts>::new().new_entity();
    assert!((a.updated_at - eq_db_repos::now()).abs() < 5 && a.created_at == 0);
}

/// SQL of the ported extensions, as the C++ hand-written repositories build it.
#[test]
fn extension_sql() {
    use eq_db_repos::ext::login::{LoginAccountContext, LoginWorldContext};
    use eq_db_repos::tables::{account::Account, items::Items, login_accounts::LoginAccounts};
    use eq_db_repos::tables::{login_world_servers::LoginWorldServers, spells_new::SpellsNew};

    let la = Repo::<LoginAccounts>::new();
    assert_eq!(
        la.get_free_id_sql("local"),
        "SELECT IFNULL(MAX(id), 0) + 1 FROM login_accounts WHERE source_loginserver = 'local'"
    );
    let c = LoginAccountContext {
        username: "o'b".into(),
        email: "e".into(),
        login_account_id: 5,
        ..Default::default()
    };
    assert_eq!(
        Repo::<LoginAccounts>::account_from_context_where(&c),
        r"account_name = 'o\'b' AND source_loginserver = 'local' AND account_email = 'e' AND id = 5 LIMIT 1"
    );
    let w = LoginWorldContext {
        long_name: "L".into(),
        short_name: "S".into(),
        admin_id: 3,
    };
    assert_eq!(
        Repo::<LoginWorldServers>::world_context_where(&w),
        "short_name = 'S' AND long_name = 'L' AND login_server_admin_id = 3 LIMIT 1"
    );
    assert_eq!(
        Repo::<Account>::new().account_status_sql(5),
        "SELECT `status`, TIMESTAMPDIFF(SECOND, NOW(), `suspendeduntil`) FROM `account` WHERE `id` = 5"
    );
    assert_eq!(
        Repo::<Items>::new().item_ids_by_search_sql("sword", 5),
        "SELECT `id` FROM items WHERE LOWER(`name`) LIKE '%%sword%%' ORDER BY id ASC LIMIT 5"
    );
    let rv = Repo::<RuleValues>::new();
    assert_eq!(
        rv.inject_rules_sql(&[(1, "A:B".into(), "true".into(), "n".into())]),
        "REPLACE INTO rule_values (`ruleset_id`, `rule_name`, `rule_value`, `notes`) VALUES ('1','A:B','true','n')"
    );
    assert_eq!(
        rv.delete_orphaned_rules_sql(&["A".into(), "B".into()]),
        "DELETE FROM rule_values WHERE rule_name IN ('A','B')"
    );
    let sp = Repo::<SpellsNew>::new().spell_file_sql();
    assert!(
        sp.starts_with("SELECT CONCAT_WS('^', id, name, ")
            && sp.ends_with(" FROM spells_new ORDER BY id ASC"),
        "{sp}"
    );
}
