//! Client::InitInnates (zone/client.cpp) and the eInnateSkill values (zone/client.h): which racial and
//! class abilities the client shows as innate. The Client constructor sets every slot to
//! InnateDisabled (255); InitInnates runs once the class and race are known (zone entry).

pub const INNATE_ENABLED: u32 = 0;
pub const INNATE_DISABLED: u32 = 255;
const AWARENESS: usize = 1;
const BASH_DOOR: usize = 2;
const HARMONY: usize = 4;
const INFRAVISION: usize = 6;
const LORE: usize = 8;
const NO_BASH: usize = 9;
const REGEN: usize = 10;
const SLAM: usize = 11;
const SURPRISE: usize = 12;
const ULTRA_VISION: usize = 13;
const INSPECT: usize = 14;
const OPEN: usize = 15;
const REVEAL: usize = 16;

/// Client::InitInnates for `race` (Race::*) and `class_` (Class::*).
pub fn init_innates(innate: &mut [u32; 25], race: u16, class_: u8) {
    innate.fill(INNATE_DISABLED);
    let mut on = |i: usize| innate[i] = INNATE_ENABLED;
    on(INSPECT);
    on(OPEN);
    if race >= 330 {
        // Froglok2 or later: Skeleton2 and Froglok2 get ultravision, the rest infravision
        on(if race == 367 || race == 330 {
            ULTRA_VISION
        } else {
            INFRAVISION
        });
    }
    match race {
        2 | 90 => on(SLAM),         // Barbarian, HalasCitizen
        3 | 78 => on(LORE),         // Erudite, EruditeCitizen
        4 | 112 => on(INFRAVISION), // WoodElf, Fayguard
        12 | 5 | 106 => {
            // Gnome, HighElf, Felguard
            on(INFRAVISION);
            on(LORE);
        }
        9 | 92 => {
            // Troll, GrobbCitizen
            on(REGEN);
            on(SLAM);
            on(INFRAVISION);
        }
        8 | 94 => on(INFRAVISION), // Dwarf, KaladimCitizen
        10 | 93 => {
            // Ogre, OggokCitizen
            on(INFRAVISION);
            on(SLAM);
            on(NO_BASH);
            on(BASH_DOOR);
        }
        11 | 81 => on(INFRAVISION), // Halfling, RivervaleCitizen
        128 => {
            // Iksar
            on(REGEN);
            on(INFRAVISION);
        }
        130 => on(INFRAVISION), // VahShir
        // DarkElf, NeriakCitizen, ElfVampire, FroglokGhoul, Ghost, Ghoul, Skeleton, Vampire, Wisp,
        // Zombie, Spectre, DwarfGhost, EruditeGhost, DragonSkeleton, Innoruuk
        6 | 77 | 98 | 27 | 32 | 33 | 60 | 65 | 69 | 70 | 85 | 117 | 118 | 122 | 123 => {
            on(ULTRA_VISION)
        }
        // Human, FreeportGuard, HumanBeggar, HighpassCitizen, QeynosCitizen, Froglok2
        1 | 44 | 55 | 67 | 71 | 330 => {}
        _ => on(INFRAVISION),
    }
    match class_ {
        6 => on(HARMONY), // Druid
        8 => on(REVEAL),  // Bard
        9 => {
            // Rogue
            on(SURPRISE);
            on(REVEAL);
        }
        4 => on(AWARENESS), // Ranger
        7 => {
            // Monk
            on(SURPRISE);
            on(AWARENESS);
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Expected values read off zone/client.cpp InitInnates (1d9cb5c).
    #[test]
    fn human_warrior_has_only_inspect_and_open() {
        let mut p = [0u32; 25];
        init_innates(&mut p, 1, 1);
        let on: Vec<usize> = (0..25).filter(|&i| p[i] == INNATE_ENABLED).collect();
        assert_eq!(on, vec![INSPECT, OPEN]);
        assert!(p.iter().filter(|&&v| v == INNATE_DISABLED).count() == 23);
    }

    #[test]
    fn troll_shaman_and_iksar_monk() {
        let mut p = [0u32; 25];
        init_innates(&mut p, 9, 10);
        let on: Vec<usize> = (0..25).filter(|&i| p[i] == INNATE_ENABLED).collect();
        assert_eq!(on, vec![INFRAVISION, REGEN, SLAM, INSPECT, OPEN]);
        init_innates(&mut p, 128, 7);
        let on: Vec<usize> = (0..25).filter(|&i| p[i] == INNATE_ENABLED).collect();
        assert_eq!(
            on,
            vec![AWARENESS, INFRAVISION, REGEN, SURPRISE, INSPECT, OPEN]
        );
    }

    #[test]
    fn unlisted_race_and_late_races() {
        let mut p = [0u32; 25];
        init_innates(&mut p, 75, 1); // default branch: infravision
        assert_eq!(p[INFRAVISION], INNATE_ENABLED);
        init_innates(&mut p, 367, 1); // Skeleton2: ultravision, then the default branch adds infravision
        assert_eq!((p[ULTRA_VISION], p[INFRAVISION]), (0, 0));
        init_innates(&mut p, 330, 1); // Froglok2: ultravision only
        assert_eq!((p[ULTRA_VISION], p[INFRAVISION]), (0, INNATE_DISABLED));
    }
}
