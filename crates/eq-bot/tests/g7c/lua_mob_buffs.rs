//! The buff calls of `Mob` that take buffs off (gate G7): a player script casts a rune spell of the real
//! `spells_new` table on itself, calls one of the fades (`BuffFadeBySlot`, `BuffFadeByEffect`, `BuffFadeAll`,
//! `BuffFadeBeneficial`, `BuffFadeDetrimental`, `BuffFadeSongs`, `BuffFadeNonPersistDeath`,
//! `BuffFadeDetrimentalByCaster`) and reads a round later whether the buff is still there; `GetBuffSlotFromType`
//! finds the rune by its effect and `SetBuffDuration` changes the ticks left. A rune is a beneficial buff of effect
//! 55 that is no song and survives no death. Runs a real stack (scratch tables); skips without `EQEMU_SERVER_DIR`.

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

/// (statement, does the buff stay): each case casts the rune, calls the statement and reads a round later
const FADES: &[(&str, bool)] = &[
    ("me:BuffFadeBySlot(slot)", false),
    ("me:BuffFadeByEffect(55)", false),
    ("me:BuffFadeByEffect(1)", true),
    ("me:BuffFadeAll()", false),
    ("me:BuffFadeBeneficial()", false),
    ("me:BuffFadeDetrimental()", true),
    ("me:BuffFadeSongs()", true),
    ("me:BuffFadeNonPersistDeath()", false),
    ("me:BuffFadeDetrimentalByCaster(me)", true),
];

#[test]
fn group7c_mob_buff_fades() {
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
        let mut spell = None;
        for w in PICKS {
            spell = c
                .query_first::<u32, _>(format!(
                    "SELECT id FROM {p}spells_new WHERE id < 30000 AND {w} ORDER BY id LIMIT 1"
                ))
                .await
                .unwrap();
            if spell.is_some() {
                break;
            }
        }
        let spell = spell.expect("a rune spell in the table");
        let mut script = format!(
            r#"local function rec(k, f)
  local ok, v = pcall(f)
  eq.set_data('g7c:n' .. k, ok and tostring(v) or ('ERR ' .. tostring(v)))
end
local function slot_of(me)
  for i, x in ipairs(me:GetBuffs()) do
    if x:GetSpellID() == {spell} then return i - 1 end
  end
  return -1
end
function event_command(e)
  local me = e.self
  local slot = slot_of(me)
  if e.command == 'g7cbx0' then
    me:SpellFinished({spell}, me)
  elseif e.command == 'g7cbx1' then
    rec('type', function() return me:GetBuffSlotFromType(55) .. ',' .. slot .. ',' .. me:GetBuffSlotFromType(1) end)
    me:SetBuffDuration({spell}, 7)
  elseif e.command == 'g7cbx2' then
    rec('dur', function() return me:GetBuffs()[slot + 1]:GetTicsRemaining() end)
"#
        );
        for (i, (stmt, _)) in FADES.iter().enumerate() {
            script += &format!(
                "  elseif e.command == 'g7cbf{i}' then\n    {stmt}\n  elseif e.command == 'g7cbr{i}' then\n    rec('f{i}', function() return tostring(me:FindBuff({spell})) end)\n"
            );
        }
        script += "  end\n  eq.set_data('g7c:done' .. e.command, '1')\nend\n";
        std::fs::write(global.join("global_player.lua"), script).unwrap();
        eq_bot::time::sleep(Duration::from_millis(3000)).await;
        let mut bot = st.new_character("buffxbot", "Buffxbot").await;
        c.query_drop(format!(
            "UPDATE {p}character_data SET level = 20 WHERE name = 'Buffxbot'"
        ))
        .await
        .unwrap();
        st.enter(&mut bot, "Buffxbot").await;
        let mut have: HashMap<String, String> = HashMap::new();
        let ask = |cmd: String| {
            bot.say(&format!("#{cmd}"));
            cmd
        };
        let mut cmds: Vec<(String, bool)> = vec![
            ("g7cbx0".into(), false),
            ("g7cbx1".into(), true),
            ("g7cbx2".into(), true),
        ];
        for i in 0..FADES.len() {
            cmds.push(("g7cbx0".into(), false));
            cmds.push((format!("g7cbf{i}"), false));
            cmds.push((format!("g7cbr{i}"), true));
        }
        for (cmd, read) in cmds {
            let key = format!("done{}", ask(cmd));
            eq_bot::time::sleep(Duration::from_millis(if read { 300 } else { 2500 })).await;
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
        let mut bad: Vec<String> = Vec::new();
        // the rune sits in the slot the buff list shows; effect 1 is on no buff; the ticks left are what was set
        let ty = a("type");
        let parts: Vec<&str> = ty.split(',').collect();
        if parts.len() != 3 || parts[0] != parts[1] || parts[0] == "-1" || parts[2] != "-1" {
            bad.push(format!("GetBuffSlotFromType: {ty:?}"));
        }
        if a("dur") != "7" {
            bad.push(format!("SetBuffDuration(7): ticks {:?}", a("dur")));
        }
        for (i, (stmt, stays)) in FADES.iter().enumerate() {
            if a(&format!("f{i}")) != stays.to_string() {
                bad.push(format!(
                    "{stmt}: the buff should {} got {:?}",
                    if *stays { "stay" } else { "go" },
                    a(&format!("f{i}"))
                ));
            }
        }
        assert!(bad.is_empty(), "{} wrong: {:#?}", bad.len(), bad);
        let _ = std::fs::remove_file(global.join("global_player.lua"));
    });
}
