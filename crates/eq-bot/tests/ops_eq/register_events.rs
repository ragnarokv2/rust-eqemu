//! `eq.register_npc_event` / `unregister_npc_event`, `register_player_event` / `unregister_player_event` and
//! `register_spell_event` / `unregister_spell_event` against `register_event` / `unregister_event`
//! (zone/lua_general.cpp): a function registered under a name for an event of an NPC type (package `npc_<id>`), of
//! every player (`player`) or of a spell (`spell_<id>`) runs next to the scripts, one function per name and event,
//! and `unregister_*` takes away the one of that name only. A signal is the trigger of the NPC and player ones
//! (`eq.signal(npc_type, n)`, `Client:Signal(n)`), the effect of a spell cast on the player the spell one
//! (`eq.self_cast`). Runs a real stack; skips without `EQEMU_SERVER_DIR`.

use crate::common::*;
use crate::harness::run_phased;
use crate::npc_harness::{npc_type_sql, phase, run_npc};

const OWNER: u32 = 1900241;
const BUFF: u32 = 40;

/// `register_event` only takes a name whose encounter is loaded: make the (empty) encounter scripts
fn encounter_files(names: &[&str]) {
    let dir = std::env::temp_dir()
        .join(format!("eq-bot-quests-{}", std::process::id()))
        .join("quests")
        .join("global")
        .join("encounters");
    std::fs::create_dir_all(&dir).unwrap();
    for n in names {
        std::fs::write(dir.join(format!("{n}.lua")), "-- nothing to do\n").unwrap();
    }
}

#[test]
fn npc_and_player_signal_events_can_be_registered_and_unregistered() {
    let tweaks = vec![npc_type_sql(OWNER, "Oeregister", "", "")];
    run_with(tweaks, |st| async move {
        encounter_files(&["oe_enc", "oe_two"]);
        let gm = "eq.get_entity_list():GetClientByName('Regmgm')";
        let phases = vec![
            phase(
                &[
                    "eq.load_encounter('oe_enc')",
                    "eq.load_encounter('oe_two')",
                    &format!(
                        "eq.register_npc_event('oe_enc', Event.signal, {OWNER}, function(e) eq.set_data('oe:sig1', 'npc ' .. tostring(e.signal)) end)"
                    ),
                    "eq.register_player_event('oe_enc', Event.signal, function(e) eq.set_data('oe:sig2', 'player ' .. tostring(e.signal)) end)",
                    // a second name for the same event keeps both
                    &format!(
                        "eq.register_npc_event('oe_two', Event.signal, {OWNER}, function(e) eq.set_data('oe:sig3', 'two ' .. tostring(e.signal)) end)"
                    ),
                ],
                &[],
            ),
            phase(
                &[
                    &format!("eq.signal({OWNER}, 7)"),
                    &format!("{gm}:Signal(8)"),
                ],
                &[
                    ("eq.get_data('oe:sig1')", "npc 7"),
                    ("eq.get_data('oe:sig2')", "player 8"),
                    ("eq.get_data('oe:sig3')", "two 7"),
                ],
            ),
            // taking one name away leaves the other; the player one goes too
            phase(
                &[
                    &format!("eq.unregister_npc_event('oe_enc', Event.signal, {OWNER})"),
                    "eq.unregister_player_event('oe_enc', Event.signal)",
                    &format!("eq.signal({OWNER}, 9)"),
                    &format!("{gm}:Signal(10)"),
                ],
                &[],
            ),
            phase(
                &[],
                &[
                    ("eq.get_data('oe:sig1')", "npc 7"),
                    ("eq.get_data('oe:sig2')", "player 8"),
                    ("eq.get_data('oe:sig3')", "two 9"),
                ],
            ),
        ];
        run_npc(&st, "Regmgm", &[OWNER], OWNER, &phases).await;
    });
}

#[test]
fn spell_effect_events_can_be_registered_and_unregistered() {
    let tweaks = vec![format!(
        "INSERT IGNORE INTO {{p}}spells_new SELECT * FROM spells_new WHERE id IN ({BUFF}, 278)"
    )];
    run_with(tweaks, |st| async move {
        encounter_files(&["oe_a", "oe_b"]);
        let setup = [
            "eq.load_encounter('oe_a')",
            "eq.load_encounter('oe_b')",
            &format!(
                "eq.register_spell_event('oe_a', Event.spell_effect, {BUFF}, function(e) eq.set_data('oe:spa', 'a ' .. tostring(e.spell:ID())) end)"
            ) as &str,
            &format!(
                "eq.register_spell_event('oe_b', Event.spell_effect, {BUFF}, function(e) eq.set_data('oe:spb', 'b ' .. tostring(e.spell:ID())) end)"
            ),
            &format!("eq.unregister_spell_event('oe_b', Event.spell_effect, {BUFF})"),
            &format!("eq.self_cast({BUFF})"),
        ];
        let cases = vec![
            ("eq.get_data('oe:spa')".to_string(), format!("a {BUFF}")),
            ("eq.get_data('oe:spb')".to_string(), String::new()),
        ];
        run_phased(&st, "Spellreg", "", &setup, &cases).await;
    });
}

/// `eq.load_encounter_with_data`, `eq.unload_encounter_with_data` and `eq.get_encounter` against `lua_get_encounter`
/// (`QuestManager::GetEncounter`: the name of the encounter whose script is running, "" elsewhere) and the load and
/// unload events (`handle_encounter_load` / `_unload`: `e.data` is the text the call gave).
#[test]
fn encounter_data_reaches_the_load_and_unload_events() {
    let dir = std::env::temp_dir()
        .join(format!("eq-bot-quests-{}", std::process::id()))
        .join("quests")
        .join("global")
        .join("encounters");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("oe_data.lua"),
        "function event_encounter_load(e)\n  eq.set_data('oe:encl', eq.get_encounter() .. '|' .. tostring(e.data))\nend\nfunction event_encounter_unload(e)\n  eq.set_data('oe:encu', eq.get_encounter() .. '|' .. tostring(e.data))\nend\n",
    )
    .unwrap();
    run_with(vec![], |st| async move {
        let setup = [
            "eq.load_encounter_with_data('oe_data', 'hello')",
            "eq.unload_encounter_with_data('oe_data', 'bye')",
        ];
        let cases = vec![
            ("eq.get_data('oe:encl')".to_string(), "oe_data|hello".into()),
            ("eq.get_data('oe:encu')".to_string(), "oe_data|bye".into()),
            // from a player script no encounter is running
            ("'[' .. eq.get_encounter() .. ']'".to_string(), "[]".into()),
        ];
        run_phased(&st, "Encdata", "", &setup, &cases).await;
    });
}
