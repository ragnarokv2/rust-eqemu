//! A fuzz of a fight in which everything can kill everything (test only): players flagged for PvP, NPCs with
//! a nuke list and attack and defensive procs, and caster pets swing and cast at each other through the
//! zone's own passes (the casts that end, the attack ticks, the NPC AI, the spell ticks, the corpses), and
//! die in the middle of them. A dead player leaves a corpse that takes its entity id (the player goes on
//! under a new one), a dead NPC is out of the list at once: a pass that still holds the id of either must
//! not stop the zone.
//!
//! Nothing may panic. `BATTLE_FUZZ_SEEDS` (default 6) and `BATTLE_FUZZ_TICKS` (default 300) size the run.

use std::sync::Arc;

use eq_db_repos::tables::spells_new::SpellsNew;

use crate::Server;
use crate::client::{Client, ClientState, ConnState};
use crate::npc::Npc;
use crate::npc_spells::{AiSpell, AiVars, NUKE, NpcAi};
use crate::npc_types::NpcType;
use crate::procs::InnateProcs;
use crate::spell_data::SpellData;
use crate::timer::Timer;

struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    fn below(&mut self, n: u64) -> u64 {
        self.next() % n.max(1)
    }
    fn one_in(&mut self, n: u64) -> bool {
        self.below(n) == 0
    }
}

/// direct damage, a damage over time, a point blank area nuke, and one damage spell for each further way of
/// finding targets: a bolt, an area at the target, a tap, an area tap, the hate list, a cone, a beam, the target's
/// target and the clients around
const NUKES: [u16; 13] = [
    900, 901, 902, 903, 904, 905, 906, 907, 908, 909, 910, 911, 912,
];

fn spells(s: &mut Server) {
    for (id, damage, target_type, duration, cast_time) in [
        (900u16, 40, 5, 0, 500),
        (901, 400, 5, 0, 0),
        (902, 30, 5, 5, 300),
        (903, 120, 4, 0, 200),
        (904, 90, 1, 0, 200),
        (905, 70, 8, 0, 300),
        (906, 80, 13, 0, 200),
        (907, 50, 20, 0, 300),
        (908, 60, 32, 0, 200),
        (909, 60, 42, 0, 200),
        (910, 60, 44, 0, 200),
        (911, 90, 46, 0, 200),
        (912, 50, 2, 0, 300),
    ] {
        let mut n = SpellData::from_row(SpellsNew::default(), id);
        n.formula.effect_id = [254; 12];
        // SE_CurrentHP
        n.formula.effect_id[0] = 0;
        n.formula.formula[0] = 100;
        n.formula.base_value[0] = -damage;
        n.formula.target_type = target_type;
        n.formula.detrimental = true;
        n.formula.classes = [1; 16];
        n.formula.buff_duration_formula = if duration > 0 { 3 } else { 0 };
        n.formula.buff_duration = duration;
        n.formula.cast_time = cast_time;
        n.formula.recast_time = 500;
        n.aoe_range = 60.0;
        // the cone of the directional spell
        (n.cone_start, n.cone_stop) = (0, 90);
        // (everybody is hit all the time: a cast that a hit could interrupt would never end)
        n.uninterruptible = true;
        n.range = 300.0;
        s.spells.insert_for_test(n);
    }
}

fn place(r: &mut Rng) -> [f32; 4] {
    [
        r.below(12) as f32 - 6.0,
        r.below(12) as f32 - 6.0,
        0.0,
        r.below(512) as f32,
    ]
}

fn add_player(s: &mut Server, r: &mut Rng, n: u32) -> u16 {
    let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
    c.client_state = ClientState::Connected;
    c.conn_state = ConnState::ClientConnectFinished;
    c.name = format!("Fighter{n}").into_bytes();
    c.character_id = 100 + n;
    c.account_id = 100 + n;
    c.items.loaded = true;
    c.class_ = [1u8, 3, 5, 8, 11][r.below(5) as usize];
    c.race = 1;
    c.level = 20 + r.below(30) as u8;
    c.max_hp = 40 + r.below(400) as i64;
    let hp = c.max_hp;
    c.set_combat_hp(hp);
    c.mana = 10_000;
    c.pp.pvp = 1;
    c.pp.binds[0].zone_id = 2;
    c.position = place(r);
    let mut gems = c.pp.mem_spells;
    for gem in gems.iter_mut().take(4) {
        *gem = u32::from(NUKES[r.below(NUKES.len() as u64) as usize]);
    }
    c.pp.mem_spells = gems;
    let id = s.entity.add_client(c);
    if let Some(c) = s.entity.clients.get_mut(&id) {
        c.combat.auto_attack = true;
    }
    s.refresh_client_attack_timers(id);
    id
}

fn add_npc(s: &mut Server, r: &mut Rng) -> u16 {
    let hp = 20 + r.below(500) as i64;
    let mut npc = Npc::new(
        Arc::new(NpcType {
            class_: [1u8, 12, 11, 2][r.below(4) as usize],
            level: 10 + r.below(40) as u8,
            max_hp: hp,
            current_hp: hp,
            ..Default::default()
        }),
        0,
        place(r),
        None,
    );
    if r.one_in(2) {
        npc.innate_procs = InnateProcs {
            melee: r
                .one_in(2)
                .then_some((NUKES[r.below(NUKES.len() as u64) as usize], 100)),
            ranged: None,
            defensive: r
                .one_in(2)
                .then_some((NUKES[r.below(NUKES.len() as u64) as usize], 200)),
        };
    }
    // one in three is the pet of a player that is there
    if r.one_in(3) {
        let owners: Vec<u16> = s.entity.clients.keys().copied().collect();
        if !owners.is_empty() {
            let owner = owners[r.below(owners.len() as u64) as usize];
            npc.pet = Some(crate::pets::PetState::new(owner, vec![], 0, 0, 0));
        }
    }
    let caster = r.one_in(2);
    let id = s.add_npc(npc);
    if caster {
        let mut autocast = Timer::new(100);
        autocast.trigger();
        let spells = (0..1 + r.below(3))
            .map(|_| AiSpell {
                spell_id: NUKES[r.below(NUKES.len() as u64) as usize],
                kind: NUKE,
                mana_cost: -2,
                recast_delay: 0,
                priority: 0,
                resist_adjust: 0,
                min_hp: 0,
                max_hp: 0,
                time_cancast: 0,
            })
            .collect();
        if let Some(n) = s.entity.npcs.get_mut(&id) {
            n.spell_ai = Some(Box::new(NpcAi {
                spells,
                vars: AiVars {
                    fail_recast: 300,
                    engaged_no_sp_recast_min: 100,
                    engaged_no_sp_recast_max: 300,
                    engaged_detrimental_chance: 100,
                    engaged_beneficial_self_chance: 0,
                    ..Default::default()
                },
                autocast,
                mana_tic: Timer::new(6000),
            }));
        }
    }
    id
}

/// anything that can be hit: a player or an NPC that is there now
fn anyone(s: &Server, r: &mut Rng, not: u16) -> Option<u16> {
    let all: Vec<u16> = s
        .entity
        .clients
        .keys()
        .chain(s.entity.npcs.keys())
        .copied()
        .filter(|&i| i != not)
        .collect();
    (!all.is_empty()).then(|| all[r.below(all.len() as u64) as usize])
}

/// (players that died, NPCs that died)
async fn one_seed(seed: u64, ticks: usize) -> (u32, u32) {
    let mut r = Rng(seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1);
    let mut now = 10_000u32;
    crate::timer::set_for_test(now);
    let (mut s, _) = crate::itest::server(
        0,
        crate::itest::dead_db(),
        vec![crate::itest::test_zone_row()],
    );
    let mut z = crate::zone::Zone::new(&s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0);
    z.can_combat = true;
    s.zone = Some(z);
    s.rules.set("Character:LeaveNakedCorpses", "true");
    s.rules.set("Combat:AvgProcsPerMinute", "1000000");
    s.rules.set("Combat:AvgDefProcsPerMinute", "1000000");
    spells(&mut s);
    let mut players = 0u32;
    let (mut player_deaths, mut npc_deaths) = (0u32, 0u32);
    for _ in 0..ticks {
        // the fight is kept going: players and NPCs come in as the others die
        while s.entity.clients.values().filter(|c| !c.combat.dead).count() < 4 {
            players += 1;
            add_player(&mut s, &mut r, players);
        }
        while s.entity.npcs.len() < 7 {
            add_npc(&mut s, &mut r);
        }
        let step = 50 + r.below(700) as u32;
        now += step;
        if let Some(z) = s.zone.as_mut() {
            z.spawns.frame_time = f64::from(step) / 1000.0;
        }
        crate::timer::set_for_test(now);
        // everybody picks a fight with somebody
        let clients: Vec<u16> = s.entity.clients.keys().copied().collect();
        for &id in &clients {
            if r.one_in(3)
                && let Some(t) = anyone(&s, &mut r, id)
                && let Some(at) = s.combat_body(t).map(|b| b.pos)
                && let Some(c) = s.entity.clients.get_mut(&id)
            {
                // it steps up to its target and faces it (a swing needs both)
                c.combat.target = Some(t);
                c.position = [at[0], at[1] + 3.0, at[2], 256.0];
            }
            // a cast from a spell gem at whoever is the target (or at anybody)
            if r.one_in(4) {
                let target = s
                    .entity
                    .clients
                    .get(&id)
                    .and_then(|c| c.combat.target)
                    .or_else(|| anyone(&s, &mut r, id))
                    .unwrap_or(id);
                let mut p: eq_rof2::structs::emu::CastSpell_Struct = eq_rof2::pod::zeroed();
                let gem = r.below(4) as u32;
                p.slot = gem;
                p.spell_id = s
                    .entity
                    .clients
                    .get(&id)
                    .map_or(0, |c| c.pp.mem_spells[gem as usize]);
                p.inventoryslot = 0xFFFF;
                p.target_id = u32::from(target);
                s.handle_cast_spell(id, &eq_rof2::pod::to_vec(&p)).await;
            }
        }
        let npcs: Vec<u16> = s.entity.npcs.keys().copied().collect();
        for &id in &npcs {
            if r.one_in(2)
                && let Some(t) = anyone(&s, &mut r, id)
                && let Some(n) = s.entity.npcs.get_mut(&id)
            {
                n.combat.hate.add(t, 100 + r.below(1000) as i64, 0);
                n.combat.target = Some(t);
            }
        }
        let alive_before: Vec<u16> = s
            .entity
            .clients
            .values()
            .filter(|c| !c.combat.dead)
            .map(|c| c.id)
            .collect();
        // the passes of `Server::process` that a fight goes through, in its order
        Box::pin(s.process_client_spells()).await;
        Box::pin(s.process_bard_songs()).await;
        s.process_xtargets();
        s.process_aggro_meters();
        Box::pin(s.process_npc_spells()).await;
        Box::pin(s.process_spell_projectiles()).await;
        // `process_clients` without its stream part (a client without a connection goes link dead there and
        // fights no more): the attack ticks, with its guard for a client that is gone or has a new id
        let ids: Vec<u16> = s.entity.clients.keys().copied().collect();
        for id in ids {
            if !s.entity.clients.contains_key(&id) {
                continue;
            }
            Box::pin(s.client_melee_tick(id)).await;
            Box::pin(s.auto_fire_tick(id)).await;
        }
        Box::pin(s.npc_process_all()).await;
        Box::pin(s.process_spell_ticks()).await;
        Box::pin(s.process_npc_tick_events()).await;
        Box::pin(s.process_corpses()).await;
        Box::pin(s.quest_process()).await;
        npc_deaths += npcs
            .iter()
            .filter(|i| !s.entity.npcs.contains_key(i))
            .count() as u32;
        player_deaths += alive_before
            .iter()
            .filter(|i| s.entity.clients.get(i).is_none_or(|c| c.combat.dead))
            .count() as u32;
        // the dead leave after a while, as when the death timer drops them
        let dead: Vec<u16> = s
            .entity
            .clients
            .values()
            .filter(|c| c.combat.dead)
            .map(|c| c.id)
            .collect();
        for id in dead {
            if r.one_in(4) {
                s.remove_entity(id, None);
            }
        }
        for c in s.entity.clients.values_mut() {
            c.outbox.clear();
        }
    }
    (player_deaths, npc_deaths)
}

#[test]
fn a_fight_where_everything_dies_does_not_stop_the_zone() {
    let env = |name: &str, default: u64| {
        std::env::var(name)
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(default)
    };
    let (seeds, ticks) = (
        env("BATTLE_FUZZ_SEEDS", 6),
        env("BATTLE_FUZZ_TICKS", 300) as usize,
    );
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let (mut players, mut npcs) = (0, 0);
    for seed in 1..=seeds {
        eprintln!("battle seed {seed}");
        let (p, n) = rt.block_on(one_seed(seed, ticks));
        players += p;
        npcs += n;
    }
    eprintln!("{seeds} seeds of {ticks} ticks: {players} player deaths, {npcs} NPC deaths");
    assert!(
        players > 0 && npcs > 0,
        "the fight killed nobody: {players} players, {npcs} NPCs"
    );
}
