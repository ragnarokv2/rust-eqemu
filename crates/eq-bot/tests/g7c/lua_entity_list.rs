//! `EntityList` lookups and the `Corpse` getters of the corpse an NPC leaves (gate G7): a GM bot spawns an NPC
//! type, a player script asks the entity list for the client (by name, entity id, character id and account id) and
//! for the NPC (by type, by entity id, as a mob), counts the lists, then the GM kills the NPC and the script
//! reads the corpse. Runs a real stack (scratch tables); skips without `EQEMU_SERVER_DIR`.

use std::collections::HashMap;
use std::time::Duration;

use crate::common::*;
use mysql_async::prelude::Queryable;

const TYPE: u32 = 1900041;

/// (check expression with `el` the entity list, `me` the client and `n` the spawned NPC, expected text)
const ALIVE: &[(&str, &str)] = &[
    ("el:GetNPCByNPCTypeID(1900041):GetNPCTypeID()", "1900041"),
    ("el:GetMobByNpcTypeID(1900041):GetNPCTypeID()", "1900041"),
    ("tostring(el:IsMobSpawnedByNpcTypeID(1900041))", "true"),
    ("tostring(el:IsMobSpawnedByNpcTypeID(1900042))", "false"),
    ("el:GetNPCByID(n:GetID()):GetNPCTypeID()", "1900041"),
    ("el:GetMob(n:GetID()):GetCleanName()", "Ent Npc"),
    ("el:GetMobID(n:GetID()):GetNPCTypeID()", "1900041"),
    // no client has the world id 99999
    ("tostring(el:GetClientByWID(99999).null)", "true"),
    ("el:RemoveNumbers('a_rat00')", "a_rat"),
    (
        "tostring(el:GetRandomNPC().valid) .. ',' .. tostring(el:GetRandomMob().valid)",
        "true,true",
    ),
    ("el:GetClientByName('Entgm'):GetName()", "Entgm"),
    ("el:GetClientByID(me:GetID()):GetName()", "Entgm"),
    ("el:GetClientByCharID(me:CharacterID()):GetName()", "Entgm"),
    ("el:GetClientByAccID(me:AccountID()):GetName()", "Entgm"),
    ("#el:GetClientList().entries", "1"),
    ("#el:GetShuffledClientList().entries", "1"),
    (
        "el:GetRandomClient(me:GetX(), me:GetY(), me:GetZ(), 100000):GetName()",
        "Entgm",
    ),
    // upstream's GetNPCsByIDs / GetNPCsByExcludedIDs are swapped (the zone keeps that)
    ("#el:GetNPCsByExcludedIDs({1900041}).entries", "1"),
    (
        "tostring(#el:GetNPCsByIDs({1900041}).entries == #el:GetNPCList().entries - 1)",
        "true",
    ),
    ("tostring(#el:GetNPCList().entries >= 1)", "true"),
    // nobody is fighting yet, the client has no corpse, and there is nothing to delete or clear
    ("tostring(el:Fighting(n))", "false"),
    ("tostring(el:Fighting(me))", "false"),
    (
        "tostring(#el:GetCloseMobList(me, 100000).entries >= 1)",
        "true",
    ),
    ("tostring(el:GetCorpseByOwner(me).null)", "true"),
    ("el:DeletePlayerCorpses()", "0"),
    ("select('#', el:ClearClientPetitionQueue())", "0"),
    // MakeNameUnique appends %03d of the first unused number (no mob is named Zorp...); a quest spawn has no
    // spawn group; a client cannot open doors; nobody has the NPC on a hate list to remove or replace
    ("el:MakeNameUnique('Zorp')", "Zorp000"),
    ("tostring(el:GetNPCBySpawnID(0).null)", "true"),
    ("select('#', el:OpenDoorsNear(me))", "0"),
    ("select('#', el:RemoveFromTargets(n, false))", "0"),
    ("select('#', el:ReplaceWithTarget(n, me))", "0"),
    (
        "tostring(#el:GetMobList().entries >= #el:GetNPCList().entries + 1)",
        "true",
    ),
];

/// the corpse of the NPC (same entity id)
const CORPSE: &[(&str, &str)] = &[
    ("tostring(c:IsRezzed())", "false"),
    ("tostring(c:IsEmpty())", "false"),
    ("c:CountItems()", "1"),
    ("tostring(c:HasItem(1425))", "true"),
    ("c:GetItemIDBySlot(c:GetFirstSlotByItemID(1425))", "1425"),
    ("tostring(c:IsLocked())", "false"),
    ("c:GetCharID()", "0"),
    ("tostring(c:GetDecayTime() > 0)", "true"),
    (
        "#el:GetCorpseList().entries >= 1 and 'many' or 'none'",
        "many",
    ),
    (
        "el:GetCorpseByID(c:GetID()):GetID() == c:GetID() and 'same' or 'other'",
        "same",
    ),
    (
        "el:GetCorpseByName(c:GetName()):GetID() == c:GetID() and 'same' or 'other'",
        "same",
    ),
];

#[test]
fn group7c_entity_list_and_corpse() {
    let qdir = std::env::temp_dir().join(format!("eq-bot-quests-{}", std::process::id()));
    let global = qdir.join("quests").join("global");
    std::fs::create_dir_all(&global).unwrap();
    // the NPC carries a ration (an empty NPC corpse decays at once)
    let tweaks = vec![
        "INSERT IGNORE INTO {p}items SELECT * FROM items WHERE id = 1425".to_string(),
        "INSERT INTO {p}loottable (id, name, mincash, maxcash, avgcoin) VALUES (1900041, 'g7c ent loot', 0, 0, 0)".to_string(),
        "INSERT INTO {p}loottable_entries (loottable_id, lootdrop_id, multiplier, droplimit, mindrop, probability) VALUES (1900041, 1900041, 1, 0, 0, 100)".to_string(),
        "INSERT INTO {p}lootdrop (id, name) VALUES (1900041, 'g7c ent drop')".to_string(),
        "INSERT INTO {p}lootdrop_entries (lootdrop_id, item_id, item_charges, equip_item, chance, multiplier) VALUES (1900041, 1425, 1, 0, 100, 1)".to_string(),
        format!(
            "INSERT INTO {{p}}npc_types (id, name, level, race, class, hp, gender, bodytype, loottable_id) VALUES ({TYPE}, 'Ent_Npc', 5, 1, 1, 100, 0, 1, 1900041)"
        ),
    ];
    run_with(tweaks, |st| async move {
        let p = st.prefix.clone();
        let mut script = String::from(
            "local function g(k, f)\n  local ok, v = pcall(f)\n  eq.set_data('g7c:l' .. k, ok and tostring(v) or ('ERR ' .. tostring(v)))\nend\nfunction event_command(e)\n  local el = eq.get_entity_list()\n  local me = e.self\n  local n = el:GetNPCByNPCTypeID(1900041)\n  if e.command == 'g7cla' then\n",
        );
        for (i, (expr, _)) in ALIVE.iter().enumerate() {
            script += &format!("    g('a{i}', function() return {expr} end)\n");
        }
        script += "    el:SignalMobsByNPCID(1900041, 9)\n    el:SignalAllClients(7)\n    el:MessageClose(me, false, 100000, 15, 'g7c-close')\n    el:MessageStatus(0, 0, 15, 'g7c-status')\n    el:ChannelMessage(me, 5, 0, 'g7c-chan')\n    el:FilteredMessageClose(me, false, 100000, 15, 1, 'g7c-fmc')\n    eq.set_data('g7c:donea', '1')\n  elseif e.command == 'g7cld' then\n    eq.set_data('g7c:deleted', tostring(el:DeleteNPCCorpses()))\n  elseif e.command == 'g7cle' then\n    eq.set_data('g7c:gone', tostring(el:GetCorpseByID(tonumber(eq.get_data('g7c_npc'))).null))\n  elseif e.command == 'g7clc' then\n    local c = el:GetCorpseList().entries[1]\n";
        for (i, (expr, _)) in CORPSE.iter().enumerate() {
            script += &format!("    g('c{i}', function() return {expr} end)\n");
        }
        script += "    eq.set_data('g7c:donec', '1')\n  elseif e.command == 'g7clid' then\n    eq.set_data('g7c_npc', tostring(n:GetID()))\n  end\nend\n";
        script = format!(
            "function event_signal(e)\n  eq.set_data('g7c:sig', tostring(e.signal))\nend\n{script}"
        );
        std::fs::write(global.join("global_player.lua"), script).unwrap();
        std::fs::write(
            global.join("global_npc.lua"),
            "function event_signal(e)\n  eq.set_data('g7c:nsig', tostring(e.signal))\nend\n",
        )
        .unwrap();
        eq_bot::time::sleep(Duration::from_millis(3000)).await;
        let mut gm = st.new_gm("entgm", "Entgm").await;
        st.enter(&mut gm, "Entgm").await;
        let known: std::collections::HashSet<u16> =
            gm.with_model(|m| m.spawns.keys().copied().collect());
        gm.say(&format!("#npctypespawn {TYPE}"));
        gm.wait_until(
            |m| m.spawns.keys().any(|k| !known.contains(k)),
            Duration::from_secs(10),
        )
        .await
        .expect("the NPC spawns");
        let npc = gm.with_model(|m| {
            m.spawns
                .keys()
                .copied()
                .find(|k| !known.contains(k))
                .unwrap()
        });
        gm.target_id(npc);
        eq_bot::time::sleep(Duration::from_millis(1500)).await;
        let mut c = st.conn().await;
        let mut have: HashMap<String, String> = HashMap::new();
        gm.say("#g7cla");
        for _ in 0..100 {
            let rows: Vec<(String, String)> = c
                .query(format!(
                    "SELECT `key`, `value` FROM {p}data_buckets WHERE `key` LIKE '%g7c%'"
                ))
                .await
                .unwrap();
            have.extend(
                rows.into_iter()
                    .map(|(k, v)| (k.rsplit("g7c").next().unwrap().to_string(), v)),
            );
            if have.contains_key(":donea") {
                break;
            }
            eq_bot::time::sleep(Duration::from_millis(300)).await;
        }
        assert!(
            have.contains_key(":donea"),
            "the alive round never answered"
        );
        // the corpse: the NPC dies (the corpse keeps its entity id)
        gm.say("#g7clid");
        eq_bot::time::sleep(Duration::from_millis(2500)).await;
        let deaths = gm.op_count(eq_rof2::ops::OP_Death);
        gm.say("#damage 99999");
        assert!(
            gm.wait_op(eq_rof2::ops::OP_Death, deaths, Duration::from_secs(10))
                .await,
            "the NPC dies"
        );
        eq_bot::time::sleep(Duration::from_millis(1500)).await;
        gm.say("#g7clc");
        for _ in 0..100 {
            let rows: Vec<(String, String)> = c
                .query(format!(
                    "SELECT `key`, `value` FROM {p}data_buckets WHERE `key` LIKE '%g7c%'"
                ))
                .await
                .unwrap();
            have.extend(
                rows.into_iter()
                    .map(|(k, v)| (k.rsplit("g7c").next().unwrap().to_string(), v)),
            );
            if have.contains_key(":donec") {
                break;
            }
            eq_bot::time::sleep(Duration::from_millis(300)).await;
        }
        assert!(
            have.contains_key(":donec"),
            "the corpse round never answered"
        );
        // the corpse list drops the NPC corpses: DeleteNPCCorpses counts the one, and it is gone a round later
        gm.say("#g7cld");
        eq_bot::time::sleep(Duration::from_millis(3000)).await;
        gm.say("#g7cle");
        for _ in 0..100 {
            let rows: Vec<(String, String)> = c
                .query(format!(
                    "SELECT `key`, `value` FROM {p}data_buckets WHERE `key` LIKE '%g7c%'"
                ))
                .await
                .unwrap();
            have.extend(
                rows.into_iter()
                    .map(|(k, v)| (k.rsplit("g7c").next().unwrap().to_string(), v)),
            );
            if have.contains_key(":gone") {
                break;
            }
            eq_bot::time::sleep(Duration::from_millis(300)).await;
        }
        let mut bad = Vec::new();
        // SignalAllClients reached the client's event_signal, SignalMobsByNPCID the NPC's
        for (k, want) in [
            (":sig", "7"),
            (":nsig", "9"),
            (":deleted", "1"),
            (":gone", "true"),
        ] {
            let got = have.get(k).cloned().unwrap_or_default();
            if got != want {
                bad.push(format!("{k}: want {want:?} got {got:?}"));
            }
        }
        // MessageClose reached the sender (skip_sender false) and MessageStatus every client of status 0 and up: both are
        // special messages (colour 15), not channel chat
        // ChannelMessage (OOC) reaches every client, the sender included; FilteredMessageClose is a special message too
        if !gm.with_model(|m| {
            m.chat
                .iter()
                .any(|x| x.text == "g7c-chan" && x.sender == "Entgm" && x.channel == 5)
        }) {
            bad.push("the client never got the OOC line g7c-chan".to_string());
        }
        for line in ["g7c-close", "g7c-status", "g7c-fmc"] {
            if !gm.with_model(|m| m.texts.iter().any(|x| x.contains(line))) {
                bad.push(format!("the client never got the line {line:?}"));
            }
        }
        for (i, (expr, want)) in ALIVE.iter().enumerate() {
            let got = have.get(&format!(":la{i}")).cloned().unwrap_or_default();
            if got != *want {
                bad.push(format!("{expr}: want {want:?} got {got:?}"));
            }
        }
        for (i, (expr, want)) in CORPSE.iter().enumerate() {
            let got = have.get(&format!(":lc{i}")).cloned().unwrap_or_default();
            if got != *want {
                bad.push(format!("corpse {expr}: want {want:?} got {got:?}"));
            }
        }
        assert!(bad.is_empty(), "{} wrong: {:#?}", bad.len(), bad);
        let _ = std::fs::remove_file(global.join("global_player.lua"));
        let _ = std::fs::remove_file(global.join("global_npc.lua"));
    });
}
