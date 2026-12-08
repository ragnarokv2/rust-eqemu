//! `Raid` (lua_raid.cpp, gate G7): four plain player bots form two groups and a raid (levels 10 to 13); the raid
//! leader's script reads the raid (count, leader, group leaders, members, groups, levels, `IsRaidMember`,
//! `GetClientByIndex` ...), teleports one raid group, splits money between a raid group and teleports the whole
//! raid. The scenario compares the answers with what the C++ gives (a raid group of two splits 100 platinum into
//! 50 each; `TeleportGroup` moves only that group, `TeleportRaid` everybody, the sender too). Runs a real stack
//! (scratch tables); skips without `EQEMU_SERVER_DIR`.

use std::collections::HashMap;
use std::time::Duration;

use crate::common::*;
use mysql_async::prelude::Queryable;

const NAMES: [&str; 4] = ["Raidone", "Raidtwo", "Raidthr", "Raidfou"];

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
        tokio::time::sleep(Duration::from_millis(300)).await;
    }
    assert!(have.contains_key(key), "{key} never answered");
    have
}

#[test]
fn group7c_raid_methods() {
    let qdir = std::env::temp_dir().join(format!("eq-bot-quests-{}", std::process::id()));
    let global = qdir.join("quests").join("global");
    std::fs::create_dir_all(&global).unwrap();
    run_with(vec![], |st| async move {
        let p = st.prefix.clone();
        let mut c = st.conn().await;
        let script = r#"local NM = ''
local function rec(k, f)
  local ok, v = pcall(f)
  eq.set_data('g7c:' .. NM .. ':' .. k, ok and tostring(v) or ('ERR ' .. tostring(v)))
end
local function names(f, n)
  local t = {}
  for i = 0, n - 1 do t[#t + 1] = f(i):GetCleanName() end
  table.sort(t)
  return table.concat(t, ',')
end
function event_command(e)
  NM = e.self:GetCleanName()
  local el = eq.get_entity_list()
  local me = e.self
  local r = me:GetRaid()
  local gc = r:GetGroup('Raidthr')
  if e.command == 'g7cr1' then
    rec('valid', function() return tostring(r.valid) .. ',' .. tostring(r.null) end)
    rec('count', function() return r:RaidCount() end)
    rec('leader', function() return r:GetLeader():GetCleanName() .. ',' .. r:GetLeaderName() end)
    rec('isleader', function() return tostring(r:IsLeader('Raidone')) .. ',' .. tostring(r:IsLeader('Raidtwo')) end)
    rec('groupleader', function()
      return tostring(r:IsGroupLeader('Raidone')) .. ',' .. tostring(r:IsGroupLeader('Raidtwo')) .. ',' .. tostring(r:IsGroupLeader('Raidthr')) .. ',' .. tostring(r:IsGroupLeader('Raidfou'))
    end)
    rec('ismember', function()
      return tostring(r:IsRaidMember('Raidthr')) .. ',' .. tostring(r:IsRaidMember(el:GetClientByName('Raidfou'))) .. ',' .. tostring(r:IsRaidMember('Nobody'))
    end)
    rec('groups', function()
      return r:GetGroup('Raidone') .. ',' .. r:GetGroup('Raidtwo') .. ',' .. r:GetGroup('Raidthr') .. ',' .. r:GetGroup(el:GetClientByName('Raidfou'))
    end)
    rec('groupcount', function() return r:GroupCount(r:GetGroup('Raidone')) .. ',' .. r:GroupCount(gc) .. ',' .. r:GroupCount(77) end)
    rec('groupnum', function()
      local t = {}
      for i = 0, 3 do t[#t + 1] = r:GetGroupNumber(i) end
      return table.concat(t, ',')
    end)
    rec('levels', function() return r:GetHighestLevel() .. ',' .. r:GetLowestLevel() end)
    rec('members', function() return names(function(i) return r:GetMember(i) end, 4) end)
    rec('clients', function() return names(function(i) return r:GetClientByIndex(i) end, 4) .. ',' .. tostring(r:GetClientByIndex(99).null) end)
    rec('lockout', function() return tostring(r:DoesAnyMemberHaveExpeditionLockout('g7c-expedition', 'g7c-event')) end)
    rec('balance', function() r:BalanceHP(10, 0) return 'ok' end)
  elseif e.command == 'g7crm0' or e.command == 'g7crm1' then
    rec('money' .. e.command, function() return me:GetMoney(3, 0) end)
  elseif e.command == 'g7crg' then
    r:TeleportGroup(me, eq.get_zone_id(), 0, 150, 100, 3, 0, gc)
  elseif e.command == 'g7crm' then
    r:SplitMoney(r:GetGroup('Raidone'), 0, 0, 0, 100, me)
  elseif e.command == 'g7crt' then
    r:TeleportRaid(me, eq.get_zone_id(), 0, 200, 150, 3, 0)
  end
  eq.set_data('g7c:' .. NM .. ':done' .. e.command, '1')
end
"#;
        std::fs::write(global.join("global_player.lua"), script).unwrap();
        let mut bots = vec![];
        for (i, n) in NAMES.iter().enumerate() {
            let bot = st.new_character(&n.to_lowercase(), n).await;
            c.query_drop(format!(
                "UPDATE {p}character_data SET level = {} WHERE name = '{n}'",
                10 + i
            ))
            .await
            .unwrap();
            bots.push(bot);
        }
        tokio::time::sleep(Duration::from_millis(3000)).await;
        for (i, n) in NAMES.iter().enumerate() {
            st.enter(&mut bots[i], n).await;
        }
        let mut evs: Vec<_> = bots.iter().map(|b| b.events()).collect();
        // two groups: a+b, c+d
        for (lead, member) in [(0usize, 1usize), (2, 3)] {
            bots[lead].group_invite(NAMES[member]);
            evs[member]
                .wait_for(
                    |e| matches!(e, eq_bot::Event::GroupInvite { .. }),
                    Duration::from_secs(5),
                )
                .await
                .expect("group invite");
            bots[member].group_accept(NAMES[lead]);
            evs[lead]
                .wait_for(
                    |e| matches!(e, eq_bot::Event::GroupFollow),
                    Duration::from_secs(5),
                )
                .await
                .expect("group joined");
        }
        // the first leader invites the other group's leader to the raid
        bots[0].raid_invite(NAMES[2]);
        evs[2]
            .wait_for(
                |e| matches!(e, eq_bot::Event::RaidInvite { inviter } if inviter == NAMES[0]),
                Duration::from_secs(5),
            )
            .await
            .expect("raid invite");
        bots[2].raid_accept(NAMES[0]);
        for bot in &bots {
            bot.wait_until(|m| m.raid.len() == 4, Duration::from_secs(10))
                .await
                .expect("every bot sees all four raid members");
        }
        tokio::time::sleep(Duration::from_millis(1500)).await;
        let raid_groups = bots[3].with_model(|m| m.raid.clone());

        let mut bad: Vec<String> = Vec::new();
        fn check(
            bad: &mut Vec<String>,
            have: &HashMap<String, String>,
            who: &str,
            k: &str,
            want: &str,
        ) {
            let got = have.get(&format!("{who}:{k}")).cloned().unwrap_or_default();
            if got != want {
                bad.push(format!("{who} {k}: want {want:?} got {got:?}"));
            }
        }
        let (ga, gc) = (raid_groups[NAMES[0]], raid_groups[NAMES[2]]);
        // the money before and the reads of the raid
        for b in &bots {
            b.say("#g7crm0");
        }
        bots[0].say("#g7cr1");
        let have = wait_key(&mut c, &p, "Raidone:doneg7cr1").await;
        for (k, w) in [
            ("valid", "true,false".to_string()),
            ("count", "4".into()),
            ("leader", "Raidone,Raidone".into()),
            ("isleader", "true,false".into()),
            ("groupleader", "true,false,true,false".into()),
            ("ismember", "true,true,false".into()),
            ("groups", format!("{ga},{ga},{gc},{gc}")),
            ("groupcount", "2,2,0".into()),
            ("levels", "13,10".into()),
            ("members", "Raidfou,Raidone,Raidthr,Raidtwo".into()),
            ("clients", "Raidfou,Raidone,Raidthr,Raidtwo,true".into()),
            ("lockout", "false".into()),
            ("balance", "ok".into()),
        ] {
            check(&mut bad, &have, "Raidone", k, &w);
        }
        // the group number of each member index is one of the two raid groups
        let nums = have.get("Raidone:groupnum").cloned().unwrap_or_default();
        let ok = nums.split(',').count() == 4
            && nums
                .split(',')
                .all(|n| n == ga.to_string() || n == gc.to_string())
            && nums.split(',').filter(|n| *n == ga.to_string()).count() == 2;
        if !ok {
            bad.push(format!("GetGroupNumber: {nums:?} (groups {ga}, {gc})"));
        }

        // TeleportGroup: only the raid group of Raidthr and Raidfou moves
        let before: Vec<(f32, f32)> = bots
            .iter()
            .map(|b| b.with_model(|m| (m.me.x, m.me.y)))
            .collect();
        bots[0].say("#g7crg");
        tokio::time::sleep(Duration::from_millis(4000)).await;
        for (i, b) in bots.iter().enumerate() {
            let (x, y) = b.with_model(|m| (m.me.x, m.me.y));
            let moved = (x - 150.0).abs() < 5.0 && (y - 100.0).abs() < 5.0;
            if moved != (i >= 2) {
                bad.push(format!(
                    "TeleportGroup: {} is at ({x}, {y}) (was {:?}), moved: {moved}",
                    NAMES[i], before[i]
                ));
            }
        }

        // SplitMoney: 100 platinum between the two members of the leader's raid group
        bots[0].say("#g7crm");
        tokio::time::sleep(Duration::from_millis(3000)).await;
        for b in &bots {
            b.say("#g7crm1");
        }
        let mut have = HashMap::new();
        for n in NAMES {
            have.extend(wait_key(&mut c, &p, &format!("{n}:doneg7crm1")).await);
        }
        for (i, who) in NAMES.iter().enumerate() {
            let num = |k: &str| -> i64 {
                have.get(&format!("{who}:{k}"))
                    .and_then(|v| v.parse().ok())
                    .unwrap_or(-1_000_000)
            };
            let delta = num("moneyg7crm1") - num("moneyg7crm0");
            let want = if i < 2 { 50 } else { 0 };
            if delta != want {
                bad.push(format!(
                    "SplitMoney gave {who} {delta} platinum, wanted {want}"
                ));
            }
        }

        // TeleportRaid: everybody, the sender too
        bots[0].say("#g7crt");
        tokio::time::sleep(Duration::from_millis(4000)).await;
        for (i, b) in bots.iter().enumerate() {
            let (x, y) = b.with_model(|m| (m.me.x, m.me.y));
            if (x - 200.0).abs() > 5.0 || (y - 150.0).abs() > 5.0 {
                bad.push(format!(
                    "TeleportRaid left {} at ({x}, {y}), wanted (200, 150)",
                    NAMES[i]
                ));
            }
        }
        assert!(bad.is_empty(), "{} wrong: {:#?}", bad.len(), bad);
        let _ = std::fs::remove_file(global.join("global_player.lua"));
    });
}
