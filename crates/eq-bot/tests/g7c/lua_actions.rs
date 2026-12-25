//! Actions a quest uses all the time, checked by what the player sees and what the database keeps (gate G7):
//! an NPC says, shouts and emotes (the chat lines the client gets), `MovePC` puts the client at a point of the
//! zone, `RewardFaction` leaves a faction value, `SetHP` sets an NPC's hit points, `Signal` and `eq.signal` reach
//! the NPC's script, and `Depop` removes the NPC from the zone. A GM bot spawns the NPC; a player script does the
//! work on commands the bot says. Runs a real stack (scratch tables); skips without `EQEMU_SERVER_DIR`.

use std::collections::HashMap;
use std::time::Duration;

use crate::common::*;
use mysql_async::prelude::Queryable;

const TYPE: u32 = 1900051;
const FACTION: u32 = 9301;

const NPC_SCRIPT: &str = r#"
function event_signal(e) eq.set_data("g7c:sig" .. e.signal, "1") end
"#;

#[test]
fn group7c_quest_actions_seen_by_the_player() {
    let qdir = std::env::temp_dir().join(format!("eq-bot-quests-{}", std::process::id()));
    let global = qdir.join("quests").join("global");
    std::fs::create_dir_all(&global).unwrap();
    let tweaks = vec![
        format!(
            "INSERT INTO {{p}}npc_types (id, name, level, race, class, hp, gender, bodytype) VALUES ({TYPE}, 'Act_Npc', 5, 1, 1, 100, 0, 1)"
        ),
        format!(
            "INSERT INTO {{p}}faction_list (id, name, base) VALUES ({FACTION}, 'G7c Faction', 0)"
        ),
        // a faction's personal range (the zone clamps a change to it)
        format!(
            "INSERT INTO {{p}}faction_base_data (client_faction_id, min, max) VALUES ({FACTION}, -2000, 2000)"
        ),
    ];
    run_with(tweaks, |st| async move {
        let p = st.prefix.clone();
        std::fs::write(global.join("global_npc.lua"), NPC_SCRIPT).unwrap();
        let mut gm = st.new_gm("actgm", "Actgm").await;
        let zid: u32 = {
            let mut c = st.conn().await;
            c.query_first(format!(
                "SELECT zone_id FROM {p}character_data WHERE name = 'Actgm'"
            ))
            .await
            .unwrap()
            .unwrap()
        };
        let (x, y, z) = (200.0f32, 150.0f32, 3.0f32);
        let script = format!(
            "local function g(k, f)\n  local ok, v = pcall(f)\n  eq.set_data('g7c:a' .. k, ok and tostring(v) or ('ERR ' .. tostring(v)))\nend\nfunction event_command(e)\n  local el = eq.get_entity_list()\n  local me = e.self\n  local n = el:GetNPCByNPCTypeID({TYPE})\n  if e.command == 'g7cas1' then\n    n:Say('g7c-say')\n    n:Shout('g7c-shout')\n    n:Emote('g7c-emote')\n    n:Signal(7)\n    eq.signal({TYPE}, 8)\n    me:RewardFaction({FACTION}, 100)\n    me:MovePC({zid}, {x}, {y}, {z}, 0)\n    n:SetHP(10)\n  elseif e.command == 'g7cas2' then\n    g('hp', function() return n:GetHP() end)\n    g('fac', function() return me:GetCharacterFactionLevel({FACTION}) end)\n    eq.set_data('g7c:done2', '1')\n  elseif e.command == 'g7cas3' then\n    n:Depop()\n  end\nend\n"
        );
        std::fs::write(global.join("global_player.lua"), script).unwrap();
        eq_bot::time::sleep(Duration::from_millis(3000)).await;
        st.enter(&mut gm, "Actgm").await;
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
        eq_bot::time::sleep(Duration::from_millis(1500)).await;
        // a GM's personal faction never changes (the zone keeps that rule): a plain player does the work
        let mut player = st.new_character("fennoba", "Fennoba").await;
        st.enter(&mut player, "Fennoba").await;
        player
            .wait_until(|m| m.spawns.contains_key(&npc), Duration::from_secs(10))
            .await
            .expect("the player sees the NPC");
        player.say("#g7cas1");
        eq_bot::time::sleep(Duration::from_millis(4000)).await;
        // Mob::Say / Shout / Emote are string messages (GENERIC_SAY 1032, GENERIC_SHOUT 1034, GENERIC_EMOTE 1036)
        let ids = player.with_model(|m| m.messages.clone());
        for (what, id) in [("Say", 1032u32), ("Shout", 1034), ("Emote", 1036)] {
            assert!(ids.contains(&id), "no message {id} for NPC:{what}: {ids:?}");
        }
        let (mx, my) = player.with_model(|m| (m.me.x, m.me.y));
        assert!(
            (mx - x).abs() < 5.0 && (my - y).abs() < 5.0,
            "MovePC left the client at ({mx}, {my}), wanted ({x}, {y})"
        );

        player.say("#g7cas2");
        let mut c = st.conn().await;
        let mut have: HashMap<String, String> = HashMap::new();
        for _ in 0..100 {
            let rows: Vec<(String, String)> = c
                .query(format!(
                    "SELECT `key`, `value` FROM {p}data_buckets WHERE `key` LIKE '%g7c:%'"
                ))
                .await
                .unwrap();
            have = rows
                .into_iter()
                .map(|(k, v)| (k.rsplit("g7c:").next().unwrap().to_string(), v))
                .collect();
            if have.contains_key("done2") {
                break;
            }
            eq_bot::time::sleep(Duration::from_millis(300)).await;
        }
        assert!(have.contains_key("done2"), "round 2 never answered");
        // SetHP(10), then the NPC regenerates a point or two before the script reads it
        let hp: i64 = have.get("ahp").and_then(|v| v.parse().ok()).unwrap_or(-1);
        assert!((10..=13).contains(&hp), "SetHP: {have:?}");
        assert_eq!(
            have.get("sig7").map(String::as_str),
            Some("1"),
            "NPC:Signal: {have:?}"
        );
        assert_eq!(
            have.get("sig8").map(String::as_str),
            Some("1"),
            "eq.signal: {have:?}"
        );
        let rows: Vec<(u32, u32, i64)> = c
            .query(format!(
                "SELECT char_id, faction_id, current_value FROM {p}faction_values"
            ))
            .await
            .unwrap();
        assert!(
            rows.iter().any(|r| r.1 == FACTION && r.2 == 100),
            "RewardFaction left no faction row of 100: {rows:?} (Lua answers {have:?})"
        );
        assert_eq!(
            have.get("afac").map(String::as_str),
            Some("100"),
            "GetCharacterFactionLevel: {rows:?}"
        );

        player.say("#g7cas3");
        player
            .wait_until(|m| !m.spawns.contains_key(&npc), Duration::from_secs(10))
            .await
            .expect("Depop removes the NPC");
        let _ = std::fs::remove_file(global.join("global_player.lua"));
        let _ = std::fs::remove_file(global.join("global_npc.lua"));
    });
}
