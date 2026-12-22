//! Guild extras of upstream client_packet.cpp: `Handle_OP_GuildLeader`, `OP_GuildStatus`,
//! `OP_GuildManageBanker`, `OP_BankerChange` (the coin conversion at a banker), and the guild manager's
//! `SetGuildLeader` / banker and alt flags (common/guild_base.cpp).
use eq_rof2::ops::*;

use crate::Server;
use crate::guilds::*;
use crate::inventory::USE_NPC_RANGE2;
use crate::worldserver::chat;

const LIGHT_GRAY: u32 = 7;
const MEMBER_OF_X_GUILD: u32 = 12256;
const OFFICER_OF_X_GUILD: u32 = 12257;
const LEADER_OF_X_GUILD: u32 = 12258;
const NOT_IN_A_GUILD: u32 = 12259;
const TARGET_PLAYER_FOR_GUILD_STATUS: u32 = 12260;

/// The bytes up to the first NUL.
fn cs(b: &[u8]) -> &[u8] {
    &b[..b.iter().position(|&x| x == 0).unwrap_or(b.len())]
}

fn text(b: &[u8]) -> String {
    eq_db_repos::latin1_decode(cs(b))
}

/// The carried or banked coin as the fewest coins: negative counts are zero first (BankerChange).
/// When the platinum of the total does not fit the field, the purse is left as it is (the C++ cap threw the
/// excess away).
fn convert_coin(p: &mut i32, g: &mut i32, s: &mut i32, c: &mut i32) {
    let total = (*c).max(0) as u64
        + (*s).max(0) as u64 * 10
        + (*g).max(0) as u64 * 100
        + (*p).max(0) as u64 * 1000;
    let Ok(plat) = i32::try_from(total / 1000) else {
        return;
    };
    *c = (total % 10) as i32;
    *s = (total / 10 % 10) as i32;
    *g = (total / 100 % 10) as i32;
    *p = plat;
}

/// May `actor` change the alt flag of `target`? Their own, or with the permission. (The C++ compared the
/// typed name as a prefix of the actor's own, so "Ann" could change "Anna"; the character ids are compared.)
fn alt_edit_allowed(actor_cid: u32, target_cid: u32, has_permission: bool) -> bool {
    actor_cid == target_cid || has_permission
}

/// Why a leadership transfer is refused, if it is: the actor must be the guild's current leader, the
/// recipient another member of the same guild.
fn leader_transfer_refusal(
    guild_leader: u32,
    actor_cid: u32,
    target_cid: u32,
    target_guild: u32,
    gid: u32,
) -> Option<&'static str> {
    if guild_leader != actor_cid {
        Some("You must be the guild leader to reassign guild leadership.")
    } else if target_cid == actor_cid {
        Some("You already lead the guild.")
    } else if target_guild != gid {
        Some("That player must be a member of your guild to become its leader.")
    } else {
        None
    }
}

/// why `set_guild_leader` changed nothing
pub(crate) enum LeaderError {
    NoGuild,
    NotAMember,
    Database,
}

impl Server {
    /// BaseGuildManager::SetGuildLeader: the old leader becomes an officer without the banker flag, the new
    /// one the leader with it, then the refreshes. An old leader without a member row (left, deleted) is
    /// passed over, so the guild can be repaired.
    pub(crate) async fn set_guild_leader(
        &mut self,
        guild_id: u32,
        new_leader: u32,
    ) -> Result<(), LeaderError> {
        let Some(old_leader) = self.guilds.get_guild(guild_id).map(|g| g.leader) else {
            return Err(LeaderError::NoGuild);
        };
        let g = self.db.t("guilds");
        let m = self.db.t("guild_members");
        // the guild row and both member rows change together or not at all, each scoped to this guild
        let leads = format!("SELECT `leader` FROM {g} WHERE `id` = {guild_id} FOR UPDATE");
        let member = format!(
            "SELECT 1 FROM {m} WHERE `char_id` = {new_leader} AND `guild_id` = {guild_id} FOR UPDATE"
        );
        let queries = [
            format!("UPDATE {g} SET `leader` = {new_leader} WHERE `id` = {guild_id}"),
            format!(
                "UPDATE {m} SET `rank` = {GUILD_OFFICER}, `banker` = 0 WHERE `char_id` = {old_leader} AND `guild_id` = {guild_id}"
            ),
            format!(
                "UPDATE {m} SET `rank` = {GUILD_LEADER}, `banker` = 1 WHERE `char_id` = {new_leader} AND `guild_id` = {guild_id}"
            ),
        ];
        let db = self.db.clone();
        let done = async {
            use mysql_async::prelude::Queryable;
            let mut c = db.conn().await?;
            let mut tx = c.start_transaction(mysql_async::TxOpts::default()).await?;
            // this zone may have missed a change of leader: the one it still knows must not hand the guild on
            let leader: Option<u32> = tx.query_first(&leads).await?;
            if leader != Some(old_leader) {
                return Ok::<_, mysql_async::Error>(Err((LeaderError::Database, leader)));
            }
            if tx.query_first::<i64, _>(&member).await?.is_none() {
                return Ok(Err((LeaderError::NotAMember, leader)));
            }
            for q in &queries {
                tx.query_drop(q).await?;
            }
            tx.commit().await?;
            Ok(Ok(()))
        }
        .await;
        match done {
            Ok(Ok(())) => {}
            Ok(Err((why, leader))) => {
                if let (Some(g), Some(l)) = (self.guilds.guilds.get_mut(&guild_id), leader) {
                    g.leader = l;
                }
                return Err(why);
            }
            Err(_) => return Err(LeaderError::Database),
        }
        if let Some(g) = self.guilds.guilds.get_mut(&guild_id) {
            g.leader = new_leader;
        }
        GuildManager::send_guild_refresh(&self.world, guild_id, false, false, false, false);
        GuildManager::send_char_refresh(&self.world, GUILD_NONE, guild_id, old_leader);
        GuildManager::send_char_refresh(&self.world, GUILD_NONE, guild_id, new_leader);
        Ok(())
    }

    /// Handle_OP_GuildLeader: GuildMakeLeader_Struct {requestor[64]; new_leader[64]}. Same zone only.
    pub(crate) async fn handle_guild_leader(&mut self, id: u16, d: &[u8]) {
        if d.len() != 128 {
            crate::log!(
                Error,
                "Received OP_Handle_GuildLeader packet of size {} which should be 128",
                d.len()
            );
            return;
        }
        let Some(nid) = self.entity.by_name(cs(&d[64..128])) else {
            if let Some(c) = self.cl(id) {
                c.message(
                    chat::RED,
                    "Both players must be in the same zone to transfer guild leadership.",
                );
            }
            return;
        };
        let Some((gid, me, my_cid)) = self
            .cl(id)
            .map(|c| (c.guild_id, c.name.clone(), c.character_id))
        else {
            return;
        };
        let Some((new_cid, new_name, new_guild)) = self
            .cl(nid)
            .map(|c| (c.character_id, c.name.clone(), c.guild_id))
        else {
            return;
        };
        // Deviation: the actor is checked against the guild's current leader id and the recipient must be a
        // member of the same guild (the C++ checks the rank flag and leaves the recipient's guild unchecked)
        let leader = self.guilds.get_guild(gid).map_or(0, |g| g.leader);
        if let Some(why) = leader_transfer_refusal(leader, my_cid, new_cid, new_guild, gid) {
            if let Some(c) = self.cl(id) {
                c.message(chat::RED, why);
            }
            return;
        }
        if self.set_guild_leader(gid, new_cid).await.is_ok() {
            if let Some(c) = self.cl(id) {
                c.message(
                    chat::WHITE,
                    &format!("Successfully Transfered Leadership to {}.", text(&new_name)),
                );
                c.guildrank = GUILD_OFFICER;
            }
            if let Some(c) = self.cl(nid) {
                c.message(
                    chat::YELLOW,
                    &format!(
                        "{} has transfered the guild leadership into your hands.",
                        text(&me)
                    ),
                );
                c.guildrank = GUILD_LEADER;
            }
            GuildManager::send_rank_update_flag(
                &self.world,
                gid,
                &me,
                GUILD_OFFICER,
                false,
                false,
                false,
            );
            GuildManager::send_rank_update_flag(
                &self.world,
                gid,
                &new_name,
                GUILD_LEADER,
                true,
                false,
                false,
            );
        } else if let Some(c) = self.cl(id) {
            c.message(chat::RED, "Could not change leadership at this time.");
        }
    }

    /// Handle_OP_GuildStatus: GuildStatus_Struct {Name[64]; unknown[72]}.
    pub(crate) fn handle_guild_status(&mut self, id: u16, d: &[u8]) {
        if d.len() != 136 {
            return;
        }
        let name = cs(&d[..64]);
        let Some(t) = self.entity.by_name(name) else {
            if let Some(c) = self.cl(id) {
                c.message_string(LIGHT_GRAY, TARGET_PLAYER_FOR_GUILD_STATUS);
            }
            return;
        };
        let Some((tgid, trank, tname)) = self
            .cl(t)
            .map(|c| (c.guild_id, c.guildrank, c.name.clone()))
        else {
            return;
        };
        let gname = self
            .guilds
            .get_guild_name(tgid)
            .map(|s| s.as_bytes().to_vec());
        let Some(c) = self.entity.clients.get_mut(&id) else {
            return;
        };
        if tgid == GUILD_NONE {
            c.message_string_args(LIGHT_GRAY, NOT_IN_A_GUILD, &[&tname]);
            return;
        }
        let Some(gname) = gname else { return };
        let sid = match trank {
            GUILD_LEADER => LEADER_OF_X_GUILD,
            GUILD_SENIOR_OFFICER | GUILD_OFFICER => OFFICER_OF_X_GUILD,
            GUILD_SENIOR_MEMBER | GUILD_MEMBER | GUILD_JUNIOR_MEMBER | GUILD_INITIATE
            | GUILD_RECRUIT => MEMBER_OF_X_GUILD,
            _ => return,
        };
        c.message_string_args(LIGHT_GRAY, sid, &[&tname, &gname]);
    }

    /// Handle_OP_GuildManageBanker: GuildManageBanker_Struct {unknown0; myname[64]; member[64]; enabled}.
    /// Only the leader changes banker flags; anybody changes their own alt flag, others need the permission.
    pub(crate) async fn handle_guild_manage_banker(&mut self, id: u16, d: &[u8]) {
        if d.len() != 136 {
            return;
        }
        let Some((gid, rank, cid, in_guild)) = self
            .cl(id)
            .map(|c| (c.guild_id, c.guildrank, c.character_id, c.is_in_a_guild()))
        else {
            return;
        };
        let say = |s: &mut Self, m: &str| {
            if let Some(c) = s.cl(id) {
                c.message(chat::RED, m);
            }
        };
        if !in_guild {
            return say(self, "Your not in a guild!");
        }
        let member = cs(&d[68..132]).to_vec();
        let member_s = text(&member);
        let enabled = u32::from_le_bytes([d[132], d[133], d[134], d[135]]);
        let Some(mut gci) = self.char_info_by_name(&member_s).await else {
            return say(self, &format!("Unable to find '{member_s}'"));
        };
        let (is_banker, is_alt) = (gci.banker, gci.alt);
        let (new_banker, new_alt) = (enabled & 1 != 0, enabled & 2 != 0);
        let is_leader = self.guilds.get_guild(gid).is_some_and(|g| g.leader == cid);
        if is_banker != new_banker && !is_leader {
            return say(self, "Only the guild leader can assign guild bankers!");
        }
        if is_alt != new_alt {
            // Deviation: the characters are compared (the C++ took the own name as a prefix of the typed one,
            // so "Ann" could change "Anna")
            let perm = self.guilds.check_permission(
                gid,
                rank,
                GUILD_ACTION_MEMBERS_CHANGE_ALT_FLAG_FOR_OTHER,
            );
            if !alt_edit_allowed(cid, gci.char_id, perm) {
                return say(
                    self,
                    &format!("You are not allowed to change the alt status of {member_s}"),
                );
            }
        }
        if gci.guild_id != gid {
            return say(
                self,
                "You aren't in the same guild, what do you think you are doing?",
            );
        }
        let m = self.db.t("guild_members");
        if is_banker != new_banker {
            gci.banker = new_banker;
            let q = format!(
                "UPDATE {m} SET `banker` = {} WHERE `char_id` = {} AND `guild_id` = {gid}",
                u8::from(new_banker),
                gci.char_id
            );
            if self.db.raw_ok(&q).await.is_none() {
                return say(self, "Error setting guild banker flag.");
            }
            let msg = if new_banker {
                format!("{member_s} has been made a guild banker.")
            } else {
                format!("{member_s} is no longer a guild banker.")
            };
            if let Some(c) = self.cl(id) {
                c.message(chat::WHITE, &msg);
            }
        }
        if is_alt != new_alt {
            gci.alt = new_alt;
            let q = format!(
                "UPDATE {m} SET `alt` = {} WHERE `char_id` = {} AND `guild_id` = {gid}",
                u8::from(new_alt),
                gci.char_id
            );
            if self.db.raw_ok(&q).await.is_none() {
                return say(self, "Error setting guild alt flag.");
            }
            let msg = if new_alt {
                format!("{member_s} has been marked as an alt.")
            } else {
                format!("{member_s} is no longer marked as an alt.")
            };
            if let Some(c) = self.cl(id) {
                c.message(chat::WHITE, &msg);
            }
        }
        GuildManager::send_rank_update_flag(
            &self.world,
            gci.guild_id,
            &member,
            gci.rank,
            gci.banker,
            gci.alt,
            false,
        );
    }

    /// Handle_OP_BankerChange: BankerChange_Struct (8 u32, or 4 bytes from Titanium). Near a banker the
    /// carried and the banked coin are each converted to the fewest coins.
    pub(crate) fn handle_banker_change(&mut self, id: u16, d: &[u8]) {
        if d.len() != 32 && d.len() != 4 {
            return;
        }
        if !self
            .closest_banker(id)
            .is_some_and(|(_, dist)| dist <= USE_NPC_RANGE2)
        {
            let b = self.closest_banker(id);
            let msg = format!(
                "Player tried to make use of a banker(money) but {} is non-existant or too far away ({} units).",
                b.as_ref().map_or("UNKNOWN NPC", |b| b.0.as_str()),
                b.as_ref().map_or(0, |b| b.1 as u32)
            );
            crate::log!(Info, "{msg}");
            self.pe_possible_hack(id, &msg);
            return;
        }
        let Some(c) = self.cl(id) else { return };
        let (mut p, mut g, mut sv, mut cu) = (c.pp.platinum, c.pp.gold, c.pp.silver, c.pp.copper);
        convert_coin(&mut p, &mut g, &mut sv, &mut cu);
        (c.pp.platinum, c.pp.gold, c.pp.silver, c.pp.copper) = (p, g, sv, cu);
        let (mut pb, mut gb, mut sb, mut cb) = (
            c.pp.platinum_bank,
            c.pp.gold_bank,
            c.pp.silver_bank,
            c.pp.copper_bank,
        );
        convert_coin(&mut pb, &mut gb, &mut sb, &mut cb);
        (
            c.pp.platinum_bank,
            c.pp.gold_bank,
            c.pp.silver_bank,
            c.pp.copper_bank,
        ) = (pb, gb, sb, cb);
        let mut out = Vec::with_capacity(32);
        for v in [p, g, sv, cu, pb, gb, sb, cb] {
            out.extend((v as u32).to_le_bytes());
        }
        c.queue(OP_BankerChange, out);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn coin_converts_to_the_fewest_coins_and_negatives_are_zero() {
        let (mut p, mut g, mut s, mut c) = (1, 25, 33, 17);
        convert_coin(&mut p, &mut g, &mut s, &mut c);
        // 17 + 330 + 2500 + 1000 = 3847 cp
        assert_eq!((p, g, s, c), (3, 8, 4, 7));
        let (mut p, mut g, mut s, mut c) = (-5, 3, -1, 12);
        convert_coin(&mut p, &mut g, &mut s, &mut c);
        assert_eq!((p, g, s, c), (0, 3, 1, 2));
        let (mut p, mut g, mut s, mut c) = (i32::MAX, i32::MAX, i32::MAX, i32::MAX);
        convert_coin(&mut p, &mut g, &mut s, &mut c);
        assert!(p > 0);
    }

    /// no value is thrown away: when the platinum of the total would not fit, the purse stays as it was
    #[test]
    fn coin_conversion_never_discards_value() {
        let (mut p, mut g, mut s, mut c) = (i32::MAX, 10, 0, 0);
        convert_coin(&mut p, &mut g, &mut s, &mut c);
        assert_eq!((p, g, s, c), (i32::MAX, 10, 0, 0), "left alone");
        let (mut p, mut g, mut s, mut c) = (i32::MAX - 1, 10, 0, 0);
        convert_coin(&mut p, &mut g, &mut s, &mut c);
        assert_eq!((p, g, s, c), (i32::MAX, 0, 0, 0), "an exact fit converts");
        // mixed denominations near the limit keep every copper
        let (mut p, mut g, mut s, mut c) = (i32::MAX - 1, 5, 25, 7);
        convert_coin(&mut p, &mut g, &mut s, &mut c);
        let total = |p: i64, g: i64, s: i64, c: i64| p * 1000 + g * 100 + s * 10 + c;
        assert_eq!(
            total(i64::from(p), i64::from(g), i64::from(s), i64::from(c)),
            total(i64::from(i32::MAX - 1), 5, 25, 7)
        );
    }

    #[test]
    fn an_alt_flag_is_changed_by_its_owner_or_with_the_permission() {
        // Ann (character 1) and Anna (2): the name prefix no longer makes them the same person
        assert!(!alt_edit_allowed(1, 2, false));
        assert!(alt_edit_allowed(1, 1, false));
        assert!(alt_edit_allowed(1, 2, true));
    }

    #[test]
    fn a_leadership_transfer_needs_the_leader_and_a_member_of_the_same_guild() {
        // leader 10 of guild 5 hands over to 11
        assert_eq!(leader_transfer_refusal(10, 10, 11, 5, 5), None);
        // a rank flag is not the leader: the actor must be the guild's leader id
        assert!(leader_transfer_refusal(10, 12, 11, 5, 5).is_some());
        // the recipient in another guild, or in none
        assert!(leader_transfer_refusal(10, 10, 11, 6, 5).is_some());
        assert!(leader_transfer_refusal(10, 10, 11, 0, 5).is_some());
        // to oneself
        assert!(leader_transfer_refusal(10, 10, 10, 5, 5).is_some());
    }
}
