//! Mail (database.cpp senders).

use super::*;

impl Ucs {
    // ----- Mail (database.cpp senders) -----------------------------------------------------------

    pub(super) async fn send_headers(&mut self, id: u64) {
        let Some(c) = self.client(id) else { return };
        let (mbox, mbn) = (c.mailbox_name(), c.mailbox as i32);
        let char_id = self.db.find_character(&mbox).await;
        if char_id <= 0 {
            return;
        }
        let Some(rows) = self.db.mail_headers(char_id).await else {
            return;
        };
        let prefix = self.mail_prefix();
        let Some(c) = self.cm(id) else { return };
        c.send(OP_MAIL_HEADER_COUNT, pkt_header_count(mbn, rows.len()));
        for (i, r) in rows.iter().enumerate() {
            c.send(OP_MAIL_HEADER, pkt_header(mbn, i, r, &prefix));
        }
    }

    pub(super) async fn send_body(&mut self, id: u64, msg: i32) {
        let Some(c) = self.client(id) else { return };
        let (mbox, mbn) = (c.mailbox_name(), c.mailbox as i32);
        let char_id = self.db.find_character(&mbox).await;
        if char_id <= 0 {
            return;
        }
        if let Some(row) = self.db.mail_body(char_id, msg).await {
            self.send(id, OP_MAIL_SEND_BODY, pkt_body(mbn, &row));
        }
    }

    /// UCSDatabase::SendMail. `mailed` holds the characters this message already went to: a
    /// recipient that resolves to one of them gets nothing more.
    pub async fn send_mail(
        &mut self,
        recipient: &[u8],
        from: &[u8],
        subject: &[u8],
        body: &[u8],
        to: &[u8],
        mailed: &mut HashSet<i32>,
    ) -> bool {
        let p = find_last_of(recipient, b".");
        let name = capitalise(if p == NPOS {
            recipient
        } else {
            &recipient[p + 1..]
        });
        let char_id = self.db.find_character(&name).await;
        eq_log::info!(
            "[mail] SendMail: CharacterID for recipient [{}] is [{char_id}]",
            latin1(&name)
        );
        if char_id <= 0 {
            return false;
        }
        // by id, not name: the database compares names ignoring case and trailing spaces
        if !mailed.insert(char_id) {
            return true;
        }
        let Some(msg_id) = self.db.insert_mail(char_id, from, subject, body, to).await else {
            return false;
        };
        eq_log::info!(
            "[mail] MessageID [{msg_id}] generated, from [{}], to [{}]",
            latin1(from),
            latin1(recipient)
        );
        if let Some(cid) = self.mail_recipient_online(&name) {
            let fq = cat(&[&self.mail_prefix(), from]);
            let ts = crate::db::unix_now();
            if let Some(c) = self.cm(cid) {
                let mbn = c.mailbox_number_of(&name);
                c.send(
                    OP_MAIL_NEW,
                    pkt_mail_new(mbn, subject, &fq, msg_id as i32, ts),
                );
            }
        }
        self.mail_sent = self.mail_sent.wrapping_add(1);
        true
    }

    /// ProcessMailTo (clientlist.cpp)
    pub(super) async fn process_mail_to(&mut self, id: u64, m: &[u8]) {
        let Some((recips, subject, body)) = split_mail_to(m) else {
            return;
        };
        let Some(mut list) = parse_recipients(&recips) else {
            return;
        };
        let prefix = self.mail_prefix();
        let (mut to, mut visible) = (B::new(), 0);
        for r in list.iter_mut() {
            if at(r, 0) == b'-' {
                r.remove(0);
            } else {
                if visible > 0 {
                    to.extend_from_slice(b", ");
                }
                visible += 1;
                to.extend(cat(&[&prefix, r]));
            }
        }
        if visible == 0 {
            to = b"<UNDISCLOSED RECIPIENTS>".to_vec();
        }
        let from = self
            .client(id)
            .map(Client::mailbox_name)
            .unwrap_or_default();
        let mut ok = true;
        let mut mailed = HashSet::new();
        for r in &list {
            if !self
                .send_mail(r, &from, &subject, &body, &to, &mut mailed)
                .await
            {
                eq_log::error!(
                    "[mail] Failed in SendMail([{}], [{}], [{}])",
                    latin1(r),
                    latin1(&from),
                    latin1(&subject)
                );
                self.send(
                    id,
                    OP_MAIL_DELIVERY_STATUS,
                    pkt_delivery_failed(r, &subject),
                );
                ok = false;
            }
        }
        if ok {
            self.send(id, OP_MAIL_DELIVERY_STATUS, pkt_delivery_ok());
        }
    }

    /// ProcessSetMessageStatus: "R|T|<other> id id ..." (ids are scanned from the first 1-9 digit).
    pub(super) async fn process_set_message_status(&self, id: u64, s: &[u8]) {
        let status = match at(s, 0) {
            b'R' => 3,
            b'T' => 4,
            _ => 0,
        };
        let mut ids = vec![];
        let mut start = find_first_of(s, b"123456789", 0);
        while start != NPOS {
            let end = find_first_of(s, b" ", start);
            if end == NPOS {
                ids.push(to_int(&s[start..]));
                break;
            }
            ids.push(to_int(&s[start..end]));
            start = find_first_of(s, b"123456789", end);
        }
        let owners: Vec<i32> = self
            .client(id)
            .map(|c| c.chars.iter().map(|e| e.id).collect())
            .unwrap_or_default();
        self.db.set_message_status(&ids, status, &owners).await;
    }

    pub(super) async fn command_buddy(&mut self, id: u64, buddy: &[u8]) {
        self.general(id, b"Buddy list modified");
        let char_id = self.client(id).map_or(0, Client::char_id);
        if at(buddy, 0) == b'-' && !buddy.is_empty() {
            self.send(id, OP_BUDDY, pkt_sub_name(0, &buddy[1..], buddy.len()));
            self.db
                .remove_friend_or_ignore(char_id, 1, &buddy[1..])
                .await;
        } else {
            self.send(id, OP_BUDDY, pkt_sub_name(1, buddy, buddy.len()));
            self.db.add_friend_or_ignore(char_id, 1, buddy).await;
        }
    }

    pub(super) async fn command_ignore(&mut self, id: u64, ignoree: &[u8]) {
        self.general(id, b"Ignore list modified");
        let char_id = self.client(id).map_or(0, Client::char_id);
        let (sub, name) = if at(ignoree, 0) == b'-' && !ignoree.is_empty() {
            let ig = &ignoree[1..];
            let p = find_last_of(ig, b".");
            self.db
                .remove_friend_or_ignore(char_id, 0, if p == NPOS { ig } else { &ig[p + 1..] })
                .await;
            (1, ig.to_vec())
        } else {
            self.db.add_friend_or_ignore(char_id, 0, ignoree).await;
            (0, cat(&[b"SOE.EQ.", &self.short_name, b".", ignoree]))
        };
        self.send(id, OP_IGNORE, pkt_sub_name(sub, &name, name.len()));
    }
}
