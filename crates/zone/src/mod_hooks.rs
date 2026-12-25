//! Helpers of the hooks of ADR 0006 (docs/modding.md has their fields). eq-quest-lua checks what a mod returns:
//! a value out of range never gets here.

use eq_quest_lua::ModVal;

use crate::Server;
use crate::client::Client;
use crate::combat::client_mob;
use crate::combat_data::CombatData;
use crate::npc::Npc;
use crate::rules::Rules;

impl Server {
    /// The number a mod gives in place of the stock one: None when no mod defines `hook` or none sets
    /// `ignore_default`.
    pub(crate) fn mod_value(
        &mut self,
        hook: &'static str,
        mobs: &[u16],
        e: impl FnOnce(&Server) -> Vec<(&'static str, ModVal)>,
    ) -> Option<f64> {
        self.mod_hook(hook, mobs, e)
            .filter(|o| o.ignore_default)?
            .num()
    }

    /// GetRespawnTime for the spawn point of the dead `n`, `stock` seconds: a mod's time restarts the point's
    /// timer.
    pub(crate) fn mod_respawn_time(&mut self, n: &Npc, stock: u32) -> u32 {
        let Some(v) = self.mod_value("GetRespawnTime", &[], |_| {
            use ModVal::Num;
            vec![
                ("time", Num(stock.into())),
                ("npc_type_id", Num(n.npc_type.npc_id.into())),
                ("level", Num(n.level.into())),
                ("spawn_point_id", Num(n.spawn2_id.into())),
            ]
        }) else {
            return stock;
        };
        let seconds = v as u32;
        let points = self.zone.as_mut().map(|z| &mut z.spawns.spawn2_list);
        if let Some(point) = points.and_then(|p| p.iter_mut().find(|p| p.spawn2_id == n.spawn2_id))
        {
            // checked to be at most 4,000,000 seconds
            point.timer.start(seconds * 1000);
        }
        seconds
    }

    /// `Client::CalcPriceMod` with the hook GetMerchantPriceMod over it. With the hook, both factors are asked
    /// once when the shop window opens and kept for that merchant (so the price shown is the price charged), and
    /// selling never gets a better price than buying.
    pub(crate) fn client_price_mod(&mut self, id: u16, npc: u16, reverse: bool) -> f32 {
        if !self.mods_price() {
            return self.get_client_price_mod(id, npc, reverse);
        }
        let merchant = self.entity.npcs.get(&npc).map_or(0, |n| n.npc_type.npc_id);
        let kept = self.entity.clients.get(&id).and_then(|c| c.merchant_mods);
        let (buy, sell) = match kept {
            Some((of, buy, sell)) if of == merchant => (buy, sell),
            _ => {
                let buy = self.hooked_price_mod(id, npc, false);
                // buying is price * SellCostMod * buy, selling price * BuyCostMod * sell
                let cost = |rule| match self.rules.b("Merchant:UseClassicPriceMod") {
                    true => 1.0,
                    false => self.rules.r(rule),
                };
                let cap = buy * cost("Merchant:SellCostMod") / cost("Merchant:BuyCostMod");
                let sell = self.hooked_price_mod(id, npc, true).min(cap);
                if let Some(c) = self.entity.clients.get_mut(&id) {
                    c.merchant_mods = Some((merchant, buy, sell));
                }
                (buy, sell)
            }
        };
        if reverse { sell } else { buy }
    }

    /// Whether a mod defines GetMerchantPriceMod.
    pub(crate) fn mods_price(&self) -> bool {
        self.quests
            .as_ref()
            .is_some_and(|q| q.has_mod_hook("GetMerchantPriceMod"))
    }

    fn hooked_price_mod(&mut self, id: u16, npc: u16, reverse: bool) -> f32 {
        let stock = self.get_client_price_mod(id, npc, reverse);
        self.mod_value("GetMerchantPriceMod", &[id, npc], |s| {
            vec![
                ("self", s.mod_mob(id)),
                ("other", s.mod_mob(npc)),
                ("price_mod", ModVal::Num(stock.into())),
                ("reverse", ModVal::Bool(reverse)),
            ]
        })
        .map_or(stock, |v| v as f32)
    }
}

impl Client {
    /// GetHPRegen / GetManaRegen over the tic's `stock`. A negative one is a drain: it stays the server's.
    pub(crate) fn mod_regen(
        &self,
        hook: &'static str,
        field: &'static str,
        stock: i64,
        data: &CombatData,
        rules: &Rules,
    ) -> i64 {
        let mods = &rules.formula.mods;
        if stock < 0 || !mods.has(hook) {
            return stock;
        }
        mods.number(hook, &client_mob(self, data, rules), field, stock)
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;
    use std::sync::Arc;

    use super::*;
    use crate::npc_types::NpcType;
    use crate::quest::tests::{mods_dir, start_with_mods};
    use crate::spell_effects::tests::zone_fixture;

    struct Dir(PathBuf);
    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn load(s: &mut Server, name: &str, lua: &str) -> Dir {
        let dir = mods_dir(name, lua);
        start_with_mods(s, &dir);
        Dir(dir)
    }

    /// A mod of one hook that always gives `value`.
    fn always(hook: &str, value: &str) -> String {
        format!(
            "function {hook}(e) return {{ ignore_default = true, return_value = {value} }} end\n"
        )
    }

    /// What docs/modding.md says a hook costs: `cargo test --release -p rust-zone --lib -- --ignored
    /// --nocapture perf_bench_one_mod_hook`.
    #[test]
    #[ignore = "timing"]
    fn perf_bench_one_mod_hook_call() {
        const N: u32 = 100_000;
        fn time(what: &str, mut call: impl FnMut()) {
            let t = std::time::Instant::now();
            (0..N).for_each(|_| call());
            println!("{what}: {} ns a call", (t.elapsed() / N).as_nanos());
        }
        let (mut s, id, _npc) = zone_fixture();
        let lua = "function GetHPRegen(e) end\nfunction GetDeathExpLoss(e) end\n";
        let _dir = load(&mut s, "bench", lua);
        let rules = s.rules.clone();
        let mob = client_mob(&s.entity.clients[&id], &s.combat_data, &rules);
        let formula = |hook| {
            std::hint::black_box(rules.formula.mods.number(hook, &mob, "n", 1));
        };
        time("formula hook, not defined", || formula("GetManaRegen"));
        time("formula hook, empty", || formula("GetHPRegen"));
        let mut zone = |what, hook| {
            time(what, || {
                std::hint::black_box(s.mod_value(hook, &[id], |s| vec![("self", s.mod_mob(id))]));
            });
        };
        zone("zone hook, not defined", "GetSkillUpChance");
        zone("zone hook, empty", "GetDeathExpLoss");
    }

    #[test]
    fn a_mod_sets_the_merchant_price_and_the_tics_regeneration() {
        let (mut s, id, npc) = zone_fixture();
        let stock = s.get_client_price_mod(id, npc, false);
        assert_eq!(s.client_price_mod(id, npc, false), stock);
        let tic = |s: &mut Server| {
            let (data, rules) = (s.combat_data.clone(), s.rules.clone());
            let c = s.entity.clients.get_mut(&id).unwrap();
            c.set_combat_hp(1);
            c.mana = 0;
            c.vitals_tic(&data, &rules, false);
            (c.combat_hp(), c.mana)
        };
        let before = tic(&mut s);

        let lua = always(
            "GetMerchantPriceMod",
            "e.reverse and 0.5 or e.price_mod * 2",
        ) + &always("GetHPRegen", "7")
            + &always("GetManaRegen", "9");
        let _dir = load(&mut s, "price", &lua);
        assert_eq!(s.client_price_mod(id, npc, false), stock * 2.0);
        assert_eq!(s.client_price_mod(id, npc, true), 0.5);
        assert_eq!(tic(&mut s), (8, 9));
        assert_ne!(before, (8, 9));
    }

    #[test]
    fn a_mod_sets_maximum_hp_and_mana() {
        let (mut s, id, _npc) = zone_fixture();
        let ask = |s: &mut Server| {
            let c = client_mob(&s.entity.clients[&id], &s.combat_data, &s.rules);
            let (f, r) = (s.rules.f(), &s.rules.formula);
            (
                f.calc_max_hp(&c, r, &[]).max,
                f.calc_max_mana(&c, r, &[]).max,
            )
        };
        let before = ask(&mut s);
        let lua = always("GetMaxHP", "4321") + &always("GetMaxMana", "1234");
        let _dir = load(&mut s, "max", &lua);
        assert_eq!(ask(&mut s), (4321, 1234));
        assert_ne!(before, (4321, 1234));
    }

    #[test]
    fn a_mod_decides_the_skill_up() {
        let (mut s, id, _npc) = zone_fixture();
        const KICK: usize = 30;
        Arc::make_mut(&mut s.combat_data)
            .caps
            .insert((6, 10, KICK as u8), 200);
        // the stock chance is nothing: only the mod can give a skill-up
        s.rules.set("Character:SkillUpModifier", "0");
        assert!(!s.check_increase_skill(id, KICK, None, 0));
        let _dir = load(&mut s, "skill", &always("GetSkillUpChance", "1000"));
        assert!(s.check_increase_skill(id, KICK, None, 0));
        assert_eq!({ s.entity.clients[&id].pp.skills[KICK] }, 1);
    }

    #[tokio::test]
    async fn a_mod_sets_the_combine_chance() {
        let (mut s, id, _npc) = zone_fixture();
        let spec = crate::tradeskills::Recipe {
            tradeskill: 60,
            nofail: true,
            ..Default::default()
        };
        assert!(s.tradeskill_execute(id, &spec).await);
        let _dir = load(&mut s, "combine", &always("GetTradeskillChance", "0"));
        assert!(!s.tradeskill_execute(id, &spec).await);
    }

    #[test]
    fn a_mod_sets_the_respawn_time_and_restarts_the_timer() {
        let (mut s, _id, _npc) = zone_fixture();
        let mut rng = crate::random::Scripted::default();
        let mut point = crate::spawn2::Spawn2::new(
            36831, 5, [0.0; 4], 600, 0, 0, 0, false, 0, 0, true, 0, &mut rng,
        );
        point.timer.start(600_000);
        s.zone.as_mut().unwrap().spawns.spawn2_list.push(point);
        let mut n = Npc::new(Arc::new(NpcType::default()), 0, [0.0; 4], None);
        n.spawn2_id = 36831;
        let timer = |s: &Server| {
            s.zone.as_ref().unwrap().spawns.spawn2_list[0]
                .timer
                .duration()
        };
        assert_eq!(s.mod_respawn_time(&n, 600), 600);
        assert_eq!(timer(&s), 600_000);
        let _dir = load(&mut s, "respawn", &always("GetRespawnTime", "e.time / 20"));
        assert_eq!(s.mod_respawn_time(&n, 600), 30);
        assert_eq!(timer(&s), 30_000);
    }

    #[tokio::test]
    async fn a_mod_sets_the_experience_lost_at_death() {
        async fn lost(mod_lua: Option<&str>) -> u32 {
            let (mut s, id, npc) = zone_fixture();
            let _dir = mod_lua.map(|lua| load(&mut s, "death", lua));
            let c = s.entity.clients.get_mut(&id).unwrap();
            (c.level, c.pp.level) = (30, 30);
            c.pp.binds[0].zone_id = 2;
            let m = client_mob(c, &s.combat_data, &s.rules);
            let start = s.rules.f().exp_for_level(&m, &s.rules.formula, 30) + 500_000;
            s.entity.clients.get_mut(&id).unwrap().pp.exp = start;
            let hit = eq_formulas::combat::DamageHitInfo {
                damage_done: 100_000,
                ..Default::default()
            };
            s.apply_melee_damage(npc, id, &hit).await;
            // A client takes a new entity id at its death.
            let c = s.entity.clients.values().next().unwrap();
            assert!(c.combat.dead);
            let exp = c.pp.exp;
            start - exp
        }
        assert!(lost(None).await > 1234);
        let lua = always("GetDeathExpLoss", "1234");
        assert_eq!(lost(Some(&lua)).await, 1234);
    }

    #[test]
    fn a_mod_maximum_only_cuts_hit_points_also_during_a_script() {
        let (mut s, id, _npc) = zone_fixture();
        let lua = always("GetMaxHP", "e.self:GetLevel() == 10 and 4321 or 100");
        let _dir = load(&mut s, "cut", &lua);
        let calc = |s: &mut Server, level: u8, hp: i64| {
            let c = s.entity.clients.get_mut(&id).unwrap();
            (c.level, c.pp.level, c.current_hp) = (level, level.into(), hp);
            c.calc_bonuses(&s.combat_data, &s.rules);
            (c.max_hp, c.current_hp)
        };
        // a higher maximum heals nothing
        assert_eq!(calc(&mut s, 10, 50), (4321, 50));
        // while a script runs the mod cannot be asked: its last answer stands, not the smaller stock number
        let bridge = s.quests.as_ref().unwrap().mod_bridge();
        bridge.set_busy(true);
        assert_eq!(calc(&mut s, 10, 4321), (4321, 4321));
        bridge.set_busy(false);
        // a lower maximum cuts to itself and does not kill
        assert_eq!(calc(&mut s, 11, 4321), (100, 100));
        assert!(!s.entity.clients[&id].combat.dead);
    }
}
