//! Several `ZoneHooks` as one. The rule of each hook is in its method's doc line:
//! notify (all, in order), chain (each sees the previous result), handled (the first `true` stops),
//! first (the first answer that differs from the vanilla one), combine (sum, max, union ...).

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use eq_rof2::EmuOp;
use eq_rof2::structs::emu::AA_Array;
use rust_zone::Server;
use rust_zone::hooks::{Fut, KillExpMods, Vanilla, ZoneHooks};
use rust_zone::rules::Rules;
use rust_zone::structs::emu::PlayerProfile_Struct;
use rust_zone::trade_pc::PlayerTradeLog;
use rust_zone::transfer_check::Transfer;

use crate::Error;

pub(crate) fn build(mut p: Vec<Arc<dyn ZoneHooks>>) -> Result<Arc<dyn ZoneHooks>, Error> {
    match p.len() {
        0 => Ok(Arc::new(Vanilla)),
        1 => Ok(p.remove(0)),
        _ => {
            let mut skills: Vec<(u8, &'static str)> = vec![];
            for s in p.iter().flat_map(|h| h.extra_skills()) {
                if skills.iter().any(|o| o.0 == s.0) {
                    return Err(Error::SkillTwice(s.0));
                }
                skills.push(*s);
            }
            Ok(Arc::new(Chain {
                p,
                skills: Box::leak(skills.into_boxed_slice()), // once, at startup
                supply: Mutex::default(),
            }))
        }
    }
}

struct Chain {
    p: Vec<Arc<dyn ZoneHooks>>,
    skills: &'static [(u8, &'static str)],
    /// client -> the plugin that promised supplies for its combine (tradeskill_supply -> take_supply)
    supply: Mutex<HashMap<u16, usize>>,
}

impl ZoneHooks for Chain {
    /// notify
    fn player_trade(&self, z: &Server, trade: &PlayerTradeLog) {
        for h in &self.p {
            h.player_trade(z, trade);
        }
    }

    /// handled
    fn client_packet<'a>(
        &'a self,
        z: &'a mut Server,
        client: u16,
        op: EmuOp,
        d: &'a [u8],
    ) -> Fut<'a, bool> {
        Box::pin(async move {
            for h in &self.p {
                if h.client_packet(z, client, op, d).await {
                    return true;
                }
            }
            false
        })
    }

    /// chain
    fn character_loaded<'a>(
        &'a self,
        z: &'a Server,
        client: u16,
        char_id: u32,
        pp: &'a mut PlayerProfile_Struct,
    ) -> Fut<'a, ()> {
        Box::pin(async move {
            for h in &self.p {
                h.character_loaded(z, client, char_id, pp).await;
            }
        })
    }

    /// combine: the union of the classes
    fn class_mask(&self, client: u16, class: u8) -> u32 {
        self.p
            .iter()
            .fold(0, |m, h| m | h.class_mask(client, class))
    }

    /// combine: every plugin's skills (an id given twice fails the build)
    fn extra_skills(&self) -> &'static [(u8, &'static str)] {
        self.skills
    }

    /// first
    fn ranged_skill(&self, z: &Server, client: u16, range_item: u32) -> Option<usize> {
        self.p
            .iter()
            .find_map(|h| h.ranged_skill(z, client, range_item))
    }

    /// first (true wins)
    fn send_extra_aa(&self) -> bool {
        self.p.iter().any(|h| h.send_extra_aa())
    }

    /// first (`true` wins)
    fn lua_own_event_names(&self) -> bool {
        self.p.iter().any(|h| h.lua_own_event_names())
    }

    /// chain
    fn before_profile_send<'a>(
        &'a self,
        z: &'a Server,
        client: u16,
        pp: &'a mut PlayerProfile_Struct,
        extra_aa: &'a mut Vec<AA_Array>,
    ) -> Fut<'a, ()> {
        Box::pin(async move {
            for h in &self.p {
                h.before_profile_send(z, client, pp, extra_aa).await;
            }
        })
    }

    /// notify
    fn complete_connect<'a>(&'a self, z: &'a mut Server, client: u16) -> Fut<'a, ()> {
        Box::pin(async move {
            for h in &self.p {
                h.complete_connect(z, client).await;
            }
        })
    }

    /// notify
    fn client_tick<'a>(&'a self, z: &'a mut Server, client: u16) -> Fut<'a, ()> {
        Box::pin(async move {
            for h in &self.p {
                h.client_tick(z, client).await;
            }
        })
    }

    /// notify
    fn self_stats_sent(&self, z: &mut Server, client: u16, mask: u8) {
        for h in &self.p {
            h.self_stats_sent(z, client, mask);
        }
    }

    /// notify
    fn kill_exp<'a>(
        &'a self,
        z: &'a mut Server,
        client: u16,
        consider: u8,
        xp_rate: i32,
    ) -> Fut<'a, ()> {
        Box::pin(async move {
            for h in &self.p {
                h.kill_exp(z, client, consider, xp_rate).await;
            }
        })
    }

    /// combine: the multipliers multiply, the first cap wins
    fn kill_exp_mods(&self, z: &Server, client: u16, consider: u8) -> KillExpMods {
        let mut m = KillExpMods::default();
        for h in &self.p {
            let o = h.kill_exp_mods(z, client, consider);
            m.multiplier *= o.multiplier;
            m.aa_cap = m.aa_cap.or(o.aa_cap);
        }
        m
    }

    /// notify
    fn client_dropped<'a>(&'a self, z: &'a mut Server, client: u16) -> Fut<'a, ()> {
        Box::pin(async move {
            for h in &self.p {
                h.client_dropped(z, client).await;
            }
        })
    }

    /// combine: the highest
    fn tracking_base_skill(&self, z: &Server, client: u16) -> i32 {
        self.p
            .iter()
            .map(|h| h.tracking_base_skill(z, client))
            .max()
            .unwrap_or(0)
    }

    /// first
    fn camp_delay_ms(&self, z: &Server, client: u16) -> Option<u32> {
        self.p.iter().find_map(|h| h.camp_delay_ms(z, client))
    }

    /// chain
    fn zone_version(&self, rules: &Rules, zone_id: u32, version: i32) -> i32 {
        self.p
            .iter()
            .fold(version, |v, h| h.zone_version(rules, zone_id, v))
    }

    /// first (false wins)
    fn load_ground_spawn(&self, instance_id: u32, row_id: u32) -> bool {
        self.p
            .iter()
            .all(|h| h.load_ground_spawn(instance_id, row_id))
    }

    /// first (false wins)
    fn leave_group_on_disconnect(&self) -> bool {
        self.p.iter().all(|h| h.leave_group_on_disconnect())
    }

    /// notify
    fn shutdown<'a>(&'a self, z: &'a mut Server) -> Fut<'a, ()> {
        Box::pin(async move {
            for h in &self.p {
                h.shutdown(z).await;
            }
        })
    }

    /// first (true wins)
    fn aa_instant_cast(&self, z: &Server, client: u16, rank_spell: u16) -> bool {
        self.p
            .iter()
            .any(|h| h.aa_instant_cast(z, client, rank_spell))
    }

    /// combine: the longest
    fn summon_immunity_seconds(&self, z: &Server) -> u32 {
        self.p
            .iter()
            .map(|h| h.summon_immunity_seconds(z))
            .max()
            .unwrap_or(0)
    }

    /// combine: the sum
    fn exp_bonus_percent(&self, z: &Server, client: u16) -> u32 {
        self.p.iter().fold(0u32, |s, h| {
            s.saturating_add(h.exp_bonus_percent(z, client))
        })
    }

    /// combine: every plugin's slots, the first plugin's slot for an ability wins
    fn aa_timer_slots(&self, z: &Server, client: u16, abilities: &[i32]) -> HashMap<i32, i32> {
        let mut out = HashMap::new();
        for h in &self.p {
            for (k, v) in h.aa_timer_slots(z, client, abilities) {
                out.entry(k).or_insert(v);
            }
        }
        out
    }

    /// handled
    fn aa_activate<'a>(
        &'a self,
        z: &'a mut Server,
        client: u16,
        ability_id: u32,
        timer_type: u32,
        recast: i32,
    ) -> Fut<'a, bool> {
        Box::pin(async move {
            for h in &self.p {
                if h.aa_activate(z, client, ability_id, timer_type, recast)
                    .await
                {
                    return true;
                }
            }
            false
        })
    }

    /// notify
    fn weapon_proc<'a>(
        &'a self,
        z: &'a mut Server,
        client: u16,
        target: u16,
        hand: u16,
        proc_chance: f32,
        level: i32,
    ) -> Fut<'a, ()> {
        Box::pin(async move {
            for h in &self.p {
                h.weapon_proc(z, client, target, hand, proc_chance, level)
                    .await;
            }
        })
    }

    /// first (the first refusal)
    fn can_group_with(&self, z: &Server, client: u16, other: u16) -> Option<&'static str> {
        self.p
            .iter()
            .find_map(|h| h.can_group_with(z, client, other))
    }

    /// first (the first refusal)
    fn can_loot_corpse(&self, z: &Server, client: u16, corpse: u16) -> Option<&'static str> {
        self.p
            .iter()
            .find_map(|h| h.can_loot_corpse(z, client, corpse))
    }

    /// first (the first refusal)
    fn corpse_loot_check<'a>(
        &'a self,
        z: &'a Server,
        client: u16,
        corpse: u16,
    ) -> Fut<'a, Option<String>> {
        Box::pin(async move {
            for h in &self.p {
                if let Some(m) = h.corpse_loot_check(z, client, corpse).await {
                    return Some(m);
                }
            }
            None
        })
    }

    /// notify
    fn npc_corpse_created<'a>(
        &'a self,
        z: &'a mut Server,
        corpse: u16,
        killer: Option<u16>,
    ) -> Fut<'a, ()> {
        Box::pin(async move {
            for h in &self.p {
                h.npc_corpse_created(z, corpse, killer).await;
            }
        })
    }

    /// combine: every extension runs, in order
    fn lua_extension(&self) -> Option<eq_quest_lua::LuaExtension> {
        let mut all: Vec<_> = self.p.iter().filter_map(|h| h.lua_extension()).collect();
        match all.len() {
            0 => None,
            1 => all.pop(),
            _ => {
                let f: eq_quest_lua::LuaExtension = Arc::new(move |lua, host| {
                    for e in &all {
                        e(lua, host);
                    }
                });
                Some(f)
            }
        }
    }

    /// notify: every plugin sees every name and ignores the ones it does not own
    fn quest_custom_action<'a>(
        &'a self,
        z: &'a mut Server,
        name: &'a str,
        id: u32,
        args: &'a [String],
    ) -> Fut<'a, ()> {
        Box::pin(async move {
            for h in &self.p {
                h.quest_custom_action(z, name, id, args).await;
            }
        })
    }

    /// handled
    fn client_died<'a>(
        &'a self,
        z: &'a mut Server,
        client: u16,
        killer: Option<u16>,
    ) -> Fut<'a, bool> {
        Box::pin(async move {
            for h in &self.p {
                if h.client_died(z, client, killer).await {
                    return true;
                }
            }
            false
        })
    }

    /// first (the first refusal)
    fn transfer_check<'a>(
        &'a self,
        z: &'a Server,
        client: u16,
        what: Transfer,
        other: Option<u32>,
    ) -> Fut<'a, Option<String>> {
        Box::pin(async move {
            for h in &self.p {
                if let Some(m) = h.transfer_check(z, client, what, other).await {
                    return Some(m);
                }
            }
            None
        })
    }

    /// the first plugin that supplies anything owns this combine
    fn tradeskill_supply<'a>(
        &'a self,
        z: &'a Server,
        client: u16,
        short: &'a [(u32, u32)],
    ) -> Fut<'a, Vec<u32>> {
        Box::pin(async move {
            for (i, h) in self.p.iter().enumerate() {
                let got = h.tradeskill_supply(z, client, short).await;
                if got.iter().any(|&n| n > 0) {
                    self.supply.lock().unwrap().insert(client, i);
                    return got;
                }
            }
            self.supply.lock().unwrap().remove(&client);
            vec![]
        })
    }

    /// goes to the plugin that supplied; true when none did
    fn tradeskill_take_supply<'a>(
        &'a self,
        z: &'a mut Server,
        client: u16,
        taken: &'a [(u32, u32)],
    ) -> Fut<'a, bool> {
        Box::pin(async move {
            let owner = self.supply.lock().unwrap().remove(&client);
            match owner {
                Some(i) => self.p[i].tradeskill_take_supply(z, client, taken).await,
                None => true,
            }
        })
    }

    /// handled
    fn world_message(&self, z: &mut Server, op: u16, d: &[u8]) -> bool {
        self.p.iter().any(|h| h.world_message(z, op, d))
    }

    /// combine: the pets of all plugins, each once
    fn pets_moved_with(&self, z: &Server, owner: u16) -> Vec<u16> {
        let mut pets: Vec<u16> = self
            .p
            .iter()
            .flat_map(|h| h.pets_moved_with(z, owner))
            .collect();
        pets.sort_unstable();
        pets.dedup();
        pets
    }
}
