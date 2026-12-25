//! `NPC::Death`'s corpse and its loot rights (attack.cpp:2549, 2780-2850): a client's pet kills an NPC and the NPC
//! leaves a corpse the client may loot (the pet's owner is made the killer, `AllowPlayerLoot`), and another player may
//! not (`Corpse::CanPlayerLoot`: a corpse with looters named is closed to the rest). The owner is a GM account that
//! turns the GM flag off after `#makepet` (the flag lets a GM loot anything). Only what the client sees is asserted:
//! the loot response of OP_MoneyOnCorpse. Skips without EQEMU_SERVER_DIR.

#[allow(dead_code, unused_imports)]
use crate::common;

use std::time::Duration;

use common::*;

#[test]
fn a_clients_pet_kills_an_npc_and_only_the_owner_may_loot_the_corpse() {
    let tweaks = vec![
        "INSERT INTO {p}pets (type, petpower, npcID, temp, petcontrol, petnaming, monsterflag, equipmentset) \
         VALUES ('Pet_Gate', 0, 1900081, 0, 2, 0, 0, -1)"
            .to_string(),
        // the pet: strong enough to kill the victim in a few swings
        "INSERT INTO {p}npc_types (id, name, level, race, class, hp, gender, bodytype, mindmg, maxdmg, aggroradius, assistradius) \
         VALUES (1900081, 'Pet_Gate_Npc', 30, 1, 1, 5000, 0, 1, 80, 120, 0, 0)"
            .to_string(),
        // the victim: a few hit points, no damage, no aggro
        "INSERT INTO {p}npc_types (id, name, level, race, class, hp, gender, bodytype, mindmg, maxdmg, aggroradius, assistradius) \
         VALUES (1900082, 'Victim_Gate', 1, 1, 1, 20, 0, 1, 0, 0, 0, 0)"
            .to_string(),
        "INSERT INTO {p}spawngroup (id, name) VALUES (1900082, 'gate1900082')".to_string(),
        "INSERT INTO {p}spawnentry (spawngroupID, npcID, chance) VALUES (1900082, 1900082, 100)"
            .to_string(),
        "INSERT INTO {p}spawn2 (id, spawngroupID, zone, version, x, y, z, heading, respawntime, variance) \
         SELECT 1900082, 1900082, '{short}', 0, x + 3, y, z, 0, 600, 0 FROM {p}start_zones WHERE zone_id = {zid} LIMIT 1"
            .to_string(),
    ];
    run_with(tweaks, |st| async move {
        let mut owner = st.new_gm("gateowner", "Gateowner").await;
        st.enter(&mut owner, "Gateowner").await;
        let mut other = st.new_character("gateother", "Gateother").await;
        st.enter(&mut other, "Gateother").await;
        owner
            .wait_until(
                |m| m.spawns.values().any(|s| s.info.name.contains("Victim")),
                Duration::from_secs(15),
            )
            .await
            .expect("the victim spawns");
        let victim = owner
            .with_model(|m| {
                m.spawns
                    .values()
                    .find(|s| s.info.is_npc && s.info.name.contains("Victim"))
                    .map(|s| s.info.id)
            })
            .unwrap();
        // the owner's pet, then the owner is no GM for the loot (the command status stays)
        owner.say("#makepet Pet_Gate");
        owner
            .wait_until(
                |m| m.spawns.values().any(|s| s.info.name.contains("s_pet")),
                Duration::from_secs(10),
            )
            .await
            .expect("the pet");
        owner.say("#gm off");
        eq_bot::time::sleep(Duration::from_millis(500)).await;
        owner.target_id(victim as u16);
        // PET_ATTACK
        owner.pet_command(2, victim);
        owner
            .wait_until(
                |m| m.dead.contains_key(&(victim as u16)),
                Duration::from_secs(40),
            )
            .await
            .expect("the pet kills the victim");
        eq_bot::time::sleep(Duration::from_millis(500)).await;
        // the other player is turned away, the owner is let in
        other.loot_request(victim);
        other
            .wait_until(|m| !m.loot_responses.is_empty(), Duration::from_secs(5))
            .await
            .expect("the other player is answered");
        assert_eq!(
            other.with_model(|m| m.loot_responses.last().copied()),
            Some(2),
            "NOT_AT_THIS_TIME for a player the pet's owner did not name"
        );
        owner.loot_request(victim);
        owner
            .wait_until(|m| !m.loot_responses.is_empty(), Duration::from_secs(5))
            .await
            .expect("the owner is answered");
        // 1 (normal) or 6 (loot all, an empty corpse): the owner is let in
        let answer = owner.with_model(|m| m.loot_responses.last().copied());
        assert!(
            matches!(answer, Some(1 | 6)),
            "the owner of the pet may loot: {answer:?}"
        );
        owner.camp(Duration::from_millis(500)).await.expect("camp");
        other.camp(Duration::from_millis(500)).await.expect("camp");
    });
}
