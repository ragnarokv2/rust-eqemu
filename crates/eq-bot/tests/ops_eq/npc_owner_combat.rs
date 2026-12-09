//! `eq.attack`, `eq.attack_npc`, `eq.attack_npc_type`, `eq.follow` and `eq.stop_follow` on the NPC owner against
//! `QuestManager::attack` / `attacknpc` / `attacknpctype` / `follow` / `sfollow` (zone/questmgr.cpp). The owner
//! puts a mob on its hate list when `IsAttackAllowed` says so (`AddToHateList` itself ignores the owner as a
//! target, with no word said); otherwise it says "I am unable to attack NAME." (the mob exists) or "I am unable to
//! locate NPC entity N" / "NPC type N" (it does not). `follow` keeps the SQUARE of the distance (10 by default).
//! Runs a real stack; skips without `EQEMU_SERVER_DIR`.

use crate::common::*;
use crate::npc_harness::{npc_type_sql, phase, run_npc};

const OWNER: u32 = 1900201;
const OTHER: u32 = 1900202;

#[test]
fn attack_and_follow_of_the_owner() {
    let tweaks = vec![
        // npc_aggro: the AI keeps NPCs on this one's hate list (it drops them otherwise)
        npc_type_sql(OWNER, "Oeowner", ", npc_aggro", ", 1"),
        npc_type_sql(OTHER, "Oeother", "", ""),
    ];
    run_with(tweaks, |st| async move {
        let other = format!("eq.get_entity_list():GetNPCByNPCTypeID({OTHER})");
        let me = "e.self";
        let phases = vec![
            // nothing hates anything yet
            phase(
                &[],
                &[
                    (&format!("{me}:CheckAggro({other})"), "false"),
                    (&format!("{me}:IsEngaged()"), "false"),
                ],
            ),
            // a player by name (any case) and an NPC by entity id and by type
            phase(
                &[
                    "eq.attack('OWNERGM')",
                    &format!("eq.attack_npc({other}:GetID())"),
                ],
                &[
                    (
                        &format!(
                            "{me}:CheckAggro(eq.get_entity_list():GetClientByName('Ownergm'))"
                        ),
                        "true",
                    ),
                    (&format!("{me}:CheckAggro({other})"), "true"),
                    (&format!("{me}:IsEngaged()"), "true"),
                ],
            ),
            // follow(entity id): the distance is squared, 10 without one; stop_follow clears it
            phase(
                &[&format!("eq.follow({other}:GetID(), 7)")],
                &[(&format!("{me}:GetFollowDistance()"), "49")],
            ),
            phase(
                &[&format!("eq.follow({other}:GetID())")],
                &[(&format!("{me}:GetFollowDistance()"), "100")],
            ),
            // the words said when it cannot: a name that is no client, an entity that is none, a type that is none,
            // and ITSELF as an NPC type (the only NPC of the type is the owner: no word, no hate on itself)
            phase(
                &[
                    "e.self:Say('oe-hello')",
                    "eq.attack('Nobodyhere')",
                    "eq.attack_npc(55555)",
                    "eq.attack_npc_type(77777777)",
                    "eq.attack_npc(e.self:GetID())",
                    &format!("eq.attack_npc_type({OWNER})"),
                ],
                &[(&format!("{me}:CheckAggro({me})"), "false")],
            ),
        ];
        let said = run_npc(&st, "Ownergm", &[OTHER, OWNER], OWNER, &phases).await;
        // GENERIC_SAY (1032): the hello and the three "unable" lines of the last phase
        let n = said.iter().filter(|&&m| m == 1032).count();
        assert_eq!(n, 4, "NPC lines said: {said:?}");
    });
}
