//! Tests of the rules the port reads by name (rule on vs off), one per rule that changes behaviour.
use std::sync::Arc;

use crate::Server;
use crate::npc::Npc;
use crate::npc_types::NpcType;

fn fixture() -> Server {
    crate::timer::set_for_test(0);
    let (mut s, _) = crate::itest::server(
        0,
        crate::itest::dead_db(),
        vec![crate::itest::test_zone_row()],
    );
    s.zone = Some(crate::zone::Zone::new(
        &s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0,
    ));
    s
}

fn npc(s: &mut Server, level: u8, specials: &str) -> u16 {
    let t = NpcType {
        class_: 1,
        level,
        max_hp: 100,
        current_hp: 100,
        special_abilities: specials.into(),
        ..Default::default()
    };
    s.add_npc(Npc::new(Arc::new(t), 0, [0.0; 4], None))
}

/// `Combat:NPCAttackMagicLevel`: an NPC at or above the level hurts a "melee immune except
/// magical" target without a magical weapon.
#[test]
fn npc_attack_magic_level_lets_npcs_hit_magic_only_targets() {
    let mut s = fixture();
    let a = npc(&mut s, 20, "");
    let d = npc(&mut s, 20, "23,1");
    let against = *s.fighter(d).unwrap();
    assert_eq!(
        against.special[crate::special_attacks::spec::MELEE_IMMUNITY_EXCEPT_MAGICAL],
        1
    );
    assert_eq!(s.rules.i("Combat:NPCAttackMagicLevel"), 10);
    assert_eq!(s.weapon_damage_against(a, &against, None, false), 1);
    s.rules.set("Combat:NPCAttackMagicLevel", "21");
    assert_eq!(s.weapon_damage_against(a, &against, None, false), 0);
}
