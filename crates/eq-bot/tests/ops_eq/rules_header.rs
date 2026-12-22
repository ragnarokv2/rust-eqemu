//! `eq.set_rule` / `eq.get_rule` against `RuleManager::SetRule` / `GetRule` (common/rulesys.cpp: a known rule takes
//! the text as its value, an unknown name changes nothing and reads ""), and calls that act on the zone as a whole
//! (`update_zone_header`, `reloadzonestaticdata`, `process_mobs_while_zone_empty`, `clear_npctype_cache`), which
//! must not raise an error. The rule is set in the connect event and read in a later one. Runs a real stack; skips
//! without `EQEMU_SERVER_DIR`.

use crate::common::*;
use crate::harness::run_phased;

#[test]
fn rules_and_zone_wide_calls() {
    run_with(vec![], |st| async move {
        let prelude = "local bad = ''\nlocal function ck(name, f) local ok, err = pcall(f) if not ok then bad = bad .. name .. ': ' .. tostring(err) .. ' ' end end";
        let setup = [
            "eq.set_data('oe:rule0', eq.get_rule('Zone:FishingChance'))",
            "eq.set_rule('Nosuch:Rule', '1')",
            "ck('header', function() eq.update_zone_header('ztype', '1') eq.update_zone_header('fog_red', '9') eq.update_zone_header('nosuchfield', '1') end)",
            "ck('reload', function() eq.reloadzonestaticdata() end)",
            // after the reload: it loads the "default" rule set again (Zone::ReloadStaticData ->
            // WorldContentService::SetExpansionContext -> RuleManager::LoadRules, zone.cpp:1234)
            "eq.set_rule('Zone:FishingChance', '777')",
            "ck('idle', function() eq.process_mobs_while_zone_empty(true) eq.process_mobs_while_zone_empty(false) end)",
            "ck('npctype', function() eq.clear_npctype_cache(0) end)",
            "eq.set_data('oe:cerr', bad)",
        ];
        let cases: Vec<(String, String)> = [
            ("eq.get_rule('Zone:FishingChance')", "777"),
            ("tostring(eq.get_data('oe:rule0') ~= '777')", "true"),
            ("eq.get_rule('Nosuch:Rule')", ""),
            ("eq.get_data('oe:cerr')", ""),
        ]
        .iter()
        .map(|(e, w)| (e.to_string(), w.to_string()))
        .collect();
        run_phased(&st, "Ruleone", prelude, &setup, &cases).await;
    });
}
