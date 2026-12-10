//! `namespace RaceAppearance` (common/races.cpp:1519-1990): which hair, face, beard, eye, tattoo and the like values a
//! race and gender may have. Generated from the C++ switch tables; `use_luclin` is true for every caller here.

/// `GetRaceGenderMask(race_id, gender_id)`
const fn mask(race: u16, gender: u8) -> u32 {
    ((race as u32) << 8) | gender as u32
}

const HUMAN_MALE: u32 = mask(1, 0);
const HUMAN_FEMALE: u32 = mask(1, 1);
const BARBARIAN_MALE: u32 = mask(2, 0);
const BARBARIAN_FEMALE: u32 = mask(2, 1);
const ERUDITE_MALE: u32 = mask(3, 0);
const ERUDITE_FEMALE: u32 = mask(3, 1);
const WOOD_ELF_MALE: u32 = mask(4, 0);
const WOOD_ELF_FEMALE: u32 = mask(4, 1);
const HIGH_ELF_MALE: u32 = mask(5, 0);
const HIGH_ELF_FEMALE: u32 = mask(5, 1);
const DARK_ELF_MALE: u32 = mask(6, 0);
const DARK_ELF_FEMALE: u32 = mask(6, 1);
const HALF_ELF_MALE: u32 = mask(7, 0);
const HALF_ELF_FEMALE: u32 = mask(7, 1);
const DWARF_MALE: u32 = mask(8, 0);
const DWARF_FEMALE: u32 = mask(8, 1);
const TROLL_MALE: u32 = mask(9, 0);
const TROLL_FEMALE: u32 = mask(9, 1);
const OGRE_MALE: u32 = mask(10, 0);
const OGRE_FEMALE: u32 = mask(10, 1);
const HALFLING_MALE: u32 = mask(11, 0);
const HALFLING_FEMALE: u32 = mask(11, 1);
const GNOME_MALE: u32 = mask(12, 0);
const GNOME_FEMALE: u32 = mask(12, 1);
const IKSAR_MALE: u32 = mask(128, 0);
const IKSAR_FEMALE: u32 = mask(128, 1);
const VAH_SHIR_MALE: u32 = mask(130, 0);
const VAH_SHIR_FEMALE: u32 = mask(130, 1);
const FROGLOK_MALE: u32 = mask(330, 0);
const FROGLOK_FEMALE: u32 = mask(330, 1);
const DRAKKIN_MALE: u32 = mask(522, 0);
const DRAKKIN_FEMALE: u32 = mask(522, 1);

/// `RaceAppearance::IsValidBeard` (the maximum of the type is always valid)
pub fn is_valid_beard(race: u16, gender: u8, v: u8) -> bool {
    if v == u8::MAX {
        return true;
    }
    match mask(race, gender) {
        DWARF_FEMALE => v <= 1,
        HIGH_ELF_MALE | DARK_ELF_MALE | HALF_ELF_MALE | DRAKKIN_FEMALE => v <= 3,
        HUMAN_MALE | BARBARIAN_MALE | ERUDITE_MALE | DWARF_MALE | HALFLING_MALE | GNOME_MALE => {
            v <= 5
        }
        DRAKKIN_MALE => v <= 11,
        _ => false,
    }
}

/// `RaceAppearance::IsValidBeardColor` (the maximum of the type is always valid)
pub fn is_valid_beard_color(race: u16, gender: u8, v: u8) -> bool {
    if v == u8::MAX {
        return true;
    }
    match mask(race, gender) {
        GNOME_MALE => v <= 24,
        HUMAN_MALE | BARBARIAN_MALE | ERUDITE_MALE | HALF_ELF_MALE | DWARF_MALE | DWARF_FEMALE
        | HALFLING_MALE => v <= 19,
        DARK_ELF_MALE => (13..=18).contains(&v),
        HIGH_ELF_MALE => v <= 14,
        FROGLOK_MALE | FROGLOK_FEMALE | DRAKKIN_MALE | DRAKKIN_FEMALE => v <= 3,
        _ => false,
    }
}

/// `RaceAppearance::IsValidDetail` (the maximum of the type is always valid)
pub fn is_valid_detail(race: u16, gender: u8, v: u32) -> bool {
    if v == u32::MAX {
        return true;
    }
    match mask(race, gender) {
        DRAKKIN_MALE | DRAKKIN_FEMALE => v <= 7,
        _ => false,
    }
}

/// `RaceAppearance::IsValidEyeColor` (the maximum of the type is always valid)
pub fn is_valid_eye_color(race: u16, gender: u8, v: u8) -> bool {
    if v == u8::MAX {
        return true;
    }
    match mask(race, gender) {
        HUMAN_MALE | HUMAN_FEMALE | BARBARIAN_MALE | BARBARIAN_FEMALE | ERUDITE_MALE
        | ERUDITE_FEMALE | WOOD_ELF_MALE | WOOD_ELF_FEMALE | HIGH_ELF_MALE | HIGH_ELF_FEMALE
        | DARK_ELF_MALE | DARK_ELF_FEMALE | HALF_ELF_MALE | HALF_ELF_FEMALE | DWARF_MALE
        | DWARF_FEMALE | OGRE_MALE | OGRE_FEMALE | HALFLING_MALE | HALFLING_FEMALE | GNOME_MALE
        | GNOME_FEMALE | IKSAR_MALE | IKSAR_FEMALE | VAH_SHIR_MALE | VAH_SHIR_FEMALE => v <= 9,
        TROLL_MALE | TROLL_FEMALE => v <= 10,
        FROGLOK_MALE | FROGLOK_FEMALE | DRAKKIN_MALE | DRAKKIN_FEMALE => v <= 11,
        _ => false,
    }
}

/// `RaceAppearance::IsValidFace` (the maximum of the type is always valid)
pub fn is_valid_face(race: u16, gender: u8, v: u8) -> bool {
    if v == u8::MAX {
        return true;
    }
    match mask(race, gender) {
        DRAKKIN_MALE | DRAKKIN_FEMALE => v <= 6,
        HUMAN_MALE | HUMAN_FEMALE | BARBARIAN_MALE | BARBARIAN_FEMALE | ERUDITE_MALE
        | ERUDITE_FEMALE | WOOD_ELF_MALE | WOOD_ELF_FEMALE | HIGH_ELF_MALE | HIGH_ELF_FEMALE
        | DARK_ELF_MALE | DARK_ELF_FEMALE | HALF_ELF_MALE | HALF_ELF_FEMALE | DWARF_MALE
        | DWARF_FEMALE | TROLL_MALE | TROLL_FEMALE | OGRE_MALE | OGRE_FEMALE | HALFLING_MALE
        | HALFLING_FEMALE | GNOME_MALE | GNOME_FEMALE | IKSAR_MALE | IKSAR_FEMALE
        | VAH_SHIR_MALE | VAH_SHIR_FEMALE => v <= 7,
        FROGLOK_MALE | FROGLOK_FEMALE => v <= 9,
        _ => false,
    }
}

/// `RaceAppearance::IsValidHair` (the maximum of the type is always valid)
pub fn is_valid_hair(race: u16, gender: u8, v: u8) -> bool {
    if v == u8::MAX {
        return true;
    }
    match mask(race, gender) {
        HUMAN_MALE | HUMAN_FEMALE | BARBARIAN_MALE | BARBARIAN_FEMALE | WOOD_ELF_MALE
        | WOOD_ELF_FEMALE | HIGH_ELF_MALE | HIGH_ELF_FEMALE | DARK_ELF_MALE | DARK_ELF_FEMALE
        | HALF_ELF_MALE | HALF_ELF_FEMALE | DWARF_MALE | DWARF_FEMALE | TROLL_FEMALE
        | OGRE_FEMALE | HALFLING_MALE | HALFLING_FEMALE | GNOME_MALE | GNOME_FEMALE => v <= 3,
        ERUDITE_MALE => v <= 5,
        DRAKKIN_FEMALE => v <= 7,
        ERUDITE_FEMALE | DRAKKIN_MALE => v <= 8,
        _ => false,
    }
}

/// `RaceAppearance::IsValidHairColor` (the maximum of the type is always valid)
pub fn is_valid_hair_color(race: u16, gender: u8, v: u8) -> bool {
    if v == u8::MAX {
        return true;
    }
    match mask(race, gender) {
        GNOME_MALE | GNOME_FEMALE => v <= 24,
        TROLL_FEMALE | OGRE_FEMALE => v <= 23,
        HUMAN_MALE | HUMAN_FEMALE | BARBARIAN_MALE | BARBARIAN_FEMALE | WOOD_ELF_MALE
        | WOOD_ELF_FEMALE | HALF_ELF_MALE | HALF_ELF_FEMALE | DWARF_MALE | DWARF_FEMALE
        | HALFLING_MALE | HALFLING_FEMALE => v <= 19,
        DARK_ELF_MALE | DARK_ELF_FEMALE => (13..=18).contains(&v),
        HIGH_ELF_MALE | HIGH_ELF_FEMALE => v <= 14,
        FROGLOK_MALE | FROGLOK_FEMALE | DRAKKIN_MALE | DRAKKIN_FEMALE => v <= 3,
        _ => false,
    }
}

/// `RaceAppearance::IsValidHeritage` (the maximum of the type is always valid)
pub fn is_valid_heritage(race: u16, gender: u8, v: u32) -> bool {
    if v == u32::MAX {
        return true;
    }
    match mask(race, gender) {
        DRAKKIN_MALE | DRAKKIN_FEMALE => v <= 7,
        _ => false,
    }
}

/// `RaceAppearance::IsValidTattoo` (the maximum of the type is always valid)
pub fn is_valid_tattoo(race: u16, gender: u8, v: u32) -> bool {
    if v == u32::MAX {
        return true;
    }
    match mask(race, gender) {
        DRAKKIN_MALE | DRAKKIN_FEMALE => v <= 7,
        _ => false,
    }
}

/// `RaceAppearance::IsValidWoad` (the maximum of the type is always valid)
pub fn is_valid_woad(race: u16, gender: u8, v: u8) -> bool {
    if v == u8::MAX {
        return true;
    }
    match mask(race, gender) {
        BARBARIAN_MALE | BARBARIAN_FEMALE => v <= 8,
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// common/races.cpp:1519 `IsValidBeard`, :1860 `IsValidHairColor`, :1971 `IsValidWoad`: a few rows of the
    /// tables, and the maximum of the type that is always valid.
    #[test]
    fn the_tables_say_what_each_race_and_gender_may_have() {
        // dwarf women have beards 0-1, dwarf men 0-5, a human woman none
        assert!(is_valid_beard(8, 1, 1) && !is_valid_beard(8, 1, 2));
        assert!(is_valid_beard(8, 0, 5) && !is_valid_beard(8, 0, 6));
        assert!(!is_valid_beard(1, 1, 0) && is_valid_beard(1, 1, u8::MAX));
        // dark elves: hair colors 13-18 only; gnomes 0-24
        assert!(
            is_valid_hair_color(6, 0, 13)
                && !is_valid_hair_color(6, 0, 12)
                && !is_valid_hair_color(6, 1, 19)
        );
        assert!(is_valid_hair_color(12, 1, 24) && !is_valid_hair_color(12, 1, 25));
        // drakkin details, heritage and tattoo 0-7, others none
        assert!(
            is_valid_detail(522, 0, 7) && !is_valid_detail(522, 0, 8) && !is_valid_detail(1, 0, 0)
        );
        assert!(is_valid_heritage(522, 1, 7) && is_valid_tattoo(522, 1, 0));
        // woad: barbarians 0-8; froglok faces to 9
        assert!(is_valid_woad(2, 1, 8) && !is_valid_woad(2, 1, 9) && !is_valid_woad(1, 0, 0));
        assert!(is_valid_face(330, 0, 9) && !is_valid_face(1, 0, 8));
        // Erudite hair: men 0-5, women 0-8
        assert!(is_valid_hair(3, 0, 5) && !is_valid_hair(3, 0, 6) && is_valid_hair(3, 1, 8));
    }
}
