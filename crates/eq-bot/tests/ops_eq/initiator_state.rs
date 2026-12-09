//! `eq.*` calls that act on or read the initiator (the connecting player in a global player script): the title
//! sets (`Client::EnableTitle` / `CheckTitle` / `RemoveTitle`: enabling twice keeps one, removing what is not
//! enabled does nothing; the changes are read in a second event), `eq.get_level` (`QuestManager::getlevel`: 0 the player's level, 1 and 2 the group and
//! raid average, 0 with none, 3 the first that exists else the player's, 4 the second level, any other 0),
//! `eq.get_initiator` and the quest objects that a player event has no owner for. Runs a real stack; skips without
//! `EQEMU_SERVER_DIR`.

use crate::common::*;
use crate::harness::run_phased;

#[test]
fn titles_levels_and_initiator() {
    run_with(vec![], |st| async move {
        let setup = [
            "eq.enable_title(5) eq.enable_title(5) eq.remove_title(6) eq.enable_title(7) eq.remove_title(7)",
        ];
        let cases: Vec<(String, String)> = [
            ("eq.check_title(5)", "true"),
            ("eq.check_title(6)", "false"),
            ("eq.check_title(7)", "false"),
            ("eq.get_level(0) == e.self:GetLevel()", "true"),
            ("eq.get_level(1)", "0"),
            ("eq.get_level(2)", "0"),
            ("eq.get_level(3) == e.self:GetLevel()", "true"),
            // the second level (m_pp.level2) of a new character is 0
            ("eq.get_level(4)", "0"),
            ("eq.get_level(5)", "0"),
            (
                "eq.get_initiator():GetCleanName() == e.self:GetCleanName()",
                "true",
            ),
            (
                "eq.get_initiator():CharacterID() == e.self:CharacterID()",
                "true",
            ),
            // a player event is run with the player as its owner
            (
                "eq.get_owner():GetCleanName() == e.self:GetCleanName()",
                "true",
            ),
        ]
        .iter()
        .map(|(e, w)| (e.to_string(), w.to_string()))
        .collect();
        run_phased(&st, "Initiatorone", "", &setup, &cases).await;
    });
}
