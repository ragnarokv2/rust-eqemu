//! Names of the skill and language ids as `EQ::skills::GetSkillTypeMap` and `EQ::constants::GetLanguageMap`
//! (upstream 1d9cb5c) give them, for the GM commands.

/// The ids are `EQ::skills::SkillType` (common/skills.h): 0 to 77 without a gap.
pub const SKILL_NAMES: &[(u8, &str)] = &[
    (0, "1H Blunt"),
    (1, "1H Slashing"),
    (2, "2H Blunt"),
    (3, "2H Slashing"),
    (4, "Abjuration"),
    (5, "Alteration"),
    (6, "Apply Poison"),
    (7, "Archery"),
    (8, "Backstab"),
    (9, "Bind Wound"),
    (10, "Bash"),
    (11, "Block"),
    (12, "Brass Instruments"),
    (13, "Channeling"),
    (14, "Conjuration"),
    (15, "Defense"),
    (16, "Disarm"),
    (17, "Disarm Traps"),
    (18, "Divination"),
    (19, "Dodge"),
    (20, "Double Attack"),
    (21, "Dragon Punch"),
    (22, "Dual Wield"),
    (23, "Eagle Strike"),
    (24, "Evocation"),
    (25, "Feign Death"),
    (26, "Flying Kick"),
    (27, "Forage"),
    (28, "Hand to Hand"),
    (29, "Hide"),
    (30, "Kick"),
    (31, "Meditate"),
    (32, "Mend"),
    (33, "Offense"),
    (34, "Parry"),
    (35, "Pick Lock"),
    (36, "1H Piercing"),
    (37, "Riposte"),
    (38, "Round Kick"),
    (39, "Safe Fall"),
    (40, "Sense Heading"),
    (41, "Singing"),
    (42, "Sneak"),
    (43, "Specialize Abjuration"),
    (44, "Specialize Alteration"),
    (45, "Specialize Conjuration"),
    (46, "Specialize Divination"),
    (47, "Specialize Evocation"),
    (48, "Pick Pockets"),
    (49, "Stringed Instruments"),
    (50, "Swimming"),
    (51, "Throwing"),
    (52, "Tiger Claw"),
    (53, "Tracking"),
    (54, "Wind Instruments"),
    (55, "Fishing"),
    (56, "Make Poison"),
    (57, "Tinkering"),
    (58, "Research"),
    (59, "Alchemy"),
    (60, "Baking"),
    (61, "Tailoring"),
    (62, "Sense Traps"),
    (63, "Blacksmithing"),
    (64, "Fletching"),
    (65, "Brewing"),
    (66, "Alcohol Tolerance"),
    (67, "Begging"),
    (68, "Jewelry Making"),
    (69, "Pottery"),
    (70, "Percussion Instruments"),
    (71, "Intimidation"),
    (72, "Berserking"),
    (73, "Taunt"),
    (74, "Frenzy"),
    (75, "Remove Traps"),
    (76, "Triple Attack"),
    (77, "2H Piercing"),
];

/// A `const SKILL_<NAME>` anywhere in this crate carries the id `SKILL_NAMES` gives that name: a wrong id
/// reads and trains another skill (Disarm Traps stood at 37, Riposte, and Swimming at 52, Tiger Claw).
#[cfg(test)]
mod skill_id_guard {
    fn norm(s: &str) -> String {
        s.chars()
            .filter(char::is_ascii_alphanumeric)
            .map(|c| c.to_ascii_lowercase())
            .collect()
    }

    #[test]
    fn every_skill_constant_of_the_crate_has_its_upstream_id() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let mut checked = 0;
        let mut wrong = Vec::new();
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.extension().is_none_or(|e| e != "rs") {
                continue;
            }
            let text = String::from_utf8_lossy(&std::fs::read(&path).unwrap()).into_owned();
            for (n, line) in text.lines().enumerate() {
                let Some(at) = line.find("const SKILL_") else {
                    continue;
                };
                let rest = &line[at + "const SKILL_".len()..];
                let Some((name, tail)) = rest.split_once(':') else {
                    continue;
                };
                let Some(value) = tail
                    .split_once('=')
                    .and_then(|(_, v)| v.trim().trim_end_matches(';').parse::<u8>().ok())
                else {
                    continue;
                };
                // "Specialize Abjuration" is SKILL_SPECIALIZE_ABJURE upstream
                let name = norm(name).replace("abjure", "abjuration");
                let Some((id, _)) = super::SKILL_NAMES.iter().find(|(_, s)| norm(s) == name) else {
                    continue;
                };
                checked += 1;
                if *id != value {
                    wrong.push(format!("{}:{}: {}", path.display(), n + 1, line.trim()));
                }
            }
        }
        assert!(checked >= 40, "the scan found {checked} constants");
        assert!(wrong.is_empty(), "wrong skill ids:\n{}", wrong.join("\n"));
    }
}

pub const LANGUAGE_NAMES: &[&str] = &[
    "Common Tongue",
    "Barbarian",
    "Erudian",
    "Elvish",
    "Dark Elvish",
    "Dwarvish",
    "Troll",
    "Ogre",
    "Gnomish",
    "Halfling",
    "Thieves Cant",
    "Old Erudian",
    "Elder Elvish",
    "Froglok",
    "Goblin",
    "Gnoll",
    "Combine Tongue",
    "Elder Teir'Dal",
    "Lizardman",
    "Orcish",
    "Faerie",
    "Dragon",
    "Elder Dragon",
    "Dark Speech",
    "Vah Shir",
    "Alaran",
    "Hadal",
    "Unknown",
];

/// EQ::constants::GetFlyModeMap
pub const FLYMODE_NAMES: &[&str] = &[
    "Ground",
    "Flying",
    "Levitating",
    "Water",
    "Floating",
    "Levitating While Running",
];

/// `body_type_names` of common/bodytypes.h
pub const BODY_TYPE_NAMES: &[(u32, &str)] = &[
    (1, "Humanoid"),
    (2, "Lycanthrope"),
    (3, "Undead"),
    (4, "Giant"),
    (5, "Construct"),
    (6, "Extraplanar"),
    (7, "Magical"),
    (8, "Summoned Undead"),
    (9, "Raid Giant"),
    (10, "Raid Coldain"),
    (11, "Untargetable"),
    (12, "Vampire"),
    (13, "Aten Ha Ra"),
    (14, "Greater Akheva"),
    (15, "Khati Sha"),
    (16, "Seru"),
    (17, "Grieg Veneficus"),
    (18, "Draz Nurakk"),
    (19, "Zek"),
    (20, "Luggald"),
    (21, "Animal"),
    (22, "Insect"),
    (23, "Monster"),
    (24, "Summoned"),
    (25, "Plant"),
    (26, "Dragon"),
    (27, "Summoned 2"),
    (28, "Summoned 3"),
    (29, "Dragon 2"),
    (30, "Velious Dragon"),
    (31, "Familiar"),
    (32, "Dragon 3"),
    (33, "Boxes"),
    (34, "Muramite"),
    (60, "Untargetable 2"),
    (63, "Swarm Pet"),
    (64, "Monster Summon"),
    (66, "Invisible Man"),
    (67, "Special"),
];

#[cfg(test)]
mod tests {
    use super::SKILL_NAMES;

    // Dragon Punch stood at 22 and every later skill one too high (Tracking at 54): `#set skill_all`,
    // `#find skill` and the skill-up event named and set the wrong skills and never reached skill 21.
    #[test]
    fn the_skill_ids_are_those_of_skills_h() {
        assert_eq!(SKILL_NAMES.len(), 78);
        for (i, (id, _)) in SKILL_NAMES.iter().enumerate() {
            assert_eq!(usize::from(*id), i);
        }
        let id = |name: &str| SKILL_NAMES.iter().find(|(_, n)| *n == name).unwrap().0;
        assert_eq!(
            (
                id("Double Attack"),
                id("Dragon Punch"),
                id("Tracking"),
                id("Frenzy"),
                id("2H Piercing")
            ),
            (20, 21, 53, 74, 77)
        );
    }
}
