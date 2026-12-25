//! `eq.depop_with_timer` and `eq.depop` of the NPC owner against `QuestManager::depop_withtimer` and `depop`
//! (zone/questmgr.cpp), through the spawn point (zone/spawn2.cpp): `NPC::Depop(true)` is `Spawn2::DeathReset`, which
//! starts the respawn timer and writes it to `respawn_times` (the spawn point's id, the respawn time in seconds);
//! `Depop(false)` (what `eq.depop` does, at the end of the event) is `Spawn2::Depop`, which stops the spawn point
//! for good and writes nothing. Two spawn points of the zone, one NPC each; the global NPC script is in place before
//! the zone boots. Then `eq.clear_spawn_timers` (`Zone::ClearSpawnTimers`: the rows of the zone's spawn points go),
//! `eq.update_spawn_timer(id, ms)` (`UpdateRespawnTime(id, 0, ms / 1000)`: a row of that many seconds) and
//! `eq.repop_zone` (`Zone::Repop`: every spawn point is loaded again, with the respawn time its row holds, so a point
//! with a row waits and one without spawns; forced, `ClearSpawnTimers` comes first and all spawn). Runs a real
//! stack; skips without `EQEMU_SERVER_DIR`.

use std::time::Duration;

use crate::common::*;
use mysql_async::prelude::Queryable;

const A: u32 = 1900251;
const B: u32 = 1900252;
const SPAWN2_A: u32 = 91911;
const SPAWN2_B: u32 = 91912;
const RESPAWN: u32 = 7200;

#[test]
fn depop_with_timer_starts_the_spawn_timer_and_depop_does_not() {
    let files = vec![
        (
            "global/global_npc.lua",
            format!(
                "function event_spawn(e)\n  local t = e.self:GetNPCTypeID()\n  if t == {A} or t == {B} then eq.set_data('oe:n' .. t, tostring((tonumber(eq.get_data('oe:n' .. t)) or 0) + 1)) eq.set_timer('d', 1500) end\nend\nfunction event_timer(e)\n  eq.stop_timer('d')\n  local t = e.self:GetNPCTypeID()\n  if t == {A} then eq.depop_with_timer() else eq.depop() end\n  eq.set_data('oe:done' .. t, '1')\nend\n"
            ),
        ),
        (
            "global/global_player.lua",
            format!(
                "function event_say(e)\n  if e.message == 'oe-clear' then eq.clear_spawn_timers()\n  elseif e.message == 'oe-update' then eq.update_spawn_timer({SPAWN2_B}, 90000)\n  elseif e.message == 'oe-repop' then eq.repop_zone(false)\n  elseif e.message == 'oe-force' then eq.repop_zone(true)\n  end\nend\n"
            ),
        ),
    ];
    let mut tweaks = vec![];
    for (ty, group, sp2, name) in [
        (A, 91901, SPAWN2_A, "Oetimed"),
        (B, 91902, SPAWN2_B, "Oeplain"),
    ] {
        tweaks.push(format!(
            "INSERT INTO {{p}}npc_types (id, name, level, race, class, hp, gender, bodytype, mindmg, maxdmg) VALUES ({ty}, '{name}', 5, 1, 1, 100000, 1, 1, 0, 1)"
        ));
        tweaks.push(format!(
            "INSERT INTO {{p}}spawngroup (id, name) VALUES ({group}, 'oe_group_{group}')"
        ));
        tweaks.push(format!(
            "INSERT INTO {{p}}spawnentry (spawngroupID, npcID, chance) VALUES ({group}, {ty}, 100)"
        ));
        tweaks.push(format!(
            "INSERT INTO {{p}}spawn2 (id, spawngroupID, zone, version, x, y, z, heading, respawntime, variance) VALUES ({sp2}, {group}, '{{short}}', 0, 10, 20, 30, 0, {RESPAWN}, 0)"
        ));
    }
    run_with_quests(tweaks, &files, |st| async move {
        let p = st.prefix.clone();
        let mut c = st.conn().await;
        // a zone with nobody in it does not run its spawn points
        let mut bot = st.new_character("depopbot", "Depopbot").await;
        st.enter(&mut bot, "Depopbot").await;
        let mut done = 0;
        for _ in 0..200 {
            done = c
                .query_first::<i64, _>(format!(
                    "SELECT COUNT(*) FROM {p}data_buckets WHERE `key` LIKE '%oe:done%'"
                ))
                .await
                .unwrap()
                .unwrap_or(0);
            if done == 2 {
                break;
            }
            eq_bot::time::sleep(Duration::from_millis(300)).await;
        }
        assert_eq!(done, 2, "the two NPCs never depopped");
        let step = 4500u64;
        // the depop of the event is applied when it ends
        eq_bot::time::sleep(Duration::from_millis(1500)).await;
        // only the depop with a timer writes the respawn time
        assert_eq!(rows(&mut c, &p).await, vec![(SPAWN2_A, RESPAWN)]);
        assert_eq!(spawns(&mut c, &p).await, format!("n{A}=1,n{B}=1"));
        // ClearSpawnTimers: the rows of the spawn points of the zone go
        bot.say("oe-clear");
        eq_bot::time::sleep(Duration::from_millis(step)).await;
        assert_eq!(rows(&mut c, &p).await, vec![], "eq.clear_spawn_timers");
        // update_spawn_timer(id, 90000): a row of 90 seconds
        bot.say("oe-update");
        eq_bot::time::sleep(Duration::from_millis(step)).await;
        assert_eq!(
            rows(&mut c, &p).await,
            vec![(SPAWN2_B, 90)],
            "eq.update_spawn_timer"
        );
        // repop_zone(false): the points load again; B waits for the 90 seconds of its row, A has none: it spawns
        bot.say("oe-repop");
        eq_bot::time::sleep(Duration::from_millis(step + 2000)).await;
        assert_eq!(
            spawns(&mut c, &p).await,
            format!("n{A}=2,n{B}=1"),
            "eq.repop_zone"
        );
        // repop_zone(true): ClearSpawnTimers first, so B spawns too
        bot.say("oe-force");
        eq_bot::time::sleep(Duration::from_millis(step + 2000)).await;
        assert_eq!(
            spawns(&mut c, &p).await,
            format!("n{A}=3,n{B}=2"),
            "eq.repop_zone(true)"
        );
    });
}

/// the respawn times of the two spawn points
async fn rows(c: &mut mysql_async::Conn, p: &str) -> Vec<(u32, u32)> {
    c.query(format!(
        "SELECT id, duration FROM {p}respawn_times WHERE id IN ({SPAWN2_A}, {SPAWN2_B}) ORDER BY id"
    ))
    .await
    .unwrap()
}

/// how many times each of the two NPC types spawned, as "n<type>=<count>,..."
async fn spawns(c: &mut mysql_async::Conn, p: &str) -> String {
    let rows: Vec<(String, String)> = c
        .query(format!(
            "SELECT `key`, `value` FROM {p}data_buckets WHERE `key` LIKE '%oe:n{A}' OR `key` LIKE '%oe:n{B}' ORDER BY `key`"
        ))
        .await
        .unwrap();
    rows.into_iter()
        .map(|(k, v)| format!("{}={v}", k.rsplit("oe:").next().unwrap()))
        .collect::<Vec<_>>()
        .join(",")
}

const C: u32 = 1900253;
const SPAWN2_C: u32 = 91913;
const SPAWN2_D: u32 = 91923;
const SPAWN2_E: u32 = 91924;

/// `eq.spawn_from_spawn2`, `eq.add_spawn_point` and `eq.remove_spawn_point` against `QuestManager::spawn_from_spawn2`
/// (zone/questmgr.cpp) and `lua_add_spawn_point` / `lua_remove_spawn_point` (zone/lua_general.cpp): a spawn point
/// that waits for its respawn time spawns its NPC on demand and loses the respawn row; a spawn point added by a
/// script (every field of the table but a few optional ones is required) spawns at once with the group it names and
/// is found by its id; one that is removed gives its NPC up (`Spawn2::ForceDespawn`).
#[test]
fn spawn_from_spawn2_add_and_remove_a_spawn_point() {
    let files = vec![(
        "global/global_player.lua",
        format!(
            "local function count() eq.set_data('oe:count', tostring(eq.count_spawned_npcs({{{C}}}))) end\n\
function event_say(e)\n\
  if e.message == 'oe-spawn' then eq.spawn_from_spawn2({SPAWN2_C})\n\
  elseif e.message == 'oe-add' then\n\
    eq.add_spawn_point({{spawn2_id = {SPAWN2_D}, spawngroup_id = 91903, x = e.self:GetX() + 30, y = e.self:GetY() + 30, z = e.self:GetZ(), heading = 0, respawn = 7200, variance = 0}})\n\
    eq.add_spawn_point({{spawn2_id = {SPAWN2_E}, spawngroup_id = 91903, x = e.self:GetX() + 40, y = e.self:GetY() + 40, z = e.self:GetZ(), heading = 0, respawn = 7200}})\n\
  elseif e.message == 'oe-remove' then eq.remove_spawn_point({SPAWN2_D})\n\
  elseif e.message == 'oe-count' then\n\
    count()\n\
    local ids = {{}}\n\
    for _, s in ipairs(eq.get_entity_list():GetSpawnList().entries) do local id = s:GetID() if id >= 91900 and id < 92000 then ids[#ids + 1] = id end end\n\
    table.sort(ids)\n\
    eq.set_data('oe:points', table.concat(ids, ','))\n\
    local n = eq.get_entity_list():GetNPCByNPCTypeID({C})\n\
    eq.set_data('oe:spid', n.valid and tostring(n:GetSpawnPointID()) or 'none')\n\
  end\n\
end\n"
        ),
    )];
    let tweaks = vec![
        format!(
            "INSERT INTO {{p}}npc_types (id, name, level, race, class, hp, gender, bodytype, mindmg, maxdmg) VALUES ({C}, 'Oewaiting', 5, 1, 1, 100000, 1, 1, 0, 1)"
        ),
        "INSERT INTO {p}spawngroup (id, name) VALUES (91903, 'oe_group_91903')".to_string(),
        format!(
            "INSERT INTO {{p}}spawnentry (spawngroupID, npcID, chance) VALUES (91903, {C}, 100)"
        ),
        format!(
            "INSERT INTO {{p}}spawn2 (id, spawngroupID, zone, version, x, y, z, heading, respawntime, variance) VALUES ({SPAWN2_C}, 91903, '{{short}}', 0, 10, 20, 30, 0, {RESPAWN}, 0)"
        ),
        // the point waits for its time (a row whose expire_at is past is cleared at the zone's boot)
        format!(
            "INSERT INTO {{p}}respawn_times (id, start, duration, expire_at, instance_id) VALUES ({SPAWN2_C}, {now}, {RESPAWN}, {now} + {RESPAWN}, 0)",
            now = eq_clock::sql_unix_time()
        ),
    ];
    run_with_quests(tweaks, &files, |st| async move {
        let p = st.prefix.clone();
        let mut c = st.conn().await;
        let mut bot = st.new_character("pointbot", "Pointbot").await;
        st.enter(&mut bot, "Pointbot").await;
        eq_bot::time::sleep(Duration::from_millis(3000)).await;
        let ask = |bot: &mut eq_bot::Bot, what: &str| bot.say(what);
        ask(&mut bot, "oe-count");
        eq_bot::time::sleep(Duration::from_millis(2500)).await;
        // waiting: no NPC of the type; the point is in the zone's list
        assert_eq!(
            get(&mut c, &p, "count").await,
            "0",
            "the waiting spawn point"
        );
        assert_eq!(get(&mut c, &p, "points").await, SPAWN2_C.to_string());
        // spawn_from_spawn2: the NPC is made, the respawn row goes, the NPC knows its spawn point
        ask(&mut bot, "oe-spawn");
        eq_bot::time::sleep(Duration::from_millis(2500)).await;
        ask(&mut bot, "oe-count");
        eq_bot::time::sleep(Duration::from_millis(2500)).await;
        assert_eq!(get(&mut c, &p, "count").await, "1", "spawn_from_spawn2");
        assert_eq!(get(&mut c, &p, "spid").await, SPAWN2_C.to_string());
        let rows: Vec<(u32,)> = c
            .query(format!(
                "SELECT id FROM {p}respawn_times WHERE id = {SPAWN2_C}"
            ))
            .await
            .unwrap();
        assert!(rows.is_empty(), "spawn_from_spawn2 clears the respawn row");
        // add_spawn_point: the table without `variance` adds nothing, the full one spawns at once
        ask(&mut bot, "oe-add");
        eq_bot::time::sleep(Duration::from_millis(4000)).await;
        ask(&mut bot, "oe-count");
        eq_bot::time::sleep(Duration::from_millis(2500)).await;
        assert_eq!(
            get(&mut c, &p, "points").await,
            format!("{SPAWN2_C},{SPAWN2_D}"),
            "add_spawn_point"
        );
        assert_eq!(
            get(&mut c, &p, "count").await,
            "2",
            "the added point spawned"
        );
        // remove_spawn_point: the point goes and gives its NPC up
        ask(&mut bot, "oe-remove");
        eq_bot::time::sleep(Duration::from_millis(3000)).await;
        ask(&mut bot, "oe-count");
        eq_bot::time::sleep(Duration::from_millis(2500)).await;
        assert_eq!(
            get(&mut c, &p, "points").await,
            SPAWN2_C.to_string(),
            "remove_spawn_point"
        );
        assert_eq!(
            get(&mut c, &p, "count").await,
            "1",
            "the removed point's NPC is gone"
        );
    });
}

/// the value of the data bucket `oe:<key>`
async fn get(c: &mut mysql_async::Conn, p: &str, key: &str) -> String {
    c.query_first::<String, _>(format!(
        "SELECT `value` FROM {p}data_buckets WHERE `key` LIKE '%oe:{key}'"
    ))
    .await
    .unwrap()
    .unwrap_or_default()
}
