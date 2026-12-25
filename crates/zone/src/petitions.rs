//! Petitions: zone/petitions.cpp and the Handle_OP_Petition* client handlers.
//!
//! The `petitions` table is the list (the C++ keeps a copy per zone and re-reads it on
//! ServerOP_Petition); every handler reads and writes the row, then tells this zone's GMs
//! and, through world, the other zones.

use eq_rof2::ops::*;

use crate::Server;
use crate::log;

pub(crate) const STATUS_QUEST_TROUPE: i16 = 80;
const CHAT_WHITE: u32 = 0;
const CHAT_RED: u32 = 13;
const CHAT_YELLOW: u32 = 15;
const REFUSED: &str = "Your account has been reported for hacking.";
/// sizeof(Petition_Struct) with an 8 byte time_t
const PETITION_SIZE: usize = 2232;
/// sizeof(PetitionUpdate_Struct) with an 8 byte time_t
const PETITION_UPDATE_SIZE: usize = 192;
const MAX_TEXT: usize = 1024;

fn field(d: &[u8], off: usize, len: usize) -> Vec<u8> {
    let f = d.get(off..off + len).unwrap_or(&[]);
    let n = f.iter().position(|&c| c == 0).unwrap_or(f.len());
    f[..n].to_vec()
}

fn put(d: &mut [u8], off: usize, len: usize, v: &[u8]) {
    let n = v.len().min(len - 1);
    d[off..off + n].copy_from_slice(&v[..n]);
}

fn u32_at(d: &[u8], i: usize) -> u32 {
    u32::from_le_bytes([d[i], d[i + 1], d[i + 2], d[i + 3]])
}

fn text(b: &[u8]) -> String {
    String::from_utf8_lossy(b).into_owned()
}

#[derive(Debug, Default, Clone)]
pub struct Petition {
    pub petid: u32,
    pub charname: String,
    pub accountname: String,
    pub lastgm: String,
    pub petitiontext: String,
    pub gmtext: String,
    pub zone: u32,
    pub urgency: u32,
    pub charclass: u32,
    pub charrace: u32,
    pub charlevel: u32,
    pub checkouts: u32,
    pub unavailables: u32,
    pub checked_out: bool,
    pub senttime: i64,
}

impl Server {
    fn pet_gm(&mut self, id: u16) -> bool {
        let Some(c) = self.cl(id) else { return false };
        // the GM flag and the account status, as for the GM opcodes
        if c.get_gm() && c.admin >= STATUS_QUEST_TROUPE {
            return true;
        }
        c.message(CHAT_RED, REFUSED);
        false
    }

    async fn load_petition(&self, petid: u32) -> Option<Petition> {
        let rows = self
            .db
            .raw(&format!(
                "SELECT `petid`, `charname`, `accountname`, `lastgm`, `petitiontext`, `gmtext`, `zone`, `urgency`, `charclass`, `charrace`, `charlevel`, `checkouts`, `unavailables`, `ischeckedout`, `senttime` FROM `{}` WHERE `petid` = {petid} LIMIT 1",
                self.db.t("petitions")
            ))
            .await;
        let r = rows.first()?;
        let s = |i: usize| {
            r.get(i)
                .and_then(|c| c.as_ref())
                .map(|b| String::from_utf8_lossy(b).into_owned())
                .unwrap_or_default()
        };
        let n = |i: usize| s(i).parse::<i64>().unwrap_or(0).max(0) as u32;
        Some(Petition {
            petid: n(0),
            charname: s(1),
            accountname: s(2),
            lastgm: s(3),
            petitiontext: s(4),
            gmtext: s(5),
            zone: n(6),
            urgency: n(7),
            charclass: n(8),
            charrace: n(9),
            charlevel: n(10),
            checkouts: n(11),
            unavailables: n(12),
            checked_out: n(13) != 0,
            senttime: s(14).parse().unwrap_or(0),
        })
    }

    async fn petition_total(&self) -> i32 {
        let rows = self
            .db
            .raw(&format!(
                "SELECT COUNT(*) FROM `{}`",
                self.db.t("petitions")
            ))
            .await;
        rows.first()
            .and_then(|r| r.first())
            .and_then(|c| c.as_ref())
            .and_then(|b| String::from_utf8_lossy(b).parse().ok())
            .unwrap_or(0)
    }

    /// UpdatePetitionToDB
    async fn update_petition(&self, p: &Petition) {
        let esc = eq_db_repos::escape;
        let _ = self
            .db
            .raw_ok(&format!(
                "UPDATE `{}` SET `urgency` = {}, `checkouts` = {}, `unavailables` = {}, `ischeckedout` = {}, `lastgm` = '{}', `gmtext` = '{}' WHERE `petid` = {}",
                self.db.t("petitions"),
                p.urgency,
                p.checkouts,
                p.unavailables,
                u8::from(p.checked_out),
                esc(&p.lastgm),
                esc(&p.gmtext),
                p.petid
            ))
            .await;
    }

    /// UpdateGMQueue and UpdateZoneListQueue
    async fn update_petition_queues(&mut self, p: Option<&Petition>) {
        let total = self.petition_total().await;
        self.send_petition_to_admins(p, total);
        // ServerPetitionUpdate_Struct {petid, status}: status 0 is "read the table again"
        self.world.send(crate::servertalk::OP_PETITION, &[0u8; 8]);
    }

    /// EntityList::ClearClientPetitionQueue: a GM admin's petition window gets the 64 empty entries
    pub(crate) async fn clear_client_petition_queue(&mut self) {
        let mut b = vec![0u8; PETITION_UPDATE_SIZE];
        b[8..12].copy_from_slice(&u32::MAX.to_le_bytes());
        b[120..124].copy_from_slice(&self.petition_total().await.to_le_bytes());
        for c in self.entity.clients.values_mut() {
            if c.admin >= 100 {
                for n in 0u32..64 {
                    b[0..4].copy_from_slice(&n.to_le_bytes());
                    c.queue_connected(OP_PetitionUpdate, b.clone());
                }
            }
        }
    }

    /// EntityList::SendPetitionToAdmins (the clear packet when there is no petition)
    fn send_petition_to_admins(&mut self, p: Option<&Petition>, total: i32) {
        let mut b = vec![0u8; PETITION_UPDATE_SIZE];
        b[8..12].copy_from_slice(&u32::MAX.to_le_bytes());
        b[120..124].copy_from_slice(&total.to_le_bytes());
        let mut whom: Vec<u16> = Vec::new();
        for (&cid, c) in self.entity.clients.iter() {
            if c.admin >= STATUS_QUEST_TROUPE {
                whom.push(cid);
            }
        }
        if let Some(p) = p {
            b[0..4].copy_from_slice(&p.petid.to_le_bytes());
            b[16..24].copy_from_slice(&p.senttime.to_le_bytes());
            if !p.checked_out {
                b[4..8].copy_from_slice(&p.urgency.to_le_bytes());
                b[8..12].copy_from_slice(&(p.senttime as u32).to_le_bytes());
                put(&mut b, 24, 32, p.accountname.as_bytes());
                put(&mut b, 124, 64, p.charname.as_bytes());
            }
        }
        for cid in whom {
            let mut out = b.clone();
            if let (Some(p), Some(c)) = (p, self.entity.clients.get(&cid))
                && !p.checked_out
            {
                put(&mut out, 56, 64, &c.name);
            }
            if let Some(c) = self.entity.clients.get_mut(&cid) {
                c.queue_connected(OP_PetitionUpdate, out);
            }
        }
    }

    /// Petition::SendPetitionToPlayer (OP_PetitionCheckout)
    fn send_petition_to_player(&mut self, id: u16, p: &Petition) {
        let mut b = vec![0u8; PETITION_SIZE];
        b[0..4].copy_from_slice(&p.petid.to_le_bytes());
        b[4..8].copy_from_slice(&p.urgency.to_le_bytes());
        put(&mut b, 8, 32, p.accountname.as_bytes());
        put(&mut b, 40, 32, p.lastgm.as_bytes());
        b[72..76].copy_from_slice(&p.zone.to_le_bytes());
        put(&mut b, 76, 64, p.charname.as_bytes());
        b[140..144].copy_from_slice(&p.charlevel.to_le_bytes());
        b[144..148].copy_from_slice(&p.charclass.to_le_bytes());
        b[148..152].copy_from_slice(&p.charrace.to_le_bytes());
        b[156..160].copy_from_slice(&p.checkouts.to_le_bytes());
        b[160..164].copy_from_slice(&p.unavailables.to_le_bytes());
        b[168..176].copy_from_slice(&p.senttime.to_le_bytes());
        put(&mut b, 180, MAX_TEXT, p.petitiontext.as_bytes());
        put(&mut b, 1204, MAX_TEXT, p.gmtext.as_bytes());
        if let Some(c) = self.cl(id) {
            c.queue_connected(OP_PetitionCheckout, b);
        }
    }

    /// Handle_OP_Petition: /petition text
    pub(crate) async fn handle_petition(&mut self, id: u16, d: &[u8]) {
        if d.len() <= 1 {
            return;
        }
        if !self.world.connected() {
            if let Some(c) = self.cl(id) {
                c.message(CHAT_RED, "Error: World server disconnected");
            }
            return;
        }
        let Some(c) = self.cl(id) else { return };
        let account = text(&c.account_name);
        let (petid, name, class, race, level) = (
            c.character_id,
            text(&c.name),
            u32::from(c.class_),
            u32::from(c.race),
            u32::from(c.level),
        );
        let esc = eq_db_repos::escape;
        let table = self.db.t("petitions");
        let have = self
            .db
            .raw(&format!(
                "SELECT `petid` FROM `{table}` WHERE `accountname` = '{}' LIMIT 1",
                esc(&account)
            ))
            .await;
        if !have.is_empty() {
            if let Some(c) = self.cl(id) {
                c.message(
                    CHAT_WHITE,
                    "You already have a petition in the queue, you must wait for it to be answered or use /deletepetition to delete it.",
                );
            }
            return;
        }
        let zone = self.zone.as_ref().map_or(0, |z| z.zone_id);
        let body = text(&field(d, 0, d.len().min(MAX_TEXT)));
        let sql = format!(
            "INSERT INTO `{table}` (`petid`, `charname`, `accountname`, `lastgm`, `petitiontext`, `gmtext`, `zone`, `urgency`, `charclass`, `charrace`, `charlevel`, `checkouts`, `unavailables`, `ischeckedout`, `senttime`) VALUES ({petid}, '{}', '{}', '', '{}', '', '{zone}', 0, {class}, {race}, {level}, 0, 0, 0, {sql_unix})",
            esc(&name),
            esc(&account),
            esc(&body),
            sql_unix = eq_clock::sql_unix_time()
        );
        let _ = self.db.raw_ok(&sql).await;
        let p = self.load_petition(petid).await;
        self.update_petition_queues(p.as_ref()).await;
        self.send_emote_message_min(
            None,
            0,
            STATUS_QUEST_TROUPE,
            CHAT_YELLOW,
            &format!("{name} has made a petition. ID: {petid}"),
        );
    }

    /// Handle_OP_PetitionBug
    pub(crate) fn handle_petition_bug(&mut self, id: u16) {
        if let Some(c) = self.cl(id) {
            c.message(
                CHAT_WHITE,
                "Petition Bugs are not supported, please use /bug.",
            );
        }
    }

    /// Handle_OP_PetitionCheckIn: a GM returns a petition with an urgency and a note
    pub(crate) async fn handle_petition_check_in(&mut self, id: u16, d: &[u8]) {
        if d.len() != PETITION_SIZE {
            log!(
                Error,
                "Wrong size: OP_PetitionCheckIn, size=[{}], expected [{PETITION_SIZE}]",
                d.len()
            );
            return;
        }
        if !self.pet_gm(id) {
            return;
        }
        let Some(mut p) = self.load_petition(u32_at(d, 0)).await else {
            return;
        };
        let gm = self.cl(id).map(|c| text(&c.name)).unwrap_or_default();
        p.urgency = u32_at(d, 4).min(2);
        p.lastgm = gm;
        p.gmtext = text(&field(d, 1204, MAX_TEXT));
        p.checked_out = false;
        self.update_petition(&p).await;
        self.update_petition_queues(Some(&p)).await;
    }

    /// Handle_OP_PetitionCheckout: a GM takes a petition
    pub(crate) async fn handle_petition_checkout(&mut self, id: u16, d: &[u8]) {
        if d.len() != 4 {
            log!(
                Error,
                "Wrong size: OP_PetitionCheckout, size={}, expected 4",
                d.len()
            );
            return;
        }
        if !self.pet_gm(id) {
            return;
        }
        if !self.world.connected() {
            if let Some(c) = self.cl(id) {
                c.message(CHAT_RED, "Error: World server disconnected");
            }
            return;
        }
        let Some(mut p) = self.load_petition(u32_at(d, 0)).await else {
            return;
        };
        p.checkouts += 1;
        p.checked_out = true;
        self.send_petition_to_player(id, &p);
        self.update_petition(&p).await;
        self.update_petition_queues(Some(&p)).await;
    }

    /// Handle_OP_PetitionUnCheckout
    pub(crate) async fn handle_petition_uncheckout(&mut self, id: u16, d: &[u8]) {
        if d.len() != 4 {
            log!(
                Error,
                "Wrong size: OP_PetitionUnCheckout, size={}, expected 4",
                d.len()
            );
            return;
        }
        if !self.pet_gm(id) {
            return;
        }
        if !self.world.connected() {
            if let Some(c) = self.cl(id) {
                c.message(CHAT_RED, "Error: World server disconnected");
            }
            return;
        }
        let Some(mut p) = self.load_petition(u32_at(d, 0)).await else {
            return;
        };
        p.checked_out = false;
        self.update_petition(&p).await;
        self.update_petition_queues(Some(&p)).await;
    }

    /// Handle_OP_PetitionDelete (and OP_PetitionResolve, which GMs only may send). The owner
    /// may delete their own petition; upstream lets anyone delete any.
    pub(crate) async fn handle_petition_delete(&mut self, id: u16, d: &[u8], resolve: bool) {
        if d.len() != PETITION_UPDATE_SIZE {
            log!(
                Error,
                "Wrong size: OP_PetitionDelete, size=[{}], expected [{PETITION_UPDATE_SIZE}]",
                d.len()
            );
            return;
        }
        let Some(c) = self.cl(id) else { return };
        // the same GM test as every other petition action: the flag and the account status
        let (gm, account) = (
            c.get_gm() && c.admin >= STATUS_QUEST_TROUPE,
            text(&c.account_name),
        );
        let petid = u32_at(d, 0);
        if !gm {
            let owner = !resolve
                && self
                    .load_petition(petid)
                    .await
                    .is_some_and(|p| p.accountname == account);
            if !owner {
                if let Some(c) = self.cl(id) {
                    c.message(CHAT_RED, REFUSED);
                }
                return;
            }
        }
        let total = self.petition_total().await;
        let mut b = vec![0u8; PETITION_UPDATE_SIZE];
        b[0..4].copy_from_slice(&petid.to_le_bytes());
        b[8..12].copy_from_slice(&u32::MAX.to_le_bytes());
        b[120..124].copy_from_slice(&total.to_le_bytes());
        if let Some(c) = self.cl(id) {
            c.queue_connected(OP_PetitionUpdate, b);
        }
        let _ = self
            .db
            .raw_ok(&format!(
                "DELETE FROM `{}` WHERE `petid` = {petid}",
                self.db.t("petitions")
            ))
            .await;
        self.update_petition_queues(None).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::client::ClientState;
    use crate::itest::{dead_db, server};

    fn setup() -> (Server, u16, u16) {
        let (mut s, _rx) = server(0, dead_db(), vec![crate::itest::test_zone_row()]);
        s.zone = Some(crate::zone::Zone::new(
            &s.store, &s.rules, 2, 0, 0, "qeytoqrg", 0, 0,
        ));
        let a = s.client_new("127.0.0.1:1".parse().unwrap());
        let b = s.client_new("127.0.0.1:2".parse().unwrap());
        for (id, name) in [(a, "Gmguy"), (b, "Player")] {
            let c = s.cl(id).unwrap();
            c.client_state = ClientState::Connected;
            c.name = name.as_bytes().to_vec();
            c.outbox.clear();
        }
        let c = s.cl(a).unwrap();
        c.pp.gm = 1;
        c.admin = 200;
        (s, a, b)
    }

    /// Lua `EntityList:ClearClientPetitionQueue`: a GM admin gets 64 empty petition entries, a player none.
    /// Before, the call was nil.
    #[tokio::test]
    async fn clear_client_petition_queue_empties_the_gm_window() {
        let (mut s, gm, player) = setup();
        s.clear_client_petition_queue().await;
        let got = sent(&mut s, gm, OP_PetitionUpdate);
        assert_eq!(got.len(), 64);
        assert_eq!(u32_at(&got[63], 0), 63);
        assert_eq!(u32_at(&got[0], 8), u32::MAX);
        assert!(sent(&mut s, player, OP_PetitionUpdate).is_empty());
    }

    fn sent(s: &mut Server, id: u16, op: eq_rof2::EmuOp) -> Vec<Vec<u8>> {
        let c = s.cl(id).unwrap();
        let (mine, rest): (Vec<_>, Vec<_>) = std::mem::take(&mut c.outbox)
            .into_iter()
            .partition(|(o, _)| *o == op);
        c.outbox = rest;
        mine.into_iter().map(|(_, d)| d).collect()
    }

    fn refused(s: &mut Server, id: u16) -> bool {
        let c = s.cl(id).unwrap();
        let hit = c
            .outbox
            .iter()
            .any(|(_, d)| d.windows(REFUSED.len()).any(|w| w == REFUSED.as_bytes()));
        c.outbox.clear();
        hit
    }

    #[tokio::test]
    async fn a_player_is_refused_every_gm_petition_op() {
        let (mut s, _a, b) = setup();
        s.handle_petition_check_in(b, &[0u8; PETITION_SIZE]).await;
        assert!(refused(&mut s, b));
        s.handle_petition_checkout(b, &5u32.to_le_bytes()).await;
        assert!(refused(&mut s, b));
        s.handle_petition_uncheckout(b, &5u32.to_le_bytes()).await;
        assert!(refused(&mut s, b));
        s.handle_petition_delete(b, &[0u8; PETITION_UPDATE_SIZE], true)
            .await;
        assert!(refused(&mut s, b));
        // somebody else's (or no) petition cannot be deleted either
        s.handle_petition_delete(b, &[0u8; PETITION_UPDATE_SIZE], false)
            .await;
        assert!(refused(&mut s, b));
        assert!(sent(&mut s, b, OP_PetitionUpdate).is_empty());
        assert!(sent(&mut s, b, OP_PetitionCheckout).is_empty());
    }

    #[tokio::test]
    async fn wrong_sizes_and_unknown_petitions_do_nothing() {
        let (mut s, a, b) = setup();
        for len in [0usize, 1, 3, 5, PETITION_SIZE - 1, PETITION_SIZE + 1] {
            let d = vec![0xFFu8; len];
            s.handle_petition_check_in(b, &d).await;
            s.handle_petition_checkout(b, &d).await;
            s.handle_petition_delete(b, &d, false).await;
            s.handle_petition_check_in(a, &d).await;
            s.handle_petition_checkout(a, &d).await;
            s.handle_petition_uncheckout(a, &d).await;
            s.handle_petition_delete(a, &d, true).await;
        }
        assert!(sent(&mut s, a, OP_PetitionUpdate).is_empty());
        assert!(sent(&mut s, a, OP_PetitionCheckout).is_empty());
        // a GM naming a petition that does not exist is ignored too
        s.handle_petition_check_in(a, &[0xFFu8; PETITION_SIZE])
            .await;
        s.handle_petition_checkout(a, &9u32.to_le_bytes()).await;
        s.handle_petition_uncheckout(a, &9u32.to_le_bytes()).await;
        assert!(sent(&mut s, a, OP_PetitionCheckout).is_empty());
        s.handle_petition(b, b"").await;
        s.handle_petition(b, b"x").await;
        assert!(sent(&mut s, a, OP_PetitionUpdate).is_empty());
    }

    #[tokio::test]
    async fn bug_petitions_are_declined_and_deletes_tell_the_client() {
        let (mut s, a, b) = setup();
        s.handle_petition_bug(b);
        let c = s.cl(b).unwrap();
        assert!(
            c.outbox
                .iter()
                .any(|(_, d)| d.windows(4).any(|w| w == b"/bug"))
        );
        c.outbox.clear();
        // a GM resolving gets the 0xFFFFFFFF update for that number
        let mut d = vec![0u8; PETITION_UPDATE_SIZE];
        d[0..4].copy_from_slice(&7u32.to_le_bytes());
        s.handle_petition_delete(a, &d, true).await;
        let up = sent(&mut s, a, OP_PetitionUpdate);
        // the reply, then the queue update every GM gets
        assert_eq!(up.len(), 2);
        assert_eq!(u32_at(&up[0], 0), 7);
        assert_eq!(u32_at(&up[0], 8), u32::MAX);
        assert_eq!(up[0].len(), PETITION_UPDATE_SIZE);
    }

    #[test]
    fn the_admin_update_goes_to_gms_only() {
        let (mut s, a, b) = setup();
        let p = Petition {
            petid: 3,
            charname: "Player".into(),
            accountname: "acct".into(),
            urgency: 2,
            senttime: 99,
            ..Default::default()
        };
        s.send_petition_to_admins(Some(&p), 4);
        assert!(sent(&mut s, b, OP_PetitionUpdate).is_empty());
        let up = sent(&mut s, a, OP_PetitionUpdate);
        assert_eq!(up.len(), 1);
        let d = &up[0];
        assert_eq!(u32_at(d, 0), 3);
        assert_eq!(u32_at(d, 4), 2);
        assert_eq!(field(d, 24, 32), b"acct");
        assert_eq!(field(d, 56, 64), b"Gmguy");
        assert_eq!(field(d, 124, 64), b"Player");
        assert_eq!(u32_at(d, 120), 4);
        // checked out: the number only, status 0xFFFFFFFF, no names
        let p = Petition {
            checked_out: true,
            ..p
        };
        s.send_petition_to_admins(Some(&p), 4);
        let up = sent(&mut s, a, OP_PetitionUpdate);
        assert_eq!(u32_at(&up[0], 8), u32::MAX);
        assert!(field(&up[0], 24, 32).is_empty());
    }

    /// delete and resolve use the same GM test as the other petition actions: a GM flag on an account
    /// under GM status (`#set gm on` on a player) resolves nothing, a real GM still does
    #[tokio::test]
    async fn resolve_and_delete_need_gm_status_as_well_as_the_flag() {
        let (mut s, a, _b) = setup();
        let c = s.cl(a).unwrap();
        c.pp.gm = 1;
        c.admin = 70;
        let mut d = vec![0u8; PETITION_UPDATE_SIZE];
        d[0..4].copy_from_slice(&7u32.to_le_bytes());
        for resolve in [true, false] {
            s.handle_petition_delete(a, &d, resolve).await;
            assert!(
                sent(&mut s, a, OP_PetitionUpdate).is_empty(),
                "resolve={resolve}"
            );
            assert!(refused(&mut s, a));
        }
        s.cl(a).unwrap().admin = 80;
        s.handle_petition_delete(a, &d, true).await;
        assert!(!sent(&mut s, a, OP_PetitionUpdate).is_empty());
    }
}
