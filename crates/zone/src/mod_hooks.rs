//! Helpers of the hooks of ADR 0006 (docs/modding.md has their fields). eq-quest-lua checks what a mod returns:
//! a value out of range never gets here.

use eq_quest_lua::ModVal;

use crate::Server;
use crate::client::Client;
use crate::combat::client_mob;
use crate::combat_data::CombatData;
use crate::merchant::{calc_buy_price, calc_sell_price};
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

    /// `Client::CalcPriceMod` with the hook GetMerchantPriceMod over it. Both factors are asked once when the
    /// shop window opens. A merchant whose factors the hook leaves alone is priced as without a mod; one it
    /// changes keeps them until a window opens again, so the price shown is the price charged.
    /// Public so an overlay that shows prices of its own shows the ones the hook makes the merchant charge.
    pub fn client_price_mod(&mut self, id: u16, npc: u16, reverse: bool) -> f32 {
        match self.changed_price_mods(id, npc) {
            Some((buy, sell, _)) => {
                if reverse {
                    sell
                } else {
                    buy
                }
            }
            None => self.get_client_price_mod(id, npc, reverse),
        }
    }

    /// What the merchant pays for `quantity` of an item, over the `price` its sell factor gives. Where the hook
    /// changed the factors: no more than buying them back costs here (`calc_buy_price`, the call a purchase makes),
    /// or than the price without a mod where buying got no cheaper.
    pub(crate) fn mod_sale_price(
        &mut self,
        id: u16,
        npc: u16,
        price: u32,
        item: &crate::item_data::ItemData,
        quantity: u32,
    ) -> u32 {
        let Some((buy, _, floor)) = self.changed_price_mods(id, npc) else {
            return price;
        };
        let (each, rate) = (item.Price, item.SellRate);
        let cost = calc_buy_price(each, rate, quantity, item.MaxCharges, buy, &self.rules);
        let unmodded = if floor > 0.0 {
            calc_sell_price(each, quantity, floor, &self.rules)
        } else {
            0
        };
        price.min(cost.max(unmodded))
    }

    /// `(buy factor, sell factor, floor)` of a merchant whose factors the hook changed, None where it left them
    /// alone. The floor is the sell factor without a mod, 0 where the hook made buying cheaper.
    fn changed_price_mods(&mut self, id: u16, npc: u16) -> Option<crate::client::ModPrices> {
        if !self.mods_price() {
            return None;
        }
        let merchant = self.entity.npcs.get(&npc).map_or(0, |n| n.npc_type.npc_id);
        match self.entity.clients.get(&id).and_then(|c| c.merchant_mods) {
            Some((of, mods)) if of == merchant => return mods,
            _ => {}
        }
        let stock = [false, true].map(|reverse| self.get_client_price_mod(id, npc, reverse));
        let buy = self.hooked_price_mod(id, npc, false, stock[0]);
        let sell = self.hooked_price_mod(id, npc, true, stock[1]);
        let mods = ([buy, sell] != stock).then(|| {
            let floor = if buy >= stock[0] { stock[1] } else { 0.0 };
            // buying is price * SellCostMod * buy, selling price * BuyCostMod * sell
            let cost = |rule| match self.rules.b("Merchant:UseClassicPriceMod") {
                true => 1.0,
                false => self.rules.r(rule),
            };
            let cap = buy * cost("Merchant:SellCostMod") / cost("Merchant:BuyCostMod");
            (buy, sell.min(cap.max(floor)), floor)
        });
        if let Some(c) = self.entity.clients.get_mut(&id) {
            c.merchant_mods = Some((merchant, mods));
        }
        mods
    }

    /// Whether a mod defines GetMerchantPriceMod and prices use the factor at all.
    fn mods_price(&self) -> bool {
        self.quests
            .as_ref()
            .is_some_and(|q| q.has_mod_hook("GetMerchantPriceMod"))
            && self.rules.b("Merchant:UsePriceMod")
    }

    fn hooked_price_mod(&mut self, id: u16, npc: u16, reverse: bool, stock: f32) -> f32 {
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
            std::fs::remove_dir_all(&self.0).ok();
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

    fn item(price: u32, sell_rate: f32) -> crate::item_data::ItemData {
        let mut d: crate::item_data::ItemData = eq_rof2::pod::zeroed();
        (d.Price, d.SellRate) = (price, sell_rate);
        d
    }

    /// A hook that does nothing, answers only for another merchant, or hands back what it was given: the factors
    /// and every sale are the stock ones (a cap per item would pay 0 for 100 items of 1 copper).
    #[test]
    fn a_price_mod_that_changes_nothing_is_stock() {
        let other = "function GetMerchantPriceMod(e)
    if e.other:GetNPCTypeID() == 4000000 then return { ignore_default = true, return_value = 2 } end
end
";
        for (name, lua) in [
            ("idle", "function GetMerchantPriceMod(e) end\n".to_string()),
            ("elsewhere", other.to_string()),
            ("same", always("GetMerchantPriceMod", "e.price_mod")),
        ] {
            let (mut s, id, npc) = zone_fixture();
            let _dir = load(&mut s, name, &lua);
            // a server whose own sell factor is above what a changed one is capped to; CHA drops while the window
            // stays open
            s.rules.set("Merchant:PriceBonusPct", "30");
            for cha in [200, 50] {
                s.entity.clients.get_mut(&id).unwrap().pp.CHA = cha;
                let stock = [false, true].map(|r| s.get_client_price_mod(id, npc, r));
                assert!(
                    cha == 50 || stock[1] > stock[0] * (1.05 / 0.95),
                    "{stock:?}"
                );
                assert_eq!([false, true].map(|r| s.client_price_mod(id, npc, r)), stock);
                for (price, rate, n) in [(1, 1.0, 100), (3, 1.0, 100), (1200, 0.0, 1)] {
                    let pays = calc_sell_price(price, n, stock[1], &s.rules);
                    assert!(pays > 0);
                    assert_eq!(s.mod_sale_price(id, npc, pays, &item(price, rate), n), pays);
                }
            }
        }
    }

    /// Where the hook changed a factor, a sale pays no more than the same items cost to buy, over random prices,
    /// counts, CHA, SellRates and factors. Where buying got no cheaper, the price without a mod is the other limit.
    #[test]
    fn a_changed_price_mod_never_pays_more_than_it_charges() {
        use rand::{Rng, SeedableRng};
        let mut rng = rand::rngs::StdRng::seed_from_u64(7);
        let (mut cheaper, mut dearer) = (0, 0);
        for load_no in 0..16 {
            let (mut s, id, npc) = zone_fixture();
            if load_no % 2 == 1 {
                s.rules.set("Merchant:PriceBonusPct", "30");
            }
            let [buy_by, sell_by] = match load_no {
                0 => [0.9, 1.0],
                _ => [(); 2].map(|_| rng.random_range(0.1..2.0_f32)),
            };
            let value = format!("e.price_mod * (e.reverse and {sell_by} or {buy_by})");
            let _dir = load(&mut s, "random", &always("GetMerchantPriceMod", &value));
            for case in 0..500 {
                let cha = if case == 0 {
                    100
                } else {
                    rng.random_range(0..=300)
                };
                let c = s.entity.clients.get_mut(&id).unwrap();
                // a window opened anew
                (c.pp.CHA, c.merchant_mods) = (cha, None);
                let stock = [false, true].map(|r| s.get_client_price_mod(id, npc, r));
                let [buy, sell] = [false, true].map(|r| s.client_price_mod(id, npc, r));
                let (price, n, rate, charges) = match case {
                    0 => (20, 100, 1.0, 0),
                    _ => (
                        rng.random_range(1..=if case % 2 == 0 { 30 } else { 100_000 }),
                        rng.random_range(1..=200),
                        [0.0, 1.0, rng.random_range(0.0..2.0)][case % 3],
                        [0, 1, 5][rng.random_range(0..3)],
                    ),
                };
                // as the sale counts a charged item
                let n = if charges > 1 { 1 } else { n };
                let mut it = item(price, rate);
                it.MaxCharges = charges;
                let quote = calc_sell_price(price, n, sell, &s.rules);
                let paid = s.mod_sale_price(id, npc, quote, &it, n);
                let cost = calc_buy_price(price, rate, n, charges, buy, &s.rules);
                let limit = if buy < stock[0] {
                    cheaper += 1;
                    cost
                } else {
                    dearer += 1;
                    cost.max(calc_sell_price(price, n, stock[1], &s.rules))
                };
                assert!(
                    paid <= limit,
                    "hook {buy_by}/{sell_by}, CHA {cha}: {price} x{n}, SellRate {rate}, charges {charges}: \
                     paid {paid}, costs {cost}, limit {limit}"
                );
                if (load_no, case) == (0, 0) {
                    assert_eq!((paid, cost), (1800, 1800));
                }
            }
        }
        assert!(cheaper > 1000 && dearer > 1000, "{cheaper} {dearer}");
    }

    /// A bonus on selling alone never pays less than without the mod, whatever the item's SellRate.
    #[test]
    fn a_selling_bonus_never_pays_less_than_stock() {
        let (mut s, id, npc) = zone_fixture();
        let lua = "function GetMerchantPriceMod(e)
    if e.reverse then return { ignore_default = true, return_value = e.price_mod * 2 } end
end
";
        let _dir = load(&mut s, "bonus", lua);
        let stock = s.get_client_price_mod(id, npc, true);
        let sell = s.client_price_mod(id, npc, true);
        assert!(sell >= stock, "{sell} {stock}");
        let pays = calc_sell_price(1200, 1, sell, &s.rules);
        assert_eq!(
            s.mod_sale_price(id, npc, pays, &item(1200, 0.0), 1),
            calc_sell_price(1200, 1, stock, &s.rules)
        );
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

    #[test]
    fn a_reload_of_a_broken_mod_keeps_the_maximum() {
        let (mut s, id, _npc) = zone_fixture();
        let lua = always("GetMaxHP", "4321");
        let dir = load(&mut s, "typo", &lua);
        let reload = |s: &mut Server, lua: &str| {
            std::fs::write(dir.0.join("mods/typo.lua"), lua).unwrap();
            s.quests_load(false);
            let c = s.entity.clients.get_mut(&id).unwrap();
            c.current_hp = 4321;
            c.calc_bonuses(&s.combat_data, &s.rules);
            (c.max_hp, c.current_hp)
        };
        assert_eq!(reload(&mut s, &lua), (4321, 4321));
        // a typo, an error, a wrong value: the last answer stands until the hook answers again
        for broken in [
            "function GetMaxHP(e) return",
            "function GetMaxHP(e) error('x') end",
            &always("GetMaxHP", "-1"),
        ] {
            assert_eq!(reload(&mut s, broken), (4321, 4321), "{broken}");
        }
        // a mod that leaves the hook out, or lets the server decide, is an answer
        for stock in ["function GetMaxHP(e) end", ""] {
            assert!(reload(&mut s, stock).0 < 4321, "{stock:?}");
            assert_eq!(reload(&mut s, &lua), (4321, 4321));
        }
    }

    #[test]
    fn a_broken_mod_keeps_the_maximum_while_another_mod_still_answers() {
        let (mut s, id, _npc) = zone_fixture();
        let dir = mods_dir("first", &always("GetMaxHP", "5"));
        // the mod listed last wins
        std::fs::write(dir.join("mods/load_order.txt"), "first.lua\nsecond.lua\n").unwrap();
        std::fs::write(dir.join("mods/second.lua"), always("GetMaxHP", "4321")).unwrap();
        start_with_mods(&mut s, &dir);
        let dir = Dir(dir);
        let hp = |s: &mut Server, id: u16| {
            let c = s.entity.clients.get_mut(&id).unwrap();
            c.calc_bonuses(&s.combat_data, &s.rules);
            c.max_hp
        };
        assert_eq!(hp(&mut s, id), 4321);
        let second = dir.0.join("mods/second.lua");
        std::fs::write(&second, "function GetMaxHP(e) return").unwrap();
        for _ in 0..2 {
            s.quests_load(false);
            assert_eq!(hp(&mut s, id), 4321);
        }

        // at death the client takes a new id, and its answer with it
        let new = s.entity.rekey_client(id).unwrap();
        s.quest_client_rekeyed(id, new);
        assert_eq!(hp(&mut s, new), 4321);

        // gone from the zone, its answer too: whoever gets the id next gets what the other mod says
        s.quest_mob_removed(new);
        assert_eq!(hp(&mut s, new), 5);

        // a mod that loads without the hook is an answer
        std::fs::write(&second, always("GetMaxHP", "4321")).unwrap();
        s.quests_load(false);
        assert_eq!(hp(&mut s, new), 4321);
        std::fs::write(&second, "").unwrap();
        s.quests_load(false);
        assert_eq!(hp(&mut s, new), 5);
    }

    /// Sacrifice leaves a corpse like a death does, so what is kept by entity id follows the player too.
    #[tokio::test]
    async fn a_sacrificed_player_takes_what_is_kept_by_id_to_the_new_one() {
        let (mut s, id, npc) = zone_fixture();
        let _dir = load(&mut s, "sacrifice", &always("GetMaxHP", "4321"));
        s.rules.set("Character:LeaveCorpses", "true");
        let c = s.entity.clients.get_mut(&id).unwrap();
        (c.level, c.pp.level, c.pp.exp) = (50, 50, 100_000_000);
        c.calc_bonuses(&s.combat_data, &s.rules);
        assert_eq!(c.max_hp, 4321);
        c.tracking.sacrifice_caster = Some(npc);
        s.gm_tools.object.insert(id, 77);
        let mut yes = [0; 12];
        yes[8] = 1;
        s.handle_sacrifice(id, &yes).await;
        let new = *s.entity.clients.keys().next().unwrap();
        assert_ne!(new, id, "the corpse has the old id");
        assert_eq!(s.gm_tools.object.get(&new), Some(&77));
        assert_eq!(s.entity.clients[&new].tracking.sacrifice_caster, None);
        // the mod cannot be asked while a script runs: the maximum kept for the player stands
        s.quests.as_ref().unwrap().mod_bridge().set_busy(true);
        let c = s.entity.clients.get_mut(&new).unwrap();
        c.calc_bonuses(&s.combat_data, &s.rules);
        assert_eq!(c.max_hp, 4321);
    }
}
