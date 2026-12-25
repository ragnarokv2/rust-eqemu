//! `Group:GetTotalGroupDamage`, `Group:SplitExp` and `Group:CastGroupSpell` (lua_group.cpp, gate G7), which need an NPC:
//! two plain player bots form a group; the leader's script spawns an NPC with many hit points (`eq.spawn2`), a bot
//! fights it, and the script compares `GetTotalGroupDamage(npc)` with the damage the NPC's hate list holds for the
//! two members. `SplitExp` gives both members experience and `CastGroupSpell` puts a buff of the real `spells_new`
//! table on both. Runs a real stack (scratch tables); skips without `EQEMU_SERVER_DIR`.

use std::collections::HashMap;
use std::time::Duration;

use crate::common::*;
use mysql_async::prelude::Queryable;

const TYPE: u32 = 1900061;

async fn wait_key(c: &mut mysql_async::Conn, p: &str, key: &str) -> HashMap<String, String> {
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
        if have.contains_key(key) {
            break;
        }
        eq_bot::time::sleep(Duration::from_millis(300)).await;
    }
    assert!(have.contains_key(key), "{key} never answered");
    have
}

#[test]
fn group7c_group_calls_with_an_npc() {
    let qdir = std::env::temp_dir().join(format!("eq-bot-quests-{}", std::process::id()));
    let global = qdir.join("quests").join("global");
    std::fs::create_dir_all(&global).unwrap();
    let lvl = "LEAST(classes1, classes2, classes3, classes4, classes5, classes6, classes7, classes8, classes9, classes10, classes11, classes12, classes13, classes14, classes15, classes16) <= 50";
    let pick = format!(
        "effectid1 = 55 AND effectid2 = 254 AND targettype IN (5, 6) AND goodEffect = 1 AND {lvl} AND buffduration >= 50 AND buffdurationformula > 0 AND effect_base_value1 > 0"
    );
    let tweaks = vec![
        format!(
            "INSERT INTO {{p}}npc_types (id, name, level, race, class, hp, gender, bodytype, mindmg, maxdmg) VALUES ({TYPE}, 'Grpdummy', 10, 1, 1, 1000000, 0, 1, 0, 1)"
        ),
        format!(
            "INSERT IGNORE INTO {{p}}spells_new SELECT * FROM spells_new WHERE id = (SELECT MIN(id) FROM (SELECT id FROM spells_new WHERE id < 30000 AND {pick}) t)"
        ),
    ];
    run_with(tweaks, |st| async move {
        let p = st.prefix.clone();
        let mut c = st.conn().await;
        let spell: u32 = c
            .query_first(format!(
                "SELECT id FROM {p}spells_new WHERE id < 30000 AND {pick} ORDER BY id LIMIT 1"
            ))
            .await
            .unwrap()
            .expect("a buff spell in the table");
        let script = format!(
            r#"local NM = ''
local function rec(k, f)
  local ok, v = pcall(f)
  eq.set_data('g7c:' .. NM .. ':' .. k, ok and tostring(v) or ('ERR ' .. tostring(v)))
end
function event_command(e)
  NM = e.self:GetCleanName()
  local el = eq.get_entity_list()
  local me = e.self
  local g = me:GetGroup()
  local n = el:GetNPCByNPCTypeID({TYPE})
  if e.command == 'g7cn1' then
    eq.spawn2({TYPE}, 0, 0, me:GetX() + 5, me:GetY(), me:GetZ(), 0)
  elseif e.command == 'g7cn2' then
    rec('total', function() return g:GetTotalGroupDamage(n) end)
    rec('hate', function()
      local sum = 0
      for _, h in ipairs(n:GetHateList().entries) do
        local nm = h.ent:GetCleanName()
        if nm == 'Grpone' or nm == 'Grptwo' then sum = sum + h.damage end
      end
      return sum
    end)
    rec('none', function() return g:GetTotalGroupDamage(me) end)
    rec('diag', function() return 'hp ' .. n:GetHP() .. '/' .. n:GetMaxHP() .. ' haters ' .. #n:GetHateList().entries .. ' myhp ' .. me:GetHP() .. ' dist ' .. string.format('%.1f', me:CalculateDistance(n:GetX(), n:GetY(), n:GetZ())) .. ' target ' .. tostring(me:GetTarget():GetCleanName()) end)
  elseif e.command == 'g7cn3' or e.command == 'g7cn5' then
    rec('exp' .. e.command, function() return me:GetEXP() end)
  elseif e.command == 'g7cn4' then
    g:SplitExp(1000, n)
  elseif e.command == 'g7cn6' then
    g:CastGroupSpell(me, {spell})
  elseif e.command == 'g7cn7' then
    rec('buff', function() return tostring(me:FindBuff({spell})) end)
  end
  eq.set_data('g7c:' .. NM .. ':done' .. e.command, '1')
end
"#
        );
        std::fs::write(global.join("global_player.lua"), script).unwrap();
        let mut a = st.new_character("grpone", "Grpone").await;
        let mut b = st.new_character("grptwo", "Grptwo").await;
        for (n, l) in [("Grpone", 10), ("Grptwo", 12)] {
            c.query_drop(format!(
                "UPDATE {p}character_data SET level = {l} WHERE name = '{n}'"
            ))
            .await
            .unwrap();
        }
        eq_bot::time::sleep(Duration::from_millis(3000)).await;
        st.enter(&mut a, "Grpone").await;
        st.enter(&mut b, "Grptwo").await;
        let mut ev_b = b.events();
        a.group_invite("Grptwo");
        ev_b.wait_for(
            |e| matches!(e, eq_bot::Event::GroupInvite { .. }),
            Duration::from_secs(5),
        )
        .await
        .expect("group invite");
        b.group_accept("Grpone");
        eq_bot::time::sleep(Duration::from_millis(2500)).await;

        // the NPC
        let known: std::collections::HashSet<u16> =
            b.with_model(|m| m.spawns.keys().copied().collect());
        a.say("#g7cn1");
        b.wait_until(
            |m| m.spawns.keys().any(|k| !known.contains(k)),
            Duration::from_secs(10),
        )
        .await
        .expect("the NPC spawns");
        let npc = b.with_model(|m| {
            m.spawns
                .keys()
                .copied()
                .find(|k| !known.contains(k))
                .unwrap()
        });
        // both members hit it for a while
        for bot in [&a, &b] {
            bot.target_id(npc);
        }
        eq_bot::time::sleep(Duration::from_millis(1000)).await;
        // the bots hit until their swings show in the damage packets (at most 90 seconds), then three more rounds; the
        // target and the attack are asked for again every 3 seconds, so a swing that fell off does not end the fight
        // hits on the dummy the bot's damage packets show
        let hits = |bot: &eq_bot::Bot| {
            bot.with_model(|m| {
                m.damage_seen
                    .iter()
                    .filter(|d| d.0 == npc && d.3 > 0)
                    .count()
            })
        };
        let mut after = 0;
        for _ in 0..30 {
            for bot in [&a, &b] {
                bot.target_id(npc);
                bot.auto_attack(true);
            }
            eq_bot::time::sleep(Duration::from_millis(3000)).await;
            if hits(&a) >= 6 {
                after += 1;
                if after >= 3 {
                    break;
                }
            }
        }
        for bot in [&a, &b] {
            bot.auto_attack(false);
        }
        eq_bot::time::sleep(Duration::from_millis(1500)).await;

        let mut bad: Vec<String> = Vec::new();
        a.say("#g7cn2");
        let have = wait_key(&mut c, &p, "Grpone:doneg7cn2").await;
        let num = |k: &str| -> i64 {
            have.get(&format!("Grpone:{k}"))
                .and_then(|v| v.parse().ok())
                .unwrap_or(-1)
        };
        // the damage of the two members on the hate list is what the group call answers
        if num("total") <= 0 || num("total") != num("hate") {
            let positions: Vec<(f32, f32, f32, Option<u16>)> = [&a, &b]
                .iter()
                .map(|x| x.with_model(|m| (m.me.x, m.me.y, m.me.z, m.target)))
                .collect();
            bad.push(format!(
                "GetTotalGroupDamage {} against the hate list's {} ({:?}); bots (x, y, z, target) {:?}, NPC entity {npc}",
                num("total"),
                num("hate"),
                have,
                positions
            ));
        }
        // a mob that is not an NPC has no hate list: 0
        if have.get("Grpone:none").map(String::as_str) != Some("0") {
            bad.push(format!(
                "GetTotalGroupDamage(self): {:?}",
                have.get("Grpone:none")
            ));
        }

        // SplitExp: both members gain experience
        a.say("#g7cn3");
        b.say("#g7cn3");
        let mut h1 = wait_key(&mut c, &p, "Grpone:doneg7cn3").await;
        h1.extend(wait_key(&mut c, &p, "Grptwo:doneg7cn3").await);
        a.say("#g7cn4");
        let _ = wait_key(&mut c, &p, "Grpone:doneg7cn4").await;
        eq_bot::time::sleep(Duration::from_millis(3000)).await;
        a.say("#g7cn5");
        b.say("#g7cn5");
        let mut h2 = wait_key(&mut c, &p, "Grpone:doneg7cn5").await;
        h2.extend(wait_key(&mut c, &p, "Grptwo:doneg7cn5").await);
        for who in ["Grpone", "Grptwo"] {
            let g = |h: &HashMap<String, String>, k: &str| -> i64 {
                h.get(&format!("{who}:exp{k}"))
                    .and_then(|v| v.parse().ok())
                    .unwrap_or(-1)
            };
            let (before, after) = (g(&h1, "g7cn3"), g(&h2, "g7cn5"));
            if before < 0 || after <= before {
                bad.push(format!(
                    "SplitExp: {who} had {before} experience, then {after}"
                ));
            }
        }

        // CastGroupSpell: both members have the buff
        a.say("#g7cn6");
        let _ = wait_key(&mut c, &p, "Grpone:doneg7cn6").await;
        eq_bot::time::sleep(Duration::from_millis(3000)).await;
        a.say("#g7cn7");
        b.say("#g7cn7");
        let mut h3 = wait_key(&mut c, &p, "Grpone:doneg7cn7").await;
        h3.extend(wait_key(&mut c, &p, "Grptwo:doneg7cn7").await);
        for who in ["Grpone", "Grptwo"] {
            if h3.get(&format!("{who}:buff")).map(String::as_str) != Some("true") {
                bad.push(format!("CastGroupSpell: {who} has no buff {spell}"));
            }
        }
        assert!(bad.is_empty(), "{} wrong: {:#?}", bad.len(), bad);
        let _ = std::fs::remove_file(global.join("global_player.lua"));
    });
}
