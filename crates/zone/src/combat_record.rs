//! `CombatRecord` (zone/combat_record.cpp): when an NPC engaged, when it stopped, the damage and the healing it
//! took. Started by `AI_Event_Engaged`, stopped by `AI_Event_NoLongerEngaged` and by the NPC's death, fed by
//! `Mob::SetHP`. Read by EVENT_DEATH_COMPLETE / EVENT_DEATH_ZONE and the KILLED_NPC player events.
//! Kept C++ quirk: `SetHP(hp >= max_hp)` returns before the record sees it, so a heal to full is not counted.

#[derive(Clone, Debug, Default, PartialEq)]
pub struct CombatRecord {
    name: String,
    start: i64,
    end: i64,
    damage_received: i64,
    heal_received: i64,
}

impl CombatRecord {
    /// `Start`
    pub fn start(&mut self, now: i64) {
        *self = CombatRecord {
            start: now,
            ..Default::default()
        };
    }

    /// `Start(GetCleanName())`
    pub fn start_named(&mut self, now: i64, name: String) {
        self.start(now);
        self.name = name;
    }

    /// `Stop`: with its `LogCombatRecord` summary (a category that goes to the GMs' say when the settings say so)
    pub fn stop(&mut self, now: i64) {
        self.end = now;
        eq_log::instance().out(
            eq_log::Level::General,
            eq_log::Category::CombatRecord,
            file!(),
            "Stop",
            line!(),
            &self.summary(),
        );
    }

    /// The text of `Stop`'s log line
    pub fn summary(&self) -> String {
        let t = self.time_in_combat();
        format!(
            "[Summary] Mob [{}] [Received] DPS [{:.0}] Heal/s [{:.0}] Duration [{}] ({}s)",
            self.name,
            self.damage_per_second(),
            self.heal_per_second(),
            if t > 0.0 {
                crate::strings::seconds_to_time(t as i64)
            } else {
                String::new()
            },
            t
        )
    }

    /// `InCombat`
    pub fn in_combat(&self) -> bool {
        self.start > 0
    }

    /// `ProcessHPEvent(hp, current_hp)`
    pub fn process_hp_event(&mut self, hp: i64, current_hp: i64) {
        if hp < current_hp {
            self.damage_received += (current_hp - hp).abs();
        }
        if hp > current_hp && current_hp > 0 {
            self.heal_received += (current_hp - hp).abs();
        }
    }

    /// started and not stopped yet
    #[cfg(test)]
    pub fn running(&self) -> bool {
        self.start > 0 && self.end == 0
    }

    pub fn start_time(&self) -> i64 {
        self.start
    }

    pub fn end_time(&self) -> i64 {
        self.end
    }

    pub fn damage_received(&self) -> i64 {
        self.damage_received
    }

    pub fn healing_received(&self) -> i64 {
        self.heal_received
    }

    /// `TimeInCombat`: seconds, 0 until stopped
    pub fn time_in_combat(&self) -> f64 {
        if self.end > self.start {
            (self.end - self.start) as f64
        } else {
            0.0
        }
    }

    /// `GetDamageReceivedPerSecond` (a float in the C++)
    pub fn damage_per_second(&self) -> f32 {
        let t = self.time_in_combat();
        if t > 0.0 {
            (self.damage_received as f64 / t) as f32
        } else {
            self.damage_received as f32
        }
    }

    /// `GetHealedReceivedPerSecond`
    pub fn heal_per_second(&self) -> f32 {
        let t = self.time_in_combat();
        if t > 0.0 {
            (self.heal_received as f64 / t) as f32
        } else {
            self.heal_received as f32
        }
    }
}

impl crate::mob::MobState {
    /// `Mob::SetHP`: the record sees every change below the maximum while the mob is in combat.
    pub fn set_hp_recorded(&mut self, hp: i64) {
        if hp >= self.max_hp {
            self.current_hp = self.max_hp;
            return;
        }
        if self.combat_record.in_combat() {
            self.combat_record.process_hp_event(hp, self.current_hp);
        }
        self.current_hp = hp;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn damage_and_healing_are_summed_per_second_of_the_fight() {
        let mut r = CombatRecord::default();
        assert!(!r.in_combat());
        r.start(1000);
        r.process_hp_event(80, 100);
        r.process_hp_event(60, 80);
        r.process_hp_event(70, 60);
        r.process_hp_event(5, 0); // a heal of an NPC at 0 hp is not counted
        r.stop(1010);
        assert_eq!((r.damage_received(), r.healing_received()), (40, 10));
        assert_eq!(r.time_in_combat(), 10.0);
        assert_eq!((r.damage_per_second(), r.heal_per_second()), (4.0, 1.0));
        // before it stops the "per second" is the whole sum
        let mut n = CombatRecord::default();
        n.start(5);
        n.process_hp_event(1, 11);
        assert_eq!((n.time_in_combat(), n.damage_per_second()), (0.0, 10.0));
    }

    /// `CombatRecord::Stop`'s summary line; a record that never started shows the whole clock as its duration
    #[test]
    fn the_summary_line_reads_as_upstream_writes_it() {
        let mut r = CombatRecord::default();
        r.start_named(1000, "Gmdummy".into());
        r.process_hp_event(40, 100);
        r.end = 1065;
        assert_eq!(
            r.summary(),
            "[Summary] Mob [Gmdummy] [Received] DPS [1] Heal/s [0] Duration [1 Minute and 5 Seconds] (65s)"
        );
        let never = CombatRecord {
            end: 100,
            ..Default::default()
        };
        assert_eq!(
            never.summary(),
            "[Summary] Mob [] [Received] DPS [0] Heal/s [0] Duration [1 Minute and 40 Seconds] (100s)"
        );
        assert_eq!(
            CombatRecord::default().summary(),
            "[Summary] Mob [] [Received] DPS [0] Heal/s [0] Duration [] (0s)"
        );
    }

    #[test]
    fn a_heal_to_full_is_not_counted_as_upstream() {
        let rules = crate::rules::Rules::default();
        let mut m = crate::client::Client::new("127.0.0.1:1".parse().unwrap(), 0, &rules);
        m.max_hp = 100;
        m.current_hp = 50;
        m.combat_record.start(1);
        m.set_hp_recorded(100);
        assert_eq!(m.combat_record.healing_received(), 0);
        assert_eq!(m.current_hp, 100);
        m.set_hp_recorded(90);
        assert_eq!(m.combat_record.damage_received(), 10);
    }
}
