//! Integration test for dynamic zones and expeditions on zz_ scratch tables: the request (members,
//! conflicts, replay timers), creation, members, lockouts, the instance expiry cleanup.

use mysql_async::prelude::Queryable;

use crate::dz_db::{Dz, DzLockout, DzMember, REPLAY_TIMER, status};
use crate::instances::unix_now;
use crate::itest::{db_pool, with_scratch};
use crate::rules::Rules;

async fn two_characters() -> Option<Vec<(u32, String)>> {
    let pool = db_pool().await?;
    let mut c = pool.get_conn().await.ok()?;
    let rows: Vec<(u32, String)> = c
        .query("SELECT id, name FROM character_data WHERE deleted_at IS NULL AND name <> '' ORDER BY id LIMIT 2")
        .await
        .ok()?;
    drop(c);
    pool.disconnect().await.ok();
    (rows.len() == 2).then_some(rows)
}

#[tokio::test]
async fn an_expedition_is_requested_created_changed_and_cleaned_up() {
    let Some(chars) = two_characters().await else {
        eprintln!("test database does not have 2 characters, skipping");
        return;
    };
    let ids = format!("{},{}", chars[0].0, chars[1].0);
    let filter = format!("id IN ({ids})");
    let tables: Vec<(&str, &str)> = vec![
        ("character_data", filter.as_str()),
        ("instance_list", ""),
        ("instance_list_player", ""),
        ("respawn_times", ""),
        ("spawn_condition_values", ""),
        ("dynamic_zones", ""),
        ("dynamic_zone_members", ""),
        ("dynamic_zone_lockouts", ""),
        ("character_expedition_lockouts", ""),
        ("group_leaders", "1 = 0"),
        ("character_corpses", ""),
        ("data_buckets", ""),
        ("zone_state_spawns", ""),
    ];
    let (a, b) = (chars[0].clone(), chars[1].clone());
    with_scratch(&tables, move |db| async move {
        let rules = Rules::default();
        let now = unix_now() as i64;
        let template = || Dz {
            kind: crate::dz_db::DZ_TYPE_EXPEDITION,
            name: "Test Expedition".into(),
            min_players: 2,
            max_players: 6,
            zone_id: 2,
            duration: 3600,
            ..Default::default()
        };

        let alone = crate::dz_db::Party::solo(&a.1);
        // a lone character does not meet the minimum of two
        let req = db
            .dz_request(&template(), a.0, &a.1, false, now, alone.clone())
            .await;
        assert!(!req.allowed && req.members.len() == 1);
        // ... unless a GM
        assert!(
            db.dz_request(&template(), a.0, &a.1, true, now, alone)
                .await
                .allowed
        );

        // a group of two: the leader first
        let group = crate::dz_db::Party {
            is_raid: false,
            leader: b.1.clone(),
            names: vec![b.1.clone(), a.1.clone()],
            leader_group: None,
            gm_bypass: false,
        };
        let req = db
            .dz_request(&template(), a.0, &a.1, false, now, group.clone())
            .await;
        assert!(req.allowed, "{:?}", req.messages);
        assert_eq!(req.leader_name, b.1);
        assert_eq!(
            req.members.iter().map(|m| m.id).collect::<Vec<_>>(),
            vec![b.0, a.0]
        );

        // a leader who is not in the zone is the one the database names; the zone's name may be old
        let mut c = db.pool.as_ref().unwrap().get_conn().await.unwrap();
        c.query_drop(format!(
            "INSERT INTO {} (gid, leadername, marknpc, maintank, assist, puller, mentoree) VALUES (3, '{}', '', '', '', '', '')",
            db.t("group_leaders"),
            a.1
        ))
        .await
        .unwrap();
        drop(c);
        let stale = crate::dz_db::Party {
            leader_group: Some(3),
            ..group.clone()
        };
        let got = db
            .dz_request(&template(), a.0, &a.1, false, now, stale)
            .await;
        assert_eq!((got.leader_id, got.leader_name), (a.0, a.1.clone()));
        assert_eq!(
            got.members.iter().map(|m| m.id).collect::<Vec<_>>(),
            vec![a.0, b.0]
        );

        // a stored name that is no member (gid 3 now) and a group with no row: the zone's order stands
        let mut c = db.pool.as_ref().unwrap().get_conn().await.unwrap();
        c.query_drop(format!(
            "UPDATE {} SET leadername = 'Nobody' WHERE gid = 3",
            db.t("group_leaders")
        ))
        .await
        .unwrap();
        drop(c);
        for gid in [3, 4] {
            let party = crate::dz_db::Party {
                leader_group: Some(gid),
                ..group.clone()
            };
            let got = db
                .dz_request(&template(), a.0, &a.1, false, now, party)
                .await;
            assert_eq!(
                (got.leader_id, got.leader_name),
                (b.0, b.1.clone()),
                "gid {gid}"
            );
            assert_eq!(
                got.members.iter().map(|m| m.id).collect::<Vec<_>>(),
                vec![b.0, a.0]
            );
        }

        // create it
        let mut dz = template();
        dz.leader = DzMember {
            id: req.leader_id,
            name: req.leader_name.clone(),
            status: status::ONLINE,
        };
        let id = db.dz_create(&mut dz, &rules).await;
        assert!(id > 0 && dz.instance_id > 0);
        for m in &req.members {
            db.dz_add_member(&dz, m.id).await;
        }
        let lockout = DzLockout {
            expedition: dz.name.clone(),
            event: "Boss".into(),
            expire_time: now + 600,
            duration: 600,
            uuid: dz.uuid.clone(),
        };
        db.dz_save_lockouts(id, std::slice::from_ref(&lockout))
            .await;
        let loaded = db.dz_load(id).await.expect("the new dynamic zone");
        assert_eq!(loaded.name, "Test Expedition");
        assert_eq!(loaded.leader.name, b.1);
        assert_eq!(loaded.members.len(), 2);
        assert!(loaded.has_lockout("Boss"));
        assert!(
            db.check_instance_by_char_id(dz.instance_id as u16, a.0)
                .await
        );
        assert!(loaded.seconds_remaining(now) > 3500);

        // both belong to an expedition now: a second request is refused
        let again = db
            .dz_request(&template(), a.0, &a.1, false, now, group.clone())
            .await;
        assert!(!again.allowed);
        assert!(again.messages.iter().any(
            |m| matches!(m, crate::dz_db::RequestMessage::Text(t) if t.contains("already belongs"))
        ));

        // settings
        db.dz_set_locked(id, true).await;
        db.dz_set_replay_on_join(id, true).await;
        db.dz_set_switch_id(id, 7).await;
        let l = db.dz_load(id).await.unwrap();
        assert!(l.locked && l.replay_on_join && l.switch_id == 7);

        // a replay timer of a character blocks a new request for it
        db.dz_remove_all_members(&dz).await;
        assert!(db.dz_load(id).await.unwrap().members.is_empty());
        db.dz_add_character_lockout(
            &[a.0],
            &DzLockout {
                expedition: "Test Expedition".into(),
                event: REPLAY_TIMER.into(),
                expire_time: now + 7200,
                duration: 7200,
                uuid: "other".into(),
            },
        )
        .await;
        let blocked = db
            .dz_request(&template(), a.0, &a.1, false, now, group.clone())
            .await;
        assert!(!blocked.allowed);
        assert!(blocked.messages.iter().any(|m| matches!(
            m,
            crate::dz_db::RequestMessage::Str(3504, _) | crate::dz_db::RequestMessage::Str(3501, _)
        )));
        let own = db.dz_character_lockouts(a.0).await;
        assert_eq!(own.len(), 1);
        assert!(own[0].is_replay());

        // the instance ends: its dynamic zone and members go with it
        db.delete_instance(dz.instance_id as u16, &rules).await;
        assert!(db.dz_load(id).await.is_none());
    })
    .await;
}

/// The safe return a zone-in keeps for a character: one row per character, replaced by the next dynamic
/// zone it enters and removed by a zone without one.
#[tokio::test]
async fn the_safe_return_of_a_dynamic_zone_is_kept_per_character_and_cleared() {
    if db_pool().await.is_none() {
        return;
    }
    let tables: Vec<(&str, &str)> = vec![("character_instance_safereturns", "1 = 0")];
    with_scratch(&tables, move |db| async move {
        let rows = |db: crate::db::Db| async move {
            let mut c = db.conn().await.unwrap();
            let r: Vec<(u32, i32, i32, i32, f32, f32)> = c
                .query(format!(
                    "SELECT character_id, instance_zone_id, instance_id, safe_zone_id, safe_x, safe_heading FROM {} ORDER BY character_id",
                    db.t("character_instance_safereturns")
                ))
                .await
                .unwrap();
            r
        };
        db.set_instance_safe_return(7, (480, 12), Some((202, 1.5, -2.0, 3.0, 64.0)))
            .await;
        db.set_instance_safe_return(8, (480, 12), Some((202, 1.5, -2.0, 3.0, 64.0)))
            .await;
        // the next dynamic zone replaces the row of the character
        db.set_instance_safe_return(7, (481, 13), Some((203, 9.0, 0.0, 0.0, 128.0)))
            .await;
        assert_eq!(
            rows(db.clone()).await,
            vec![(7, 481, 13, 203, 9.0, 128.0), (8, 480, 12, 202, 1.5, 64.0)]
        );
        // a zone without a safe return clears it, for that character only
        db.set_instance_safe_return(7, (2, 0), None).await;
        assert_eq!(rows(db.clone()).await, vec![(8, 480, 12, 202, 1.5, 64.0)]);
    })
    .await;
}

/// `DynamicZone::SwapMember` as world applies it (dynamic_zone_manager.cpp:349): the new member is added before the
/// old one goes, so a leader swapping themselves out hands the lead to the new one. Before, the lead stayed with the
/// character that had left and nobody could lead.
#[tokio::test]
async fn a_lone_leader_who_swaps_out_leaves_a_leader() {
    let Some(chars) = two_characters().await else {
        eprintln!("test database does not have 2 characters, skipping");
        return;
    };
    let filter = format!("id IN ({},{})", chars[0].0, chars[1].0);
    let tables: Vec<(&str, &str)> = vec![
        ("character_data", filter.as_str()),
        ("instance_list", ""),
        ("instance_list_player", ""),
        ("respawn_times", ""),
        ("spawn_condition_values", ""),
        ("dynamic_zones", ""),
        ("dynamic_zone_members", ""),
        ("dynamic_zone_lockouts", ""),
        ("character_expedition_lockouts", ""),
    ];
    let (a, b) = (chars[0].clone(), chars[1].clone());
    with_scratch(&tables, move |db| async move {
        let (mut s, _rx) = crate::itest::server(0, db.clone(), vec![crate::itest::test_zone_row()]);
        let mut dz = Dz {
            kind: crate::dz_db::DZ_TYPE_EXPEDITION,
            name: "Swap".into(),
            min_players: 1,
            max_players: 1,
            zone_id: 2,
            duration: 3600,
            leader: DzMember {
                id: a.0,
                name: a.1.clone(),
                status: status::ONLINE,
            },
            ..Default::default()
        };
        let id = db.dz_create(&mut dz, &Rules::default()).await;
        db.dz_add_member(&dz, a.0).await;
        s.dz_reload(id).await;
        let mut c = crate::client::Client::new("127.0.0.1:1".parse().unwrap(), 0, &s.rules);
        c.character_id = b.0;
        c.name = b.1.clone().into_bytes();
        c.pending_dz_invite = Some(crate::dz::PendingDzInvite {
            dz_id: id,
            inviter: a.1.clone(),
            swap_name: a.1.clone(),
        });
        let cid = s.entity.add_client(c);
        let mut yes = [0u8; 80];
        yes[12] = 1;
        s.handle_dz_invite_response(cid, &yes).await;
        let now = db.dz_load(id).await.unwrap();
        assert_eq!(now.members.iter().map(|m| m.id).collect::<Vec<_>>(), [b.0]);
        assert_eq!(now.leader.id, b.0);
    })
    .await;
}

/// DynamicZone applies a change to its own object before the call returns (dynamic_zone_base.cpp:743
/// AddLockout), so a script reads what it has just written: in the same event and in one raised by it.
#[tokio::test]
async fn an_expedition_change_is_read_back_in_the_same_event() {
    use std::sync::Arc;

    use crate::client::{Client, ClientState, ConnState};
    use crate::npc::Npc;
    use crate::npc_types::NpcType;

    let Some(chars) = two_characters().await else {
        eprintln!("test database does not have 2 characters, skipping");
        return;
    };
    let filter = format!("id IN ({},{})", chars[0].0, chars[1].0);
    let tables: Vec<(&str, &str)> = vec![
        ("character_data", filter.as_str()),
        ("instance_list", ""),
        ("instance_list_player", ""),
        ("respawn_times", ""),
        ("spawn_condition_values", ""),
        ("dynamic_zones", ""),
        ("dynamic_zone_members", ""),
        ("dynamic_zone_lockouts", ""),
        ("character_expedition_lockouts", ""),
        ("data_buckets", ""),
    ];
    let a = chars[0].clone();
    with_scratch(&tables, move |db| async move {
        let rules = Rules::default();
        let mut dz = Dz {
            kind: crate::dz_db::DZ_TYPE_EXPEDITION,
            name: "Exp".into(),
            min_players: 1,
            max_players: 6,
            zone_id: 2,
            duration: 3600,
            leader: DzMember {
                id: a.0,
                name: a.1.clone(),
                status: status::ONLINE,
            },
            ..Default::default()
        };
        let id = db.dz_create(&mut dz, &rules).await;
        assert!(id > 0);
        db.dz_add_member(&dz, a.0).await;

        let (mut s, _) = crate::itest::server(0, db.clone(), vec![crate::itest::test_zone_row()]);
        s.zone = Some(crate::zone::Zone::new(
            &s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0,
        ));
        s.dz_reload(id).await;
        let (link, mut to_world) = crate::servertalk::test_link();
        s.world = link;
        let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
        c.client_state = ClientState::Connected;
        c.conn_state = ConnState::ClientConnectFinished;
        c.character_id = a.0;
        c.name = a.1.clone().into_bytes();
        let cid = s.entity.add_client(c);
        let npc_type = NpcType {
            npc_id: 77,
            ..Default::default()
        };
        let nid = s.add_npc(Npc::new(Arc::new(npc_type), 0, [0.0; 4], None));

        let dir = std::env::temp_dir().join(format!("zz_dz_same_event_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("global")).unwrap();
        std::fs::write(
            dir.join("global/global_npc.lua"),
            format!(
                r#"
local function near(v, s) return v > s - 10 and v <= s end
local function keys(t) local k = {{}} for n in pairs(t) do k[#k + 1] = n end table.sort(k) return table.concat(k, ',') end
function event_signal(e)
  local x = eq.get_expedition_by_dz_id({id})
  local function say(k, ...)
    local v = {{}}
    for _, a in ipairs({{...}}) do v[#v + 1] = tostring(a) end
    e.self:SetEntityVariable(k, table.concat(v, ' '))
  end
  if e.signal == 2 then
    say('later', x:HasLockout('Boss'), keys(x:GetLockouts()))
    return
  end
  if e.signal == 4 then
    held:AddLockoutDuration('New', 100)
    return
  end
  if e.signal == 3 then
    held:RemoveAllMembers()
    held:AddLockout('After', 60)
    return
  end
  held = x
  x:AddLockout('Boss', 600)
  say('add', x:HasLockout('Boss'), near(x:GetLockouts()['Boss'], 600), keys(x:GetLockouts()))
  x:AddLockoutDuration('Boss', 1000)
  say('longer', near(x:GetLockouts()['Boss'], 1600))
  x:UpdateLockoutDuration('Boss', 100)
  x:UpdateLockoutDuration('None', 100)
  say('update', near(x:GetLockouts()['Boss'], 100), x:HasLockout('None'))
  x:RemoveLockout('Boss')
  say('remove', x:HasLockout('Boss'))
  x:AddReplayLockout(300)
  say('replay', x:HasReplayLockout())
  x:RemoveLockout('Replay Timer')
  x:AddReplayLockoutDuration(300)
  say('replayd', x:HasReplayLockout())
  x:AddLockout('Boss', 600)
  x:SetLocked(true)
  say('locked', x:IsLocked())
  x:SetSecondsRemaining(100)
  -- only world shortens an instance (zone/dynamic_zone.cpp:242): the old time until it answers
  say('seconds', x:GetSecondsRemaining() > 3000 and x:GetSecondsRemaining() <= 3600)
  x:RemoveAllMembers()
  say('members', x:GetMemberCount())
  eq.signal(77, 2)
end
"#
            ),
        )
        .unwrap();
        std::fs::write(
            dir.join("global/player.lua"),
            r#"
local function near(v, s) return v > s - 10 and v <= s end
function event_signal(e)
  local function say(k, ...)
    local v = {}
    for _, a in ipairs({...}) do v[#v + 1] = tostring(a) end
    e.self:SetEntityVariable(k, table.concat(v, ' '))
  end
  local c = e.self
  if e.signal == 2 then
    c:AddExpeditionLockout('Mult', 'script', 100)
    return
  end
  c:AddExpeditionLockout('Other', 'A', 600)
  say('add', c:HasExpeditionLockout('Other', 'A'), c:GetExpeditionLockouts('Other')['A'] ~= nil)
  c:AddExpeditionLockoutDuration('Other', 'A', 1000)
  say('longer', near(c:GetExpeditionLockouts('Other')['A'], 1600))
  c:RemoveExpeditionLockout('Other', 'A')
  say('remove', c:HasExpeditionLockout('Other', 'A'))
  c:AddExpeditionLockout('Other', 'A', 600)
  c:RemoveAllExpeditionLockouts('Other')
  say('removeall', c:HasExpeditionLockout('Other', 'A'))
  -- a removal does not undo an add that follows it
  c:AddExpeditionLockout('Other', 'B', 600)
  say('kept', c:HasExpeditionLockout('Other', 'B'))
  c:AddExpeditionLockout('Other', 'C', 600)
  c:AddExpeditionLockoutDuration('Other', 'C', 1000)
end
"#,
        )
        .unwrap();
        s.quests = Some(crate::quest::Quests::start(
            vec![dir.clone()],
            vec![],
            "qeynos2",
            0,
            s.spells.valid(),
            std::collections::HashMap::new(),
            (2, 0, "North Qeynos".into()),
            None,
        ));
        s.quests
            .as_ref()
            .unwrap()
            .set_instance_backend(crate::quest_instances::InstanceCfg {
                db: db.clone(),
                rules: s.rules.clone(),
                zones: [("qeynos2".to_string(), 2)].into(),
            });
        s.quest_event_player(crate::quest::Event::Signal, cid, "1");
        s.quest_flush().await;
        s.quest_event_npc(crate::quest::Event::Signal, nid, None, "1", 0, &[]);
        s.quest_flush().await;
        // the signal it sent itself is due on the next pass
        s.quest_process().await;
        s.quest_flush().await;

        let said = |id: u16, keys: &[&str]| -> Vec<String> {
            keys.iter()
                .map(|k| {
                    let v = s.quest_prox.npc_vars.get(&(id, k.to_string()));
                    format!("{k}: {}", v.map_or("-", String::as_str))
                })
                .collect()
        };
        assert_eq!(
            said(cid, &["add", "longer", "remove", "removeall", "kept"]),
            [
                "add: true true",
                "longer: true",
                "remove: false",
                "removeall: false",
                "kept: true",
            ]
        );
        assert_eq!(
            said(
                nid,
                &[
                    "add", "longer", "update", "remove", "replay", "replayd", "locked", "seconds",
                    "members", "later",
                ]
            ),
            [
                "add: true true Boss",
                "longer: true",
                "update: true false",
                "remove: false",
                "replay: true",
                "replayd: true",
                "locked: true",
                "seconds: true",
                "members: 0",
                "later: true Boss,Replay Timer",
            ]
        );
        let sent: Vec<Vec<u8>> = std::iter::from_fn(|| to_world.try_recv().ok())
            .filter_map(|m| match eq_servertalk::parse_message(&m[5..]) {
                Some((crate::dz::OP_DZ_SET_SECONDS_REMAINING, d)) => Some(d.to_vec()),
                _ => None,
            })
            .collect();
        assert_eq!(sent, [[id.to_le_bytes(), 100u32.to_le_bytes()].concat()]);
        let instance = db.dz_load(id).await.unwrap().duration;
        assert_eq!(instance, 3600, "the zone does not write the instance");
        // carried out once: one row of each, the character's own rows too
        let zone = s.dzs.get(&id).unwrap();
        assert_eq!(zone.lockouts.len(), 2);
        assert!(zone.locked && zone.members.is_empty());
        let mut c = db.conn().await.unwrap();
        for (table, rows) in [("dynamic_zone_lockouts", 2), ("character_expedition_lockouts", 4)] {
            let n: Option<u32> = c
                .query_first(format!("SELECT COUNT(*) FROM {}", db.t(table)))
                .await
                .unwrap();
            assert_eq!(n, Some(rows), "{table}");
        }
        // an instance past its time is still this dynamic zone: a change is made to its rows, not to the state
        // before the event, which still has the member
        db.dz_add_member(&dz, a.0).await;
        s.dz_reload(id).await;
        c.query_drop(format!("UPDATE {} SET duration = 0", db.t("instance_list")))
            .await
            .unwrap();
        s.quest_event_npc(crate::quest::Event::Signal, nid, None, "3", 0, &[]);
        s.quest_flush().await;
        for (table, rows) in [("dynamic_zone_lockouts", 1), ("character_expedition_lockouts", 0)] {
            let n: Option<u32> = c
                .query_first(format!(
                    "SELECT COUNT(*) FROM {} WHERE event_name = 'After'",
                    db.t(table)
                ))
                .await
                .unwrap();
            assert_eq!(n, Some(rows), "{table}");
        }
        // the zone's half does not write again: a second write would make it 2600
        let n: Option<u32> = c
            .query_first(format!(
                "SELECT duration FROM {} WHERE event_name = 'C'",
                db.t("character_expedition_lockouts")
            ))
            .await
            .unwrap();
        assert_eq!(n, Some(1600));
        // every new lockout is scaled by the multiplier and has a uuid (DzLockout::Create)
        s.rules.set("Expedition:LockoutDurationMultiplier", "2.0");
        db.dz_add_member(&dz, a.0).await;
        s.dz_reload(id).await;
        s.quest_event_player(crate::quest::Event::Signal, cid, "2");
        s.quest_event_npc(crate::quest::Event::Signal, nid, None, "4", 0, &[]);
        s.quest_flush().await;
        s.quest_do(eq_quest_lua::HostAction::MobOp {
            id: cid.into(),
            op: eq_quest_lua::MobOp::AddDzLockout {
                expedition: "Mult".into(),
                event: "zone".into(),
                seconds: 100,
                uuid: String::new(),
            },
        })
        .await;
        let rows: Vec<(String, u32, bool)> = c
            .query(format!(
                "SELECT event_name, duration, from_expedition_uuid <> '' FROM {}
                 WHERE event_name IN ('New', 'script', 'zone') ORDER BY event_name",
                db.t("character_expedition_lockouts")
            ))
            .await
            .unwrap();
        let want = ["New", "script", "zone"].map(|e| (e.to_string(), 200, true));
        assert_eq!(rows, want);
        let n: Option<u32> = c
            .query_first(format!(
                "SELECT duration FROM {} WHERE event_name = 'New'",
                db.t("dynamic_zone_lockouts")
            ))
            .await
            .unwrap();
        assert_eq!(n, Some(200), "the expedition's own row");
        let _ = std::fs::remove_dir_all(&dir);
    })
    .await;
}

/// DynamicZone::HandleLockoutUpdate / HandleLockoutDuration (zone/dynamic_zone.cpp:1543-1610): in the dz's own
/// instance an added or longer lockout reaches the players who are no members too, never a removal; whether the
/// change was made here or in another zone.
#[tokio::test]
async fn lockouts_reach_non_members_inside_the_instance() {
    use crate::client::{Client, ClientState, ConnState};
    use eq_quest_lua::DzOpKind::*;

    let Some(chars) = two_characters().await else {
        eprintln!("test database does not have 2 characters, skipping");
        return;
    };
    let filter = format!("id = {}", chars[0].0);
    let tables: Vec<(&str, &str)> = vec![
        ("character_data", filter.as_str()),
        ("instance_list", ""),
        ("instance_list_player", ""),
        ("respawn_times", ""),
        ("spawn_condition_values", ""),
        ("dynamic_zones", ""),
        ("dynamic_zone_members", ""),
        ("dynamic_zone_lockouts", ""),
        ("character_expedition_lockouts", ""),
        ("data_buckets", ""),
    ];
    let a = chars[0].clone();
    // no members row for these two: one stands in the instance, the other outside
    const INSIDE: u32 = 990_001;
    const OUTSIDE: u32 = 990_002;
    with_scratch(&tables, move |db| async move {
        let mut dz = Dz {
            kind: crate::dz_db::DZ_TYPE_EXPEDITION,
            name: "Exp".into(),
            min_players: 1,
            max_players: 6,
            zone_id: 2,
            duration: 3600,
            leader: DzMember {
                id: a.0,
                name: a.1.clone(),
                status: status::ONLINE,
            },
            ..Default::default()
        };
        let id = db.dz_create(&mut dz, &Rules::default()).await;
        assert!(id > 0 && dz.instance_id > 0);
        db.dz_add_member(&dz, a.0).await;

        let zone = async |instance: u32, ids: &[u32]| {
            let (mut s, _) =
                crate::itest::server(0, db.clone(), vec![crate::itest::test_zone_row()]);
            let mut z = crate::zone::Zone::new(&s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0);
            z.instance_id = instance as _;
            s.zone = Some(z);
            s.dz_reload(id).await;
            for &char_id in ids {
                let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
                c.client_state = ClientState::Connected;
                c.conn_state = ConnState::ClientConnectFinished;
                c.character_id = char_id;
                s.entity.add_client(c);
            }
            let (link, to_world) = crate::servertalk::test_link();
            s.world = link;
            (s, to_world)
        };
        let (mut inside, _w) = zone(dz.instance_id, &[a.0, INSIDE]).await;
        let (mut outside, mut to_world) = zone(0, &[OUTSIDE]).await;

        let mut c = db.conn().await.unwrap();
        let sql = format!(
            "SELECT character_id, duration FROM {} WHERE event_name = ? ORDER BY character_id",
            db.t("character_expedition_lockouts")
        );
        let mut rows = async |event: &str| -> Vec<(u32, u32)> {
            c.exec(sql.as_str(), (event,)).await.unwrap()
        };
        let longer = |event: &str| AddLockoutDuration {
            event: event.into(),
            seconds: 1000,
            members_only: false,
        };
        let add = |event: &str| AddLockout {
            event: event.into(),
            seconds: 600,
        };

        // the change is made in the instance
        inside.dz_apply_op(id, add("Boss")).await;
        assert_eq!(rows("Boss").await, [(a.0, 600), (INSIDE, 600)]);
        inside.dz_apply_op(id, longer("Boss")).await;
        assert_eq!(rows("Boss").await, [(a.0, 1600), (INSIDE, 1600)]);
        inside.dz_apply_op(id, RemoveLockout("Boss".into())).await;
        assert_eq!(rows("Boss").await, [(INSIDE, 1600)]);

        // the change is made in another zone, and the instance hears of it from world
        let mut relay = async |outside: &mut crate::Server, inside: &mut crate::Server, op| {
            outside.dz_apply_op(id, op).await;
            while let Ok(m) = to_world.try_recv() {
                if let Some((op, d)) = eq_servertalk::parse_message(&m[5..]) {
                    inside.world_handle_dz_message(op, d).await;
                }
            }
        };
        relay(&mut outside, &mut inside, add("Trash")).await;
        assert_eq!(rows("Trash").await, [(a.0, 600), (INSIDE, 600)]);
        assert_eq!(cached(&inside, id, "Trash"), Some(600));
        relay(&mut outside, &mut inside, longer("Trash")).await;
        assert_eq!(cached(&inside, id, "Trash"), Some(1600));
        assert_eq!(rows("Trash").await, [(a.0, 1600), (INSIDE, 1600)]);
        let update = UpdateLockoutDuration {
            event: "Trash".into(),
            seconds: 100,
            members_only: true,
        };
        relay(&mut outside, &mut inside, update).await;
        assert_eq!(rows("Trash").await, [(a.0, 100), (INSIDE, 100)]);
        assert_eq!(cached(&inside, id, "Trash"), Some(1600));
        relay(&mut outside, &mut inside, RemoveLockout("Trash".into())).await;
        assert_eq!(cached(&inside, id, "Trash"), None);
        assert_eq!(rows("Trash").await, [(INSIDE, 100)]);

        // RemoveLockout("") is the event with no name, not every event of the expedition
        relay(&mut outside, &mut inside, add("Keep")).await;
        relay(&mut outside, &mut inside, RemoveLockout(String::new())).await;
        assert_eq!(rows("Keep").await, [(a.0, 600), (INSIDE, 600)]);

        // AddLockoutTime scales the added seconds for the expedition's own row too
        outside
            .rules
            .set("Expedition:LockoutDurationMultiplier", "2.0");
        relay(&mut outside, &mut inside, add("Twice")).await;
        relay(&mut outside, &mut inside, longer("Twice")).await;
        let l = outside.dzs[&id]
            .lockouts
            .iter()
            .find(|l| l.event == "Twice");
        assert_eq!(l.map(|l| l.duration), Some(3200));
        outside
            .rules
            .set("Expedition:LockoutDurationMultiplier", "1.0");

        // every member is removed before the instance hears of the changes: they are still the ones it knows,
        // whichever message comes first (C++ changes its cached m_members on member messages only), and none gets
        // the duration a second time
        outside.dz_apply_op(id, SetLocked(true, 0, 15)).await;
        outside.dz_apply_op(id, longer("Last")).await;
        relay(&mut outside, &mut inside, RemoveAllMembers).await;
        assert_eq!(rows("Last").await, [(a.0, 1000), (INSIDE, 1000)]);
    })
    .await;
}

/// The duration of the zone's own copy of an expedition lockout
fn cached(s: &crate::Server, dz_id: u32, event: &str) -> Option<u32> {
    let l = s.dzs[&dz_id].lockouts.iter().find(|l| l.event == event);
    l.map(|l| l.duration)
}

/// A database that fails: the zone keeps its own copy of the change (scripts see it) and reads from it, and a
/// failed write is never made late. A row another zone removed does not come back with its old values.
#[tokio::test]
async fn a_script_lockout_survives_a_database_failure() {
    use std::sync::Arc;

    use eq_quest_lua::DzOpKind::*;

    use crate::npc::Npc;
    use crate::npc_types::NpcType;

    let Some(chars) = two_characters().await else {
        eprintln!("test database does not have 2 characters, skipping");
        return;
    };
    let filter = format!("id = {}", chars[0].0);
    let tables: Vec<(&str, &str)> = vec![
        ("character_data", filter.as_str()),
        ("instance_list", ""),
        ("instance_list_player", ""),
        ("respawn_times", ""),
        ("spawn_condition_values", ""),
        ("dynamic_zones", ""),
        ("dynamic_zone_members", ""),
        ("dynamic_zone_lockouts", ""),
        ("character_expedition_lockouts", ""),
        ("data_buckets", ""),
    ];
    let a = chars[0].clone();
    with_scratch(&tables, move |db| async move {
        let mut dz = Dz {
            kind: crate::dz_db::DZ_TYPE_EXPEDITION,
            name: "Exp".into(),
            min_players: 1,
            max_players: 6,
            zone_id: 2,
            duration: 3600,
            leader: DzMember {
                id: a.0,
                name: a.1.clone(),
                status: status::ONLINE,
            },
            ..Default::default()
        };
        let id = db.dz_create(&mut dz, &Rules::default()).await;
        assert!(id > 0);
        db.dz_add_member(&dz, a.0).await;

        let (mut s, _) = crate::itest::server(0, db.clone(), vec![crate::itest::test_zone_row()]);
        s.zone = Some(crate::zone::Zone::new(
            &s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0,
        ));
        s.dz_reload(id).await;
        let npc_type = NpcType {
            npc_id: 77,
            ..Default::default()
        };
        let nid = s.add_npc(Npc::new(Arc::new(npc_type), 0, [0.0; 4], None));
        let dir = std::env::temp_dir().join(format!("zz_dz_db_fail_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("global")).unwrap();
        std::fs::write(
            dir.join("global/global_npc.lua"),
            format!(
                r#"
function event_signal(e)
  if e.signal == 1 then
    held = eq.get_expedition_by_dz_id({id})
  elseif e.signal == 2 then
    held:AddLockout('Boss', 600)
  elseif e.signal == 4 then
    held:AddLockout('Same', 600)
  elseif e.signal == 5 then
    held:AddLockout('Gone', 600)
  elseif e.signal == 6 then
    if held:HasLockout('Gone') then held:AddLockout('Seen', 60) end
  elseif e.signal == 7 then
    if held:HasLockout('Boss') then held:AddLockout('Read', 60) end
  else
    held:AddLockoutDuration('Trash', 1000)
  end
end
"#
            ),
        )
        .unwrap();
        s.quests = Some(crate::quest::Quests::start(
            vec![dir.clone()],
            vec![],
            "qeynos2",
            0,
            s.spells.valid(),
            std::collections::HashMap::new(),
            (2, 0, "North Qeynos".into()),
            None,
        ));
        s.quests
            .as_ref()
            .unwrap()
            .set_instance_backend(crate::quest_instances::InstanceCfg {
                db: db.clone(),
                rules: s.rules.clone(),
                zones: [("qeynos2".to_string(), 2)].into(),
            });
        let mut c = db.conn().await.unwrap();
        // renames the table away (every query on it fails) or back
        let mut away = async |table: &str, away: bool| {
            let (from, to) = (db.t(table), format!("{}_away", db.t(table)));
            let (from, to) = if away { (from, to) } else { (to, from) };
            c.query_drop(format!("RENAME TABLE {from} TO {to}"))
                .await
                .unwrap();
        };
        let rows = async |table: &str, event: &str| -> Vec<u32> {
            let sql = format!("SELECT duration FROM {} WHERE event_name = ?", db.t(table));
            let mut c = db.conn().await.unwrap();
            c.exec(sql, (event,)).await.unwrap()
        };
        let signal = |s: &mut crate::Server, n: &str| {
            s.quest_event_npc(crate::quest::Event::Signal, nid, None, n, 0, &[]);
        };
        signal(&mut s, "1");
        s.quest_flush().await;

        // the other zones are told the expire time that was written, not one taken when the zone hears of it
        let (link, mut to_world) = crate::servertalk::test_link();
        s.world = link;
        signal(&mut s, "4");
        tokio::time::sleep(std::time::Duration::from_millis(1100)).await;
        let seq = s.connect_seq.load(std::sync::atomic::Ordering::Relaxed);
        s.quest_flush().await;
        assert!(s.connect_seq.load(std::sync::atomic::Ordering::Relaxed) > seq);
        let written = s.dzs[&id].lockouts.iter().find(|l| l.event == "Same");
        let written = written.expect("written").expire_time;
        let mut announced = None;
        while let Ok(m) = to_world.try_recv() {
            if let Some((crate::dz::OP_DZ_LOCKOUT, d)) = eq_servertalk::parse_message(&m[5..]) {
                announced = Some(i64::from_le_bytes(d[20..28].try_into().unwrap()));
            }
        }
        assert_eq!(announced, Some(written));

        // the script's load of the dynamic zone fails, once
        away("dynamic_zones", true).await;
        signal(&mut s, "2");
        away("dynamic_zones", false).await;
        s.quest_flush().await;
        assert_eq!(rows("dynamic_zone_lockouts", "Boss").await, [600]);
        assert_eq!(rows("character_expedition_lockouts", "Boss").await, [600]);

        // a failed read: the getters answer from the zone's copy, and what follows is written at once
        away("dynamic_zones", true).await;
        signal(&mut s, "7");
        away("dynamic_zones", false).await;
        assert_eq!(rows("dynamic_zone_lockouts", "Read").await, [60]);
        s.quest_flush().await;

        // one of the two writes fails: the other one stands, and the failed one is not made late
        away("character_expedition_lockouts", true).await;
        signal(&mut s, "3");
        s.quest_flush().await;
        away("character_expedition_lockouts", false).await;
        s.process().await;
        assert_eq!(rows("dynamic_zone_lockouts", "Trash").await, [1000]);
        assert!(
            rows("character_expedition_lockouts", "Trash")
                .await
                .is_empty()
        );

        // both writes fail: the script still sees the lockout, after a reload too
        let mut c = db.conn().await.unwrap();
        let refused = ["dynamic_zone_lockouts", "character_expedition_lockouts"];
        for (i, table) in refused.iter().enumerate() {
            let sql = format!(
                "CREATE TRIGGER {}_{i} BEFORE INSERT ON {} FOR EACH ROW BEGIN \
                 IF NEW.event_name = 'Gone' THEN SIGNAL SQLSTATE '45000'; END IF; END",
                db.t("gone"),
                db.t(table)
            );
            c.query_drop(sql).await.unwrap();
        }
        signal(&mut s, "5");
        s.quest_flush().await;
        s.dz_reload(id).await;
        signal(&mut s, "6");
        s.quest_flush().await;
        assert!(rows("dynamic_zone_lockouts", "Gone").await.is_empty());
        assert_eq!(rows("dynamic_zone_lockouts", "Seen").await, [60]);

        // a reduction by more than is left ends the lockout at its start
        let trash = |s: &crate::Server| {
            let l = s.dzs[&id].lockouts.iter().find(|l| l.event == "Trash");
            let l = l.expect("cached").clone();
            (l.expire_time, l.duration)
        };
        let (expire, duration) = trash(&s);
        let change = |seconds| AddLockoutDuration {
            event: "Trash".into(),
            seconds,
            members_only: false,
        };
        s.dz_apply_op(id, change(-5000)).await;
        assert_eq!(trash(&s), (expire - i64::from(duration), 0));

        assert_eq!(rows("dynamic_zone_lockouts", "Trash").await, [0]);

        // another zone removes a character's row while a duration is added to it: the row written is this zone's
        // lockout, not the removed one plus the addition
        let mine = s.dzs[&id].lockouts.iter().find(|l| l.event == "Trash");
        let mine = crate::dz_db::DzLockout {
            duration: 700,
            ..mine.expect("cached").clone()
        };
        db.dz_add_character_lockout(&[a.0], &mine).await;
        let rows_of = db.t("character_expedition_lockouts");
        for sql in [
            format!("UPDATE {rows_of} SET duration = 5000 WHERE event_name = 'Trash'"),
            "BEGIN".into(),
            format!("DELETE FROM {rows_of} WHERE event_name = 'Trash'"),
        ] {
            c.query_drop(sql).await.unwrap();
        }
        let ids = [a.0];
        tokio::join!(
            db.dz_add_character_lockout_duration(&ids, &mine, 100),
            async {
                tokio::time::sleep(std::time::Duration::from_millis(500)).await;
                c.query_drop("COMMIT").await.unwrap();
            }
        );
        assert_eq!(rows("character_expedition_lockouts", "Trash").await, [700]);
        let _ = std::fs::remove_dir_all(&dir);
    })
    .await;
}

/// An instance that runs out sends those inside to the expedition's safe return, not to their bind point, and a
/// zone elsewhere keeps the emptied expedition until world deletes it. Before, the reload after "remove all
/// members" dropped a dynamic zone whose instance had expired.
#[tokio::test]
async fn an_expired_instance_sends_its_players_to_the_safe_return() {
    use crate::client::{Client, ClientState, ConnState};

    let Some(chars) = two_characters().await else {
        eprintln!("test database does not have 2 characters, skipping");
        return;
    };
    let filter = format!("id = {}", chars[0].0);
    let tables: Vec<(&str, &str)> = vec![
        ("character_data", filter.as_str()),
        ("instance_list", ""),
        ("instance_list_player", ""),
        ("respawn_times", ""),
        ("spawn_condition_values", ""),
        ("dynamic_zones", ""),
        ("dynamic_zone_members", ""),
        ("dynamic_zone_lockouts", ""),
        ("character_expedition_lockouts", ""),
        ("character_corpses", ""),
        ("data_buckets", ""),
        ("zone_state_spawns", ""),
    ];
    let a = chars[0].0;
    with_scratch(&tables, move |db| async move {
        // no leader: the safe return does not depend on one
        let mut dz = Dz {
            kind: crate::dz_db::DZ_TYPE_EXPEDITION,
            name: "Exp".into(),
            min_players: 1,
            max_players: 6,
            zone_id: 2,
            duration: 3600,
            ..Default::default()
        };
        let id = db.dz_create(&mut dz, &Rules::default()).await;
        assert!(id > 0 && dz.instance_id > 0);
        db.dz_add_member(&dz, a).await;
        let safe = crate::dz_db::DzLoc {
            zone_id: 4,
            x: 11.0,
            y: 22.0,
            z: 33.0,
            heading: 0.0,
        };
        db.dz_set_safe_return(id, &safe).await;

        let zone = async |instance: u32| {
            let (mut s, _) =
                crate::itest::server(0, db.clone(), vec![crate::itest::test_zone_row()]);
            let mut z = crate::zone::Zone::new(&s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0);
            z.instance_id = instance as _;
            s.zone = Some(z);
            s.dz_reload(id).await;
            s
        };
        let mut inside = zone(dz.instance_id).await;
        let mut elsewhere = zone(0).await;
        let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &inside.rules);
        c.client_state = ClientState::Connected;
        c.conn_state = ConnState::ClientConnectFinished;
        c.character_id = a;
        let cid = inside.entity.add_client(c);

        let mut c = db.conn().await.unwrap();
        c.query_drop(format!(
            "UPDATE {} SET start_time = 1, duration = 1",
            db.t("instance_list")
        ))
        .await
        .unwrap();
        drop(c);
        inside.zone.as_mut().unwrap().instance_timer = Some(crate::timer::Timer::new(1));
        crate::timer::set_for_test(crate::timer::current_time() + 1000);
        // the other zone hears of the removal while the rows are still there
        elsewhere.dz_reload(id).await;
        assert!(inside.zone_instance_process().await);

        let c = &inside.entity.clients[&cid];
        assert_eq!(c.zonesummon_id, 4);
        assert_eq!(c.zone_summon_location[..3], [11.0, 22.0, 33.0]);
        assert!(elsewhere.dzs.contains_key(&id));
    })
    .await;
}

/// ExpeditionRequest::IsPlayerCountValidated: a script's GM flag alone does not skip the player counts, the
/// status rule does too (the zone says whether the requester passes both).
#[tokio::test]
async fn a_scripts_gm_flag_alone_does_not_bypass_the_expedition_player_counts() {
    let Some(chars) = two_characters().await else {
        eprintln!("test database does not have 2 characters, skipping");
        return;
    };
    let filter = format!("id = {}", chars[0].0);
    let tables: Vec<(&str, &str)> = vec![
        ("character_data", filter.as_str()),
        ("instance_list", ""),
        ("instance_list_player", ""),
        ("respawn_times", ""),
        ("spawn_condition_values", ""),
        ("dynamic_zones", "1 = 0"),
        ("dynamic_zone_members", "1 = 0"),
        ("dynamic_zone_lockouts", "1 = 0"),
        ("character_expedition_lockouts", "1 = 0"),
    ];
    let a = chars[0].clone();
    with_scratch(&tables, move |db| async move {
        let cfg = crate::quest_instances::InstanceCfg {
            db: db.clone(),
            rules: Rules::default(),
            zones: Default::default(),
        };
        let call = eq_quest_lua::ExpCall::Create {
            requester: 1,
            character_id: a.0,
            character_name: a.1.clone(),
            gm: true,
            zone: "2".into(),
            version: 0,
            duration: 60,
            name: "Test Expedition".into(),
            min_players: 2,
            max_players: 6,
            disable_messages: false,
        };
        let (again, refused) = (call.clone(), call.clone());
        let party = crate::dz_db::Party::solo(&a.1);
        let (reply, actions) =
            crate::quest_instances::run_expedition(&cfg.db, &cfg, call, Some(party)).await;
        assert_eq!(reply.id, 0, "{actions:?}");

        // the zone says the requester passes both: made, and the leader is told why
        let party = crate::dz_db::Party {
            gm_bypass: true,
            ..crate::dz_db::Party::solo(&a.1)
        };
        let (reply, actions) =
            crate::quest_instances::run_expedition(&cfg.db, &cfg, again, Some(party)).await;
        assert_ne!(reply.id, 0, "{actions:?}");
        assert!(
            format!("{actions:?}").contains("Your GM Status allows you"),
            "{actions:?}"
        );

        // refused for a conflict (they already belong to one): the counts are never looked at, no notice
        let party = crate::dz_db::Party {
            gm_bypass: true,
            ..crate::dz_db::Party::solo(&a.1)
        };
        let (reply, actions) =
            crate::quest_instances::run_expedition(&cfg.db, &cfg, refused, Some(party)).await;
        assert_eq!(reply.id, 0, "{actions:?}");
        assert!(
            !format!("{actions:?}").contains("Your GM Status allows you"),
            "{actions:?}"
        );
    })
    .await;
}

/// `IsPlayerCountValidated`'s bypass: the GM flag and the status of the rule, both.
#[tokio::test]
async fn only_a_gm_with_the_rules_status_bypasses_the_player_counts() {
    let (mut s, client, _) = crate::spell_effects::tests::zone_fixture();
    let c = s.entity.clients.get_mut(&client).unwrap();
    let name = String::from_utf8_lossy(&c.name).to_string();
    c.pp.gm = 1;
    c.admin = 0;
    assert!(!s.dz_party(&name).gm_bypass);
    s.entity.clients.get_mut(&client).unwrap().admin = 255;
    assert!(s.dz_party(&name).gm_bypass);
}

/// DynamicZone::TryCreate: a party larger than the expedition is told who did not fit, silent request or not.
#[tokio::test]
async fn a_party_larger_than_the_expedition_is_told_not_all_were_added() {
    let Some(chars) = two_characters().await else {
        eprintln!("test database does not have 2 characters, skipping");
        return;
    };
    let filter = format!("id IN ({},{})", chars[0].0, chars[1].0);
    let tables: Vec<(&str, &str)> = vec![
        ("character_data", filter.as_str()),
        ("instance_list", ""),
        ("instance_list_player", ""),
        ("respawn_times", ""),
        ("spawn_condition_values", ""),
        ("dynamic_zones", "1 = 0"),
        ("dynamic_zone_members", "1 = 0"),
        ("dynamic_zone_lockouts", "1 = 0"),
        ("character_expedition_lockouts", "1 = 0"),
    ];
    let (a, b) = (chars[0].clone(), chars[1].clone());
    with_scratch(&tables, move |db| async move {
        let cfg = crate::quest_instances::InstanceCfg {
            db: db.clone(),
            rules: Rules::default(),
            zones: Default::default(),
        };
        let call = eq_quest_lua::ExpCall::Create {
            requester: 1,
            character_id: a.0,
            character_name: a.1.clone(),
            gm: false,
            zone: "2".into(),
            version: 0,
            duration: 60,
            name: "Test Expedition".into(),
            min_players: 1,
            max_players: 1,
            disable_messages: true,
        };
        let party = crate::dz_db::Party {
            names: vec![a.1.clone(), b.1.clone()],
            ..crate::dz_db::Party::solo(&a.1)
        };
        let (reply, actions) =
            crate::quest_instances::run_expedition(&cfg.db, &cfg, call, Some(party)).await;
        assert_ne!(reply.id, 0, "{actions:?}");
        let told = "Not all players in your group were added to the expedition. The expedition can take a \
                    maximum of 1 players, and your group has 2.";
        assert!(format!("{actions:?}").contains(told), "{actions:?}");
    })
    .await;
}
