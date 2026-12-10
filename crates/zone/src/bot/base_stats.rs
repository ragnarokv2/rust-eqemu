//! `Bot::GenerateBaseStats` (zone/bot.cpp:809-1138): the class and race bonuses added to the base stats
//! the bot's NPC type carries, the class spell list id and the race's size.

/// stats in the order of the C++ locals; resists mr, fr, dr, pr, cr, corrup
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct Stats {
    pub str_: i32,
    pub sta: i32,
    pub dex: i32,
    pub agi: i32,
    pub wis: i32,
    pub int_: i32,
    pub cha: i32,
    pub atk: i32,
    pub mr: i32,
    pub fr: i32,
    pub dr: i32,
    pub pr: i32,
    pub cr: i32,
    pub corrup: i32,
}

/// `Bot::GenerateBaseStats`: the stats it sets, the spell list id (`SetBotSpellID`) and the size.
pub fn generate_base_stats(class: u8, race: u16, size: f32, base: Stats) -> (Stats, u32, f32) {
    let mut s = base;
    // str, sta, agi, dex, wis, int, cha, atk
    let (id, str_, sta, agi, dex, wis, int_, cha, atk): (
        u32,
        i32,
        i32,
        i32,
        i32,
        i32,
        i32,
        i32,
        i32,
    ) = match class {
        1 => (3001, 10, 20, 10, 10, 0, 0, 0, 12),
        2 => (3002, 5, 5, 10, 0, 30, 0, 0, 8),
        3 => (3003, 15, 5, 0, 5, 15, 0, 10, 17),
        4 => (3004, 15, 10, 10, 0, 15, 0, 0, 17),
        5 => (3005, 10, 15, 0, 0, 0, 20, 5, 17),
        6 => (3006, 0, 15, 0, 0, 35, 0, 0, 5),
        7 => (3007, 5, 15, 15, 15, 0, 0, 0, 17),
        8 => (3008, 15, 0, 0, 10, 0, 10, 15, 17),
        9 => (3009, 10, 20, 10, 10, 0, 0, 0, 12),
        10 => (3010, 0, 10, 0, 0, 30, 0, 10, 28),
        11 => (3011, 0, 0, 10, 10, 0, 30, 0, 5),
        12 => (3012, 0, 20, 0, 0, 0, 30, 0, 5),
        13 => (3013, 0, 20, 0, 0, 0, 30, 0, 5),
        14 => (3014, 0, 0, 0, 0, 0, 25, 25, 5),
        15 => (3015, 0, 10, 10, 5, 20, 0, 5, 31),
        16 => (3016, 10, 15, 10, 15, 0, 0, 0, 25),
        _ => (0, 0, 0, 0, 0, 0, 0, 0, 0),
    };
    s.str_ += str_;
    s.sta += sta;
    s.agi += agi;
    s.dex += dex;
    s.wis += wis;
    s.int_ += int_;
    s.cha += cha;
    s.atk += atk;
    let mut size = size;
    // race: str, sta, agi, dex, wis, int, cha, size, then resists mr, fr, dr, pr, cr
    type R = ([i32; 7], Option<f32>, [i32; 5]);
    let r: R = match race {
        2 => ([28, 20, 7, -5, -5, -10, -20], Some(7.0), [0, 0, 0, 0, 10]),
        3 => ([-15, -5, -5, -5, 8, 32, -5], None, [5, 0, -5, 0, 0]),
        4 => ([-10, -10, 20, 5, 5, 0, 0], Some(5.0), [0; 5]),
        5 => ([-20, -10, 10, -5, 20, 12, 5], None, [0; 5]),
        6 => ([-15, -10, 15, 0, 8, 24, -15], Some(5.0), [0; 5]),
        7 => ([-5, -5, 15, 10, -15, 0, 0], Some(5.5), [0; 5]),
        8 => ([15, 15, -5, 15, 8, -15, -30], Some(4.0), [-5, 0, 0, 5, 0]),
        9 => ([33, 34, 8, 0, -15, -23, -35], Some(8.0), [0, -20, 0, 0, 0]),
        10 => ([55, 77, -5, -5, -8, -15, -38], Some(9.0), [0; 5]),
        11 => ([-5, 0, 20, 15, 5, -8, -25], Some(3.5), [0, 0, 5, 5, 0]),
        12 => ([-15, -5, 10, 10, -8, 23, -15], Some(3.0), [0; 5]),
        128 => ([-5, -5, 15, 10, 5, 0, -20], None, [-5, -5, 0, 0, 0]),
        130 => ([15, 0, 15, -5, -5, -10, -10], Some(7.0), [-5, -5, 0, 0, 0]),
        330 => ([-5, 5, 25, 25, 0, 0, -25], Some(5.0), [-5, -5, 0, 0, 0]),
        522 => ([-5, 5, 10, 0, 5, 10, 0], Some(5.0), [2, 2, 2, 2, 2]),
        _ => ([0; 7], None, [0; 5]),
    };
    let ([a, b, c, d, e, f, g], sz, [mr, fr, dr, pr, cr]) = r;
    // (the C++ lists the race lines in another order, which does not matter for sums)
    s.str_ += a;
    s.sta += b;
    s.agi += c;
    s.dex += d;
    s.wis += e;
    s.int_ += f;
    s.cha += g;
    s.mr += mr;
    s.fr += fr;
    s.dr += dr;
    s.pr += pr;
    s.cr += cr;
    if let Some(z) = sz {
        size = z;
    }
    (s, id, size)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn base() -> Stats {
        Stats {
            str_: 75,
            sta: 75,
            dex: 75,
            agi: 75,
            wis: 75,
            int_: 75,
            cha: 75,
            atk: 75,
            mr: 25,
            fr: 25,
            dr: 15,
            pr: 15,
            cr: 25,
            corrup: 15,
        }
    }

    /// bot.cpp:831-838 (Warrior) and :1017-1028 (Barbarian): +10/+20/+10/+10 and +12 attack, then
    /// +28 str, +20 sta, +7 agi, -5 dex, -5 wis, -10 int, -20 cha, cold +10, size 7.
    #[test]
    fn a_barbarian_warrior() {
        let (s, id, size) = generate_base_stats(1, 2, 6.0, base());
        assert_eq!(id, 3001);
        assert_eq!(size, 7.0);
        assert_eq!(
            (s.str_, s.sta, s.agi, s.dex),
            (75 + 10 + 28, 75 + 20 + 20, 75 + 10 + 7, 75 + 10 - 5)
        );
        assert_eq!((s.wis, s.int_, s.cha, s.atk), (70, 65, 55, 87));
        assert_eq!((s.cr, s.mr, s.corrup), (35, 25, 15));
    }

    /// bot.cpp:1105-1117 (Drakkin: +2 to five resists, size 5) with an unlisted class (no spell list).
    #[test]
    fn a_drakkin_and_an_unknown_class_or_race() {
        let (s, id, size) = generate_base_stats(0, 522, 6.0, base());
        assert_eq!(
            (id, size, s.mr, s.fr, s.cr, s.pr, s.dr),
            (0, 5.0, 27, 27, 27, 17, 17)
        );
        let (s, _, size) = generate_base_stats(2, 1, 6.0, base()); // a human cleric: no race bonus
        assert_eq!((size, s.wis), (6.0, 105));
    }
}
