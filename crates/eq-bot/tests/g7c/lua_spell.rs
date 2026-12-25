//! The `Spell` getters of lua_spell.cpp (gate G7): a player script calls `eq.get_spell(id)` for a few spells of
//! the real table (chosen by what they have: components, a buff duration, an area, hits) and each getter on
//! them; the scenario compares the answers with the spell's row in `spells_new`. The getters that take an
//! effect slot or index are called for each, counted from 0. Runs a real stack (scratch tables); skips without
//! `EQEMU_SERVER_DIR`.

use std::collections::HashMap;
use std::time::Duration;

use crate::common::*;
use mysql_async::prelude::Queryable;

/// The getters, as `:Name`.
const GETTERS: &[&str] = &[
    ":AEDuration",
    ":AEMaxTargets",
    ":Activated",
    ":AllowRest",
    ":AoeRange",
    ":Base",
    ":Base2",
    ":BaseDiff",
    ":BonusHate",
    ":BuffDuration",
    ":BuffdurationFormula",
    ":CanMGB",
    ":CastOnOther",
    ":CastOnYou",
    ":CastRestriction",
    ":CastingAnim",
    ":ComponentCounts",
    ":Components",
    ":Deities",
    ":DescNum",
    ":DirectionalEnd",
    ":DirectionalStart",
    ":DisallowSit",
    ":DispelFlag",
    ":EffectDescNum",
    ":EffectID",
    ":EndurCost",
    ":EndurTimerIndex",
    ":EndurUpkeep",
    ":EnvironmentType",
    ":Formula",
    ":GoodEffect",
    ":HateAdded",
    ":InCombat",
    ":Max",
    ":MaxDist",
    ":MaxDistMod",
    ":MaxResist",
    ":MaxTargets",
    ":MinDist",
    ":MinDistMod",
    ":MinRange",
    ":MinResist",
    ":NimbusEffect",
    ":NoexpendReagent",
    ":NumHits",
    ":OtherCasts",
    ":OutOfCombat",
    ":PVPDuration",
    ":PVPDurationCap",
    ":PVPResistBase",
    ":PVPResistCalc",
    ":PVPResistCap",
    ":PersistDeath",
    ":PowerfulFlag",
    ":Player1",
    ":PushBack",
    ":PushUp",
    ":Rank",
    ":RecastTime",
    ":RecourseLink",
    ":RecoveryTime",
    ":ResistDiff",
    ":ResistType",
    ":ShortBuffBox",
    ":Skill",
    ":SpellAffectIndex",
    ":SpellCategory",
    ":SpellFades",
    ":SpellGroup",
    ":TargetType",
    ":TeleportZone",
    ":TimeOfDay",
    ":Uninterruptable",
    ":ViralTargets",
    ":ViralTimer",
    ":YouCast",
    ":ZoneType",
];

/// The getters that take an index (counted from 0) and the column stem and count of what they read
const INDEXED: &[(&str, &str, usize)] = &[
    ("Base", "effect_base_value", 12),
    ("Base2", "effect_limit_value", 12),
    ("Max", "max", 12),
    ("Formula", "formula", 12),
    ("EffectID", "effectid", 12),
    ("Components", "components", 4),
    ("ComponentCounts", "component_counts", 4),
    ("Deities", "deities", 16),
    ("NoexpendReagent", "noexpendreagent", 4),
];

/// What picks the spells: a predicate on `spells_new`
const PICKS: &[&str] = &[
    "components1 > 0 AND component_counts1 > 0 AND mana > 0 AND cast_time > 0 AND recast_time > 0 AND `range` > 0",
    "buffduration > 0 AND buffdurationformula > 0 AND effectid2 != 254 AND effectid3 != 254 AND max1 > 0",
    "aoerange > 0 AND resisttype > 0 AND pushback > 0 AND maxtargets > 0",
    "numhits > 0 AND numhitstype > 0",
    "viral_targets > 0 AND viral_timer > 0",
    "pvp_duration > 0 AND pvp_duration_cap > 0",
];

fn column(columns: &[String], name: &str) -> Option<String> {
    let norm = |s: &str| s.replace('_', "").to_lowercase();
    // `DispelFlag` is the column `nodispell`; the directional spells and the powerful flag are the cone angles (columns 194, 195) and column 209
    // of the row (the dump names them `field194` ...)
    let name = match name {
        "DispelFlag" => "nodispell",
        "DirectionalStart" => "ConeStartAngle",
        "DirectionalEnd" => "ConeStopAngle",
        "PowerfulFlag" => "field209",
        name => name,
    };
    columns
        .iter()
        .find(|c| **c == name.to_lowercase())
        .or_else(|| columns.iter().find(|c| norm(c) == norm(name)))
        .cloned()
}

#[test]
fn group7c_spell_getters() {
    let qdir = std::env::temp_dir().join(format!("eq-bot-quests-{}", std::process::id()));
    let global = qdir.join("quests").join("global");
    std::fs::create_dir_all(&global).unwrap();
    let tweaks: Vec<String> = PICKS
        .iter()
        .map(|w| {
            format!(
                "INSERT IGNORE INTO {{p}}spells_new SELECT * FROM spells_new WHERE id = (SELECT MIN(id) FROM (SELECT id FROM spells_new WHERE id < 40000 AND {w}) t)"
            )
        })
        .collect();
    run_with(tweaks, |st| async move {
        let p = st.prefix.clone();
        let mut c = st.conn().await;
        let mut ids = Vec::new();
        for w in PICKS {
            let id: Option<u32> = c
                .query_first(format!(
                    "SELECT MIN(id) FROM {p}spells_new WHERE id < 40000 AND {w}"
                ))
                .await
                .unwrap()
                .flatten();
            // a pick the table has no row for is left out
            ids.extend(id);
        }
        assert!(
            ids.len() >= 3,
            "the table has too few of the picked spells: {ids:?}"
        );
        let columns: Vec<String> = c
            .query(format!("SELECT COLUMN_NAME FROM information_schema.COLUMNS WHERE TABLE_SCHEMA = DATABASE() AND TABLE_NAME = '{p}spells_new'"))
            .await
            .unwrap();
        let columns: Vec<String> = columns.into_iter().map(|c| c.to_lowercase()).collect();
        let mut bot = st.new_character("spellbot", "Spellbot").await;
        let mut script = String::from(
            "local function g(k, f)\n  local ok, v = pcall(f)\n  eq.set_data('g7c:s' .. k, ok and tostring(v) or ('ERR ' .. tostring(v)))\nend\nfunction event_command(e)\n  if e.command == 'g7css' then\n",
        );
        for (k, id) in ids.iter().enumerate() {
            script += &format!("    local sp{k} = eq.get_spell({id})\n");
            for (i, n) in GETTERS.iter().enumerate() {
                let m = &n[1..];
                let call = match INDEXED.iter().find(|x| x.0 == m) {
                    Some((_, _, count)) => (0..*count)
                        .map(|s| format!("sp{k}:{m}({s})"))
                        .collect::<Vec<_>>()
                        .join(" .. ',' .. "),
                    None => format!("sp{k}:{m}()"),
                };
                script += &format!("    g('{k}_{i}', function() return {call} end)\n");
            }
        }
        script += "    eq.set_data('g7c:done', '1')\n  end\nend\n";
        std::fs::write(global.join("global_player.lua"), script).unwrap();
        eq_bot::time::sleep(Duration::from_millis(3000)).await;
        st.enter(&mut bot, "Spellbot").await;
        bot.say("#g7css");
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
            eq_bot::time::sleep(Duration::from_millis(300)).await;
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
        for (k, id) in ids.iter().enumerate() {
            for (i, n) in GETTERS.iter().enumerate() {
                let m = &n[1..];
                let got = have.get(&format!("s{k}_{i}")).cloned().unwrap_or_default();
                let cols: Vec<Option<String>> = match INDEXED.iter().find(|x| x.0 == m) {
                    Some((_, stem, count)) => {
                        (1..=*count).map(|s| Some(format!("{stem}{s}"))).collect()
                    }
                    None => vec![column(&columns, m)],
                };
                let mut want = Vec::new();
                for col in &cols {
                    let Some(col) = col else {
                        want.push("<no column>".to_string());
                        continue;
                    };
                    let v: Option<Option<String>> = c
                        .query_first(format!(
                            "SELECT CAST(`{col}` AS CHAR) FROM {p}spells_new WHERE id = {id}"
                        ))
                        .await
                        .unwrap();
                    want.push(v.flatten().unwrap_or_default());
                }
                let mut want = want.join(",");
                // the flags the Lua binding answers as booleans (a column of -1 is true)
                if ["CanMGB", "Uninterruptable"].contains(&m) {
                    want = (want != "0" && !want.is_empty()).to_string();
                }
                let same = got.split(',').map(norm).collect::<Vec<_>>()
                    == want.split(',').map(norm).collect::<Vec<_>>();
                if !same {
                    bad.push(format!("spell {id} {m}: want {want:?} got {got:?}"));
                }
            }
        }
        assert!(
            bad.is_empty(),
            "{} wrong: {:#?}",
            bad.len(),
            &bad[..bad.len().min(150)]
        );
        let _ = std::fs::remove_file(global.join("global_player.lua"));
    });
}
