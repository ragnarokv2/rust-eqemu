//! `eq.get_aa_name` against `Zone::GetAAName` (zone/zone.cpp: the name of the ability a rank belongs to, "" for
//! rank 0 or an unknown rank) with a real ability of two ranks (Eyes Wide Open), and the experience modifier writes of a character
//! (`eq.set_exp_modifier_by_char_id` / `set_aa_exp_modifier_by_char_id`), read back with the getters of the same
//! scope. Runs a real stack; skips without `EQEMU_SERVER_DIR`.

use std::time::Duration;

use crate::common::*;
use crate::harness::run_phased;
use mysql_async::prelude::Queryable;

#[test]
fn aa_names_and_exp_modifiers() {
    // one real ability with two ranks: Eyes Wide Open (the AA tables are empty copies)
    let tweaks = vec![
        "INSERT INTO {p}aa_ability SELECT * FROM aa_ability WHERE id = 938".to_string(),
        "INSERT INTO {p}aa_ranks SELECT * FROM aa_ranks WHERE id IN (12636, 12637)".to_string(),
        "INSERT INTO {p}aa_rank_effects SELECT * FROM aa_rank_effects WHERE rank_id IN (12636, 12637)".to_string(),
        "UPDATE {p}aa_ranks SET expansion = 0".to_string(),
        // the zone loads no AA at all when the prerequisite table is empty
        "INSERT INTO {p}aa_rank_prereqs (rank_id, aa_id, points) VALUES (12637, 938, 1)".to_string(),
    ];
    run_with(tweaks, |st| async move {
        let setup = [
            "local c, z = e.self:CharacterID(), eq.get_zone_id()",
            "eq.set_exp_modifier_by_char_id(c, z, 0.5)",
            "eq.set_aa_exp_modifier_by_char_id(c, z, 0.25)",
        ];
        let cases: Vec<(String, String)> = [
            ("eq.get_aa_name(12636)", "Eyes Wide Open"),
            ("eq.get_aa_name(12637)", "Eyes Wide Open"),
            ("eq.get_aa_name(9999)", ""),
            ("eq.get_aa_name(0)", ""),
            // ZoneDatabase::SetAAEXPModifierByCharID writes the zone cache (1) next to the new aa value, so the second call undid the first
            (
                "eq.get_exp_modifier_by_char_id(e.self:CharacterID(), eq.get_zone_id())",
                "1",
            ),
            (
                "eq.get_aa_exp_modifier_by_char_id(e.self:CharacterID(), eq.get_zone_id())",
                "0.25",
            ),
            // another zone keeps the default of 1
            (
                "eq.get_exp_modifier_by_char_id(e.self:CharacterID(), 1)",
                "1",
            ),
        ]
        .iter()
        .map(|(e, w)| (e.to_string(), w.to_string()))
        .collect();
        run_phased(&st, "Aaexpone", "", &setup, &cases).await;
    });
}

/// `Client:RefundAA` with a row stored under a later rank of the ability (the load takes it too): the row goes
/// with the refund, or the ability would be back at the next login with its points already returned.
#[test]
fn aa_refund_leaves_no_row_of_a_later_rank() {
    // Innate Strength: five ranks of cost 1, ids 2 to 6
    let tweaks = vec![
        "INSERT IGNORE INTO {p}aa_ability SELECT * FROM aa_ability WHERE id = 1".to_string(),
        "INSERT IGNORE INTO {p}aa_ranks SELECT * FROM aa_ranks WHERE id BETWEEN 2 AND 6"
            .to_string(),
        "UPDATE {p}aa_ranks SET expansion = 0".to_string(),
        // the zone loads no AA at all when the effect or the prerequisite table is empty
        "INSERT IGNORE INTO {p}aa_rank_effects SELECT * FROM aa_rank_effects WHERE rank_id BETWEEN 2 AND 6".to_string(),
        "INSERT INTO {p}aa_rank_prereqs (rank_id, aa_id, points) VALUES (6, 1, 1)".to_string(),
    ];
    let script = r#"function event_say(e)
  if e.message == "grant" then
    e.self:SetLevel(60); e.self:SetAAPoints(10); e.self:GrantAlternateAdvancementAbility(1, 2, false); e.self:Save()
  elseif e.message == "refund" then
    e.self:RefundAA(); e.self:Save()
  end
end
"#;
    let files = [("global/global_player.lua", script.to_string())];
    run_with_quests(tweaks, &files, |st| async move {
        let p = st.prefix.clone();
        let mut c = st.conn().await;
        let mut bot = st.new_character("aaback", "Aaback").await;
        st.enter(&mut bot, "Aaback").await;
        let cid: u32 = c
            .query_first(format!(
                "SELECT id FROM {p}character_data WHERE name = 'Aaback'"
            ))
            .await
            .unwrap()
            .unwrap();
        let settle = async |c: &mut mysql_async::Conn, want: (i64, i64)| {
            let mut have = None;
            for _ in 0..50 {
                // (points, rows of the ability)
                have = c
                    .query_first(format!(
                        "SELECT aa_points, (SELECT COUNT(*) FROM {p}character_alternate_abilities WHERE id = {cid}) \
                         FROM {p}character_data WHERE id = {cid}"
                    ))
                    .await
                    .unwrap();
                if have == Some(want) {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(300)).await;
            }
            assert_eq!(have, Some(want), "(aa points, ability rows)");
        };
        bot.say("grant");
        settle(&mut c, (8, 1)).await;
        c.query_drop(format!(
            "INSERT INTO {p}character_alternate_abilities (id, aa_id, aa_value, charges) VALUES ({cid}, 3, 1, 0)"
        ))
        .await
        .unwrap();
        bot.say("refund");
        settle(&mut c, (10, 0)).await;
    });
}
