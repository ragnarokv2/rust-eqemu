//! The expedition lockout functions of `eq` on a character (`DynamicZone::AddCharacterLockout`,
//! `GetCharacterLockouts`, `RemoveCharacterLockouts`, `AddClientsLockout`, zone/lua_general.cpp): added with a
//! generated or given uuid, read back as `{remaining, uuid}` tables by expedition and event, listed by character
//! and by expedition name, added to every client, and removed one event, one expedition and all at a time. A
//! lockout that does not exist reads as an empty table. Runs a real stack; skips without `EQEMU_SERVER_DIR`.

use crate::common::*;
use crate::harness::run_phased;

#[test]
fn expedition_lockouts_add_read_and_remove() {
    run_with(vec![], |st| async move {
        let setup = [
            "local c = e.self:CharacterID()",
            "eq.add_expedition_lockout_by_char_id(c, 'Exp One', 'Evt A', 3600)",
            "eq.add_expedition_lockout_by_char_id(c, 'Exp One', 'Evt B', 7200, 'uuid-b')",
            "eq.add_expedition_lockout_by_char_id(c, 'Exp Two', 'Evt C', 600)",
            "eq.add_expedition_lockout_all_clients('Exp All', 'Evt Z', 900)",
        ];
        let c = "e.self:CharacterID()";
        let cases: Vec<(String, String)> = [
            (format!("(function() local t = eq.get_expedition_lockout_by_char_id({c}, 'Exp One', 'Evt A') return t.remaining > 3500 and t.remaining <= 3600 and #t.uuid > 0 end)()"), "true"),
            (format!("(function() local t = eq.get_expedition_lockout_by_char_id({c}, 'Exp One', 'Evt B') return t.uuid .. ':' .. tostring(t.remaining > 7100 and t.remaining <= 7200) end)()"), "uuid-b:true"),
            (format!("next(eq.get_expedition_lockout_by_char_id({c}, 'Exp One', 'Evt C')) == nil"), "true"),
            (format!("next(eq.get_expedition_lockout_by_char_id({c}, 'No Exp', 'Evt A')) == nil"), "true"),
            (format!("(function() local t = eq.get_expedition_lockouts_by_char_id({c}) local n = 0 for _ in pairs(t) do n = n + 1 end return n .. ':' .. tostring(t['Exp One']['Evt A'].remaining > 3500) .. ':' .. tostring(t['Exp Two']['Evt C'].remaining > 500) end)()"), "3:true:true"),
            (format!("(function() local t = eq.get_expedition_lockouts_by_char_id({c}, 'Exp One') local n = 0 for _ in pairs(t) do n = n + 1 end return n .. ':' .. tostring(t['Evt B'] ~= nil) .. ':' .. tostring(t['Evt C'] == nil) end)()"), "2:true:true"),
            // add_expedition_lockout_all_clients reached the connected player
            (format!("eq.get_expedition_lockout_by_char_id({c}, 'Exp All', 'Evt Z').remaining > 800"), "true"),
        ]
        .into_iter()
        .map(|(e, w)| (e, w.to_string()))
        .collect();
        run_phased(&st, "Lockoutone", "", &setup, &cases).await;
    });
}

#[test]
fn expedition_lockouts_remove_an_event_and_an_expedition() {
    run_with(vec![], |st| async move {
        let c = "e.self:CharacterID()";
        // removals (applied when the calling event ends, so read in the next one): one event of an expedition, a
        // whole expedition, and everything
        let setup = [
            "local c = e.self:CharacterID()",
            "eq.add_expedition_lockout_by_char_id(c, 'Exp One', 'Evt A', 3600)",
            "eq.add_expedition_lockout_by_char_id(c, 'Exp One', 'Evt B', 7200, 'uuid-b')",
            "eq.add_expedition_lockout_by_char_id(c, 'Exp Two', 'Evt C', 600)",
            "eq.add_expedition_lockout_by_char_id(c, 'Exp Three', 'Evt D', 600)",
            "eq.remove_expedition_lockout_by_char_id(c, 'Exp One', 'Evt A')",
            "eq.remove_all_expedition_lockouts_by_char_id(c, 'Exp Two')",
        ];
        let cases: Vec<(String, String)> = [
            (format!("next(eq.get_expedition_lockout_by_char_id({c}, 'Exp One', 'Evt A')) == nil"), "true"),
            (format!("eq.get_expedition_lockout_by_char_id({c}, 'Exp One', 'Evt B').uuid"), "uuid-b"),
            (format!("next(eq.get_expedition_lockouts_by_char_id({c}, 'Exp Two')) == nil"), "true"),
            (format!("eq.get_expedition_lockout_by_char_id({c}, 'Exp Three', 'Evt D').remaining > 500"), "true"),
        ]
        .into_iter()
        .map(|(e, w)| (e, w.to_string()))
        .collect();
        run_phased(&st, "Lockouttwo", "", &setup, &cases).await;
    });
}

#[test]
fn expedition_lockouts_remove_everything() {
    run_with(vec![], |st| async move {
        let c = "e.self:CharacterID()";
        let setup = [
            "local c = e.self:CharacterID()",
            "eq.add_expedition_lockout_by_char_id(c, 'Exp One', 'Evt A', 3600)",
            "eq.add_expedition_lockout_by_char_id(c, 'Exp Two', 'Evt C', 600)",
            "eq.remove_all_expedition_lockouts_by_char_id(c)",
        ];
        let cases: Vec<(String, String)> = vec![(
            format!("next(eq.get_expedition_lockouts_by_char_id({c})) == nil"),
            "true".to_string(),
        )];
        run_phased(&st, "Lockoutthree", "", &setup, &cases).await;
    });
}
