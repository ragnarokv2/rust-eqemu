//! Unit tests of the alternate advancement rules and packets (aa.rs).

use eq_db_repos::tables::aa_ability::AaAbility;
use eq_db_repos::tables::aa_rank_effects::AaRankEffects;
use eq_db_repos::tables::aa_rank_prereqs::AaRankPrereqs;
use eq_db_repos::tables::aa_ranks::AaRanks;
use eq_db_repos::tables::character_alternate_abilities::CharacterAlternateAbilities;
use eq_rof2::ops::*;

use crate::aa::*;
use crate::client::Client;

pub(crate) fn rank(id: u32, cost: i32, level: i32, next: i32) -> AaRanks {
    AaRanks {
        id,
        cost,
        level_req: level,
        next_id: next,
        title_sid: id as i32 * 10,
        ..Default::default()
    }
}

/// ability 10 (ranks 100..102, cost 2/3/4), ability 20 (rank 200, needs ability 10 rank 2),
/// ability 30 (grant only), ability 40 (rank 400, class 2 only)
pub(crate) fn data() -> AaData {
    let ab = |id: u32, first: i32, classes: i32| AaAbility {
        id,
        first_rank_id: first,
        classes,
        ..Default::default()
    };
    let mut grant = ab(30, 300, 65535);
    grant.grant_only = 1;
    AaData::from_rows(
        vec![
            ab(10, 100, 65535),
            ab(20, 200, 65535),
            grant,
            ab(40, 400, 2),
        ],
        vec![
            rank(100, 2, 5, 101),
            rank(101, 3, 10, 102),
            rank(102, 4, 15, -1),
            rank(200, 1, 5, -1),
            rank(300, 1, 1, -1),
            rank(400, 1, 1, -1),
        ],
        vec![AaRankEffects {
            rank_id: 100,
            slot: 1,
            effect_id: 1,
            base1: 7,
            base2: 0,
        }],
        vec![AaRankPrereqs {
            rank_id: 200,
            aa_id: 10,
            points: 2,
        }],
    )
}

pub(crate) fn env(d: &AaData, class: u8, level: u8) -> Env<'_> {
    Env {
        data: d,
        rules: AaRules {
            current_expansion: -1,
            use_current_expansion_only: false,
        },
        who: Subject {
            class,
            class_mask: 0,
            level,
            base_race: 1,
            deity: 0,
            admin: 0,
            expansions: 0x7_FFFF,
            drakkin_heritage: 0,
        },
        required_exp: 1000,
    }
}

#[test]
fn rank_chain_links_costs_and_prerequisites() {
    let d = data();
    let r = d.rank(102).unwrap();
    assert_eq!((r.prev_id, r.next_id, r.current_value), (101, -1, 3));
    assert_eq!((r.total_cost, d.rank(100).unwrap().prev_id), (9, -1));
    assert_eq!(d.rank(100).unwrap().total_cost, 2);
    // ranks past the end of the chain give the last rank, level 0 none
    let a = d.ability(10).unwrap();
    assert_eq!(d.rank_by_points(a, 9).unwrap().id, 102);
    assert!(d.rank_by_points(a, 0).is_none());
    assert_eq!(d.rank_by_points(a, 2).unwrap().id, 101);
    // the class column (bit class-1) is shifted one bit: the client counts classes from 1
    assert_eq!(a.classes, 131070);
    // a looped chain stops at the first repeated rank instead of hanging
    let looped = AaData::from_rows(
        vec![AaAbility {
            id: 1,
            first_rank_id: 1,
            classes: 65535,
            ..Default::default()
        }],
        vec![rank(1, 1, 1, 2), rank(2, 1, 1, 1)],
        vec![],
        vec![],
    );
    assert_eq!(looped.rank(2).unwrap().total_cost, 2);
    assert_eq!(env(&looped, 1, 60).max_level(looped.ability(1).unwrap()), 2);
}

#[test]
fn purchase_rules() {
    let d = data();
    let e = env(&d, 1, 12);
    let mut st = ClientAa::default();
    let r = |id| d.rank(id).unwrap();
    // level, price, grant only and class checks
    assert!(e.can_purchase(&st, 2, r(100), true, true));
    assert!(!e.can_purchase(&st, 1, r(100), true, true), "price");
    assert!(e.can_purchase(&st, 0, r(100), false, true), "free");
    assert!(
        !env(&d, 1, 4).can_purchase(&st, 9, r(100), true, true),
        "level"
    );
    assert!(!e.can_purchase(&st, 9, r(300), true, true), "grant only");
    assert!(
        e.can_purchase(&st, 9, r(300), true, false),
        "grant ignores grant_only"
    );
    assert!(!e.can_purchase(&st, 9, r(400), true, true), "class");
    assert!(env(&d, 2, 12).can_purchase(&st, 9, r(400), true, true));
    // the previous rank is needed
    assert!(!e.can_purchase(&st, 9, r(101), true, true));
    assert!(
        e.can_purchase(&st, 9, r(101), true, false),
        "grant skips it"
    );
    // prerequisite: ability 10 at rank 2
    assert!(!e.can_purchase(&st, 9, r(200), true, true));
    assert!(e.set_aa(&mut st, 100, 1, 0));
    assert!(!e.can_purchase(&st, 9, r(200), true, true));
    assert!(e.set_aa(&mut st, 100, 2, 0));
    assert!(e.can_purchase(&st, 9, r(200), true, true));
    // already owned ranks and the rank two ahead
    assert!(e.has_purchased(&st, r(100)) && e.has_purchased(&st, r(101)));
    assert!(!e.has_purchased(&st, r(102)));
    assert!(!e.can_purchase(&st, 9, r(101), true, true));
    // level 12: rank 102 needs level 15
    assert!(!e.can_purchase(&st, 9, r(102), true, true));
    assert!(!e.set_aa(&mut st, 100, 4, 0), "past the last rank");
    assert_eq!(e.max_level(d.ability(10).unwrap()), 3);
}

#[test]
fn expansion_race_deity_and_status_limits() {
    let d = data();
    let with = |d: &AaData, f: &dyn Fn(&mut Env)| {
        let mut e = env(d, 1, 60);
        f(&mut e);
        e.can_use(d.rank(100))
    };
    let mut s = d.clone();
    s.ranks.get_mut(&100).unwrap().expansion = 3;
    assert!(
        !with(&s, &|e| e.who.expansions = 0b011),
        "expansion not owned"
    );
    assert!(with(&s, &|e| e.who.expansions = 0b100));
    assert!(
        !with(&s, &|e| {
            e.who.expansions = 0b100;
            e.rules = AaRules {
                current_expansion: 2,
                use_current_expansion_only: true,
            };
        }),
        "newer than the current expansion"
    );
    let mut s = d.clone();
    s.abilities.get_mut(&10).unwrap().races = 2; // Barbarian only
    assert!(!with(&s, &|_| {}));
    assert!(with(&s, &|e| e.who.base_race = 2));
    s.abilities.get_mut(&10).unwrap().status = 80;
    assert!(!with(&s, &|e| e.who.base_race = 2), "admin status");
    assert!(with(&s, &|e| {
        e.who.base_race = 2;
        e.who.admin = 80;
    }));
    let mut s = d.clone();
    s.abilities.get_mut(&10).unwrap().deities = 4; // 202 only
    assert!(!with(&s, &|e| e.who.deity = 201));
    assert!(with(&s, &|e| e.who.deity = 202));
}

#[test]
fn packets_match_the_cpp_layouts() {
    let d = data();
    let e = env(&d, 1, 60);
    let mut st = ClientAa::default();
    // rank 100 of ability 10: 93 bytes + one effect, no prerequisites
    let p = e.rank_packet(10, 1).unwrap();
    assert_eq!(p.len(), 93 + 16);
    let word = |o: usize| i32::from_le_bytes(p[o..o + 4].try_into().unwrap());
    assert_eq!((word(0), word(24), word(28), word(32)), (100, 2, 10, 1));
    assert_eq!((word(60), word(64), word(68)), (-1, 101, 2));
    assert_eq!((word(85), word(89)), (1, 0));
    assert_eq!((word(93), word(97)), (1, 7));
    // rank 200 has the prerequisite pair after its (empty) effect list
    let p = e.rank_packet(20, 1).unwrap();
    assert_eq!(p.len(), 93 + 8);
    assert_eq!(i32::from_le_bytes(p[93..97].try_into().unwrap()), 10);
    assert_eq!(i32::from_le_bytes(p[97..101].try_into().unwrap()), 2);
    // other classes' abilities are not sent
    assert!(e.rank_packet(40, 1).is_none());
    // a subject of class 1 with class 2 in its mask gets ability 40, told every class may use it
    let mut m = env(&d, 1, 60);
    m.who.class_mask = 1 << 2;
    let p = m.rank_packet(40, 1).unwrap();
    assert_eq!(
        i32::from_le_bytes(p[52..56].try_into().unwrap()),
        0xFFF_FFFF
    );
    // ...and not the abilities of its own class when that is not among the mask
    m.who.class_mask = 1 << 3;
    assert!(m.rank_packet(40, 1).is_none());
    // untouched client: rank 1 of each usable ability (10, 20, 30)
    assert_eq!(e.table_packets(&st).len(), 3);
    // rank 1 owned: rank 1 and 2 of ability 10
    assert!(e.set_aa(&mut st, 100, 1, 0));
    assert_eq!(e.table_packets(&st).len(), 4);
    // the last rank owned: one packet
    assert!(e.set_aa(&mut st, 100, 3, 0));
    assert_eq!(e.table_packets(&st).len(), 3);
    let pts = e.points_packet(&st, 9);
    assert_eq!(pts.len(), 2884);
    assert_eq!(u32::from_le_bytes(pts[..4].try_into().unwrap()), 9);
    // rank id 102, total cost 9, no charges
    assert_eq!(&pts[4..8], &102u32.to_le_bytes());
    assert_eq!(&pts[8..12], &9u32.to_le_bytes());
    let mut stats = vec![0u8; 12];
    stats[..4].copy_from_slice(&165u32.to_le_bytes());
    stats[4] = 7;
    stats[8] = 50;
    assert_eq!(stats_packet(500, 1000, 7, 50), stats);
    // a bank of a point or more, kept at AA:UnusedAAPointCap, is a full bar, not one past its end
    assert_eq!(stats_packet(2500, 1000, 7, 0)[..4], 330u32.to_le_bytes());
}

#[test]
fn points_packet_stops_at_the_array_end() {
    let ab = |id: u32| AaAbility {
        id,
        first_rank_id: id as i32,
        classes: 65535,
        ..Default::default()
    };
    let n = MAX_PP_AA_ARRAY as u32 + 20;
    let d = AaData::from_rows(
        (1..=n).map(ab).collect(),
        (1..=n).map(|i| rank(i, 1, 1, -1)).collect(),
        vec![],
        vec![],
    );
    let e = env(&d, 1, 60);
    let mut st = ClientAa::default();
    for i in 1..=n {
        assert!(e.set_aa(&mut st, i as i32, 1, 0));
    }
    assert_eq!(e.points_packet(&st, 0).len(), 2884);
}

#[test]
fn ranks_past_the_emu_array_are_kept_for_the_extra_entries() {
    let n = MAX_PP_AA_ARRAY as u32 + 5;
    let ab = |id: u32| AaAbility {
        id,
        first_rank_id: id as i32,
        classes: 65535,
        ..Default::default()
    };
    let d = AaData::from_rows(
        (1..=n).map(ab).collect(),
        (1..=n).map(|i| rank(i, 1, 1, -1)).collect(),
        vec![],
        vec![],
    );
    let e = env(&d, 1, 60);
    let rows: Vec<_> = (1..=n)
        .map(|i| CharacterAlternateAbilities {
            id: 1,
            aa_id: i as u16,
            aa_value: 1,
            charges: 0,
        })
        .collect();
    let (st, slots) = load_character_aa(&e, &rows);
    assert_eq!((slots.len(), st.overflow.len()), (MAX_PP_AA_ARRAY, 5));
    assert_eq!(st.overflow[0].0, MAX_PP_AA_ARRAY as u32 + 1);
}

#[test]
fn finishing_a_purchase_spends_points_and_reports() {
    let (s, _) = crate::itest::server(0, crate::itest::dead_db(), vec![]);
    let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
    c.class_ = 1;
    c.level = 60;
    c.pp.race = 1;
    c.pp.aapoints = 10;
    c.pp.expansions = 0x7_FFFF;
    let d = data();
    let e = env(&d, 1, 60);
    assert!(c.finish_aa_purchase(&e, 100, false, true));
    let points = c.pp.aapoints;
    assert_eq!(points, 8);
    assert_eq!(c.aa.ranks[&10], (1, 0));
    // the next rank, the points, the stats and the AA gain message
    let ops: Vec<_> = c.outbox.iter().map(|(op, _)| *op).collect();
    assert_eq!(
        ops,
        vec![
            OP_SendAATable,
            OP_RespondAA,
            OP_AAExpUpdate,
            OP_FormattedMessage
        ]
    );
    let spent = c.pp.aapoints_spent;
    assert_eq!(spent, 2);
    assert_eq!(c.aa.bonuses.ac, 7);
    // the combat and vitals snapshot carries the AA bonuses
    let m = crate::combat::client_mob(&c, &s.combat_data, &s.rules);
    assert_eq!(m.aabonuses.ac, 7);
    // the second rank is an improvement and costs its own price
    c.outbox.clear();
    assert!(c.finish_aa_purchase(&e, 101, false, true));
    let (points, spent) = (c.pp.aapoints, c.pp.aapoints_spent);
    assert_eq!((points, spent), (5, 5));
    let msg = &c.outbox.last().unwrap().1;
    assert_eq!(&msg[4..8], &411u32.to_le_bytes());
    // free grant (AutoGrantAAPoints): no message, no save
    c.outbox.clear();
    assert!(c.finish_aa_purchase(&e, 102, true, false));
    let points = c.pp.aapoints;
    assert_eq!(points, 5);
    assert!(c.outbox.is_empty());
}

#[test]
fn saved_rows_and_loaded_slots() {
    let d = data();
    let e = env(&d, 1, 60);
    let row = |aa_id: u16, aa_value: u16| CharacterAlternateAbilities {
        id: 5,
        aa_id,
        aa_value,
        charges: 0,
    };
    // any rank id of the ability resolves it; another class's and unknown ones are dropped
    let rows = vec![row(101, 2), row(400, 1), row(9999, 1)];
    let (st, slots) = load_character_aa(&e, &rows);
    assert_eq!(slots, vec![(101, 2, 0)]);
    assert_eq!(st.ranks.len(), 1);
    let (saved, spent) = save_rows(&e, &st, 5);
    assert_eq!(spent, 5);
    // the first rank id of the ability is stored
    assert_eq!(saved, vec![row(100, 2)]);
}

#[tokio::test]
async fn the_running_aa_timers_go_to_the_client_and_a_reset_ends_them() {
    use crate::ptimer::AA_START;
    let (mut s, _) = crate::itest::server(0, crate::itest::dead_db(), vec![]);
    let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
    let now = crate::unix_now() as u32;
    c.ptimers.start(AA_START + 7, 600, now - 10);
    c.ptimers.start(55, 600, now); // not an AA timer
    let id = s.entity.add_client(c);
    s.send_aa_timers(id);
    let out: Vec<_> = s.entity.clients[&id]
        .outbox
        .iter()
        .filter(|(op, _)| *op == eq_rof2::ops::OP_AAAction)
        .map(|(_, d)| d.clone())
        .collect();
    assert_eq!(out.len(), 1);
    let w = |d: &[u8], i: usize| u32::from_le_bytes(d[i * 4..i * 4 + 4].try_into().unwrap());
    // begin, ability (the shared timer number), end
    assert_eq!((w(&out[0], 0), w(&out[0], 1)), (now - 10, 7));
    s.entity.clients.get_mut(&id).unwrap().outbox.clear();
    s.reset_aa_timers(id);
    let c = &s.entity.clients[&id];
    let reset = c
        .outbox
        .iter()
        .find(|(op, _)| *op == eq_rof2::ops::OP_AAAction)
        .unwrap();
    assert_eq!((w(&reset.1, 0), w(&reset.1, 1)), (0, 7));
    assert!(c.ptimers.range(AA_START, crate::ptimer::AA_END).is_empty());
    assert_eq!(c.ptimers.remaining(55, now), 600, "other timers stay");
}

/// Client::ActivateAlternateAdvancementAbility's instant path: a bard casting a 0 cast time AA while
/// casting runs SpellFinished at once (the current cast goes on); anyone else casting is refused;
/// the `aa_instant_cast` hook takes that path for any AA (no cast bar for a 3 s spell).
#[tokio::test]
async fn bard_instant_aa_while_casting_and_the_instant_cast_hook() {
    use crate::Server;
    use crate::client::{ClientState, ConnState};
    use crate::spell_data::SpellData;
    use eq_db_repos::tables::spells_new::SpellsNew;
    use std::sync::Arc;

    struct AllInstant;
    impl crate::hooks::ZoneHooks for AllInstant {
        fn aa_instant_cast(&self, _z: &Server, _client: u16, _rank_spell: u16) -> bool {
            true
        }
    }

    crate::timer::set_for_test(0);
    let (mut s, _) = crate::itest::server(
        0,
        crate::itest::dead_db(),
        vec![crate::itest::test_zone_row()],
    );
    s.zone = Some(crate::zone::Zone::new(
        &s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0,
    ));
    // two self heals of 5: 4100 with a 3 s cast, 4101 instant
    for (id, cast_time) in [(4100u16, 3000u32), (4101, 0)] {
        let mut sp = SpellData::from_row(SpellsNew::default(), id);
        sp.formula.effect_id = [254; 12];
        sp.formula.effect_id[0] = eq_formulas::spells::se::CURRENT_HP;
        sp.formula.formula[0] = 100;
        sp.formula.base_value[0] = 5;
        sp.formula.target_type = 6;
        sp.formula.cast_time = cast_time;
        sp.formula.resist_type = 0;
        s.spells.insert_for_test(sp);
    }
    let ab = |id: u32, first: i32| AaAbility {
        id,
        first_rank_id: first,
        ..Default::default()
    };
    let rk = |id: u32, spell: i32, spell_type: i32| AaRanks {
        spell,
        spell_type,
        recast_time: 60,
        ..rank(id, 1, 1, -1)
    };
    // the stock zone of the fixture is a combat zone (the zone restrictions of a cast)
    s.zone.as_mut().unwrap().can_combat = true;
    s.zone.as_mut().unwrap().aa = Arc::new(AaData::from_rows(
        vec![ab(50, 500), ab(60, 600)],
        vec![rk(500, 4100, 5), rk(600, 4101, 6)],
        vec![],
        vec![],
    ));
    let client = |s: &mut Server, class: u8| {
        let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
        c.class_ = class;
        c.level = 10;
        c.client_state = ClientState::Connected;
        c.conn_state = ConnState::ClientConnectFinished;
        c.current_hp = 20;
        c.max_hp = 100;
        c.aa.ranks.insert(50, (1, 0));
        c.aa.ranks.insert(60, (1, 0));
        s.entity.add_client(c)
    };
    let began = |s: &Server, id: u16| {
        s.entity.clients[&id]
            .outbox
            .iter()
            .any(|(op, _)| *op == OP_BeginCast)
    };
    let timer_runs = |s: &Server, id: u16, spell_type: u32| {
        s.entity.clients[&id].ptimers.remaining(
            crate::ptimer::AA_START + spell_type,
            crate::unix_now() as u32,
        ) > 0
    };

    // aa.cpp:1322-1329: a crouched client is refused (only a sitting one stands up by itself)
    let id = client(&mut s, 2);
    s.entity
        .clients
        .get_mut(&id)
        .unwrap()
        .combat
        .client_action(crate::npc::EA_CROUCHING);
    s.activate_aa(id, 500, 0).await;
    assert!(!began(&s, id) && !timer_runs(&s, id, 5));

    // stock: the 3 s AA starts a cast; a second AA while casting is refused, unless a bard's instant
    for (class, instant) in [(2u8, false), (crate::bard::BARD, true)] {
        let id = client(&mut s, class);
        s.activate_aa(id, 500, 0).await;
        assert!(began(&s, id) && s.entity.clients[&id].casting.is_casting());
        s.entity.clients.get_mut(&id).unwrap().outbox.clear();
        s.activate_aa(id, 600, 0).await;
        let c = &s.entity.clients[&id];
        assert_eq!(c.current_hp, if instant { 25 } else { 20 }, "class {class}");
        assert!(c.casting.is_casting(), "the first cast goes on");
        assert!(!began(&s, id), "no begin-cast packet for the instant AA");
        assert_eq!(timer_runs(&s, id, 6), instant);
    }

    // the hook: the 3 s AA lands at once, no cast bar
    s.hooks = Arc::new(AllInstant);
    let id = client(&mut s, 2);
    s.activate_aa(id, 500, 0).await;
    let c = &s.entity.clients[&id];
    assert_eq!(c.current_hp, 25);
    assert!(!c.casting.is_casting());
    assert!(!began(&s, id));
    assert!(timer_runs(&s, id, 5));
}

/// An instant AA of a self CurrentHP effect of `base` is activated: what its client was sent.
async fn instant_aa_outbox(base: i32) -> Vec<(eq_rof2::EmuOp, Vec<u8>)> {
    instant_aa_outbox_at(base, 6).await
}

/// `instant_aa_outbox` for a spell of target type `target_type`, nothing targeted.
async fn instant_aa_outbox_at(base: i32, target_type: i32) -> Vec<(eq_rof2::EmuOp, Vec<u8>)> {
    let (s, id, _) = instant_aa_run(base, target_type, None, true, false).await;
    s.entity.clients[&id].outbox.to_vec()
}

/// `instant_aa_outbox_at`'s run, with the zone and the client it left, and a player script (`global/player.lua`) when given.
async fn instant_aa_run(
    base: i32,
    target_type: i32,
    script: Option<&str>,
    instant: bool,
    npc_target: bool,
) -> (crate::Server, u16, u16) {
    use crate::Server;
    use crate::client::{ClientState, ConnState};
    use std::sync::Arc;

    struct Instant;
    impl crate::hooks::ZoneHooks for Instant {
        fn aa_instant_cast(&self, _z: &Server, _client: u16, _rank_spell: u16) -> bool {
            true
        }
    }

    crate::timer::set_for_test(0);
    let (mut s, _) = crate::itest::server(
        0,
        crate::itest::dead_db(),
        vec![crate::itest::test_zone_row()],
    );
    s.zone = Some(crate::zone::Zone::new(
        &s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0,
    ));
    // a 15 tic buff of a heal over time (`short_buff` off: it takes a long buff slot), with hit numbers
    let mut sp = crate::spell_effects::tests::spell(
        4100,
        eq_formulas::spells::se::CURRENT_HP,
        base,
        15,
        false,
    );
    sp.formula.target_type = target_type;
    sp.numhits = 10;
    s.spells.insert_for_test(sp);
    s.zone.as_mut().unwrap().can_combat = true;
    s.zone.as_mut().unwrap().aa = Arc::new(AaData::from_rows(
        vec![AaAbility {
            id: 50,
            first_rank_id: 500,
            ..Default::default()
        }],
        vec![AaRanks {
            spell: 4100,
            spell_type: 5,
            recast_time: 60,
            ..rank(500, 1, 1, -1)
        }],
        vec![],
        vec![],
    ));
    // (a pet spell goes the stock way: a 0 cast time AA begins and ends at once)
    if instant && target_type != 14 {
        s.hooks = Arc::new(Instant);
    }
    let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
    c.class_ = 2;
    c.level = 10;
    c.client_state = ClientState::Connected;
    c.conn_state = ConnState::ClientConnectFinished;
    c.current_hp = 20;
    c.max_hp = 100;
    // mana the client was not told of yet (a regen tic): a cast that costs no mana reports none (SpellFinished calls
    // SetMana only for a `mana_used > 0`)
    c.mana = 50;
    c.max_mana = 100;
    c.aa.ranks.insert(50, (1, 0));
    let id = s.entity.add_client(c);
    if let Some(script) = script {
        // (one directory per run: the tests run side by side)
        static RUN: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let n = RUN.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("zz_aa_script_{}_{n}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("global")).unwrap();
        std::fs::write(dir.join("global/player.lua"), script).unwrap();
        s.quests = Some(crate::quest::Quests::start(
            vec![dir.clone()],
            vec![],
            "qeynos2",
            0,
            s.spells.valid(),
            std::collections::HashMap::new(),
            (2, 0, "North Qeynos".into()),
            None,
        ));
    }
    // an NPC for the AA to be aimed at (its id is 0 when none)
    let npc = if npc_target {
        s.add_npc(crate::npc::Npc::new(
            Arc::new(crate::npc_types::NpcType::default()),
            0,
            [0.0; 4],
            None,
        ))
    } else {
        0
    };
    s.activate_aa(id, 500, npc).await;
    s.quest_flush().await;
    (s, id, npc)
}

/// `Mob::CastSpell` raises EVENT_CAST_BEGIN for an AA too (spells.cpp:248), and a client's script that answers non-zero
/// cancels the cast: no OP_BeginCast, the spell bar enabled again. Before, only a gem or an item cast raised it.
#[tokio::test]
async fn an_aa_cast_raises_the_cast_begin_event_and_a_script_cancels_it() {
    let took = |s: &crate::Server, id: u16| {
        s.entity.clients[&id]
            .buffs
            .slots
            .iter()
            .flatten()
            .any(|b| b.row.spell_id == 4100)
    };
    let (s, id, _) = instant_aa_run(5, 6, None, false, false).await;
    assert!(took(&s, id), "no script: the AA's spell lands");
    let script = "function event_cast_begin(e) e.self:SetEntityVariable('begin', tostring(e.spell.valid)) return 1 end\n";
    let (s, id, _) = instant_aa_run(5, 6, Some(script), false, false).await;
    assert_eq!(
        s.quest_prox
            .npc_vars
            .get(&(id, "begin".to_string()))
            .map(String::as_str),
        Some("false"),
        "the event reached the script"
    );
    assert!(!took(&s, id), "the script's answer cancelled the cast");
    assert!(
        s.entity.clients[&id]
            .outbox
            .iter()
            .any(|(op, _)| *op == OP_ManaChange),
        "the spell bar is enabled again"
    );
}

/// `Mob::CastedSpellFinished` ends a client's cast with `SendSpellBarEnable(spell_id)`: the OP_ManaChange names the gem
/// that holds the spell (`Client::FindMemmedSpellBySpellID`), -1 when it is in none. An AA's casting slot (0xFF) is not
/// a gem. Before, the Rust zone sent the casting slot, so an AA's packet said 255. A cast that costs no mana sends no
/// other OP_ManaChange: `SetMana(GetMana() - mana_used)` is only for a `mana_used > 0` (before, the Rust zone reported
/// the unreported regen at that point).
#[tokio::test]
async fn an_aa_cast_ends_with_a_spell_bar_enable_that_names_no_gem() {
    let slots: Vec<i32> = instant_aa_outbox(5)
        .await
        .iter()
        .filter(|(op, _)| *op == OP_ManaChange)
        .map(|(_, p)| i32::from_le_bytes(p[16..20].try_into().unwrap()))
        .collect();
    assert_eq!(slots, vec![-1]);
}

/// `CastedSpellFinished` raises EVENT_CAST for every caster (spells.cpp:1744-1790): a client's own cast too, once its spell landed;
/// the target is the caster's own for a spell that needs none.
#[tokio::test]
async fn a_clients_real_cast_raises_the_cast_event() {
    let script = "function event_cast(e) e.self:SetEntityVariable('cast', e.caster_level .. ':' .. e.target_id) end\n";
    let (s, id, _) = instant_aa_run(5, 6, Some(script), false, false).await;
    let level = s.entity.clients[&id].level;
    assert_eq!(
        s.quest_prox
            .npc_vars
            .get(&(id, "cast".to_string()))
            .map(String::as_str),
        Some(format!("{level}:{id}").as_str())
    );
}

/// EVENT_CAST names the id `CastSpell` was given (spells.cpp:362-374, :409): an AA of a self spell aimed at an NPC reports that NPC;
/// an item click of a self spell with no target reports the caster; a script's `CastSpell` the id the script gave; and a bard's
/// instant item click, which calls `SpellFinished` directly (:7305-7308), raises no EVENT_CAST at all.
#[tokio::test]
async fn the_cast_event_names_the_id_the_cast_was_given_and_a_bards_instant_click_raises_none() {
    let script = "function event_cast(e) e.self:SetEntityVariable('cast', e.target_id) end\n";
    let (mut s, id, npc) = instant_aa_run(5, 6, Some(script), false, true).await;
    let var = |s: &crate::Server| {
        s.quest_prox
            .npc_vars
            .get(&(id, "cast".to_string()))
            .cloned()
    };
    assert_eq!(var(&s), Some(npc.to_string()), "an AA aimed at an NPC");
    let entry = s.spells.get(4100).unwrap().clone();
    let clear = |s: &mut crate::Server| {
        s.quest_prox.npc_vars.remove(&(id, "cast".to_string()));
    };
    // (the AA's rapid recast timer is over)
    crate::timer::set_for_test(crate::timer::current_time().wrapping_add(1000));
    // an item click of a self spell with no target: the caster
    clear(&mut s);
    s.cast_item_slot(id, 0, &entry, -1, 0, false).await;
    s.quest_flush().await;
    assert_eq!(var(&s), Some(id.to_string()), "an item click, no target");
    // a bard's instant click: no EVENT_CAST
    crate::timer::set_for_test(crate::timer::current_time().wrapping_add(1000));
    clear(&mut s);
    s.cast_item_slot(id, 0, &entry, -1, 0, true).await;
    s.quest_flush().await;
    assert_eq!(var(&s), None, "a bard's instant click");
    // a script's CastSpell of a self spell at an NPC: the NPC
    crate::timer::set_for_test(crate::timer::current_time().wrapping_add(1000));
    clear(&mut s);
    s.quest_do(eq_quest_lua::HostAction::CastSpell {
        caster: u32::from(id),
        target: u32::from(npc),
        spell: 4100,
        cast_time: 0,
    })
    .await;
    s.quest_flush().await;
    assert_eq!(var(&s), Some(npc.to_string()), "a script's CastSpell");
}

/// `TryTriggerOnCastProc` and `TrySympatheticProc` go by the caster's own target (`Mob::target`, spells.cpp:1753): a script's self
/// cast given 0 still fires a trigger-on-cast spell at the caster's target; with none, a spell that needs no target lands on the
/// caster (spell_effects.cpp:6378-6386) and one that needs a target lands nowhere.
#[tokio::test]
async fn a_trigger_on_cast_lands_on_the_casters_target_not_on_the_id_the_cast_was_given() {
    use crate::buffs::Buff;
    use eq_db_repos::tables::character_buffs::CharacterBuffs;
    for with_target in [false, true] {
        let (mut s, id, _npc) = instant_aa_run(5, 6, None, false, true).await;
        let mut focus = crate::spell_effects::tests::spell(600, 339, 100, 10, false);
        focus.limit_value[0] = 700;
        focus.formula.classes[7] = 255;
        s.spells.insert_for_test(focus);
        // 700 needs no target, 701 does
        for (sid, target_type) in [(700u16, 6), (701, 5)] {
            let mut t =
                crate::spell_effects::tests::spell(sid, i32::from(sid - 699), 10, 15, false);
            t.formula.target_type = target_type;
            t.formula.good_effect = 1;
            t.formula.classes = [1; 16];
            s.spells.insert_for_test(t);
        }
        let b = s.buffs_mut(id).unwrap();
        b.slots.resize_with(6, || None);
        b.slots[0] = Some(Buff {
            row: CharacterBuffs {
                spell_id: 600,
                caster_level: 30,
                ticsremaining: 50,
                ..Default::default()
            },
            caster: 0,
        });
        // (two foci: the second fires 701)
        let mut focus2 = crate::spell_effects::tests::spell(601, 339, 100, 10, false);
        focus2.limit_value[0] = 701;
        focus2.formula.classes[7] = 255;
        s.spells.insert_for_test(focus2);
        s.buffs_mut(id).unwrap().slots[1] = Some(Buff {
            row: CharacterBuffs {
                spell_id: 601,
                caster_level: 30,
                ticsremaining: 50,
                ..Default::default()
            },
            caster: 0,
        });
        s.entity.clients.get_mut(&id).unwrap().combat.target = with_target.then_some(id);
        crate::timer::set_for_test(crate::timer::current_time().wrapping_add(1000));
        s.quest_cast_spell(id, 0, 4100, 0).await;
        let has = |s: &mut crate::Server, who: u16, spell: u16| {
            s.buffs_mut(who)
                .is_some_and(|b| b.slots.iter().flatten().any(|b| b.row.spell_id == spell))
        };
        assert!(
            has(&mut s, id, 700),
            "the spell that needs no target lands on the caster, target {with_target}"
        );
        assert_eq!(
            has(&mut s, id, 701),
            with_target,
            "the one that needs a target lands on the caster's target only when it has one"
        );
    }
}

/// A client's script cast takes the item click's way before any aim (`CastSpell`: the implied targeting pass, then the checks on the
/// target, spells.cpp:173-192): the aim of the spell (a pet spell of a caster with no pet) is refused only when the cast finishes
/// (`DetermineSpellTargets`), after the begin was sent.
#[tokio::test]
async fn a_scripts_cast_is_refused_at_its_finish_and_not_before_its_begin() {
    let (mut s, id, npc) = instant_aa_run(5, 6, None, false, true).await;
    let mut pet = crate::spell_effects::tests::spell(4200, 1, 10, 15, false);
    pet.formula.target_type = crate::spell_targets::st::PET;
    pet.formula.good_effect = 1;
    s.spells.insert_for_test(pet);
    crate::timer::set_for_test(crate::timer::current_time().wrapping_add(1000));
    s.entity.clients.get_mut(&id).unwrap().outbox.clear();
    s.quest_cast_spell(id, npc, 4200, 0).await;
    assert!(
        s.entity.clients[&id]
            .outbox
            .iter()
            .any(|(op, _)| *op == OP_BeginCast),
        "the cast began"
    );
    // refused at its finish: nothing landed on anyone and the caster is not left casting
    for who in [id, npc] {
        assert!(
            s.buffs_mut(who).is_none_or(|b| !b
                .slots
                .iter()
                .flatten()
                .any(|b| b.row.spell_id == 4200)),
            "nothing landed on {who}"
        );
    }
    assert!(!s.entity.clients[&id].casting.is_casting());
}

/// The foci go by the caster's target whoever it is (`Mob::target`): a third mob gets the trigger-on-cast spell, and a corpse is
/// reached by `SpellFinished`, which says SPELL_NO_HOLD for a detrimental spell (`SpellOnTarget`, spells.cpp:3916-3923).
#[tokio::test]
async fn a_trigger_on_cast_goes_to_a_third_mob() {
    use crate::buffs::Buff;
    use eq_db_repos::tables::character_buffs::CharacterBuffs;
    let (mut s, id, third) = instant_aa_run(5, 6, None, false, true).await;
    let mut focus = crate::spell_effects::tests::spell(600, 339, 100, 10, false);
    focus.limit_value[0] = 701;
    focus.formula.classes[7] = 255;
    s.spells.insert_for_test(focus);
    let mut t = crate::spell_effects::tests::spell(701, 0, -50, 0, true);
    t.formula.target_type = 5;
    t.formula.classes = [1; 16];
    t.range = 1000.0;
    s.spells.insert_for_test(t);
    let b = s.buffs_mut(id).unwrap();
    b.slots.resize_with(6, || None);
    b.slots[0] = Some(Buff {
        row: CharacterBuffs {
            spell_id: 600,
            caster_level: 30,
            ticsremaining: 50,
            ..Default::default()
        },
        caster: 0,
    });
    s.entity.clients.get_mut(&id).unwrap().combat.target = Some(third);
    crate::timer::set_for_test(crate::timer::current_time().wrapping_add(1000));
    let n = s.entity.npcs.get_mut(&third).unwrap();
    (n.current_hp, n.max_hp) = (1000, 1000);
    s.quest_cast_spell(id, 0, 4100, 0).await;
    assert!(
        s.entity.npcs[&third].current_hp < 1000,
        "the proc hit the third mob"
    );
    // a corpse as the target: SpellFinished goes on with it and says SPELL_NO_HOLD
    s.entity.corpses.insert(
        4000,
        crate::death::Corpse {
            position: [0.0; 4],
            spawn: crate::pod::zeroed(),
            decay: crate::timer::Timer::new(60_000),
            loot: crate::corpse::CorpseLoot::empty(10, 0),
            player: None,
        },
    );
    s.entity.clients.get_mut(&id).unwrap().combat.target = Some(4000);
    crate::timer::set_for_test(crate::timer::current_time().wrapping_add(1000));
    s.entity.clients.get_mut(&id).unwrap().outbox.clear();
    s.quest_cast_spell(id, 0, 4100, 0).await;
    assert!(
        s.entity.clients[&id]
            .outbox
            .iter()
            .any(|(op, b)| *op == OP_SimpleMessage && b[..4] == 263u32.to_le_bytes()),
        "SPELL_NO_HOLD at the corpse"
    );
}

/// `TryTwincast` casts the spell once more with `SpellFinished(spell_id, Mob::target, ...)` (mob.cpp:5932-5941): at the caster's
/// target, not at the one the cast was aimed at, and once, not once per target hit.
#[tokio::test]
async fn a_twincast_goes_to_the_casters_target() {
    use crate::buffs::Buff;
    use eq_db_repos::tables::character_buffs::CharacterBuffs;
    let (mut s, id, aimed) = instant_aa_run(5, 6, None, false, true).await;
    let other = s.add_npc(crate::npc::Npc::new(
        std::sync::Arc::new(crate::npc_types::NpcType {
            max_hp: 1000,
            current_hp: 1000,
            ..Default::default()
        }),
        0,
        [0.0; 4],
        None,
    ));
    let mut focus = crate::spell_effects::tests::spell(600, 399, 100, 10, false);
    focus.formula.classes = [255; 16];
    s.spells.insert_for_test(focus);
    let mut nuke = crate::spell_effects::tests::spell(4300, 0, -50, 0, true);
    nuke.formula.target_type = 5;
    nuke.formula.classes = [255; 16];
    nuke.range = 1000.0;
    s.spells.insert_for_test(nuke);
    let b = s.buffs_mut(id).unwrap();
    b.slots.resize_with(6, || None);
    b.slots[0] = Some(Buff {
        row: CharacterBuffs {
            spell_id: 600,
            caster_level: 30,
            ticsremaining: 50,
            ..Default::default()
        },
        caster: 0,
    });
    s.entity.clients.get_mut(&id).unwrap().combat.target = Some(other);
    crate::timer::set_for_test(crate::timer::current_time().wrapping_add(1000));
    let n = s.entity.npcs.get_mut(&aimed).unwrap();
    (n.current_hp, n.max_hp) = (1000, 1000);
    s.quest_cast_spell(id, aimed, 4300, 0).await;
    let hp = |s: &crate::Server, n: u16| s.entity.npcs[&n].current_hp;
    assert!(hp(&s, aimed) < 1000, "the cast hit its target");
    assert!(hp(&s, other) < 1000, "the twincast hit the caster's target");
    assert!(hp(&s, aimed) > 900, "and the aimed one only once");
}

/// The caster's foci as buffs: a twincast (399) and a trigger on cast (339) firing `trigger`.
fn give_foci(s: &mut crate::Server, id: u16, twincast: bool, trigger: Option<u16>) {
    use crate::buffs::Buff;
    use eq_db_repos::tables::character_buffs::CharacterBuffs;
    let mut slots = vec![];
    if twincast {
        slots.push((600u16, 399, 0));
    }
    if let Some(t) = trigger {
        slots.push((601, 339, i32::from(t)));
    }
    for (slot, (spell, effect, limit)) in slots.into_iter().enumerate() {
        let mut f = crate::spell_effects::tests::spell(spell, effect, 100, 10, false);
        f.limit_value[0] = limit;
        f.formula.classes = [255; 16];
        s.spells.insert_for_test(f);
        let b = s.buffs_mut(id).unwrap();
        b.slots.resize_with(6, || None);
        b.slots[slot] = Some(Buff {
            row: CharacterBuffs {
                spell_id: spell,
                caster_level: 30,
                ticsremaining: 50,
                ..Default::default()
            },
            caster: 0,
        });
    }
}

fn buff_of(s: &mut crate::Server, who: u16, spell: u16) -> bool {
    s.buffs_mut(who)
        .is_some_and(|b| b.slots.iter().flatten().any(|b| b.row.spell_id == spell))
}

/// `CastedSpellFinished` runs the foci (spells.cpp:1753-1757); the casts that call `SpellFinished` directly do not: an instant AA and
/// a bard's instant item click (a discipline's is the same flow as the AA's).
#[tokio::test]
async fn an_instant_aa_and_a_bards_instant_click_run_no_foci() {
    // the trigger-on-cast spell is a self buff
    let mut proc = crate::spell_effects::tests::spell(700, 2, 10, 15, false);
    proc.formula.target_type = 6;
    proc.formula.good_effect = 1;
    proc.formula.classes = [1; 16];
    // an instant AA
    let (mut s, id, _) = instant_aa_run(5, 6, None, true, false).await;
    s.spells.insert_for_test(proc.clone());
    give_foci(&mut s, id, false, Some(700));
    s.reset_aa_timers(id);
    crate::timer::set_for_test(crate::timer::current_time().wrapping_add(1000));
    s.activate_aa(id, 500, 0).await;
    assert!(!buff_of(&mut s, id, 700), "an instant AA");
    // a click of an item: the foci run for a plain click, not for a bard's instant one
    for (bard, runs) in [(false, true), (true, false)] {
        let (mut s, id, _) = instant_aa_run(5, 6, None, false, false).await;
        s.spells.insert_for_test(proc.clone());
        give_foci(&mut s, id, false, Some(700));
        if bard {
            s.entity.clients.get_mut(&id).unwrap().class_ = 8;
        }
        crate::timer::set_for_test(crate::timer::current_time().wrapping_add(1000));
        let sp = s.spells.get(4100).unwrap().clone();
        s.cast_item_slot(id, id, &sp, -1, 0, bard).await;
        assert_eq!(
            buff_of(&mut s, id, 700),
            runs,
            "an instant click, bard {bard}"
        );
    }
}

/// What `SpellFinished` says for a target that is not there (ST_Target: SPELL_NEED_TAR, spells.cpp:2038-2042), and for a detrimental
/// spell at a corpse (SPELL_NO_HOLD, :3916-3923, but for a GM): the strings the twincast and the procs now reach.
#[tokio::test]
async fn spell_finished_says_need_target_and_no_hold() {
    let (mut s, id, _) = instant_aa_run(5, 6, None, false, false).await;
    let string_ids = |s: &crate::Server| -> Vec<u32> {
        s.entity.clients[&id]
            .outbox
            .iter()
            .filter(|(op, _)| *op == OP_SimpleMessage)
            .map(|(_, b)| u32::from_le_bytes(b[..4].try_into().unwrap()))
            .collect()
    };
    let mut nuke = crate::spell_effects::tests::spell(4301, 0, -50, 0, true);
    nuke.formula.target_type = 5;
    nuke.formula.classes = [255; 16];
    nuke.range = 1000.0;
    let nuke = std::sync::Arc::new(nuke);
    s.entity.clients.get_mut(&id).unwrap().outbox.clear();
    // (no id, and an id that names nothing: `GetMob` gives null)
    for none in [0, 777] {
        s.entity.clients.get_mut(&id).unwrap().outbox.clear();
        s.spell_finished(id, none, &nuke).await;
        assert_eq!(string_ids(&s), [214], "SPELL_NEED_TAR for {none}");
    }
    s.entity.corpses.insert(
        4000,
        crate::death::Corpse {
            position: [0.0; 4],
            spawn: crate::pod::zeroed(),
            decay: crate::timer::Timer::new(60_000),
            loot: crate::corpse::CorpseLoot::empty(10, 0),
            player: None,
        },
    );
    // (a corpse the caster targeted)
    s.entity.clients.get_mut(&id).unwrap().combat.target = Some(4000);
    for (gm, said) in [(0, vec![263u32]), (1, vec![])] {
        s.entity.clients.get_mut(&id).unwrap().pp.gm = gm;
        s.entity.clients.get_mut(&id).unwrap().outbox.clear();
        s.spell_finished(id, 4000, &nuke).await;
        assert_eq!(string_ids(&s), said, "SPELL_NO_HOLD, gm {gm}");
    }
}

/// `SpellFinished` of a focus has `isproc` false: the twincast takes the spell's endurance cost once more (spells.cpp:2772-2778).
#[tokio::test]
async fn a_twincast_pays_the_endurance_cost_again() {
    let mut left = vec![];
    for twincast in [false, true] {
        let (mut s, id, aimed) = instant_aa_run(5, 6, None, false, true).await;
        give_foci(&mut s, id, twincast, None);
        let mut nuke = crate::spell_effects::tests::spell(4300, 0, -5, 0, true);
        nuke.formula.target_type = 5;
        nuke.formula.classes = [255; 16];
        nuke.formula.endurance_cost = 30;
        nuke.range = 1000.0;
        s.spells.insert_for_test(nuke);
        crate::timer::set_for_test(crate::timer::current_time().wrapping_add(1000));
        let c = s.entity.clients.get_mut(&id).unwrap();
        (c.endurance, c.max_end) = (200, 200);
        c.combat.target = Some(aimed);
        let n = s.entity.npcs.get_mut(&aimed).unwrap();
        (n.current_hp, n.max_hp) = (1000, 1000);
        s.quest_cast_spell(id, aimed, 4300, 0).await;
        left.push(s.entity.clients[&id].endurance);
    }
    // (the script's own cast pays nothing here: the twincast's 30 is the difference)
    assert_eq!(left[0] - left[1], 30, "{left:?}");
}

/// `NPC::Death` clears the killer's target when it is the dead NPC (attack.cpp:2974; `RemoveFromTargets` does the same for every
/// mob that had it, :2551), and the corpse takes the NPC's id: a twincast and a trigger on cast after a killing nuke see no target,
/// so the twincast says SPELL_NEED_TAR (`SpellFinished` with none) and a proc that needs a target does nothing; nothing says
/// SPELL_NO_HOLD at the corpse. A corpse the caster targeted on purpose keeps SPELL_NO_HOLD (the test above).
#[tokio::test]
async fn the_foci_after_a_killing_nuke_see_no_target_and_not_its_corpse() {
    let (mut s, id, victim) = instant_aa_run(5, 6, None, false, true).await;
    give_foci(&mut s, id, true, Some(701));
    let mut nuke = crate::spell_effects::tests::spell(4300, 0, -500, 0, true);
    nuke.formula.target_type = 5;
    nuke.formula.classes = [255; 16];
    nuke.range = 1000.0;
    s.spells.insert_for_test(nuke);
    let mut proc = crate::spell_effects::tests::spell(701, 0, -50, 0, true);
    proc.formula.target_type = 5;
    proc.formula.classes = [255; 16];
    proc.range = 1000.0;
    s.spells.insert_for_test(proc);
    crate::timer::set_for_test(crate::timer::current_time().wrapping_add(1000));
    let n = s.entity.npcs.get_mut(&victim).unwrap();
    (n.current_hp, n.max_hp) = (10, 10);
    s.entity.clients.get_mut(&id).unwrap().combat.target = Some(victim);
    s.entity.clients.get_mut(&id).unwrap().outbox.clear();
    s.quest_cast_spell(id, victim, 4300, 0).await;
    assert!(!s.entity.npcs.contains_key(&victim), "the nuke killed it");
    assert!(
        s.entity.corpses.contains_key(&victim),
        "the corpse has its id"
    );
    assert_eq!(s.entity.clients[&id].combat.target, None);
    let ids: Vec<u32> = s.entity.clients[&id]
        .outbox
        .iter()
        .filter(|(op, _)| *op == OP_SimpleMessage)
        .map(|(_, b)| u32::from_le_bytes(b[..4].try_into().unwrap()))
        .collect();
    assert!(
        !ids.contains(&263),
        "no SPELL_NO_HOLD at the corpse: {ids:?}"
    );
    assert_eq!(ids, [214], "the twincast found no target: {ids:?}");
}

/// A spell trigger (SE 340) of a nuke that killed its target fires at the id of the dead NPC, which the corpse now has: the caster did
/// not target that corpse, so nothing says SPELL_NO_HOLD (C++ finishes the proc at the dead NPC object, which it may attack).
#[tokio::test]
async fn a_spell_trigger_after_the_kill_says_nothing_at_the_corpse() {
    let (mut s, id, victim) = instant_aa_run(5, 6, None, false, true).await;
    let mut proc = crate::spell_effects::tests::spell(701, 0, -50, 0, true);
    proc.formula.target_type = 5;
    proc.formula.classes = [255; 16];
    proc.range = 1000.0;
    s.spells.insert_for_test(proc);
    let mut nuke = crate::spell_effects::tests::spell(4302, 0, -500, 0, true);
    nuke.formula.target_type = 5;
    nuke.formula.classes = [255; 16];
    nuke.range = 1000.0;
    nuke.formula.effect_id[1] = 340;
    nuke.formula.base_value[1] = 100;
    nuke.formula.formula[1] = 100;
    nuke.limit_value[1] = 701;
    s.spells.insert_for_test(nuke);
    crate::timer::set_for_test(crate::timer::current_time().wrapping_add(1000));
    let n = s.entity.npcs.get_mut(&victim).unwrap();
    (n.current_hp, n.max_hp) = (10, 10);
    s.entity.clients.get_mut(&id).unwrap().combat.target = Some(victim);
    s.entity.clients.get_mut(&id).unwrap().outbox.clear();
    s.quest_cast_spell(id, victim, 4302, 0).await;
    assert!(s.entity.corpses.contains_key(&victim), "it died");
    let ids: Vec<u32> = s.entity.clients[&id]
        .outbox
        .iter()
        .filter(|(op, _)| *op == OP_SimpleMessage)
        .map(|(_, b)| u32::from_le_bytes(b[..4].try_into().unwrap()))
        .collect();
    assert!(!ids.contains(&263), "{ids:?}");
}

/// `Mob::Damage` adds the damage credit and no hate (`AddToHateList(attacker, 0, damage)`, attack.cpp:4074-4082): the hate of a
/// nuke is `CheckAggroAmount`'s alone (plus the initial aggro bonus of a first hit). Before, the damage was added as hate too.
#[tokio::test]
async fn a_nuke_adds_its_aggro_amount_once() {
    let (mut s, id, npc) = instant_aa_run(5, 6, None, false, true).await;
    let n = s.entity.npcs.get_mut(&npc).unwrap();
    (n.current_hp, n.max_hp) = (100_000, 100_000);
    let mut nuke = crate::spell_effects::tests::spell(4300, 0, -500, 0, true);
    nuke.formula.target_type = 5;
    nuke.formula.classes = [255; 16];
    nuke.range = 1000.0;
    let nuke = std::sync::Arc::new(nuke);
    crate::timer::set_for_test(crate::timer::current_time().wrapping_add(1000));
    let aggro = s.check_aggro_amount(id, &nuke, npc, false);
    let bonus = crate::aggro::initial_aggro_bonus(&s.rules, &s.entity.npcs[&npc]);
    assert!(aggro > 0);
    s.spell_finished(id, npc, &nuke).await;
    let hate = s.entity.npcs[&npc].combat.hate.hate_of(id);
    assert_eq!(hate, aggro + bonus, "the aggro amount once");
    assert!(s.entity.npcs[&npc].current_hp < 100_000, "it landed");
}

/// A damage over time tic adds the amount of the tic as hate, but for a feigned client (spell_effects.cpp:3944-3960); the damage
/// itself adds none, and does not put the caster on the list.
#[tokio::test]
async fn a_dot_tic_adds_its_amount_as_hate_unless_the_caster_feigns() {
    use crate::buffs::Buff;
    use eq_db_repos::tables::character_buffs::CharacterBuffs;
    for feigned in [false, true] {
        let (mut s, id, npc) = instant_aa_run(5, 6, None, false, true).await;
        let n = s.entity.npcs.get_mut(&npc).unwrap();
        (n.current_hp, n.max_hp) = (100_000, 100_000);
        n.combat.hate.add(id, 1, 0);
        let mut dot = crate::spell_effects::tests::spell(4310, 0, -40, 20, true);
        dot.formula.target_type = 5;
        s.spells.insert_for_test(dot);
        let b = s.buffs_mut(npc).unwrap();
        b.slots.resize_with(4, || None);
        b.slots[0] = Some(Buff {
            row: CharacterBuffs {
                spell_id: 4310,
                caster_level: 30,
                ticsremaining: 10,
                ..Default::default()
            },
            caster: id,
        });
        b.tick.trigger();
        // a hate modifier of 50 %: the tic's hate is the amount scaled by it, and the damage adds none
        s.buffs_mut(id).unwrap().stats.hatemod = -50;
        s.entity.clients.get_mut(&id).unwrap().combat.feigned = feigned;
        s.process_spell_ticks().await;
        let hp = s.entity.npcs[&npc].current_hp;
        assert!(hp < 100_000, "the tic hit");
        let hate = s.entity.npcs[&npc].combat.hate.hate_of(id);
        assert_eq!(hate, if feigned { 1 } else { 21 }, "feigned {feigned}");
    }
}

/// The hate of a damage over time tic is the amount before the caster's damage focus (spell_effects.cpp:3944-3960): a 50 %
/// SE 124 buff makes the tic 60 and its hate stays 40 (41 with the 1 the caster had); the damage adds none.
#[tokio::test]
async fn a_dot_tic_takes_its_hate_before_the_damage_focus() {
    use crate::buffs::Buff;
    use eq_db_repos::tables::character_buffs::CharacterBuffs;
    for (focus, damage) in [(false, 40), (true, 60)] {
        let (mut s, id, npc) = instant_aa_run(5, 6, None, false, true).await;
        let n = s.entity.npcs.get_mut(&npc).unwrap();
        (n.current_hp, n.max_hp) = (100_000, 100_000);
        n.combat.hate.add(id, 1, 0);
        let mut dot = crate::spell_effects::tests::spell(4310, 0, -40, 20, true);
        dot.formula.target_type = 5;
        s.spells.insert_for_test(dot);
        // the focus: SE 124 at 50 %, for detrimental spells (SE 138)
        let mut f = crate::spell_effects::tests::spell(4311, 124, 50, 0, false);
        f.formula.effect_id[1] = 138;
        f.formula.base_value[1] = 0;
        f.formula.classes = [1; 16];
        s.spells.insert_for_test(f);
        let b = s.buffs_mut(npc).unwrap();
        b.slots.resize_with(4, || None);
        b.slots[0] = Some(Buff {
            row: CharacterBuffs {
                spell_id: 4310,
                caster_level: 30,
                ticsremaining: 10,
                ..Default::default()
            },
            caster: id,
        });
        b.tick.trigger();
        if focus {
            let b = s.buffs_mut(id).unwrap();
            b.slots.resize_with(4, || None);
            b.slots[0] = Some(Buff {
                row: CharacterBuffs {
                    spell_id: 4311,
                    caster_level: 30,
                    ticsremaining: 100,
                    ..Default::default()
                },
                caster: id,
            });
        }
        s.process_spell_ticks().await;
        assert_eq!(
            s.entity.npcs[&npc].current_hp,
            100_000 - damage,
            "focus {focus}"
        );
        assert_eq!(
            s.entity.npcs[&npc].combat.hate.hate_of(id),
            41,
            "focus {focus}: the hate is the amount before the focus"
        );
    }
}

/// The hate of a spell goes through `AddToHateList` as a swing's does: TunnelVision scales the hate of anyone but the mob's target
/// (attack.cpp:3154-3166), and a pet on hold that is not engaged takes nobody onto its list (:3109-3118). Before, a spell's hate
/// had neither.
#[tokio::test]
async fn a_spells_hate_follows_tunnel_vision_and_a_held_pet() {
    for case in ["plain", "tunnel vision", "held pet"] {
        let (mut s, id, npc) = instant_aa_run(5, 6, None, false, true).await;
        let n = s.entity.npcs.get_mut(&npc).unwrap();
        (n.current_hp, n.max_hp) = (100_000, 100_000);
        match case {
            "tunnel vision" => {
                // 50% of the hate for anyone but its target
                n.ai.special[29] = 1;
                n.ai.special_param[29][0] = 50;
                n.combat.target = Some(4000);
            }
            "held pet" => {
                let mut pet = crate::pets::PetState::new(
                    4001,
                    b"Owner".to_vec(),
                    crate::pets::pet_type::NORMAL,
                    0,
                    0,
                );
                pet.held = true;
                n.pet = Some(pet);
            }
            _ => {}
        }
        let mut nuke = crate::spell_effects::tests::spell(4300, 0, -500, 0, true);
        nuke.formula.target_type = 5;
        nuke.formula.classes = [255; 16];
        nuke.range = 1000.0;
        let nuke = std::sync::Arc::new(nuke);
        crate::timer::set_for_test(crate::timer::current_time().wrapping_add(1000));
        let aggro = s.check_aggro_amount(id, &nuke, npc, false);
        let bonus = crate::aggro::initial_aggro_bonus(&s.rules, &s.entity.npcs[&npc]);
        s.spell_finished(id, npc, &nuke).await;
        let hate = &s.entity.npcs[&npc].combat.hate;
        match case {
            "plain" => assert_eq!(hate.hate_of(id), aggro + bonus),
            "tunnel vision" => assert_eq!(hate.hate_of(id), (aggro + bonus) / 2, "half"),
            _ => assert!(!hate.contains(id), "a held pet hates nobody new"),
        }
    }
}

/// EVENT_CAST_BEGIN reports the id `CastSpell` was given (spells.cpp:247), and a script's cast of a client passes that id on as a click
/// does: a self spell given 0 reports 0 there, the caster in EVENT_CAST; with `Spells:UseSpellImpliedTargeting` the pass rewrites the
/// id both events see (:173-192). A bard's instant click calls `SpellFinished` directly: no EVENT_CAST_BEGIN and no OP_BeginCast (:7305).
#[tokio::test]
async fn the_begin_event_sees_the_given_id_and_a_bards_instant_click_has_no_begin() {
    let script = "function event_cast_begin(e) e.self:SetEntityVariable('begin', e.target_id) end
                  function event_cast(e) e.self:SetEntityVariable('cast', e.target_id) end\n";
    let (mut s, id, npc) = instant_aa_run(5, 6, Some(script), false, true).await;
    let var = |s: &crate::Server, k: &str| s.quest_prox.npc_vars.get(&(id, k.to_string())).cloned();
    let clear = |s: &mut crate::Server| {
        for k in ["begin", "cast"] {
            s.quest_prox.npc_vars.remove(&(id, k.to_string()));
        }
        crate::timer::set_for_test(crate::timer::current_time().wrapping_add(1000));
        s.entity.clients.get_mut(&id).unwrap().outbox.clear();
    };
    let began = |s: &crate::Server| {
        s.entity.clients[&id]
            .outbox
            .iter()
            .any(|(op, _)| *op == OP_BeginCast)
    };
    // a script's CastSpell of a self spell given 0
    clear(&mut s);
    s.quest_do(eq_quest_lua::HostAction::CastSpell {
        caster: u32::from(id),
        target: 0,
        spell: 4100,
        cast_time: 0,
    })
    .await;
    s.quest_flush().await;
    assert_eq!(
        var(&s, "begin"),
        Some("0".to_string()),
        "the id the script gave"
    );
    assert_eq!(var(&s, "cast"), Some(id.to_string()), "the caster's own");
    // with implied targeting: a beneficial buff at an NPC that fights the caster goes to the caster, and both events say so
    let mut buff = crate::spell_effects::tests::spell(4101, 1, 10, 15, false);
    buff.formula.target_type = 5;
    buff.formula.good_effect = 1;
    buff.formula.classes = [1; 16];
    s.spells.insert_for_test(buff);
    s.rules.set("Spells:UseSpellImpliedTargeting", "true");
    s.entity.npcs.get_mut(&npc).unwrap().combat.target = Some(id);
    clear(&mut s);
    s.quest_do(eq_quest_lua::HostAction::CastSpell {
        caster: u32::from(id),
        target: u32::from(npc),
        spell: 4101,
        cast_time: 0,
    })
    .await;
    s.quest_flush().await;
    assert_eq!(
        var(&s, "begin"),
        Some(id.to_string()),
        "the begin event, implied"
    );
    assert_eq!(
        var(&s, "cast"),
        Some(id.to_string()),
        "the cast event, implied"
    );
    s.rules.set("Spells:UseSpellImpliedTargeting", "false");
    // a click: begin and the cast; a bard's instant click: neither, and no OP_BeginCast
    let entry = s.spells.get(4100).unwrap().clone();
    clear(&mut s);
    s.cast_item_slot(id, 0, &entry, -1, 0, false).await;
    s.quest_flush().await;
    assert_eq!(var(&s, "begin"), Some("0".to_string()), "a click");
    assert!(began(&s), "a click begins");
    clear(&mut s);
    s.cast_item_slot(id, 0, &entry, -1, 0, true).await;
    s.quest_flush().await;
    assert_eq!(
        var(&s, "begin"),
        None,
        "a bard's instant click: no begin event"
    );
    assert_eq!(var(&s, "cast"), None, "and no cast event");
    assert!(!began(&s), "and no OP_BeginCast");
}

/// `Mob::SpellOnTarget` ends a spell that is no damage spell (lifetap, bind affinity, AE nuke) with "1 damage message":
/// an OP_Damage of 0 for the spell (type 0xe7) to the clients near the target, the caster's own included. A damage spell
/// sends none (its hits are real). Before, no spell sent it.
#[tokio::test]
async fn a_spell_that_is_no_damage_spell_ends_with_a_zero_damage_packet() {
    let hits = |out: &[(eq_rof2::EmuOp, Vec<u8>)]| -> Vec<(u16, u16, u8, u16, i32)> {
        out.iter()
            .filter(|(op, _)| *op == OP_Damage)
            .map(|(_, p)| {
                (
                    u16::from_le_bytes([p[0], p[1]]),
                    u16::from_le_bytes([p[2], p[3]]),
                    p[4],
                    u16::from_le_bytes([p[5], p[6]]),
                    i32::from_le_bytes(p[7..11].try_into().unwrap()),
                )
            })
            .collect()
    };
    let heal = hits(&instant_aa_outbox(5).await);
    assert_eq!(heal.len(), 1);
    assert_eq!((heal[0].2, heal[0].3, heal[0].4), (0xe7, 4100, 0));
    assert_eq!(
        heal[0].0, heal[0].1,
        "a self spell: target and source are the caster"
    );
    // (the hit itself is an OP_Damage too, of 5)
    // (the damage spell here is a damage over time: its hits come with the tics, and none is a zero)
    assert!(hits(&instant_aa_outbox(-5).await).iter().all(|h| h.4 != 0));
}

/// `Mob::SpellFinished` ends a client's cast of a spell with hit numbers by sending the caster's own buff of it again
/// (`Client::SendBuffNumHitPacket`, an OP_BuffCreate of one buff): the hit count shows in the buff window. An AA cast
/// ends the same way. Before, a client cast sent it only when a hit used one up.
#[tokio::test]
async fn an_aa_cast_of_a_spell_with_hit_numbers_resends_the_buff_with_its_hits() {
    let out = instant_aa_outbox(5).await;
    let one_buff: Vec<_> = out
        .iter()
        .filter(|(op, p)| {
            *op == OP_BuffCreate
                && eq_rof2::pod::read::<eq_rof2::structs::emu::BuffIcon_Struct>(p)
                    .is_ok_and(|h| h.all_buffs == 0 && h.count == 1)
        })
        .collect();
    assert_eq!(one_buff.len(), 1);
}

/// `Mob::DoCastingChecksOnTarget(check_on_casting)`: with no target, a spell that is no area, group or self spell is
/// cancelled when the cast starts and without a word (an AA sends no spell bar packet either): a pet AA with no pet
/// ("You do not have a pet" is `DetermineSpellTargets`, never reached). Before, the zone said NO_PET and interrupted.
#[tokio::test]
async fn a_pet_aa_with_no_pet_is_cancelled_quietly() {
    let out = instant_aa_outbox_at(5, 14).await;
    let ops: Vec<_> = out.iter().map(|(o, _)| *o).collect();
    assert!(
        !ops.iter().any(|o| matches!(
            *o,
            OP_InterruptCast | OP_SimpleMessage | OP_ManaChange | OP_BeginCast
        )),
        "{ops:?}"
    );
}

/// The `aa_activate` hook sees an AA the client owns, and returning true skips the stock cast and
/// the recast timer.
#[tokio::test]
async fn aa_activate_hook_takes_the_activation_over() {
    use crate::Server;
    use crate::client::{ClientState, ConnState};
    use crate::spell_data::SpellData;
    use eq_db_repos::tables::spells_new::SpellsNew;
    use std::sync::{Arc, Mutex};

    struct Seen(Mutex<Vec<(u32, u32, i32)>>);
    impl crate::hooks::ZoneHooks for Seen {
        fn aa_activate<'a>(
            &'a self,
            _z: &'a mut Server,
            _client: u16,
            ability_id: u32,
            timer_type: u32,
            recast: i32,
        ) -> crate::hooks::Fut<'a, bool> {
            self.0
                .lock()
                .unwrap()
                .push((ability_id, timer_type, recast));
            Box::pin(async { true })
        }
    }

    crate::timer::set_for_test(0);
    let (mut s, _) = crate::itest::server(
        0,
        crate::itest::dead_db(),
        vec![crate::itest::test_zone_row()],
    );
    let seen = Arc::new(Seen(Mutex::new(vec![])));
    s.hooks = seen.clone();
    s.zone = Some(crate::zone::Zone::new(
        &s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0,
    ));
    let mut sp = SpellData::from_row(SpellsNew::default(), 4100);
    sp.formula.target_type = 6;
    sp.formula.cast_time = 3000;
    s.spells.insert_for_test(sp);
    s.zone.as_mut().unwrap().aa = Arc::new(AaData::from_rows(
        vec![AaAbility {
            id: 50,
            first_rank_id: 500,
            ..Default::default()
        }],
        vec![AaRanks {
            spell: 4100,
            spell_type: 5,
            recast_time: 60,
            ..rank(500, 1, 1, -1)
        }],
        vec![],
        vec![],
    ));
    let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
    c.class_ = 2;
    c.level = 10;
    c.client_state = ClientState::Connected;
    c.conn_state = ConnState::ClientConnectFinished;
    c.current_hp = 20;
    c.max_hp = 100;
    c.aa.ranks.insert(50, (1, 0));
    let id = s.entity.add_client(c);
    s.activate_aa(id, 500, 0).await;
    assert_eq!(*seen.0.lock().unwrap(), vec![(50, 5, 60)]);
    let c = &s.entity.clients[&id];
    assert!(c.outbox.iter().all(|(op, _)| *op != OP_BeginCast));
    assert_eq!(c.ptimers.remaining(crate::ptimer::AA_START + 5, 0), 0);
}

/// `Client:IncrementAA(rank_id)` (IncrementAlternateAdvancementRank): the rank's ability one point
/// past what the character has, free; an unknown rank does nothing.
#[tokio::test]
async fn increment_aa_grants_the_next_rank_of_the_ability() {
    use crate::client::{ClientState, ConnState};
    use std::sync::Arc;
    crate::timer::set_for_test(0);
    let (mut s, _) = crate::itest::server(
        0,
        crate::itest::dead_db(),
        vec![crate::itest::test_zone_row()],
    );
    s.zone = Some(crate::zone::Zone::new(
        &s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0,
    ));
    s.zone.as_mut().unwrap().aa = Arc::new(data());
    let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
    c.class_ = 1;
    c.level = 20;
    c.client_state = ClientState::Connected;
    c.conn_state = ConnState::ClientConnectFinished;
    let id = s.entity.add_client(c);
    let points = |s: &crate::Server| s.entity.clients[&id].aa.ranks.get(&10).map_or(0, |r| r.0);
    s.quest_mob_set_async(id, "IncrementAA", [100.0, 0.0, 0.0, 0.0])
        .await;
    assert_eq!(points(&s), 1);
    // any rank of the ability counts: the next point is the second rank
    s.quest_mob_set_async(id, "IncrementAA", [102.0, 0.0, 0.0, 0.0])
        .await;
    assert_eq!(points(&s), 2);
    assert_eq!({ s.entity.clients[&id].pp.aapoints }, 0, "free");
    s.quest_mob_set_async(id, "IncrementAA", [9999.0, 0.0, 0.0, 0.0])
        .await;
    assert_eq!(points(&s), 2);
}

/// The points are spent only when the bought rank is stored.
#[tokio::test]
async fn a_purchase_that_cannot_be_stored_keeps_the_points() {
    use mysql_async::prelude::Queryable;
    if crate::itest::db_pool().await.is_none() {
        return;
    }
    use crate::client::{ClientState, ConnState};
    use std::sync::Arc;
    crate::timer::set_for_test(0);
    let (mut s, _) = crate::itest::server(
        0,
        crate::itest::dead_db(),
        vec![crate::itest::test_zone_row()],
    );
    s.zone = Some(crate::zone::Zone::new(
        &s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0,
    ));
    s.zone.as_mut().unwrap().aa = Arc::new(AaData::from_rows(
        vec![AaAbility {
            id: 50,
            first_rank_id: 500,
            classes: 65535,
            ..Default::default()
        }],
        vec![rank(500, 1, 5, -1)],
        vec![AaRankEffects {
            rank_id: 500,
            slot: 1,
            effect_id: 372,
            base1: 1,
            base2: 0,
        }],
        vec![],
    ));
    let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
    c.class_ = 1;
    c.level = 20;
    c.pp.aapoints = 3;
    c.client_state = ClientState::Connected;
    c.conn_state = ConnState::ClientConnectFinished;
    let id = s.entity.add_client(c);
    crate::itest::with_scratch(
        &[("character_alternate_abilities", "FALSE")],
        |db| async move {
            let t = db.t("character_alternate_abilities");
            let mut conn = db.conn().await.unwrap();
            conn.query_drop(format!(
                "ALTER TABLE {t} ADD CONSTRAINT zz_aa CHECK (aa_id <> 500)"
            ))
            .await
            .unwrap();
            s.db = db.clone();
            s.writer = crate::writer::DbWriter::new(db.clone());
            s.purchase_aa_rank(id, 500).await;
            let c = &s.entity.clients[&id];
            assert_eq!({ c.pp.aapoints }, 3, "the points stay");
            assert!(!c.aa.ranks.contains_key(&50), "no rank");
            let told =
                |(op, _): &(eq_rof2::EmuOp, Vec<u8>)| *op == eq_rof2::ops::OP_FormattedMessage;
            assert!(!c.outbox.iter().any(told), "not told it was gained");
        },
    )
    .await;
}

/// `Mob::ApplyAABonuses` SpellEffect::ForageSkill (372), reached by `Client::CalcBonuses` at the end of
/// `Client::FinishAlternateAdvancementPurchase`: a client that buys a rank with the effect and has no Forage
/// skill gets 1 point of it (`SetSkill`: the profile skill, `OP_SkillUpdate`); a skill it already has stays.
/// Before, only the toggled purchase of a passive gave the point; a bought rank did not.
#[tokio::test]
async fn buying_a_forage_rank_gives_a_client_without_the_skill_one_point() {
    use crate::client::{ClientState, ConnState};
    use std::sync::Arc;
    crate::timer::set_for_test(0);
    const FORAGE: usize = 27;
    let (mut s, _) = crate::itest::server(
        0,
        crate::itest::dead_db(),
        vec![crate::itest::test_zone_row()],
    );
    s.zone = Some(crate::zone::Zone::new(
        &s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0,
    ));
    s.zone.as_mut().unwrap().aa = Arc::new(AaData::from_rows(
        vec![AaAbility {
            id: 50,
            first_rank_id: 500,
            classes: 65535,
            ..Default::default()
        }],
        vec![rank(500, 1, 5, -1)],
        vec![AaRankEffects {
            rank_id: 500,
            slot: 1,
            effect_id: 372,
            base1: 1,
            base2: 0,
        }],
        vec![],
    ));
    let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
    c.class_ = 1;
    c.level = 20;
    c.pp.aapoints = 3;
    c.client_state = ClientState::Connected;
    c.conn_state = ConnState::ClientConnectFinished;
    let id = s.entity.add_client(c);
    s.purchase_aa_rank(id, 500).await;
    let c = &s.entity.clients[&id];
    assert_eq!(c.aa.ranks.get(&50).map(|r| r.0), Some(1), "bought");
    assert_eq!({ c.pp.skills[FORAGE] }, 1);
    assert!(
        c.outbox
            .iter()
            .any(|(op, b)| *op == eq_rof2::ops::OP_SkillUpdate
                && b[..8] == [27, 0, 0, 0, 1, 0, 0, 0]),
        "the skill update"
    );
    // GrantAlternateAdvancementAbility ends in the same CalcBonuses (quest grantaa, #grantaa)
    let c = s.entity.clients.get_mut(&id).unwrap();
    c.pp.skills[FORAGE] = 0;
    c.aa.ranks.clear();
    assert!(s.grant_aa(id, 50, 1, true).await);
    assert_eq!({ s.entity.clients[&id].pp.skills[FORAGE] }, 1, "granted");
}

/// `Client::SendAlternateAdvancementRank` sends `ability->classes` as it is. The stock `ZoneHooks::class_mask` answer
/// (the character's own class bit) is kept as 0, so the rank packet only tells the client every class may use a rank
/// for a character whose mask holds other classes. Before, the stock mask counted as a multiclass one and every AA
/// rank packet carried classes 0xFFFFFFF.
#[test]
fn a_stock_class_mask_is_no_multiclass_mask() {
    assert_eq!(stored_class_mask(1 << 5, 5), 0);
    assert_eq!(stored_class_mask(0b110, 2), 0b110);
    assert_eq!(stored_class_mask(0, 5), 0);
    let d = data();
    for (mask, classes) in [(stored_class_mask(1 << 1, 1), 131_070), (0b110, 0xFFF_FFFF)] {
        let mut e = env(&d, 1, 20);
        e.who.class_mask = mask;
        let p = e.rank_packet(10, 1).unwrap();
        assert_eq!(i32::from_le_bytes(p[52..56].try_into().unwrap()), classes);
    }
}

/// eq.get_aa_name: the ability's name by any of its rank ids, "" for rank 0 or an unknown rank.
/// Before, the function did not exist.
#[tokio::test]
async fn get_aa_name_names_the_ability_of_a_rank() {
    use std::sync::Arc;
    let (mut s, _) = crate::itest::server(
        0,
        crate::itest::dead_db(),
        vec![crate::itest::test_zone_row()],
    );
    assert_eq!(
        s.quest_mob_get_str(0, "AAName", [100.0, 0.0]).as_deref(),
        Some("")
    );
    s.zone = Some(crate::zone::Zone::new(
        &s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0,
    ));
    let mut ab = AaAbility {
        id: 10,
        first_rank_id: 100,
        name: "Innate Strength".into(),
        ..Default::default()
    };
    ab.classes = 65535;
    s.zone.as_mut().unwrap().aa = Arc::new(AaData::from_rows(
        vec![ab],
        vec![rank(100, 1, 1, 101), rank(101, 1, 1, -1)],
        vec![],
        vec![],
    ));
    let name = |s: &crate::Server, r: f64| s.quest_mob_get_str(0, "AAName", [r, 0.0]).unwrap();
    assert_eq!(name(&s, 101.0), "Innate Strength");
    assert_eq!(name(&s, 100.0), "Innate Strength");
    assert_eq!(name(&s, 0.0), "");
    assert_eq!(name(&s, 999.0), "");
}

/// eq.safe_move / eq.track_npc: Client::GoToSafeCoords zones the client to this zone's safe point,
/// Client::SetTrackingID sets the tracking target. Before, neither existed.
#[tokio::test]
async fn safe_move_and_track_npc_set_the_client() {
    use crate::client::ZoneMode;
    let (mut s, _) = crate::itest::server(
        0,
        crate::itest::dead_db(),
        vec![crate::itest::test_zone_row()],
    );
    s.zone = Some(crate::zone::Zone::new(
        &s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0,
    ));
    let id = s
        .entity
        .add_client(Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules));
    s.quest_mob_set_async(id, "SetTrackingID", [77.0, 0.0, 0.0, 0.0])
        .await;
    assert_eq!(s.entity.clients[&id].tracking.id, 77);
    s.quest_mob_set_async(id, "GoToSafeCoords", [0.0; 4]).await;
    let c = &s.entity.clients[&id];
    assert_eq!(c.zone_mode, ZoneMode::ZoneToSafeCoords);
    // ZonePC: the request names the zone's safe point (y, x, z after the two u16), not the zeros the script passes
    let safe = s.zone.as_ref().unwrap().safe_points;
    let (_, req) = c
        .outbox
        .iter()
        .find(|(o, _)| *o == eq_rof2::ops::OP_RequestClientZoneChange)
        .unwrap();
    let f = |i: usize| f32::from_le_bytes(req[i..i + 4].try_into().unwrap());
    assert_eq!([f(4), f(8), f(12)], [safe[1], safe[0], safe[2]]);
    assert_ne!(safe, [0.0; 4]);
}

/// Lua `Mob:SetAA(rank_id, value, charges)`: a value up to the ability's max level is set (with its charges),
/// one above it or a rank of no ability answers false. Before, the call was nil.
#[tokio::test]
async fn a_script_sets_an_aa_rank_value() {
    use std::sync::Arc;
    let (mut s, _) = crate::itest::server(
        0,
        crate::itest::dead_db(),
        vec![crate::itest::test_zone_row()],
    );
    s.zone = Some(crate::zone::Zone::new(
        &s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0,
    ));
    s.zone.as_mut().unwrap().aa = Arc::new(data());
    let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
    c.class_ = 1;
    c.level = 20;
    let id = s.entity.add_client(c);
    let check = |s: &crate::Server, rank: f64, value: f64| {
        s.quest_mob_get(id, "SetAA:Check", [rank, value])
    };
    assert_eq!(check(&s, 101.0, 3.0), Some(1.0));
    assert_eq!(check(&s, 101.0, 4.0), Some(0.0));
    assert_eq!(check(&s, 9999.0, 1.0), Some(0.0));
    s.quest_mob_set_async(id, "SetAA", [101.0, 2.0, 5.0, 0.0])
        .await;
    assert_eq!(s.entity.clients[&id].aa.ranks.get(&10), Some(&(2, 5)));
}

/// `Mob::SetAA` on an NPC keeps the rank on the NPC (`Mob::aa_ranks`), which `GetAA` reads back and its
/// bonuses carry; before, an NPC's SetAA answered false and kept nothing.
#[tokio::test]
async fn a_script_sets_an_npcs_aa_rank() {
    use std::sync::Arc;
    let (mut s, _) = crate::itest::server(
        0,
        crate::itest::dead_db(),
        vec![crate::itest::test_zone_row()],
    );
    s.zone = Some(crate::zone::Zone::new(
        &s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0,
    ));
    s.zone.as_mut().unwrap().aa = Arc::new(data());
    let t = crate::npc_types::NpcType {
        class_: 1,
        level: 20,
        race: 1,
        ..Default::default()
    };
    let id = s.add_npc(crate::npc::Npc::new(Arc::new(t), 0, [0.0; 4], None));
    assert_eq!(s.quest_mob_get(id, "SetAA:Check", [101.0, 3.0]), Some(1.0));
    assert_eq!(s.quest_mob_get(id, "SetAA:Check", [101.0, 4.0]), Some(0.0));
    s.quest_mob_set_async(id, "SetAA", [101.0, 2.0, 5.0, 0.0])
        .await;
    assert_eq!(
        s.entity.npcs[&id].aa.as_ref().unwrap().ranks.get(&10),
        Some(&(2, 5))
    );
    assert_eq!(s.quest_mob_get(id, "GetAA", [101.0, 0.0]), Some(2.0));
    // rank 100 (AC 7) becomes the NPC's AA bonuses, which its combat stats carry (`CalcAABonuses`)
    s.quest_mob_set_async(id, "SetAA", [100.0, 1.0, 0.0, 0.0])
        .await;
    assert_eq!(s.entity.npcs[&id].aa.as_ref().unwrap().bonuses.ac, 7);
    let m = crate::combat::npc_mob(&s.entity.npcs[&id], &s.combat_data, &s.rules);
    assert_eq!(m.aabonuses.ac, 7);
}

/// `Client:ResetAlternateAdvancementRank(aa_id)`: the ability the character has is gone; another id
/// changes nothing. Before, the method was missing.
#[tokio::test]
async fn reset_aa_rank_removes_the_ability() {
    use crate::client::{ClientState, ConnState};
    use eq_quest_lua::{HostAction, MobOp};
    crate::timer::set_for_test(0);
    let (mut s, _) = crate::itest::server(
        0,
        crate::itest::dead_db(),
        vec![crate::itest::test_zone_row()],
    );
    s.zone = Some(crate::zone::Zone::new(
        &s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0,
    ));
    s.zone.as_mut().unwrap().aa = std::sync::Arc::new(data());
    let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
    c.client_state = ClientState::Connected;
    c.conn_state = ConnState::ClientConnectFinished;
    c.aa.ranks.insert(10, (2, 0));
    c.aa.ranks.insert(20, (1, 0));
    let id = s.entity.add_client(c);
    let reset = |aa| HostAction::MobOp {
        id: u32::from(id),
        op: MobOp::ResetAaRank(aa),
    };
    s.quest_do(reset(99)).await;
    s.quest_do(reset(10)).await;
    let ranks = &s.entity.clients[&id].aa.ranks;
    assert!(!ranks.contains_key(&10));
    assert!(ranks.contains_key(&20));
}

#[test]
fn a_fork_timer_slot_replaces_the_rank_spell_type_in_the_packet_and_the_lookup() {
    let (s, _) = crate::itest::server(0, crate::itest::dead_db(), vec![]);
    let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
    c.class_ = 1;
    c.level = 60;
    c.pp.race = 1;
    let d = data();
    let e = env(&d, 1, 60);
    // stock: no map, the rank's spell_type
    assert_eq!(c.aa_slot(Some(10), 5), 5);
    c.aa_timer_slots.insert(10, 77);
    assert_eq!(c.aa_slot(Some(10), 5), 77);
    assert_eq!(c.aa_slot(Some(20), 5), 5);
    assert_eq!(c.aa_slot(None, 5), 5);
    c.send_aa_table(&e);
    let p = &c
        .outbox
        .iter()
        .find(|(op, b)| *op == OP_SendAATable && b[28..32] == 10i32.to_le_bytes())
        .unwrap()
        .1;
    assert_eq!(&p[44..48], &77i32.to_le_bytes());
}

/// The fork timer slots (`Hooks::aa_timer_slots`) are asked for every ability the AA table lists to a multiclass
/// character (class mask) as usable by every class, not only the abilities of all classes: Rage of Rallos Zek
/// (warrior, `spell_type` 9) shared timer 9 with Divine Arbitration, Wake the Dead, Taste of Blood and the rest.
#[test]
fn timer_slots_are_asked_for_every_class_ability_a_multiclass_character_can_use() {
    let ab = |id: u32, first: i32, classes: i32, grant: i8| AaAbility {
        id,
        first_rank_id: first,
        classes,
        grant_only: grant,
        ..Default::default()
    };
    let rk = |id: u32, recast: i32| AaRanks {
        recast_time: recast,
        spell: 100,
        spell_type: 9,
        level_req: 1,
        ..rank(id, 1, 1, -1)
    };
    let d = AaData::from_rows(
        vec![
            ab(131, 8303, 1, 0), // warrior: Rage of Rallos Zek (the dump's class bits: warrior is bit 0)
            ab(507, 5070, 2, 0), // cleric: Divine Arbitration
            ab(188, 1880, 4, 0), // paladin
            ab(901, 9010, 2, 1), // grant only
            ab(902, 9020, 2, 0), // no recast
        ],
        vec![
            rk(8303, 1800),
            rk(5070, 600),
            rk(1880, 600),
            rk(9010, 60),
            rk(9020, 0),
        ],
        vec![],
        vec![],
    );
    let mut e = env(&d, 1, 60);
    // one class (no class mask): none, as the fork's `aai->classes == 0xFFFFFFF` is the multiclass value only
    assert!(e.timer_slot_abilities().is_empty());
    // warrior and cleric (`Hooks::class_mask` is the class bits shifted by one)
    e.who.class_mask = 0b110;
    assert_eq!(e.timer_slot_abilities(), vec![131, 507]);
}

/// `Spells:UseSpellImpliedTargeting` (`CastSpell` of an AA's spell): a beneficial AA aimed at an NPC that is fighting a player goes
/// to that player; with the rule off (stock) it stays at what the client sent.
#[tokio::test]
async fn an_aa_spell_follows_the_implied_targeting_rule() {
    use crate::Server;
    use crate::client::{ClientState, ConnState};
    use crate::npc::Npc;
    use crate::spell_data::SpellData;
    use eq_db_repos::tables::spells_new::SpellsNew;
    use std::sync::Arc;

    crate::timer::set_for_test(0);
    let (mut s, _) = crate::itest::server(
        0,
        crate::itest::dead_db(),
        vec![crate::itest::test_zone_row()],
    );
    s.zone = Some(crate::zone::Zone::new(
        &s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0,
    ));
    // a heal of 5 on a target (type 5), beneficial, a 3 s cast so the cast in progress names its target
    let mut sp = SpellData::from_row(SpellsNew::default(), 4100);
    sp.formula.effect_id = [254; 12];
    sp.formula.effect_id[0] = eq_formulas::spells::se::CURRENT_HP;
    sp.formula.formula[0] = 100;
    sp.formula.base_value[0] = 5;
    sp.formula.target_type = 5;
    sp.formula.cast_time = 3000;
    sp.range = 200.0;
    sp.formula.classes = [1; 16];
    sp.formula.resist_type = 0;
    sp.formula.detrimental = false;
    sp.formula.good_effect = 1;
    s.spells.insert_for_test(sp);
    s.zone.as_mut().unwrap().can_combat = true;
    s.zone.as_mut().unwrap().aa = Arc::new(AaData::from_rows(
        vec![AaAbility {
            id: 50,
            first_rank_id: 500,
            classes: 65535,
            ..Default::default()
        }],
        vec![AaRanks {
            spell: 4100,
            spell_type: 5,
            recast_time: 60,
            ..rank(500, 1, 1, -1)
        }],
        vec![],
        vec![],
    ));
    let client = |s: &mut Server| {
        let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
        c.class_ = 2;
        c.level = 10;
        c.client_state = ClientState::Connected;
        c.conn_state = ConnState::ClientConnectFinished;
        c.current_hp = 20;
        c.max_hp = 100;
        c.aa.ranks.insert(50, (1, 0));
        s.entity.add_client(c)
    };
    let target_of = |s: &Server, id: u16| {
        s.entity.clients[&id]
            .casting
            .active
            .as_ref()
            .and_then(|c| c.target)
    };
    let (me, friend) = (client(&mut s), client(&mut s));
    let npc = s.add_npc(Npc::new(
        Arc::new(crate::npc_types::NpcType {
            max_hp: 1000,
            current_hp: 1000,
            level: 30,
            ..Default::default()
        }),
        0,
        [1.0, 1.0, 0.0, 0.0],
        None,
    ));
    // the NPC is fighting `friend`
    s.entity.npcs.get_mut(&npc).unwrap().combat.target = Some(friend);

    s.activate_aa(me, 500, npc).await;
    assert_ne!(target_of(&s, me), Some(friend), "stock: not passed through");
    s.entity.clients.get_mut(&me).unwrap().casting = Default::default();
    s.entity.clients.get_mut(&me).unwrap().ptimers = Default::default();

    s.rules.set("Spells:UseSpellImpliedTargeting", "true");
    s.activate_aa(me, 500, npc).await;
    assert_eq!(
        target_of(&s, me),
        Some(friend),
        "the rule on: the NPC's target"
    );
}

/// `ActivateAlternateAdvancementAbility`: a rank above the one owned is not activated (upstream looks
/// only at the ability).
#[tokio::test(flavor = "current_thread")]
async fn a_rank_not_bought_is_not_activated() {
    use crate::client::{Client, ClientState, ConnState};
    use crate::spell_data::SpellData;
    use eq_db_repos::tables::spells_new::SpellsNew;
    use std::sync::Arc;
    let (mut s, _) = crate::itest::server(
        0,
        crate::itest::dead_db(),
        vec![crate::itest::test_zone_row()],
    );
    s.zone = Some(crate::zone::Zone::new(
        &s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0,
    ));
    for id in [4100u16, 4101] {
        let mut sp = SpellData::from_row(SpellsNew::default(), id);
        sp.formula.effect_id = [254; 12];
        sp.formula.target_type = 6;
        sp.formula.resist_type = 0;
        s.spells.insert_for_test(sp);
    }
    s.zone.as_mut().unwrap().can_combat = true;
    s.zone.as_mut().unwrap().aa = Arc::new(AaData::from_rows(
        vec![AaAbility {
            id: 50,
            first_rank_id: 500,
            classes: 65535,
            ..Default::default()
        }],
        vec![
            AaRanks {
                spell: 4100,
                recast_time: 60,
                ..rank(500, 1, 1, 501)
            },
            AaRanks {
                spell: 4101,
                recast_time: 60,
                ..rank(501, 1, 1, -1)
            },
        ],
        vec![],
        vec![],
    ));
    let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
    c.class_ = 1;
    c.level = 10;
    c.client_state = ClientState::Connected;
    c.conn_state = ConnState::ClientConnectFinished;
    c.aa.ranks.insert(50, (1, 0));
    let id = s.entity.add_client(c);
    let began = |s: &crate::Server| {
        s.entity.clients[&id]
            .outbox
            .iter()
            .any(|(op, _)| *op == eq_rof2::ops::OP_BeginCast)
    };
    s.activate_aa(id, 501, 0).await;
    assert!(!began(&s), "the rank that was not bought");
    s.activate_aa(id, 500, 0).await;
    assert!(began(&s), "the rank that was");
}

/// A level 20 warrior with 3 points and ability 50 (one rank, cost 1), on a server of `db`.
pub(crate) fn a_buyer(db: crate::db::Db) -> (crate::Server, u16) {
    use crate::client::{ClientState, ConnState};
    crate::timer::set_for_test(0);
    let (mut s, _) = crate::itest::server(
        0,
        crate::itest::dead_db(),
        vec![crate::itest::test_zone_row()],
    );
    s.writer = crate::writer::DbWriter::new(db.clone());
    s.db = db;
    s.zone = Some(crate::zone::Zone::new(
        &s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0,
    ));
    let ability = AaAbility {
        id: 50,
        first_rank_id: 500,
        classes: 65535,
        ..Default::default()
    };
    s.zone.as_mut().unwrap().aa = std::sync::Arc::new(AaData::from_rows(
        vec![ability],
        vec![rank(500, 1, 5, -1)],
        vec![],
        vec![],
    ));
    let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
    c.class_ = 1;
    c.level = 20;
    c.pp.aapoints = 3;
    // its eight bytes in a prepared statement are "AA" and six zeros: what a test loses the reply to
    c.character_id = 0x4141;
    c.client_state = ClientState::Connected;
    c.conn_state = ConnState::ClientConnectFinished;
    let id = s.entity.add_client(c);
    (s, id)
}

pub(crate) const BUYER_TABLES: &[(&str, &str)] = &[
    ("character_alternate_abilities", ""),
    ("aa_ability", ""),
    ("character_data", ""),
];

/// The replace of a bought rank is made and its reply lost: the points stay spent. Undone, the rank
/// would be there for free at the next login.
#[tokio::test]
async fn a_purchase_with_a_lost_reply_is_not_undone() {
    crate::itest::with_scratch(BUYER_TABLES, |db| async move {
        let (through, faults) = crate::itest::db_through_proxy(&db).await;
        let (mut s, id) = a_buyer(through);
        *faults.lose_reply_to.lock().unwrap() = Some("AA\0\0\0\0\0\0");
        s.purchase_aa_rank(id, 500).await;
        assert!(faults.lose_reply_to.lock().unwrap().is_none(), "lost");
        let c = &s.entity.clients[&id];
        assert_eq!({ c.pp.aapoints }, 2, "spent");
        assert!(c.aa.ranks.contains_key(&50), "bought");
        assert_eq!(crate::aa::load_aa_rows(&db, 0x4141).await.len(), 1);
    })
    .await;
}

/// The reset's COMMIT is made and its reply lost: the points come back in this session, and the ranks
/// do not stay in memory to be written again.
#[tokio::test]
async fn a_reset_with_a_lost_commit_reply_still_resets() {
    use std::sync::atomic::Ordering::SeqCst;
    crate::itest::with_scratch(BUYER_TABLES, |db| async move {
        let (through, faults) = crate::itest::db_through_proxy(&db).await;
        let (mut s, id) = a_buyer(through);
        s.purchase_aa_rank(id, 500).await;
        faults.lose_commit_reply.store(true, SeqCst);
        s.reset_aa(id).await;
        assert!(!faults.lose_commit_reply.load(SeqCst), "lost");
        let c = &s.entity.clients[&id];
        assert_eq!({ c.pp.aapoints }, 3, "back");
        assert!(!c.aa.ranks.contains_key(&50), "no rank");
    })
    .await;
}

/// A script's RefundAA gives the points back without the reset's message and cleared window.
#[tokio::test]
async fn a_script_refund_sends_no_clear_and_no_message() {
    crate::itest::with_scratch(BUYER_TABLES, |db| async move {
        let (mut s, id) = a_buyer(db.clone());
        s.zone.as_mut().unwrap().aa = std::sync::Arc::new(AaData::from_rows(
            vec![AaAbility {
                id: 50,
                first_rank_id: 500,
                classes: 65535,
                ..Default::default()
            }],
            vec![rank(500, 1, 5, 501), rank(501, 1, 5, -1)],
            vec![],
            vec![],
        ));
        s.purchase_aa_rank(id, 500).await;
        s.cl(id).unwrap().outbox.clear();
        // the load takes a row stored under any rank of the ability: it goes with the refund
        db.raw(&format!(
            "INSERT INTO {} (`id`, `aa_id`, `aa_value`, `charges`) VALUES ({}, 501, 1, 0)",
            db.t("character_alternate_abilities"),
            0x4141
        ))
        .await;
        // a stored rank the load left out (not usable now) is not refunded, so its row stays
        db.raw(&format!(
            "INSERT INTO {} (`id`, `aa_id`, `aa_value`, `charges`) VALUES ({}, 999, 1, 0)",
            db.t("character_alternate_abilities"),
            0x4141
        ))
        .await;
        s.quest_mob_set_async(id, "RefundAA", [0.0; 4]).await;
        let c = &s.entity.clients[&id];
        assert_eq!({ c.pp.aapoints }, 3, "back");
        let left = crate::aa::load_aa_rows(&db, 0x4141).await;
        assert_eq!(left.iter().map(|r| r.aa_id).collect::<Vec<_>>(), [999]);
        let sent = |op| c.outbox.iter().any(|(o, _)| *o == op);
        assert!(!sent(eq_rof2::ops::OP_ClearAA), "cleared");
        assert!(!sent(eq_rof2::ops::OP_SpecialMesg), "said");
    })
    .await;
}

/// A delete that is refused only after a long wait is not asked for again: the zone waits.
#[tokio::test]
async fn a_slow_refused_aa_delete_is_tried_once() {
    crate::itest::with_scratch(BUYER_TABLES, |db| async move {
        let t = db.t("character_alternate_abilities");
        let count = db.t("zz_aa_tries");
        // not transactional: the count survives the refused statement
        db.raw(&format!("CREATE TABLE {count} (n int) ENGINE=MyISAM"))
            .await;
        let (mut s, id) = a_buyer(db.clone());
        s.purchase_aa_rank(id, 500).await;
        db.raw(&format!(
            "CREATE TRIGGER zz_aa_slow BEFORE DELETE ON {t} FOR EACH ROW BEGIN INSERT INTO {count} VALUES (1); DO SLEEP(1.1); SIGNAL SQLSTATE '45000'; END"
        ))
        .await;
        let data = s.zone.as_ref().unwrap().aa.clone();
        s.reset_aa_rank(id, &data, 50).await;
        let tries = db.raw(&format!("SELECT COUNT(*) FROM {count}")).await;
        db.raw(&format!("DROP TABLE {count}")).await;
        assert_eq!(tries[0][0].as_deref(), Some(&b"1"[..]));
    })
    .await;
}
