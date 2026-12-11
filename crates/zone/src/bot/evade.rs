//! `Bot::TryEvade` (zone/bot.cpp:2958): a rogue ducks out of combat when its target looks at it, a monk tries to
//! feign. Both end as they began (hidden and feigned are set and cleared in the same call), so what is left of
//! them is the says, the rogue's hate reduction (`RogueEvade`), the timers and the random draws.

use crate::Server;
use crate::special_attacks::sk;

const FEIGN_DEATH: usize = 27;
const HIDE_REUSE_TIME: i32 = 8;
const FEIGN_DEATH_REUSE_TIME: i32 = 9;
const ESCAPE: u16 = crate::bot::spells::types::ESCAPE;

impl Server {
    /// `Bot::TryEvade(tar)`: true when the bot evaded (it has done its turn).
    pub(crate) fn bot_try_evade(&mut self, id: u16, tar: u16) -> bool {
        let Some(n) = self.entity.npcs.get(&id) else {
            return false;
        };
        let Some(b) = n.bot.as_deref() else {
            return false;
        };
        if b.spell_ai.type_setting(ESCAPE).is_some_and(|s| s.hold) {
            return false;
        }
        let class = n.class_;
        let Some(m) = self.fighter(id) else {
            return false;
        };
        let now = crate::timer::current_time();
        match class {
            9 => {
                let hide = m.get_skill(sk::HIDE);
                if hide == 0 {
                    return false;
                }
                if !self.bot_evade_timer_ready(id, true) {
                    return false;
                }
                let reuse = (HIDE_REUSE_TIME - self.skill_reuse_time(id, sk::HIDE)).max(0) * 1000;
                self.bot_start_evade_timer(id, true, reuse as u32, now);
                // the first roll of the C++ does nothing; its draw is kept
                self.roll_int(0, 260);
                let chance = ((hide as f32 / 250.0) + 0.25) * 100.0;
                // `hidden = true` is cleared again before the function returns
                self.roll_real(0.0, 100.0);
                let _ = chance;
                if self.roll_int(0, 260) < hide {
                    self.bot_raid_group_say(
                        id,
                        "I have momentarily ducked away from the main combat.",
                    );
                    self.rogue_evade(id, tar);
                } else {
                    self.bot_raid_group_say(id, "My attempts at ducking clear of combat fail.");
                }
                true
            }
            7 => {
                let feign = m.get_skill(FEIGN_DEATH);
                if feign == 0 {
                    return false;
                }
                if !self.bot_evade_timer_ready(id, false) {
                    return false;
                }
                let reuse =
                    (FEIGN_DEATH_REUSE_TIME - self.skill_reuse_time(id, FEIGN_DEATH)).max(0) * 1000;
                self.bot_start_evade_timer(id, false, reuse as u32, now);
                let (prim, sec) = if feign > 100 {
                    (100, (feign - 100) / 2)
                } else {
                    (feign, 0)
                };
                if self.roll_real(0.0, 160.0) > f64::from(prim + sec) {
                    self.bot_raid_group_say(id, "I have fallen to the ground.");
                } else {
                    self.bot_raid_group_say(id, "I have successfully feigned my death.");
                }
                true
            }
            _ => false,
        }
    }

    /// `m_rogue_evade_timer.Check(false)` / `m_monk_evade_timer.Check(false)`
    fn bot_evade_timer_ready(&mut self, id: u16, rogue: bool) -> bool {
        self.entity
            .npcs
            .get_mut(&id)
            .and_then(|n| n.bot.as_deref_mut())
            .is_some_and(|b| {
                let t = if rogue {
                    &mut b.process.rogue_evade
                } else {
                    &mut b.process.monk_evade
                };
                t.check_reset(false)
            })
    }

    fn bot_start_evade_timer(&mut self, id: u16, rogue: bool, ms: u32, _now: u32) {
        if let Some(b) = self
            .entity
            .npcs
            .get_mut(&id)
            .and_then(|n| n.bot.as_deref_mut())
        {
            let t = if rogue {
                &mut b.process.rogue_evade
            } else {
                &mut b.process.monk_evade
            };
            t.start(ms);
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::bot::spawn::bot_from_data;
    use eq_db_repos::tables::bot_data::BotData;

    /// bot.cpp:2958: a rogue with the hide skill evades once, then waits out the hide reuse; one without the skill
    /// does not evade at all.
    #[tokio::test]
    async fn a_rogue_bot_evades_once_per_reuse() {
        let (mut s, _) = crate::itest::server(
            0,
            crate::itest::dead_db(),
            vec![crate::itest::test_zone_row()],
        );
        let z = crate::zone::Zone::new(&s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0);
        s.zone = Some(z);
        crate::timer::set_for_test(1000);
        let row = BotData {
            bot_id: 7,
            owner_id: 42,
            name: "Sneaky".into(),
            race: 1,
            class_: 9,
            level: 20,
            hp: 500,
            ..Default::default()
        };
        let id = s.add_bot(bot_from_data(&row, None));
        assert!(!s.bot_try_evade(id, 99), "no hide skill");
        std::sync::Arc::make_mut(&mut s.combat_data)
            .caps
            .insert((9, 20, 29), 100);
        crate::timer::set_for_test(2000);
        assert!(s.bot_try_evade(id, 99));
        crate::timer::set_for_test(3000);
        assert!(!s.bot_try_evade(id, 99), "the hide reuse (8 s) runs");
        crate::timer::set_for_test(11_000);
        assert!(s.bot_try_evade(id, 99));
    }
}
