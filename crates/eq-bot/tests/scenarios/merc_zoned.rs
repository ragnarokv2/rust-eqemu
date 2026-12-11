//! M4 of docs/bots-mercs-plan.md: a merc is suspended by its owner (`Client::SuspendMercCommand`,
//! `Merc::Suspend`), stays suspended when the owner zones (`Client::SpawnMercOnZone`, zone/merc.cpp), and
//! comes back with `Merc::Unsuspend` in the new zone with the stance and the hit points it had. The owner
//! sees the merc's spawn go, stay away across the zone change and return; a quest script reads the stance
//! with `Merc:GetStance`. The zone point row is that of `bot_zoned.rs`. Skips without EQEMU_SERVER_DIR.

#[allow(dead_code, unused_imports)]
use crate::common;

use std::time::Duration;

use crate::merc_common::tweaks;
use eq_rof2::ops;

#[test]
fn a_suspended_merc_returns_after_zoning_with_its_stance_and_hit_points() {
    let quest = "function event_say(e)\n\
  if e.message ~= 'mercstance' then return end\n\
  for _, mob in ipairs(eq.get_entity_list():GetMobList().entries) do\n\
    if mob:IsMerc() then\n\
      e.self:Message(15, string.format('MERCSTANCE %d', mob:CastToMerc():GetStance()))\n\
    end\n\
  end\n\
end\n";
    let t = tweaks(&[
        "INSERT INTO {p}zone_points (zone, number, y, x, z, heading, target_zone_id, target_x, target_y, target_z, target_heading, client_version_mask) \
         SELECT '{short}', 90, y, x, z, 0, 3, 10, 10, 3, 0, 4294967295 FROM {p}start_zones WHERE zone_id = {zid} LIMIT 1",
    ]);
    crate::common::run_with_quests(
        t,
        &[("global/global_player.lua", quest.to_string())],
        |st| async move {
            if st.zid == 3 {
                eq_bot::skip("start zone 3 is the zone the owner zones to");
                return;
            }
            let (gm, merc, name) = crate::merc_common::hire(&st, "merczoned", "Merczoned", 1).await;
            // a wounded merc, on the second stance of its template (OP_MercenaryCommand: the slot of the stance)
            gm.target_id(merc);
            gm.say("#damage 30");
            gm.wait_until(
                move |m| m.spawns.get(&merc).is_some_and(|s| s.info.hp_pct < 100),
                Duration::from_secs(10),
            )
            .await
            .expect("the merc is hurt");
            let hurt = gm.with_model(|m| m.spawns[&merc].info.hp_pct);
            let mut cmd = Vec::new();
            for v in [1u32, 1] {
                cmd.extend_from_slice(&v.to_le_bytes());
            }
            gm.send_raw(ops::OP_MercenaryCommand, cmd);
            tokio::time::sleep(Duration::from_millis(500)).await;
            gm.say("mercstance");
            gm.wait_until(
                |m| m.texts.iter().any(|t| t == "MERCSTANCE 3"),
                Duration::from_secs(10),
            )
            .await
            .unwrap_or_else(|e| {
                panic!(
                    "the merc took the stance: {e:?} {:?}",
                    gm.with_model(|m| m.texts.clone())
                )
            });

            // OP_MercenarySuspendRequest: the merc goes away
            gm.send_raw(ops::OP_MercenarySuspendRequest, 1u32.to_le_bytes().to_vec());
            gm.wait_until(
                move |m| !m.spawns.contains_key(&merc),
                Duration::from_secs(15),
            )
            .await
            .expect("the suspended merc is gone");

            // the owner zones; the merc stays suspended
            gm.zone_to(3, 0);
            gm.wait_until(
                |m| m.me.zone_id == 3 && m.zoned_in(),
                Duration::from_secs(30),
            )
            .await
            .expect("the owner zoned");
            // `Mercs:SuspendIntervalMS`: a merc cannot be unsuspended at once; the zone change took part of it
            tokio::time::sleep(Duration::from_secs(10)).await;
            gm.with_model(|m| {
                assert!(
                    !m.spawns.values().any(|s| s.info.name == name),
                    "a suspended merc does not zone in"
                )
            });

            // the second request unsuspends it, in zone 3
            gm.send_raw(ops::OP_MercenarySuspendRequest, 0u32.to_le_bytes().to_vec());
            gm.wait_until(
                |m| m.spawns.values().any(|s| s.info.name == name),
                Duration::from_secs(30),
            )
            .await
            .unwrap_or_else(|e| {
                panic!(
                    "the merc is back: {e:?} {:?}",
                    gm.with_model(|m| m.texts.clone())
                )
            });
            let back = gm.with_model(|m| {
                m.spawns
                    .values()
                    .find(|s| s.info.name == name)
                    .unwrap()
                    .info
                    .hp_pct
            });
            assert!(
                back <= hurt + 5,
                "the merc keeps its wound: {hurt}% before, {back}% after"
            );
            assert!(back < 100, "the merc did not come back at full health");
            assert!(
                back + 5 >= hurt,
                "the merc keeps its wound: {hurt}% before, {back}% after"
            );
            gm.say("mercstance");
            gm.wait_until(
                |m| m.texts.iter().filter(|t| *t == "MERCSTANCE 3").count() >= 2,
                Duration::from_secs(10),
            )
            .await
            .unwrap_or_else(|e| {
                panic!(
                    "the stance is kept: {e:?} {:?}",
                    gm.with_model(|m| m.texts.clone())
                )
            });
        },
    );
}
