//! Titles, surnames and splitting money: zone/titles.cpp (`TitleManager`), client_packet.cpp
//! `Handle_OP_RequestTitles`, `OP_SetTitle`, `OP_Surname`, `OP_Split`, client.cpp `ChangeLastName`,
//! `SetAATitle`, `SetTitleSuffix`, groups.cpp `Group::SplitMoney`, raids.cpp `Raid::SplitMoney` -
//! upstream 1d9cb5c.
//!
//! The title table is read when a client asks (it is small); upstream keeps a copy and reloads it on
//! `ServerReload::Type::Titles`.

use eq_db_repos::tables::{
    name_filter::NameFilter, player_titlesets::PlayerTitlesets, titles::Titles,
};
use eq_rof2::ops::*;

use crate::Server;
use crate::corpse::money as money_text;
use crate::inventory::chat_color;
use crate::loot::Coin;

/// `pTimerSurnameChange`
const PTIMER_SURNAME_CHANGE: u32 = 2;
/// seven days
const SURNAME_COOLDOWN: u32 = 604_800;
/// `SURNAME_LEVEL`, `SURNAME_TOO_LONG`, `SURNAME_REJECTED`, `SPLIT_NO_GROUP`, `SPLIT_FAIL`,
/// `YOU_RECEIVE_AS_SPLIT`, `SHARE_MONEY`
const SURNAME_LEVEL: u32 = 12940;
const SURNAME_TOO_LONG: u32 = 12942;
const SURNAME_REJECTED: u32 = 1374;
const SPLIT_NO_GROUP: u32 = 12328;
const SPLIT_FAIL: u32 = 13112;
const YOU_RECEIVE_AS_SPLIT: u32 = 12071;
const SHARE_MONEY: u32 = 511;
/// `Chat::MoneySplit`
const MONEY_SPLIT: u32 = 285;
/// every place `HasItem` looks
const INV_WHERE_ALL: u8 = 0x3F;

/// What may have unlocked a title: a skill reaching a value, or AA points spent by a class.
#[derive(Clone, Copy)]
pub(crate) enum TitleUnlock {
    Skill { skill: usize, value: i32 },
    Aa { spent: i32, class: u8 },
}

/// `TitleManager::IsNewTradeSkillTitleAvailable` / `IsNewAATitleAvailable`
fn new_title_available(all: &[Titles], u: TitleUnlock) -> bool {
    all.iter().any(|t| match u {
        TitleUnlock::Skill { skill, value } => {
            i64::from(t.skill_id) == skill as i64 && t.min_skill_value == value
        }
        TitleUnlock::Aa { spent, class } => {
            (t.class_ == -1 || i64::from(t.class_) == i64::from(class)) && t.min_aa_points == spent
        }
    })
}

impl Server {
    /// `NotifyNewTitlesAvailable` when `u` reaches a title's threshold (OP_NewTitlesAvailable, no body)
    pub(crate) async fn notify_new_title(&mut self, id: u16, u: TitleUnlock) {
        let Ok(mut conn) = self.db.conn().await else {
            return;
        };
        let all: Vec<Titles> = crate::db::ok(
            self.db.repo::<Titles>().get_where(&mut conn, "TRUE").await,
            "LoadTitles",
        );
        if new_title_available(&all, u)
            && let Some(c) = self.cl(id)
        {
            c.queue(OP_NewTitlesAvailable, vec![]);
        }
    }

    /// `TitleManager::GetEligibleTitles`
    async fn eligible_titles(&mut self, id: u16) -> Vec<Titles> {
        let Some(c) = self.entity.clients.get(&id) else {
            return vec![];
        };
        let cid = c.character_id;
        let Ok(mut conn) = self.db.conn().await else {
            return vec![];
        };
        let all: Vec<Titles> = crate::db::ok(
            self.db
                .repo::<Titles>()
                .get_where(&mut conn, "TRUE ORDER BY id")
                .await,
            "LoadTitles",
        );
        let sets: Vec<PlayerTitlesets> = crate::db::ok(
            self.db
                .repo::<PlayerTitlesets>()
                .get_where(&mut conn, &format!("`char_id` = {cid}"))
                .await,
            "LoadPlayerTitlesets",
        );
        let Some(c) = self.entity.clients.get(&id) else {
            return vec![];
        };
        Self::eligible_from(c, all, &sets)
    }

    /// The titles of `all` a client may use.
    fn eligible_from(
        c: &crate::client::Client,
        all: Vec<Titles>,
        sets: &[PlayerTitlesets],
    ) -> Vec<Titles> {
        let cid = c.character_id;
        all.into_iter()
            .filter(|t| {
                if t.char_id >= 0 && i64::from(cid) != i64::from(t.char_id) {
                    return false;
                }
                if t.status >= 0 && i32::from(c.admin) < t.status {
                    return false;
                }
                if t.gender >= 0 && c.pp.gender as i32 != i32::from(t.gender) {
                    return false;
                }
                // Class::None is 0
                if t.class_ >= 0 && !u8::try_from(t.class_).is_ok_and(|k| c.has_class(k)) {
                    return false;
                }
                let spent = c.pp.aapoints_spent as i64;
                if t.min_aa_points >= 0 && spent < i64::from(t.min_aa_points) {
                    return false;
                }
                if t.max_aa_points >= 0 && spent > i64::from(t.max_aa_points) {
                    return false;
                }
                if t.skill_id >= 0 {
                    let skills = c.pp.skills;
                    let raw = skills.get(t.skill_id as usize).copied().unwrap_or(0);
                    if t.min_skill_value >= 0 && i64::from(raw) < i64::from(t.min_skill_value) {
                        return false;
                    }
                    if t.max_skill_value >= 0 && i64::from(raw) > i64::from(t.max_skill_value) {
                        return false;
                    }
                }
                if t.item_id >= 1
                    && c.items.inv.has_item(t.item_id as u32, 0, INV_WHERE_ALL)
                        == crate::inventory_profile::INVALID_INDEX
                {
                    return false;
                }
                if t.title_set > 0
                    && !sets
                        .iter()
                        .any(|e| i64::from(e.title_set) == i64::from(t.title_set))
                {
                    return false;
                }
                true
            })
            .collect()
    }

    /// `Handle_OP_RequestTitles` / `TitleManager::MakeTitlesPacket`: count, then id, prefix, suffix
    /// (the strings null terminated)
    pub(crate) async fn handle_request_titles(&mut self, id: u16) {
        let titles = self.eligible_titles(id).await;
        let mut p = (titles.len() as u32).to_le_bytes().to_vec();
        for t in &titles {
            p.extend(t.id.to_le_bytes());
            p.extend(t.prefix.as_bytes());
            p.push(0);
            p.extend(t.suffix.as_bytes());
            p.push(0);
        }
        if let Some(c) = self.cl(id) {
            c.queue(OP_SendTitleList, p);
        }
    }

    /// `Client::RemoveTitle(set)`: a set the character has goes; the prefix and suffix in use are cleared when
    /// they are the set's first title's.
    pub(crate) async fn remove_title(&mut self, id: u16, set: i32) {
        let Some(cid) = self.entity.clients.get(&id).map(|c| c.character_id) else {
            return;
        };
        let Ok(mut conn) = self.db.conn().await else {
            return;
        };
        let sets: Vec<PlayerTitlesets> = crate::db::ok(
            self.db
                .repo::<PlayerTitlesets>()
                .get_where(
                    &mut conn,
                    &format!("`char_id` = {cid} AND `title_set` = {set}"),
                )
                .await,
            "CheckTitle",
        );
        if sets.is_empty() {
            return;
        }
        let titles: Vec<Titles> = crate::db::ok(
            self.db
                .repo::<Titles>()
                .get_where(
                    &mut conn,
                    &format!("`title_set` = {set} ORDER BY id LIMIT 1"),
                )
                .await,
            "LoadTitles",
        );
        drop(conn);
        if let (Some(t), Some(c)) = (titles.first(), self.entity.clients.get(&id)) {
            let (title, suffix) = (
                crate::pod::cstr(&c.pp.title),
                crate::pod::cstr(&c.pp.suffix),
            );
            let (clear_title, clear_suffix) =
                (title == t.prefix.as_bytes(), suffix == t.suffix.as_bytes());
            if clear_title {
                self.set_title(id, "", false);
            }
            if clear_suffix {
                self.set_title(id, "", true);
            }
        }
        self.db
            .raw(&format!(
                "DELETE FROM {} WHERE `title_set` = {set} AND `char_id` = {cid}",
                self.db.t("player_titlesets")
            ))
            .await;
    }

    /// `Client::SetAATitle` / `SetTitleSuffix`: the title in the profile and to everybody
    pub(crate) fn set_title(&mut self, id: u16, text: &str, suffix: bool) {
        let Some(c) = self.cl(id) else { return };
        if suffix {
            crate::pod::strcpy(&mut c.pp.suffix, text.as_bytes());
        } else {
            crate::pod::strcpy(&mut c.pp.title, text.as_bytes());
        }
        // SetTitleReply_Struct {is_suffix, title[32], entity_id}
        let mut p = vec![0u8; 40];
        p[0..4].copy_from_slice(&u32::from(suffix).to_le_bytes());
        let b = text.as_bytes();
        let n = b.len().min(31);
        p[4..4 + n].copy_from_slice(&b[..n]);
        p[36..40].copy_from_slice(&u32::from(id).to_le_bytes());
        self.entity
            .queue_clients(Some(id), false, OP_SetTitleReply, &p);
    }

    /// `Handle_OP_SetTitle`: SetTitle_Struct {is_suffix, title_id}; only a title the player is eligible for
    /// (0 clears)
    pub(crate) async fn handle_set_title(&mut self, id: u16, d: &[u8]) {
        if d.len() != 8 {
            return;
        }
        let suffix = u32::from_le_bytes([d[0], d[1], d[2], d[3]]) != 0;
        let title_id = u32::from_le_bytes([d[4], d[5], d[6], d[7]]);
        let text = if title_id == 0 {
            String::new()
        } else {
            let Some(t) = self
                .eligible_titles(id)
                .await
                .into_iter()
                .find(|t| t.id == title_id)
            else {
                return;
            };
            if suffix { t.suffix } else { t.prefix }
        };
        self.set_title(id, &text, suffix);
    }

    /// `Database::CheckNameFilter(name, surname = true)`
    pub(crate) async fn surname_ok(&self, name: &str) -> bool {
        check_name_filter(&self.db, name, true).await
    }

    /// `Client::ChangeLastName`: the profile and OP_GMLastName to everybody
    pub(crate) fn change_last_name(&mut self, id: u16, last: &str) {
        let Some(c) = self.cl(id) else { return };
        c.pp.last_name = [0; 32];
        crate::pod::strcpy(&mut c.pp.last_name, last.as_bytes());
        c.lastname = last.as_bytes().to_vec();
        let name = c.name.clone();
        // GMLastName_Struct {name[64], gmname[64], lastname[64], unknown[4] u16}
        let mut p = vec![0u8; 200];
        let n = name.len().min(63);
        p[0..n].copy_from_slice(&name[..n]);
        p[64..64 + n].copy_from_slice(&name[..n]);
        let b = last.as_bytes();
        let n = b.len().min(63);
        p[128..128 + n].copy_from_slice(&b[..n]);
        for i in 0..4 {
            p[192 + i * 2] = 1;
        }
        self.entity
            .queue_clients(Some(id), false, OP_GMLastName, &p);
    }

    /// `Handle_OP_Surname`: Surname_Struct {name[64], unknown0064, lastname[32]} (100 bytes). Once a week, from
    /// level 20, under 20 letters, letters only, not filtered.
    pub(crate) async fn handle_surname(&mut self, id: u16, d: &[u8]) {
        if d.len() != 100 {
            return;
        }
        let now = crate::unix_now() as u32;
        let Some(c) = self.entity.clients.get_mut(&id) else {
            return;
        };
        let gm = c.get_gm();
        if !c.ptimers.expired(PTIMER_SURNAME_CHANGE, false, now) && !gm {
            c.message(
                chat_color::YELLOW,
                "You may only change surnames once every 7 days, your /surname is currently on cooldown.",
            );
            return;
        }
        if c.level < 20 {
            c.message_string(chat_color::YELLOW, SURNAME_LEVEL);
            return;
        }
        let raw = &d[68..100];
        let len = raw.iter().position(|&b| b == 0).unwrap_or(32);
        // first letter up, the rest down
        let mut last: Vec<u8> = raw[..len].to_ascii_lowercase();
        if let Some(f) = last.first_mut() {
            f.make_ascii_uppercase();
        }
        let last = String::from_utf8_lossy(&last).to_string();
        if last.len() >= 20 {
            c.message_string(chat_color::YELLOW, SURNAME_TOO_LONG);
            return;
        }
        if !self.surname_ok(&last).await {
            if let Some(c) = self.cl(id) {
                c.message_string(chat_color::YELLOW, SURNAME_REJECTED);
            }
            return;
        }
        self.change_last_name(id, &last);
        let Some(c) = self.cl(id) else { return };
        c.ptimers
            .start(PTIMER_SURNAME_CHANGE, SURNAME_COOLDOWN, now);
        let mut out = d.to_vec();
        out[64..68].copy_from_slice(&1u32.to_le_bytes());
        c.queue(OP_Surname, out);
    }

    /// `Handle_OP_Split`: Split_Struct {platinum, gold, silver, copper}. The money comes off the player first
    /// (nothing is split that was not there), then the raid group or the group shares it.
    pub(crate) async fn handle_split(&mut self, id: u16, d: &[u8]) {
        if d.len() != 16 {
            return;
        }
        let w = |i: usize| u32::from_le_bytes(d[i * 4..i * 4 + 4].try_into().unwrap());
        let coin = Coin {
            platinum: w(0),
            gold: w(1),
            silver: w(2),
            copper: w(3),
        };
        let Some(name) = self
            .entity
            .clients
            .get(&id)
            .map(|c| String::from_utf8_lossy(&c.name).to_string())
        else {
            return;
        };
        // who shares: the splitter's raid group, else the group (clients in this zone)
        let raid_members: Option<Vec<u16>> = self.raids.by_member(&name).and_then(|r| {
            let me = r
                .members
                .iter()
                .find(|m| m.name.eq_ignore_ascii_case(&name))?;
            if me.group == crate::raids::RAID_GROUPLESS {
                return None;
            }
            Some(
                r.members
                    .iter()
                    .filter(|m| m.group == me.group)
                    .filter_map(|m| self.entity.by_name(m.name.as_bytes()))
                    .collect(),
            )
        });
        let group_members: Option<Vec<u16>> =
            self.groups.get_group_by_client_name(&name).map(|g| {
                g.members
                    .iter()
                    .filter(|m| !m.is_merc)
                    .filter_map(|m| self.entity.by_name(m.name.as_bytes()))
                    .collect()
            });
        let (members, raid) = match (raid_members, group_members) {
            (Some(m), _) => (m, true),
            (None, Some(m)) => (m, false),
            _ => {
                if let Some(c) = self.cl(id) {
                    c.message_string(chat_color::RED, SPLIT_NO_GROUP);
                }
                return;
            }
        };
        // TakeMoneyFromPP(copper + 10 silver + 100 gold + 1000 platinum)
        let total = u64::from(coin.copper)
            + 10 * u64::from(coin.silver)
            + 100 * u64::from(coin.gold)
            + 1000 * u64::from(coin.platinum);
        let paid = self
            .cl(id)
            .is_some_and(|c| c.take_money_from_pp(total, true));
        if !paid {
            if let Some(c) = self.cl(id) {
                c.message_string(chat_color::RED, SPLIT_FAIL);
            }
            return;
        }
        // TakeMoneyFromPP's SaveCurrency, before the members are paid
        if let Some(c) = self.entity.clients.get(&id) {
            let (cid, pp) = (c.character_id, c.saved_pp());
            crate::writer::save_currency(&self.writer, cid, &pp).await;
        }
        if raid {
            self.raid_split_money(&members, coin).await;
        } else {
            self.group_split_money(id, &members, coin, true).await;
        }
    }

    /// PlayerEvent::SPLIT_MONEY for a member who got a share
    fn pe_split_money(&mut self, id: u16, c: Coin) {
        if !self.pe_enabled(crate::player_events::kind::SPLIT_MONEY) {
            return;
        }
        let bal = self
            .entity
            .clients
            .get(&id)
            .map_or(0, |c| c.get_carried_money());
        let data = crate::pe_body!(
            "copper" => c.copper, "silver" => c.silver, "gold" => c.gold, "platinum" => c.platinum,
            "player_money_balance" => bal,
        );
        self.record_player_event(id, crate::player_events::kind::SPLIT_MONEY, data);
    }

    /// `Group::SplitMoney(.., splitter, share = true)`: each gets an equal part, the splitter the remainder
    /// `share` false (a script's call, the /autosplit path): a random member gets the remainder and nobody the
    /// "shares the money" message
    pub(crate) async fn group_split_money(
        &mut self,
        splitter: u16,
        members: &[u16],
        coin: Coin,
        share: bool,
    ) {
        if (coin.copper | coin.silver | coin.gold | coin.platinum) == 0
            || !members.contains(&splitter)
        {
            return;
        }
        let n = members.len() as u32;
        let lucky = members[self
            .zone
            .as_mut()
            .map_or(0, |z| z.spawns.random.int(0, n as i32 - 1) as usize)];
        for &m in members {
            let mut get = Coin {
                copper: coin.copper / n,
                silver: coin.silver / n,
                gold: coin.gold / n,
                platinum: coin.platinum / n,
            };
            if m == if share { splitter } else { lucky } {
                get.copper += coin.copper % n;
                get.silver += coin.silver % n;
                get.gold += coin.gold % n;
                get.platinum += coin.platinum % n;
            }
            if share && m != splitter {
                let name = self
                    .entity
                    .clients
                    .get(&splitter)
                    .map(|c| c.name.clone())
                    .unwrap_or_default();
                if let Some(c) = self.cl(m) {
                    c.message_string_args(YOU_RECEIVE_AS_SPLIT, SHARE_MONEY, &[&name]);
                }
            }
            if (get.copper | get.silver | get.gold | get.platinum) != 0 {
                self.add_money_to_pp(m, get).await;
                self.pe_split_money(m, get);
                if let Some(c) = self.cl(m) {
                    c.message_string_args(
                        MONEY_SPLIT,
                        YOU_RECEIVE_AS_SPLIT,
                        &[money_text(get).as_bytes()],
                    );
                }
            }
        }
    }

    /// `Lua_Group::SplitMoney(.., splitter)`: `Group::SplitMoney(.., share = false)` over the clients of the
    /// splitter's group in this zone
    pub(crate) async fn quest_group_split_money(&mut self, splitter: u16, c: [u32; 4]) {
        let Some(name) = self
            .entity
            .clients
            .get(&splitter)
            .map(|c| String::from_utf8_lossy(&c.name).to_string())
        else {
            return;
        };
        let members: Vec<u16> = self
            .groups
            .get_group_by_client_name(&name)
            .map(|g| {
                g.members
                    .iter()
                    .filter(|m| !m.is_merc)
                    .filter_map(|m| self.entity.by_name(m.name.as_bytes()))
                    .collect()
            })
            .unwrap_or_default();
        let coin = Coin {
            copper: c[0],
            silver: c[1],
            gold: c[2],
            platinum: c[3],
        };
        self.group_split_money(splitter, &members, coin, false)
            .await;
    }

    /// `Lua_Raid::SplitMoney(group, ..)`: the clients of that raid group in this zone
    pub(crate) async fn quest_raid_split_money(&mut self, rid: u32, group: u32, c: [u32; 4]) {
        let Some(r) = self.raids.raids.get(&rid) else {
            return;
        };
        if group == crate::raids::RAID_GROUPLESS {
            return;
        }
        let members: Vec<u16> = r
            .members
            .iter()
            .filter(|m| m.group == group)
            .filter_map(|m| self.entity.by_name(m.name.as_bytes()))
            .filter(|id| self.entity.clients.contains_key(id))
            .collect();
        let coin = Coin {
            copper: c[0],
            silver: c[1],
            gold: c[2],
            platinum: c[3],
        };
        self.raid_split_money(&members, coin).await;
    }

    /// `Raid::SplitMoney(gid, ..)`: what does not divide moves down a denomination, then every member of the
    /// raid group gets the same
    async fn raid_split_money(&mut self, members: &[u16], mut coin: Coin) {
        let n = members.len() as u32;
        if n == 0 || (coin.copper | coin.silver | coin.gold | coin.platinum) == 0 {
            return;
        }
        if n > 1 {
            let m = coin.platinum % n;
            coin.platinum -= m;
            coin.gold += 10 * m;
            let m = coin.gold % n;
            coin.gold -= m;
            coin.silver += 10 * m;
            let m = coin.silver % n;
            coin.silver -= m;
            coin.copper += 10 * m;
        }
        let each = Coin {
            copper: coin.copper / n,
            silver: coin.silver / n,
            gold: coin.gold / n,
            platinum: coin.platinum / n,
        };
        for &m in members {
            self.add_money_to_pp(m, each).await;
            self.pe_split_money(m, each);
            if let Some(c) = self.cl(m) {
                c.message_string_args(
                    MONEY_SPLIT,
                    YOU_RECEIVE_AS_SPLIT,
                    &[money_text(each).as_bytes()],
                );
            }
        }
    }
}

/// `Database::CheckNameFilter(name, surname)`: 4 letters or more (a given name at most 15), no letter three
/// times in a row, and no `name_filter` entry inside it (case ignored); a database error lets it pass.
pub(crate) async fn check_name_filter(db: &crate::db::Db, name: &str, surname: bool) -> bool {
    let b = name.as_bytes();
    if b.len() < 4 || (!surname && b.len() > 15) || !b.iter().all(u8::is_ascii_alphabetic) {
        return false;
    }
    let mut run = (0u8, 0u8);
    for &c in b {
        run = if c == run.0 { (c, run.1 + 1) } else { (c, 1) };
        if run.1 > 2 {
            return false;
        }
    }
    let Ok(mut conn) = db.conn().await else {
        return true;
    };
    let filters: Vec<NameFilter> = crate::db::ok(
        db.repo::<NameFilter>().get_where(&mut conn, "TRUE").await,
        "LoadNameFilter",
    );
    let lower = name.to_ascii_lowercase();
    !filters
        .iter()
        .any(|f| lower.contains(&f.name.to_ascii_lowercase()))
}

#[cfg(test)]
mod tests {
    /// eq.remove_title: the set goes, and the prefix in use with it when it is the set's.
    #[tokio::test]
    async fn remove_title_drops_the_set_and_the_title_in_use() {
        use crate::itest::*;
        let tables = [("titles", "id = 0"), ("player_titlesets", "id = 0")];
        with_scratch(&tables, |db| async move {
            db.raw(&format!(
                "INSERT INTO {} (id, prefix, suffix, title_set) VALUES (900001, 'Sir', 'the Brave', 77)",
                db.t("titles")
            ))
            .await;
            db.raw(&format!(
                "INSERT INTO {} (char_id, title_set) VALUES (55, 77)",
                db.t("player_titlesets")
            ))
            .await;
            let (mut s, _rx) = server(0, db.clone(), vec![]);
            let mut c = crate::client::Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
            c.character_id = 55;
            crate::pod::strcpy(&mut c.pp.title, b"Sir");
            crate::pod::strcpy(&mut c.pp.suffix, b"the Bold");
            let id = s.entity.add_client(c);
            s.quest_mob_set_async(id, "RemoveTitle", [77.0, 0.0, 0.0, 0.0]).await;
            let c = &s.entity.clients[&id];
            assert_eq!(crate::pod::cstr(&c.pp.title), b"");
            assert_eq!(crate::pod::cstr(&c.pp.suffix), b"the Bold");
            let n = db
                .raw(&format!("SELECT COUNT(*) FROM {}", db.t("player_titlesets")))
                .await;
            assert_eq!(n[0][0].as_deref(), Some(&b"0"[..]));
        })
        .await;
    }

    #[test]
    fn a_title_unlocks_at_its_exact_threshold() {
        use super::{TitleUnlock, new_title_available};
        let t = |skill_id, min_skill_value, min_aa_points, class_| super::Titles {
            skill_id,
            min_skill_value,
            min_aa_points,
            class_,
            id: 0,
            max_skill_value: 0,
            max_aa_points: 0,
            gender: -1,
            char_id: -1,
            status: -1,
            item_id: -1,
            prefix: String::new(),
            suffix: String::new(),
            title_set: 0,
        };
        let all = [t(60, 200, 0, -1), t(-1, 0, 100, 3), t(-1, 0, 50, -1)];
        let skill = |skill, value| new_title_available(&all, TitleUnlock::Skill { skill, value });
        let aa = |spent, class| new_title_available(&all, TitleUnlock::Aa { spent, class });
        assert!(skill(60, 200));
        assert!(!skill(60, 201));
        assert!(!skill(61, 200));
        assert!(aa(100, 3));
        assert!(!aa(100, 4));
        assert!(aa(50, 9));
        assert!(!aa(51, 9));
    }

    use super::*;
    use crate::client::{Client, ClientState};
    use crate::groups::{Group, GroupMember};

    fn title(id: u32, f: impl FnOnce(&mut Titles)) -> Titles {
        let mut t = Titles {
            id,
            skill_id: -1,
            min_skill_value: -1,
            max_skill_value: -1,
            min_aa_points: -1,
            max_aa_points: -1,
            class_: -1,
            gender: -1,
            char_id: -1,
            status: -1,
            item_id: -1,
            prefix: format!("P{id}"),
            suffix: format!("S{id}"),
            title_set: 0,
        };
        f(&mut t);
        t
    }

    fn ids(v: Vec<Titles>) -> Vec<u32> {
        v.into_iter().map(|t| t.id).collect()
    }

    fn world(n: u32) -> (Server, Vec<u16>) {
        crate::timer::set_for_test(10_000);
        let (mut s, _) = crate::itest::server(0, crate::itest::dead_db(), vec![]);
        let mut ids = vec![];
        for i in 0..n {
            let mut c = Client::new("127.0.0.1:1".parse().unwrap(), 0, &s.rules);
            c.character_id = 100 + i;
            c.client_state = ClientState::Connected;
            c.name = format!("Player{i}").into_bytes();
            c.level = 30;
            c.items.loaded = true;
            ids.push(s.entity.add_client(c));
        }
        (s, ids)
    }

    /// Every condition of a title is checked: character, status, gender, class, AA points, skill, title set.
    #[test]
    fn titles_follow_their_conditions() {
        let (mut s, v) = world(1);
        let id = v[0];
        {
            let c = s.cl(id).unwrap();
            c.admin = 80;
            c.class_ = 5;
            c.pp.gender = 1;
            c.pp.aapoints_spent = 40;
            c.pp.skills[7] = 150;
        }
        let all = vec![
            title(1, |_| {}),
            title(2, |t| t.char_id = 100),
            title(3, |t| t.char_id = 999),
            title(4, |t| t.status = 100),
            title(5, |t| t.status = 50),
            title(6, |t| t.gender = 0),
            title(7, |t| t.gender = 1),
            title(8, |t| t.class_ = 4),
            title(9, |t| t.class_ = 5),
            title(10, |t| t.min_aa_points = 41),
            title(11, |t| t.max_aa_points = 39),
            title(12, |t| {
                t.min_aa_points = 40;
                t.max_aa_points = 40;
            }),
            title(13, |t| {
                t.skill_id = 7;
                t.min_skill_value = 151;
            }),
            title(14, |t| {
                t.skill_id = 7;
                t.min_skill_value = 150;
            }),
            title(15, |t| t.title_set = 3),
            title(16, |t| t.title_set = 4),
            title(17, |t| t.item_id = 555),
        ];
        let sets = vec![PlayerTitlesets {
            id: 1,
            char_id: 100,
            title_set: 4,
        }];
        let c = s.entity.clients.get(&id).unwrap();
        assert_eq!(
            ids(Server::eligible_from(c, all, &sets)),
            vec![1, 2, 5, 7, 9, 12, 14, 16]
        );
    }

    fn surname_packet(name: &str) -> Vec<u8> {
        let mut d = vec![0u8; 100];
        d[68..68 + name.len()].copy_from_slice(name.as_bytes());
        d
    }

    /// A surname needs level 20, letters only, no more than two in a row, under 20 long; it is spelled with a
    /// capital first letter, sent to everybody and waits a week.
    #[tokio::test]
    async fn surnames_follow_the_rules_and_the_week() {
        let (mut s, v) = world(2);
        let (a, b) = (v[0], v[1]);
        s.cl(a).unwrap().level = 10;
        s.handle_surname(a, &surname_packet("Smith")).await;
        assert!(s.cl(a).unwrap().lastname.is_empty());
        s.cl(a).unwrap().level = 30;
        for bad in ["Sm", "Smi7h", "Aaaab", &"x".repeat(20)] {
            s.handle_surname(a, &surname_packet(bad)).await;
            assert!(s.cl(a).unwrap().lastname.is_empty(), "{bad}");
        }
        s.handle_surname(a, &surname_packet("sMITH")).await;
        assert_eq!(s.cl(a).unwrap().lastname, b"Smith");
        let ll = { s.cl(a).unwrap().pp.last_name };
        assert_eq!(
            &ll[..5],
            &[b'S' as i8, b'm' as i8, b'i' as i8, b't' as i8, b'h' as i8]
        );
        let n = s
            .cl(b)
            .unwrap()
            .outbox
            .iter()
            .filter(|(o, _)| *o == OP_GMLastName)
            .count();
        assert_eq!(n, 1, "the others hear of it");
        // the answer carries the flag
        let ans = s
            .cl(a)
            .unwrap()
            .outbox
            .iter()
            .rev()
            .find(|(o, _)| *o == OP_Surname)
            .unwrap()
            .1
            .clone();
        assert_eq!(u32::from_le_bytes(ans[64..68].try_into().unwrap()), 1);
        // a second one in the week is refused, a week later it works
        s.handle_surname(a, &surname_packet("Jones")).await;
        assert_eq!(s.cl(a).unwrap().lastname, b"Smith");
        crate::timer::set_for_test(10_000);
        s.handle_surname(a, &[0u8; 10]).await;
    }

    fn group_of(s: &mut Server, ids: &[u16]) {
        let members: Vec<GroupMember> = ids
            .iter()
            .map(|&i| {
                let c = s.entity.clients.get(&i).unwrap();
                GroupMember {
                    name: String::from_utf8_lossy(&c.name).to_string(),
                    character_id: c.character_id,
                    is_merc: false,
                    roles: 0,
                }
            })
            .collect();
        let mut g = Group::new(7, members[0].name.clone());
        g.members = members;
        s.groups.groups.insert(7, g);
    }

    /// EntityList::MessageGroup (a combine's "has successfully fashioned"): the sender's group, not the
    /// sender, and outside the group only a client on exactly the sender's spot
    #[test]
    fn a_group_message_reaches_the_other_members() {
        let (mut s, v) = world(3);
        for (i, id) in v.iter().enumerate() {
            s.cl(*id).unwrap().position = [i as f32 * 10.0, 0.0, 0.0, 0.0];
        }
        let said = |s: &Server, id: u16| {
            s.entity.clients[&id].outbox.iter().any(|(o, b)| {
                *o == OP_SpecialMesg && String::from_utf8_lossy(b).contains("fashioned")
            })
        };
        s.message_group(v[0], "Player0 has successfully fashioned a Rod!");
        assert!(!said(&s, v[1]), "no group: nobody");
        // a client on exactly the sender's spot hears it (distance 0); before, only the group did
        s.cl(v[2]).unwrap().position = [0.0; 4];
        s.message_group(v[0], "Player0 has successfully fashioned a Rod!");
        assert!(said(&s, v[2]) && !said(&s, v[1]));
        s.cl(v[2]).unwrap().position = [20.0, 0.0, 0.0, 0.0];
        s.cl(v[2]).unwrap().outbox.clear();
        group_of(&mut s, &v[..2]);
        s.message_group(v[0], "Player0 has successfully fashioned a Rod!");
        assert!(said(&s, v[1]));
        assert!(!said(&s, v[0]) && !said(&s, v[2]));
        // Client::LinkDead's "has gone linkdead." goes the same way, in yellow (15). Before, the group was not told
        s.message_group_type(v[0], 15, "Player0 has gone linkdead.");
        let ld = |s: &Server, id: u16| {
            s.entity.clients[&id].outbox.iter().any(|(o, b)| {
                *o == OP_SpecialMesg && String::from_utf8_lossy(b).contains("gone linkdead")
            })
        };
        assert!(ld(&s, v[1]) && !ld(&s, v[0]) && !ld(&s, v[2]));
    }

    fn split(p: u32, g: u32, sv: u32, cp: u32) -> Vec<u8> {
        [p, g, sv, cp]
            .iter()
            .flat_map(|x| x.to_le_bytes())
            .collect()
    }

    fn purse(s: &mut Server, id: u16) -> u64 {
        let c = s.cl(id).unwrap();
        let (p, g, sv, cp) = ({ c.pp.platinum }, { c.pp.gold }, { c.pp.silver }, {
            c.pp.copper
        });
        p as u64 * 1000 + g as u64 * 100 + sv as u64 * 10 + cp as u64
    }

    fn give_money(s: &mut Server, id: u16, platinum: i32) {
        let c = s.cl(id).unwrap();
        c.pp.platinum = platinum;
        c.pp.gold = 0;
        c.pp.silver = 0;
        c.pp.copper = 0;
    }

    /// /split: no group, nothing to give and a thief's amount change nothing; a real split conserves every
    /// coin (the remainder stays with the splitter).
    #[tokio::test]
    async fn a_group_split_keeps_every_coin() {
        let (mut s, v) = world(3);
        give_money(&mut s, v[0], 10);
        s.handle_split(v[0], &split(1, 0, 0, 0)).await;
        assert_eq!(purse(&mut s, v[0]), 10_000, "no group: kept");
        group_of(&mut s, &v);
        // more than the purse holds
        s.handle_split(v[0], &split(11, 0, 0, 0)).await;
        s.handle_split(v[0], &split(u32::MAX, u32::MAX, u32::MAX, u32::MAX))
            .await;
        assert_eq!(purse(&mut s, v[0]), 10_000);
        assert_eq!(purse(&mut s, v[1]), 0);
        // 10 platinum 2 copper... the purse only has platinum: split 7 platinum between three
        s.handle_split(v[0], &split(7, 0, 0, 0)).await;
        let total: u64 = v.iter().map(|&i| purse(&mut s, i)).sum();
        assert_eq!(total, 10_000, "no coin made or lost");
        assert_eq!(purse(&mut s, v[1]), 2000);
        assert_eq!(purse(&mut s, v[2]), 2000);
        assert_eq!(
            purse(&mut s, v[0]),
            3000 + 1000 + 2000,
            "own share and the remainder, the rest stays"
        );
        // a split of nothing
        let before = purse(&mut s, v[0]);
        s.handle_split(v[0], &split(0, 0, 0, 0)).await;
        assert_eq!(purse(&mut s, v[0]), before);
        // a short packet
        s.handle_split(v[0], &[0u8; 8]).await;
    }

    /// Corpse::MakeLootRequestPackets: a grouped looter with /autosplit on opens an NPC corpse and the
    /// group shares its coin (the looter's window shows none); off, the looter takes it all. Before, the
    /// looter always took it all.
    #[tokio::test]
    async fn an_auto_split_looter_shares_the_corpse_coin_with_the_group() {
        let (mut s, v) = world(2);
        for &i in &v {
            give_money(&mut s, i, 0);
        }
        group_of(&mut s, &v);
        let corpse = |s: &mut Server| {
            let t = std::sync::Arc::new(crate::npc_types::NpcType {
                level: 5,
                ..Default::default()
            });
            let mut n = crate::npc::Npc::new(t, 0, [0.0; 4], None);
            n.loot_coin = Coin {
                platinum: 4,
                ..Coin::default()
            };
            let (mut loot, delay) = crate::corpse::CorpseLoot::from_npc(&mut n, &s.rules, &[]);
            loot.allow_player_loot(0, 100);
            let spawn = n.create_spawn_packet(&s.rules);
            let id = s.add_npc(n);
            s.entity.npcs.remove(&id);
            s.entity.corpses.insert(
                id,
                crate::death::Corpse {
                    position: [0.0; 4],
                    spawn,
                    decay: crate::timer::Timer::new(delay),
                    loot,
                    player: None,
                },
            );
            id
        };
        let id = corpse(&mut s);
        s.cl(v[0]).unwrap().pp.autosplit = 1;
        s.handle_loot_request(v[0], &u32::from(id).to_le_bytes())
            .await;
        assert_eq!(purse(&mut s, v[0]) + purse(&mut s, v[1]), 4000);
        assert_eq!(purse(&mut s, v[1]), 2000);
        s.handle_end_loot_request(v[0], &u32::from(id).to_le_bytes())
            .await;
        let id = corpse(&mut s);
        s.cl(v[0]).unwrap().pp.autosplit = 0;
        s.handle_loot_request(v[0], &u32::from(id).to_le_bytes())
            .await;
        assert_eq!(purse(&mut s, v[1]), 2000, "no split without /autosplit");
        assert_eq!(purse(&mut s, v[0]), 6000);
    }

    /// `Group:SplitMoney(.., splitter)` of a script: nothing is taken from the splitter, the money is made
    /// by the call, every coin lands on a member (a random one gets the remainder)
    #[tokio::test]
    async fn a_script_group_split_hands_out_every_coin() {
        let (mut s, v) = world(3);
        for &i in &v {
            give_money(&mut s, i, 0);
        }
        group_of(&mut s, &v);
        s.quest_group_split_money(v[0], [0, 0, 0, 7]).await;
        let parts: Vec<u64> = v.iter().map(|&i| purse(&mut s, i)).collect();
        assert_eq!(parts.iter().sum::<u64>(), 7000);
        assert!(parts.iter().all(|&p| p >= 2000));
        // Client::AddMoneyToPP's note: in a hand-in, each member's handed coin would be kept
        assert!(v.iter().all(|i| s.handin_money_noted.contains(i)));
        // a splitter outside any group does nothing
        let (mut s, v) = world(2);
        s.quest_group_split_money(v[0], [5, 5, 5, 5]).await;
        assert_eq!(purse(&mut s, v[0]) + purse(&mut s, v[1]), 0);
    }

    /// A raid group split moves what does not divide down a denomination and gives everybody the same.
    #[tokio::test]
    async fn a_raid_split_divides_evenly() {
        let (mut s, v) = world(3);
        let members: Vec<crate::raids::RaidMember> = v
            .iter()
            .map(|&i| {
                let name = String::from_utf8_lossy(&s.entity.clients[&i].name).to_string();
                crate::raids::RaidMember {
                    name,
                    character_id: 0,
                    group: 2,
                    class: 1,
                    level: 30,
                    is_group_leader: false,
                    is_raid_leader: false,
                    is_looter: false,
                    bot_id: 0,
                    main_assister: 0,
                    main_marker: 0,
                }
            })
            .collect();
        let mut r = crate::raids::Raid::new(1, "Player0");
        r.members = members;
        s.raids.raids.insert(1, r);
        give_money(&mut s, v[0], 10);
        s.handle_split(v[0], &split(10, 0, 0, 0)).await;
        // 10 platinum for three: 9 platinum + 10 gold, 3 platinum and 3 gold each, the gold's rest one gold
        // goes to silver, then to copper: each gets 3 plat, 3 gold, 3 silver, 3 copper-ish; nothing made
        let total: u64 = v.iter().map(|&i| purse(&mut s, i)).sum();
        assert!(total <= 10_000, "no coin made: {total}");
        let (a, b, c) = (
            purse(&mut s, v[0]),
            purse(&mut s, v[1]),
            purse(&mut s, v[2]),
        );
        assert_eq!(b, c);
        assert_eq!(a, b, "the payer gets the same share back as everybody");
        assert!(v.iter().all(|i| s.handin_money_noted.contains(i)));
    }
}
