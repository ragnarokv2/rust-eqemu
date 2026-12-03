//! `Mob::_GetRunSpeed` / `_GetWalkSpeed` (mob.cpp) for a client: the speed the server believes the
//! player moves at (warp detection), with SE_BaseMovementSpeed (271), SE_IncreaseRunSpeedCap (290),
//! the AA and item movement speed and the `Character:BaseRunSpeedCap` rule.
//! Kept apart from C++: buff movement speed is the zone's single slow/fast value, a horse is not read.

use eq_formulas::mob::Mob;

use crate::Server;

pub(crate) struct SpeedIn {
    pub base_run: i32,
    pub base_walk: i32,
    /// the speed of the buffs (`spellbonuses.movementspeed`)
    pub buff_speed: i32,
    /// rooted, stunned or mezzed
    pub immobile: bool,
    pub gm_speed: bool,
    pub rule_cap: i32,
}

fn run_cap(m: &Mob, s: &SpeedIn) -> i32 {
    s.rule_cap
        + i32::from(m.itembonuses.more.increase_run_speed_cap)
        + i32::from(m.spellbonuses.more.increase_run_speed_cap)
        + i32::from(m.aabonuses.more.increase_run_speed_cap)
}

fn move_mod(m: &Mob, s: &SpeedIn, aa_mod: i32) -> i32 {
    let spell_mod =
        s.buff_speed + m.itembonuses.more.movementspeed + m.spellbonuses.more.movementspeed;
    let mm = if spell_mod < 0 || spell_mod > aa_mod {
        spell_mod
    } else {
        aa_mod
    };
    mm.max(-85)
}

pub(crate) fn client_run_speed(m: &Mob, s: &SpeedIn) -> i32 {
    if s.immobile {
        return 0;
    }
    let mut speed = if s.gm_speed { 325 } else { s.base_run };
    let aa = &m.aabonuses.more;
    let mm = move_mod(m, s, i32::from(aa.base_movement_speed) + aa.movementspeed);
    if mm != 0 {
        speed += speed * mm / 100;
    }
    if speed < 1 {
        return 0;
    }
    speed.min(run_cap(m, s))
}

pub(crate) fn client_walk_speed(m: &Mob, s: &SpeedIn) -> i32 {
    if s.immobile {
        return 0;
    }
    let mm = move_mod(m, s, i32::from(m.aabonuses.more.base_movement_speed));
    let mut speed = s.base_walk;
    if mm != 0 {
        speed += s.base_run * mm / 100;
    }
    if speed < 1 {
        return 0;
    }
    speed.min(run_cap(m, s).min(225))
}

impl Server {
    pub(crate) fn client_speed_in(&self, id: u16) -> Option<(Mob, SpeedIn)> {
        let c = self.entity.clients.get(&id)?;
        let (base_run, base_walk) = if c.runspeed == 0.7 {
            (28, 12)
        } else {
            let r = (c.runspeed * 40.0) as i32;
            (r, r * 100 / 265)
        };
        let s = SpeedIn {
            base_run,
            base_walk,
            buff_speed: c.buffs.speed,
            immobile: c.buffs.rooted || c.buffs.mezzed || c.combat.stun.is_active(),
            gm_speed: c.gmspeed,
            rule_cap: self.rules.i("Character:BaseRunSpeedCap"),
        };
        Some((
            crate::combat::client_mob(c, &self.combat_data, &self.rules),
            s,
        ))
    }

    /// `Client::GetRunspeed()`
    pub(crate) fn client_run_speed(&self, id: u16) -> Option<i32> {
        self.client_speed_in(id)
            .map(|(m, s)| client_run_speed(&m, &s))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn input() -> SpeedIn {
        SpeedIn {
            base_run: 28,
            base_walk: 12,
            buff_speed: 0,
            immobile: false,
            gm_speed: false,
            rule_cap: 158,
        }
    }

    #[test]
    fn run_speed_follows_mob_cpp() {
        let mut m = Mob::default();
        let mut s = input();
        assert_eq!(client_run_speed(&m, &s), 28);
        // sow-like buff (+48%), and the aa base movement speed does not stack with it (the larger wins)
        s.buff_speed = 48;
        m.aabonuses.more.base_movement_speed = 20;
        assert_eq!(client_run_speed(&m, &s), 28 + 28 * 48 / 100);
        s.buff_speed = 0;
        assert_eq!(client_run_speed(&m, &s), 28 + 28 * 20 / 100);
        // snare below -85 is capped; a snare beats the aa bonus
        s.buff_speed = -120;
        assert_eq!(client_run_speed(&m, &s), 28 - 28 * 85 / 100);
        // the cap rule plus SE 290; gm speed 325 is cut down to the cap
        s = input();
        s.gm_speed = true;
        assert_eq!(client_run_speed(&m, &s), 158);
        m.aabonuses.more.increase_run_speed_cap = 30;
        assert_eq!(client_run_speed(&m, &s), 188);
        s.immobile = true;
        assert_eq!(client_run_speed(&m, &s), 0);
    }

    #[test]
    fn walk_speed_has_the_hard_cap() {
        let mut m = Mob::default();
        m.aabonuses.more.increase_run_speed_cap = 200;
        let mut s = input();
        s.base_walk = 300;
        assert_eq!(client_walk_speed(&m, &s), 225);
        s.base_walk = 12;
        m.itembonuses.more.movementspeed = 50;
        assert_eq!(client_walk_speed(&m, &s), 12 + 28 * 50 / 100);
    }
}
