//! End to end tests of single AAs with the rows of the PEQ dump: the hotkey press (`activate_aa`) or the AA
//! rank's own effects, through the cast, the spell effects and the code that reads the result.

use std::sync::Arc;

use eq_db_repos::tables::aa_ability::AaAbility;
use eq_db_repos::tables::aa_ranks::AaRanks;
use eq_db_repos::tables::spells_new::SpellsNew;

use crate::Server;
use crate::aa::AaData;
use crate::client::{Client, ClientState, ConnState};
use crate::npc::Npc;
use crate::npc_types::NpcType;
use crate::spell_data::SpellData;

/// A PEQ spell row: `effects` are (spa, base, limit, formula) of slot 1.., `duration` (formula, ticks), target
/// type 6 (self).
fn peq_spell(id: u16, effects: &[(i32, i32, i32, i32)], duration: (i32, i32)) -> SpellData {
    let mut sp = SpellData::from_row(
        SpellsNew {
            targettype: 6,
            buffdurationformula: duration.0,
            buffduration: duration.1,
            ..Default::default()
        },
        id,
    );
    sp.short_buff = false;
    sp.formula.effect_id = [254; 12];
    sp.formula.formula = [100; 12];
    sp.formula.target_type = 6;
    sp.formula.buff_duration_formula = duration.0 as u32;
    sp.formula.buff_duration = duration.1 as u32;
    sp.formula.resist_type = 0;
    sp.formula.detrimental = false;
    sp.formula.good_effect = 1;
    sp.formula.classes = [255; 16];
    for (i, &(spa, base, limit, formula)) in effects.iter().enumerate() {
        sp.formula.effect_id[i] = spa;
        sp.formula.base_value[i] = base;
        sp.limit_value[i] = limit;
        sp.formula.formula[i] = formula as u32;
    }
    sp
}

fn world(class: u8, level: u8) -> (Server, u16, u16) {
    crate::timer::set_for_test(10_000);
    let (mut s, _) = crate::itest::server(
        0,
        crate::itest::dead_db(),
        vec![crate::itest::test_zone_row()],
    );
    s.zone = Some(crate::zone::Zone::new(
        &s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0,
    ));
    s.zone.as_mut().unwrap().can_combat = true;
    let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
    c.client_state = ClientState::Connected;
    c.conn_state = ConnState::ClientConnectFinished;
    c.class_ = class;
    c.level = level;
    c.max_hp = 5000;
    c.set_combat_hp(2000);
    let client = s.entity.add_client(c);
    let npc = s.add_npc(Npc::new(
        Arc::new(NpcType {
            max_hp: 1000,
            current_hp: 1000,
            level: 30,
            ..Default::default()
        }),
        0,
        [1.0, 1.0, 0.0, 0.0],
        None,
    ));
    (s, client, npc)
}

/// Rage of Rallos Zek (PEQ aa_ability 131, rank 8303: cost 12, level 85, spell 21773, timer 9, recast 1800 s;
/// spell 21773: ProcChance +10000, 2 ticks, self). The hotkey lands the buff, starts the 1800 s timer and the
/// bonus is folded into the proc chance of the next swing.
#[tokio::test]
async fn rage_of_rallos_zek_lands_its_proc_chance_buff_and_starts_the_timer() {
    let (mut s, client, _npc) = world(1, 85);
    s.spells
        .insert_for_test(peq_spell(21773, &[(200, 10000, 0, 100)], (3, 2)));
    s.zone.as_mut().unwrap().aa = Arc::new(AaData::from_rows(
        vec![AaAbility {
            id: 131,
            first_rank_id: 8303,
            classes: 1,
            ..Default::default()
        }],
        vec![AaRanks {
            id: 8303,
            cost: 12,
            level_req: 85,
            spell: 21773,
            spell_type: 9,
            recast_time: 1800,
            next_id: -1,
            prev_id: -1,
            ..Default::default()
        }],
        vec![],
        vec![],
    ));
    s.entity
        .clients
        .get_mut(&client)
        .unwrap()
        .aa
        .ranks
        .insert(131, (1, 0));
    s.activate_aa(client, 8303, 0).await;
    let c = &s.entity.clients[&client];
    assert!(
        c.buffs
            .slots
            .iter()
            .flatten()
            .any(|b| b.row.spell_id == 21773),
        "the buff landed"
    );
    assert!(
        c.ptimers
            .remaining(crate::ptimer::AA_START + 9, crate::unix_now() as u32)
            > 1700,
        "the recast timer runs"
    );
    let m = s.spell_mob(client).unwrap();
    assert_eq!(m.spellbonuses.proc_chance_spa, 10000);
}

fn has_buff(s: &Server, client: u16, spell: u16) -> bool {
    s.entity.clients[&client]
        .buffs
        .slots
        .iter()
        .flatten()
        .any(|b| b.row.spell_id == spell)
}

/// Mortal Coil (PEQ aa 697, rank 5085: SE_ProcOnKillShot, base1 25 = chance, base2 11297 = spell). A kill of a
/// non-trivial NPC casts spell 11297 on its killer with that chance; the buff has a lifetap, +200 AC and a trigger
/// (SE_SpellTrigger 340, 8 %) of spell 21777, Mortal Residue.
#[tokio::test]
async fn mortal_coil_kill_shot_casts_the_buff_on_its_killer() {
    let (mut s, client, _npc) = crate::aa_audit_tests::world(5, 71);
    s.spells.insert_for_test(peq_spell(
        11297,
        &[
            (10, 0, 0, 100),
            (178, 40, 0, 100),
            (10, 0, 0, 100),
            (10, 0, 0, 100),
            (1, 200, 0, 100),
            (340, 8, 21777, 100),
        ],
        (2, 16),
    ));
    crate::aa_audit_tests::give(&mut s, client, &[(5085, &[(1, 360, 25, 11297)])]);
    let kill = crate::aa_audit_tests::world_aabonuses(&s, client).spell_on_kill;
    assert_eq!(kill[..3], [11297, 25, -1]);
    // 25 %: a hundred kills land it at least once and not every time
    let mut landed = 0;
    for _ in 0..100 {
        s.try_spell_on_kill(client, 60, None).await;
        if has_buff(&s, client, 11297) {
            landed += 1;
            let slot = s.entity.clients[&client]
                .buffs
                .slots
                .iter()
                .position(|b| b.as_ref().is_some_and(|b| b.row.spell_id == 11297))
                .unwrap();
            s.fade_spell_buff(client, slot);
        }
    }
    assert!((5..60).contains(&landed), "landed {landed} of 100 kills");
    // a trivial kill (below the killer's level - 15) does not
    for _ in 0..100 {
        s.try_spell_on_kill(client, 55, None).await;
        assert!(!has_buff(&s, client, 11297));
    }
}

/// Mortal Residue (PEQ 21777, SE_StackingCommand_Block 148: base 178, formula 202, max 1000) is cast by the Coil's
/// own trigger (SE_SpellTrigger 340) and blocks a new spell whose slot 2 is a melee lifetap below 1000: Mortal Coil
/// cannot land while the Residue is up. (A detrimental spell between two clients lasts its `pvp_duration`.)
#[tokio::test]
async fn mortal_coil_triggers_mortal_residue_and_the_residue_blocks_the_coil() {
    let (mut s, client, _npc) = world(5, 71);
    let mut coil = peq_spell(
        11297,
        &[(10, 0, 0, 100), (178, 40, 0, 100), (1, 200, 0, 100)],
        (2, 16),
    );
    // the trigger of PEQ 11297 (8 %) at 100 here, so the landing is certain
    coil.formula.effect_id[5] = 340;
    coil.formula.base_value[5] = 100;
    coil.limit_value[5] = 21777;
    let mut residue = peq_spell(21777, &[(148, 178, 0, 202)], (3, 28));
    residue.formula.max_value[0] = 1000;
    residue.formula.detrimental = true;
    residue.formula.good_effect = 0;
    residue.formula.pvp_duration = 3;
    residue.formula.pvp_duration_cap = 28;
    s.spells.insert_for_test(coil.clone());
    s.spells.insert_for_test(residue);
    let m = s.spell_mob(client).unwrap();
    s.land_spell(client, client, &m, &coil).await;
    assert!(has_buff(&s, client, 11297), "Mortal Coil landed");
    assert!(
        has_buff(&s, client, 21777),
        "its trigger cast Mortal Residue"
    );
    let slot = s.entity.clients[&client]
        .buffs
        .slots
        .iter()
        .position(|b| b.as_ref().is_some_and(|b| b.row.spell_id == 11297))
        .unwrap();
    s.fade_spell_buff(client, slot);
    let m = s.spell_mob(client).unwrap();
    s.land_spell(client, client, &m, &coil).await;
    assert!(!has_buff(&s, client, 11297), "blocked by the Residue");
}

/// What `Hooks::aa_timer_slots` of the NMS overlay does (one slot per ability it is asked about, in order).
struct Slots(std::sync::atomic::AtomicI32);
impl crate::hooks::ZoneHooks for Slots {
    fn aa_timer_slots(
        &self,
        _z: &Server,
        _client: u16,
        abilities: &[i32],
    ) -> std::collections::HashMap<i32, i32> {
        abilities
            .iter()
            .map(|&a| {
                (
                    a,
                    self.0.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1,
                )
            })
            .collect()
    }
}

/// Rage of Rallos Zek (warrior, `spell_type` 9) and Divine Arbitration (cleric, `spell_type` 9) of a warrior and
/// cleric: with the fork's dynamic AA timers each ability has a slot of its own, so using one does not lock the
/// other out ("You can use this ability again in ..."). Before, only the abilities of all classes were given a slot
/// and both shared timer 9.
#[tokio::test]
async fn class_aas_of_a_multiclass_character_do_not_share_a_stock_timer() {
    let (mut s, client, _npc) = world(1, 85);
    s.hooks = Arc::new(Slots(Default::default()));
    s.spells
        .insert_for_test(peq_spell(21773, &[(200, 10000, 0, 100)], (3, 2)));
    s.spells
        .insert_for_test(peq_spell(2740, &[(1, 5, 0, 100)], (3, 10)));
    let ab = |id: u32, first: i32, classes: i32| AaAbility {
        id,
        first_rank_id: first,
        classes,
        ..Default::default()
    };
    let rk = |id: u32, spell: i32| AaRanks {
        id,
        cost: 1,
        level_req: 1,
        spell,
        spell_type: 9,
        recast_time: 1800,
        next_id: -1,
        prev_id: -1,
        ..Default::default()
    };
    s.zone.as_mut().unwrap().aa = Arc::new(AaData::from_rows(
        vec![ab(131, 8303, 1), ab(507, 5070, 2)],
        vec![rk(8303, 21773), rk(5070, 2740)],
        vec![],
        vec![],
    ));
    let c = s.entity.clients.get_mut(&client).unwrap();
    c.class_mask = 0b110;
    c.aa.ranks.insert(131, (1, 0));
    c.aa.ranks.insert(507, (1, 0));
    // the AA table asks the hook, which hands out the slots
    s.send_aa_table(client);
    let slots = s.entity.clients[&client].aa_timer_slots.clone();
    assert_eq!(slots.len(), 2, "a slot for each class ability: {slots:?}");
    s.activate_aa(client, 8303, 0).await;
    assert!(has_buff(&s, client, 21773), "Rage landed");
    // the recovery after the first cast is over
    crate::timer::set_for_test(20_000);
    s.activate_aa(client, 5070, 0).await;
    assert!(
        has_buff(&s, client, 2740),
        "Divine Arbitration was not locked out by Rage's timer"
    );
}

/// GetDynamicAATimer on activation: two class AAs that share a stock `spell_type` and were never in a table send
/// (no slots yet) take a slot each when pressed, so the second is not locked out by the first.
#[tokio::test]
async fn an_aa_without_a_slot_takes_one_when_it_is_activated() {
    let (mut s, client, _npc) = world(1, 85);
    s.hooks = Arc::new(Slots(Default::default()));
    s.spells
        .insert_for_test(peq_spell(21773, &[(200, 10000, 0, 100)], (3, 2)));
    s.spells
        .insert_for_test(peq_spell(2740, &[(1, 5, 0, 100)], (3, 10)));
    let ab = |id: u32, first: i32, classes: i32| AaAbility {
        id,
        first_rank_id: first,
        classes,
        ..Default::default()
    };
    let rk = |id: u32, spell: i32| AaRanks {
        id,
        cost: 1,
        level_req: 1,
        spell,
        spell_type: 9,
        recast_time: 1800,
        next_id: -1,
        prev_id: -1,
        ..Default::default()
    };
    s.zone.as_mut().unwrap().aa = Arc::new(AaData::from_rows(
        vec![ab(131, 8303, 1), ab(507, 5070, 2)],
        vec![rk(8303, 21773), rk(5070, 2740)],
        vec![],
        vec![],
    ));
    let c = s.entity.clients.get_mut(&client).unwrap();
    c.class_mask = 0b110;
    c.aa.ranks.insert(131, (1, 0));
    c.aa.ranks.insert(507, (1, 0));
    s.activate_aa(client, 8303, 0).await;
    assert!(has_buff(&s, client, 21773), "Rage");
    crate::timer::set_for_test(20_000);
    s.activate_aa(client, 5070, 0).await;
    assert!(has_buff(&s, client, 2740), "Divine Arbitration");
    let slots = &s.entity.clients[&client].aa_timer_slots;
    assert_eq!(slots.len(), 2);
    assert_ne!(slots[&131], slots[&507]);
}

/// Mob::CastSpell, DoCastingChecksOnTarget(check_on_casting) (zone/spells.cpp:741): an AA whose spell needs a target
/// (a pet spell, target type 14) pressed with no target (no pet) is cancelled without a word: no cast bar
/// (OP_BeginCast), no interrupt, no message, and the AA's timer does not start. Before, the client was told "You
/// do not have a pet." and sent an interrupt.
#[tokio::test]
async fn a_pet_aa_pressed_without_a_pet_is_cancelled_silently() {
    let (mut s, client, _npc) = world(15, 85);
    let mut sp = peq_spell(2752, &[(0, 100, 0, 100)], (0, 0));
    sp.formula.target_type = 14;
    s.spells.insert_for_test(sp);
    s.zone.as_mut().unwrap().aa = Arc::new(AaData::from_rows(
        vec![AaAbility {
            id: 58,
            first_rank_id: 163,
            classes: 1 << 14,
            ..Default::default()
        }],
        vec![AaRanks {
            id: 163,
            cost: 1,
            level_req: 59,
            spell: 2752,
            spell_type: 2,
            recast_time: 2160,
            next_id: -1,
            prev_id: -1,
            ..Default::default()
        }],
        vec![],
        vec![],
    ));
    let c = s.entity.clients.get_mut(&client).unwrap();
    c.aa.ranks.insert(58, (1, 0));
    c.outbox.clear();
    s.activate_aa(client, 163, 0).await;
    let c = s.entity.clients.get_mut(&client).unwrap();
    assert!(
        c.outbox.is_empty(),
        "silent: {:?}",
        c.outbox.iter().map(|o| o.0).collect::<Vec<_>>()
    );
    assert!(
        c.ptimers
            .expired(crate::ptimer::AA_START + 2, false, crate::unix_now() as u32)
    );
}

/// Client::MakeBuffFadePacket (zone/spells.cpp:5845, `send_message` defaults to true): the end of a buff of a client
/// is two OP_Buff and an OP_ColoredText (Chat::Spells) with the spell's fade text. Before, the text never came
/// ("Your skin stops tingling." and the others).
#[tokio::test]
async fn the_end_of_a_buff_tells_the_client_the_fade_text_of_the_spell() {
    let (mut s, client, _npc) = world(2, 70);
    let mut sp = peq_spell(2741, &[(1, 10, 0, 100)], (3, 20));
    sp.extra.spell_fades = "Your skin stops tingling.".into();
    s.spells.insert_for_test(sp.clone());
    let row = eq_db_repos::tables::character_buffs::CharacterBuffs {
        spell_id: 2741,
        ticsremaining: 5,
        ..Default::default()
    };
    let slot = s
        .add_spell_buff(
            client,
            &sp,
            crate::buffs::Buff {
                row,
                caster: client,
            },
        )
        .unwrap();
    s.entity.clients.get_mut(&client).unwrap().outbox.clear();
    s.fade_spell_buff(client, slot);
    let text: Vec<_> = s.entity.clients[&client]
        .outbox
        .iter()
        .filter(|(op, _)| *op == eq_rof2::ops::OP_ColoredText)
        .map(|(_, b)| b.clone())
        .collect();
    let mut want = 264u32.to_le_bytes().to_vec();
    want.extend(b"Your skin stops tingling.\0");
    assert_eq!(text, [want]);
}
