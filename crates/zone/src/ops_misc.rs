//! The low use client opcodes of zone/client_packet.cpp: `Handle_OP_PVPLeaderBoardRequest`,
//! `Handle_OP_PVPLeaderBoardDetailsRequest`, `Handle_OP_DzChooseZoneReply`, `Handle_OP_Report`
//! (`Database::AddReport`), `Handle_OP_Bug` (`Client::RegisterBug`) and
//! `Handle_OP_PDeletePetition`.
//!
//! Not ported: the PVP leaderboard keeps no statistics upstream either (both replies are empty
//! structs), the Lua `RegisterBug` hook, the saylink of the bug notice (plain text), and the
//! queue update to the GMs after a petition delete (the petitions table is the list; the
//! petition opcodes of `zone/gm-opcodes` own the broadcast).

use eq_db_repos::tables::{bug_reports::BugReports, petitions::Petitions, reports::Reports};
use eq_rof2::ops::*;

use crate::Server;
use crate::chat::clean_mob_name;
use crate::db::ok;
use crate::log;

/// Chat::White, Chat::System, Chat::Yellow, AccountStatus::QuestTroupe
const WHITE: u32 = 0;
const SYSTEM: u32 = 335;
const YELLOW: u32 = 15;
const RED: u32 = 13;
const STATUS_QUEST_TROUPE: u32 = 80;
const REPORT_ONCE: u32 = 12945;
const PETITION_NO_DELETE: u32 = 5053;
const PETITION_DELETED: u32 = 5054;
/// PVPLeaderBoardRequest_Struct, PVPLeaderBoard_Struct, PVPLeaderBoardDetailsRequest_Struct,
/// PVPLeaderBoardDetailsReply_Struct, BugReport_Struct
const PVP_REQUEST_SIZE: usize = 4;
const PVP_BOARD_SIZE: usize = 8024;
const PVP_DETAILS_REQUEST_SIZE: usize = 68;
const PVP_DETAILS_REPLY_SIZE: usize = 168;
const BUG_REPORT_SIZE: usize = 8740;
/// the RoF2 client version id and name of the bug table
const CLIENT_VERSION_ROF2: u32 = 7;

fn text(b: &[u8]) -> String {
    eq_db_repos::latin1_decode(&b[..b.iter().position(|c| *c == 0).unwrap_or(b.len())])
}

fn u32_at(d: &[u8], at: usize) -> u32 {
    u32::from_le_bytes([d[at], d[at + 1], d[at + 2], d[at + 3]])
}

fn f32_at(d: &[u8], at: usize) -> f32 {
    f32::from_bits(u32_at(d, at))
}

/// The body of `OP_Report`: `reported|reporter|text`, the text ends at a NUL (or the end), a
/// line feed stays one. Returns (reporter, reported, text).
fn parse_report(d: &[u8]) -> (String, String, String) {
    let (mut reported, mut reporter, mut lines) = (vec![], vec![], vec![]);
    let mut mode = 0;
    for &b in d {
        if mode < 2 {
            match (b, mode) {
                (b'|', _) => mode += 1,
                (_, 0) => reported.push(b),
                _ => reporter.push(b),
            }
        } else if b == 0 {
            break;
        } else {
            lines.push(b);
        }
    }
    let s = |b: &[u8]| eq_db_repos::latin1_decode(b);
    (s(&reporter), s(&reported), s(&lines))
}

impl Server {
    /// `Handle_OP_PVPLeaderBoardRequest`: the sort type; the answer is an empty board.
    pub(crate) fn handle_pvp_leaderboard_request(&mut self, id: u16, d: &[u8]) {
        if d.len() != PVP_REQUEST_SIZE {
            log!(
                Debug,
                "Size mismatch in OP_PVPLeaderBoardRequest expected [{PVP_REQUEST_SIZE}] got [{}]",
                d.len()
            );
            return;
        }
        if let Some(c) = self.cl(id) {
            c.queue(OP_PVPLeaderBoardReply, vec![0; PVP_BOARD_SIZE]);
        }
    }

    /// `Handle_OP_PVPLeaderBoardDetailsRequest`: the answer is empty.
    pub(crate) fn handle_pvp_leaderboard_details_request(&mut self, id: u16, d: &[u8]) {
        if d.len() != PVP_DETAILS_REQUEST_SIZE {
            log!(
                Debug,
                "Size mismatch in OP_PVPLeaderBoardDetailsRequest expected [{PVP_DETAILS_REQUEST_SIZE}] got [{}]",
                d.len()
            );
            return;
        }
        if let Some(c) = self.cl(id) {
            c.queue(
                OP_PVPLeaderBoardDetailsReply,
                vec![0; PVP_DETAILS_REPLY_SIZE],
            );
        }
    }

    /// `Handle_OP_DzChooseZoneReply`: DynamicZoneChooseZoneReply_Struct. The client picked one of
    /// its dynamic zones: the instance must be alive for the character and be one of theirs.
    pub(crate) async fn handle_dz_choose_zone_reply(&mut self, id: u16, d: &[u8]) {
        if d.len() < 28 {
            return;
        }
        let (zone, instance) = (
            u16::from_le_bytes([d[16], d[17]]),
            u16::from_le_bytes([d[18], d[19]]),
        );
        let Some(cid) = self.cl(id).map(|c| c.character_id) else {
            return;
        };
        log!(
            Debug,
            "Character [{cid}] chose DynamicZone [{zone}]:[{instance}] type: [{}] with system id: [{}]",
            u32_at(d, 20),
            u32_at(d, 24)
        );
        // live just no-ops an invalid choice without a message
        if instance == 0
            || !self
                .db
                .verify_instance_alive(instance, cid, &self.rules)
                .await
        {
            return;
        }
        let dz = self
            .dzs
            .values()
            .find(|z| {
                z.has_member(cid)
                    && z.zone_id == u32::from(zone)
                    && z.instance_id == u32::from(instance)
            })
            .map(|z| z.id);
        if let Some(dz) = dz {
            self.dz_move_pc_into(id, dz);
        }
    }

    /// `Handle_OP_Report` + `Database::AddReport`: one report per zone-in. The C++ escapes the three
    /// texts before the repository escapes them again; the same is kept.
    pub(crate) async fn handle_report(&mut self, id: u16, d: &[u8]) {
        let Some(c) = self.cl(id) else { return };
        if !c.can_use_report {
            c.message_string(SYSTEM, REPORT_ONCE);
            return;
        }
        c.can_use_report = false;
        let (reporter, reported, lines) = parse_report(d);
        let db = self.db.clone();
        let e = Reports {
            name: eq_db_repos::escape(&reporter),
            reported: eq_db_repos::escape(&reported),
            reported_text: eq_db_repos::escape(&lines),
            ..Default::default()
        };
        ok(
            async {
                let mut c = db.conn().await?;
                db.repo::<Reports>().insert_one(&mut c, e).await
            }
            .await,
            "AddReport",
        );
    }

    /// `Handle_OP_Bug` + `Client::RegisterBug`: BugReport_Struct (8740 bytes) into `bug_reports`,
    /// and the staff are told.
    pub(crate) async fn handle_bug(&mut self, id: u16, d: &[u8]) {
        if !self.rules.b("Bugs:ReportingSystemActive") {
            if let Some(c) = self.cl(id) {
                c.message(RED, "Bug reporting is disabled on this server.");
            }
            return;
        }
        if d.len() != BUG_REPORT_SIZE {
            log!(
                Error,
                "Wrong size of BugReport_Struct got {} expected {BUG_REPORT_SIZE}!",
                d.len()
            );
            return;
        }
        let zone = self
            .zone
            .as_ref()
            .map_or_else(String::new, |z| z.short_name.clone());
        let Some(c) = self.entity.clients.get(&id) else {
            return;
        };
        let name = text(&c.name);
        let reporter = text(&d[68..132]);
        let mask = u32_at(d, 536);
        let flag = |f: u32| i8::from(mask & f != 0);
        let b = BugReports {
            zone,
            client_version_id: CLIENT_VERSION_ROF2,
            client_version_name: "RoF2".into(),
            account_id: c.account_id,
            character_id: c.character_id,
            reporter_spoof: i8::from(
                eq_db_repos::latin1_decode(&clean_mob_name(&c.name)) != reporter,
            ),
            character_name: name,
            category_id: u32_at(d, 0),
            category_name: text(&d[4..68]),
            reporter_name: reporter,
            ui_path: text(&d[164..292]),
            pos_x: f32_at(d, 292),
            pos_y: f32_at(d, 296),
            pos_z: f32_at(d, 300),
            heading: u32_at(d, 304),
            time_played: u32_at(d, 312),
            target_id: u32_at(d, 324),
            target_name: text(&d[472..536]),
            optional_info_mask: mask,
            // Bug::InformationFlag: Repeatable 1, Crash 2, TargetInfo 4, CharacterFlags 8, Unknown 16
            _can_duplicate: flag(1),
            _crash_bug: flag(2),
            _target_info: flag(4),
            _character_flags: flag(8),
            _unknown_value: flag(16),
            bug_report: text(&d[2592..4642]),
            system_info: text(&d[4642..8740]),
            ..Default::default()
        };
        let who = eq_db_repos::latin1_decode(&clean_mob_name(&c.name));
        // LuaParser::RegisterBug: a Lua mod may take the report over (ignore_default)
        if self
            .mod_hook("RegisterBug", &[id], |_| bug_event(id, &b))
            .is_some_and(|o| o.ignore_default)
        {
            return;
        }
        let (account, cid) = (b.account_id, b.character_id);
        let (zone, report) = (b.zone.clone(), b.bug_report.clone());
        let db = self.db.clone();
        let n = ok(
            async {
                let mut c = db.conn().await?;
                db.repo::<BugReports>().insert_one(&mut c, b).await
            }
            .await,
            "RegisterBug",
        );
        if n.id == 0 {
            if let Some(c) = self.cl(id) {
                // the client sends the success message itself
                c.message(WHITE, "Failed to created your bug report.");
            }
            return;
        }
        log!(
            Info,
            "id [{}] report [{report}] account [{account}] name [{who}] charid [{cid}] zone [{zone}]",
            n.id
        );
        self.send_emote_message_min(
            None,
            0,
            STATUS_QUEST_TROUPE as i16,
            YELLOW,
            &format!(
                "{who} has created a new bug report, would you like to view it? (#bugs view {})",
                n.id
            ),
        );
    }

    /// `Handle_OP_PDeletePetition`: the character name of the petition to remove.
    pub(crate) async fn handle_pdelete_petition(&mut self, id: u16, d: &[u8]) {
        if d.len() < 2 {
            log!(
                Error,
                "Wrong size: OP_PDeletePetition, size=[{}], expected [2]",
                d.len()
            );
            return;
        }
        let name = text(d);
        let db = self.db.clone();
        let found: Vec<Petitions> = ok(
            async {
                let mut c = db.conn().await?;
                db.repo::<Petitions>()
                    .get_where(
                        &mut c,
                        &format!(
                            "`charname` = '{}' ORDER BY `petid`",
                            eq_db_repos::escape(&name)
                        ),
                    )
                    .await
            }
            .await,
            "DeletePetitionByCharName",
        );
        // the same right as OP_PetitionDelete: the owner's account or a GM (upstream takes any name)
        let Some((gm, account)) = self.cl(id).map(|c| {
            (
                c.get_gm() && c.admin >= crate::petitions::STATUS_QUEST_TROUPE,
                text(&c.account_name),
            )
        }) else {
            return;
        };
        // strcmp: the first of the list with exactly that name
        let deleted = match found
            .iter()
            .find(|p| p.charname == name && (gm || p.accountname == account))
        {
            Some(p) => {
                let petid = p.petid;
                async {
                    let mut c = db.conn().await?;
                    db.repo::<Petitions>()
                        .delete_where(&mut c, &format!("`petid` = {petid}"))
                        .await
                }
                .await
                .is_ok()
            }
            None => false,
        };
        if let Some(c) = self.cl(id) {
            c.message_string(
                WHITE,
                if deleted {
                    PETITION_DELETED
                } else {
                    PETITION_NO_DELETE
                },
            );
        }
    }
}

/// The event table of the `RegisterBug` mod hook (`LuaMod::RegisterBug`): the report's columns.
fn bug_event(id: u16, b: &BugReports) -> Vec<(&'static str, eq_quest_lua::ModVal)> {
    use eq_quest_lua::ModVal::{Mob, Num, Str};
    vec![
        ("self", Mob(eq_quest_lua::EntRef::client(u32::from(id)))),
        ("zone", Str(b.zone.clone())),
        ("client_version_id", Num(f64::from(b.client_version_id))),
        ("client_version_name", Str(b.client_version_name.clone())),
        ("account_id", Num(f64::from(b.account_id))),
        ("character_id", Num(f64::from(b.character_id))),
        ("character_name", Str(b.character_name.clone())),
        ("reporter_spoof", Num(f64::from(b.reporter_spoof))),
        ("category_id", Num(f64::from(b.category_id))),
        ("category_name", Str(b.category_name.clone())),
        ("reporter_name", Str(b.reporter_name.clone())),
        ("ui_path", Str(b.ui_path.clone())),
        ("pos_x", Num(f64::from(b.pos_x))),
        ("pos_y", Num(f64::from(b.pos_y))),
        ("pos_z", Num(f64::from(b.pos_z))),
        ("heading", Num(f64::from(b.heading))),
        ("time_played", Num(f64::from(b.time_played))),
        ("target_id", Num(f64::from(b.target_id))),
        ("target_name", Str(b.target_name.clone())),
        ("optional_info_mask", Num(f64::from(b.optional_info_mask))),
        ("_can_duplicate", Num(f64::from(b._can_duplicate))),
        ("_crash_bug", Num(f64::from(b._crash_bug))),
        ("_target_info", Num(f64::from(b._target_info))),
        ("_character_flags", Num(f64::from(b._character_flags))),
        ("_unknown_value", Num(f64::from(b._unknown_value))),
        ("bug_report", Str(b.bug_report.clone())),
        ("system_info", Str(b.system_info.clone())),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::client::{Client, ClientState, ConnState};

    fn fixture() -> (Server, u16) {
        crate::timer::set_for_test(0);
        let (mut s, _) = crate::itest::server(
            0,
            crate::itest::dead_db(),
            vec![crate::itest::test_zone_row()],
        );
        s.zone = Some(crate::zone::Zone::new(
            &s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0,
        ));
        let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
        c.client_state = ClientState::Connected;
        c.conn_state = ConnState::ClientConnectFinished;
        let id = s.entity.add_client(c);
        (s, id)
    }

    #[test]
    fn a_report_splits_at_the_bars_and_ends_at_a_nul() {
        let (reporter, reported, lines) = parse_report(b"Bad|Me|line one\nline two\0ignored");
        assert_eq!((reporter.as_str(), reported.as_str()), ("Me", "Bad"));
        assert_eq!(lines, "line one\nline two");
        // no text, a missing bar, nothing at all
        assert_eq!(
            parse_report(b"a|b"),
            ("b".into(), "a".into(), String::new())
        );
        assert_eq!(
            parse_report(b"abc"),
            (String::new(), "abc".into(), String::new())
        );
        assert_eq!(parse_report(b""), Default::default());
    }

    #[test]
    fn the_pvp_leaderboard_answers_empty_structs_and_only_the_right_size() {
        let (mut s, a) = fixture();
        s.handle_pvp_leaderboard_request(a, &[]);
        s.handle_pvp_leaderboard_request(a, &[0; 8]);
        s.handle_pvp_leaderboard_details_request(a, &[0; 67]);
        s.handle_pvp_leaderboard_details_request(a, &[0xff; 69]);
        assert!(s.cl(a).unwrap().outbox.is_empty());
        s.handle_pvp_leaderboard_request(a, &[1, 0, 0, 0]);
        s.handle_pvp_leaderboard_details_request(a, &[0xff; 68]);
        let out = &s.cl(a).unwrap().outbox;
        assert_eq!(out.len(), 2);
        assert_eq!((out[0].0, out[0].1.len()), (OP_PVPLeaderBoardReply, 8024));
        assert_eq!(
            (out[1].0, out[1].1.len()),
            (OP_PVPLeaderBoardDetailsReply, 168)
        );
        assert!(out[0].1.iter().all(|b| *b == 0));
    }

    #[tokio::test]
    async fn a_second_report_in_a_zone_is_refused() {
        let (mut s, a) = fixture();
        s.handle_report(a, b"x|y|z\0").await;
        assert!(!s.cl(a).unwrap().can_use_report);
        assert!(s.cl(a).unwrap().outbox.is_empty());
        s.handle_report(a, b"x|y|z\0").await;
        assert_eq!(s.cl(a).unwrap().outbox.len(), 1);
    }

    #[tokio::test]
    async fn hostile_bug_reports_petition_deletes_and_dz_choices_do_nothing() {
        let (mut s, a) = fixture();
        s.handle_bug(a, &[]).await;
        s.handle_bug(a, &vec![0xff; 8739]).await;
        s.handle_bug(a, &vec![0xff; 8741]).await;
        s.handle_pdelete_petition(a, &[]).await;
        s.handle_pdelete_petition(a, b"x").await;
        s.handle_dz_choose_zone_reply(a, &[]).await;
        s.handle_dz_choose_zone_reply(a, &[0xff; 27]).await;
        s.handle_dz_choose_zone_reply(a, &[0xff; 32]).await;
        s.handle_dz_choose_zone_reply(a, &[0; 32]).await;
        assert!(s.cl(a).unwrap().outbox.is_empty());
        // a delete of a petition nobody has says so
        s.handle_pdelete_petition(a, b"Nobody\0").await;
        assert_eq!(s.cl(a).unwrap().outbox.len(), 1);
    }

    /// A Lua mod's `RegisterBug` (LuaParser::RegisterBug) sees the report and, with `ignore_default`, keeps
    /// it out of the database (no "Failed to created" from the dead test database).
    #[tokio::test]
    async fn a_lua_mod_can_take_a_bug_report_over() {
        let (mut s, a) = fixture();
        let dir = crate::quest::tests::mods_dir(
            "bug",
            "function RegisterBug(e)
               e.self:Message(15, 'bug: ' .. e.bug_report .. ' in ' .. e.category_name)
               return { ignore_default = true }
             end",
        );
        crate::quest::tests::start_with_mods(&mut s, &dir);
        let mut d = vec![0; 8740];
        d[4..7].copy_from_slice(b"Art");
        d[2592..2597].copy_from_slice(b"stuck");
        s.handle_bug(a, &d).await;
        s.quest_flush().await;
        let out = &s.cl(a).unwrap().outbox;
        let has = |t: &str| {
            out.iter()
                .any(|(_, b)| b.windows(t.len()).any(|w| w == t.as_bytes()))
        };
        assert!(has("bug: stuck in Art"));
        assert!(!has("Failed to created"));
    }

    #[tokio::test]
    async fn the_bug_system_can_be_switched_off() {
        let (mut s, a) = fixture();
        s.rules.set("Bugs:ReportingSystemActive", "false");
        s.handle_bug(a, &vec![0; 8740]).await;
        assert_eq!(s.cl(a).unwrap().outbox.len(), 1);
    }
}
