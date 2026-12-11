//! B7 of docs/bots-mercs-plan.md: a magician bot and its pet (`Bot::MakePet`, `BotCastPet` botspellsai.cpp, the pet
//! hate of attack.cpp:3255, `^release` bot_release.cpp, `^botsummon` bot_bot.cpp:1439). The owner's group row holds
//! the magician, the owner zones to zone 3 (a zone point row, as `bot_zoned.rs`) where the scenario put a training
//! dummy (an NPC with a lot of hit points that does no damage and does not aggro). The bot summons its pet by itself;
//! the owner targets the dummy and says `^attack`: the pet's damage shows on the dummy; `^release` is
//! answered (the dummy hits back at whoever hits it, so the pet's fight does not end with it); `^botsummon` brings the
//! pet to the owner; a camp and a spawn again bring back the pet, and so does zoning with the owner;
//! `^petsettype` reclaims the pet
//! and the magician summons a new one, `^petgetlost` lets it go. Only what the client sees is asserted. In this crate "bot" is the test
//! client: the EQEmu bot is Botmage. Skips without EQEMU_SERVER_DIR.

#[allow(dead_code, unused_imports)]
use crate::common;

use std::collections::BTreeSet;
use std::time::Duration;

use common::*;
use mysql_async::prelude::Queryable;

#[test]
fn a_magician_bot_summons_its_pet_and_the_pet_fights_and_follows() {
    let mut tweaks = eq_db_repos::bot_scratch::statements("{p}");
    tweaks.push(
        "REPLACE INTO {p}rule_values (ruleset_id, rule_name, rule_value) VALUES (1, 'Bots:Enabled', 'true')"
            .to_string(),
    );
    tweaks.push("UPDATE {p}bot_create_combinations SET classes = 65535".to_string());
    tweaks.push(
        "INSERT INTO {p}zone_points (zone, number, y, x, z, heading, target_zone_id, target_x, target_y, target_z, target_heading, client_version_mask) \
         SELECT '{short}', 90, y, x, z, 0, 3, 10, 10, 3, 0, 4294967295 FROM {p}start_zones WHERE zone_id = {zid} LIMIT 1"
            .to_string(),
    );
    // the pet spells of a magician (SE_SummonPet) and what they summon: the pets table and the pets' NPC types
    tweaks.push(
        // and Reclaim Energy (Bots:ReclaimEnergySpellID, 331) that `^petsettype` casts on a pet that is out
        "INSERT IGNORE INTO {p}spells_new SELECT * FROM spells_new WHERE (effectid1 = 33 AND classes13 <= 20) OR id = 331"
            .to_string(),
    );
    tweaks.push(
        "INSERT IGNORE INTO {p}npc_types SELECT * FROM npc_types WHERE id IN (SELECT npcID FROM pets)"
            .to_string(),
    );
    tweaks.push("UPDATE {p}npc_types SET hp = 400, mindmg = 5, maxdmg = 10 WHERE id IN (SELECT npcID FROM {p}pets)".to_string());
    // the magician's spell list (3013 as `generate_base_stats` names it): the pet spells
    tweaks.push(
        "INSERT INTO {p}npc_spells (id, name, parent_list) VALUES (3013, 'Magician', 0)"
            .to_string(),
    );
    tweaks.push(
        "INSERT INTO {p}bot_spells_entries (npc_spells_id, spell_id, type, minlevel, maxlevel, manacost, recast_delay, priority) \
         SELECT 3013, id, 5, classes13, 255, -1, -1, 1 FROM spells_new WHERE effectid1 = 33 AND classes13 <= 20"
            .to_string(),
    );
    // and a zone point back from zone 3 to the start zone
    tweaks.push(
        "INSERT INTO {p}zone_points (zone, number, y, x, z, heading, target_zone_id, target_x, target_y, target_z, target_heading, client_version_mask) \
         SELECT short_name, 91, 10, 10, 3, 0, {zid}, 10, 10, 3, 0, 4294967295 FROM {p}zone WHERE zoneidnumber = 3 AND version = 0 LIMIT 1"
            .to_string(),
    );
    // the dummy of zone 3: many hit points, no damage, no aggro radius
    tweaks.push(
        "INSERT INTO {p}npc_types (id, name, level, race, class, hp, gender, bodytype, mindmg, maxdmg, aggroradius, assistradius) \
         VALUES (1900070, 'Dummy_Pet', 1, 1, 1, 100000, 0, 1, 0, 0, 0, 0)"
            .to_string(),
    );
    tweaks
        .push("INSERT INTO {p}spawngroup (id, name) VALUES (1900070, 'botpet1900070')".to_string());
    tweaks.push(
        "INSERT INTO {p}spawnentry (spawngroupID, npcID, chance) VALUES (1900070, 1900070, 100)"
            .to_string(),
    );
    tweaks.push(
        "INSERT INTO {p}spawn2 (id, spawngroupID, zone, version, x, y, z, heading, respawntime, variance) \
         SELECT 1900070, 1900070, short_name, 0, 40, 10, 3, 0, 600, 0 FROM {p}zone WHERE zoneidnumber = 3 AND version = 0 LIMIT 1"
            .to_string(),
    );
    run_with(tweaks, |st| async move {
        if st.zid == 3 {
            eq_bot::skip("start zone 3 is the zone the owner zones to");
            return;
        }
        let mut owner = st.new_character("petowner", "Petowner").await;
        st.enter(&mut owner, "Petowner").await;
        owner.say("^create Botmage 13 1 male");
        owner
            .wait_until(
                |m| {
                    m.texts
                        .iter()
                        .any(|t| t.contains("Bot Created | Name: Botmage"))
                },
                Duration::from_secs(10),
            )
            .await
            .expect("the bot is created");
        let mut c = st.conn().await;
        let p = st.prefix.clone();
        let cid: u32 = c
            .query_first(format!(
                "SELECT id FROM {p}character_data WHERE name = 'Petowner'"
            ))
            .await
            .unwrap()
            .unwrap();
        let bot_id: u32 = c
            .query_first(format!(
                "SELECT bot_id FROM {p}bot_data WHERE name = 'Botmage'"
            ))
            .await
            .unwrap()
            .unwrap();
        // a level of the pet spells and mana for them
        c.query_drop(format!(
            "UPDATE {p}bot_data SET level = 20, mana = 2000 WHERE bot_id = {bot_id}"
        ))
        .await
        .unwrap();
        c.query_drop(format!(
            "REPLACE INTO {p}group_leaders (gid, leadername, marknpc, leadershipaa, maintank, assist, puller, mentoree, mentor_percent) \
             VALUES (902, 'Petowner', '', '', '', '', '', '', 0)"
        ))
        .await
        .unwrap();
        c.query_drop(format!(
            "REPLACE INTO {p}group_id (group_id, name, character_id, bot_id, merc_id) VALUES \
             (902, 'Petowner', {cid}, 0, 0), (902, 'Botmage', 0, {bot_id}, 0)"
        ))
        .await
        .unwrap();

        owner.zone_to(3, 0);
        owner
            .wait_until(
                |m| m.me.zone_id == 3 && m.zoned_in(),
                Duration::from_secs(30),
            )
            .await
            .expect("the owner zoned");
        owner
            .wait_until(
                |m| {
                    m.spawns
                        .values()
                        .any(|s| s.info.name.starts_with("Botmage"))
                },
                Duration::from_secs(15),
            )
            .await
            .expect("the bot zoned in with its owner");
        owner
            .wait_until(
                |m| m.spawns.values().any(|s| s.info.name.contains("Dummy")),
                Duration::from_secs(15),
            )
            .await
            .expect("the dummy spawned");
        let (dummy, bot, before) = owner.with_model(|m| {
            (
                m.spawn_by_name("Dummy_Pet").unwrap().info.id as u16,
                m.spawns
                    .values()
                    .find(|s| s.info.name.starts_with("Botmage"))
                    .unwrap()
                    .info
                    .id as u16,
                m.spawns.keys().copied().collect::<BTreeSet<u16>>(),
            )
        });
        // the magician casts its pet spell by itself (BotCastPet): a spawn that was not there appears
        owner
            .wait_until(
                move |m| m.spawns.keys().any(|id| !before.contains(id)),
                Duration::from_secs(60),
            )
            .await
            .unwrap_or_else(|e| {
                panic!(
                    "the magician summoned a pet: {e:?} {:?}",
                    owner.with_model(|m| (
                        m.texts.clone(),
                        m.spawns
                            .values()
                            .map(|s| (s.info.id, s.info.name.clone()))
                            .collect::<Vec<_>>()
                    ))
                )
            });
        // the newest spawn that is neither the dummy nor the bot, and it is what a pet spell summons: an NPC of the
        // race of one of the NPC types of the pets table
        let races: Vec<u32> = c
            .query(format!(
                "SELECT DISTINCT race FROM {p}npc_types WHERE id IN (SELECT npcID FROM {p}pets)"
            ))
            .await
            .unwrap();
        let pet = owner.with_model(|m| {
            m.spawns
                .values()
                .filter(|s| s.info.id as u16 != dummy && s.info.id as u16 != bot)
                .max_by_key(|s| s.info.id)
                .map(|s| (s.info.id as u16, s.info.is_npc, s.info.race))
                .unwrap()
        });
        assert!(
            pet.1 && races.contains(&pet.2),
            "the new spawn is a pet: {pet:?} {races:?}"
        );
        let pet = pet.0;
        assert_ne!(pet, bot);

        // a camp saves the pet and takes it away with the bot (`Bot::SavePet`, depop); the next spawn makes the pet
        // again at once, from its saved row (`Bot::LoadPet`), not by a cast of the AI that takes a while
        owner.say("^camp spawned");
        owner
            .wait_until(
                move |m| !m.spawns.contains_key(&bot) && !m.spawns.contains_key(&pet),
                Duration::from_secs(15),
            )
            .await
            .unwrap_or_else(|e| {
                panic!(
                    "the camp took the bot and its pet away: {e:?} {:?}",
                    owner.with_model(|m| m.texts.iter().rev().take(6).cloned().collect::<Vec<_>>())
                )
            });
        let rows: Vec<u32> = c
            .query(format!(
                "SELECT pets_index FROM {p}bot_pets WHERE bot_id = {bot_id}"
            ))
            .await
            .unwrap();
        assert_eq!(rows.len(), 1, "the pet is saved");
        let spawned_at = std::time::Instant::now();
        owner.say("^spawn Botmage");
        owner
            .wait_until(
                |m| {
                    m.spawns
                        .values()
                        .any(|s| s.info.name.starts_with("Botmage") && !s.info.is_npc)
                        && m.spawns
                            .values()
                            .any(|s| s.info.name.starts_with("Botmage`s_pet"))
                },
                Duration::from_secs(20),
            )
            .await
            .expect("the pet came back with the bot");
        // the AI's own cast took about 10 s the first time; a pet loaded from its row is there within moments
        assert!(
            spawned_at.elapsed() < Duration::from_secs(4),
            "the pet was loaded, not cast anew: {:?}",
            spawned_at.elapsed()
        );
        let (bot, pet) = owner.with_model(|m| {
            (
                m.spawns
                    .values()
                    .find(|s| s.info.name.starts_with("Botmage") && !s.info.is_npc)
                    .unwrap()
                    .info
                    .id as u16,
                m.spawns
                    .values()
                    .find(|s| s.info.name.starts_with("Botmage`s_pet"))
                    .unwrap()
                    .info
                    .id as u16,
            )
        });

        // `^petsettype` (bot_pet.cpp): `current` says what the magician summons, a kind sets it
        owner.target_id(bot);
        let said = |line: &'static str| {
            let owner = &owner;
            async move {
                let heard = owner.with_model(|m| m.texts.len());
                owner.say(line);
                owner
                    .wait_until(
                        move |m| {
                            m.texts[heard..]
                                .iter()
                                .any(|t| t.contains("currently summoning"))
                        },
                        Duration::from_secs(10),
                    )
                    .await
                    .expect("the magician says what it summons");
                owner.with_model(|m| {
                    m.texts[heard..]
                        .iter()
                        .find(|t| t.contains("currently summoning"))
                        .cloned()
                        .unwrap()
                })
            }
        };
        assert_eq!(
            said("^petsettype current").await,
            "Botmage says, 'I'm currently summoning auto pets.'"
        );
        // a kind with a pet out: the magician reclaims the pet (Reclaim Energy) and summons a new one of that kind
        let old_pet = pet;
        let heard = owner.with_model(|m| m.texts.len());
        owner.say("^petsettype water");
        owner
            .wait_until(
                move |m| {
                    m.texts[heard..]
                        .iter()
                        .any(|t| t == "Botmage says, 'I will now summon water pets.'")
                        && !m.spawns.contains_key(&old_pet)
                },
                Duration::from_secs(15),
            )
            .await
            .unwrap_or_else(|e| {
                panic!(
                    "the old pet is gone: {e:?} {:?}",
                    owner.with_model(|m| m.texts.iter().rev().take(4).cloned().collect::<Vec<_>>())
                )
            });
        assert_eq!(
            said("^petsettype current").await,
            "Botmage says, 'I'm currently summoning water pets.'"
        );
        owner
            .wait_until(
                move |m| {
                    m.spawns.values().any(|s| {
                        s.info.name.starts_with("Botmage`s_pet") && s.info.id as u16 != old_pet
                    })
                },
                Duration::from_secs(60),
            )
            .await
            .unwrap_or_else(|e| {
                panic!(
                    "the magician summons a new pet: {e:?} {:?}",
                    owner.with_model(|m| (
                        m.texts.iter().rev().take(6).cloned().collect::<Vec<_>>(),
                        m.spawns
                            .values()
                            .map(|s| (s.info.id, s.info.name.clone()))
                            .collect::<Vec<_>>()
                    ))
                )
            });
        let pet = owner.with_model(|m| {
            m.spawns
                .values()
                .find(|s| s.info.name.starts_with("Botmage`s_pet"))
                .unwrap()
                .info
                .id as u16
        });

        // `^petgetlost` lets the pet go: it leaves the zone and the saved rows are deleted (`DeletePetStats` and the
        // others)
        let heard = owner.with_model(|m| m.texts.len());
        owner.say("^petgetlost");
        owner
            .wait_until(
                move |m| {
                    m.texts[heard..]
                        .iter()
                        .any(|t| t == "1 of your bots released their summoned pet")
                        && !m.spawns.contains_key(&pet)
                },
                Duration::from_secs(10),
            )
            .await
            .unwrap_or_else(|e| {
                panic!(
                    "the pet is let go: {e:?} {:?}",
                    owner.with_model(|m| m.texts.iter().rev().take(4).cloned().collect::<Vec<_>>())
                )
            });
        let rows: Vec<u32> = c
            .query(format!(
                "SELECT pets_index FROM {p}bot_pets WHERE bot_id = {bot_id}"
            ))
            .await
            .unwrap();
        assert!(rows.is_empty(), "the saved pet is deleted: {rows:?}");

        // the water magician summons again, and that pet is the one that fights below
        owner
            .wait_until(
                |m| {
                    m.spawns
                        .values()
                        .any(|s| s.info.name.starts_with("Botmage`s_pet"))
                },
                Duration::from_secs(60),
            )
            .await
            .expect("the magician summons a pet again");
        let pet = owner.with_model(|m| {
            m.spawns
                .values()
                .find(|s| s.info.name.starts_with("Botmage`s_pet"))
                .unwrap()
                .info
                .id as u16
        });

        // the owner has the group attack the dummy: the pet joins the bot's fight and its swings show
        owner.target_id(dummy);
        owner.say("^attack");
        owner
            .wait_until(
                move |m| {
                    // a hit (damage above 0) of the pet's entity on the dummy
                    m.damage_seen
                        .iter()
                        .any(|&(t, s, _, d)| t == dummy && s == pet && d > 0)
                },
                Duration::from_secs(60),
            )
            .await
            .unwrap_or_else(|e| {
                panic!(
                    "the pet hit the dummy: {e:?} {:?}",
                    owner.with_model(|m| (m.texts.clone(), m.damage_seen.clone()))
                )
            });

        // `^release` makes the bot and its pet forget the fight
        owner.target_id(bot);
        let heard = owner.with_model(|m| m.texts.len());
        owner.say("^release");
        // bot_release.cpp:46, the one line the command answers with, after the command was said
        owner
            .wait_until(
                move |m| {
                    m.texts[heard..]
                        .iter()
                        .any(|t| t == "1 of your bots is released.")
                },
                Duration::from_secs(10),
            )
            .await
            .expect("released");

        // `^botsummon` brings the bot and its pet to the owner: the owner has walked far from where they fought, so only the teleport brings them at once (the run of a follower takes
        // longer than the 1.5 s allowed)
        let z = owner.with_model(|m| m.me.z);
        owner
            .move_to_and_wait(-120.0, 10.0, z, Duration::from_secs(30))
            .await
            .expect("the owner walked away");
        let heard = owner.with_model(|m| m.texts.len());
        owner.say("^botsummon spawned");
        owner
            .wait_until(
                move |m| {
                    m.texts[heard..]
                        .iter()
                        .any(|t| t == "Summoned Botmage to you.")
                },
                Duration::from_secs(10),
            )
            .await
            .expect("summoned");
        // both are at the owner at once (the teleport), before the pet can walk back to the dummy
        owner
            .wait_until(
                move |m| {
                    let d = |id: u16| {
                        m.spawns.get(&id).map_or(f32::MAX, |s| {
                            ((s.info.x - m.me.x).powi(2) + (s.info.y - m.me.y).powi(2)).sqrt()
                        })
                    };
                    d(bot) < 15.0 && d(pet) < 15.0
                },
                Duration::from_millis(1500),
            )
            .await
            .unwrap_or_else(|e| {
                panic!(
                    "the bot and its pet are at the owner: {e:?} {:?}",
                    owner.with_model(|m| (
                        (m.me.x, m.me.y),
                        m.spawns.get(&bot).map(|s| (s.info.x, s.info.y)),
                        m.spawns.get(&pet).map(|s| (s.info.x, s.info.y))
                    ))
                )
            });

        // zoning: the bot goes with its owner (it is in its group) and takes its pet along: `Bot::Zone` saves the pet,
        // the new zone loads it again at once, where the AI would take about 10 s to cast one
        owner.zone_to(st.zid as u16, 0);
        owner
            .wait_until(
                move |m| m.me.zone_id == st.zid as u16 && m.zoned_in(),
                Duration::from_secs(30),
            )
            .await
            .expect("the owner zoned back");
        let arrived = std::time::Instant::now();
        owner
            .wait_until(
                |m| {
                    m.spawns
                        .values()
                        .any(|s| s.info.name.starts_with("Botmage") && !s.info.is_npc)
                        && m.spawns
                            .values()
                            .any(|s| s.info.name.starts_with("Botmage`s_pet"))
                },
                Duration::from_secs(20),
            )
            .await
            .expect("the bot and its pet zoned in with the owner");
        assert!(
            arrived.elapsed() < Duration::from_secs(6),
            "the pet was loaded, not cast anew: {:?}",
            arrived.elapsed()
        );
    });
}
