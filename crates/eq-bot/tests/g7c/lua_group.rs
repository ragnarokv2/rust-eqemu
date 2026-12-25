//! `Group` (lua_group.cpp, gate G7): two plain player bots form a group (levels 10 and 12); the leader's script
//! reads the group (count, leader, members, levels, roles, `IsGroupMember`, `DoesAnyMemberHaveExpeditionLockout`),
//! splits money, messages the group, changes the leader, teleports the other member and disbands the group. The
//! scenario compares the answers with what the C++ gives (the leader has role 8, tank 2 | assist 1 | puller 4 are
//! the roles a member is given, a platinum split of 100 gives each of two members 50). Runs a real stack (scratch
//! tables); skips without `EQEMU_SERVER_DIR`.

use std::collections::HashMap;
use std::time::Duration;

use crate::common::*;
use mysql_async::prelude::Queryable;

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
fn group7c_group_methods() {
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
function event_command(e)
  NM = e.self:GetCleanName()
  local el = eq.get_entity_list()
  local me = e.self
  local g = me:GetGroup()
  local b = el:GetClientByName('Grptwo')
  local a = el:GetClientByName('Grpone')
  if e.command == 'g7cg1' then
    rec('valid', function() return tostring(g.valid) .. ',' .. tostring(g.null) end)
    rec('count', function() return g:GroupCount() end)
    rec('leader', function() return g:GetLeader():GetCleanName() .. ',' .. g:GetLeaderName() end)
    rec('isleader', function() return tostring(g:IsLeader(a)) .. ',' .. tostring(g:IsLeader(b)) end)
    rec('members', function()
      local t = {g:GetMember(0):GetCleanName(), g:GetMember(1):GetCleanName()}
      table.sort(t)
      return table.concat(t, ',') .. ',' .. tostring(g:GetMember(2).null)
    end)
    rec('ismember', function() return tostring(g:IsGroupMember(a)) .. ',' .. tostring(g:IsGroupMember(b)) end)
    rec('levels', function() return g:GetHighestLevel() .. ',' .. g:GetLowestLevel() .. ',' .. g:GetAverageLevel() end)
    rec('roles', function() return g:GetMemberRole(a) .. ',' .. g:GetMemberRole(b) end)
    rec('lockout', function() return tostring(g:DoesAnyMemberHaveExpeditionLockout('g7c-expedition', 'g7c-event')) end)
    rec('lookup', function() return el:GetGroupByClient(b):GetLeaderName() .. ',' .. el:GetGroupByMob(b):GetLeaderName() .. ',' .. el:GetGroupByLeaderName('Grpone'):GroupCount() .. ',' .. el:GetGroupByID(g:GetID()):GroupCount() end)
  elseif e.command == 'g7cg2' then
    rec('roles', function() return g:GetMemberRole(a) .. ',' .. g:GetMemberRole(b) end)
  elseif e.command == 'g7cgm0' or e.command == 'g7cgm1' then
    rec('money' .. e.command, function() return me:GetMoney(3, 0) end)
  elseif e.command == 'g7cgm' then
    g:SplitMoney(0, 0, 0, 100, me)
  elseif e.command == 'g7cgl' then
    g:GroupMessage(me, 'g7c-groupmsg')
    g:SetLeader(b)
  elseif e.command == 'g7cgl2' then
    rec('newleader', function() return g:GetLeaderName() .. ',' .. g:GetLeader():GetCleanName() end)
  elseif e.command == 'g7cgt' then
    g:TeleportGroup(me, eq.get_zone_id(), 0, 150, 100, 3, 0)
  elseif e.command == 'g7cgd' then
    g:DisbandGroup()
  elseif e.command == 'g7cgz' then
    rec('after', function() return tostring(me:GetGroup().null) end)
  end
  eq.set_data('g7c:' .. NM .. ':done' .. e.command, '1')
end
"#;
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

        // money before, then the reads of the group
        a.say("#g7cgm0");
        b.say("#g7cgm0");
        a.say("#g7cg1");
        let have = wait_key(&mut c, &p, "Grpone:doneg7cg1").await;
        for (k, w) in [
            ("valid", "true,false"),
            ("count", "2"),
            ("leader", "Grpone,Grpone"),
            ("isleader", "true,false"),
            ("members", "Grpone,Grptwo,true"),
            ("ismember", "true,true"),
            ("levels", "12,10,11"),
            // the leader has the leader role (8), the other member none
            ("roles", "8,0"),
            ("lockout", "false"),
            // the entity list finds the group by member, mob, leader name and id
            ("lookup", "Grpone,Grpone,2,2"),
        ] {
            check(&mut bad, &have, "Grpone", k, w);
        }
        // roles given by the leader: tank (2), assist (1), puller (4), then the tank role taken away
        for (role, toggle) in [(1, 1), (2, 1), (3, 1), (1, 0)] {
            a.group_role("Grptwo", role, toggle);
            eq_bot::time::sleep(Duration::from_millis(1500)).await;
        }
        a.say("#g7cg2");
        let have = wait_key(&mut c, &p, "Grpone:doneg7cg2").await;
        check(&mut bad, &have, "Grpone", "roles", "8,5");

        // SplitMoney: 100 platinum between two members
        a.say("#g7cgm");
        eq_bot::time::sleep(Duration::from_millis(3000)).await;
        a.say("#g7cgm1");
        b.say("#g7cgm1");
        let have = wait_key(&mut c, &p, "Grptwo:doneg7cgm1").await;
        let have = {
            let mut h = have;
            h.extend(wait_key(&mut c, &p, "Grpone:doneg7cgm1").await);
            h
        };
        for who in ["Grpone", "Grptwo"] {
            let num = |k: &str| -> i64 {
                have.get(&format!("{who}:{k}"))
                    .and_then(|v| v.parse().ok())
                    .unwrap_or(-1_000_000)
            };
            let delta = num("moneyg7cgm1") - num("moneyg7cgm0");
            if delta != 50 {
                bad.push(format!(
                    "SplitMoney gave {who} {delta} platinum: {:?}",
                    have.iter()
                        .filter(|(k, _)| k.contains("money"))
                        .collect::<Vec<_>>()
                ));
            }
        }

        // GroupMessage, then SetLeader
        a.say("#g7cgl");
        eq_bot::time::sleep(Duration::from_millis(3000)).await;
        if !b.with_model(|m| m.chat.iter().any(|x| x.text == "g7c-groupmsg")) {
            bad.push("GroupMessage: the member got no group line 'g7c-groupmsg'".to_string());
        }
        a.say("#g7cgl2");
        let have = wait_key(&mut c, &p, "Grpone:doneg7cgl2").await;
        check(&mut bad, &have, "Grpone", "newleader", "Grptwo,Grptwo");

        // TeleportGroup: the member that is not the sender goes to the point
        a.say("#g7cgt");
        eq_bot::time::sleep(Duration::from_millis(4000)).await;
        let (bx, by) = b.with_model(|m| (m.me.x, m.me.y));
        if (bx - 150.0).abs() > 5.0 || (by - 100.0).abs() > 5.0 {
            bad.push(format!(
                "TeleportGroup left the member at ({bx}, {by}), wanted (150, 100)"
            ));
        }

        // DisbandGroup
        a.say("#g7cgd");
        eq_bot::time::sleep(Duration::from_millis(3000)).await;
        a.say("#g7cgz");
        let have = wait_key(&mut c, &p, "Grpone:doneg7cgz").await;
        check(&mut bad, &have, "Grpone", "after", "true");
        assert!(bad.is_empty(), "{} wrong: {:#?}", bad.len(), bad);
        let _ = std::fs::remove_file(global.join("global_player.lua"));
    });
}
