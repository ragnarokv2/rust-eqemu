//! `eq.do_augment_slots_match`, `eq.does_augment_fit` and `eq.does_augment_fit_slot` against
//! `QuestManager::DoAugmentSlotsMatch` / `DoesAugmentFit` (zone/questmgr.cpp) and `ItemInstance::AvailableAugmentSlot` /
//! `IsAugmentSlotAvailable` (common/item_instance.cpp). Two items match when the six augment slot types are the
//! same; an unknown item does not match. An augment fits the first free, visible socket of the item whose slot type
//! bit is in the augment's type mask (the socket index, -1 when none; -1 too for an unknown augment or item); asked
//! for one socket, that socket or -1. Cloth Veil (1002) has one socket of type 7; Stone of Power (32940) is type 7
//! (mask 64), Stone Eye of the Guardian (28695) types 7 and 8 (192), Tricorne Hat Ornament (18750) type 21.
//! Runs a real stack; skips without `EQEMU_SERVER_DIR`.

use crate::common::*;
use crate::harness::run_phased;

#[test]
fn augment_slots_and_fit() {
    let tweaks = vec![
        "INSERT IGNORE INTO {p}items SELECT * FROM items WHERE id IN (1002, 1003, 1074, 32940, 28695, 18750)"
            .to_string(),
    ];
    run_with(tweaks, |st| async move {
        let setup = ["e.self:SummonItem(1002)"];
        // the starting items hold the first general slots: look for the veil
        let inst = "veil(e)";
        let cases: Vec<(String, String)> = [
            ("tostring(veil(e):GetID())", "1002"),
            // the same sockets, different ones, unknown items
            ("tostring(eq.do_augment_slots_match(1002, 1003))", "true"),
            ("tostring(eq.do_augment_slots_match(1002, 1074))", "false"),
            (
                "tostring(eq.do_augment_slots_match(1002, 99999999))",
                "false",
            ),
            (
                "tostring(eq.do_augment_slots_match(99999999, 1002))",
                "false",
            ),
        ]
        .iter()
        .map(|(e, w)| (e.to_string(), w.to_string()))
        .chain(
            [
                // the first socket takes the two stones of type 7, not the type 21 ornament, not an unknown augment
                (format!("eq.does_augment_fit({inst}, 32940)"), "0"),
                (format!("eq.does_augment_fit({inst}, 28695)"), "0"),
                (format!("eq.does_augment_fit({inst}, 18750)"), "-1"),
                (format!("eq.does_augment_fit({inst}, 99999999)"), "-1"),
                // one socket asked for: it or -1
                (format!("eq.does_augment_fit_slot({inst}, 32940, 0)"), "0"),
                (format!("eq.does_augment_fit_slot({inst}, 32940, 1)"), "-1"),
                (format!("eq.does_augment_fit_slot({inst}, 18750, 0)"), "-1"),
                // 255 is "any socket"
                (format!("eq.does_augment_fit_slot({inst}, 32940, 255)"), "0"),
            ]
            .map(|(e, w)| (e, w.to_string())),
        )
        .collect();
        let prelude = "local function veil(e)\n  for s = 23, 34 do\n    local i = e.self:GetInventory():GetItem(s)\n    if i.valid and i:GetID() == 1002 then return i end\n  end\n  return e.self:GetInventory():GetItem(0)\nend\n";
        run_phased(&st, "Augfit", prelude, &setup, &cases).await;
    });
}
