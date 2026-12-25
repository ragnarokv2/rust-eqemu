//! Client.

use super::*;

impl Ucs {
    // ----- Client ------------------------------------------------------------------------------

    pub fn slot_name(&self, id: u64, slot: i32) -> B {
        if !(1..=MAX_JOINED_CHANNELS as i32).contains(&slot) {
            return B::new();
        }
        self.client(id)
            .and_then(|c| c.joined[slot as usize - 1])
            .map(|ch| self.chan_name(ch))
            .unwrap_or_default()
    }

    fn add_to_channel_list(&mut self, id: u64, ch: u64) {
        if let Some(c) = self.cm(id)
            && let Some(slot) = c.joined.iter_mut().find(|s| s.is_none())
        {
            *slot = Some(ch);
        }
    }

    fn remove_from_channel_list(&mut self, id: u64, ch: u64) {
        let Some(c) = self.cm(id) else { return };
        if let Some(i) = c.joined.iter().position(|s| *s == Some(ch)) {
            // shuffle down: the client wants them consecutive
            c.joined.copy_within(i + 1.., i);
            c.joined[MAX_JOINED_CHANNELS - 1] = None;
        }
    }

    pub(super) fn channel_count(&self, id: u64) -> usize {
        self.client(id)
            .map_or(0, |c| c.joined.iter().flatten().count())
    }

    /// The "Channels: 1=Name(n),..." text and the comma list for OP_Mail.
    fn channel_lists(&self, id: u64) -> (B, B, usize) {
        let status = self.status(id);
        let (mut list, mut msg, mut n) = (B::new(), b"Channels: ".to_vec(), 0);
        let Some(c) = self.client(id) else {
            return (list, msg, 0);
        };
        for (i, ch) in c.joined.iter().enumerate() {
            let Some(ch) = ch else { continue };
            if n > 0 {
                list.push(b',');
                msg.push(b',');
            }
            let name = self.chan_name(*ch);
            list.extend_from_slice(&name);
            msg.extend(cat(&[
                format!("{}=", i + 1).as_bytes(),
                &name,
                format!("({})", self.member_count(*ch, status)).as_bytes(),
            ]));
            n += 1;
        }
        if n == 0 {
            msg = b"You are not on any channels.".to_vec();
        }
        (list, msg, n)
    }

    fn send_joined_lists(&mut self, id: u64) {
        let (list, msg, _) = self.channel_lists(id);
        let mut p = list;
        p.push(0);
        self.send(id, OP_MAIL, p);
        self.general(id, &msg);
    }

    pub fn send_channel_list(&mut self, id: u64) {
        let (_, msg, _) = self.channel_lists(id);
        self.general(id, &msg);
    }

    /// Client::JoinChannels
    pub async fn join_channels(&mut self, id: u64, names: &[u8], directed: bool) {
        let names: B = names
            .iter()
            .map(|&c| if c == b'%' { b'/' } else { c })
            .collect();
        eq_log::info!(
            "[client] [{}] joining channels [{}]",
            latin1(&self.name(id)),
            latin1(&names)
        );
        let mut count = self.channel_count(id);
        let mut cur = find_first_not_of(&names, b" ", 0);
        while cur != NPOS {
            if count == MAX_JOINED_CHANNELS {
                self.general(id, b"You have joined the maximum number of channels. /leave one before trying to join another.");
                break;
            }
            let comma = find_first_of(&names, b", ", cur);
            if comma == NPOS {
                if let Some(ch) = self
                    .add_client_to_channel(&names[cur..], id, directed)
                    .await
                {
                    self.add_to_channel_list(id, ch);
                }
                break;
            }
            if let Some(ch) = self
                .add_client_to_channel(&names[cur..comma], id, directed)
                .await
            {
                self.add_to_channel_list(id, ch);
                count += 1;
            }
            cur = find_first_not_of(&names, b", ", comma);
        }
        self.send_joined_lists(id);
    }

    /// Client::LeaveChannels
    pub async fn leave_channels(&mut self, id: u64, names: &[u8], directed: bool) {
        eq_log::info!(
            "[client] [{}] leaving channels [{}]",
            latin1(&self.name(id)),
            latin1(names)
        );
        let mut cur = 0;
        while cur != NPOS {
            let comma = find_first_of(names, b", ", cur);
            let piece = if comma == NPOS {
                &names[cur.min(names.len())..]
            } else {
                &names[cur..comma]
            };
            if let Some(ch) = self.remove_client_from_channel(piece, id, directed).await {
                self.remove_from_channel_list(id, ch);
            }
            if comma == NPOS {
                break;
            }
            cur = find_first_not_of(names, b", ", comma);
        }
        self.send_joined_lists(id);
    }

    pub async fn leave_all_channels(&mut self, id: u64, send_list: bool, directed: bool) {
        let joined = self.client(id).map(|c| c.joined).unwrap_or_default();
        for (i, ch) in joined.iter().enumerate() {
            let Some(ch) = ch else { continue };
            let name = self.chan_name(*ch);
            // a channel already deleted (the C++ would read a dangling pointer) is not looked up. One
            // that exists may have no name ("join :password" makes it): its member leaves like any other
            if self.chan(*ch).is_some() {
                self.remove_client_from_channel(&name, id, directed).await;
            }
            if let Some(c) = self.cm(id) {
                c.joined[i] = None;
            }
        }
        if send_list {
            self.send_channel_list(id);
        }
    }

    pub(super) fn process_channel_list(&mut self, id: u64, input: &[u8]) {
        if input.is_empty() {
            self.send_channel_list(id);
            return;
        }
        let name = if input[0].is_ascii_digit() {
            self.slot_name(id, to_int(input))
        } else {
            input.to_vec()
        };
        match self.find_channel(&name) {
            Some(ch) => self.send_channel_members(ch, id),
            None => self.general(id, &cat(&[b"Channel ", input, b" not found."])),
        }
    }

    /// Revoked / karma / level gates shared by both chat paths. True if the message may go on.
    fn may_talk(&mut self, id: u64, channel_name: &[u8]) -> bool {
        let Some(c) = self.client(id) else {
            return false;
        };
        if c.revoked {
            self.general(id, b"You are Revoked, you cannot chat in global channels.");
            return false;
        }
        if channel_name != b"Newplayers"
            && c.karma < self.rules.karma_global_chat_limit as u32
            && c.chars
                .first()
                .is_some_and(|e| e.level < self.rules.global_chat_level_limit)
        {
            self.general(id, b"You are either not high enough level or high enough karma to talk in this channel right now.");
            return false;
        }
        true
    }

    /// The anti-spam / moderation tail shared by SendChannelMessage and SendChannelMessageByNumber.
    /// `shown` is the channel name the C++ prints: as typed for "#name", the stored name for a number.
    fn deliver(&mut self, id: u64, ch: u64, shown: &[u8], msg: &[u8], admin_bypass: bool) {
        let name = self.name(id);
        let Some(c) = self.chan(ch) else { return };
        let allowed = !c.moderated
            || c.has_voice(&name)
            || c.is_owner(&name)
            || c.is_moderator(&name)
            || (admin_bypass && self.is_admin(id));
        if !allowed {
            self.general(
                id,
                &cat(&[
                    b"Channel ",
                    shown,
                    b" is moderated and you have not been granted a voice.",
                ]),
            );
            return;
        }
        if !self.rules.enable_anti_spam {
            self.send_message_to_channel(ch, msg, id);
            return;
        }
        let (now, r) = (self.now, self.rules.clone());
        let Some(cl) = self.cm(id) else { return };
        if cl.limiter.check(false, now) {
            cl.limiter.start(r.interval_duration_ms as u32, now);
            cl.attempted = 0;
        }
        // int + uint32 in the C++
        let mut allowed = (r.minimum_messages_per_interval as u32).wrapping_add(cl.karma) as i32;
        allowed = allowed.min(r.maximum_messages_per_interval);
        if r.min_status_to_bypass_anti_spam <= cl.status {
            allowed = 10000;
        }
        cl.attempted += 1;
        if cl.attempted > allowed {
            if cl.attempted > r.max_messages_before_kick {
                cl.force_disconnect = true;
            }
            let m = format!(
                "You are currently rate limited, you cannot send more messages for {} seconds.",
                (cl.limiter.remaining(now) / 1000) as i32
            );
            cl.general(m.as_bytes());
        } else {
            self.send_message_to_channel(ch, msg, id);
        }
    }

    /// A member, the owner, a moderator or an admin; anyone else only into a channel with no
    /// password whose minimum status they have.
    fn may_post(&self, id: u64, ch: u64) -> bool {
        let name = self.name(id);
        self.chan(ch).is_some_and(|c| {
            c.members.contains(&id)
                || c.is_owner(&name)
                || c.is_moderator(&name)
                || self.is_admin(id)
                || (c.password.is_empty() && c.min_status <= self.status(id))
        })
    }

    /// Client::SendChannelMessage: "#channel text"
    pub(super) fn send_channel_message(&mut self, id: u64, m: &[u8]) {
        let start = find_first_of(m, b" ", 0);
        if start == NPOS {
            return;
        }
        let name = m[1.min(start)..start].to_vec();
        let ch = self.find_channel(&name);
        if !self.may_talk(id, &name) {
            return;
        }
        // Fixed vs C++: a non-member posts only where it could join without being asked for anything
        if let Some(ch) = ch.filter(|ch| self.may_post(id, *ch)) {
            self.deliver(id, ch, &name, &m[start + 1..], true);
        }
    }

    /// Client::SendChannelMessageByNumber: "3 text"
    pub fn send_channel_message_by_number(&mut self, id: u64, m: &[u8]) {
        let start = find_first_of(m, b" ", 0);
        if start == NPOS {
            return;
        }
        let n = to_int(&m[..start]);
        let ch = if (1..=MAX_JOINED_CHANNELS as i32).contains(&n) {
            self.client(id)
                .and_then(|c| c.joined[n as usize - 1])
                .filter(|ch| self.chan(*ch).is_some())
        } else {
            None
        };
        let Some(ch) = ch else {
            self.general(id, b"Invalid channel name/number specified.");
            return;
        };
        let shown = self.chan_name(ch);
        if !self.may_talk(id, &shown) {
            return;
        }
        self.deliver(id, ch, &shown, &m[start + 1..], false);
    }

    pub(super) fn toggle_announce(&mut self, id: u64, state: &[u8]) {
        let Some(c) = self.cm(id) else { return };
        c.announce = match state {
            b"" => !c.announce,
            b"on" => true,
            _ => false,
        };
        let m = if c.announce {
            &b"Announcing now on"[..]
        } else {
            b"Announcing now off"
        };
        c.general(m);
    }

    /// "<player> <channel>" as the C++ splits it, with the channel resolved from a slot number.
    /// Err(()) = the syntax message was sent.
    fn player_and_channel(&mut self, id: u64, s: &[u8], syntax: &[u8]) -> Result<(B, B), ()> {
        let ps = find_first_not_of(s, b" ", 0);
        let sp = if ps == NPOS {
            NPOS
        } else {
            find_first_of(s, b" ", ps)
        };
        let cs = if sp == NPOS {
            NPOS
        } else {
            find_first_not_of(s, b" ", sp)
        };
        if cs == NPOS {
            self.general(id, syntax);
            return Err(());
        }
        let player = capitalise(&s[ps..sp]);
        let mut chan = capitalise(&s[cs..]);
        if at(&chan, 0).is_ascii_digit() {
            chan = self.slot_name(id, to_int(&chan));
        }
        Ok((player, chan))
    }

    fn channel_only(&mut self, id: u64, s: &[u8], syntax: &[u8]) -> Option<B> {
        let cs = find_first_not_of(s, b" ", 0);
        if cs == NPOS {
            self.general(id, syntax);
            return None;
        }
        let mut chan = capitalise(&s[cs..]);
        if at(&chan, 0).is_ascii_digit() {
            chan = self.slot_name(id, to_int(&chan));
        }
        Some(chan)
    }

    fn find_or_say(&mut self, id: u64, chan: &[u8]) -> Option<u64> {
        let ch = self.find_channel(chan);
        if ch.is_none() {
            self.general(id, &cat(&[b"Channel ", chan, b" not found."]));
        }
        ch
    }

    pub(super) fn online(&self, name: &[u8]) -> Option<u64> {
        self.clients.iter().find(|c| c.name() == name).map(|c| c.id)
    }

    /// Client::SetChannelPassword: "<password> <channel>" (password is not capitalised).
    pub(super) async fn set_channel_password(&mut self, id: u64, s: &[u8]) {
        let syntax = b"Incorrect syntax: /chat password <new password> <channel name>";
        let ps = find_first_not_of(s, b" ", 0);
        let sp = if ps == NPOS {
            NPOS
        } else {
            find_first_of(s, b" ", ps)
        };
        let cs = if sp == NPOS {
            NPOS
        } else {
            find_first_not_of(s, b" ", sp)
        };
        if cs == NPOS {
            self.general(id, syntax);
            return;
        }
        let mut password = s[ps..sp].to_vec();
        let mut chan = s[cs..].to_vec();
        if at(&chan, 0).is_ascii_digit() {
            chan = self.slot_name(id, to_int(&chan));
        }
        let msg = if password.eq_ignore_ascii_case(b"remove") {
            password.clear();
            cat(&[b"Password REMOVED on channel ", &chan])
        } else {
            cat(&[b"Password change on channel ", &chan])
        };
        let Some(ch) = self.find_channel(&chan) else {
            self.general(id, b"Channel not found.");
            return;
        };
        let name = self.name(id);
        let Some(c) = self.chan(ch) else { return };
        if !c.is_owner(&name) && !c.is_moderator(&name) && !self.is_admin(id) {
            self.general(
                id,
                &cat(&[
                    b"You do not own or have moderator rights on channel ",
                    &chan,
                ]),
            );
            return;
        }
        self.channel_set_password(ch, &password).await;
        let Some(c) = self.chan(ch) else { return };
        let (n, o, ms) = (c.name.clone(), c.owner.clone(), c.min_status as u16);
        self.save_chat_channel(&n, &o, &password, ms).await;
        self.general(id, &msg);
    }

    pub(super) async fn set_channel_owner(&mut self, id: u64, s: &[u8]) {
        let Ok((owner, chan)) = self.player_and_channel(
            id,
            s,
            b"Incorrect syntax: /chat setowner <player> <channel>",
        ) else {
            return;
        };
        let Some(ch) = self.find_or_say(id, &chan) else {
            return;
        };
        let name = self.name(id);
        if !self.chan(ch).is_some_and(|c| c.is_owner(&name)) && !self.is_admin(id) {
            self.general(id, &cat(&[b"You do not own channel ", &chan]));
            return;
        }
        if self.db.find_character(&owner).await < 0 {
            self.general(id, &cat(&[b"Player ", &owner, b" does not exist."]));
            return;
        }
        self.channel_set_owner(ch, &owner).await;
        let Some(c) = self.chan(ch) else { return };
        let (n, p, ms) = (c.name.clone(), c.password.clone(), c.min_status as u16);
        self.save_chat_channel(&n, &owner, &p, ms).await;
        if let Some(c) = self.chm(ch) {
            remove_one(&mut c.moderators, &owner);
        }
        self.general(id, b"Channel owner changed.");
    }

    pub(super) fn op_list(&mut self, id: u64, s: &[u8]) {
        let Some(chan) = self.channel_only(id, s, b"Incorrect syntax: /chat oplist <channel>")
        else {
            return;
        };
        if let Some(ch) = self.find_or_say(id, &chan) {
            self.send_op_list(ch, id);
        }
    }

    pub(super) fn channel_invite(&mut self, id: u64, s: &[u8]) {
        let Ok((invitee, chan)) =
            self.player_and_channel(id, s, b"Incorrect syntax: /chat invite <player> <channel>")
        else {
            return;
        };
        let Some(target) = self.online(&invitee) else {
            self.general(id, &cat(&[&invitee, b" is not online."]));
            return;
        };
        if target == id {
            self.general(id, b"You cannot invite yourself to a channel.");
            return;
        }
        if !self.client(target).is_some_and(|c| c.allow_invites) {
            self.general(
                id,
                b"That player is not currently accepting channel invitations.",
            );
            return;
        }
        let Some(ch) = self.find_or_say(id, &chan) else {
            return;
        };
        let name = self.name(id);
        if !self
            .chan(ch)
            .is_some_and(|c| c.is_owner(&name) || c.is_moderator(&name))
        {
            self.general(
                id,
                &cat(&[
                    b"You do not own or have moderator rights to channel ",
                    &chan,
                ]),
            );
            return;
        }
        if self.in_channel(ch, target) {
            self.general(id, &cat(&[&invitee, b" is already in that channel"]));
            return;
        }
        if let Some(c) = self.chm(ch) {
            add_unique(&mut c.invitees, &invitee);
        }
        self.general(
            target,
            &cat(&[&name, b" has invited you to join channel ", &chan]),
        );
        self.general(
            id,
            &cat(&[
                b"Invitation sent to ",
                &invitee,
                b" to join channel ",
                &chan,
            ]),
        );
    }

    pub(super) fn channel_moderate(&mut self, id: u64, s: &[u8]) {
        let Some(chan) = self.channel_only(id, s, b"Incorrect syntax: /chat moderate <channel>")
        else {
            return;
        };
        let Some(ch) = self.find_or_say(id, &chan) else {
            return;
        };
        let name = self.name(id);
        if !self
            .chan(ch)
            .is_some_and(|c| c.is_owner(&name) || c.is_moderator(&name))
            && !self.is_admin(id)
        {
            self.general(
                id,
                &cat(&[
                    b"You do not own or have moderator rights to channel ",
                    &chan,
                ]),
            );
            return;
        }
        let on = !self.chan(ch).is_some_and(|c| c.moderated);
        self.set_moderated(ch, on);
        if !self.in_channel(ch, id) {
            let m = if on {
                &b" is now moderated."[..]
            } else {
                b" is no longer moderated."
            };
            self.general(id, &cat(&[b"Channel ", &chan, m]));
        }
    }

    pub(super) async fn channel_grant_moderator(&mut self, id: u64, s: &[u8]) {
        let Ok((who, chan)) =
            self.player_and_channel(id, s, b"Incorrect syntax: /chat grant <player> <channel>")
        else {
            return;
        };
        let target = self.online(&who);
        if target.is_none() && self.db.find_character(&who).await < 0 {
            self.general(id, &cat(&[b"Player ", &who, b" does not exist."]));
            return;
        }
        if target == Some(id) {
            self.general(
                id,
                b"You cannot grant yourself moderator rights to a channel.",
            );
            return;
        }
        let Some(ch) = self.find_or_say(id, &chan) else {
            return;
        };
        let name = self.name(id);
        if !self.chan(ch).is_some_and(|c| c.is_owner(&name)) && !self.is_admin(id) {
            self.general(id, &cat(&[b"You do not own channel ", &chan]));
            return;
        }
        let Some(c) = self.chm(ch) else { return };
        let (to_them, to_me) = if c.is_moderator(&who) {
            remove_one(&mut c.moderators, &who);
            (
                cat(&[
                    &name,
                    b" has removed your moderator rights to channel ",
                    &chan,
                ]),
                cat(&[
                    b"Removing moderator rights from ",
                    &who,
                    b" to channel ",
                    &chan,
                ]),
            )
        } else {
            add_unique(&mut c.moderators, &who);
            (
                cat(&[&name, b" has made you a moderator of channel ", &chan]),
                cat(&[&who, b" is now a moderator on channel ", &chan]),
            )
        };
        if let Some(t) = target {
            self.general(t, &to_them);
        }
        self.general(id, &to_me);
    }

    pub(super) async fn channel_grant_voice(&mut self, id: u64, s: &[u8]) {
        let Ok((who, chan)) =
            self.player_and_channel(id, s, b"Incorrect syntax: /chat voice <player> <channel>")
        else {
            return;
        };
        let target = self.online(&who);
        if target.is_none() && self.db.find_character(&who).await < 0 {
            self.general(id, &cat(&[b"Player ", &who, b" does not exist."]));
            return;
        }
        if target == Some(id) {
            self.general(id, b"You cannot grant yourself voice to a channel.");
            return;
        }
        let Some(ch) = self.find_or_say(id, &chan) else {
            return;
        };
        let name = self.name(id);
        if !self
            .chan(ch)
            .is_some_and(|c| c.is_owner(&name) || c.is_moderator(&name))
            && !self.is_admin(id)
        {
            self.general(
                id,
                &cat(&[
                    b"You do not own or have moderator rights to channel ",
                    &chan,
                ]),
            );
            return;
        }
        let tname = target.map(|t| self.name(t));
        if let (Some(t), Some(c)) = (&tname, self.chan(ch))
            && (c.is_owner(t) || c.is_moderator(t))
        {
            self.general(
                id,
                b"The channel owner and moderators automatically have voice.",
            );
            return;
        }
        let Some(c) = self.chm(ch) else { return };
        let (to_them, to_me) = if c.has_voice(&who) {
            remove_one(&mut c.voiced, &who);
            (
                cat(&[&name, b" has removed your voice rights to channel ", &chan]),
                cat(&[b"Removing voice from ", &who, b" in channel ", &chan]),
            )
        } else {
            add_unique(&mut c.voiced, &who);
            (
                cat(&[&name, b" has given you voice in channel ", &chan]),
                cat(&[&who, b" now has voice in channel ", &chan]),
            )
        };
        if let Some(t) = target {
            self.general(t, &to_them);
        }
        self.general(id, &to_me);
    }

    pub(super) async fn channel_kick(&mut self, id: u64, s: &[u8]) {
        let Ok((who, chan)) =
            self.player_and_channel(id, s, b"Incorrect syntax: /chat kick <player> <channel>")
        else {
            return;
        };
        let Some(target) = self.online(&who) else {
            self.general(id, &cat(&[b"Player ", &who, b" is not online."]));
            return;
        };
        if target == id {
            self.general(id, b"You cannot kick yourself out of a channel.");
            return;
        }
        let Some(ch) = self.find_or_say(id, &chan) else {
            return;
        };
        let name = self.name(id);
        let Some(c) = self.chan(ch) else { return };
        if !c.is_owner(&name) && !c.is_moderator(&name) && !self.is_admin(id) {
            self.general(
                id,
                &cat(&[
                    b"You do not own or have moderator rights to channel ",
                    &chan,
                ]),
            );
            return;
        }
        if c.is_owner(&self.name(target)) {
            self.general(id, b"You cannot kick the owner out of the channel.");
            return;
        }
        if c.is_moderator(&who) && !c.is_owner(&name) {
            self.general(
                id,
                b"Only the channel owner can kick a moderator out of the channel.",
            );
            return;
        }
        if c.is_moderator(&who) {
            if let Some(c) = self.chm(ch) {
                remove_one(&mut c.moderators, &who);
            }
            self.general(
                target,
                &cat(&[
                    &name,
                    b" has removed your moderator rights to channel ",
                    &chan,
                ]),
            );
            self.general(
                id,
                &cat(&[
                    b"Removing moderator rights from ",
                    &who,
                    b" to channel ",
                    &chan,
                ]),
            );
        }
        self.general(
            target,
            &cat(&[&name, b" has kicked you from channel ", &chan]),
        );
        self.general(id, &cat(&[b"Kicked ", &who, b" from channel ", &chan]));
        self.leave_channels(target, &chan, false).await;
    }

    pub(super) fn toggle_invites(&mut self, id: u64) {
        let Some(c) = self.cm(id) else { return };
        c.allow_invites = !c.allow_invites;
        let m = if c.allow_invites {
            &b"You will now receive channel invitations."[..]
        } else {
            b"You will no longer receive channel invitations."
        };
        c.general(m);
    }

    pub(super) fn send_help(&mut self, id: u64) {
        for l in [
            &b"Chat Channel Commands:"[..],
            b"/join, /leave, /leaveall, /list, /announce, /autojoin, ;set",
            b";oplist, ;grant, ;invite, ;kick, ;moderate, ;password, ;voice",
            b";setowner, ;toggleinvites",
        ] {
            self.general(id, l);
        }
    }

    pub(super) fn send_uptime(&mut self, id: u64) {
        let mut ms = self.now;
        let d = ms / 86400000;
        ms -= d * 86400000;
        let h = ms / 3600000;
        ms -= h * 3600000;
        let m = ms / 60000;
        ms -= m * 60000;
        let s = ms / 1000;
        self.general(
            id,
            format!("UCS has been up for {d:02}d {h:02}h {m:02}m {s:02}s").as_bytes(),
        );
        let m = format!(
            "Chat Messages Sent: {}, Mail Messages Sent: {}",
            self.chat_sent, self.mail_sent
        );
        self.general(id, m.as_bytes());
    }

    /// Client::AccountUpdate: refresh status/hideme/karma/revoked once a minute.
    pub async fn account_update(&mut self, id: u64) {
        let now = self.now;
        let Some(c) = self.cm(id) else { return };
        if c.account_timer.check(false, now) {
            c.account_timer.start(60000, now);
            self.get_account_status(id).await;
        }
    }

    pub(super) async fn get_account_status(&mut self, id: u64) {
        let Some(acc) = self.client(id).map(|c| c.account_id) else {
            return;
        };
        if let Some(st) = self.db.get_account_status(acc).await
            && let Some(c) = self.cm(id)
        {
            c.status = st.status;
            c.hide_me = st.hide_me;
            c.karma = st.karma;
            c.revoked = st.revoked;
        }
    }

    pub fn send_keepalive(&mut self, id: u64) {
        self.send(id, OP_SESSION_READY, B::new());
    }

    pub(super) fn send_mailboxes(&mut self, id: u64) {
        let prefix = self.mail_prefix();
        let Some(c) = self.cm(id) else { return };
        let boxes: Vec<B> = c.chars.iter().map(|e| cat(&[&prefix, &e.name])).collect();
        let p = pkt_mailboxes(&join(&boxes, b","), boxes.len() as u32);
        c.send(OP_MAIL_LOGIN, p);
    }

    pub(super) async fn send_friends(&mut self, id: u64) {
        let Some(char_id) = self.client(id).map(Client::char_id) else {
            return;
        };
        let (friends, ignorees) = self.db.friends_and_ignore(char_id).await;
        let prefix = self.mail_prefix();
        let Some(c) = self.cm(id) else { return };
        for f in friends {
            c.send(OP_BUDDY, pkt_sub_name(1, &f, f.len()));
        }
        for i in ignorees {
            let n = cat(&[&prefix, &i]);
            c.send(OP_IGNORE, pkt_sub_name(0, &n, n.len()));
        }
    }

    /// Clientlist::IsCharacterOnline: the mail connection to notify for this character, if any.
    pub(super) fn mail_recipient_online(&self, name: &[u8]) -> Option<u64> {
        self.clients
            .iter()
            .filter(|c| c.is_mail_connection())
            .find(|c| {
                let n = c.mailbox_number_of(name);
                n == 0 || n == c.mailbox as i32
            })
            .map(|c| c.id)
    }

    pub(super) fn change_mailbox(&mut self, id: u64, n: i32) {
        let Some(c) = self.cm(id) else { return };
        // Fixed vs C++: a number with no mailbox behind it left the sender of mail without a name
        if n as usize >= c.chars.len() {
            return;
        }
        c.mailbox = n as u32;
        eq_log::info!("[client] New mailbox is [{}]", latin1(&c.mailbox_name()));
        c.send(OP_MAILBOX_CHANGE, pkt_mailbox_change(n));
    }

    /// Clientlist::CheckForStaleConnections: drop older connections of the same name and type.
    /// The C++ skips the element after each erase (and can step past end()); we drop them all.
    pub(super) async fn check_for_stale_connections(&mut self, id: u64) {
        let Some(c) = self.client(id) else { return };
        let (name, t) = (c.name(), c.conn_type);
        let old: Vec<u64> = self
            .clients
            .iter()
            .filter(|o| o.id != id && o.name() == name && o.conn_type == t)
            .map(|o| o.id)
            .collect();
        for o in old {
            eq_log::info!("[client] Removing old connection for [{}]", latin1(&name));
            self.delete_client(o).await;
        }
    }
}
