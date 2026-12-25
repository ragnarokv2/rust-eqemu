//! The Lua examples of `docs/modding.md`, used as an owner would: the text of the page goes into a file of a
//! running server, then `#reload quest`.

use std::path::PathBuf;

use crate::Server;

/// The ```` ```lua ```` block of the page that starts with `first_line`.
fn example(first_line: &str) -> &'static str {
    let doc = include_str!("../../../docs/modding.md");
    let open = format!("```lua\n{first_line}");
    let at = doc.find(&open).expect(first_line) + "```lua\n".len();
    let len = doc[at..].find("\n```").expect(first_line);
    &doc[at..at + len]
}

/// The zone of `zone_fixture`, started with no mods and no scripts, and a GM to type `#reload quest`.
fn server(dir: &str) -> (Server, u16, u16, Dir) {
    let dir =
        Dir(std::env::temp_dir().join(format!("zz_modding_doc_{}_{dir}", std::process::id())));
    std::fs::create_dir_all(dir.0.join("quests/global")).unwrap();
    std::fs::create_dir_all(dir.0.join("mods")).unwrap();
    let (mut s, id, npc) = crate::spell_effects::tests::zone_fixture();
    s.cfg.dir = dir.0.clone();
    s.entity.clients.get_mut(&id).unwrap().admin = 255;
    let mut wolf = crate::spell_effects::tests::spell(278, 254, 0, 100, false);
    wolf.formula.target_type = crate::spell_targets::st::SELF;
    s.spells.insert_for_test(wolf);
    // a script sees a spell as valid only up to the record count
    s.spells.records = 279;
    crate::quest::tests::start_with_mods(&mut s, &dir.0);
    (s, id, npc, dir)
}

struct Dir(PathBuf);
impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Writes `files` and types `#reload quest`.
async fn install(s: &mut Server, id: u16, dir: &Dir, files: &[(&str, &str)]) {
    for (name, text) in files {
        std::fs::write(dir.0.join(name), text).unwrap();
    }
    assert_eq!(s.command_dispatch(id, b"#reload quest", false).await, 0);
    s.quest_flush().await;
}

async fn mod_file(s: &mut Server, id: u16, dir: &Dir, first_line: &str) {
    let files = [
        ("mods/load_order.txt", "a.lua\n"),
        ("mods/a.lua", example(first_line)),
    ];
    install(s, id, dir, &files).await;
}

async fn spawn(s: &mut Server, npc: u16) {
    s.quest_event_npc(crate::quest::Event::Spawn, npc, None, "", 0, &[]);
    s.quest_flush().await;
}

#[tokio::test(flavor = "current_thread")]
async fn the_respawn_and_setting_examples() {
    let (mut s, id, npc, dir) = server("respawn");
    let npc_stock = |s: &mut Server| {
        let mut n = s.entity.npcs.remove(&npc).unwrap();
        n.spawn2_id = 1;
        let time = s.mod_respawn_time(&n, 600);
        s.entity.npcs.insert(npc, n);
        time
    };
    assert_eq!(npc_stock(&mut s), 600);
    mod_file(&mut s, id, &dir, "-- Monsters come back twice as fast.").await;
    assert_eq!(npc_stock(&mut s), 300);
    mod_file(
        &mut s,
        id,
        &dir,
        "eq.register_setting(\"Mod:respawn:scale\"",
    )
    .await;
    assert_eq!(npc_stock(&mut s), 300);
    s.command_dispatch(id, b"#rules set Mod:respawn:scale 0.25", false)
        .await;
    s.quest_flush().await;
    assert_eq!(npc_stock(&mut s), 150);
}

#[tokio::test(flavor = "current_thread")]
async fn the_command_examples() {
    let (mut s, id, _, dir) = server("commands");
    mod_file(&mut s, id, &dir, "-- #heal:").await;
    s.entity.clients.get_mut(&id).unwrap().max_hp = 100;
    assert_eq!(s.command_dispatch(id, b"#heal", false).await, 0);
    s.quest_flush().await;
    let c = &s.entity.clients[&id];
    assert_eq!((c.current_hp, c.max_hp), (100, 100));

    mod_file(&mut s, id, &dir, "-- #wolf:").await;
    let c = s.entity.clients.get_mut(&id).unwrap();
    // a player, not a GM
    c.admin = 0;
    c.buffs.slots.resize_with(4, || None);
    assert_eq!(s.command_dispatch(id, b"#wolf", false).await, 0);
    s.quest_flush().await;
    let c = &s.entity.clients[&id];
    assert!(
        c.buffs
            .slots
            .iter()
            .any(|b| b.as_ref().is_some_and(|b| b.row.spell_id == 278))
    );
}

#[tokio::test(flavor = "current_thread")]
async fn the_loot_and_speed_examples() {
    let (mut s, id, npc, dir) = server("npc");
    let script = "quests/global/global_npc.lua";
    let loot = "-- Monsters of level 10 and up carry 5 gold";
    install(&mut s, id, &dir, &[(script, example(loot))]).await;
    spawn(&mut s, npc).await;
    assert_eq!(s.entity.npcs[&npc].loot_coin.gold, 5);

    let speed = "-- Monsters run faster";
    install(&mut s, id, &dir, &[(script, example(speed))]).await;
    spawn(&mut s, npc).await;
    assert_eq!(s.entity.npcs[&npc].mob.runspeed, 1.6);
}

#[tokio::test(flavor = "current_thread")]
async fn the_experience_example() {
    let (mut s, id, _, dir) = server("exp");
    mod_file(&mut s, id, &dir, "-- Players below level 20").await;
    let gained = |s: &Server, level: u8, source: u8| {
        let mut m = crate::combat::client_mob(&s.entity.clients[&id], &s.combat_data, &s.rules);
        m.level = level;
        crate::death::mod_set_exp(&s.rules, &m, source, (100, 140), (0, 0), false).0
    };
    assert_eq!(gained(&s, 10, 2), 160);
    assert_eq!(gained(&s, 20, 2), 140);
    assert_eq!(gained(&s, 10, 0), 140);
}
