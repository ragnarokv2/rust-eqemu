//! `eq.set_proximity_range`, `eq.clear_proximity`, `eq.enable_proximity_say` and `eq.disable_proximity_say` of the NPC
//! owner against `QuestManager::set_proximity_range`, `clear_proximity`, `enable_proximity_say` and
//! `disable_proximity_say` (zone/questmgr.cpp): the box is the NPC's own position plus and minus the ranges (the z
//! range is 999999 without one), `enter` and `exit` come as a player crosses it, a line said inside it is
//! EVENT_PROXIMITY_SAY while the say flag is on (the call's fourth argument; `enable_` / `disable_proximity_say` flip
//! the flag, which is the zone's, not the NPC's), and `clear_proximity` takes the box away. Runs a real stack;
//! skips without `EQEMU_SERVER_DIR`.

use std::time::Duration;

use crate::common::*;
use crate::npc_harness::npc_type_sql;
use mysql_async::prelude::Queryable;

const TYPE: u32 = 1900261;

const NPC: &str = "local function bump(k) eq.set_data('oe:' .. k, tostring((tonumber(eq.get_data('oe:' .. k)) or 0) + 1)) end\n\
function event_spawn(e)\n\
  if e.self:GetNPCTypeID() == 1900261 then eq.set_proximity_range(20, 20, 50, true) end\n\
end\n\
function event_enter(e) bump('enter') end\n\
function event_exit(e) bump('exit') end\n\
function event_proximity_say(e) eq.set_data('oe:said', e.message) bump('said_n') end\n\
function event_signal(e)\n\
  if e.signal == 1 then eq.clear_proximity()\n\
  elseif e.signal == 2 then eq.disable_proximity_say()\n\
  elseif e.signal == 3 then eq.enable_proximity_say() end\n\
end\n";

const PLAYER: &str = "function event_say(e)\n\
  local n = tonumber(e.message:match('^oe%-sig(%d)$'))\n\
  if n then eq.signal(1900261, n) end\n\
end\n";

async fn get(c: &mut mysql_async::Conn, p: &str, key: &str) -> String {
    c.query_first::<String, _>(format!(
        "SELECT `value` FROM {p}data_buckets WHERE `key` LIKE '%oe:{key}'"
    ))
    .await
    .unwrap()
    .unwrap_or_default()
}

#[test]
fn proximity_box_say_flag_and_clear() {
    let files = [
        ("global/global_npc.lua", NPC.to_string()),
        ("global/global_player.lua", PLAYER.to_string()),
    ];
    let tweaks = vec![npc_type_sql(TYPE, "Oeprox", "", "")];
    run_with_quests(tweaks, &files, |st| async move {
        let p = st.prefix.clone();
        let mut c = st.conn().await;
        let mut gm = st.new_gm("proxgm", "Proxgm").await;
        st.enter(&mut gm, "Proxgm").await;
        let (x, y, z) = {
            let m = gm.model();
            (m.me.x, m.me.y, m.me.z)
        };
        gm.say(&format!("#npctypespawn {TYPE}"));
        eq_bot::time::sleep(Duration::from_millis(2500)).await;
        // out of the box (20 either way) and back in
        walk(&gm, x + 120.0, y, z).await;
        eq_bot::time::sleep(Duration::from_millis(1500)).await;
        walk(&gm, x, y, z).await;
        eq_bot::time::sleep(Duration::from_millis(1500)).await;
        let (enter, exit) = (
            get(&mut c, &p, "enter").await,
            get(&mut c, &p, "exit").await,
        );
        assert!(exit.parse::<u32>().unwrap_or(0) >= 1, "exit: {exit:?}");
        assert!(enter.parse::<u32>().unwrap_or(0) >= 1, "enter: {enter:?}");
        // a line said inside the box with the say flag on
        gm.say("oe-prox1");
        eq_bot::time::sleep(Duration::from_millis(1500)).await;
        assert_eq!(get(&mut c, &p, "said").await, "oe-prox1");
        // disable_proximity_say: the lines after the signal are not proximity says
        gm.say("oe-sig2");
        eq_bot::time::sleep(Duration::from_millis(1500)).await;
        gm.say("oe-prox2");
        eq_bot::time::sleep(Duration::from_millis(1500)).await;
        // (the line that sent the signal was said while the flag was still on)
        assert_eq!(
            get(&mut c, &p, "said").await,
            "oe-sig2",
            "disable_proximity_say"
        );
        // enable_proximity_say: it is
        gm.say("oe-sig3");
        eq_bot::time::sleep(Duration::from_millis(1500)).await;
        gm.say("oe-prox3");
        eq_bot::time::sleep(Duration::from_millis(1500)).await;
        assert_eq!(
            get(&mut c, &p, "said").await,
            "oe-prox3",
            "enable_proximity_say"
        );
        // clear_proximity: walking out and in again raises nothing more
        gm.say("oe-sig1");
        eq_bot::time::sleep(Duration::from_millis(1500)).await;
        let before = (
            get(&mut c, &p, "enter").await,
            get(&mut c, &p, "exit").await,
        );
        walk(&gm, x + 120.0, y, z).await;
        eq_bot::time::sleep(Duration::from_millis(1500)).await;
        walk(&gm, x, y, z).await;
        eq_bot::time::sleep(Duration::from_millis(1500)).await;
        let after = (
            get(&mut c, &p, "enter").await,
            get(&mut c, &p, "exit").await,
        );
        assert_eq!(before, after, "clear_proximity");
    });
}

async fn walk(gm: &eq_bot::Bot, x: f32, y: f32, z: f32) {
    gm.move_to_and_wait(x, y, z, Duration::from_secs(30))
        .await
        .unwrap();
}

const AREAS: &str = "local function bump(k) eq.set_data('oe:' .. k, tostring((tonumber(eq.get_data('oe:' .. k)) or 0) + 1)) end\n\
function event_enter_area(e) bump('enter_n') eq.set_data('oe:enter_id', tostring(e.area_id)) eq.set_data('oe:trace', eq.get_data('oe:trace') .. ' E' .. e.area_id) end\n\
function event_leave_area(e) bump('leave_n') eq.set_data('oe:leave_id', tostring(e.area_id)) eq.set_data('oe:trace', eq.get_data('oe:trace') .. ' L' .. e.area_id) end\n\
function event_say(e)\n\
  local x, y = e.self:GetX(), e.self:GetY()\n\
  if e.message == 'oe-add' then\n\
    eq.add_area(1, 0, x - 20, x + 20, y - 20, y + 20, -2000, 2000)\n\
    eq.add_area(2, 0, x + 100, x + 140, y - 20, y + 20, -2000, 2000)\n\
  elseif e.message == 'oe-remove' then eq.remove_area(1)\n\
  elseif e.message == 'oe-clear' then eq.clear_areas()\n\
  end\n\
end\n";

/// `eq.remove_area` and `eq.clear_areas` against `QuestManager::RemoveArea` / `ClearAreas` (zone/questmgr.cpp): the
/// areas a script added tell the player entering and leaving them (`event_enter_area`, `event_leave_area`, `e.area_id`);
/// a removed area does not any more, and clearing takes them all.
#[test]
fn remove_area_and_clear_areas() {
    let files = [("global/global_player.lua", AREAS.to_string())];
    run_with_quests(vec![], &files, |st| async move {
        let p = st.prefix.clone();
        let mut c = st.conn().await;
        let mut gm = st.new_character("areabot", "Areabot").await;
        st.enter(&mut gm, "Areabot").await;
        let (x, y, z) = {
            let m = gm.model();
            (m.me.x, m.me.y, m.me.z)
        };
        gm.say("oe-add");
        eq_bot::time::sleep(Duration::from_millis(2500)).await;
        // out of area 1 into area 2 (the zone sees the player in area 1 at its first look)
        walk(&gm, x + 120.0, y, z).await;
        eq_bot::time::sleep(Duration::from_millis(3500)).await;
        assert_eq!(get(&mut c, &p, "trace").await, " E1 L1 E2");
        // remove_area(1): walking back leaves area 2 and enters nothing
        gm.say("oe-remove");
        eq_bot::time::sleep(Duration::from_millis(2500)).await;
        walk(&gm, x, y, z).await;
        eq_bot::time::sleep(Duration::from_millis(3500)).await;
        assert_eq!(
            get(&mut c, &p, "trace").await,
            " E1 L1 E2 L2",
            "area 1 is gone"
        );
        // clear_areas: area 2 is gone too
        gm.say("oe-clear");
        eq_bot::time::sleep(Duration::from_millis(2500)).await;
        walk(&gm, x + 120.0, y, z).await;
        eq_bot::time::sleep(Duration::from_millis(3500)).await;
        walk(&gm, x, y, z).await;
        eq_bot::time::sleep(Duration::from_millis(3500)).await;
        assert_eq!(
            get(&mut c, &p, "trace").await,
            " E1 L1 E2 L2",
            "no area is left"
        );
    });
}
