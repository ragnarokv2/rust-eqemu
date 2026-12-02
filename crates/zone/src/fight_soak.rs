//! A fight to the death in an in-process zone (test only): clients, their pets and NPCs with nukes,
//! defensive procs and little health kill each other over many loop passes.
//!
//! A client that dies leaves its entity id to its corpse and goes on under a new one, and a dead
//! NPC is out of the entity list at once, in the middle of whatever pass or attack round killed it.
//! Code that goes on with the old id has to find nobody there; this run is for the places that do not
//! (two were found with it in mind: the attack tick after a defensive proc, the NPC spell pass after
//! a pet's nuke). Clients also charm NPCs, so charms break, run out and end with a death in the middle
//! of it all. Nothing may panic. `SOAK_TICKS` (default 1500) and `SOAK_SEEDS` (default 2) size it.

use std::sync::Arc;
use std::time::Instant;

use eq_db_repos::tables::spells_new::SpellsNew;

use crate::client::{Client, ClientState, ConnState};
use crate::npc::Npc;
use crate::npc_spells::{AiSpell, AiVars, NUKE, NpcAi};
use crate::npc_types::NpcType;
use crate::spell_data::SpellData;
use crate::timer::Timer;
use crate::{Server, itest};

const CLIENTS: usize = 12;
const NPCS: u16 = 200;
/// NPCs on each client at a time
const PER: usize = 4;
const NUKE_ID: u16 = 900;
const CHARM_ID: u16 = 901;

struct Rng(u64);
impl Rng {
    fn below(&mut self, n: u64) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0 % n.max(1)
    }
}

/// A detrimental single target spell that hits for 60.
fn nuke() -> SpellData {
    let mut n = SpellData::from_row(SpellsNew::default(), NUKE_ID);
    n.formula.effect_id = [254; 12];
    // SE_CurrentHPOnce: direct damage
    n.formula.effect_id[0] = 79;
    n.formula.formula[0] = 100;
    n.formula.base_value[0] = -60;
    n.formula.target_type = 5;
    n.formula.detrimental = true;
    n.formula.classes = [255; 16];
    n.formula.cast_time = 300;
    n.formula.recast_time = 1000;
    n.range = 300.0;
    n
}

/// A charm of three tics that the NPC may throw off at each of them.
fn charm() -> SpellData {
    let mut c = SpellData::from_row(SpellsNew::default(), CHARM_ID);
    c.formula.effect_id = [254; 12];
    c.formula.effect_id[0] = crate::charm::SE_CHARM;
    c.formula.formula[0] = 100;
    c.formula.base_value[0] = 1;
    c.formula.target_type = 5;
    c.formula.detrimental = true;
    c.formula.resist_type = 1;
    c.formula.buff_duration_formula = 3;
    c.formula.buff_duration = 3;
    c
}

fn spell_ai() -> Box<NpcAi> {
    let mut autocast = Timer::new(100);
    autocast.trigger();
    Box::new(NpcAi {
        spells: vec![AiSpell {
            spell_id: NUKE_ID,
            kind: NUKE,
            mana_cost: -2,
            recast_delay: -1,
            priority: 0,
            resist_adjust: 0,
            min_hp: 0,
            max_hp: 0,
            time_cancast: 0,
        }],
        vars: AiVars {
            fail_recast: 300,
            engaged_no_sp_recast_min: 200,
            engaged_no_sp_recast_max: 400,
            engaged_detrimental_chance: 100,
            engaged_beneficial_self_chance: 100,
            ..Default::default()
        },
        autocast,
        dont_buff_before: 0,
        dont_dot: vec![],
        dont_root: vec![],
        dont_snare: vec![],
        dont_heal: vec![],
    })
}

/// The living client of this name (its entity id changes when it dies).
fn client_id(s: &Server, name: &[u8]) -> Option<u16> {
    s.entity
        .clients
        .values()
        .find(|c| c.name == name)
        .map(|c| c.id)
}

async fn one_seed(seed: u64, ticks: u32) -> (u32, u32, u32) {
    let mut r = Rng(seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1);
    crate::timer::set_for_test(10_000);
    let (mut s, _) = itest::server(0, itest::dead_db(), vec![itest::test_zone_row()]);
    s.zone = Some(crate::zone::Zone::new(
        &s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0,
    ));
    s.zone.as_mut().unwrap().can_combat = true;
    s.zone.as_mut().unwrap().newzone_data.npc_aggro_max_dist = 600;
    // every hit tries its procs, and a corpse at any level (the fixture's clients have no experience)
    s.rules.set("Combat:AvgProcsPerMinute", "1000000");
    s.rules.set("Combat:AvgDefProcsPerMinute", "1000000");
    s.rules.set("Character:DeathItemLossLevel", "0");
    s.spells.insert_for_test(nuke());
    s.spells.insert_for_test(charm());
    s.rules.set("Spells:CharmBreakCheckChance", "60");
    for class in 1..=16u8 {
        for level in 1..=60u8 {
            for skill in 0..=eq_formulas::mob::HIGHEST_SKILL as u8 {
                s.combat_data
                    .caps
                    .insert((class, level, skill), u16::from(level) * 5);
            }
        }
    }
    let sock = tokio::net::UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let mut net = crate::net::Net::new(
        sock,
        eq_stream::Opts::default(),
        eq_rof2::OpcodeMap::parse(include_str!("../../eq-rof2/data/patch_RoF2.conf")),
    );
    let mut request = [0u8; 14];
    request[1] = eq_stream::OP_SESSION_REQUEST;
    request[10..14].copy_from_slice(&512u32.to_be_bytes());
    let names: Vec<Vec<u8>> = (0..CLIENTS)
        .map(|i| format!("Soak{i}").into_bytes())
        .collect();
    for (i, name) in names.iter().enumerate() {
        let mut c = Client::new(
            format!("127.0.0.1:{}", 21000 + i).parse().unwrap(),
            0,
            &s.rules,
        );
        c.client_state = ClientState::Connected;
        c.conn_state = ConnState::ClientConnectFinished;
        c.name = name.clone();
        c.character_id = 100 + i as u32;
        c.class_ = [1, 9, 7, 3][i % 4];
        c.level = 30;
        c.items.loaded = true;
        net.on_udp(c.addr, &request);
        net.peers.get_mut(&c.addr).unwrap().ident = crate::net::Ident::Identified;
        s.entity.add_client(c);
    }
    s.net = Some(net);
    s.numclients = CLIENTS as _;
    let plain = Arc::new(NpcType {
        npc_id: 101,
        name: "a_soak_rat".into(),
        max_hp: 120,
        current_hp: 120,
        level: 30,
        ..Default::default()
    });
    for i in 0..NPCS {
        let mut npc = Npc::new(
            plain.clone(),
            0,
            [5000.0 + f32::from(i) * 30.0, 5000.0, 0.0, 0.0],
            None,
        );
        npc.id = 2000 + i;
        npc.spawned = true;
        s.entity.npcs.insert(npc.id, npc);
    }
    let (mut client_deaths, mut npc_deaths, mut charms) = (0u32, 0u32, 0u32);
    let mut npcs_alive = s.entity.npcs.len();
    for tick in 0..ticks {
        if tick % 8 == 0 {
            // nobody acknowledges what is sent: fresh streams, and the dead do not pile up
            let net = s.net.as_mut().unwrap();
            let opts = net.opts;
            for p in net.peers.values_mut() {
                p.conn =
                    eq_stream::Connection::new_server(&request, 0, Instant::now(), opts).unwrap();
            }
            let corpses: Vec<u16> = s.entity.corpses.keys().copied().collect();
            for id in corpses {
                s.remove_entity(id, Some(1));
            }
            // new NPCs for the dead ones
            for id in 2000..2000 + NPCS {
                if s.entity.npcs.len() >= usize::from(NPCS) {
                    break;
                }
                if s.entity.npcs.contains_key(&id) || s.entity.clients.contains_key(&id) {
                    continue;
                }
                let mut npc = Npc::new(
                    plain.clone(),
                    0,
                    [5000.0 + f32::from(id) * 30.0, 5000.0, 0.0, 0.0],
                    None,
                );
                npc.id = id;
                npc.spawned = true;
                s.entity.npcs.insert(id, npc);
            }
        }
        // the dead stand up again where they fell, and everybody has enough NPCs on them
        for (i, name) in names.iter().enumerate() {
            let Some(id) = client_id(&s, name) else {
                continue;
            };
            let home = [i as f32 * 60.0, 6.0, 3.0, 256.0];
            let c = s.entity.clients.get_mut(&id).unwrap();
            if c.combat.dead || c.combat_hp() < 0 {
                client_deaths += 1;
                c.combat.dead = false;
                c.combat.death_timer = None;
                c.hover_timer = None;
                c.zone_mode = crate::client::ZoneMode::ZoneUnsolicited;
            }
            if c.combat_hp() <= 0 || tick == 0 {
                c.max_hp = 60 + r.below(200) as i64;
                let hp = c.max_hp;
                c.set_combat_hp(hp);
            }
            c.position = home;
            c.level = 30;
            c.combat.auto_attack = true;
            let on_me: Vec<u16> = s
                .entity
                .npcs
                .values()
                .filter(|n| n.current_hp > 0 && n.combat.hate.contains(id) && n.pet.is_none())
                .map(|n| n.id)
                .collect();
            let mut on_me_n = on_me.len();
            while on_me_n < PER {
                // an NPC with nothing to do (one whose client died forgot it) comes over
                let Some(nid) = s
                    .entity
                    .npcs
                    .values()
                    .find(|n| n.current_hp > 0 && n.pet.is_none() && !n.is_engaged())
                    .map(|n| n.id)
                else {
                    break;
                };
                let has_pet = s.pet_of(id).is_some();
                let kind = r.below(8);
                let n = s.entity.npcs.get_mut(&nid).unwrap();
                n.spell_ai = None;
                n.innate_procs = Default::default();
                n.position = [home[0], 2.0 + r.below(3) as f32, 3.0, 0.0];
                n.max_hp = 40 + r.below(160) as i64;
                n.current_hp = n.max_hp;
                // charmed by the client: its pet until the charm breaks, runs out, or one of them dies
                if kind >= 6 && !has_pet {
                    n.spell_ai = (kind == 7).then(spell_ai);
                    if let Some(mob) = s.spell_mob(id) {
                        s.land_spell(id, nid, &mob, &charm()).await;
                    }
                    if s.is_charmed(nid) {
                        charms += 1;
                        if let Some(&foe) = on_me.first() {
                            s.npc_add_to_hate_list(nid, foe, 1000, false);
                        }
                        continue;
                    }
                    s.npc_add_to_hate_list(nid, id, 1000, false);
                    on_me_n += 1;
                    continue;
                }
                let n = s.entity.npcs.get_mut(&nid).unwrap();
                match kind {
                    // the client's pet, a caster: it fights the others on its owner
                    0 if !has_pet => {
                        n.pet = Some(crate::pets::PetState::new(id, name.clone(), 0, 0, 0));
                        n.spell_ai = Some(spell_ai());
                        if let Some(&foe) = on_me.first() {
                            s.npc_add_to_hate_list(nid, foe, 1000, false);
                        }
                        continue;
                    }
                    1 | 2 => n.spell_ai = Some(spell_ai()),
                    3 | 4 => {
                        n.innate_procs = crate::procs::InnateProcs {
                            melee: Some((NUKE_ID, 100)),
                            ranged: None,
                            defensive: Some((NUKE_ID, 100)),
                        };
                    }
                    _ => {}
                }
                s.npc_add_to_hate_list(nid, id, 1000, false);
                on_me_n += 1;
            }
            // the client and its pet look at somebody who is on the client
            let foe = s
                .entity
                .npcs
                .values()
                .find(|n| n.current_hp > 0 && n.combat.hate.contains(id) && n.pet.is_none())
                .map(|n| n.id);
            if let Some(c) = s.entity.clients.get_mut(&id) {
                c.combat.target = foe;
            }
            s.refresh_client_attack_timers(id);
            let pets: Vec<u16> = s
                .entity
                .npcs
                .values()
                .filter(|n| n.pet.as_ref().is_some_and(|p| p.owner == id))
                .map(|n| n.id)
                .collect();
            for p in pets {
                if let Some(foe) = foe
                    && !s.entity.npcs[&p].is_engaged()
                {
                    s.npc_add_to_hate_list(p, foe, 1000, false);
                }
            }
        }
        crate::timer::set_for_test(crate::timer::current_time() + 33);
        s.process().await;
        let alive = s.entity.npcs.len();
        npc_deaths += npcs_alive.saturating_sub(alive) as u32;
        npcs_alive = alive;
        for c in s.entity.clients.values_mut() {
            c.outbox.clear();
        }
    }
    (client_deaths, npc_deaths, charms)
}

#[test]
fn a_fight_to_the_death() {
    let env = |k: &str, d: u64| {
        std::env::var(k)
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(d)
    };
    let (ticks, seeds) = (env("SOAK_TICKS", 1500) as u32, env("SOAK_SEEDS", 2));
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    for seed in 1..=seeds {
        let (clients, npcs, charms) = rt.block_on(one_seed(seed, ticks));
        eprintln!(
            "seed {seed}: {clients} client deaths, {npcs} NPC deaths, {charms} charms in {ticks} passes"
        );
        // the run is only worth something when both sides died in numbers
        if ticks >= 1500 {
            assert!(
                clients >= 100 && npcs >= 100 && charms >= 20,
                "{clients} / {npcs} / {charms}"
            );
        }
    }
}
