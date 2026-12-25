//! Tests: database, buckets, globals and rules.

use super::*;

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
