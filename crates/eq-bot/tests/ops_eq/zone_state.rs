//! Small state calls of `eq`: the auto-login character name of an account (`AccountRepository::Get/SetAutoLogin
//! CharacterNameByAccountID`: false for an account that does not exist, "" read back), the hotzone flag
//! (`Zone::IsHotzone` / `SetIsHotzone`), a content flag set by name (`WorldContentService::SetContentFlag`) and
//! the quest globals of the player (`QGlobalCache::GetQGlobals`). The writes run in the connect event and are read
//! in a later one. Runs a real stack; skips without `EQEMU_SERVER_DIR`.

use crate::common::*;
use crate::harness::run_phased;

#[test]
fn account_hotzone_content_flag_and_qglobals() {
    run_with(vec![], |st| async move {
        let setup = [
            "local a = e.self:AccountID()",
            "eq.set_data('oe:hot0', tostring(eq.is_hotzone()))",
            "eq.set_data('oe:set1', tostring(eq.set_auto_login_character_name_by_account_id(a, 'Autoname')))",
            "eq.set_data('oe:set2', tostring(eq.set_auto_login_character_name_by_account_id(987654, 'Nobody')))",
            "eq.set_hotzone(true)",
            "eq.set_content_flag('oeflag', true)",
            "eq.set_global('oeqg', 'v', 2, 'F')",
        ];
        let cases: Vec<(String, String)> = [
            ("eq.get_data('oe:hot0')", "false"),
            ("eq.is_hotzone()", "true"),
            ("eq.get_data('oe:set1')", "true"),
            ("eq.get_data('oe:set2')", "false"),
            (
                "eq.get_auto_login_character_name_by_account_id(e.self:AccountID())",
                "Autoname",
            ),
            ("eq.get_auto_login_character_name_by_account_id(987654)", ""),
            ("eq.is_content_flag_enabled('oeflag')", "true"),
            ("eq.is_content_flag_enabled('oeother')", "false"),
            ("eq.get_qglobals(e.self)['oeqg']", "v"),
        ]
        .iter()
        .map(|(e, w)| (e.to_string(), w.to_string()))
        .collect();
        run_phased(&st, "Zonestateone", "", &setup, &cases).await;
    });
}
