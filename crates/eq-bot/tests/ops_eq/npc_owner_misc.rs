//! `eq.stop_follow`, `eq.set_anim`, `eq.wear_change`, `eq.cast_spell`, `eq.respawn` and `eq.self_cast` against
//! `QuestManager::sfollow` / `setanim` / `wearchange` / `castspell` / `respawn` / `selfcast` (zone/questmgr.cpp).
//! `sfollow` clears the follow id only (the distance stays); `setanim` sets the appearance of the first NPC of the
//! type when the number is below `_eaMaxAppearance` (5); `wearchange` puts the texture in the owner's texture
//! profile (`SendTextureWC`), which `GetEquipmentMaterial` reads first, and in the two weapon textures
//! (`NPCSlotTexture`); `castspell` finishes the spell from the owner on any mob; `respawn` replaces the owner
//! with an NPC of the type at the same place (on the grid when it is above 0) and depops the owner; `selfcast`
//! finishes the spell on the initiator. Runs a real stack; skips without `EQEMU_SERVER_DIR`.

use crate::common::*;
use crate::harness::run_phased;
use crate::npc_harness::{npc_type_sql, phase, run_npc, run_npc_script};

const OWNER: u32 = 1900231;
const OTHER: u32 = 1900232;
const GRID: u32 = 91021;
/// Strengthen (id 40): a good self spell with a duration; the highest id of the scratch table (278) is the stack's
/// wizard nuke
const BUFF: u32 = 40;

fn spells() -> Vec<String> {
    vec![format!(
        "INSERT IGNORE INTO {{p}}spells_new SELECT * FROM spells_new WHERE id IN ({BUFF}, 278)"
    )]
}

#[test]
fn stop_follow_set_anim_wear_change_and_cast_spell_of_the_owner() {
    let mut tweaks = spells();
    tweaks.push(npc_type_sql(OWNER, "Oemisc", "", ""));
    tweaks.push(npc_type_sql(OTHER, "Oetarget", "", ""));
    run_with(tweaks, |st| async move {
        let gm = "eq.get_entity_list():GetClientByName('Miscgm')";
        let me = "e.self";
        let phases = vec![
            phase(
                &[&format!("eq.follow({gm}:GetID(), 7)")],
                &[(&format!("{me}:GetFollowDistance()"), "49")],
            ),
            // the follow id goes, the distance stays
            phase(
                &["eq.stop_follow()"],
                &[(&format!("{me}:GetFollowDistance()"), "49")],
            ),
            phase(
                &[&format!("eq.set_anim({OWNER}, 1)")],
                &[(&format!("{me}:GetAppearance()"), "1")],
            ),
            // 5 is _eaMaxAppearance, -1 is below 0, and no NPC has that type: nothing changes
            phase(
                &[
                    &format!("eq.set_anim({OWNER}, 5)"),
                    &format!("eq.set_anim({OWNER}, -1)"),
                    "eq.set_anim(1234567, 3)",
                ],
                &[(&format!("{me}:GetAppearance()"), "1")],
            ),
            phase(
                &[&format!("eq.set_anim({OWNER}, 4)")],
                &[(&format!("{me}:GetAppearance()"), "4")],
            ),
            // slot 20 is no material slot: 0
            phase(
                &[
                    "eq.wear_change(7, 4321)",
                    "eq.wear_change(8, 99)",
                    "eq.wear_change(1, 77)",
                    "eq.wear_change(20, 5)",
                ],
                &[
                    (&format!("{me}:GetEquipmentMaterial(7)"), "4321"),
                    (&format!("{me}:GetEquipmentMaterial(8)"), "99"),
                    (&format!("{me}:GetEquipmentMaterial(1)"), "77"),
                    (&format!("{me}:GetEquipmentMaterial(20)"), "0"),
                    (&format!("tostring({gm}:FindBuff({BUFF}))"), "false"),
                ],
            ),
            // the owner finishes the spell on the player it names
            phase(
                &[
                    &format!("eq.cast_spell({BUFF}, {gm}:GetID())"),
                    &format!(
                        "eq.cast_spell({BUFF}, eq.get_entity_list():GetNPCByNPCTypeID({OTHER}):GetID())"
                    ),
                ],
                &[
                    (&format!("tostring({gm}:FindBuff({BUFF}))"), "true"),
                    (
                        &format!(
                            "tostring(eq.get_entity_list():GetNPCByNPCTypeID({OTHER}):FindBuff({BUFF}))"
                        ),
                        "true",
                    ),
                ],
            ),
        ];
        run_npc(&st, "Miscgm", &[OTHER, OWNER], OWNER, &phases).await;
    });
}

#[test]
fn respawn_replaces_the_owner_in_place() {
    let tweaks = vec![
        npc_type_sql(OWNER, "Oeold", "", ""),
        npc_type_sql(OTHER, "Oenew", "", ""),
        format!("INSERT INTO {{p}}grid (id, zoneid, type, type2) VALUES ({GRID}, 45, 0, 0)"),
        format!(
            "INSERT INTO {{p}}grid_entries (gridid, zoneid, number, x, y, z, heading, pause, centerpoint) VALUES ({GRID}, 45, 0, 10, 20, 30, 64, 5, 0), ({GRID}, 45, 1, 110, 120, 130, 128, 6, 0)"
        ),
    ];
    run_with(tweaks, |st| async move {
        let script = format!(
            "local el = eq.get_entity_list()\n\
function event_spawn(e)\n\
  if e.self:GetNPCTypeID() == {OWNER} then\n\
    eq.set_data('oe:ax', string.format('%.1f,%.1f,%.1f', e.self:GetX(), e.self:GetY(), e.self:GetZ()))\n\
    eq.set_timer('r', 1500)\n\
  elseif e.self:GetNPCTypeID() == {OTHER} then\n\
    eq.set_data('oe:q0', tostring(string.format('%.1f,%.1f,%.1f', e.self:GetX(), e.self:GetY(), e.self:GetZ()) == eq.get_data('oe:ax')))\n\
    eq.set_timer('c', 3000)\n\
  end\n\
end\n\
function event_timer(e)\n\
  if e.timer == 'r' then\n\
    eq.stop_timer('r')\n\
    eq.respawn({OTHER}, {GRID})\n\
  elseif e.timer == 'c' then\n\
    eq.stop_timer('c')\n\
    eq.set_data('oe:q1', tostring(el:GetNPCByNPCTypeID({OTHER}):GetGrid()))\n\
    eq.set_data('oe:q2', tostring(el:GetNPCByNPCTypeID({OWNER}).valid))\n\
    eq.set_data('oe:q3', tostring(el:GetNPCByNPCTypeID({OTHER}).valid))\n\
    eq.set_data('oe:done', '1')\n\
  end\n\
end\n"
        );
        let cases: Vec<(String, String)> = vec![
            (
                "the new NPC stands where the owner stood".into(),
                "true".into(),
            ),
            ("the new NPC is on the grid".into(), GRID.to_string()),
            ("the old NPC is gone".into(), "false".into()),
            ("the new NPC is there".into(), "true".into()),
        ];
        run_npc_script(&st, "Respawngm", &[OWNER], &script, &cases).await;
    });
}

#[test]
fn self_cast_finishes_the_spell_on_the_initiator() {
    run_with(spells(), |st| async move {
        let setup = [&format!("eq.self_cast({BUFF})") as &str];
        let cases = vec![(
            format!("tostring(e.self:FindBuff({BUFF}))"),
            "true".to_string(),
        )];
        run_phased(&st, "Selfcaster", "", &setup, &cases).await;
    });
}
