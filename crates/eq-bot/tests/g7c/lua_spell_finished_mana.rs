//! `Mob:SpellFinished(spell, target, slot, mana_used)` of an NPC caster (lua_mob.cpp:955, `Mob::SpellFinished`
//! spells.cpp:2753): the cast takes `mana_used` from the NPC's current mana, never more than it has, and not for the
//! item slot (22) the short form uses. Runs a real stack; skips without `EQEMU_SERVER_DIR`.

use std::time::Duration;

use crate::common::*;
use mysql_async::prelude::Queryable;

const GIVER: u32 = 1900321;

// quest actions apply after the event, so each call (`g7sf<n>`) and each read (`g7sfr<n>`) is a round of its own
const NPC: &str = "local steps = {\n\
  function(e) e.self:SetMana(100) end,\n\
  function(e) e.self:SpellFinished(200, e.self) end,\n\
  function(e) e.self:SpellFinished(200, e.self, 22, 40) end,\n\
  function(e) e.self:SpellFinished(200, e.self, 20, 40) end,\n\
  function(e) e.self:SpellFinished(200, e.self, 20, 40) end,\n\
  function(e) e.self:SpellFinished(200, e.self, 20, 40) end,\n\
}\n\
function event_say(e)\n\
  local r = e.message:match('^g7sfr(%d+)$')\n\
  if r then eq.set_data('g7c:sfr' .. r, tostring(e.self:GetMana())) return end\n\
  local n = tonumber(e.message:match('^g7sf(%d+)$'))\n\
  if n then steps[n](e) end\n\
end\n";

#[test]
fn group7c_spell_finished_takes_npc_mana() {
    // the stack copies a handful of spells: the real Minor Healing (id 200, 10 mana) is made one of them
    let tweaks = vec![
        "INSERT IGNORE INTO {p}spells_new SELECT * FROM spells_new WHERE id = 200".to_string(),
        format!(
            "INSERT INTO {{p}}npc_types (id, name, level, race, class, hp, gender, bodytype, mindmg, maxdmg, mana) VALUES ({GIVER}, 'Sfmanager', 5, 1, 11, 100000, 1, 1, 0, 1, 100)"
        ),
    ];
    let files = [("global/global_npc.lua", NPC.to_string())];
    run_with_quests(tweaks, &files, |st| async move {
        let p = st.prefix.clone();
        let mut bot = st.new_gm("sfmgm", "Sfmgm").await;
        st.enter(&mut bot, "Sfmgm").await;
        eq_bot::time::sleep(Duration::from_millis(2000)).await;
        bot.say(&format!("#npctypespawn {GIVER}"));
        for _ in 0..20 {
            if bot.target_name("Sfmanager") {
                break;
            }
            eq_bot::time::sleep(Duration::from_millis(500)).await;
        }
        let mut c = st.conn().await;
        let mut got = vec![];
        for n in 1..=6 {
            bot.say(&format!("g7sf{n}"));
            eq_bot::time::sleep(Duration::from_millis(1500)).await;
            bot.say(&format!("g7sfr{n}"));
            let mut v = String::new();
            for _ in 0..30 {
                let rows: Vec<String> = c
                    .query(format!(
                        "SELECT `value` FROM {p}data_buckets WHERE `key` LIKE '%g7c:sfr{n}'"
                    ))
                    .await
                    .unwrap();
                if let Some(x) = rows.into_iter().next() {
                    v = x;
                    break;
                }
                eq_bot::time::sleep(Duration::from_millis(300)).await;
            }
            got.push(v);
        }
        // 100 after SetMana, the short form (item slot) and slot 22 take none; then 60, 20 and 0 (never below nothing)
        assert_eq!(got.join(","), "100,100,100,60,20,0");
    });
}
