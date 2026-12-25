use crate::gmcmd_rest::tests::{gm, run};
use crate::npc::Npc;
use crate::npc_types::NpcType;

fn npc(race: u16) -> Npc {
    Npc::new(
        std::sync::Arc::new(NpcType {
            npc_id: 77,
            name: "a_bat".into(),
            level: 5,
            race,
            max_hp: 100,
            current_hp: 100,
            ..NpcType::default()
        }),
        0,
        [1.0, 2.0, 3.0, 4.0],
        None,
    )
}

#[tokio::test]
async fn npc_stats_print_in_the_cpp_order() {
    let (mut s, a, _b) = gm();
    assert_eq!(
        run(&mut s, a, "#show npc_stats").await,
        ["You must target an NPC to use this command."]
    );
    let n = s.add_npc(npc(1));
    s.entity.clients.get_mut(&a).unwrap().combat.target = Some(n);
    let r = run(&mut s, a, "#show npc_stats").await;
    assert!(r[0].starts_with("Body | Size:"), "{r:?}");
    assert!(r.iter().any(|l| l.starts_with("Health: 100/100 (100.00%)")));
    assert_eq!(
        r.last().unwrap(),
        &format!("NPC | ID: 77 Entity ID: {n} Name: a bat Level: 5")
    );
    assert_eq!(
        run(&mut s, a, "#show npc_type").await,
        ["Usage: #show npc_type [NPC ID]"]
    );
}

#[tokio::test]
async fn aggro_and_random_features() {
    let (mut s, a, _b) = gm();
    assert_eq!(
        run(&mut s, a, "#show aggro").await,
        ["Usage: #show aggro [Distance] [-v] (-v is verbose Faction Information)"]
    );
    assert_eq!(
        run(&mut s, a, "#show aggro 50").await,
        ["You must target an NPC to use this command."]
    );
    assert_eq!(
        run(&mut s, a, "#randomfeatures").await,
        ["You must have a target to use this command."]
    );
    let n = s.add_npc(npc(1));
    let m = s.add_npc(npc(1));
    s.entity.clients.get_mut(&a).unwrap().combat.target = Some(n);
    let r = run(&mut s, a, "#show aggro 50").await;
    assert!(r[0].starts_with("Describing aggro for a bat"), "{r:?}");
    assert!(
        r[1].ends_with("is an NPC and I cannot aggro NPCs."),
        "{r:?}"
    );
    let r = run(&mut s, a, "#randomfeatures").await;
    assert!(r[0].ends_with("had their features randomized."), "{r:?}");
    let o = s.add_npc(npc(63));
    s.entity.clients.get_mut(&a).unwrap().combat.target = Some(o);
    let r = run(&mut s, a, "#randomfeatures").await;
    assert!(
        r[0].contains("is not a player race, their race is"),
        "{r:?}"
    );
    let _ = m;
}

#[tokio::test]
async fn small_show_and_set_commands() {
    let (mut s, a, b) = gm();
    assert_eq!(
        run(&mut s, a, "#set name").await,
        ["Usage: #set name [Name]"]
    );
    // no target: the C++ answers nothing
    assert!(run(&mut s, a, "#set name Fluffy").await.is_empty());
    s.entity.clients.get_mut(&a).unwrap().combat.target = Some(b);
    let r = run(&mut s, a, "#set name abc").await;
    assert!(r[0].starts_with("Unable to rename "), "{r:?}");
    let r = run(&mut s, a, "#set name Aaabbb").await;
    assert!(r[0].starts_with("Unable to rename "), "{r:?}");
    assert_eq!(
        run(&mut s, a, "#show proximity").await,
        ["You must target an NPC to use this command."]
    );
    let r = run(&mut s, a, "#show zone_points").await;
    assert_eq!(r[0], "Listing zone points...");
    let n = s.spawn_node_npc("ZonePoint To [x]", "", [1.0, 2.0, 3.0, 0.0], true);
    assert_eq!(s.entity.npcs[&n].race, 2254);
    run(&mut s, a, "#show zone_points").await;
    assert!(s.entity.npcs[&n].p_depop);
}

/// #show proximity marks the four corners of the target's box with node NPCs, and a second run replaces them
#[tokio::test]
async fn show_proximity_marks_the_box_corners() {
    let (mut s, a, _b) = gm();
    let n = s.spawn_node_npc("Guard", "", [10.0, 20.0, 3.0, 64.0], false);
    s.entity.clients.get_mut(&a).unwrap().combat.target = Some(n);
    // no box set: nothing is drawn
    run(&mut s, a, "#show proximity").await;
    let markers = |s: &crate::Server| {
        s.entity
            .npcs
            .values()
            .filter(|m| m.name.starts_with(b"Proximity") && !m.p_depop)
            .map(|m| (m.position[0], m.position[1], m.position[2]))
            .collect::<Vec<_>>()
    };
    assert!(markers(&s).is_empty());
    s.quest_prox.npcs.insert(
        n,
        crate::quest_prox::Prox {
            min: [0.0, 5.0, -1.0],
            max: [30.0, 40.0, 9.0],
            say: false,
        },
    );
    for _ in 0..2 {
        run(&mut s, a, "#show proximity").await;
        let mut m = markers(&s);
        m.sort_by(|p, q| p.partial_cmp(q).unwrap());
        assert_eq!(
            m,
            [
                (0.0, 5.0, 3.0),
                (0.0, 40.0, 3.0),
                (30.0, 5.0, 3.0),
                (30.0, 40.0, 3.0)
            ]
        );
    }
}

#[tokio::test]
async fn devtools_and_appearance_effects() {
    let (mut s, a, _b) = gm();
    let r = run(&mut s, a, "#devtools").await;
    assert_eq!(r[1], "Developer Tools Menu");
    assert!(
        r.iter().any(|l| l.starts_with("Current Expansion | ")),
        "{r:?}"
    );
    let r = run(&mut s, a, "#devtools window disable").await;
    assert!(
        r.iter()
            .any(|l| l == "Toggle Window | Enable (#devtools window enable)")
    );
    assert!(!s.entity.clients[&a].display_mob_info_window);
    assert_eq!(run(&mut s, a, "#appearanceeffects").await.len(), 4);
    assert_eq!(
        run(&mut s, a, "#appearanceeffects view").await,
        ["You have no appearance effects."]
    );
    let r = run(&mut s, a, "#appearanceeffects set 5 2").await;
    assert_eq!(
        r,
        ["Appearance Effect ID 5 in slot ID 2 has been set for yourself."]
    );
    assert_eq!(s.entity.clients[&a].appearance_effects[0], (5, 2));
    let r = run(&mut s, a, "#appearanceeffects view").await;
    assert_eq!(r[0], "Effect 0 | ID: 5 Slot: 2");
    run(&mut s, a, "#appearanceeffects remove").await;
    assert_eq!(s.entity.clients[&a].appearance_effects[0], (0, 0));
}

#[tokio::test]
async fn profanity_usage_and_short_words() {
    let (mut s, a, _b) = gm();
    assert_eq!(run(&mut s, a, "#profanity").await.len(), 5);
    assert_eq!(run(&mut s, a, "#profanity add").await.len(), 1);
    // the test database has no profanity_list rows to write: a two letter word is refused before SQL
    assert_eq!(
        run(&mut s, a, "#profanity add ab").await,
        ["Could not add 'ab' to the profanity list."]
    );
}

#[tokio::test]
async fn mass_edit_commands_without_matches() {
    let (mut s, a, _b) = gm();
    assert_eq!(
        run(&mut s, a, "#editmassrespawn usage").await,
        ["#editmassrespawn [exact_match: =]npc_type_name new_respawn_seconds (apply)"]
    );
    assert_eq!(
        run(&mut s, a, "#editmassrespawn bat 600").await,
        ["Found (0) NPC's that match this search..."]
    );
    assert_eq!(
        run(&mut s, a, "#spawneditmass bat").await,
        ["Usage: #spawneditmass [Search Criteria] [Edit Option] [Edit Value] [Apply]"]
    );
    assert_eq!(
        run(&mut s, a, "#spawneditmass bat name x").await,
        [
            "The only edit option currently implemented is \"respawn_time\", more will be added in the future."
        ]
    );
    let r = run(&mut s, a, "#spawneditmass bat respawn_time 60").await;
    assert_eq!(r[0], "Spawn Edit Mass (Searching)");
    assert_eq!(
        r[1],
        "No NPC Spawn2 entries were found matching 'bat' in this zone."
    );
    let r = run(&mut s, a, "#npceditmass nosuch x level 5").await;
    assert!(
        r[0].starts_with("You must specify a valid search column. [nosuch] is not valid"),
        "{r:?}"
    );
}

#[tokio::test]
async fn lootsim_usage_and_unknown_npc() {
    let (mut s, a, _b) = gm();
    assert_eq!(
        run(&mut s, a, "#lootsim 1 2").await,
        ["Usage: #lootsim [npc_type_id] [loottable_id] [iterations] [loot_log_enabled=0]"]
    );
    assert_eq!(
        run(&mut s, a, "#lootsim 99999999 2 5").await,
        ["Failed to spawn NPC ID 99999999."]
    );
}

#[tokio::test]
async fn bugs_and_parcels_usage() {
    let (mut s, a, _b) = gm();
    assert_eq!(run(&mut s, a, "#bugs").await.len(), 5);
    assert_eq!(
        run(&mut s, a, "#bugs close x").await,
        ["Usage: #bugs close [Bug ID] - Close a Bug Report by ID"]
    );
    assert_eq!(
        run(&mut s, a, "#bugs view 7").await,
        ["Bug ID 7 does not exist or is invalid."]
    );
    assert_eq!(
        run(&mut s, a, "#bugs search").await,
        ["Usage: #bugs search [Search Criteria] - Search for Bug Reports"]
    );
    assert_eq!(
        run(&mut s, a, "#bugs search crash").await,
        ["No Bug Reports were found matching 'crash'."]
    );
    assert_eq!(run(&mut s, a, "#parcels").await.len(), 4);
    assert_eq!(run(&mut s, a, "#parcels add Bob 1").await.len(), 4);
    let r = run(&mut s, a, "#parcels listmemory Nobody").await;
    assert!(
        r[0].starts_with("Player Nobody could not be found in this zone."),
        "{r:?}"
    );
    assert_eq!(
        run(&mut s, a, "#parcels listdb").await,
        [
            "Usage: #parcels listdb [Character Name]",
            "You must provide a player name."
        ]
    );
}

/// `Client::InterrogateInventory`: the header and the closing lines are `Chat::Default` (1), the item lines `Chat::Gray` (6);
/// the Rust zone sent all of them white (0).
#[tokio::test]
async fn the_interrogation_report_uses_the_default_and_gray_colours() {
    let (mut s, a, _b) = gm();
    s.command_dispatch(a, b"#interrogateinv", false).await;
    let out: Vec<Vec<u8>> = s
        .entity
        .clients
        .get_mut(&a)
        .unwrap()
        .outbox
        .drain(..)
        .filter(|(op, _)| *op == eq_rof2::ops::OP_SpecialMesg)
        .map(|(_, d)| d)
        .collect();
    // SpecialMesg: three bytes, then the message type
    let color = |d: &[u8]| u32::from_le_bytes([d[3], d[4], d[5], d[6]]);
    assert!(out.len() >= 3);
    assert_eq!(color(&out[0]), 1);
    assert_eq!(color(&out[out.len() - 1]), 1);
    assert_eq!(color(&out[out.len() - 2]), 1);
    assert!(
        out[1..out.len() - 2].iter().all(|d| color(d) == 6),
        "item lines are gray"
    );
}

#[tokio::test]
async fn evolving_items_interrogate_and_copy() {
    let (mut s, a, _b) = gm();
    assert_eq!(run(&mut s, a, "#evolve").await.len(), 2);
    assert_eq!(
        run(&mut s, a, "#evolve item 5").await,
        ["Item 5 could not be found in your inventory."]
    );
    let r = run(&mut s, a, "#evolve target").await;
    assert_eq!(r, ["Worn Items", "Personal Items"]);
    let r = run(&mut s, a, "#interrogateinv").await;
    assert!(r[0].contains("error state: FALSE"), "{r:?}");
    assert_eq!(r.last().unwrap(), "--- End of Interrogation Report ---");
    assert!(
        run(&mut s, a, "#interrogateinv log silent")
            .await
            .is_empty()
    );
    assert_eq!(
        run(&mut s, a, "#copycharacter a b").await,
        [
            "Usage: #copycharacter [source_character_name] [destination_character_name] [destination_account_name]"
        ]
    );
    assert_eq!(
        run(&mut s, a, "#copycharacter Nobody Newone acct").await,
        ["Character Copy [Nobody] to [Newone] via account [acct] [Failed]"]
    );
}

#[tokio::test]
async fn advnpcspawn_and_invsnapshot() {
    let (mut s, a, b) = gm();
    assert_eq!(run(&mut s, a, "#advnpcspawn").await.len(), 10);
    // editbox is the usage word, the C++ matches editgroup: editbox is an unknown word
    assert_eq!(
        run(&mut s, a, "#advnpcspawn editbox 1 2 3 4 5 6 7")
            .await
            .len(),
        10
    );
    assert_eq!(
        run(&mut s, a, "#advnpcspawn editgroup 1 2").await,
        [
            "Usage: #advnpcspawn editbox [Spawngroup ID] [Distance] [Minimum X] [Maximum X] [Minimum Y] [Maximum Y] [Delay]"
        ]
    );
    assert_eq!(
        run(&mut s, a, "#advnpcspawn clearbox").await,
        ["Usage: #advnpcspawn clearbox [Spawngroup ID]"]
    );
    assert_eq!(
        run(&mut s, a, "#advnpcspawn deletespawn").await,
        ["You must target an NPC to use this command."]
    );
    let n = s.add_npc(npc(1));
    s.entity.clients.get_mut(&a).unwrap().combat.target = Some(n);
    assert_eq!(
        run(&mut s, a, "#advnpcspawn deletespawn").await,
        ["Failed to delete spawn because NPC has no Spawn2."]
    );
    assert_eq!(
        run(&mut s, a, "#advnpcspawn setversion x").await,
        ["Usage: #advnpcspawn setversion [Version]"]
    );
    // the help menu is a popup, a gcount needs the database
    assert!(run(&mut s, a, "#invsnapshot").await.is_empty());
    s.entity.clients.get_mut(&a).unwrap().combat.target = None;
    assert_eq!(
        run(&mut s, a, "#invsnapshot count").await,
        ["Target must be a client."]
    );
    s.entity.clients.get_mut(&a).unwrap().combat.target = Some(b);
    assert_eq!(
        run(&mut s, a, "#invsnapshot parse").await,
        ["A timestamp is required to use this option."]
    );
    let r = run(&mut s, a, "#invsnapshot restore 5").await;
    assert!(r[0].contains("exist at 5."), "{r:?}");
}
