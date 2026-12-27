//! `Expedition` (lua_expedition.cpp, gate G7): a player script creates an expedition (`Client:CreateExpedition`),
//! reads it back (name, leader, zone, members, time left, uuid), adds and changes lockouts and the replay timer,
//! locks it, sets its compass, safe return, zone in point and switch, and removes a lockout; the scenario compares
//! the answers with what the C++ gives (a lockout lasts as long as it was given, `UpdateLockoutDuration` keeps its
//! start and makes it last the new time, `AddLockoutDuration` adds to it) and the saved `dynamic_zones` row with
//! what the script set. Runs a real stack (scratch tables); skips without `EQEMU_SERVER_DIR`.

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
        tokio::time::sleep(Duration::from_millis(300)).await;
    }
    assert!(have.contains_key(key), "{key} never answered");
    have
}

#[test]
fn group7c_expedition_methods() {
    let qdir = std::env::temp_dir().join(format!("eq-bot-quests-{}", std::process::id()));
    let global = qdir.join("quests").join("global");
    std::fs::create_dir_all(&global).unwrap();
    run_with(vec![], |st| async move {
        let p = st.prefix.clone();
        let mut c = st.conn().await;
        let script = r#"local function rec(k, f)
  local ok, v = pcall(f)
  eq.set_data('g7c:n' .. k, ok and tostring(v) or ('ERR ' .. tostring(v)))
end
function event_command(e)
  local me = e.self
  local zid = eq.get_zone_id()
  if e.command == 'g7cx1' then
    local x = me:CreateExpedition(zid, 0, 3600, 'G7c Exp', 1, 6)
    rec('valid', function() return tostring(x.valid) end)
    rec('name', function() return x:GetName() end)
    rec('leader', function() return x:GetLeaderName() end)
    rec('zone', function() return x:GetZoneID() .. ',' .. x:GetZoneVersion() end)
    rec('zonename', function() return x:GetZoneName() .. ',' .. eq.get_zone_short_name() end)
    rec('members', function()
      local t = x:GetMembers()
      local name, id = next(t)
      return x:GetMemberCount() .. ',' .. name .. ',' .. tostring(id > 0) .. ',' .. tostring(x:HasMember(me:GetCleanName())) .. ',' .. tostring(x:HasMember('Nobody'))
    end)
    rec('players', function() return x:GetMinPlayers() .. ',' .. x:GetMaxPlayers() end)
    rec('secs0', function() return x:GetSecondsRemaining() end)
    rec('uuid', function() return #x:GetUUID() end)
    rec('locked0', function() return tostring(x:IsLocked()) end)
    rec('ids', function() return tostring(x:GetDynamicZoneID() == x:GetID() and x:GetID() > 0) .. ',' .. tostring(x:GetInstanceID() > 0) end)
    eq.set_data('g7c:dzid', tostring(x:GetID()))
    x:AddLockout('Boss', 600)
    x:AddReplayLockout(500)
    x:SetLocked(true)
    x:SetSecondsRemaining(1800)
    x:SetCompass(zid, 11.5, 22.5, 33.5)
    x:SetSafeReturn(zid, 1.5, 2.5, 3.5, 4.5)
    x:SetZoneInLocation(5.5, 6.5, 7.5, 8.5)
    x:SetSwitchID(42)
    x:SetReplayLockoutOnMemberJoin(true)
    -- the loot events live in the memory of the zone that runs the expedition's instance: the character stands in the
    -- static zone, so (as in the C++) the sets are dropped and every read is empty
    x:SetLootEventByNPCTypeID(1234, 'g7c_type_event')
    x:SetLootEventBySpawnID(5678, 'g7c_spawn_event')
    x:SetLootEventByNPCTypeID(0, 'g7c_zero')
  elseif e.command == 'g7cx2' then
    local x = me:GetExpedition()
    rec('get', function() return tostring(x.valid) .. ',' .. x:GetName() end)
    rec('haslock', function() return tostring(x:HasLockout('Boss')) .. ',' .. tostring(x:HasLockout('Other')) .. ',' .. tostring(x:HasReplayLockout()) end)
    rec('lock1', function() local l = x:GetLockouts() return l['Boss'] .. ',' .. l['Replay Timer'] end)
    rec('locked1', function() return tostring(x:IsLocked()) end)
    rec('loot', function()
      return x:GetLootEventByNPCTypeID(1234) .. ',' .. x:GetLootEventBySpawnID(5678) .. ',' .. x:GetLootEventByNPCTypeID(999) .. ',' .. x:GetLootEventBySpawnID(1234) .. ',' .. x:GetLootEventByNPCTypeID(0)
    end)
    rec('secs1', function() return x:GetSecondsRemaining() end)
    x:UpdateLockoutDuration('Boss', 300)
    x:AddReplayLockoutDuration(100)
  elseif e.command == 'g7cx3' then
    local x = me:GetExpedition()
    rec('lock2', function() local l = x:GetLockouts() return l['Boss'] .. ',' .. l['Replay Timer'] end)
    x:AddLockoutDuration('Boss', 50)
    x:RemoveCompass()
  elseif e.command == 'g7cx4' then
    local x = me:GetExpedition()
    rec('lock3', function() return x:GetLockouts()['Boss'] end)
    x:RemoveLockout('Boss')
    x:RemoveLockout('Replay Timer')
  elseif e.command == 'g7cx5' then
    local x = me:GetExpedition()
    rec('lock4', function() return tostring(x:HasLockout('Boss')) .. ',' .. tostring(x:HasReplayLockout()) end)
  end
  eq.set_data('g7c:done' .. e.command, '1')
end
"#;
        std::fs::write(global.join("global_player.lua"), script).unwrap();
        tokio::time::sleep(Duration::from_millis(3000)).await;
        let mut bot = st.new_character("expbot", "Expbot").await;
        st.enter(&mut bot, "Expbot").await;
        let zid: u32 = c
            .query_first(format!(
                "SELECT zone_id FROM {p}character_data WHERE name = 'Expbot'"
            ))
            .await
            .unwrap()
            .unwrap();
        let short: String = c
            .query_first(format!(
                "SELECT short_name FROM {p}zone WHERE zoneidnumber = {zid} LIMIT 1"
            ))
            .await
            .unwrap()
            .unwrap_or_default();

        let mut bad: Vec<String> = Vec::new();
        bot.say("#g7cx1");
        let mut have = wait_key(&mut c, &p, "doneg7cx1").await;
        tokio::time::sleep(Duration::from_millis(3000)).await;
        let eq_ = |bad: &mut Vec<String>, have: &HashMap<String, String>, k: &str, want: &str| {
            let got = have.get(&format!("n{k}")).cloned().unwrap_or_default();
            if got != want {
                bad.push(format!("{k}: want {want:?} got {got:?}"));
            }
        };
        let range =
            |bad: &mut Vec<String>, have: &HashMap<String, String>, k: &str, lo: i64, hi: i64| {
                let got = have.get(&format!("n{k}")).cloned().unwrap_or_default();
                match got.parse::<i64>() {
                    Ok(v) if (lo..=hi).contains(&v) => {}
                    _ => bad.push(format!("{k}: want {lo}..={hi} got {got:?}")),
                }
            };
        eq_(&mut bad, &have, "valid", "true");
        eq_(&mut bad, &have, "name", "G7c Exp");
        eq_(&mut bad, &have, "leader", "Expbot");
        eq_(&mut bad, &have, "zone", &format!("{zid},0"));
        eq_(&mut bad, &have, "zonename", &format!("{short},{short}"));
        eq_(&mut bad, &have, "members", "1,Expbot,true,true,false");
        eq_(&mut bad, &have, "players", "1,6");
        range(&mut bad, &have, "secs0", 3500, 3600);
        eq_(&mut bad, &have, "uuid", "36");
        eq_(&mut bad, &have, "locked0", "false");
        eq_(&mut bad, &have, "ids", "true,true");

        bot.say("#g7cx2");
        have.extend(wait_key(&mut c, &p, "doneg7cx2").await);
        tokio::time::sleep(Duration::from_millis(3000)).await;
        eq_(&mut bad, &have, "get", "true,G7c Exp");
        eq_(&mut bad, &have, "haslock", "true,false,true");
        // a lockout of 600 and a replay timer of 500 seconds, a little of which has run out
        fn pair(have: &HashMap<String, String>, k: &str) -> (i64, i64) {
            let v = have.get(&format!("n{k}")).cloned().unwrap_or_default();
            let mut it = v.split(',').map(|n| n.parse::<i64>().unwrap_or(-1));
            (it.next().unwrap_or(-1), it.next().unwrap_or(-1))
        }
        let (boss, replay) = pair(&have, "lock1");
        if !(540..=600).contains(&boss) || !(440..=500).contains(&replay) {
            bad.push(format!("lockouts after AddLockout: {boss}, {replay}"));
        }
        eq_(&mut bad, &have, "locked1", "true");
        // outside the expedition's own zone the loot events are not kept: every read is the empty text
        eq_(&mut bad, &have, "loot", ",,,,");
        range(&mut bad, &have, "secs1", 1700, 1800);
        // the saved row: lock, replay on join, switch, compass, safe return and zone in point
        let row: Option<String> = c
            .query_first(format!(
                "SELECT CONCAT_WS(',', is_locked, add_replay, dz_switch_id, compass_zone_id, compass_x, compass_y, compass_z, safe_return_zone_id, safe_return_x, safe_return_y, safe_return_z, safe_return_heading, zone_in_x, zone_in_y, zone_in_z, zone_in_heading, has_zone_in) FROM {p}dynamic_zones ORDER BY id DESC LIMIT 1"
            ))
            .await
            .unwrap();
        let want = format!("1,1,42,{zid},11.5,22.5,33.5,{zid},1.5,2.5,3.5,4.5,5.5,6.5,7.5,8.5,1");
        if row.as_deref() != Some(want.as_str()) {
            bad.push(format!("dynamic_zones row: want {want:?} got {row:?}"));
        }

        bot.say("#g7cx3");
        have.extend(wait_key(&mut c, &p, "doneg7cx3").await);
        tokio::time::sleep(Duration::from_millis(3000)).await;
        // UpdateLockoutDuration(300) keeps the start and lasts 300; AddReplayLockoutDuration(100) adds to the 500
        let (boss, replay) = pair(&have, "lock2");
        if !(240..=300).contains(&boss) || !(540..=600).contains(&replay) {
            bad.push(format!(
                "lockouts after the duration calls: {boss}, {replay}"
            ));
        }

        bot.say("#g7cx4");
        have.extend(wait_key(&mut c, &p, "doneg7cx4").await);
        tokio::time::sleep(Duration::from_millis(3000)).await;
        // AddLockoutDuration(50) on top of the 300
        range(&mut bad, &have, "lock3", 290, 350);
        let compass: Option<String> = c
            .query_first(format!(
                "SELECT CONCAT_WS(',', compass_zone_id, compass_x, compass_y, compass_z) FROM {p}dynamic_zones ORDER BY id DESC LIMIT 1"
            ))
            .await
            .unwrap();
        if compass.as_deref() != Some("0,0,0,0") {
            bad.push(format!("RemoveCompass left {compass:?}"));
        }

        bot.say("#g7cx5");
        have.extend(wait_key(&mut c, &p, "doneg7cx5").await);
        eq_(&mut bad, &have, "lock4", "false,false");
        assert!(bad.is_empty(), "{} wrong: {:#?}", bad.len(), bad);
        let _ = std::fs::remove_file(global.join("global_player.lua"));
    });
}

/// `Client:CreateExpeditionFromTemplate(template_id)` (client.cpp:10208, `DynamicZoneBase::LoadTemplate`): an
/// expedition with the name, players, switch, compass, safe return and zone in point of the `dynamic_zone_templates`
/// row; the zone's own expedition of the character is the same one afterwards; a template that does not exist gives a
/// null expedition.
#[test]
fn group7c_expedition_from_template() {
    let qdir = std::env::temp_dir().join(format!("eq-bot-quests-{}", std::process::id()));
    let global = qdir.join("quests").join("global");
    std::fs::create_dir_all(&global).unwrap();
    let tweaks = vec![
        "INSERT INTO {p}dynamic_zone_templates (id, zone_id, zone_version, name, min_players, max_players, duration_seconds, dz_switch_id, compass_zone_id, compass_x, compass_y, compass_z, return_zone_id, return_x, return_y, return_z, return_h, override_zone_in, zone_in_x, zone_in_y, zone_in_z, zone_in_h) \
         VALUES (9701, {zid}, 0, 'G7c Template', 1, 3, 1200, 77, {zid}, 11.5, 22.5, 33.5, {zid}, 1.5, 2.5, 3.5, 4.5, 1, 5.5, 6.5, 7.5, 8.5)"
            .to_string(),
    ];
    run_with(tweaks, |st| async move {
        let p = st.prefix.clone();
        let mut c = st.conn().await;
        let script = r#"local function rec(k, f)
  local ok, v = pcall(f)
  eq.set_data('g7c:n' .. k, ok and tostring(v) or ('ERR ' .. tostring(v)))
end
function event_command(e)
  local me = e.self
  if e.command == 'g7cxt1' then
    local x = me:CreateExpeditionFromTemplate(9701)
    rec('valid', function() return tostring(x.valid) .. ',' .. x:GetName() .. ',' .. x:GetMinPlayers() .. ',' .. x:GetMaxPlayers() end)
    local none = me:CreateExpeditionFromTemplate(424242)
    rec('none', function() return tostring(none.valid) end)
  end
  eq.set_data('g7c:done' .. e.command, '1')
end
"#;
        std::fs::write(global.join("global_player.lua"), script).unwrap();
        tokio::time::sleep(Duration::from_millis(3000)).await;
        let mut bot = st.new_character("tmplbot", "Tmplbot").await;
        st.enter(&mut bot, "Tmplbot").await;
        tokio::time::sleep(Duration::from_millis(2000)).await;
        bot.say("#g7cxt1");
        let have = wait_key(&mut c, &p, "doneg7cxt1").await;
        tokio::time::sleep(Duration::from_millis(2500)).await;
        let mut bad: Vec<String> = Vec::new();
        for (k, want) in [("valid", "true,G7c Template,1,3"), ("none", "false")] {
            let got = have.get(&format!("n{k}")).cloned().unwrap_or_default();
            if got != want {
                bad.push(format!("{k}: want {want:?} got {got:?}"));
            }
        }
        let zid: u32 = c
            .query_first(format!(
                "SELECT zone_id FROM {p}character_data WHERE name = 'Tmplbot'"
            ))
            .await
            .unwrap()
            .unwrap();
        let row: Option<String> = c
            .query_first(format!(
                "SELECT CONCAT_WS(',', name, min_players, max_players, dz_switch_id, compass_zone_id, compass_x, compass_y, compass_z, safe_return_zone_id, safe_return_x, safe_return_y, safe_return_z, safe_return_heading, zone_in_x, zone_in_y, zone_in_z, zone_in_heading, has_zone_in) FROM {p}dynamic_zones ORDER BY id DESC LIMIT 1"
            ))
            .await
            .unwrap();
        let want = format!(
            "G7c Template,1,3,77,{zid},11.5,22.5,33.5,{zid},1.5,2.5,3.5,4.5,5.5,6.5,7.5,8.5,1"
        );
        if row.as_deref() != Some(want.as_str()) {
            bad.push(format!("dynamic_zones row: want {want:?} got {row:?}"));
        }
        assert!(bad.is_empty(), "{} wrong: {:#?}", bad.len(), bad);
        let _ = std::fs::remove_file(global.join("global_player.lua"));
    });
}

/// A GM past `Expedition:MinStatusToBypassPlayerCountRequirements` is told of the bypass only when the request is
/// not refused for something else (`ExpeditionRequest::CanMembersJoin`): the second request, already in an
/// expedition, says nothing.
#[test]
fn group7c_refused_expedition_has_no_gm_bypass_notice() {
    let qdir = std::env::temp_dir().join(format!("eq-bot-quests-{}", std::process::id()));
    let global = qdir.join("quests").join("global");
    std::fs::create_dir_all(&global).unwrap();
    run_with(vec![], |st| async move {
        let p = st.prefix.clone();
        let mut c = st.conn().await;
        let script = r#"function event_say(e)
  if string.sub(e.message, 1, 2) == 'mk' then
    e.self:CreateExpedition(eq.get_zone_id(), 0, 3600, 'G7c Alone', 2, 6)
    eq.set_data('g7c:done' .. e.message, '1')
  end
end
"#;
        std::fs::write(global.join("global_player.lua"), script).unwrap();
        tokio::time::sleep(Duration::from_millis(3000)).await;
        let mut bot = st.new_gm("dzgm", "Dzgm").await;
        st.enter(&mut bot, "Dzgm").await;
        tokio::time::sleep(Duration::from_millis(2000)).await;
        let notices = |bot: &eq_bot::Bot| {
            let texts = bot.model().texts;
            texts
                .iter()
                .filter(|t| t.contains("bypass expedition minimum"))
                .count()
        };
        for (say, what) in [("mk1", "the first, allowed"), ("mk2", "the refused one")] {
            bot.say(say);
            wait_key(&mut c, &p, &format!("done{say}")).await;
            tokio::time::sleep(Duration::from_millis(3000)).await;
            assert_eq!(notices(&bot), 1, "after {what}: {:?}", bot.model().texts);
        }
        let rows: Option<i64> = c
            .query_first(format!("SELECT COUNT(*) FROM {p}dynamic_zones"))
            .await
            .unwrap();
        assert_eq!(rows, Some(1), "the second request was refused");
        std::fs::remove_file(global.join("global_player.lua")).unwrap();
    });
}
