//! `Buff` (lua_buff.cpp, gate G7) and the buff calls of `Mob`: a player script casts a rune spell of the real
//! `spells_new` table on itself (`SpellFinished`), finds the slot (`GetBuffs`, `FindBuff`, `FindBuffBySlot`) and
//! reads every getter of that `Buff`; the scenario compares the answers with the spell row and the caster (the
//! spell id, the caster's name, id and level, a rune of the spell's strength, the ticks left within the spell's
//! duration), then fades the buff (`BuffFadeBySpellID`) and checks the slot is empty. Runs a real stack (scratch
//! tables); skips without `EQEMU_SERVER_DIR`.

use std::collections::HashMap;
use std::time::Duration;

use crate::common::*;
use mysql_async::prelude::Queryable;

/// A rune spell with one effect, then any rune spell with a duration
const PICKS: &[&str] = &[
    "effectid1 = 55 AND effectid2 = 254 AND targettype IN (5, 6) AND goodEffect = 1 AND LEAST(classes1, classes2, classes3, classes4, classes5, classes6, classes7, classes8, classes9, classes10, classes11, classes12, classes13, classes14, classes15, classes16) <= 50 AND buffduration >= 50 AND buffdurationformula > 0 AND formula1 = 100 AND effect_base_value1 > 0 AND numhits = 0",
    "effectid1 = 55 AND effectid2 = 254 AND targettype IN (5, 6) AND goodEffect = 1 AND LEAST(classes1, classes2, classes3, classes4, classes5, classes6, classes7, classes8, classes9, classes10, classes11, classes12, classes13, classes14, classes15, classes16) <= 50 AND buffduration >= 50 AND buffdurationformula > 0 AND effect_base_value1 > 0",
    "effectid1 = 55 AND targettype IN (5, 6) AND goodEffect = 1 AND LEAST(classes1, classes2, classes3, classes4, classes5, classes6, classes7, classes8, classes9, classes10, classes11, classes12, classes13, classes14, classes15, classes16) <= 50 AND buffduration >= 50 AND buffdurationformula > 0 AND effect_base_value1 > 0",
];

#[test]
fn group7c_buff_getters() {
    let qdir = std::env::temp_dir().join(format!("eq-bot-quests-{}", std::process::id()));
    let global = qdir.join("quests").join("global");
    std::fs::create_dir_all(&global).unwrap();
    let tweaks: Vec<String> = PICKS
        .iter()
        .map(|w| {
            format!(
                "INSERT IGNORE INTO {{p}}spells_new SELECT * FROM spells_new WHERE id = (SELECT MIN(id) FROM (SELECT id FROM spells_new WHERE id < 30000 AND {w}) t)"
            )
        })
        .collect();
    run_with(tweaks, |st| async move {
        let p = st.prefix.clone();
        let mut c = st.conn().await;
        let mut pick = None;
        for w in PICKS {
            let row: Option<(u32, i64, i64, i64)> = c
                .query_first(format!(
                    "SELECT id, buffduration, numhits, formula1 FROM {p}spells_new WHERE id < 30000 AND {w} ORDER BY id LIMIT 1"
                ))
                .await
                .unwrap();
            if row.is_some() {
                pick = row;
                break;
            }
        }
        let (spell, duration, numhits, _) = pick.expect("a rune spell in the table");
        let base: i64 = c
            .query_first::<String, _>(format!(
                "SELECT CAST(effect_base_value1 AS CHAR) FROM {p}spells_new WHERE id = {spell}"
            ))
            .await
            .unwrap()
            .unwrap()
            .parse()
            .unwrap();
        // the getters, each as the call `b:Name()` (the ledger names a method by its `:Name` in the source)
        let getters: String = [
            ":GetSpellID",
            ":GetCasterName",
            ":GetCasterID",
            ":GetCasterLevel",
            ":GetTicsRemaining",
            ":GetNumberOfHits",
            ":GetMeleeRune",
            ":GetMagicRune",
            ":GetDOTRune",
            ":GetCounters",
            ":GetCastOnX",
            ":GetCastOnY",
            ":GetCastOnZ",
            ":GetExtraDIChance",
            ":GetInstrumentModifier",
            ":GetRootBreakChance",
            ":GetVirusSpreadTime",
            ":IsCasterClient",
            ":IsPersistentBuff",
            ":SendsClientUpdate",
        ]
        .iter()
        .map(|n| format!("    rec('b{}', function() return b{n}() end)\n", &n[1..]))
        .collect();
        let script = format!(
            r#"local function rec(k, f)
  local ok, v = pcall(f)
  eq.set_data('g7c:n' .. k, ok and tostring(v) or ('ERR ' .. tostring(v)))
end
function event_command(e)
  local me = e.self
  if e.command == 'g7cbf1' then
    rec('sf', function() return me:SpellFinished({spell}, me) end)
  elseif e.command == 'g7cbf2' then
    local slot = -1
    local b
    for i, x in ipairs(me:GetBuffs()) do
      if x:GetSpellID() == {spell} then slot = i - 1 b = x end
    end
    rec('slot', function() return slot >= 0 end)
    rec('all', function() local t = {{}} for i, x in ipairs(me:GetBuffs()) do if x:GetSpellID() ~= 65535 and x:GetSpellID() ~= 0 then t[#t + 1] = x:GetSpellID() end end return table.concat(t, ',') end)
    rec('find', function() return tostring(me:FindBuff({spell})) .. ',' .. tostring(me:FindBuff({spell}, me:GetID())) .. ',' .. tostring(me:FindBuff({spell}, 1)) end)
    rec('bySlot', function() return me:FindBuffBySlot(slot) end)
    rec('empty', function() return me:FindBuffBySlot(-1) .. ',' .. me:FindBuffBySlot(200) end)
    rec('valid', function() return tostring(b.valid) .. ',' .. tostring(b.null) end)
{getters}    rec('myid', function() return me:GetID() end)
  elseif e.command == 'g7cbf3' then
    me:BuffFadeBySpellID({spell})
  elseif e.command == 'g7cbf4' then
    rec('gone', function() return tostring(me:FindBuff({spell})) end)
  end
  eq.set_data('g7c:done' .. e.command, '1')
end
"#
        );
        std::fs::write(global.join("global_player.lua"), script).unwrap();
        eq_bot::time::sleep(Duration::from_millis(3000)).await;
        let mut bot = st.new_character("buffbot", "Buffbot").await;
        c.query_drop(format!(
            "UPDATE {p}character_data SET level = 20 WHERE name = 'Buffbot'"
        ))
        .await
        .unwrap();
        st.enter(&mut bot, "Buffbot").await;
        let mut have: HashMap<String, String> = HashMap::new();
        for (cmd, wait) in [
            ("#g7cbf1", 3000u64),
            ("#g7cbf2", 0),
            ("#g7cbf3", 3000),
            ("#g7cbf4", 0),
        ] {
            bot.say(cmd);
            if wait > 0 {
                eq_bot::time::sleep(Duration::from_millis(wait)).await;
                continue;
            }
            let key = format!("done{}", &cmd[1..]);
            for _ in 0..100 {
                let rows: Vec<(String, String)> = c
                    .query(format!(
                        "SELECT `key`, `value` FROM {p}data_buckets WHERE `key` LIKE '%g7c:%'"
                    ))
                    .await
                    .unwrap();
                have.extend(
                    rows.into_iter()
                        .map(|(k, v)| (k.rsplit("g7c:").next().unwrap().to_string(), v)),
                );
                if have.contains_key(&key) {
                    break;
                }
                eq_bot::time::sleep(Duration::from_millis(300)).await;
            }
            assert!(have.contains_key(&key), "{key} never answered");
        }
        let a = |k: &str| have.get(&format!("n{k}")).cloned().unwrap_or_default();
        let myid = a("myid");
        eprintln!("buffs the bot holds: {:?}", a("all"));
        let mut bad: Vec<String> = Vec::new();
        let want: Vec<(&str, String)> = vec![
            ("sf", "true".into()),
            ("slot", "true".into()),
            ("find", "true,true,false".into()),
            ("bySlot", spell.to_string()),
            ("empty", "0,0".into()),
            ("valid", "true,false".into()),
            ("bGetSpellID", spell.to_string()),
            ("bGetCasterName", "Buffbot".into()),
            ("bGetCasterID", myid.clone()),
            ("bGetCasterLevel", "20".into()),
            ("bGetNumberOfHits", numhits.to_string()),
            ("bGetMagicRune", "0".into()),
            ("bGetDOTRune", "0".into()),
            ("bGetCounters", "0".into()),
            ("bGetCastOnX", "0".into()),
            ("bGetCastOnY", "0".into()),
            ("bGetCastOnZ", "0".into()),
            ("bGetExtraDIChance", "0".into()),
            ("bGetRootBreakChance", "0".into()),
            ("bGetVirusSpreadTime", "0".into()),
            ("bIsCasterClient", "true".into()),
            ("bIsPersistentBuff", "false".into()),
            ("bSendsClientUpdate", "false".into()),
            ("bGetInstrumentModifier", "10".into()),
            ("gone", "false".into()),
        ];
        for (k, w) in want {
            if a(k) != w {
                bad.push(format!("{k}: want {w:?} got {:?}", a(k)));
            }
        }
        // the ticks left are within the spell's duration; the rune is the spell's (formula 100 is the base value)
        match a("bGetTicsRemaining").parse::<i64>() {
            Ok(t) if (1..=duration).contains(&t) => {}
            _ => bad.push(format!(
                "GetTicsRemaining: want 1..={duration} got {:?}",
                a("bGetTicsRemaining")
            )),
        }
        match a("bGetMeleeRune").parse::<i64>() {
            Ok(r) if r > 0 && r <= base.max(1) * 100 => {}
            _ => bad.push(format!(
                "GetMeleeRune: want a rune of the spell (base {base}) got {:?}",
                a("bGetMeleeRune")
            )),
        }
        assert!(bad.is_empty(), "{} wrong: {:#?}", bad.len(), bad);
        let _ = std::fs::remove_file(global.join("global_player.lua"));
    });
}
