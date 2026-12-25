//! ChatChannelList.

use super::*;

impl Ucs {
    // ----- ChatChannelList ---------------------------------------------------------------------

    pub fn is_blocked(&self, name: &[u8]) -> bool {
        !name.is_empty() && self.blocked.iter().any(|b| b == name)
    }

    /// UCSDatabase::CheckChannelNameFilter
    fn passes_name_filter(&self, name: &[u8]) -> bool {
        let n = lower(name);
        !self.filtered.iter().any(|f| contains(&n, &lower(f)))
    }

    pub fn find_channel(&self, name: &[u8]) -> Option<u64> {
        let n = capitalise(name);
        self.channels.iter().find(|c| c.name == n).map(|c| c.id)
    }

    /// SaveChatChannel, including its block list check.
    pub(super) async fn save_chat_channel(
        &self,
        name: &[u8],
        owner: &[u8],
        password: &[u8],
        min_status: u16,
    ) {
        if self.is_blocked(name) {
            eq_log::info!(
                "[channel] Channel [{}] already found on the block list, ignoring",
                latin1(name)
            );
            return;
        }
        self.db
            .save_chat_channel(name, owner, password, min_status)
            .await;
    }

    pub async fn create_channel(
        &mut self,
        name: &[u8],
        owner: &[u8],
        password: &[u8],
        permanent: bool,
        min_status: i32,
        save: bool,
    ) -> Option<u64> {
        let max_perm = self.rules.max_permanent_player_channels as u8;
        if !self.rules.channels_ignore_name_filter
            && !self.passes_name_filter(name)
            && owner != SYSTEM_OWNER
        {
            return None;
        }
        if self.is_blocked(name) && owner != SYSTEM_OWNER {
            eq_log::info!(
                "[channel] Channel name [{}] is a reserved/blocked channel name. Channel creation canceled.",
                latin1(name)
            );
            return None;
        }
        let id = self.next_id;
        self.next_id += 1;
        let cname = capitalise(name);
        self.channels.insert(
            0,
            Channel {
                id,
                name: cname.clone(),
                owner: owner.to_vec(),
                password: password.to_vec(),
                permanent,
                moderated: false,
                min_status,
                delete_timer: Timer::new(0, self.now),
                members: vec![],
                moderators: vec![],
                invitees: vec![],
                voiced: vec![],
            },
        );
        if max_perm > 0 && owner != SYSTEM_OWNER && save {
            // C++: count + 1 <= max
            if self.db.current_player_channel_count(owner).await < max_perm as i32 {
                self.db
                    .save_chat_channel(&cname, owner, password, min_status as u16)
                    .await;
            } else {
                eq_log::info!(
                    "[channel] Maximum number of channels [{max_perm}] reached for player [{}]",
                    latin1(owner)
                );
            }
        }
        Some(id)
    }

    pub fn member_count(&self, ch: u64, status: i32) -> i32 {
        let Some(c) = self.chan(ch) else { return 0 };
        c.members
            .iter()
            .filter_map(|m| self.client(*m))
            .filter(|m| !m.hide_me || m.status < status)
            .count() as i32
    }

    /// ChatChannelList::SendAllChannels
    pub fn send_all_channels(&mut self, id: u64) {
        let status = self.status(id);
        if status < self.rules.required_status_list_all {
            self.general(id, b"You do not have permission to list all the channels.");
            return;
        }
        self.general(id, b"All current channels:");
        let mut line = B::new();
        let mut n = 0;
        let mut lines = vec![];
        for c in &self.channels {
            if c.min_status > status {
                continue;
            }
            if n > 0 {
                line.extend_from_slice(b", ");
            }
            line.extend(cat(&[
                &c.name,
                format!("({})", self.member_count(c.id, status)).as_bytes(),
            ]));
            n += 1;
            if n == 6 {
                lines.push(std::mem::take(&mut line));
                n = 0;
            }
        }
        if n > 0 {
            lines.push(line);
        }
        for l in lines {
            self.general(id, &l);
        }
    }

    fn remove_channel(&mut self, ch: u64) {
        self.channels.retain(|c| c.id != ch);
    }

    /// ChatChannel::SetPassword
    pub(super) async fn channel_set_password(&mut self, ch: u64, pw: &[u8]) {
        let Some(c) = self.chm(ch) else { return };
        c.password = pw.to_vec();
        if c.permanent {
            c.password = remove_apostrophes(&c.password);
            let (n, p) = (c.name.clone(), c.password.clone());
            self.db.set_channel_password(&n, &p).await;
        }
    }

    /// ChatChannel::SetOwner
    pub(super) async fn channel_set_owner(&mut self, ch: u64, owner: &[u8]) {
        let Some(c) = self.chm(ch) else { return };
        c.owner = owner.to_vec();
        if c.permanent {
            let n = c.name.clone();
            self.db.set_channel_owner(&n, owner).await;
        }
    }

    /// ChatChannel::AddClient
    fn channel_add_client(&mut self, ch: u64, id: u64) {
        let Some(c) = self.chm(ch) else { return };
        c.delete_timer.disable();
        if c.members.contains(&id) {
            return;
        }
        let members = c.members.clone();
        let cname = c.name.clone();
        let (hide, status, name) = match self.client(id) {
            Some(cl) => (cl.hide_me, cl.status, cl.name()),
            None => return,
        };
        for m in members {
            if let Some(mc) = self.cm(m)
                && mc.announce
                && (!hide || mc.status > status)
            {
                mc.send(OP_CHANNEL_ANNOUNCE_JOIN, pkt_announce(&cname, &name));
            }
        }
        if let Some(c) = self.chm(ch) {
            c.members.insert(0, id);
        }
    }

    /// ChatChannel::RemoveClient: false when the channel should be deleted now.
    fn channel_remove_client(&mut self, ch: u64, id: u64) -> bool {
        let (hide, status, name) = match self.client(id) {
            Some(cl) => (cl.hide_me, cl.status, cl.name()),
            None => (false, 0, B::new()),
        };
        let Some(c) = self.chm(ch) else { return false };
        // Fixed vs C++: one that was not in the channel is not announced as leaving. The rest below
        // still runs: an empty channel its owner just made temporary is removed
        let was_member = c.members.contains(&id);
        c.members.retain(|m| *m != id);
        let (members, cname) = (c.members.clone(), c.name.clone());
        let mut left = 0;
        for m in members {
            if let Some(mc) = self.cm(m) {
                left += 1;
                if was_member && mc.announce && (!hide || mc.status > status) {
                    mc.send(OP_CHANNEL_ANNOUNCE_LEAVE, pkt_announce(&cname, &name));
                }
            }
        }
        let (now, delete_minutes) = (self.now, self.rules.delete_timer);
        let Some(c) = self.chm(ch) else { return false };
        if left == 0 && !c.permanent {
            if c.password.is_empty() || delete_minutes == 0 {
                return false;
            }
            c.delete_timer
                .start((delete_minutes as u32).wrapping_mul(60000), now);
        }
        true
    }

    pub(super) fn send_op_list(&mut self, ch: u64, id: u64) {
        let Some(c) = self.chan(ch) else { return };
        let mut lines = vec![cat(&[
            b"Channel ",
            &c.name,
            b" op-list: (Owner=",
            &c.owner,
            b")",
        ])];
        lines.extend(c.moderators.iter().cloned());
        for l in lines {
            self.general(id, &l);
        }
    }

    /// ChatChannel::SendChannelMembers
    pub(super) fn send_channel_members(&mut self, ch: u64, id: u64) {
        let status = self.status(id);
        let Some(c) = self.chan(ch) else { return };
        let mut lines = vec![cat(&[
            b"Channel ",
            &c.name,
            format!("({})", self.member_count(ch, status)).as_bytes(),
            b" members:",
        ])];
        let (mut line, mut n) = (B::new(), 0);
        for m in c.members.iter().filter_map(|m| self.client(*m)) {
            // hidden members with status >= the asker's are not listed
            if m.hide_me && m.status >= status {
                continue;
            }
            if n > 0 {
                line.extend_from_slice(b", ");
            }
            line.extend(m.name());
            n += 1;
            if n == 6 {
                lines.push(std::mem::take(&mut line));
                n = 0;
            }
        }
        if n > 0 {
            lines.push(line);
        }
        for l in lines {
            self.general(id, &l);
        }
    }

    /// ChatChannel::SendMessageToChannel
    pub(super) fn send_message_to_channel(&mut self, ch: u64, msg: &[u8], sender: u64) {
        let Some(c) = self.chan(ch) else { return };
        let (cname, members) = (c.name.clone(), c.members.clone());
        let fq = cat(&[&self.short_name, b".", &self.name(sender)]);
        self.chat_sent = self.chat_sent.wrapping_add(1);
        for m in members {
            if let Some(mc) = self.cm(m) {
                let text = server_to_client_links(mc.version.links(), msg);
                let p = pkt_channel_message(&cname, &fq, &text, mc.uf_or_later);
                mc.send(OP_CHANNEL_MESSAGE, p);
            }
        }
    }

    pub(super) fn set_moderated(&mut self, ch: u64, on: bool) {
        let Some(c) = self.chm(ch) else { return };
        c.moderated = on;
        let msg = cat(&[
            b"Channel ",
            &c.name,
            if on {
                b" is now moderated."
            } else {
                b" is no longer moderated."
            },
        ]);
        for m in c.members.clone() {
            self.general(m, &msg);
        }
    }

    pub(super) fn in_channel(&self, ch: u64, id: u64) -> bool {
        self.chan(ch).is_some_and(|c| c.members.contains(&id))
    }

    /// ChatChannelList::AddClientToChannel
    pub async fn add_client_to_channel(
        &mut self,
        channel_name: &[u8],
        id: u64,
        directed: bool,
    ) -> Option<u64> {
        if at(channel_name, 0).is_ascii_digit() {
            self.general(id, b"The channel name can not begin with a number.");
            return None;
        }
        if channel_name.is_empty() {
            return None;
        }
        let colon = find_first_of(channel_name, b":", 0);
        let (name, password) = if colon == NPOS {
            (capitalise(channel_name), B::new())
        } else {
            (
                capitalise(&channel_name[..colon]),
                channel_name[colon + 1..].to_vec(),
            )
        };
        if name.len() > 64 || password.len() > 64 {
            self.general(
                id,
                b"The channel name or password cannot exceed 64 characters.",
            );
            return None;
        }
        let mut ch = self.find_channel(&name);
        if let Some(c) = ch.and_then(|c| self.chan(c))
            && self.is_blocked(channel_name)
            && c.owner != SYSTEM_OWNER
        {
            self.general(id, b"That channel name is blocked by the server operator.");
            return None;
        }
        let owner = self.name(id);
        let permanent = directed && self.rules.max_permanent_player_channels > 0;
        if ch.is_none() {
            ch = self
                .create_channel(&name, &owner, &password, permanent, 0, directed)
                .await;
            if ch.is_none() {
                self.general(id, b"Failed to create new channel with provided name. Possible blocked or reserved channel name.");
                return None;
            }
        }
        let ch = ch?;
        let c = self.chan(ch)?;
        if c.min_status > self.status(id) {
            self.general(
                id,
                &cat(&[
                    b"You do not have the required account status to join channel ",
                    &name,
                ]),
            );
            eq_log::error!(
                "[channel] Client [{}] refused [{}]: insufficient status.",
                latin1(&owner),
                latin1(&name)
            );
            return None;
        }
        if c.members.contains(&id) {
            return None;
        }
        if c.invitees.contains(&owner) {
            self.channel_add_client(ch, id);
            if let Some(c) = self.chm(ch) {
                remove_one(&mut c.invitees, &owner);
            }
            return Some(ch);
        }
        if c.check_password(&password)
            || c.is_owner(&owner)
            || c.is_moderator(&owner)
            || self.is_admin(id)
        {
            self.channel_add_client(ch, id);
            return Some(ch);
        }
        self.general(id, &cat(&[b"Incorrect password for channel ", &name]));
        None
    }

    /// ChatChannelList::RemoveClientFromChannel
    pub async fn remove_client_from_channel(
        &mut self,
        in_name: &[u8],
        id: u64,
        directed: bool,
    ) -> Option<u64> {
        let name = if at(in_name, 0).is_ascii_digit() {
            self.slot_name(id, to_int(in_name))
        } else {
            in_name.to_vec()
        };
        let ch = self.find_channel(&name)?;
        if self.chan(ch)?.owner == self.name(id) && directed {
            self.db.delete_chat_channel(&name).await;
            self.chm(ch)?.permanent = false;
        }
        if !self.channel_remove_client(ch, id) {
            self.remove_channel(ch);
        }
        Some(ch)
    }

    /// ChatChannelList::Process: drop empty password channels whose delete timer ran out.
    pub fn process_channels(&mut self) {
        let now = self.now;
        self.channels
            .retain_mut(|c| !c.delete_timer.check(true, now));
    }
}
