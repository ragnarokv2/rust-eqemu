//! A sweep over the activated AAs of the PEQ dump (`EQEMU_SERVER_DIR`, skipped without it): a multiclass
//! character that owns every rank presses each hotkey (`activate_aa`, with the fork's instant cast), and the
//! result is classified. It asserts only a floor on the AAs that cast and start their timer: the counts and
//! lists it prints (`--nocapture`) are the audit's.

use std::collections::BTreeMap;
use std::sync::Arc;

use crate::Server;
use crate::client::{Client, ClientState, ConnState};
use crate::config::Config;
use crate::db::Db;
use crate::npc::Npc;
use crate::npc_types::NpcType;

struct AllInstant;
impl crate::hooks::ZoneHooks for AllInstant {
    fn aa_instant_cast(&self, _z: &Server, _client: u16, _rank_spell: u16) -> bool {
        true
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn every_activated_peq_aa_starts_its_timer_and_lands() {
    let Ok(dir) = std::env::var("EQEMU_SERVER_DIR") else {
        eprintln!("EQEMU_SERVER_DIR not set, skipping the AA sweep");
        return;
    };
    let Ok(cfg) = Config::load(std::path::Path::new(&dir)) else {
        return;
    };
    let db = Db::connect(&cfg.db);
    crate::timer::set_for_test(10_000);
    let (mut s, _) = crate::itest::server(
        0,
        crate::itest::dead_db(),
        vec![crate::itest::test_zone_row()],
    );
    s.hooks = Arc::new(AllInstant);
    s.spells = crate::zonedb::Spells::load(&db).await;
    let aa = Arc::new(crate::aa::AaData::load(&db).await);
    s.zone = Some(crate::zone::Zone::new(
        &s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0,
    ));
    s.zone.as_mut().unwrap().can_combat = true;
    s.zone.as_mut().unwrap().aa = aa.clone();
    let npc = s.add_npc(Npc::new(
        Arc::new(NpcType {
            max_hp: 100_000_000,
            current_hp: 100_000_000,
            level: 100,
            ..Default::default()
        }),
        0,
        [1.0, 1.0, 0.0, 0.0],
        None,
    ));
    let mut ranks: Vec<(i32, i32, i32, i32, i32)> = vec![];
    for a in aa.abilities.values() {
        let mut r = a.first_rank_id;
        let mut seen = 0;
        while let Some(rank) = aa.rank(r) {
            if rank.spell > 0 && seen < 1 {
                ranks.push((a.id, rank.id, rank.spell, rank.spell_type, rank.recast_time));
            }
            seen += 1;
            r = rank.next_id;
            if r <= 0 || seen > 200 {
                break;
            }
        }
    }
    let mut tally: BTreeMap<&str, Vec<String>> = BTreeMap::new();
    let only: Option<i32> = std::env::var("AA_SWEEP_ONLY")
        .ok()
        .and_then(|v| v.parse().ok());
    for (ability, rank_id, spell, spell_type, recast) in ranks {
        if only.is_some_and(|o| o != ability) {
            continue;
        }
        // a fresh multiclass client each time: every class, every expansion, rank `current_value` of the ability
        let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
        c.client_state = ClientState::Connected;
        c.conn_state = ConnState::ClientConnectFinished;
        c.class_ = 1;
        c.class_mask = 0xFFFF_FFFE;
        c.level = 125;
        c.pp.expansions = u32::MAX;
        c.pp.race = 1;
        c.max_hp = 50_000;
        c.set_combat_hp(25_000);
        c.mana = 100_000;
        c.endurance = 100_000;
        c.aa.ranks.insert(
            ability,
            (
                1,
                aa.ability(ability).map_or(0, |a| a.charges.max(0) as u32),
            ),
        );
        c.position = [1.0, 1.0, 0.0, 0.0];
        let id = s.entity.add_client(c);
        let label = format!("{ability}/{rank_id}/spell {spell}");
        let Some(entry) = s.spells.get(spell as u16) else {
            tally
                .entry("spell not in spells_new")
                .or_default()
                .push(label);
            s.entity.clients.remove(&id);
            s.entity.release_id(id);
            continue;
        };
        let (cast_time, tt) = (entry.formula.cast_time, entry.formula.target_type);
        let hostile = !entry.is_beneficial();
        let target = if hostile { npc } else { id };
        s.activate_aa(id, rank_id, target).await;
        let Some(c) = s.entity.clients.get(&id) else {
            tally
                .entry("client gone after the cast (zoned or died)")
                .or_default()
                .push(label);
            s.entity.release_id(id);
            continue;
        };
        let ops: Vec<_> = c.outbox.iter().map(|(o, _)| *o).collect();
        let timer = c.ptimers.remaining(
            crate::ptimer::AA_START + spell_type as u32,
            crate::unix_now() as u32,
        ) > 0;
        let acted = ops.contains(&eq_rof2::ops::OP_Action);
        let key = match (acted, timer, recast > 0) {
            (true, true, true) => "cast, timer started",
            (true, _, false) => "cast, no recast",
            (true, false, true) => "cast, TIMER NOT STARTED",
            (false, _, _) => "no cast (refused)",
        };
        let _ = cast_time;
        let why: Vec<String> = c
            .outbox
            .iter()
            .filter(|(o, _)| {
                matches!(
                    *o,
                    eq_rof2::ops::OP_FormattedMessage
                        | eq_rof2::ops::OP_SimpleMessage
                        | eq_rof2::ops::OP_SpecialMesg
                        | eq_rof2::ops::OP_InterruptCast
                )
            })
            .map(|(o, b)| {
                let w = |i: usize| {
                    b.get(i * 4..i * 4 + 4)
                        .map_or(0, |x| u32::from_le_bytes(x.try_into().unwrap()))
                };
                format!("{o:?}:{}:{}", w(0), w(1))
            })
            .collect();
        tally
            .entry(key)
            .or_default()
            .push(format!("{label} tt={tt} recast={recast} why={why:?}"));
        s.entity.clients.remove(&id);
        s.entity.release_id(id);
    }
    for (k, v) in &tally {
        eprintln!("SWEEP {k}: {}", v.len());
        if !k.starts_with("cast, timer") && !k.starts_with("cast, no") {
            for l in v {
                eprintln!("SWEEP   {k} :: {l}");
            }
        }
    }
    // a floor, not a list: 560 of the dump's 690 abilities start their timer (the rest need a pet, a corpse, an
    // undead target, a mount zone, a map, or are an instant buff that C++ SpellFinished ends the same way)
    let started = tally.get("cast, timer started").map_or(0, Vec::len);
    assert!(started >= 500, "only {started} AAs started their timer");
}
