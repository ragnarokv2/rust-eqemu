//! What a merc is made of shows in the field. A merc in a group of three whose leader has the health enhancement
//! leadership AA at rank 3 has the type's hit points and 100 more (`Merc::CalcMaxHP`) once its bonuses are
//! calculated, and a buff landing on it keeps them (`Mob::CalcBonuses` runs the merc's own calculation); a merc whose `merc_inventory` puts a weapon
//! in its primary slot hits with that weapon, far above the type's own top damage of 4. Skips without
//! EQEMU_SERVER_DIR.

#[allow(dead_code, unused_imports)]
use crate::common;

use std::time::Duration;

use crate::merc_common::{dummy_type, engage, hire_prepared, spawn_dummy, tweaks};

const SCRIPT: &str = r#"
function event_say(e)
  if e.message ~= 'mercmax' then return end
  for _, mob in ipairs(eq.get_entity_list():GetMobList().entries) do
    if mob:IsMerc() then
      e.self:Message(15, 'MERCMAX ' .. mob:GetMaxHP())
    end
  end
end
"#;

#[test]
fn a_merc_keeps_the_hit_points_its_group_leader_gives_it_when_a_buff_lands() {
    crate::common::run_with_quests(
        tweaks(&[]),
        &[("global/global_player.lua", SCRIPT.to_string())],
        |st| async move {
            // the leader's health enhancement (leadership AA 11) at rank 3: +100 hit points to the group
            let (gm, merc, _name) = hire_prepared(
                &st,
                "mercgearo",
                "Mercgearo",
                2,
                1,
                &["INSERT INTO {p}character_leadership_abilities (id, slot, rank) VALUES ({id}, 11, 3)"],
            )
            .await;
            // a third member: the leadership counts from a group of three
            let mut third = st.new_character("mercgeart", "Mercgeart").await;
            st.enter(&mut third, "Mercgeart").await;
            let mut ev = third.events();
            gm.group_invite("Mercgeart");
            ev.wait_for(
                |e| matches!(e, eq_bot::Event::GroupInvite { .. }),
                Duration::from_secs(10),
            )
            .await
            .expect("the group invite");
            third.group_accept("Mercgearo");
            eq_bot::time::sleep(Duration::from_secs(2)).await;
            // the maximum now, then a buff (Courage: AC 10, max hit points +10) lands on the merc
            let ask = |gm: &eq_bot::Bot| {
                let seen =
                    gm.with_model(|m| m.texts.iter().filter(|t| t.starts_with("MERCMAX ")).count());
                gm.say("mercmax");
                seen
            };
            let read = |gm: &eq_bot::Bot| {
                gm.with_model(|m| {
                    m.texts
                        .iter()
                        .rev()
                        .find(|t| t.starts_with("MERCMAX "))
                        .and_then(|t| t["MERCMAX ".len()..].parse::<i64>().ok())
                })
                .unwrap()
            };
            let seen = ask(&gm);
            gm.wait_until(
                move |m| m.texts.iter().filter(|t| t.starts_with("MERCMAX ")).count() > seen,
                Duration::from_secs(10),
            )
            .await
            .expect("the script answers");
            let before = read(&gm);
            gm.target_id(merc);
            eq_bot::time::sleep(Duration::from_millis(800)).await;
            gm.say("#castspell 202");
            eq_bot::time::sleep(Duration::from_secs(3)).await;
            let seen = ask(&gm);
            gm.wait_until(
                move |m| m.texts.iter().filter(|t| t.starts_with("MERCMAX ")).count() > seen,
                Duration::from_secs(10),
            )
            .await
            .expect("the script answers again");
            let after = read(&gm);
            // the type's 100, the leader's 100 and the buff's 10 (before the fix the buff left the merc 110)
            assert!(
                after >= 210,
                "the buff does not take the leader's hit points away: {before} then {after}"
            );
            gm.camp(Duration::from_millis(500)).await.expect("camp");
        },
    );
}

#[test]
fn a_merc_with_a_weapon_in_its_primary_slot_hits_harder_than_its_type() {
    // template 4, the rogue (subtype 4): the type's damage is 1 to 4. The rows of `merc_inventory` fill its equipment from
    // slot 0 up in row order, so the weapon is the 14th row, which is the primary slot (13)
    let mut rows = String::new();
    for _ in 0..13 {
        rows.push_str("(4, 1001, 1, 255), ");
    }
    rows.push_str("(4, 31951, 1, 255)");
    let t = tweaks(&[
        &dummy_type(1900096, "Dummy_MercGear"),
        "INSERT IGNORE INTO {p}items SELECT * FROM items WHERE id IN (1001, 31951)",
        "UPDATE {p}items SET damage = 150, delay = 30 WHERE id = 31951",
        &format!(
            "INSERT INTO {{p}}merc_inventory (merc_subtype_id, item_id, min_level, max_level) VALUES {rows}"
        ),
    ]);
    crate::common::run_with(t, |st| async move {
        let (mut gm, merc, _name) = hire_prepared(&st, "mercgearw", "Mercgearw", 4, 1, &[]).await;
        let dummy = spawn_dummy(&mut gm, 1900096, "Dummy_MercGear").await;
        engage(&gm, dummy);
        gm.wait_until(
            move |m| {
                m.damage_seen.iter().any(|&(t, s, spell, dmg)| {
                    t == dummy && s == merc && spell == 0xFFFF && dmg > 4
                })
            },
            Duration::from_secs(90),
        )
        .await
        .unwrap_or_else(|e| {
            panic!(
                "the merc hit for more than its type's 4: {e:?} {:?}",
                gm.with_model(|m| m.damage_seen.clone())
            )
        });
        gm.auto_attack(false);
        gm.camp(Duration::from_millis(500)).await.expect("camp");
    });
}
