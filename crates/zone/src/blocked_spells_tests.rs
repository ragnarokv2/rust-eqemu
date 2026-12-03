//! Blocked spells and the zone restrictions of a cast (blocked_spells.rs).
use crate::blocked_spells::*;
use crate::client::{Client, ClientState};
use crate::spell_data::SpellData;
use eq_db_repos::tables::spells_new::SpellsNew;

fn row(spellid: u32, kind: i8, loc: [f32; 3], diff: [f32; 3], msg: &str) -> BlockedSpell {
    BlockedSpell {
        spellid,
        kind,
        location: loc,
        difference: diff,
        message: msg.into(),
    }
}

#[test]
fn zone_wide_region_all_and_exception_rows() {
    let at = [10.0, 10.0, 10.0];
    let rows = vec![
        row(5, 1, [0.0; 3], [0.0; 3], "no gate"),
        row(6, 2, [100.0, 100.0, 0.0], [20.0, 20.0, 50.0], "not here"),
        row(7, 9, [0.0; 3], [0.0; 3], "unknown type"),
    ];
    assert!(is_spell_blocked(&rows, 5, at));
    assert_eq!(spell_blocked_message(&rows, 5, at), Some("no gate"));
    // a region only blocks inside its box (location -/+ difference)
    assert!(!is_spell_blocked(&rows, 6, at));
    assert!(is_spell_blocked(&rows, 6, [90.0, 119.0, 49.0]));
    assert!(!is_spell_blocked(&rows, 6, [90.0, 121.0, 49.0]));
    assert_eq!(
        spell_blocked_message(&rows, 6, [90.0, 119.0, 49.0]),
        Some("not here")
    );
    // another spell, and a row type that is neither: not blocked, no message
    assert!(!is_spell_blocked(&rows, 8, at));
    assert!(!is_spell_blocked(&rows, 7, at));
    assert_eq!(spell_blocked_message(&rows, 7, at), None);
    // spell 0 blocks everything, and a row naming a spell is its exception
    let mut all = rows.clone();
    all.push(row(0, 1, [0.0; 3], [0.0; 3], "nothing works"));
    assert!(is_spell_blocked(&all, 8, at));
    assert_eq!(spell_blocked_message(&all, 8, at), Some("nothing works"));
    assert!(!is_spell_blocked(&all, 5, at), "5 has a row: the exception");
    assert!(!is_spell_blocked(&[], 5, at));
}

fn setup(gm: bool) -> (crate::Server, u16) {
    crate::timer::set_for_test(0);
    let (mut s, _) = crate::itest::server(
        0,
        crate::itest::dead_db(),
        vec![crate::itest::test_zone_row()],
    );
    s.zone = Some(crate::zone::Zone::new(
        &s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0,
    ));
    let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
    c.client_state = ClientState::Connected;
    c.pp.gm = u8::from(gm);
    c.position = [10.0, 10.0, 10.0, 0.0];
    let id = s.entity.add_client(c);
    let z = s.zone.as_mut().unwrap();
    z.can_levitate = true;
    z.can_combat = true;
    z.can_castoutdoor = true;
    (s, id)
}

fn spell(id: u16) -> SpellData {
    let mut sp = SpellData::from_row(SpellsNew::default(), id);
    sp.formula.effect_id = [254; 12];
    sp.formula.detrimental = false;
    // beneficial, on self
    sp.formula.good_effect = 1;
    sp.formula.target_type = 6;
    sp
}

fn told(s: &mut crate::Server, id: u16) -> String {
    let c = s.entity.clients.get_mut(&id).unwrap();
    let t: Vec<String> = c
        .outbox
        .drain(..)
        .map(|(_, b)| String::from_utf8_lossy(&b).into_owned())
        .collect();
    t.join("|")
}

#[test]
fn a_client_is_stopped_by_a_blocked_spell_a_gm_is_told_and_goes_on() {
    let (mut s, id) = setup(false);
    s.zone.as_mut().unwrap().blocked_spells = vec![row(5, 1, [0.0; 3], [0.0; 3], "No gate here.")];
    let sp = spell(5);
    assert!(s.zone_restrictions_fail(id, &sp));
    assert!(told(&mut s, id).contains("No gate here."));
    assert!(!s.zone_restrictions_fail(id, &spell(6)));
    // a GM goes on, and is told what was bypassed
    s.entity.clients.get_mut(&id).unwrap().pp.gm = 1;
    assert!(!s.zone_restrictions_fail(id, &sp));
    assert!(told(&mut s, id).contains("bypass zone blocked spells and cast"));
}

#[test]
fn levitation_combat_and_outdoor_restrictions() {
    let (mut s, id) = setup(false);
    let z = s.zone.as_mut().unwrap();
    (z.can_levitate, z.can_combat, z.can_castoutdoor) = (false, false, false);
    let mut lev = spell(10);
    lev.formula.effect_id[0] = 57;
    assert!(s.zone_restrictions_fail(id, &lev));
    assert!(told(&mut s, id).contains("levitation effects do not function"));
    // a detrimental spell in a no combat zone
    let mut bad = spell(11);
    bad.formula.target_type = 5;
    bad.formula.good_effect = 0;
    bad.formula.detrimental = true;
    assert!(s.zone_restrictions_fail(id, &bad));
    // an outdoor only spell
    let mut out = spell(12);
    out.extra.ints.zone_type = 1;
    assert!(s.zone_restrictions_fail(id, &out));
    // a plain spell goes through, and all of them where the zone allows it
    let plain = spell(13);
    assert!(
        !s.zone_restrictions_fail(id, &plain),
        "{}",
        told(&mut s, id)
    );
    let z = s.zone.as_mut().unwrap();
    (z.can_levitate, z.can_combat, z.can_castoutdoor) = (true, true, true);
    assert!(!s.zone_restrictions_fail(id, &lev));
    assert!(!s.zone_restrictions_fail(id, &out));
}

#[test]
fn day_is_always_true_and_night_follows_the_hour() {
    // EQTime::IsDayTime is `hour >= 5 || hour < 19` (true at every hour): a day only spell is never
    // refused, a night only spell is refused unless it is 19:00 to 4:59
    let (mut s, id) = setup(false);
    let mut day = spell(20);
    day.extra.ints.time_of_day = 1;
    let mut night = spell(21);
    night.extra.ints.time_of_day = 2;
    let now = crate::unix_now();
    for hour in [1u8, 4, 5, 12, 18, 19, 23] {
        let z = s.zone.as_mut().unwrap();
        z.zone_time.set_current_eq_time_of_day(
            crate::structs::emu::TimeOfDay_Struct {
                hour,
                minute: 0,
                day: 1,
                month: 1,
                year: 3000,
            },
            now,
        );
        assert!(!s.zone_restrictions_fail(id, &day), "day only at {hour}");
        let z = s.zone.as_ref().unwrap();
        let hour = z.zone_time.get_current_eq_time_of_day(now).unwrap().hour;
        let dark = !(5..19).contains(&hour);
        assert_eq!(
            s.zone_restrictions_fail(id, &night),
            !dark,
            "night at {hour}"
        );
        told(&mut s, id);
    }
}

/// The rows of a zone are read at boot (`zoneid`, the content filter, `id` order).
#[tokio::test]
async fn a_zone_boots_with_its_blocked_spells() {
    use crate::itest::*;
    use mysql_async::prelude::Queryable;
    let mut tables = BOOT_TABLES.to_vec();
    tables.push(("blocked_spells", "id = 0"));
    with_scratch(&tables, |db| async move {
        let mut c = db.conn().await.unwrap();
        let (mut s0, _rx) = server(0, db.clone(), vec![]);
        assert!(s0.startup().await);
        let zid = s0.store.zone_id("qeynos2");
        for (id, spell, kind, zone, msg) in [
            (900_001, 0, 1, zid, "nothing here"),
            (900_002, 5, 2, zid, "region"),
            (900_003, 6, 1, zid + 1, "another zone"),
        ] {
            c.query_drop(format!(
                "INSERT INTO {PREFIX}blocked_spells (id, spellid, type, zoneid, x, y, z, x_diff, y_diff, z_diff, message, description) \
                 VALUES ({id}, {spell}, {kind}, {zone}, 1, 2, 3, 4, 5, 6, '{msg}', 'test')"
            ))
            .await
            .unwrap();
        }
        let (mut s, _rx) = server(0, db.clone(), vec![]);
        assert!(s.startup().await);
        assert!(s.zone_bootup(zid, 0, false).await);
        let z = s.zone.as_ref().unwrap();
        assert_eq!(z.blocked_spells.len(), 2);
        assert_eq!(z.blocked_spells[0].message, "nothing here");
        assert_eq!(z.blocked_spells[1].difference, [4.0, 5.0, 6.0]);
        // a reload of a zone that has rows keeps them (the C++ loads only while it has none)
        c.query_drop(format!(
            "DELETE FROM {PREFIX}blocked_spells WHERE id = 900001"
        ))
        .await
        .unwrap();
        s.load_zone_blocked_spells().await;
        assert_eq!(s.zone.as_ref().unwrap().blocked_spells.len(), 2);
    })
    .await;
}

/// An item click casts through the same checks: a blocked spell does not start, another one does.
#[tokio::test]
async fn an_item_click_in_a_blocked_zone_does_not_cast() {
    let (mut s, id) = setup(false);
    s.zone.as_mut().unwrap().blocked_spells = vec![row(5, 1, [0.0; 3], [0.0; 3], "No gate here.")];
    let (blocked, free) = (std::sync::Arc::new(spell(5)), std::sync::Arc::new(spell(6)));
    s.cast_spell_from_item_slot(id, id, &blocked, -1, 3000)
        .await;
    assert!(!s.entity.clients[&id].casting.is_casting());
    assert!(told(&mut s, id).contains("No gate here."));
    s.cast_spell_from_item_slot(id, id, &free, -1, 3000).await;
    assert!(s.entity.clients[&id].casting.is_casting());
}
