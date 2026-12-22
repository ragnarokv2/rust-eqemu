//! Mercenaries against a database: the template load, the merchant list, a hire, the rows it writes, the
//! group it makes and the dismissal. The `merc_*` content tables are not in the PEQ dump (upstream's update
//! manifest makes them), so the test makes its own scratch copies from the manifest entry that creates them
//! and fills them with one template.

use mysql_async::prelude::Queryable;

use crate::client::{Client, ClientState, ConnState};
use crate::itest::{PREFIX, db_pool, server, test_zone_row, with_scratch};
use crate::merc::CLASS_MERCENARY_LIAISON;
use crate::npc::Npc;
use crate::npc_types::NpcType;
use crate::{Server, db::Db};
use eq_rof2::ops::*;
use std::sync::Arc;

const LIAISON_TYPE: u32 = 9_990_001;
const OWNER_CHARACTER: u32 = 9_100_001;

/// The manifest's SQL that creates the `merc_*` tables, with the scratch prefix in their names.
fn merc_tables_sql() -> String {
    let e = eq_db_update::manifest::MANIFEST
        .iter()
        .find(|e| e.sql.contains("CREATE TABLE `merc_armorinfo`"))
        .expect("the manifest entry of the merc tables");
    // only the table names (column names such as `merc_npc_type_id` stay)
    e.sql
        .replace(
            "CREATE TABLE `merc_",
            &format!("CREATE TABLE `{PREFIX}merc_"),
        )
        .replace(
            "DROP TABLE IF EXISTS `merc_",
            &format!("DROP TABLE IF EXISTS `{PREFIX}merc_"),
        )
}

const MERC_TABLES: [&str; 16] = [
    "merc_armorinfo",
    "merc_buffs",
    "merc_inventory",
    "merc_merchant_entries",
    "merc_merchant_template_entries",
    "merc_merchant_templates",
    "merc_name_types",
    "merc_npc_types",
    "merc_spell_list_entries",
    "merc_spell_lists",
    "merc_stance_entries",
    "merc_stats",
    "merc_subtypes",
    "merc_templates",
    "merc_types",
    "merc_weaponinfo",
];

async fn make_merc_tables(pool: &mysql_async::Pool) {
    let mut c = pool.get_conn().await.unwrap();
    for t in MERC_TABLES {
        c.query_drop(format!("DROP TABLE IF EXISTS `{PREFIX}{t}`"))
            .await
            .unwrap();
    }
    for stmt in merc_tables_sql().split(";\n") {
        let s = stmt.trim();
        // the manifest's own DROPs and SETs name the unprefixed schema's settings only
        if s.is_empty() || s.starts_with("SET") || s.starts_with("FOREIGN_KEY_CHECKS") {
            continue;
        }
        if s.starts_with("DROP TABLE") || s.starts_with("CREATE TABLE") {
            c.query_drop(s).await.unwrap_or_else(|e| panic!("{e}: {s}"));
        }
    }
    let p = PREFIX.to_string();
    for sql in [
        // a human warrior apprentice, level 20 owners
        "INSERT INTO {p}merc_types VALUES (1, 1, 1, '330000100', 0)",
        "INSERT INTO {p}merc_subtypes VALUES (1, 1, 1, 1)",
        "INSERT INTO {p}merc_templates VALUES (1, 1, 1, 100, '330020105', 0, 0)",
        "INSERT INTO {p}merc_stance_entries VALUES (1, 1, 1, 2, 1), (2, 1, 1, 3, 0)",
        "INSERT INTO {p}merc_merchant_template_entries VALUES (1, 1, 1)",
        "INSERT INTO {p}merc_merchant_entries VALUES (1, 1, 9990001)",
        "INSERT INTO {p}merc_stats (merc_npc_type_id, clientlevel, level, hp, mana, AC, ATK, mindmg, maxdmg, attack_delay, runspeed, statscale) VALUES (100, 20, 20, 1000, 0, 50, 100, 5, 20, 30, 1.25, 100)",
        "INSERT INTO {p}merc_armorinfo (merc_npc_type_id, minlevel, maxlevel, texture) VALUES (100, 1, 255, 3)",
        "INSERT INTO {p}merc_weaponinfo (merc_npc_type_id, minlevel, maxlevel) VALUES (100, 1, 255)",
        "INSERT INTO {p}merc_spell_lists VALUES (1, 1, 1, 'warrior apprentice')",
        "INSERT INTO {p}merc_spell_list_entries VALUES (1, 1, 7001, 1, 0, 1, 255, 1, 0), (2, 1, 7002, 2, 0, 1, 255, 5, 0), (3, 1, 7003, 4, 0, 1, 255, 3, 20), (4, 1, 7004, 1, 0, 60, 255, 9, 0)",
    ] {
        let sql = sql.replace("{p}", &p);
        c.query_drop(&sql)
            .await
            .unwrap_or_else(|e| panic!("{e}: {sql}"));
    }
}

fn client(s: &mut Server) -> u16 {
    let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
    c.client_state = ClientState::Connected;
    c.conn_state = ConnState::ClientConnectFinished;
    c.name = b"Zztestalpha".to_vec();
    c.level = 20;
    c.character_id = OWNER_CHARACTER;
    s.entity.add_client(c)
}

fn liaison(s: &mut Server) -> u16 {
    let t = NpcType {
        npc_id: LIAISON_TYPE - 9_000_000, // 990001: the merchant_id of merc_merchant_entries
        class_: CLASS_MERCENARY_LIAISON,
        max_hp: 100,
        current_hp: 100,
        ..Default::default()
    };
    let mut n = Npc::new(Arc::new(t), 0, [0.0; 4], None);
    let id = s.entity.get_free_id();
    n.id = id;
    s.entity.npcs.insert(id, n);
    id
}

#[tokio::test]
async fn hire_and_dismiss_a_mercenary() {
    let Some(pool) = db_pool().await else { return };
    // an item that gives health: the merc's equipment
    let (item_id, item_hp): (u32, i64) = {
        let mut c = pool.get_conn().await.unwrap();
        c.query_first(
            "SELECT id, hp FROM items WHERE hp > 0 AND hp < 500 AND itemclass = 0 LIMIT 1",
        )
        .await
        .unwrap()
        .expect("an item with hp")
    };
    let item_filter = format!("id = {item_id}");
    let tables = [
        ("items", item_filter.as_str()),
        ("mercs", ""),
        ("merc_buffs", ""),
        ("group_id", ""),
        ("group_leaders", ""),
        ("name_filter", "*"),
        ("character_data", "id = 0"),
        ("npc_types_tint", "*"),
    ];
    // the liaison's npc type id is what the merchant entries name
    with_scratch(&tables, move |db: Db| async move {
        make_merc_tables(&pool).await;
        // the merchant entries name 9990001
        let mut c = pool.get_conn().await.unwrap();
        c.query_drop(format!(
            "UPDATE {PREFIX}merc_merchant_entries SET merchant_id = {}",
            LIAISON_TYPE - 9_000_000
        ))
        .await
        .unwrap();
        c.query_drop(format!(
            "INSERT INTO {PREFIX}merc_inventory (merc_subtype_id, item_id, min_level, max_level) VALUES (1, {item_id}, 1, 255)"
        ))
        .await
        .unwrap();
        let (mut s, _) = server(0, db.clone(), vec![test_zone_row()]);
        s.zone = Some(crate::zone::Zone::new(
            &s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0,
        ));
        s.rules.set("Mercs:AllowMercs", "true");
        // spells 7001-7003 exist (7003 is a proc)
        for id in [7001u16, 7002, 7003] {
            let mut sp = crate::spell_data::SpellData::from_row(
                eq_db_repos::tables::spells_new::SpellsNew::default(),
                id,
            );
            sp.formula.effect_id = [254; 12];
            s.spells.insert_for_test(sp);
        }
        s.load_mercenary_templates().await;
        s.load_mercenary_spells().await;
        let z = s.zone.as_ref().unwrap();
        assert_eq!(z.merc.templates.len(), 1);
        assert_eq!(z.merc.templates[&1].stances[..3], [2, 3, 0]);
        assert_eq!(z.merc.stance_list[&1].len(), 2);
        let owner = client(&mut s);
        let m = liaison(&mut s);

        // the merchant list
        let mut req = [0u8; 4];
        req.copy_from_slice(&u32::from(m).to_le_bytes());
        s.handle_mercenary_data_request(owner, &req).await;
        let out = s.cl(owner).unwrap().outbox.clone();
        let list = out
            .iter()
            .find(|o| o.0 == OP_MercenaryDataResponse)
            .expect("the merchant list");
        let wire = eq_rof2::encode(&Default::default(), OP_MercenaryDataResponse, &list.1).unwrap();
        let d = &wire[0].data;
        // 1 type (330000100), 1 merc (template 1, type 330000100, subtype 330020105)
        let u = |i: usize| u32::from_le_bytes([d[i], d[i + 1], d[i + 2], d[i + 3]]);
        assert_eq!((u(0), u(4), u(8), u(12)), (1, 330_000_100, 1, 1));
        assert_eq!((u(16), u(20)), (330_000_100, 330_020_105));

        // hire
        s.cl(owner).unwrap().outbox.clear();
        let mut hire = Vec::new();
        for v in [1u32, u32::from(m), 0, 0] {
            hire.extend_from_slice(&v.to_le_bytes());
        }
        s.handle_mercenary_hire(owner, &hire).await;
        let out = s.cl(owner).unwrap().outbox.clone();
        let hired = out
            .iter()
            .find(|o| o.0 == OP_MercenaryHire)
            .expect("the response");
        assert_eq!(hired.1, 0i32.to_le_bytes(), "hire approved");
        assert!(out.iter().any(|o| o.0 == OP_MercenaryDataUpdate));
        assert!(out.iter().any(|o| o.0 == OP_MercenaryTimer));
        let merc = s.get_merc(owner).expect("the merc is spawned");
        let n = &s.entity.npcs[&merc];
        assert_eq!((n.level, n.class_, n.race), (20, 1, 1));
        // LoadMercenarySpells: the class's entries for the proficiency and level (7004 needs level 60), the
        // highest slot first; the entry with a proc chance is the merc's melee proc (AddProcToWeapon)
        let ids: Vec<(u16, i16)> = n
            .merc
            .as_deref()
            .unwrap()
            .spells
            .iter()
            .map(|sp| (sp.spell_id, sp.slot))
            .collect();
        assert_eq!(ids, [(7002, 5), (7003, 3), (7001, 1)]);
        assert_eq!(n.innate_procs.melee, Some((7003, 20)));
        // LoadMercenaryEquipment: the item fills slot 0 and its health adds to the template's 1000
        assert!(n.equipment[0].is_some(), "the merc wears the item");
        assert_eq!(n.max_hp, 1000 + item_hp);
        assert_eq!(n.merc.as_deref().unwrap().owner, owner);
        // the owner and the merc are a group
        let g = s
            .groups
            .get_group_by_client_name("Zztestalpha")
            .expect("a group");
        assert_eq!(g.count(), 2);
        // its row
        let mut c = pool.get_conn().await.unwrap();
        let rows: Vec<(u32, u32, u32, String)> = c
            .query(format!(
                "SELECT MercID, OwnerCharacterID, TemplateID, Name FROM {PREFIX}mercs"
            ))
            .await
            .unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!((rows[0].1, rows[0].2), (OWNER_CHARACTER, 1));
        assert!(!rows[0].3.is_empty());

        // UpdateMercLevel: the owner is level 21 and the type has a row for it
        c.query_drop(format!(
            "INSERT INTO {PREFIX}merc_stats (merc_npc_type_id, clientlevel, level, hp, mana, AC, ATK, mindmg, maxdmg, attack_delay, runspeed, statscale) VALUES (100, 21, 21, 2000, 0, 50, 100, 5, 20, 30, 1.25, 100)"
        ))
        .await
        .unwrap();
        s.entity.clients.get_mut(&owner).unwrap().level = 21;
        s.client_update_merc_level(owner).await;
        let n = &s.entity.npcs[&merc];
        assert_eq!((n.level, n.max_hp), (21, 2000 + item_hp));

        // a buff the merc carries is saved with it and comes back
        s.entity.npcs.get_mut(&merc).unwrap().mob.buffs.slots = vec![Some(crate::buffs::Buff {
            row: eq_db_repos::tables::character_buffs::CharacterBuffs {
                spell_id: 7001,
                caster_level: 30,
                ticsremaining: 55,
                ..Default::default()
            },
            caster: 0,
        })];
        // suspend: the merc is gone from the zone and its row says so
        s.cl(owner).unwrap().outbox.clear();
        s.handle_mercenary_suspend_request(owner, &30u32.to_le_bytes())
            .await;
        assert!(s.get_merc(owner).is_none() || s.entity.npcs[&merc].p_depop);
        assert!(s.entity.npcs[&merc].p_depop);
        let out = s.cl(owner).unwrap().outbox.clone();
        assert!(out.iter().any(|o| o.0 == OP_MercenarySuspendResponse));
        let susp: Vec<(u8, u32)> = c
            .query(format!(
                "SELECT IsSuspended, SuspendedTime FROM {PREFIX}mercs"
            ))
            .await
            .unwrap();
        assert_eq!(susp.len(), 1);
        assert_eq!(susp[0].0, 1);
        assert!(susp[0].1 > 0);
        let buffs: Vec<(u32, i32)> = c
            .query(format!("SELECT SpellId, TicsRemaining FROM {PREFIX}merc_buffs"))
            .await
            .unwrap();
        assert_eq!(buffs, [(7001, 55)], "SaveMercenaryBuffs");
        // the group is gone with its second member
        assert!(s.groups.get_group_by_client_name("Zztestalpha").is_none());
        // unsuspending at once is refused: the suspend timer runs
        s.cl(owner).unwrap().outbox.clear();
        s.handle_mercenary_suspend_request(owner, &30u32.to_le_bytes())
            .await;
        assert!(s.get_merc(owner).is_none());
        assert!(
            s.cl(owner)
                .unwrap()
                .outbox
                .iter()
                .any(|o| o.0 == OP_MercenaryHire)
        );
        // once it ran out the merc comes back from its row
        s.cl(owner)
            .unwrap()
            .ptimers
            .clear(crate::merc_mob::PTIMER_MERC_SUSPEND);
        s.handle_mercenary_suspend_request(owner, &30u32.to_le_bytes())
            .await;
        let back = s.get_merc(owner).expect("unsuspended");
        assert_ne!(back, merc);
        let name = s.entity.npcs[&back].name.clone();
        assert_eq!(
            name, s.entity.npcs[&merc].name,
            "the same merc, from its row"
        );
        assert!(s.groups.get_group_by_client_name("Zztestalpha").is_some());
        let rows: Vec<(u8,)> = c
            .query(format!("SELECT IsSuspended FROM {PREFIX}mercs"))
            .await
            .unwrap();
        assert_eq!(rows, [(0,)]);
        // LoadMercenaryBuffs: the buff is back (its row is deleted by the load, and written again by the Save
        // of the unsuspend)
        let slots = &s.entity.npcs[&back].mob.buffs.slots;
        assert_eq!(slots.iter().flatten().map(|b| b.row.spell_id).collect::<Vec<_>>(), [7001]);
        let left: Vec<u32> = c
            .query(format!("SELECT SpellId FROM {PREFIX}merc_buffs"))
            .await
            .unwrap();
        assert_eq!(left, [7001]);
        // a zone change (worldserver.cpp:426) and a hard disconnect (Client::OnDisconnect) save the merc's
        // hit points, mana and upkeep timer
        for (exit, hp, mana, timer) in [("zone change", 123, 7, 4321), ("disconnect", 77, 3, 1234)] {
            let merc = s.get_merc(owner).expect("a merc");
            let n = s.entity.npcs.get_mut(&merc).unwrap();
            (n.current_hp, n.mana) = (hp, mana);
            let cl = s.cl(owner).unwrap();
            cl.merc_info[cl.merc_slot as usize].merc_timer_remaining = timer;
            if exit == "disconnect" {
                s.on_disconnect(owner, true).await;
            } else {
                let mut z: crate::structs::emu::ZoneToZone_Struct = crate::pod::zeroed();
                crate::pod::strn0cpy(&mut z.name, b"Zztestalpha");
                z.response = 1;
                s.cl(owner).unwrap().zone_request =
                    crate::client::ZoneRequest::Asked(std::time::Instant::now());
                s.zone_to_zone_reply(&z).await;
            }
            assert!(s.get_merc(owner).is_none(), "{exit}: the merc is gone");
            let row: Vec<(u32, u32, u32)> = c
                .query(format!("SELECT HP, Mana, TimerRemaining FROM {PREFIX}mercs"))
                .await
                .unwrap();
            assert_eq!(row, [(hp as u32, mana as u32, timer)], "{exit}");
            s.spawn_merc_on_zone(owner).await;
        }
        let merc = s.get_merc(owner).expect("a merc");

        // dismiss
        s.handle_mercenary_dismiss(owner, &[]).await;
        let left: Vec<u32> = c
            .query(format!("SELECT MercID FROM {PREFIX}mercs"))
            .await
            .unwrap();
        assert!(left.is_empty(), "the row goes with the dismissal");
        assert!(s.get_merc(owner).is_none());
        assert!(s.entity.npcs[&merc].p_depop);

        for t in MERC_TABLES {
            c.query_drop(format!("DROP TABLE IF EXISTS `{PREFIX}{t}`"))
                .await
                .unwrap();
        }
    })
    .await;
}
