//! Chat and /who: Handle_OP_ChannelMessage and Client::ChannelMessageReceived / ChannelMessageSend
//! (zone/client.cpp), EntityList::ChannelMessage / ChannelMessageFromWorld (zone/entity.cpp),
//! WorldServer::SendChannelMessage, Client::WhoAll, and the world messages that reach clients
//! (ServerOP_ChannelMessage, EmoteMessage, WhoAllReply, KickPlayer, Motd, MultiLineMsg).

use eq_rof2::ops::*;

use crate::client::Client;
use crate::pod::{self, strcpy, strn0cpy};
use crate::servertalk::*;
use crate::structs::emu::*;
use crate::worldserver::chat;
use crate::{Server, log};

pub const CHAN_GUILD: u8 = 0;
pub const CHAN_GROUP: u8 = 2;
/// What `Client::channel_message_send` found to learn from: the language, the speaker's skill in it, and
/// whether the listener is the speaker (`Skills:SelfLanguageLearning`).
pub(crate) type LanguageLesson = (u8, u8, bool);
pub const CHAN_SHOUT: u8 = 3;
pub const CHAN_AUCTION: u8 = 4;
pub const CHAN_OOC: u8 = 5;
pub const CHAN_BROADCAST: u8 = 6;
pub const CHAN_TELL: u8 = 7;
pub const CHAN_SAY: u8 = 8;
pub const CHAN_PETITION: u8 = 10;
pub const CHAN_GMSAY: u8 = 11;
pub const CHAN_TELL_ECHO: u8 = 14;
pub const CHAN_RAID: u8 = 15;
pub const CHAN_UCS_RELAY: u8 = 20;
pub const CHAN_EMOTES: u8 = 22;

/// Language::CommonTongue / Unknown27 / MaxValue
const LANG_COMMON: u8 = 0;
const LANG_UNKNOWN27: u8 = 27;
const LANG_MAX: u8 = 100;
/// AccountStatus::QuestTroupe / GMAdmin (common/emu_constants.h)
pub const STATUS_QUEST_TROUPE: i16 = 80;
pub const STATUS_GM_ADMIN: i16 = 100;
/// string ids (zone/string_ids.h)
const WHOALL_NO_RESULTS: u32 = 5029;
const QUEUED_TELL: u32 = 2458;
const QUEUE_TELL_FULL: u32 = 2459;
const TOLD_NOT_ONLINE: u32 = 5046;
const TELL_QUEUED_MESSAGE: u32 = 5045;
const GUILD_NOT_MEMBER2: u32 = 12966;
const NO_PROPER_ACCESS: u32 = 5410;
const ECHO_GUILD: u32 = 310;

/// CleanMobName: '_' becomes a space; letters and '`' stay; everything else is dropped.
pub fn clean_mob_name(n: &[u8]) -> Vec<u8> {
    n.iter()
        .filter_map(|&c| match c {
            b'_' => Some(b' '),
            c if c.is_ascii_alphabetic() || c == b'`' => Some(c),
            _ => None,
        })
        .collect()
}

impl Client {
    /// Client::ChannelMessageSend: the OP_ChannelMessage this client sees.
    /// `Client::ChannelMessageSend`. The return is the language lesson of a group message
    /// (`Server::language_lesson` rolls for it): the language is one the listener has not mastered and
    /// the speaker knows at least as well.
    pub fn channel_message_send(
        &mut self,
        from: Option<&[u8]>,
        to: Option<&[u8]>,
        channel: u8,
        language: u8,
        language_skill: u8,
        msg: &[u8],
    ) -> Option<LanguageLesson> {
        if (channel == CHAN_PETITION && self.admin < STATUS_QUEST_TROUPE)
            || (channel == CHAN_GMSAY && !self.get_gm())
        {
            return None;
        }
        let mut m = msg.to_vec();
        m.truncate(4095);
        let mut cm: ChannelMessage_Struct = pod::zeroed();
        match from {
            Some(f) if !f.is_empty() => strcpy(&mut cm.sender, &clean_mob_name(f)),
            _ => strcpy(&mut cm.sender, b"ZServer"),
        }
        match to {
            Some(t) => strcpy(&mut cm.targetname, t),
            None if channel == CHAN_TELL => strcpy(&mut cm.targetname, &pod::cstr(&self.pp.name)),
            None => {}
        }
        let listener_skill;
        if language <= LANG_UNKNOWN27 {
            listener_skill = self.pp.languages[language as usize];
            cm.language = if listener_skill < 24 {
                LANG_UNKNOWN27 as u32
            } else {
                language as u32
            };
        } else {
            listener_skill = self.pp.languages[LANG_COMMON as usize];
            cm.language = LANG_COMMON as u32;
        }
        let eff = language_skill.min(listener_skill).min(LANG_MAX);
        cm.skill_in_language = eff as u32;
        cm.chan_num = channel as u32;
        let mut b = pod::to_vec(&cm);
        b.truncate(core::mem::offset_of!(ChannelMessage_Struct, message));
        b.extend_from_slice(&m);
        b.push(0);
        self.queue(OP_ChannelMessage, b);
        let own = pod::cstr(&cm.sender) == self.name;
        (channel == CHAN_GROUP
            && language <= LANG_UNKNOWN27
            && listener_skill < LANG_MAX
            && listener_skill <= language_skill)
            .then_some((language, language_skill, own))
    }

    /// Client::MessageString(type, string_id, args...): OP_FormattedMessage (no args: SimpleMessage).
    pub fn message_string_args(&mut self, mut typ: u32, string_id: u32, args: &[&[u8]]) {
        if crate::live_opcodes::message_filtered(&self.filters, typ) {
            return;
        }
        if typ == chat::EMOTE {
            typ = 4;
        }
        if args.is_empty() {
            return self.message_string(typ, string_id);
        }
        let mut b = 0i32.to_le_bytes().to_vec();
        b.extend(string_id.to_le_bytes());
        b.extend(typ.to_le_bytes());
        for a in args {
            b.extend_from_slice(a);
            b.push(0);
        }
        b.push(0);
        self.queue(OP_FormattedMessage, b);
    }

    /// Client::MessageString(type, string_id): OP_SimpleMessage.
    pub fn message_string(&mut self, typ: u32, string_id: u32) {
        if crate::live_opcodes::message_filtered(&self.filters, typ) {
            return;
        }
        let mut b = string_id.to_le_bytes().to_vec();
        b.extend(typ.to_le_bytes());
        b.extend(0u32.to_le_bytes());
        self.queue(OP_SimpleMessage, b);
    }
}

impl Server {
    /// Handle_OP_ChannelMessage
    pub async fn handle_channel_message(&mut self, id: u16, d: &[u8]) {
        let hdr = core::mem::offset_of!(ChannelMessage_Struct, message);
        if d.len() < size_of::<ChannelMessage_Struct>() {
            log!(
                Debug,
                "Size mismatch in OP_ChannelMessage expected [{}] got [{}]",
                size_of::<ChannelMessage_Struct>(),
                d.len()
            );
            return;
        }
        let Some(cm) = pod::read::<ChannelMessage_Struct>(d) else {
            return;
        };
        // cm->message is read as a C string: up to the first NUL, or the end of the packet
        let msg: Vec<u8> = d[hdr..].iter().take_while(|&&c| c != 0).copied().collect();
        // the automatic AFK reply does not reset /afk
        if !String::from_utf8_lossy(&msg).contains("Sorry, I am A.F.K.") {
            self.reset_afk_timer(id);
        }
        let controlled = self.client_ai_controlled(id);
        let Some(c) = self.cl(id) else { return };
        if controlled && c.pp.gm == 0 {
            c.message(chat::RED, "You try to speak but can't move your mouth!");
            return;
        }
        let lang = cm.language;
        let skill = if lang <= LANG_UNKNOWN27 as u32 {
            c.pp.languages[lang as usize]
        } else {
            LANG_MAX
        };
        let target = pod::cstr(&cm.targetname);
        self.channel_message_received(
            id,
            cm.chan_num as u8,
            lang as u8,
            skill,
            &msg,
            &target,
            false,
        )
        .await;
    }

    /// Client::ChannelMessageReceived
    #[allow(clippy::too_many_arguments)]
    pub async fn channel_message_received(
        &mut self,
        id: u16,
        chan: u8,
        mut language: u8,
        mut lang_skill: u8,
        orig: &[u8],
        targetname: &[u8],
        is_silent: bool,
    ) {
        let mut message = orig.to_vec();
        message.truncate(4095);
        let capture = self.rules.b("Chat:AlwaysCaptureCommandText");
        let suppress = self.rules.b("Chat:SuppressCommandErrors");
        if self.cl(id).is_none() {
            return;
        }
        if capture && message.first() == Some(&b'#') {
            let cmd_line = eq_db_repos::latin1_decode(&message);
            if let Some(rest) = cmd_line.strip_prefix("#guild") {
                self.handle_gm_guild_command(id, rest.trim()).await;
                return;
            }
            self.command_not_found(id, &message, suppress).await;
            return;
        }
        if capture && message.first() == Some(&b'^') {
            self.bot_chat_command(id, &message).await;
            return;
        }
        // anti-spam (Chat:EnableAntiSpam) for shout/auction/ooc/tell
        if self.rules.b("Chat:EnableAntiSpam")
            && targetname != b"discard"
            && matches!(chan, CHAN_SHOUT | CHAN_AUCTION | CHAN_OOC | CHAN_TELL)
            && !self.anti_spam_allows(id)
        {
            return;
        }
        self.pe_speech(id, chan, &message, targetname);
        // drunk garbling (not for a GM, nor OOC when it is server wide), then the profanity filter
        let drunk = self.cl(id).map_or((0, 0), |c| (c.pp.intoxication, c.pp.gm));
        if drunk.0 > 0 && drunk.1 == 0 && !(self.rules.b("Chat:ServerWideOOC") && chan == CHAN_OOC)
        {
            self.garble_message(&mut message, (drunk.0 / 3) as u8);
            language = LANG_COMMON;
            lang_skill = LANG_MAX;
        }
        if chan != CHAN_SAY {
            crate::profanity::redact(&self.profanity, &mut message);
        }
        if matches!(chan, CHAN_OOC | CHAN_GMSAY | CHAN_BROADCAST | CHAN_PETITION) {
            language = LANG_COMMON;
            lang_skill = LANG_MAX;
        }
        let Some((admin, revoked, level, karma)) = self
            .cl(id)
            .map(|c| (c.admin, c.revoked, c.level, c.total_karma))
        else {
            return;
        };
        let karma_limit = self.rules.i("Chat:KarmaGlobalChatLimit");
        let level_limit = self.rules.i("Chat:GlobalChatLevelLimit");
        let low = (karma as i64) < karma_limit as i64 && (level as i32) < level_limit;
        let ooc_muted = self.ooc_muted;
        match chan {
            CHAN_GUILD => {
                let Some((gid, rank, in_guild)) = self
                    .cl(id)
                    .map(|c| (c.guild_id, c.guildrank, c.is_in_a_guild()))
                else {
                    return;
                };
                if !in_guild {
                    if let Some(c) = self.cl(id) {
                        c.message_string(chat::DEFAULT_TEXT, GUILD_NOT_MEMBER2);
                    }
                } else if !self.guilds.check_permission(
                    gid,
                    rank,
                    crate::guilds::GUILD_ACTION_GUILD_CHAT_SPEAK_IN,
                ) {
                    if let Some(c) = self.cl(id) {
                        c.message_string(ECHO_GUILD, NO_PROPER_ACCESS);
                    }
                } else {
                    if !self
                        .send_channel_message(id, None, chan, gid, language, lang_skill, &message)
                        && let Some(c) = self.cl(id)
                    {
                        c.message(0, "Error: World server disconnected");
                    }
                }
            }
            CHAN_GROUP => {
                let name = self.name_of(id);
                if self.raid_id_of(&name).is_some() {
                    self.send_raid_chat(id, true, language, lang_skill, &message);
                } else {
                    self.send_group_chat(id, language, lang_skill, &message)
                        .await;
                }
            }
            CHAN_RAID => self.send_raid_chat(id, false, language, lang_skill, &message),
            CHAN_SHOUT => self.entity_channel_message(id, chan, language, lang_skill, &message),
            CHAN_AUCTION | CHAN_OOC => {
                let wide = if chan == CHAN_AUCTION {
                    "Chat:ServerWideAuction"
                } else {
                    "Chat:ServerWideOOC"
                };
                if !self.rules.b(wide) {
                    self.entity_channel_message(id, chan, language, lang_skill, &message);
                    return;
                }
                let Some(c) = self.cl(id) else { return };
                if !c.global_channel_timer.check() {
                    if targetname.is_empty() {
                        Box::pin(self.channel_message_received(
                            id, chan, language, lang_skill, &message, b"discard", false,
                        ))
                        .await;
                    }
                    return;
                }
                let name = if chan == CHAN_AUCTION {
                    "Auction"
                } else {
                    "OOC"
                };
                if chan == CHAN_OOC && ooc_muted && admin < STATUS_GM_ADMIN {
                    c.message(0, "OOC has been muted. Try again later.");
                    return;
                }
                if revoked {
                    c.message(
                        0,
                        &format!("You have been revoked. You may not talk on {name}."),
                    );
                    return;
                }
                if low {
                    c.message(
                        0,
                        &format!("You do not have permission to talk in {name} at this time."),
                    );
                    return;
                }
                if !self.send_channel_message(id, None, chan, 0, language, lang_skill, &message)
                    && let Some(c) = self.cl(id)
                {
                    c.message(0, "Error: World server disconnected");
                }
            }
            CHAN_BROADCAST | CHAN_GMSAY => {
                if admin < STATUS_QUEST_TROUPE {
                    if let Some(c) = self.cl(id) {
                        c.message(0, "Error: Only GMs can use this channel");
                    }
                } else if !self.send_channel_message(
                    id,
                    Some(targetname),
                    chan,
                    0,
                    language,
                    lang_skill,
                    &message,
                ) && let Some(c) = self.cl(id)
                {
                    c.message(0, "Error: World server disconnected");
                }
            }
            CHAN_TELL => {
                let Some(c) = self.cl(id) else { return };
                if !c.global_channel_timer.check() {
                    if targetname.is_empty() {
                        Box::pin(self.channel_message_received(
                            id, CHAN_TELL, language, lang_skill, &message, b"discard", false,
                        ))
                        .await;
                    }
                    return;
                }
                if revoked {
                    c.message(0, "You have been revoked. You may not send tells.");
                    return;
                }
                if low {
                    c.message(0, "You do not have permission to send tells at this time.");
                    return;
                }
                // '%' in a target name becomes '/' (target_name[64]: cut at 63 here)
                let t: Vec<u8> = targetname
                    .iter()
                    .take(63)
                    .map(|&b| if b == b'%' { b'/' } else { b })
                    .collect();
                if !self.send_channel_message(id, Some(&t), chan, 0, language, lang_skill, &message)
                    && let Some(c) = self.cl(id)
                {
                    c.message(0, "Error: World server disconnected");
                }
            }
            CHAN_SAY if message.first() == Some(&b'#') => {
                self.command_not_found(id, &message, suppress).await;
            }
            // client.cpp:1565: `^` is a bot command, or "Bots are disabled on this server."
            CHAN_SAY if message.first() == Some(&b'^') => {
                self.bot_chat_command(id, &message).await;
            }
            CHAN_SAY => {
                self.pe_say(id, &message);
                if !is_silent {
                    self.entity_channel_message(id, chan, language, lang_skill, &message);
                }
                // EVENT_SAY, proximity say and task speak-with (`quest_say`), then the emote and LDoN hails
                self.quest_say(id, &message, language);
                self.emote_hail_on_say(id, &message);
                self.quest_flush().await;
                self.ldon_hail_on_say(id);
            }
            CHAN_UCS_RELAY => {
                if !self.send_channel_message(id, None, chan, 0, language, lang_skill, &message)
                    && let Some(c) = self.cl(id)
                {
                    c.message(0, "Error: World server disconnected");
                }
            }
            CHAN_EMOTES => {
                let mut m = message.clone();
                m.truncate(512);
                let Some(c) = self.cl(id) else { return };
                // Emote_Struct: 4 unknown bytes, then "<name> <message>"
                let mut b = vec![0u8; 4];
                b.extend_from_slice(&c.name);
                b.push(b' ');
                b.extend_from_slice(&m);
                b.push(0);
                let range = self.rules.i("Range:Emote") as f32;
                // QueueCloseClients(.., FilterSocials)
                self.queue_close_filtered(
                    id,
                    OP_Emote,
                    &b,
                    true,
                    range,
                    None,
                    crate::filtered_msgs::F_SOCIALS,
                );
            }
            other => {
                if let Some(c) = self.cl(id) {
                    c.message(0, &format!("Channel ({other}) not implemented"));
                }
            }
        }
    }

    /// command_dispatch, and the "not recognized" answer when it is no command
    pub(crate) async fn command_not_found(&mut self, id: u16, message: &[u8], suppress: bool) {
        if self.command_dispatch(id, message, false).await != -2 {
            return;
        }
        // a script's EVENT_COMMAND (or, without one, its EVENT_SAY) may know the command
        let text = eq_db_repos::latin1_decode(message);
        // PlayerHasQuestSub(EVENT_COMMAND), not a search of the script files for the word: a tree whose files only
        // mention "command" has no event_command, and its say handler must get the text
        let has = |s: &Self, ev| s.quests.as_ref().is_some_and(|q| q.player_has_sub(ev));
        let handled = if has(self, crate::quest::Event::Command) {
            self.quest_event_player(crate::quest::Event::Command, id, &text)
        } else if has(self, crate::quest::Event::Say) {
            self.quest_event_player(crate::quest::Event::Say, id, &text)
        } else {
            0
        };
        if handled == 0
            && !suppress
            && let Some(c) = self.cl(id)
        {
            let m = format!("Command '{text}' not recognized.");
            c.message(chat::RED, &m);
        }
    }

    /// The Chat:EnableAntiSpam limiter of ChannelMessageReceived. False = drop the message.
    fn anti_spam_allows(&mut self, id: u16) -> bool {
        let interval = self.rules.i("Chat:IntervalDurationMS") as u32;
        let min = self.rules.i("Chat:MinimumMessagesPerInterval");
        let max = self.rules.i("Chat:MaximumMessagesPerInterval");
        let bypass = self.rules.i("Chat:MinStatusToBypassAntiSpam");
        let kick = self.rules.i("Chat:MaxMessagesBeforeKick");
        let Some(c) = self.cl(id) else { return false };
        if c.global_chat_limiter.check_reset(false) {
            c.global_chat_limiter.start(interval);
            c.attempted_messages = 0;
        }
        let mut allowed = (min as u32).wrapping_add(c.total_karma);
        if allowed > max as u32 {
            allowed = max as u32;
        }
        if bypass <= c.admin as i32 {
            allowed = 10000;
        }
        c.attempted_messages += 1;
        if c.attempted_messages > allowed {
            if c.attempted_messages as i64 > kick as i64 {
                c.kick("Sent too many chat messages at once.");
                return false;
            }
            let secs = c.global_chat_limiter.remaining() / 1000;
            c.message(
                0,
                &format!(
                    "You have been rate limited, you can send more messages in {secs} seconds."
                ),
            );
            return false;
        }
        true
    }

    /// EntityList::ChannelMessage: every client (say only within 200 units).
    pub(crate) fn entity_channel_message(
        &mut self,
        from: u16,
        chan: u8,
        language: u8,
        lang_skill: u8,
        msg: &[u8],
    ) {
        // a script's sender (Lua_EntityList::ChannelMessage) can be an NPC
        let Some(f) = (self.entity.clients.get(&from).map(|c| &c.mob))
            .or_else(|| self.entity.npcs.get(&from).map(|n| &n.mob))
        else {
            return;
        };
        let (pos, name) = (f.position, f.name.clone());
        for c in self.entity.clients.values_mut() {
            let (dx, dy, dz) = (
                c.position[0] - pos[0],
                c.position[1] - pos[1],
                c.position[2] - pos[2],
            );
            // shout/auction filters (FilterShouts/FilterAuctions) are not applied
            if chan != CHAN_SAY || (dx * dx + dy * dy + dz * dz).sqrt() < 200.0 {
                c.channel_message_send(Some(&name), None, chan, language, lang_skill, msg);
            }
        }
    }

    /// WorldServer::SendChannelMessage
    #[allow(clippy::too_many_arguments)]
    pub fn send_channel_message(
        &mut self,
        from: u16,
        to: Option<&[u8]>,
        chan: u8,
        guilddbid: u32,
        language: u8,
        lang_skill: u8,
        msg: &[u8],
    ) -> bool {
        if !self.world.connected() {
            return false;
        }
        let mut scm: ServerChannelMessage_Struct = pod::zeroed();
        match self.entity.clients.get(&from) {
            Some(c) => {
                strcpy(&mut scm.from, &c.name);
                scm.fromadmin = c.admin as u8;
            }
            None => {
                strcpy(&mut scm.from, b"ZServer");
                scm.fromadmin = 0;
            }
        }
        if let Some(t) = to {
            strn0cpy(&mut scm.to, t);
            strn0cpy(&mut scm.deliverto, t);
        }
        scm.noreply = 0;
        scm.chan_num = chan as u16;
        scm.guilddbid = guilddbid;
        scm.language = language;
        scm.lang_skill = lang_skill;
        scm.queued = 0;
        let mut b = pod::to_vec(&scm);
        b.truncate(core::mem::offset_of!(ServerChannelMessage_Struct, message));
        b.extend_from_slice(msg);
        b.push(0);
        // sizeof(ServerChannelMessage_Struct) + strlen + 1
        b.resize(size_of::<ServerChannelMessage_Struct>() + msg.len() + 1, 0);
        self.world.send(OP_CHANNEL_MESSAGE, &b)
    }

    /// Handle_OP_WhoAllRequest: /who all goes to world; the zone-only /who (type 0) is answered here
    /// (`zone_who`).
    pub fn handle_who_all_request(&mut self, id: u16, d: &[u8]) {
        let Some(w) = (d.len() == size_of::<Who_All_Struct>())
            .then(|| pod::read::<Who_All_Struct>(d))
            .flatten()
        else {
            log!(
                Error,
                "Wrong size on OP_WhoAll. Got: {}, Expected: {}",
                d.len(),
                size_of::<Who_All_Struct>()
            );
            return;
        };
        if w.r#type == 0 {
            self.zone_who(id, &w);
            return;
        }
        let connected = self.world.connected();
        let Some(c) = self.cl(id) else { return };
        if !connected {
            c.message(0, "Error: World server disconnected");
            return;
        }
        let mut s: ServerWhoAll_Struct = pod::zeroed();
        s.admin = c.admin;
        s.fromid = id as u32;
        strcpy(&mut s.from, &c.name);
        strn0cpy(&mut s.whom, &pod::cstr(&w.whom));
        s.lvllow = w.lvllow as u16;
        s.lvlhigh = w.lvlhigh as u16;
        s.gmlookup = w.gmlookup as u16;
        s.wclass = w.wclass as u16;
        s.wrace = w.wrace as u16;
        self.world.send(OP_WHO, pod::bytes(&s));
    }

    /// EntityList::ZoneWho: the /who of this zone, answered by the zone (the RoF2 client sends type 0).
    /// OP_WhoAllResponse in the emu layout (packed: header 64 bytes; per player the format string id, the
    /// player id string, the name; the rank string id and the guild "<name>"; two ids, the zone string id and
    /// zone, class, level, race and an empty account; and a last zero), which the RoF2 encoder widens.
    pub(crate) fn zone_who(&mut self, id: u16, who: &Who_All_Struct) {
        const NONE: u32 = 0xFFFF_FFFF;
        let whom = pod::cstr(&who.whom);
        let (wrace, wclass, low, high, guild) =
            (who.wrace, who.wclass, who.lvllow, who.lvlhigh, who.guildid);
        let Some(asker_admin) = self.entity.clients.get(&id).map(|c| c.admin) else {
            return;
        };
        let prefix = |text: &[u8], of: &[u8]| {
            // strncasecmp(of, text, strlen(whom)) == 0 for the whom length: `text` starts with `of`
            text.len() >= of.len() && text[..of.len()].eq_ignore_ascii_case(of)
        };
        let mut ids: Vec<u16> = self.entity.clients.keys().copied().collect();
        ids.sort_unstable();
        let mut body: Vec<u8> = vec![];
        let mut count = 0u32;
        for cid in ids {
            let c = &self.entity.clients[&cid];
            // Client::GMHideMe(asker)
            if c.gm_hide_me && c.admin > asker_admin {
                continue;
            }
            if wrace != NONE && u32::from(c.race) != wrace {
                continue;
            }
            if wclass != NONE && u32::from(c.class_) != wclass {
                continue;
            }
            if low != NONE && u32::from(c.level) < low {
                continue;
            }
            if high != NONE && u32::from(c.level) > high {
                continue;
            }
            let is_trader = c.bazaar.trader;
            let is_buyer = c.buyer.active;
            if guild != NONE {
                if guild == 0xFFFF_FFFC && !is_trader {
                    continue;
                }
                if guild == 0xFFFF_FFFB && !is_buyer {
                    continue;
                }
                if guild != c.guild_id {
                    continue;
                }
            }
            let guild_name = self
                .guilds
                .get_guild_name(c.guild_id)
                .unwrap_or_default()
                .to_string();
            if !whom.is_empty() && !prefix(&c.name, &whom) && !prefix(guild_name.as_bytes(), &whom)
            {
                continue;
            }
            count += 1;
            let in_guild = c.guild_id != u32::MAX && c.guild_id > 0 && !guild_name.is_empty();
            let guild_text = if in_guild {
                format!("<{guild_name}>")
            } else {
                String::new()
            };
            let anon = c.pp.anon;
            let format_id: u32 = match anon {
                1 => 5024, // %T1[ANONYMOUS] %2 %3
                2 => 5023, // %T1[ANONYMOUS] %2 %3 %4
                _ => 5025, // %T1[%2 %3] %4 (%5) %6 %7 %8 %9
            };
            let (class, level, race) = if anon == 0 {
                (u32::from(c.class_), u32::from(c.level), u32::from(c.race))
            } else {
                (0, 0, 0)
            };
            let rank: u32 = if is_trader {
                12315
            } else if is_buyer {
                6056
            } else if c.admin >= 10 && c.pp.gm != 0 {
                12312
            } else {
                NONE
            };
            body.extend(format_id.to_le_bytes());
            body.extend(NONE.to_le_bytes());
            body.extend(c.name.iter().take_while(|b| **b != 0));
            body.push(0);
            body.extend(rank.to_le_bytes());
            body.extend(guild_text.as_bytes());
            body.push(0);
            body.extend(NONE.to_le_bytes());
            body.extend(if c.is_ld() { 12313u32 } else { NONE }.to_le_bytes());
            body.extend(NONE.to_le_bytes()); // ZoneMSGID
            body.extend(0u32.to_le_bytes()); // Zone
            body.extend(class.to_le_bytes());
            body.extend(level.to_le_bytes());
            body.extend(race.to_le_bytes());
            body.push(0); // Account
            body.extend(0u32.to_le_bytes()); // Unknown100
        }
        let mut hdr: WhoAllReturnStruct = pod::zeroed();
        hdr.id = 0;
        hdr.playerineqstring = 5001;
        for (d, b) in hdr.line.iter_mut().zip(b"---------------------------") {
            *d = *b as i8;
        }
        hdr.unknown35 = 0x0A;
        hdr.playersinzonestring = match count {
            0 => 5029,
            1 => 5028, // There is %1 player in EverQuest.
            _ => 5036, // There are %1 players in EverQuest.
        };
        hdr.unknown52 = count;
        hdr.unknown56 = count;
        hdr.playercount = count;
        let mut out = pod::bytes(&hdr).to_vec();
        out.extend(body);
        if let Some(c) = self.cl(id) {
            c.queue(OP_WhoAllResponse, out);
        }
    }

    /// World messages for clients (the rest of WorldServer::HandleMessage this port has).
    pub fn world_handle_client_message(&mut self, op: u16, d: &[u8]) {
        match op {
            OP_CHANNEL_MESSAGE => self.world_channel_message(d),
            OP_EMOTE_MESSAGE => self.world_emote_message(d),
            OP_WHO_ALL_REPLY => {
                if self.zone.is_none() {
                    return;
                }
                let Some(w) = pod::read::<WhoAllReturnStruct>(d) else {
                    log!(Error, "WhoAllReturnStruct: Could not get return struct!");
                    return;
                };
                if w.id == 0 || w.id == 0xFFFF_FFFF {
                    log!(Error, "WhoAllReturnStruct: Could not get return struct!");
                    return;
                }
                let Some(c) = self
                    .entity
                    .clients
                    .get_mut(&(w.id as u16))
                    .filter(|_| w.id <= u16::MAX as u32)
                else {
                    return;
                };
                if d.len() == 64 {
                    c.message_string(chat::WHITE, WHOALL_NO_RESULTS);
                } else {
                    c.queue(OP_WhoAllResponse, d.to_vec());
                }
            }
            OP_SERVER_MOTD => {
                let Some(m) = (d.len() == size_of::<ServerMotd_Struct>())
                    .then(|| pod::read::<ServerMotd_Struct>(d))
                    .flatten()
                else {
                    return;
                };
                // SerializeBuffer.WriteString(motd)
                let mut b = pod::cstr(&m.motd);
                b.push(0);
                self.entity.queue_clients(None, false, OP_MOTD, &b);
            }
            OP_MULTI_LINE_MSG => {
                // ServerMultiLineMsg_Struct { char to[64]; char message[0]; }
                if d.len() < 64 {
                    return;
                }
                let to = pod::cstr_u8(&d[..64]);
                let msg = pod::cstr_u8(&d[64..]);
                if let Some(id) = self.entity.by_name(&to)
                    && let Some(c) = self.cl(id)
                {
                    c.queue(OP_MultiLineMsg, msg);
                }
            }
            OP_KICK_PLAYER => self.world_kick_player(d),
            OP_SHUTDOWN_ALL => {}
            // ServerOP_Petition: the C++ zone reads its copy of the petition list again; here the
            // table is the list (petitions.rs), so there is nothing to read
            OP_PETITION => {}
            _ => log!(Info, "Unhandled world opcode {op:#06x} ({} bytes)", d.len()),
        }
    }

    /// ServerOP_ChannelMessage
    fn world_channel_message(&mut self, d: &[u8]) {
        if self.zone.is_none() {
            return;
        }
        let hdr = core::mem::offset_of!(ServerChannelMessage_Struct, message);
        let Some(mut scm) = pod::read::<ServerChannelMessage_Struct>(d) else {
            return;
        };
        let msg = pod::cstr_u8(&d[hdr.min(d.len())..]);
        let (from, to) = (pod::cstr(&scm.from), pod::cstr(&scm.to));
        let chan = scm.chan_num as u8;
        if scm.deliverto[0] == 0 {
            // EntityList::ChannelMessageFromWorld (guild members only for guild chat: none here)
            for c in self.entity.clients.values_mut() {
                if chan == CHAN_GUILD
                    && (c.guild_id != scm.guilddbid
                        || !self.guilds.check_permission(
                            c.guild_id,
                            c.guildrank,
                            crate::guilds::GUILD_ACTION_GUILD_CHAT_SEE,
                        ))
                {
                    continue;
                }
                c.channel_message_send(
                    Some(&from),
                    Some(&to),
                    chan,
                    scm.language,
                    scm.lang_skill,
                    &msg,
                );
            }
            return;
        }
        let Some(id) = self.entity.by_name(&pod::cstr(&scm.deliverto)) else {
            return;
        };
        let Some(c) = self.cl(id) else { return };
        if !c.connected() {
            return;
        }
        if chan == CHAN_TELL_ECHO {
            // Tell_StringID(id, to, message): TELL_QUEUED_MESSAGE with (to, "<id>", message)
            match scm.queued {
                1 | 2 => {
                    let sid = if scm.queued == 1 {
                        QUEUED_TELL
                    } else {
                        QUEUE_TELL_FULL
                    }
                    .to_string();
                    c.message_string_args(
                        chat::ECHO_TELL,
                        TELL_QUEUED_MESSAGE,
                        &[&to, sid.as_bytes(), &msg],
                    );
                }
                3 => c.message_string_args(chat::ECHO_TELL, TOLD_NOT_ONLINE, &[&to]),
                // a tell echo is shown in the common tongue
                _ => {
                    c.channel_message_send(
                        Some(&from),
                        Some(&to),
                        chan,
                        LANG_COMMON,
                        LANG_MAX,
                        &msg,
                    );
                }
            }
        } else if chan == CHAN_TELL {
            c.channel_message_send(
                Some(&from),
                Some(&to),
                chan,
                scm.language,
                scm.lang_skill,
                &msg,
            );
            if scm.queued == 0 {
                // echo back so the sender sees "You told X, '...'"
                scm.chan_num = CHAN_TELL_ECHO as u16;
                scm.deliverto = [0; 64];
                strcpy(&mut scm.deliverto, &from);
                let mut b = d.to_vec();
                b[..hdr].copy_from_slice(&pod::to_vec(&scm)[..hdr]);
                self.world.send(OP_CHANNEL_MESSAGE, &b);
            }
        } else {
            c.channel_message_send(
                Some(&from),
                Some(&to),
                chan,
                scm.language,
                scm.lang_skill,
                &msg,
            );
        }
    }

    /// ServerOP_EmoteMessage: to one client, this zone's clients, or everyone; '^' splits lines.
    fn world_emote_message(&mut self, d: &[u8]) {
        if self.zone.is_none() {
            return;
        }
        let hdr = core::mem::offset_of!(ServerEmoteMessage_Struct, message);
        let Some(sem) = pod::read::<ServerEmoteMessage_Struct>(d) else {
            return;
        };
        let msg = pod::cstr_u8(&d[hdr.min(d.len())..]);
        let to = pod::cstr(&sem.to);
        let short = self
            .zone
            .as_ref()
            .map(|z| z.short_name.clone())
            .unwrap_or_default();
        // strtok on '^' skips empty pieces
        let lines: Vec<Vec<u8>> = if msg.contains(&b'^') {
            msg.split(|&c| c == b'^')
                .filter(|p| !p.is_empty())
                .map(|p| p.to_vec())
                .collect()
        } else {
            vec![msg.clone()]
        };
        if !to.is_empty() && !to.eq_ignore_ascii_case(short.as_bytes()) {
            let Some(id) = self.entity.by_name(&to) else {
                return;
            };
            let Some(c) = self.cl(id) else { return };
            for l in lines {
                c.message(sem.r#type, &eq_db_repos::latin1_decode(&l));
            }
            return;
        }
        if !to.is_empty() {
            // to this zone: one MessageStatus with the whole text
            self.message_status(sem.guilddbid, sem.minstatus, sem.r#type, &msg);
            return;
        }
        for l in lines {
            self.message_status(sem.guilddbid, sem.minstatus, sem.r#type, &l);
        }
    }

    /// ServerOP_KickPlayer (the C++ reads an uninitialized client pointer when name and account
    /// are both empty; that kicks no one here).
    fn world_kick_player(&mut self, d: &[u8]) {
        let Some(skp) = pod::read::<ServerKickPlayer_Struct>(d) else {
            return;
        };
        let name = pod::cstr(&skp.name);
        let id = if !name.is_empty() {
            self.entity.by_name(&name)
        } else if skp.account_id != 0 {
            self.entity.by_account_id(skp.account_id)
        } else {
            None
        };
        let Some(id) = id else { return };
        let admin = pod::cstr(&skp.adminname);
        let desc = self
            .zone
            .as_ref()
            .map(|z| format!(" in {}", z.description()))
            .unwrap_or_default();
        let Some(c) = self.cl(id) else { return };
        if skp.adminrank >= c.admin {
            c.world_kick();
            self.send_emote_message(
                Some(&admin),
                0,
                chat::WHITE,
                &format!(
                    "Remote Kick | {} booted{desc}.",
                    String::from_utf8_lossy(&name)
                ),
            );
        } else if c.pp.anon != 1 {
            self.send_emote_message(
                Some(&admin),
                0,
                chat::WHITE,
                &format!(
                    "Remote Kick | Your Status Level is not high enough to kick {}.",
                    String::from_utf8_lossy(&name)
                ),
            );
        }
    }

    pub async fn handle_gm_guild_command(&mut self, id: u16, rest: &str) {
        let is_gm = self.cl(id).is_some_and(|c| c.get_gm());
        if !is_gm {
            if let Some(c) = self.cl(id) {
                c.message(chat::RED, "Command '#guild' not recognized.");
            }
            return;
        }
        let parts: Vec<&str> = rest.split_whitespace().collect();
        if parts.is_empty() || parts[0].eq_ignore_ascii_case("help") {
            if let Some(c) = self.cl(id) {
                c.message(
                    chat::WHITE,
                    "#guild create [Character ID|Character Name] [Guild Name]",
                );
                c.message(chat::WHITE, "#guild delete [Guild ID]");
                c.message(chat::WHITE, "#guild info [Guild ID]");
                c.message(chat::WHITE, "#guild list");
                c.message(
                    chat::WHITE,
                    "#guild set [Character ID|Character Name] [Guild ID] (Guild ID 0 is Guildless)",
                );
                c.message(
                    chat::WHITE,
                    "#guild setleader [Guild ID] [Character ID|Character Name]",
                );
                c.message(
                    chat::WHITE,
                    "#guild setrank [Character ID|Character Name] [Rank]",
                );
            }
            return;
        }
        match parts[0].to_ascii_lowercase().as_str() {
            "create" => {
                if parts.len() < 3 {
                    if let Some(c) = self.cl(id) {
                        c.message(
                            chat::WHITE,
                            "Usage: #guild create [Character ID|Character Name] [Guild Name]",
                        );
                    }
                    return;
                }
                let target_arg = parts[1];
                let guild_name = parts[2..].join(" ");
                let leader_info = if let Ok(cid) = target_arg.parse::<u32>() {
                    self.char_info(cid).await
                } else {
                    self.char_info_by_name(target_arg).await
                };
                let Some(leader) = leader_info else {
                    if let Some(c) = self.cl(id) {
                        c.message(
                            chat::WHITE,
                            &format!("Character {target_arg} could not be found."),
                        );
                    }
                    return;
                };
                if let Some(existing) = self.guilds.find_guild_by_leader(leader.char_id) {
                    let gname = self
                        .guilds
                        .get_guild_name(existing)
                        .unwrap_or("Unknown")
                        .to_string();
                    if let Some(c) = self.cl(id) {
                        c.message(
                            chat::WHITE,
                            &format!(
                                "{} ({}) is already the leader of {} ({})",
                                leader.char_name, leader.char_id, gname, existing
                            ),
                        );
                    }
                    return;
                }
                match self
                    .guilds
                    .create_guild(&self.db, &guild_name, leader.char_id)
                    .await
                {
                    Ok(new_id) => {
                        self.guilds
                            .set_guild(
                                &self.db,
                                leader.char_id,
                                new_id,
                                crate::guilds::GUILD_LEADER,
                            )
                            .await;
                        if let Some(c) = self.cl(id) {
                            c.message(
                                chat::WHITE,
                                &format!(
                                    "Guild Created | Name: {} ({}) Leader: {} ({})",
                                    guild_name, new_id, leader.char_name, leader.char_id
                                ),
                            );
                        }
                        crate::guilds::GuildManager::send_guild_refresh(
                            &self.world,
                            new_id,
                            true,
                            true,
                            true,
                            true,
                        );
                        crate::guilds::GuildManager::send_to_world_send_guild_list(&self.world);
                        if let Some(lid) = self.entity.by_char_id(leader.char_id) {
                            // the guild's name first: the client builds "You have joined <name>"
                            // from the list when the guild id appearance arrives
                            let list = self.guilds.make_guild_list();
                            if let Some(lc) = self.cl(lid) {
                                lc.queue(eq_rof2::ops::OP_GuildsList, list);
                                lc.guild_id = new_id;
                                lc.guildrank = crate::guilds::GUILD_LEADER;
                                lc.guild_show = true;
                            }
                            self.send_appearance(
                                lid,
                                crate::guilds::APPEARANCE_GUILD_ID,
                                new_id,
                                true,
                            );
                            self.send_appearance(
                                lid,
                                crate::guilds::APPEARANCE_GUILD_RANK,
                                crate::guilds::GUILD_LEADER as u32,
                                true,
                            );
                            self.send_appearance(
                                lid,
                                crate::guilds::APPEARANCE_GUILD_SHOW,
                                1,
                                true,
                            );
                            self.client_update_who(lid, 0);
                            self.send_guild_zone_in_packets(lid).await;
                        }
                    }
                    Err(e) => {
                        if let Some(c) = self.cl(id) {
                            c.message(chat::WHITE, &format!("Guild creation failed: {e}"));
                        }
                    }
                }
            }
            "delete" => {
                if parts.len() < 2 {
                    if let Some(c) = self.cl(id) {
                        c.message(chat::WHITE, "Usage: #guild delete [Guild ID]");
                    }
                    return;
                }
                let Ok(gid) = parts[1].parse::<u32>() else {
                    if let Some(c) = self.cl(id) {
                        c.message(chat::WHITE, "Usage: #guild delete [Guild ID]");
                    }
                    return;
                };
                if !self.guilds.guild_exists(gid) {
                    if let Some(c) = self.cl(id) {
                        c.message(chat::WHITE, &format!("Guild ID {gid} could not be found."));
                    }
                    return;
                }
                let gname = self
                    .guilds
                    .get_guild_name(gid)
                    .unwrap_or("Unknown")
                    .to_string();
                let ok = self.guilds.delete_guild(&self.db, gid).await;
                if !ok {
                    if let Some(c) = self.cl(id) {
                        c.message(
                            chat::WHITE,
                            &format!("Guild Unsuccessfully Deleted | Name: {gname} ({gid})"),
                        );
                    }
                    return;
                }
                crate::guilds::GuildManager::send_guild_delete(&self.world, gid);
                if let Some(c) = self.cl(id) {
                    c.message(
                        chat::WHITE,
                        &format!("Guild Successfully Deleted | Name: {} ({})", gname, gid),
                    );
                }
            }
            "list" => {
                if self.guilds.guilds.is_empty() {
                    if let Some(c) = self.cl(id) {
                        c.message(chat::WHITE, "There are no Guilds to list.");
                    }
                } else {
                    let lines: Vec<String> = self
                        .guilds
                        .guilds
                        .values()
                        .map(|g| {
                            format!("Guild {} | Leader: ({}) Name: {}", g.id, g.leader, g.name)
                        })
                        .collect();
                    if let Some(c) = self.cl(id) {
                        c.message(chat::WHITE, &format!("Listing {} Guilds.", lines.len()));
                        for line in lines {
                            c.message(chat::WHITE, &line);
                        }
                    }
                }
            }
            // #guild info [Guild ID]: ZoneGuildManager::DescribeGuild (a character in a guild
            // without an id is shown the usage; no id otherwise does nothing)
            "info" => {
                let in_guild = self.cl(id).is_some_and(|c| c.is_in_a_guild());
                if parts.len() != 2 && in_guild {
                    if let Some(c) = self.cl(id) {
                        c.message(chat::WHITE, "#guild info [Guild ID]");
                    }
                } else if let Some(gid) = parts.get(1).and_then(|p| p.parse::<u32>().ok())
                    && gid != crate::guilds::GUILD_NONE
                {
                    self.describe_guild(id, gid).await;
                }
            }
            "set" => {
                if parts.len() < 3 {
                    if let Some(c) = self.cl(id) {
                        c.message(chat::WHITE, "#guild set [Character ID|Character Name] [Guild ID] (Guild ID 0 is Guildless)");
                    }
                    return;
                }
                let target_arg = parts[1];
                let Ok(gid) = parts[2].parse::<u32>() else {
                    if let Some(c) = self.cl(id) {
                        c.message(chat::WHITE, "Invalid Guild ID.");
                    }
                    return;
                };
                let target_info = if let Ok(cid) = target_arg.parse::<u32>() {
                    self.char_info(cid).await
                } else {
                    self.char_info_by_name(target_arg).await
                };
                let Some(target) = target_info else {
                    if let Some(c) = self.cl(id) {
                        c.message(
                            chat::WHITE,
                            &format!("Character {target_arg} could not be found."),
                        );
                    }
                    return;
                };
                let cid = target.char_id;
                let cname = target.char_name.clone();
                if gid == 0 || gid == crate::guilds::GUILD_NONE {
                    self.guilds.remove_member(&self.db, cid).await;
                    self.send_guild_member_remove(target.guild_id, cname.as_bytes());
                    if let Some(tid) = self.entity.by_char_id(cid) {
                        if let Some(tc) = self.cl(tid) {
                            tc.guild_id = crate::guilds::GUILD_NONE;
                            tc.guildrank = crate::guilds::GUILD_RANK_NONE;
                        }
                        self.send_appearance(
                            tid,
                            crate::guilds::APPEARANCE_GUILD_ID,
                            crate::guilds::GUILD_NONE,
                            true,
                        );
                        self.send_appearance(tid, crate::guilds::APPEARANCE_GUILD_RANK, 0, true);
                        self.client_update_who(tid, 0);
                    }
                    crate::guilds::GuildManager::send_char_refresh(
                        &self.world,
                        target.guild_id,
                        crate::guilds::GUILD_NONE,
                        cid,
                    );
                    if let Some(c) = self.cl(id) {
                        c.message(chat::WHITE, &format!("{cname} ({cid}) is now Guildless."));
                    }
                } else {
                    if !self.guilds.guild_exists(gid) {
                        if let Some(c) = self.cl(id) {
                            c.message(chat::WHITE, &format!("Guild ID {gid} could not be found."));
                        }
                        return;
                    }
                    self.guilds
                        .set_guild(&self.db, cid, gid, crate::guilds::GUILD_MEMBER)
                        .await;
                    if let Some(tid) = self.entity.by_char_id(cid) {
                        if let Some(tc) = self.cl(tid) {
                            tc.guild_id = gid;
                            tc.guildrank = crate::guilds::GUILD_MEMBER;
                            tc.guild_show = true;
                        }
                        self.send_appearance(tid, crate::guilds::APPEARANCE_GUILD_ID, gid, true);
                        self.send_appearance(
                            tid,
                            crate::guilds::APPEARANCE_GUILD_RANK,
                            crate::guilds::GUILD_MEMBER as u32,
                            true,
                        );
                        self.client_update_who(tid, 0);
                        self.send_guild_zone_in_packets(tid).await;
                    }
                    crate::guilds::GuildManager::send_char_refresh(
                        &self.world,
                        target.guild_id,
                        gid,
                        cid,
                    );
                    let gname = self
                        .guilds
                        .get_guild_name(gid)
                        .unwrap_or("Unknown")
                        .to_string();
                    if let Some(c) = self.cl(id) {
                        c.message(
                            chat::WHITE,
                            &format!("{cname} ({cid}) has been put into {gname} ({gid})."),
                        );
                    }
                }
            }
            "setrank" => {
                if parts.len() < 3 {
                    if let Some(c) = self.cl(id) {
                        c.message(
                            chat::WHITE,
                            "#guild setrank [Character ID|Character Name] [Rank]",
                        );
                    }
                    return;
                }
                let target_arg = parts[1];
                let Ok(rank) = parts[2].parse::<u8>() else {
                    if let Some(c) = self.cl(id) {
                        c.message(chat::WHITE, "Invalid rank number (1-8).");
                    }
                    return;
                };
                if !(1..=crate::guilds::GUILD_MAX_RANK).contains(&rank) {
                    if let Some(c) = self.cl(id) {
                        c.message(chat::WHITE, "Rank must be between 1 and 8.");
                    }
                    return;
                }
                let target_info = if let Ok(cid) = target_arg.parse::<u32>() {
                    self.char_info(cid).await
                } else {
                    self.char_info_by_name(target_arg).await
                };
                let Some(target) = target_info else {
                    if let Some(c) = self.cl(id) {
                        c.message(
                            chat::WHITE,
                            &format!("Character {target_arg} could not be found."),
                        );
                    }
                    return;
                };
                // BaseGuildManager::IsCharacterInGuild
                if target.guild_id == crate::guilds::GUILD_NONE || target.guild_id == 0 {
                    if let Some(c) = self.cl(id) {
                        c.message(
                            chat::WHITE,
                            &format!("{} is not in a guild.", target.char_name),
                        );
                    }
                    return;
                }
                self.guilds
                    .set_guild_rank(&self.db, target.char_id, rank)
                    .await;
                if let Some(tid) = self.entity.by_char_id(target.char_id) {
                    if let Some(tc) = self.cl(tid) {
                        tc.guildrank = rank;
                    }
                    self.send_appearance(
                        tid,
                        crate::guilds::APPEARANCE_GUILD_RANK,
                        rank as u32,
                        false,
                    );
                }
                crate::guilds::GuildManager::send_rank_update(
                    &self.world,
                    target.guild_id,
                    target.char_name.as_bytes(),
                    rank,
                    target.banker,
                    target.alt,
                );
                self.send_guild_members_list_to_guild(target.guild_id).await;
                if let Some(c) = self.cl(id) {
                    c.message(
                        chat::WHITE,
                        &format!("Set rank of {} to {rank}.", target.char_name),
                    );
                }
            }
            "setleader" => {
                if parts.len() < 3 {
                    if let Some(c) = self.cl(id) {
                        c.message(
                            chat::WHITE,
                            "#guild setleader [Guild ID] [Character ID|Character Name]",
                        );
                    }
                    return;
                }
                let Ok(gid) = parts[1].parse::<u32>() else {
                    if let Some(c) = self.cl(id) {
                        c.message(chat::WHITE, "Invalid Guild ID.");
                    }
                    return;
                };
                let target_arg = parts[2];
                let target_info = if let Ok(cid) = target_arg.parse::<u32>() {
                    self.char_info(cid).await
                } else {
                    self.char_info_by_name(target_arg).await
                };
                let Some(target) = target_info else {
                    if let Some(c) = self.cl(id) {
                        c.message(
                            chat::WHITE,
                            &format!("Character {target_arg} could not be found."),
                        );
                    }
                    return;
                };
                // UpdateDbGuildLeader: the old leader steps down with the new one's rise, members only
                if !self.set_guild_leader(gid, target.char_id).await {
                    if let Some(c) = self.cl(id) {
                        c.message(
                            chat::WHITE,
                            &format!("{} is not a member of guild {gid}.", target.char_name),
                        );
                    }
                    return;
                }
                if let Some(tid) = self.entity.by_char_id(target.char_id) {
                    if let Some(tc) = self.cl(tid) {
                        tc.guildrank = crate::guilds::GUILD_LEADER;
                    }
                    self.send_appearance(
                        tid,
                        crate::guilds::APPEARANCE_GUILD_RANK,
                        crate::guilds::GUILD_LEADER as u32,
                        false,
                    );
                }
                if let Some(c) = self.cl(id) {
                    c.message(
                        chat::WHITE,
                        &format!("{} is now leader of guild {gid}.", target.char_name),
                    );
                }
            }
            _ => {
                if let Some(c) = self.cl(id) {
                    c.message(chat::WHITE, "Unknown #guild subcommand. Use #guild help.");
                }
            }
        }
    }
}

#[cfg(test)]
mod setleader_tests {
    use crate::guilds::{GUILD_LEADER, GUILD_OFFICER, Guild};

    /// `#guild setleader` through `BaseGuildManager::UpdateDbGuildLeader`: the old leader steps down to officer.
    /// Before, both held rank 1.
    #[tokio::test]
    async fn a_gm_appointed_leader_replaces_the_old_one() {
        let tables = [
            ("guilds", "1 = 0"),
            ("guild_members", "1 = 0"),
            ("character_data", "1 = 0"),
        ];
        crate::itest::with_scratch(&tables, |db| async move {
            let (mut s, _) = crate::itest::server(0, db.clone(), vec![]);
            db.raw(&format!("INSERT INTO {} (`id`, `name`, `leader`, `motd`, `motd_setter`, `channel`, `url`, `favor`) VALUES (5, 'G', 1, '', '', '', '', 0)", db.t("guilds"))).await;
            db.raw(&format!("INSERT INTO {} (`id`, `account_id`, `name`) VALUES (2, 9002, 'Next')", db.t("character_data"))).await;
            db.raw(&format!("INSERT INTO {} (`char_id`, `guild_id`, `rank`, `tribute_enable`, `total_tribute`, `last_tribute`, `banker`, `public_note`, `alt`, `online`) VALUES (1, 5, {GUILD_LEADER}, 0, 0, 0, 1, '', 0, 0), (2, 5, 8, 0, 0, 0, 0, '', 0, 0)", db.t("guild_members"))).await;
            s.guilds.guilds.insert(5, Guild { id: 5, leader: 1, ..Default::default() });
            let mut c = crate::client::Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
            c.admin = 250;
            c.pp.gm = 1;
            let id = s.entity.add_client(c);
            s.handle_gm_guild_command(id, "setleader 5 2").await;
            let old = db.raw(&format!("SELECT `rank` FROM {} WHERE `char_id` = 1", db.t("guild_members"))).await;
            assert_eq!(old[0][0].as_deref(), Some(GUILD_OFFICER.to_string().as_bytes()));
        })
        .await;
    }
}

#[cfg(test)]
mod guild_chat_tests {
    /// `EntityList::ChannelMessageFromWorld` (entity.cpp:2284): a rank without "see guild chat" does not hear it.
    /// Before, every member did.
    #[test]
    fn guild_chat_is_heard_by_ranks_that_may_see_it() {
        let (mut s, _) = crate::itest::server(
            0,
            crate::itest::dead_db(),
            vec![crate::itest::test_zone_row()],
        );
        s.zone = Some(crate::zone::Zone::new(
            &s.store, &s.rules, 2, 0, 0, "qeytoqrg", 0, 0,
        ));
        let mut g = crate::guilds::Guild {
            id: 5,
            ..Default::default()
        };
        // ranks 1 to 7, not 8
        g.permissions[crate::guilds::GUILD_ACTION_GUILD_CHAT_SEE as usize] = 0xFE;
        s.guilds.guilds.insert(5, g);
        let mut ids = vec![];
        for rank in [1, 8] {
            let mut c = crate::client::Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
            c.client_state = crate::client::ClientState::Connected;
            c.conn_state = crate::client::ConnState::ClientConnectFinished;
            c.guild_id = 5;
            c.guildrank = rank;
            ids.push(s.entity.add_client(c));
        }
        let mut m: crate::chat::ServerChannelMessage_Struct = crate::pod::zeroed();
        m.chan_num = u16::from(crate::chat::CHAN_GUILD);
        m.guilddbid = 5;
        let mut d = crate::pod::to_vec(&m);
        d.extend_from_slice(b"hail\0");
        s.world_handle_client_message(crate::servertalk::OP_CHANNEL_MESSAGE, &d);
        let heard: Vec<usize> = ids
            .iter()
            .map(|i| s.entity.clients[i].outbox.len())
            .collect();
        assert_eq!(heard, [1, 0]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Lua `EntityList:ChannelMessage(npc, 8, 0, text)`: an NPC's say reaches the clients within 200 only.
    /// Before, the call was nil and only a client could send (EntityList::ChannelMessage).
    #[tokio::test]
    async fn a_script_channel_message_from_an_npc_reaches_the_clients_in_range() {
        let (mut s, _) = crate::itest::server(0, crate::itest::dead_db(), vec![]);
        let near = who_client(&mut s, "Near", 1, 1, 1, 0);
        let far = who_client(&mut s, "Far", 1, 1, 1, 0);
        s.entity.clients.get_mut(&far).unwrap().position = [500.0, 0.0, 0.0, 0.0];
        let t = crate::npc_types::NpcType::default();
        let npc = s.add_npc(crate::npc::Npc::new(
            std::sync::Arc::new(t),
            0,
            [10.0, 0.0, 0.0, 0.0],
            None,
        ));
        s.quest_list_op(eq_quest_lua::ListOp::ChannelMessage {
            from: u32::from(npc),
            channel: CHAN_SAY,
            language: 0,
            message: "hail".into(),
        })
        .await;
        let heard = |id: u16| {
            s.entity.clients[&id]
                .outbox
                .iter()
                .any(|(op, _)| *op == eq_rof2::ops::OP_ChannelMessage)
        };
        assert!(heard(near));
        assert!(!heard(far));
    }

    #[test]
    fn clean_mob_name_like_strings_legacy() {
        assert_eq!(clean_mob_name(b"a_rat01"), b"a rat");
        assert_eq!(clean_mob_name(b"Soandso`s#1"), b"Soandso`s");
    }

    #[test]
    fn account_status_like_emu_constants() {
        // common/emu_constants.h AccountStatus
        assert_eq!(STATUS_QUEST_TROUPE, 80);
        assert_eq!(STATUS_GM_ADMIN, 100);
    }

    fn who_client(s: &mut Server, name: &str, class: u8, level: u8, race: u16, admin: i16) -> u16 {
        use crate::client::{Client, ClientState, ConnState};
        let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
        c.client_state = ClientState::Connected;
        c.conn_state = ConnState::ClientConnectFinished;
        c.name = name.as_bytes().to_vec();
        c.class_ = class;
        c.level = level;
        c.race = race;
        c.admin = admin;
        s.entity.add_client(c)
    }

    /// `EntityList::ZoneWho` (entity.cpp:5000): a GM from status 10 (Steward) on is tagged in the zone /who. Before,
    /// only from 80.
    #[tokio::test]
    async fn a_guide_is_tagged_in_the_zone_who() {
        let (mut s, _) = crate::itest::server(0, crate::itest::dead_db(), vec![]);
        let gm = who_client(&mut s, "Guide", 1, 10, 1, 50);
        s.entity.clients.get_mut(&gm).unwrap().pp.gm = 1;
        let d = who_request(&mut s, gm, "", |_| {});
        assert!(d.windows(4).any(|w| w == 12312u32.to_le_bytes()));
    }

    /// client.cpp:1270-1300 (the anti-spam limiter): Minimum plus karma messages an interval, at most Maximum,
    /// no limit from MinStatusToBypassAntiSpam on, and the client is dropped past MaxMessagesBeforeKick.
    #[tokio::test]
    async fn the_anti_spam_rules_limit_and_kick() {
        use crate::client::ClientState;
        // (rules, karma, admin) -> (messages of five that pass, kicked)
        for (min, max, kick, karma, admin, passed, kicked) in [
            ("2", "12", "20", 0, 0, 2, false),
            ("2", "12", "20", 2, 0, 4, false),
            ("2", "3", "20", 9, 0, 3, false),
            ("2", "12", "3", 0, 0, 2, true),
            ("2", "12", "3", 0, 100, 5, false),
        ] {
            let (mut s, _) = crate::itest::server(0, crate::itest::dead_db(), vec![]);
            let id = who_client(&mut s, "Spam", 1, 1, 1, admin);
            s.rules.set("Chat:MinimumMessagesPerInterval", min);
            s.rules.set("Chat:MaximumMessagesPerInterval", max);
            s.rules.set("Chat:MaxMessagesBeforeKick", kick);
            s.rules.set("Chat:MinStatusToBypassAntiSpam", "100");
            s.entity.clients.get_mut(&id).unwrap().total_karma = karma;
            let got = (0..5).filter(|_| s.anti_spam_allows(id)).count();
            let state = s.entity.clients[&id].client_state;
            let at = format!("{min} {max} {kick} {karma} {admin}");
            assert_eq!(got, passed, "{at}");
            assert_eq!(state == ClientState::Kicked, kicked, "{at}");
        }
    }

    /// client.cpp:1404-1500: under both Chat:KarmaGlobalChatLimit and Chat:GlobalChatLevelLimit a client may not
    /// talk in OOC.
    #[tokio::test]
    async fn global_chat_needs_the_karma_or_the_level() {
        for (karma_limit, level_limit, refused) in
            [("72", "8", true), ("10", "8", false), ("72", "5", false)]
        {
            let (mut s, _) = crate::itest::server(0, crate::itest::dead_db(), vec![]);
            // level 5 with 10 karma, past the second a client waits between global messages
            crate::timer::set_for_test(0);
            let id = who_client(&mut s, "Newbie", 1, 5, 1, 0);
            s.entity.clients.get_mut(&id).unwrap().total_karma = 10;
            s.rules.set("Chat:KarmaGlobalChatLimit", karma_limit);
            s.rules.set("Chat:GlobalChatLevelLimit", level_limit);
            crate::timer::set_for_test(5_000);
            s.channel_message_received(id, CHAN_OOC, 0, 100, b"hi", b"", false)
                .await;
            let out = &s.entity.clients[&id].outbox;
            let told = out
                .iter()
                .any(|(_, b)| b.windows(29).any(|w| w == b"You do not have permission to"));
            assert_eq!(told, refused, "{karma_limit} {level_limit}");
        }
    }

    fn who_request(
        s: &mut Server,
        from: u16,
        whom: &str,
        tweak: impl Fn(&mut Who_All_Struct),
    ) -> Vec<u8> {
        let mut w: Who_All_Struct = pod::zeroed();
        for (i, b) in whom.bytes().enumerate() {
            w.whom[i] = b as i8;
        }
        w.wrace = 0xFFFF_FFFF;
        w.wclass = 0xFFFF_FFFF;
        w.lvllow = 0xFFFF_FFFF;
        w.lvlhigh = 0xFFFF_FFFF;
        w.gmlookup = 0xFFFF_FFFF;
        w.guildid = 0xFFFF_FFFF;
        tweak(&mut w);
        s.entity.clients.get_mut(&from).unwrap().outbox.clear();
        s.handle_who_all_request(from, pod::bytes(&w));
        s.entity.clients[&from]
            .outbox
            .iter()
            .find(|(op, _)| *op == OP_WhoAllResponse)
            .map(|(_, d)| d.clone())
            .expect("a who answer")
    }

    /// The names of the players in a /who answer and its player count (header at 60; per player the format
    /// id, the id string, the name, then 5 + guild + 1 ... as the upstream packing).
    fn who_names(d: &[u8]) -> (u32, Vec<String>) {
        let count = u32::from_le_bytes(d[60..64].try_into().unwrap());
        let mut at = 64;
        let mut names = vec![];
        for _ in 0..count {
            at += 8;
            let n: Vec<u8> = d[at..].iter().take_while(|b| **b != 0).copied().collect();
            at += n.len() + 1;
            names.push(String::from_utf8(n).unwrap());
            at += 4; // rank
            let g = d[at..].iter().take_while(|b| **b != 0).count();
            at += g + 1 + 4 + 4 + 4 + 4 + 4 + 4 + 4 + 1 + 4;
        }
        assert_eq!(at, d.len(), "the packet is exactly the players it counts");
        (count, names)
    }

    /// the text of the last OP_ChannelMessage a client was sent
    fn last_channel_text(s: &Server, id: u16) -> String {
        let (_, d) = s.entity.clients[&id]
            .outbox
            .iter()
            .rev()
            .find(|(op, _)| *op == OP_ChannelMessage)
            .expect("a channel message");
        let hdr = core::mem::offset_of!(ChannelMessage_Struct, message);
        String::from_utf8(pod::cstr_u8(&d[hdr..])).unwrap()
    }

    #[tokio::test(flavor = "current_thread")]
    async fn the_profanity_list_redacts_every_channel_but_say() {
        let (mut s, _) = crate::itest::server(0, crate::itest::dead_db(), vec![]);
        let a = who_client(&mut s, "Aaa", 1, 10, 1, 0);
        let b = who_client(&mut s, "Bbb", 1, 10, 1, 0);
        s.profanity = vec![b"darn".to_vec()];
        s.channel_message_received(a, CHAN_SHOUT, LANG_COMMON, LANG_MAX, b"Darn it", b"", false)
            .await;
        assert_eq!(last_channel_text(&s, b), "**** it");
        s.entity.clients.get_mut(&b).unwrap().outbox.clear();
        s.channel_message_received(a, CHAN_SAY, LANG_COMMON, LANG_MAX, b"Darn it", b"", false)
            .await;
        assert_eq!(last_channel_text(&s, b), "Darn it");
    }

    #[tokio::test(flavor = "current_thread")]
    async fn who_in_the_zone_lists_filters_and_hides() {
        let (mut s, _) = crate::itest::server(0, crate::itest::dead_db(), vec![]);
        let me = who_client(&mut s, "Asker", 1, 10, 1, 0);
        let _bard = who_client(&mut s, "Bardo", 8, 60, 2, 0);
        let gm = who_client(&mut s, "Gmhidden", 2, 70, 1, 200);
        s.entity.clients.get_mut(&gm).unwrap().gm_hide_me = true;
        let anon = who_client(&mut s, "Secret", 3, 50, 4, 0);
        s.entity.clients.get_mut(&anon).unwrap().pp.anon = 1;
        // everybody but the hidden GM, in entity order
        let d = who_request(&mut s, me, "", |_| {});
        let (n, names) = who_names(&d);
        assert_eq!(
            (n, names.as_slice()),
            (3, &["Asker", "Bardo", "Secret"].map(String::from)[..])
        );
        assert_eq!(
            u32::from_le_bytes(d[40..44].try_into().unwrap()),
            5036,
            "There are %1 players"
        );
        // the encoder of the RoF2 client takes it
        eq_rof2::encode(&eq_rof2::Context::default(), OP_WhoAllResponse, &d).unwrap();
        // by name prefix (case blind), class, level range
        let (n, names) = who_names(&who_request(&mut s, me, "bar", |_| {}));
        assert_eq!((n, names), (1, vec!["Bardo".to_string()]));
        let (n, _) = who_names(&who_request(&mut s, me, "", |w| w.wclass = 8));
        assert_eq!(n, 1);
        let (n, _) = who_names(&who_request(&mut s, me, "", |w| {
            w.lvllow = 11;
            w.lvlhigh = 59;
        }));
        assert_eq!(
            n, 1,
            "Secret (anonymous) still has a level 50 for the filter"
        );
        // a GM of higher status sees the hidden one
        let boss = who_client(&mut s, "Boss", 1, 1, 1, 255);
        let (_, names) = who_names(&who_request(&mut s, boss, "gm", |_| {}));
        assert_eq!(names, vec!["Gmhidden".to_string()]);
        // nobody matches: the empty list says so
        let d = who_request(&mut s, me, "zzz", |_| {});
        assert_eq!(who_names(&d).0, 0);
        assert_eq!(u32::from_le_bytes(d[40..44].try_into().unwrap()), 5029);
        // the anonymous player shows no class, level or race
        let d = who_request(&mut s, me, "secret", |_| {});
        let tail = &d[d.len() - 29 - 4..d.len() - 4];
        assert_eq!(&tail[16..28], &[0u8; 12], "class, level and race are zero");
    }
}
