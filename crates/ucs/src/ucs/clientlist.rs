//! Clientlist.

use super::*;

impl Ucs {
    // ----- Clientlist ------------------------------------------------------------------------------

    /// One app packet from a client (Clientlist::Process switch). Returns false when the key was bad
    /// and the connection must be dropped.
    pub async fn handle_packet(&mut self, id: u64, op: &str, p: &[u8]) -> bool {
        match op {
            OP_MAIL_LOGIN => self.mail_login(id, p).await,
            OP_MAIL => {
                // Fixed vs C++ (which runs the command for a connection that never logged in: mail
                // from a nameless sender to any character, channel commands for nobody). A client
                // sends its login first; one that has no character after it is dropped.
                if self.client(id).is_none_or(|c| c.chars.is_empty()) {
                    eq_log::info!("[client] A command before the login, closing connection.");
                    return false;
                }
                let cmd = cstr(p.get(1..).unwrap_or_default()).to_vec();
                if !cmd.is_empty() {
                    let directed = contains(&lower(&cmd), b"leave");
                    self.process_command(id, &cmd, directed).await;
                }
                true
            }
            _ => {
                eq_log::info!("[client] Unhandled chat opcode {op}");
                true
            }
        }
    }

    async fn mail_login(&mut self, id: u64, p: &[u8]) -> bool {
        let buf = p.get(1..).unwrap_or_default();
        let mailbox = cstr(buf).to_vec();
        let rest = buf.get(mailbox.len() + 1..).unwrap_or_default();
        if cstr(rest).len() != 9 {
            eq_log::info!(
                "[client] Mail key is the wrong size. Version of world incompatible with UCS."
            );
            return false;
        }
        if let Some(c) = self.cm(id) {
            c.set_connection_type(rest[0]);
        }
        let key = cstr(&rest[1..]).to_vec();
        let lp = find_last_of(&mailbox, b".");
        let name = if lp == NPOS {
            mailbox.clone()
        } else {
            mailbox[lp + 1..].to_vec()
        };
        eq_log::info!(
            "[client] Received login for user [{}] with key [{}]",
            latin1(&mailbox),
            latin1(&key)
        );
        let ip = self.client(id).map_or(0, |c| c.ip);
        if !self
            .db
            .verify_mail_key(&name, ip, &key, self.rules.enable_mail_key_ip_verification)
            .await
        {
            eq_log::info!(
                "[client] Chat Key for [{}] does not match, closing connection.",
                latin1(&mailbox)
            );
            return false;
        }
        let (account, chars) = self.db.find_account(&name).await;
        if let Some(c) = self.cm(id) {
            c.chars = chars;
            c.account_id = account;
            // a second login is another list of characters: the mailbox number of the first means nothing
            c.mailbox = 0;
        }
        self.get_account_status(id).await;
        if self
            .client(id)
            .is_some_and(|c| c.conn_type == ConnType::Combined)
        {
            self.send_friends(id).await;
        }
        self.send_mailboxes(id);
        self.check_for_stale_connections(id).await;
        true
    }

    /// Clientlist::ProcessOPMailCommand
    pub async fn process_command(&mut self, id: u64, cmd: &[u8], directed: bool) {
        if cmd.is_empty() {
            return;
        }
        if cmd[0].is_ascii_digit() {
            self.send_channel_message_by_number(id, cmd);
            return;
        }
        if cmd[0] == b'#' {
            self.send_channel_message(id, cmd);
            return;
        }
        let sp = find_first_of(cmd, b" ", 0);
        let (command, mut params) = if sp == NPOS {
            (cmd.to_vec(), B::new())
        } else {
            let ps = find_first_not_of(cmd, b" ", sp);
            (
                cmd[..sp].to_vec(),
                if ps == NPOS {
                    B::new()
                } else {
                    cmd[ps..].to_vec()
                },
            )
        };
        let code = COMMANDS
            .iter()
            .position(|c| c.as_bytes().eq_ignore_ascii_case(&command));
        match code.map(|i| COMMANDS[i]) {
            Some("join") => {
                if !directed {
                    let saved = self.db.current_player_channels(&self.name(id)).await;
                    if !saved.is_empty() {
                        params.extend(cat(&[b", ", &join(&saved, b", ")]));
                    }
                    params = remove_duplicate_channels(&params);
                }
                self.join_channels(id, &params, directed).await;
            }
            Some("leaveall") => self.leave_all_channels(id, true, true).await,
            Some("leave") => self.leave_channels(id, &params, directed).await,
            Some("listall") => self.send_all_channels(id),
            Some("list") => self.process_channel_list(id, &params),
            Some("set") => {
                self.leave_all_channels(id, false, false).await;
                self.join_channels(id, &params, directed).await;
            }
            Some("announce") => self.toggle_announce(id, &params),
            Some("setowner") => self.set_channel_owner(id, &params).await,
            Some("oplist") => self.op_list(id, &params),
            Some("invite") => self.channel_invite(id, &params),
            Some("grant") => self.channel_grant_moderator(id, &params).await,
            Some("moderate") => self.channel_moderate(id, &params),
            Some("voice") => self.channel_grant_voice(id, &params).await,
            Some("kick") => self.channel_kick(id, &params).await,
            Some("password") => self.set_channel_password(id, &params).await,
            Some("toggleinvites") => self.toggle_invites(id),
            Some("afk") | Some("setmailforwarding") => {}
            Some("uptime") => self.send_uptime(id),
            Some("getheaders") => self.send_headers(id).await,
            Some("getbody") => self.send_body(id, to_int(&params)).await,
            Some("mailto") => self.process_mail_to(id, &params).await,
            Some("setmessagestatus") => {
                eq_log::info!("[mail] Set Message Status, Params: [{}]", latin1(&params));
                self.process_set_message_status(id, &params).await;
            }
            Some("selectmailbox") => {
                // the C++ substr(npos) throws when there is no digit; we ignore the command
                let n = find_first_of(&params, b"0123456789", 0);
                if n != NPOS {
                    self.change_mailbox(id, to_int(&params[n..]));
                }
            }
            Some("buddy") => self.command_buddy(id, &remove_apostrophes(&params)).await,
            Some("ignoreplayer") => self.command_ignore(id, &remove_apostrophes(&params)).await,
            _ => {
                self.send_help(id);
                eq_log::info!("[client] Unhandled OP_Mail command: [{}]", latin1(cmd));
            }
        }
    }

    /// ServerOP_UCSMessage from world: from\0message\0
    pub async fn world_ucs_message(&mut self, p: &[u8]) {
        let from = cstr(p).to_vec();
        let msg = cstr(p.get(from.len() + 1..).unwrap_or_default()).to_vec();
        eq_log::info!(
            "[world] Player: [{}], Sent Message: [{}]",
            latin1(&from),
            latin1(&msg)
        );
        let c = self.online(&from);
        if msg.len() < 2 {
            return;
        }
        let Some(c) = c else {
            eq_log::info!("[world] Client not found");
            return;
        };
        if msg[0] == b';' {
            let v = self.client(c).map_or(Version::Unknown, |c| c.version);
            let m = client_to_server_links(v.links(), &msg[1..]);
            self.send_channel_message_by_number(c, &m);
        } else if msg[0] == b'[' {
            self.process_command(c, &msg[1..], true).await;
        }
    }

    /// ServerOP_UCSMailMessage from world: ServerMailMessageHeader_Struct {from[64], to[64], subject[128], message[]}
    pub async fn world_mail_message(&mut self, p: &[u8]) {
        if p.len() < 256 {
            eq_log::info!(
                "[world] short ServerOP_UCSMailMessage ({} bytes), ignored",
                p.len()
            );
            return;
        }
        let (from, to, subject, msg) = (
            cstr(&p[..64]),
            cstr(&p[64..128]),
            cstr(&p[128..256]),
            cstr(&p[256..]),
        );
        let recipient = cat(&[b"SOE.EQ.", &self.short_name, b".", to]);
        self.send_mail(&recipient, from, subject, msg, b"", &mut HashSet::new())
            .await;
    }
}
