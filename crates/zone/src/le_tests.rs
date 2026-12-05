//! WP-LE: leftovers inside finished features (experience messages, the AA rate query, the
//! level experience table).
use crate::Server;
use crate::client::{Client, ClientState, ConnState};
use eq_rof2::ops::{OP_SimpleMessage, OP_SpecialMesg};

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

fn client(s: &mut Server) -> u16 {
    let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
    c.client_state = ClientState::Connected;
    c.conn_state = ConnState::ClientConnectFinished;
    c.level = 10;
    c.character_id = 77;
    s.entity.add_client(c)
}

fn plain(s: &Server, id: u16) -> Vec<String> {
    s.entity.clients[&id]
        .outbox
        .iter()
        .filter(|(o, _)| *o == OP_SpecialMesg)
        .map(|(_, b)| String::from_utf8_lossy(b).to_string())
        .collect()
}

/// `Client::SetEXP` with less experience than before: "You have lost experience." and the
/// `Character:ShowExpValues` forms.
#[test]
fn the_experience_loss_message_follows_show_exp_values() {
    let mut s = fixture();
    let id = client(&mut s);
    s.send_exp_lost_message(id, 500, 10_000);
    assert!(plain(&s, id)[0].contains("You have lost experience."));
    s.rules.set("Character:ShowExpValues", "1");
    s.send_exp_lost_message(id, 500, 10_000);
    assert!(plain(&s, id)[1].contains("You have lost 500 experience."));
    s.rules.set("Character:ShowExpValues", "2");
    s.send_exp_lost_message(id, 500, 10_000);
    assert!(plain(&s, id)[2].contains("You have lost 500 experience. (5.000%)"));
}

/// `Client::SetEXP(isrezzexp)`: REZ_REGAIN, or the amount with `Character:ShowExpValues`.
#[tokio::test]
async fn a_resurrection_regains_experience_with_its_own_message() {
    let mut s = fixture();
    let id = client(&mut s);
    s.add_resurrection_exp(id, 1_000).await;
    let out = &s.entity.clients[&id].outbox;
    assert_eq!(
        out.iter().filter(|(o, _)| *o == OP_SimpleMessage).count(),
        1
    );
    s.entity.clients.get_mut(&id).unwrap().outbox.clear();
    s.rules.set("Character:ShowExpValues", "1");
    s.add_resurrection_exp(id, 1_000).await;
    assert!(plain(&s, id)[0].contains("You regain (1000) experience from resurrection."));
}

/// `QueryServ:PlayerLogAARate`: a gained AA point sends the hourly upsert to world.
#[test]
fn an_aa_point_logs_the_hourly_rate_when_the_rule_is_on() {
    let mut s = fixture();
    let (link, mut rx) = crate::servertalk::test_link();
    s.world = link;
    let id = client(&mut s);
    s.entity
        .clients
        .get_mut(&id)
        .unwrap()
        .combat
        .aa_points_gained = 3;
    s.flush_client_events(id);
    assert!(rx.try_recv().is_err(), "rule off");
    s.rules.set("QueryServ:PlayerLogAARate", "true");
    s.entity
        .clients
        .get_mut(&id)
        .unwrap()
        .combat
        .aa_points_gained = 3;
    s.flush_client_events(id);
    let f = String::from_utf8_lossy(&rx.try_recv().unwrap()).to_string();
    assert!(f.contains("VALUES (77, 3, UNIX_TIMESTAMP()"), "{f}");
    assert!(f.contains("`aa_count` = `aa_count` + 3"), "{f}");
}

/// `zone->level_exp_mod[GetLevel()]`: an entry feeds the formulas, a level without one does not.
#[test]
fn the_level_exp_table_feeds_the_experience_zone() {
    let mut s = fixture();
    let z = s.zone.as_mut().unwrap();
    z.level_exp_mod.insert(10, (0.5, 2.0));
    let base = eq_formulas::exp::ExpZone::default();
    let at10 = z.exp_zone(&base, 10);
    assert!(at10.level_exp_mod);
    assert_eq!((at10.exp_mod, at10.aa_exp_mod), (0.5, 2.0));
    assert!(!z.exp_zone(&base, 11).level_exp_mod);
}

fn count(s: &Server, id: u16, op: eq_rof2::EmuOp) -> usize {
    s.entity.clients[&id]
        .outbox
        .iter()
        .filter(|(o, _)| *o == op)
        .count()
}

/// `Mob::TryCriticalHit`'s lines go to every client near the attacker, the melee crit filter
/// drops them; a finishing blow names only the attacker; strike through tells the attacker.
#[test]
fn melee_hit_lines_follow_the_melee_crit_and_strikethrough_filters() {
    use eq_formulas::combat::{CRIPPLING_STRIKE_MSG, DamageHitInfo, FINISHING_BLOW_MSG};
    use eq_rof2::ops::OP_FormattedMessage;
    let mut s = fixture();
    let (a, b) = (client(&mut s), client(&mut s));
    let crit = DamageHitInfo {
        damage_done: 120,
        critical_type: CRIPPLING_STRIKE_MSG,
        ..Default::default()
    };
    s.melee_hit_messages(a, b, &crit, false);
    assert_eq!(count(&s, a, OP_FormattedMessage), 1);
    assert_eq!(count(&s, b, OP_FormattedMessage), 1);
    // a hidden melee crit line is dropped for that client only
    s.entity.clients.get_mut(&b).unwrap().filters[12] = crate::live_opcodes::HIDE;
    s.melee_hit_messages(a, b, &crit, false);
    assert_eq!(count(&s, a, OP_FormattedMessage), 2);
    assert_eq!(count(&s, b, OP_FormattedMessage), 1);
    // the crippling blow's stagger line is seen by the others, not the defender
    s.melee_hit_messages(a, b, &crit, true);
    assert_eq!(count(&s, a, OP_FormattedMessage), 4);
    let fin = DamageHitInfo {
        damage_done: 50,
        critical_type: FINISHING_BLOW_MSG,
        ..Default::default()
    };
    s.melee_hit_messages(a, b, &fin, false);
    assert_eq!(count(&s, a, OP_FormattedMessage), 5);
    // no critical: nothing; strike through: one line for the attacker
    s.melee_hit_messages(a, b, &DamageHitInfo::default(), false);
    assert_eq!(count(&s, a, OP_FormattedMessage), 5);
    let st = DamageHitInfo {
        strike_through: true,
        ..Default::default()
    };
    s.melee_hit_messages(a, b, &st, false);
    assert_eq!(count(&s, a, OP_SimpleMessage), 1);
    assert_eq!(count(&s, b, OP_SimpleMessage), 0);
}

/// TryCriticalHit announces the damage before a client's heroic STR / DEX damage is added (CommonOutgoingHitSuccess
/// adds it after the critical).
#[test]
fn a_crit_line_leaves_out_the_heroic_damage() {
    use eq_formulas::combat::{CRIPPLING_STRIKE_MSG, DamageHitInfo};
    use eq_rof2::ops::OP_FormattedMessage;
    let mut s = fixture();
    let (a, b) = (client(&mut s), client(&mut s));
    let crit = DamageHitInfo {
        damage_done: 125,
        heroic_extra: 5,
        critical_type: CRIPPLING_STRIKE_MSG,
        ..Default::default()
    };
    s.melee_hit_messages(a, b, &crit, false);
    let line = s.entity.clients[&a]
        .outbox
        .iter()
        .find(|(o, _)| *o == OP_FormattedMessage)
        .map(|(_, p)| p.clone())
        .unwrap();
    assert!(line.windows(4).any(|w| w == b"120\0"), "{line:?}");
    assert!(!line.windows(3).any(|w| w == b"125"));
}
