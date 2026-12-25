//! lua_general.cpp / lua_item.cpp / lua_hate_list.cpp: `RuleI.Get`, `RuleR.Get`, `RuleB.Get` and `RuleS.Get` (a rule by
//! its place in its kind's list: the scenario sets one rule of each kind to a value of its own and a script finds
//! it), `Item:valid()` and `Item:null()` (methods of an `Item`, not properties), and `HateEntry.hate`, `.damage`,
//! `.frenzy` of what `GetHateList` gives for an NPC a GM wounded. Skips without EQEMU_SERVER_DIR.

#[allow(dead_code, unused_imports)]
use crate::common;

use std::time::Duration;

use crate::merc_common::{dummy_type, spawn_dummy};
use common::*;
use rust_zone::rule_defaults::DEFAULTS;
use rust_zone::rules::Kind;

/// The place of a rule in the list of its kind (what `RuleX.Get(index)` takes) and the number of rules of the kind.
fn index_of(name: &str, kind: Kind) -> usize {
    DEFAULTS
        .iter()
        .filter(|r| r.1 == kind)
        .position(|r| r.0 == name)
        .unwrap_or_else(|| panic!("no rule {name}"))
}

#[test]
fn a_script_reads_rules_items_and_hate_entries() {
    // the last rule of each kind, which nothing a scenario does reads
    let last = |kind: Kind| DEFAULTS.iter().rev().find(|r| r.1 == kind).unwrap().0;
    let (ri, rr, rb, rs) = (
        last(Kind::Int),
        last(Kind::Real),
        last(Kind::Bool),
        last(Kind::Str),
    );
    let default_bool = DEFAULTS.iter().find(|r| r.0 == rb).unwrap().2;
    let flipped = if default_bool == "true" {
        "false"
    } else {
        "true"
    };
    let script = format!(
        r#"
function event_say(e)
  if e.message == "rules" then
    e.self:Message(15, string.format("RULES i=%d r=%.2f b=%s s=%s outside=%d/%s/[%s]",
      RuleI.Get({ii}), RuleR.Get({ir}), tostring(RuleB.Get({ib})), RuleS.Get({is}),
      RuleI.Get(999999), tostring(RuleB.Get(999999)), RuleS.Get(999999)))
  elseif e.message == "item" then
    local inv = e.self:GetInventory()
    local real, none = inv:GetItem(33):GetItem(), inv:GetItem(30):GetItem()
    e.self:Message(15, string.format("ITEM real=%s/%s none=%s/%s", tostring(real:valid()), tostring(real:null()),
      tostring(none:valid()), tostring(none:null())))
  end
end
"#,
        ii = index_of(ri, Kind::Int),
        ir = index_of(rr, Kind::Real),
        ib = index_of(rb, Kind::Bool),
        is = index_of(rs, Kind::Str),
    );
    let npc_script = r#"
function event_combat(e)
  if e.joined then
    local h = e.self:GetHateList().entries[1]
    e.other:Message(15, string.format("HATE who=%s damage=%d hate=%d frenzy=%s", h.ent:GetName(), h.damage,
      h.hate, tostring(h.frenzy)))
  end
end
"#;
    let tweaks = vec![
        format!(
            "REPLACE INTO {{p}}rule_values (ruleset_id, rule_name, rule_value) VALUES (1, '{ri}', '4242'), (1, '{rr}', '2.5'), (1, '{rb}', '{flipped}'), (1, '{rs}', 'ruleofscript')"
        ),
        dummy_type(1900090, "Dummy_NamesA"),
        "INSERT IGNORE INTO {p}items SELECT * FROM items WHERE id = 1001".to_string(),
    ];
    run_with_quests(
        tweaks,
        &[
            ("global/global_player.lua", script),
            ("global/global_npc.lua", npc_script.to_string()),
        ],
        move |st| async move {
            let mut gm = st.new_gm("namesagm", "Namesagm").await;
            st.enter(&mut gm, "Namesagm").await;
            let ask = |cmd: &'static str, tag: &'static str| {
                let gm = &gm;
                async move {
                    let seen =
                        gm.with_model(|m| m.texts.iter().filter(|t| t.starts_with(tag)).count());
                    gm.say(cmd);
                    gm.wait_until(
                        move |m| m.texts.iter().filter(|t| t.starts_with(tag)).count() > seen,
                        Duration::from_secs(10),
                    )
                    .await
                    .unwrap_or_else(|_| {
                        panic!("no {tag}: {:?}", gm.with_model(|m| m.texts.clone()))
                    });
                    gm.with_model(|m| m.texts.iter().rev().find(|t| t.starts_with(tag)).cloned())
                        .unwrap()
                }
            };
            let rules = ask("rules", "RULES ").await;
            assert!(
                rules.contains(&format!(
                    "i=4242 r=2.50 b={flipped} s=ruleofscript outside=0/false/[]"
                )),
                "{rules}"
            );
            // an item on the cursor, an empty slot beside
            gm.say("#summonitem 1001");
            eq_bot::time::sleep(Duration::from_secs(2)).await;
            let item = ask("item", "ITEM ").await;
            assert!(item.contains("real=true/false none=false/true"), "{item}");
            // the dummy, wounded by the GM, hates it
            let mut gm = gm;
            let dummy = spawn_dummy(&mut gm, 1900090, "Dummy_NamesA").await;
            gm.target_id(dummy);
            let seen = gm.with_model(|m| m.texts.iter().filter(|t| t.starts_with("HATE ")).count());
            gm.say("#damage 7");
            gm.wait_until(
                move |m| m.texts.iter().filter(|t| t.starts_with("HATE ")).count() > seen,
                Duration::from_secs(10),
            )
            .await
            .unwrap_or_else(|_| panic!("no hate line: {:?}", gm.with_model(|m| m.texts.clone())));
            let hate = gm
                .with_model(|m| {
                    m.texts
                        .iter()
                        .rev()
                        .find(|t| t.starts_with("HATE "))
                        .cloned()
                })
                .unwrap();
            assert!(
                hate.contains("who=Namesagm damage=7 hate=")
                    && !hate.contains("hate=0 ")
                    && hate.contains("frenzy=false"),
                "{hate}"
            );
            gm.camp(Duration::from_millis(500)).await.expect("camp");
        },
    );
}
