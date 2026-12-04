//! LFGuildManager (queryserv/lfguild.cpp): the Looking-For-Guild lists, their `lfguild` rows and the replies to world.
//!
//! Deliberate differences from the C++: names/comments are escaped in the SQL (C++ formats them raw, so a quote
//! breaks the query or injects SQL), and ExpireEntries drops expired entries from memory (the C++ only erases
//! them when the DELETE fails, an `if` with a missing body).

use crate::sql::{Stmt, Tables, esc};
use crate::wire::{OP_LFGUILD_UPDATE, OP_QUERY_SERV_GENERIC, Reader, put_cstr, put_u32};

const QSG_LFGUILD: u32 = 0;
const PLAYER_MATCHES: u32 = 0;
const UPDATE_PLAYER_INFO: u32 = 1;
const REQUEST_PLAYER_INFO: u32 = 2;
const UPDATE_GUILD_INFO: u32 = 3;
const GUILD_MATCHES: u32 = 4;
const REQUEST_GUILD_INFO: u32 = 5;
const ANY_TZ: u32 = 0xFFFF_FFFF;

#[derive(Clone, Debug, PartialEq)]
pub struct Player {
    pub name: Vec<u8>,
    pub comments: Vec<u8>,
    pub level: u32,
    pub class: u32,
    pub aa_count: u32,
    pub time_zone: u32,
    pub time_posted: u32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Guild {
    pub name: Vec<u8>,
    pub comments: Vec<u8>,
    pub from_level: u32,
    pub to_level: u32,
    pub classes: u32,
    pub aa_count: u32,
    pub time_zone: u32,
    pub time_posted: u32,
}

#[derive(Default)]
pub struct LfGuild {
    pub players: Vec<Player>,
    pub guilds: Vec<Guild>,
    pub table: String,
}

/// SQL to run and an optional (opcode, payload) for world.
pub type Out = (Vec<Stmt>, Option<(u16, Vec<u8>)>);

/// ServerPacket of a fixed declared size: written bytes, zero padded to `size` (C++ allocates then writes).
fn sized(mut b: Vec<u8>, size: usize) -> Vec<u8> {
    b.resize(size.max(b.len()), 0);
    b
}

fn header(zone: u32, inst: u32, from: &[u8], sub: u32) -> Vec<u8> {
    let mut b = vec![];
    put_u32(&mut b, zone);
    put_u32(&mut b, inst);
    put_cstr(&mut b, from);
    put_u32(&mut b, QSG_LFGUILD);
    put_u32(&mut b, sub);
    b
}

pub const SELECT: &str = "SELECT `type`,`name`,`comment`, `fromlevel`, `tolevel`, `classes`, `aacount`, `timezone`, `timeposted` FROM ";

impl LfGuild {
    pub fn new(t: Tables) -> Self {
        LfGuild {
            table: format!("`{}`", t.name("lfguild")),
            ..Default::default()
        }
    }

    /// LoadDatabase: rows of SELECT (text columns; Strings::ToUnsignedInt gives 0 on junk).
    pub fn load(&mut self, rows: &[Vec<Option<Vec<u8>>>]) {
        for r in rows {
            let s = |i: usize| r.get(i).cloned().flatten().unwrap_or_default();
            let u = |i: usize| {
                std::str::from_utf8(&s(i))
                    .ok()
                    .and_then(|x| x.parse::<u32>().ok())
                    .unwrap_or(0)
            };
            if u(0) == 0 {
                self.players.push(Player {
                    name: s(1),
                    comments: s(2),
                    level: u(3),
                    class: u(5),
                    aa_count: u(6),
                    time_zone: u(7),
                    time_posted: u(8),
                });
            } else {
                self.guilds.push(Guild {
                    name: s(1),
                    comments: s(2),
                    from_level: u(3),
                    to_level: u(4),
                    classes: u(5),
                    aa_count: u(6),
                    time_zone: u(7),
                    time_posted: u(8),
                });
            }
        }
    }

    /// HandlePacket: a ServerOP_QueryServGeneric of type QSG_LFGuild. None = truncated/malformed (C++ reads out of bounds).
    pub fn handle(&mut self, p: &[u8], now: u32) -> Option<Out> {
        let mut r = Reader::new(p);
        let zone = r.u32()?;
        let inst = r.u32()?;
        let from = r.cstr()?;
        r.take(4)?; // Type
        let sub = r.u32()?;
        Some(match sub {
            PLAYER_MATCHES => {
                let [from_level, to_level, min_aa, tz, classes] =
                    [r.u32()?, r.u32()?, r.u32()?, r.u32()?, r.u32()?];
                (
                    vec![],
                    Some(self.player_matches(
                        zone, inst, &from, from_level, to_level, min_aa, tz, classes,
                    )),
                )
            }
            UPDATE_PLAYER_INFO => {
                let [class, level, aa] = [r.u32()?, r.u32()?, r.u32()?];
                let comments = r.cstr()?;
                let [toggle, tz] = [r.u32()?, r.u32()?];
                self.toggle_player(
                    zone, inst, &from, class, level, aa, &comments, toggle, tz, now,
                )
            }
            REQUEST_PLAYER_INFO => (vec![], self.player_status(zone, inst, &from)),
            UPDATE_GUILD_INFO => {
                let guild = r.cstr()?;
                let comments = r.cstr()?;
                let [from_level, to_level, classes, aa, toggle, tz] =
                    [r.u32()?, r.u32()?, r.u32()?, r.u32()?, r.u32()?, r.u32()?];
                self.toggle_guild(
                    &guild, &comments, from_level, to_level, classes, aa, toggle, tz, now,
                )
            }
            GUILD_MATCHES => {
                let [level, aa, tz, class] = [r.u32()?, r.u32()?, r.u32()?, r.u32()?];
                (
                    vec![],
                    Some(self.guild_matches(zone, inst, &from, level, aa, tz, class)),
                )
            }
            REQUEST_GUILD_INFO => {
                let guild = r.cstr()?;
                (vec![], self.guild_status(zone, inst, &from, &guild))
            }
            _ => (vec![], None),
        })
    }

    #[allow(clippy::too_many_arguments)]
    fn player_matches(
        &self,
        zone: u32,
        inst: u32,
        from: &[u8],
        from_level: u32,
        to_level: u32,
        min_aa: u32,
        tz: u32,
        classes: u32,
    ) -> (u16, Vec<u8>) {
        let m: Vec<&Player> = self
            .players
            .iter()
            .filter(|p| {
                // x86 shl masks the count, as the C++ `1 << Class` does in practice
                p.level >= from_level
                    && p.level <= to_level
                    && p.aa_count >= min_aa
                    && 1u32.wrapping_shl(p.class) & classes != 0
                    && (tz == ANY_TZ || tz == p.time_zone)
            })
            .collect();
        let mut b = header(zone, inst, from, PLAYER_MATCHES);
        put_u32(&mut b, m.len() as u32);
        for p in m {
            put_cstr(&mut b, &p.name);
            put_cstr(&mut b, &p.comments);
            for v in [p.level, p.class, p.aa_count, p.time_zone] {
                put_u32(&mut b, v);
            }
        }
        (OP_QUERY_SERV_GENERIC, b)
    }

    #[allow(clippy::too_many_arguments)]
    fn guild_matches(
        &self,
        zone: u32,
        inst: u32,
        from: &[u8],
        level: u32,
        aa: u32,
        tz: u32,
        class: u32,
    ) -> (u16, Vec<u8>) {
        let bit = 1u32.wrapping_shl(class);
        let m: Vec<&Guild> = self
            .guilds
            .iter()
            .filter(|g| {
                level >= g.from_level
                    && level <= g.to_level
                    && aa >= g.aa_count
                    && bit & g.classes != 0
                    && (g.time_zone == ANY_TZ || tz == ANY_TZ || tz == g.time_zone)
            })
            .collect();
        let mut b = header(zone, inst, from, GUILD_MATCHES);
        put_u32(&mut b, m.len() as u32);
        for g in m {
            put_cstr(&mut b, &g.name);
            put_u32(&mut b, g.time_zone);
            put_cstr(&mut b, &g.comments);
        }
        (OP_QUERY_SERV_GENERIC, b)
    }

    #[allow(clippy::too_many_arguments)]
    fn toggle_player(
        &mut self,
        zone: u32,
        inst: u32,
        from: &[u8],
        class: u32,
        level: u32,
        aa: u32,
        comments: &[u8],
        toggle: u32,
        tz: u32,
        now: u32,
    ) -> Out {
        if let Some(i) = self
            .players
            .iter()
            .position(|p| p.name.eq_ignore_ascii_case(from))
        {
            self.players.remove(i);
        }
        let (t, f, c) = (&self.table, esc(from), esc(comments));
        let mut sql = vec![
            [
                format!("DELETE FROM {t} WHERE `type` = 0 AND `name` = '").as_bytes(),
                &f,
                b"'",
            ]
            .concat(),
        ];
        if toggle == 1 {
            self.players.push(Player {
                name: from.into(),
                comments: comments.into(),
                level,
                class,
                aa_count: aa,
                time_zone: tz,
                time_posted: now,
            });
            sql.push(
                [
                    format!("INSERT INTO {t} (`type`, `name`, `comment`, `fromlevel`, `tolevel`, `classes`, `aacount`, `timezone`, `timeposted`) VALUES (0, '").as_bytes(),
                    &f,
                    b"', '",
                    &c,
                    format!("', {level}, 0, {class}, {aa}, {tz}, {now})").as_bytes(),
                ]
                .concat(),
            );
        }
        let mut b = header(zone, inst, from, REQUEST_PLAYER_INFO);
        put_cstr(&mut b, comments);
        for v in [tz, now, toggle] {
            put_u32(&mut b, v);
        }
        (
            sql,
            Some((
                OP_QUERY_SERV_GENERIC,
                sized(b, from.len() + comments.len() + 30),
            )),
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn toggle_guild(
        &mut self,
        guild: &[u8],
        comments: &[u8],
        from_level: u32,
        to_level: u32,
        classes: u32,
        aa: u32,
        toggle: u32,
        tz: u32,
        now: u32,
    ) -> Out {
        if let Some(i) = self
            .guilds
            .iter()
            .position(|g| g.name.eq_ignore_ascii_case(guild))
        {
            self.guilds.remove(i);
        }
        let (t, g, c) = (&self.table, esc(guild), esc(comments));
        let mut sql = vec![
            [
                format!("DELETE FROM {t} WHERE `type` = 1 AND `name` = '").as_bytes(),
                &g,
                b"'",
            ]
            .concat(),
        ];
        if toggle == 1 {
            self.guilds.push(Guild {
                name: guild.into(),
                comments: comments.into(),
                from_level,
                to_level,
                classes,
                aa_count: aa,
                time_zone: tz,
                time_posted: now,
            });
            sql.push(
                [
                    format!("INSERT INTO {t} (`type`, `name`, `comment`, `fromlevel`, `tolevel`, `classes`, `aacount`, `timezone`, `timeposted`) VALUES (1, '").as_bytes(),
                    &g,
                    b"', '",
                    &c,
                    format!("', {from_level}, {to_level}, {classes}, {aa}, {tz}, {now})").as_bytes(),
                ]
                .concat(),
            );
        }
        let mut b = vec![];
        put_cstr(&mut b, guild);
        put_cstr(&mut b, comments);
        for v in [from_level, to_level, classes, aa, tz, now, toggle] {
            put_u32(&mut b, v);
        }
        (
            sql,
            Some((
                OP_LFGUILD_UPDATE,
                sized(b, guild.len() + comments.len() + 30),
            )),
        )
    }

    fn player_status(&self, zone: u32, inst: u32, from: &[u8]) -> Option<(u16, Vec<u8>)> {
        let p = self
            .players
            .iter()
            .find(|p| p.name.eq_ignore_ascii_case(from))?;
        let mut b = header(zone, inst, from, REQUEST_PLAYER_INFO);
        put_cstr(&mut b, &p.comments);
        for v in [p.time_zone, p.time_posted, 1] {
            put_u32(&mut b, v);
        }
        Some((OP_QUERY_SERV_GENERIC, b))
    }

    fn guild_status(
        &self,
        zone: u32,
        inst: u32,
        from: &[u8],
        guild: &[u8],
    ) -> Option<(u16, Vec<u8>)> {
        let g = self
            .guilds
            .iter()
            .find(|g| g.name.eq_ignore_ascii_case(guild))?;
        let mut b = header(zone, inst, from, REQUEST_GUILD_INFO);
        put_cstr(&mut b, &g.comments);
        for v in [
            g.from_level,
            g.to_level,
            g.classes,
            g.aa_count,
            g.time_zone,
            g.time_posted,
        ] {
            put_u32(&mut b, v);
        }
        Some((OP_QUERY_SERV_GENERIC, b))
    }

    /// ExpireEntries (every 60 s): players after 7 days, guilds after 30.
    pub fn expire(&mut self, now: i64) -> Vec<Stmt> {
        let t = self.table.clone();
        let mut sql = vec![];
        let mut del = |kind: u8, name: &[u8]| {
            sql.push(
                [
                    format!("DELETE from {t} WHERE `type` = {kind} AND `name` = '").as_bytes(),
                    &esc(name),
                    b"'",
                ]
                .concat(),
            )
        };
        self.players.retain(|p| {
            let keep = p.time_posted.wrapping_add(604800) > now as u32;
            if !keep {
                del(0, &p.name);
            }
            keep
        });
        self.guilds.retain(|g| {
            let keep = g.time_posted.wrapping_add(2592000) as i64 > now;
            if !keep {
                del(1, &g.name);
            }
            keep
        });
        sql
    }
}

#[cfg(test)]
pub fn generic(zone: u32, inst: u32, from: &[u8], sub: u32, rest: &[u8]) -> Vec<u8> {
    [header(zone, inst, from, sub), rest.to_vec()].concat()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn u32s(v: &[u32]) -> Vec<u8> {
        v.iter().flat_map(|x| x.to_le_bytes()).collect()
    }
    fn s(v: &[Stmt]) -> Vec<String> {
        v.iter()
            .map(|x| String::from_utf8(x.clone()).unwrap())
            .collect()
    }

    /// Every LFGuild message type with bodies of random bytes and lengths, on a list that grows: no
    /// panic, and every statement the handler builds keeps its text inside the quotes.
    #[test]
    fn hostile_messages_never_panic() {
        let mut r: u64 = 0x9e37_79b9_7f4a_7c15;
        let mut next = || {
            r ^= r << 13;
            r ^= r >> 7;
            r ^= r << 17;
            r
        };
        let mut m = LfGuild::new(Tables::REAL);
        for i in 0..200_000u32 {
            let n = (next() % 120) as usize;
            let mut rest: Vec<u8> = (0..n)
                .map(|_| match next() % 4 {
                    0 => 0,
                    1 => b'\'',
                    2 => b'A' + (next() % 26) as u8,
                    _ => next() as u8,
                })
                .collect();
            // some bodies are well formed: three numbers, a text, two numbers
            if next() % 3 == 0 {
                rest = [
                    u32s(&[next() as u32, next() as u32, next() as u32]),
                    b"it's a \\ \" text\0".to_vec(),
                    u32s(&[next() as u32 % 2, next() as u32]),
                ]
                .concat();
            }
            let from: &[u8] = [&b"Bob"[..], b"O'Brien", b"", b"\xff\\"][(next() % 4) as usize];
            let sub = if next() % 8 == 0 {
                next() as u32
            } else {
                next() as u32 % 8
            };
            let p = if next() % 10 == 0 {
                rest.clone()
            } else {
                generic(next() as u32 % 3, 0, from, sub, &rest)
            };
            if let Some((sql, _)) = m.handle(&p, i) {
                for st in sql {
                    // outside of escaped characters the quotes pair up
                    let mut quotes = 0;
                    let mut k = 0;
                    while k < st.len() {
                        match st[k] {
                            b'\\' => k += 1,
                            b'\'' => quotes += 1,
                            _ => {}
                        }
                        k += 1;
                    }
                    assert_eq!(quotes % 2, 0, "{}", st.escape_ascii());
                }
            }
            if m.players.len() + m.guilds.len() > 500 {
                m = LfGuild::new(Tables::REAL);
            }
        }
    }

    #[test]
    fn update_player_info_writes_row_and_replies() {
        let mut m = LfGuild::new(Tables::REAL);
        let rest = [
            u32s(&[3, 50, 100]),
            b"lf raid guild\0".to_vec(),
            u32s(&[1, 5]),
        ]
        .concat();
        let (sql, reply) = m
            .handle(&generic(22, 0, b"Bob", UPDATE_PLAYER_INFO, &rest), 1000)
            .unwrap();
        assert_eq!(
            s(&sql),
            [
                "DELETE FROM `lfguild` WHERE `type` = 0 AND `name` = 'Bob'",
                "INSERT INTO `lfguild` (`type`, `name`, `comment`, `fromlevel`, `tolevel`, `classes`, `aacount`, `timezone`, `timeposted`) VALUES (0, 'Bob', 'lf raid guild', 50, 0, 3, 100, 5, 1000)",
            ]
        );
        let (op, b) = reply.unwrap();
        assert_eq!(op, OP_QUERY_SERV_GENERIC);
        assert_eq!(b.len(), 3 + 13 + 30);
        assert_eq!(
            b,
            [
                u32s(&[22, 0]),
                b"Bob\0".to_vec(),
                u32s(&[0, 2]),
                b"lf raid guild\0".to_vec(),
                u32s(&[5, 1000, 1])
            ]
            .concat()
        );
        assert_eq!(m.players.len(), 1);
        // toggle off: case-insensitive removal, only the delete
        let rest = [u32s(&[3, 50, 100]), b"\0".to_vec(), u32s(&[0, 5])].concat();
        let (sql, _) = m
            .handle(&generic(22, 0, b"BOB", UPDATE_PLAYER_INFO, &rest), 1001)
            .unwrap();
        assert_eq!(sql.len(), 1);
        assert!(m.players.is_empty());
    }

    #[test]
    fn update_guild_info_and_lfguild_update() {
        let mut m = LfGuild::new(Tables::REAL);
        let rest = [
            b"O'Brien Guild\0recruiting\0".to_vec(),
            u32s(&[10, 60, 0xffff, 0, 1, ANY_TZ]),
        ]
        .concat();
        let (sql, reply) = m
            .handle(&generic(1, 2, b"Leader", UPDATE_GUILD_INFO, &rest), 77)
            .unwrap();
        assert_eq!(
            s(&sql)[0],
            "DELETE FROM `lfguild` WHERE `type` = 1 AND `name` = 'O\\'Brien Guild'"
        );
        assert!(s(&sql)[1].ends_with(
            "VALUES (1, 'O\\'Brien Guild', 'recruiting', 10, 60, 65535, 0, 4294967295, 77)"
        ));
        let (op, b) = reply.unwrap();
        assert_eq!(op, OP_LFGUILD_UPDATE);
        assert_eq!(b.len(), 13 + 10 + 30); // two zero pad bytes past the 28 written
        assert_eq!(&b[b.len() - 2..], &[0, 0]);
    }

    #[test]
    fn matches_and_status() {
        let mut m = LfGuild::new(Tables::REAL);
        m.load(&[
            vec![
                Some(b"0".to_vec()),
                Some(b"Al".to_vec()),
                Some(b"c1".to_vec()),
                Some(b"50".to_vec()),
                Some(b"0".to_vec()),
                Some(b"3".to_vec()),
                Some(b"10".to_vec()),
                Some(b"5".to_vec()),
                Some(b"9".to_vec()),
            ],
            vec![
                Some(b"1".to_vec()),
                Some(b"G".to_vec()),
                Some(b"gc".to_vec()),
                Some(b"40".to_vec()),
                Some(b"60".to_vec()),
                Some(b"8".to_vec()),
                Some(b"0".to_vec()),
                Some(b"4294967295".to_vec()),
                Some(b"9".to_vec()),
            ],
            vec![None], // junk row: zeros, no panic
        ]);
        assert_eq!(m.players.len(), 2);
        let (_, r) = m
            .handle(
                &generic(
                    1,
                    0,
                    b"Q",
                    PLAYER_MATCHES,
                    &u32s(&[40, 60, 5, ANY_TZ, 1 << 3]),
                ),
                0,
            )
            .unwrap();
        let (_, b) = r.unwrap();
        assert_eq!(b.len(), 1 + 21 + (2 + 2 + 18));
        assert_eq!(&b[18..22], &1u32.to_le_bytes());
        let (_, r) = m
            .handle(
                &generic(1, 0, b"Q", GUILD_MATCHES, &u32s(&[50, 0, 3, 3])),
                0,
            )
            .unwrap();
        let (_, b) = r.unwrap();
        assert_eq!(b.len(), 1 + 21 + (1 + 2 + 6));
        let (_, r) = m
            .handle(&generic(1, 0, b"al", REQUEST_PLAYER_INFO, &[]), 0)
            .unwrap();
        assert_eq!(r.unwrap().1.len(), 2 + 2 + 30);
        let (_, r) = m
            .handle(&generic(1, 0, b"Q", REQUEST_GUILD_INFO, b"g\0"), 0)
            .unwrap();
        assert_eq!(r.unwrap().1.len(), 1 + 2 + 42);
        let (_, r) = m
            .handle(&generic(1, 0, b"nobody", REQUEST_PLAYER_INFO, &[]), 0)
            .unwrap();
        assert!(r.is_none());
    }

    #[test]
    fn expire_and_malformed() {
        let mut m = LfGuild::new(Tables::REAL);
        m.players.push(Player {
            name: b"Old".to_vec(),
            comments: vec![],
            level: 1,
            class: 1,
            aa_count: 0,
            time_zone: 0,
            time_posted: 100,
        });
        m.guilds.push(Guild {
            name: b"G".to_vec(),
            comments: vec![],
            from_level: 1,
            to_level: 2,
            classes: 0,
            aa_count: 0,
            time_zone: 0,
            time_posted: 100,
        });
        assert!(m.expire(100 + 604799).is_empty());
        assert_eq!(
            s(&m.expire(100 + 604800)),
            ["DELETE from `lfguild` WHERE `type` = 0 AND `name` = 'Old'"]
        );
        assert_eq!(
            s(&m.expire(100 + 2592000)),
            ["DELETE from `lfguild` WHERE `type` = 1 AND `name` = 'G'"]
        );
        let full = generic(
            1,
            0,
            b"Bob",
            UPDATE_PLAYER_INFO,
            &[u32s(&[3, 50, 100]), b"x\0".to_vec(), u32s(&[1, 5])].concat(),
        );
        for cut in 0..full.len() {
            assert!(m.handle(&full[..cut], 0).is_none());
        }
        assert_eq!(
            m.handle(&generic(1, 0, b"Q", 99, &[]), 0),
            Some((vec![], None))
        );
    }
}
