//! `eq.merchant_set_item` and `eq.merchant_count_item` against `QuestManager::MerchantSetItem` / `MerchantCountItem`
//! and `Zone::SaveTempItem` (zone/questmgr.cpp, zone.cpp): a merchant NPC (class 41, found by its type) gets an item
//! in its temporary list with the quantity given (0 without one), the same item again REPLACES the quantity (a quantity
//! of 0 takes it off the list), an item of the merchant's own list stays off the temporary one (once that list is
//! loaded), an unknown item or an NPC that is no merchant does nothing; the count is the quantity of the temporary list (0 when it has none). Runs a real stack;
//! skips without `EQEMU_SERVER_DIR`.

use crate::common::*;
use crate::harness::run_phased;

const MERCHANT: u32 = 1900281;
const PLAIN: u32 = 1900282;
const LIST: u32 = 91501;

#[test]
fn temporary_merchant_items() {
    let tweaks = vec![
        "INSERT IGNORE INTO {p}items SELECT * FROM items WHERE id IN (1002, 1003, 1210, 1074)"
            .to_string(),
        format!(
            "INSERT INTO {{p}}npc_types (id, name, level, race, class, hp, gender, bodytype, merchant_id) VALUES ({MERCHANT}, 'Oemerchant', 5, 1, 41, 100, 0, 1, {LIST})"
        ),
        format!(
            "INSERT INTO {{p}}npc_types (id, name, level, race, class, hp, gender, bodytype, merchant_id) VALUES ({PLAIN}, 'Oeplain', 5, 1, 1, 100, 0, 1, {LIST})"
        ),
        // the merchant's own list holds 1003
        format!("INSERT INTO {{p}}merchantlist (merchantid, slot, item) VALUES ({LIST}, 1, 1003)"),
    ];
    run_with(tweaks, |st| async move {
        let pos = "local x, y, z = e.self:GetX(), e.self:GetY(), e.self:GetZ()";
        let spawn_m = format!("eq.spawn2({MERCHANT}, 0, 0, x + 5, y, z, 0)");
        let spawn_p = format!("eq.spawn2({PLAIN}, 0, 0, x + 9, y, z, 0)");
        let m = |c: &str| c.replace("M", &MERCHANT.to_string());
        let calls = [
            // a new item with a quantity; the same one again replaces it
            m("eq.merchant_set_item(M, 1002, 5)"),
            m("eq.merchant_set_item(M, 1002, 9)"),
            // a quantity of 0 (the default) takes it off the list again
            m("eq.merchant_set_item(M, 1210, 5)"),
            m("eq.merchant_set_item(M, 1210)"),
            // an item of the merchant's own list (that list is read when the zone boots or a client opens the
            // merchant: for one spawned by a script and not yet opened it is empty, so the item is put in the
            // temporary list as any other), an unknown item
            m("eq.merchant_set_item(M, 1003, 7)"),
            m("eq.merchant_set_item(M, 99999999, 7)"),
            // an NPC that is no merchant
            format!("eq.merchant_set_item({PLAIN}, 1002, 3)"),
        ];
        let mut setup: Vec<&str> = vec![pos, spawn_m.as_str(), spawn_p.as_str()];
        setup.extend(calls.iter().map(String::as_str));
        let cases: Vec<(String, String)> = [
            (m("eq.merchant_count_item(M, 1002)"), "9"),
            (m("eq.merchant_count_item(M, 1210)"), "0"),
            (m("eq.merchant_count_item(M, 1003)"), "7"),
            (m("eq.merchant_count_item(M, 99999999)"), "0"),
            (m("eq.merchant_count_item(M, 1074)"), "0"),
            (format!("eq.merchant_count_item({PLAIN}, 1002)"), "0"),
            ("eq.merchant_count_item(4242, 1002)".to_string(), "0"),
        ]
        .map(|(e, w)| (e, w.to_string()))
        .to_vec();
        run_phased(&st, "Merchtemp", "", &setup, &cases).await;
    });
}
