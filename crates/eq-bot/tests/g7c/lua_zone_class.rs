//! The `Zones` getters of lua_zone.cpp (gate G7), called on `eq.get_zone()` by a player script: the answers are
//! compared with the `zone` table row of the zone the character is in (`ZoneStore` columns), the zone's own
//! facts (no map, no weather, not a city ...), and what the variable and experience modifier setters leave.
//! Runs a real stack (scratch tables); skips without `EQEMU_SERVER_DIR`.

use std::collections::HashMap;
use std::time::Duration;

use crate::common::*;
use mysql_async::prelude::Queryable;

/// (call on the zone, column of the `zone` row that holds the answer)
const COLUMN: &[(&str, &str)] = &[
    ("z:BuffTimersSuspended()", "suspendbuffs"),
    ("z:BypassesExpansionCheck()", "bypass_expansion_check"),
    ("z:CanBind()", "canbind"),
    ("z:CanCastOutdoor()", "castoutdoor"),
    ("z:CanDoCombat()", "cancombat"),
    ("z:CanLevitate()", "canlevitate"),
    ("z:GetContentFlags()", "content_flags"),
    ("z:GetContentFlagsDisabled()", "content_flags_disabled"),
    ("z:GetExpansion()", "expansion"),
    ("z:GetExperienceMultiplier()", "zone_exp_multiplier"),
    ("z:GetFastRegenEndurance()", "fast_regen_endurance"),
    ("z:GetFastRegenHP()", "fast_regen_hp"),
    ("z:GetFastRegenMana()", "fast_regen_mana"),
    ("z:GetFileName()", "file_name"),
    ("z:GetFlagNeeded()", "flag_needed"),
    ("z:GetFogBlue(0)", "fog_blue"),
    ("z:GetFogGreen(0)", "fog_green"),
    ("z:GetFogRed(0)", "fog_red"),
    ("z:GetFogMaximumClip(0)", "fog_maxclip"),
    ("z:GetFogMinimumClip(0)", "fog_minclip"),
    ("z:GetFogDensity()", "fog_density"),
    ("z:GetGravity()", "gravity"),
    ("z:GetInstanceType()", "insttype"),
    ("z:GetLavaDamage()", "lava_damage"),
    ("z:GetLongName()", "long_name"),
    ("z:GetMaxClients()", "maxclients"),
    ("z:GetMaximumClip()", "maxclip"),
    ("z:GetMaximumExpansion()", "max_expansion"),
    ("z:GetMaximumLevel()", "max_level"),
    ("z:GetMinimumClip()", "minclip"),
    ("z:GetMinimumExpansion()", "min_expansion"),
    ("z:GetMinimumLavaDamage()", "min_lava_damage"),
    ("z:GetMinimumLevel()", "min_level"),
    ("z:GetMinimumStatus()", "min_status"),
    ("z:GetNPCMaximumAggroDistance()", "npc_max_aggro_dist"),
    ("z:GetNote()", "note"),
    ("z:GetPEQZone()", "peqzone"),
    ("z:GetRuleSet()", "ruleset"),
    ("z:GetSafeHeading()", "safe_heading"),
    ("z:GetSafeX()", "safe_x"),
    ("z:GetSafeY()", "safe_y"),
    ("z:GetSafeZ()", "safe_z"),
    ("z:GetSecondsBeforeIdle()", "seconds_before_idle"),
    ("z:GetShortName()", "short_name"),
    ("z:GetShutdownDelay()", "shutdowndelay"),
    ("z:GetSky()", "sky"),
    ("z:GetSkyLock()", "skylock"),
    ("z:GetTimeType()", "time_type"),
    ("z:GetTimeZone()", "timezone"),
    ("z:GetUnderworld()", "underworld"),
    (
        "z:GetUnderworldTeleportIndex()",
        "underworld_teleport_index",
    ),
    ("z:GetWalkSpeed()", "walkspeed"),
    ("z:GetZoneID()", "zoneidnumber"),
    ("z:GetZoneType()", "ztype"),
    ("z:GetZoneZType()", "ztype"),
    ("z:IsHotzone()", "hotzone"),
    ("z:IsIdleWhenEmpty()", "idle_when_empty"),
    ("z:GetRainChance(1)", "rain_chance1"),
    ("z:GetRainDuration(1)", "rain_duration1"),
    ("z:GetSnowChance(1)", "snow_chance1"),
    ("z:GetSnowDuration(1)", "snow_duration1"),
];

/// Answers that do not come from the row: (call, expected text)
const FIXED: &[(&str, &str)] = &[
    ("z:HasMap()", "false"),
    ("z:HasWaterMap()", "false"),
    ("z:IsPVPZone()", "false"),
    ("z:IsRaining()", "false"),
    ("z:IsSnowing()", "false"),
    ("z:IsUCSServerAvailable()", "false"),
    ("z:GetInstanceVersion()", "0"),
    ("z:VariableExists('g7c_none')", "false"),
];

/// Round 1 sets, round 2 reads: (statements, check, expected)
const ROUND: &[(&str, &str, &str)] = &[
    (
        "z:SetVariable('g7c_v', 'zv')",
        "tostring(z:VariableExists('g7c_v')) .. ',' .. z:GetVariable('g7c_v')",
        "true,zv",
    ),
    (
        "z:SetEXPModifier(e.self, 1.5); z:SetAAEXPModifier(e.self, 2.5)",
        "z:GetEXPModifier(e.self) .. ',' .. z:GetAAEXPModifier(e.self)",
        "1.5,2.5",
    ),
    (
        "z:SetEXPModifierByCharacterID(999999, 3.5); z:SetAAEXPModifierByCharacterID(999999, 4.5)",
        "z:GetEXPModifierByCharacterID(999999) .. ',' .. z:GetAAEXPModifierByCharacterID(999999)",
        "3.5,4.5",
    ),
];

#[test]
fn group7c_zone_class_getters() {
    let qdir = std::env::temp_dir().join(format!("eq-bot-quests-{}", std::process::id()));
    let global = qdir.join("quests").join("global");
    std::fs::create_dir_all(&global).unwrap();
    run(|st| async move {
        let p = st.prefix.clone();
        let mut bot = st.new_character("zonebot", "Zonebot").await;
        let mut c = st.conn().await;
        let zid: u32 = c
            .query_first(format!(
                "SELECT zone_id FROM {p}character_data WHERE name = 'Zonebot'"
            ))
            .await
            .unwrap()
            .unwrap();
        let mut cases: Vec<(String, String)> = Vec::new();
        for (call, col) in COLUMN {
            let v: Option<Option<String>> = c
                .query_first(format!(
                    "SELECT CAST({col} AS CHAR) FROM zone WHERE zoneidnumber = {zid} AND version = 0"
                ))
                .await
                .unwrap();
            let mut v = v.flatten().unwrap_or_default();
            // the predicates answer true for any non-zero column (`canbind` is 2 for a zone with a bind point)
            let name = &call["z:".len()..];
            if ["Can", "Is", "Has", "Bypasses", "BuffTimers"]
                .iter()
                .any(|p| name.starts_with(p))
            {
                v = (v != "0" && !v.is_empty()).to_string();
            }
            // Zone::GetFileName: the zone's short name when the row has none
            if name == "GetFileName()" && v.is_empty() {
                v = c
                    .query_first(format!(
                        "SELECT short_name FROM zone WHERE zoneidnumber = {zid} AND version = 0"
                    ))
                    .await
                    .unwrap()
                    .unwrap();
            }
            cases.push((call.to_string(), v));
        }
        for (call, want) in FIXED {
            cases.push((call.to_string(), want.to_string()));
        }
        let blocked: u32 = c
            .query_first(format!(
                "SELECT COUNT(*) FROM {p}blocked_spells WHERE zoneid = {zid}"
            ))
            .await
            .unwrap()
            .unwrap();
        cases.push(("z:GetZoneTotalBlockedSpells()".into(), blocked.to_string()));

        let mut script = String::from(
            "local function g(k, f)\n  local ok, v = pcall(f)\n  eq.set_data('g7c:z' .. k, ok and tostring(v) or ('ERR ' .. tostring(v)))\nend\nlocal function r(k, f)\n  local ok, v = pcall(f)\n  if not ok then eq.set_data('g7c:ze' .. k, tostring(v)) end\nend\nfunction event_command(e)\n  local z = eq.get_zone()\n  if e.command == 'g7czs' then\n",
        );
        for (i, (setup, _, _)) in ROUND.iter().enumerate() {
            script += &format!("    r({i}, function() {setup} end)\n");
        }
        script += "  elseif e.command == 'g7czg' then\n";
        for (i, (call, _)) in cases.iter().enumerate() {
            script += &format!("    g('a{i}', function() return {call} end)\n");
        }
        for (i, (_, check, _)) in ROUND.iter().enumerate() {
            script += &format!("    g('b{i}', function() return {check} end)\n");
        }
        script += "    eq.set_data('g7c:done', '1')\n  end\nend\n";
        std::fs::write(global.join("global_player.lua"), script).unwrap();
        tokio::time::sleep(Duration::from_millis(3000)).await;
        st.enter(&mut bot, "Zonebot").await;
        bot.say("#g7czs");
        tokio::time::sleep(Duration::from_millis(3000)).await;
        bot.say("#g7czg");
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
            if have.contains_key("done") {
                break;
            }
            tokio::time::sleep(Duration::from_millis(300)).await;
        }
        assert!(have.contains_key("done"), "the script never finished");
        let norm = |s: &str| -> String {
            let s = match s {
                "true" => "1",
                "false" => "0",
                s => s,
            };
            match s.parse::<f64>() {
                Ok(f) => format!("{f:.3}"),
                Err(_) => s.to_string(),
            }
        };
        let mut bad = Vec::new();
        for (i, (call, want)) in cases.iter().enumerate() {
            let got = have.get(&format!("za{i}")).cloned().unwrap_or_default();
            if norm(&got) != norm(want) {
                bad.push(format!("{call}: want {want:?} got {got:?}"));
            }
        }
        for (i, (setup, check, want)) in ROUND.iter().enumerate() {
            let got = have.get(&format!("zb{i}")).cloned().unwrap_or_default();
            let same = got.split(',').map(norm).collect::<Vec<_>>()
                == want.split(',').map(norm).collect::<Vec<_>>();
            if !same {
                let err = have.get(&format!("zee{i}")).cloned().unwrap_or_default();
                bad.push(format!(
                    "{setup} => {check}: want {want:?} got {got:?} {err}"
                ));
            }
        }
        assert!(
            bad.is_empty(),
            "{} wrong: {:#?}",
            bad.len(),
            &bad[..bad.len().min(80)]
        );
        let _ = std::fs::remove_file(global.join("global_player.lua"));
    });
}
