//! Cross-zone and world-wide quest messages (WorldServer::HandleMessage ServerOP_CZ* / ServerOP_WW*):
//! world sends the packet to every zone and each zone applies it to the clients (or NPCs) it has.
//!
//! A CZ packet picks its targets with `update_type` (character id, group, raid, guild, expedition,
//! character name, NPC type); a WW packet reaches every client whose status is in
//! `min_status..=max_status` (a max of 0 means no upper bound). The parsed packet is one
//! `Msg` (who + what); applying it is the same for every target kind.
//!
//! The layouts are `common/servertalk.h` under `pack(1)`: no padding between fields.
//!
//! The LDoN updates are the adventure code's (`ldon.rs` receives them; `What::LdonUpdate` is the sender's
//! form and `encode` writes the packed structs it reads). The CZ move packet carries `std::string` members that the C++ copies as raw bytes
//! (undefined behavior between processes); here it has the fixed layout `CZ_MOVE_SIZE`.
//! `encode` is the inverse of `parse`: the Lua senders (`eq.cross_zone_*`, `eq.world_wide_*`,
//! eq-quest-lua `cz_api`) hand a `Msg` to `Server::send_cz_ww`.

use eq_rof2::ops::OP_Marquee;

use crate::Server;
use crate::quest::Event;
use crate::{log, strings};

pub const OP_CZ_DIALOGUE_WINDOW: u16 = 0x4500;
pub const OP_CZ_LDON_UPDATE: u16 = 0x4501;
pub const OP_CZ_MARQUEE: u16 = 0x4502;
pub const OP_CZ_MESSAGE: u16 = 0x4503;
pub const OP_CZ_MOVE: u16 = 0x4504;
pub const OP_CZ_SET_ENTITY_VARIABLE: u16 = 0x4505;
pub const OP_CZ_SIGNAL: u16 = 0x4506;
pub const OP_CZ_SPELL: u16 = 0x4507;
pub const OP_CZ_TASK_UPDATE: u16 = 0x4508;
pub const OP_CZ_CLIENT_MESSAGE_STRING: u16 = 0x4509;
pub const OP_WW_DIALOGUE_WINDOW: u16 = 0x4750;
pub const OP_WW_LDON_UPDATE: u16 = 0x4751;
pub const OP_WW_MARQUEE: u16 = 0x4752;
pub const OP_WW_MESSAGE: u16 = 0x4753;
pub const OP_WW_MOVE: u16 = 0x4754;
pub const OP_WW_SET_ENTITY_VARIABLE: u16 = 0x4755;
pub const OP_WW_SIGNAL: u16 = 0x4756;
pub const OP_WW_SPELL: u16 = 0x4757;
pub const OP_WW_TASK_UPDATE: u16 = 0x4758;

pub use eq_quest_lua::cz_api::{CzMsg as Msg, CzWhat as What, CzWho as Who};

fn u32_at(d: &[u8], o: usize) -> Option<u32> {
    Some(u32::from_le_bytes(d.get(o..o + 4)?.try_into().ok()?))
}

fn i32_at(d: &[u8], o: usize) -> Option<i32> {
    u32_at(d, o).map(|v| v as i32)
}

/// A NUL-terminated string in a fixed field.
fn str_at(d: &[u8], o: usize, len: usize) -> Option<String> {
    let f = d.get(o..o + len)?;
    let end = f.iter().position(|&b| b == 0).unwrap_or(len);
    Some(eq_db_repos::latin1_decode(&f[..end]))
}

/// The who of a CZ packet: `kind` at byte 0, the identifier at `id_at`, the character name at `name_at`.
fn cz_who(d: &[u8], id_at: usize, name_at: usize) -> Option<Who> {
    let id = i32_at(d, id_at)? as u32;
    Some(match *d.first()? {
        0 => Who::Character(id),
        1 => Who::Group(id),
        2 => Who::Raid(id),
        3 => Who::Guild(id),
        4 => Who::Expedition(id),
        5 => Who::Name(str_at(d, name_at, 64)?),
        6 => Who::Npc(id),
        _ => return None,
    })
}

fn ww_who(d: &[u8], min_at: usize) -> Option<Who> {
    Some(Who::Status {
        min: *d.get(min_at)?,
        max: *d.get(min_at + 1)?,
    })
}

/// Fixed layout of the CZ move packet (see the module docs): kind u8, subtype u8, instance u16,
/// identifier u32, x y z heading f32, client name [64], zone short name [32].
pub const CZ_MOVE_SIZE: usize = 4 + 4 + 16 + 64 + 32;

fn f32_at(d: &[u8], o: usize) -> Option<f32> {
    u32_at(d, o).map(f32::from_bits)
}

/// Parses one of the packets above; None when it is too short or names an unknown kind.
pub fn parse(op: u16, d: &[u8]) -> Option<Msg> {
    let (who, what) = match op {
        OP_CZ_MESSAGE => (
            cz_who(d, 1, 521)?,
            What::Message {
                typ: u32_at(d, 5)?,
                text: str_at(d, 9, 512)?,
            },
        ),
        OP_CZ_MARQUEE => (
            cz_who(d, 1, 537)?,
            What::Marquee {
                typ: u32_at(d, 5)?,
                priority: u32_at(d, 9)?,
                fade_in: u32_at(d, 13)?,
                fade_out: u32_at(d, 17)?,
                duration: u32_at(d, 21)?,
                text: str_at(d, 25, 512)?,
            },
        ),
        OP_CZ_SIGNAL => (cz_who(d, 1, 9)?, What::Signal(i32_at(d, 5)?)),
        OP_CZ_SET_ENTITY_VARIABLE => (
            cz_who(d, 1, 517)?,
            What::EntityVariable {
                name: str_at(d, 5, 256)?,
                value: str_at(d, 261, 256)?,
            },
        ),
        OP_CZ_SPELL => (
            cz_who(d, 2, 10)?,
            What::Spell {
                cast: *d.get(1)? == 0,
                spell_id: u32_at(d, 6)?,
            },
        ),
        OP_CZ_TASK_UPDATE => (
            cz_who(d, 2, 19)?,
            What::Task {
                sub: *d.get(1)?,
                task: u32_at(d, 6)?,
                sub_id: i32_at(d, 10)?,
                count: i32_at(d, 14)?,
                enforce_level: *d.get(18)? != 0,
            },
        ),
        OP_CZ_DIALOGUE_WINDOW => (cz_who(d, 1, 4101)?, What::Dialogue(str_at(d, 5, 4096)?)),
        OP_CZ_LDON_UPDATE => (cz_who(d, 2, 14)?, What::Ldon),
        OP_CZ_MOVE => {
            if d.len() < CZ_MOVE_SIZE {
                return None;
            }
            let pos = [
                f32_at(d, 8)?,
                f32_at(d, 12)?,
                f32_at(d, 16)?,
                f32_at(d, 20)?,
            ];
            let zone = str_at(d, 24 + 64, 32)?;
            // a numeric client name or zone name is ignored (Strings::IsNumber; the C++ also drops
            // every packet with an empty one, which would make the character kinds unusable)
            let name = str_at(d, 24, 64)?;
            if (!name.is_empty() && strings::is_number(&name))
                || (!zone.is_empty() && strings::is_number(&zone))
            {
                return None;
            }
            let who = cz_who(d, 4, 24)?;
            let what = match *d.get(1)? {
                0 => What::MoveZone { zone, pos },
                1 => What::MoveInstance {
                    instance_id: u16::from_le_bytes([d[2], d[3]]),
                    pos,
                },
                _ => return None,
            };
            (who, what)
        }
        OP_WW_MESSAGE => (
            ww_who(d, 516)?,
            What::Message {
                typ: u32_at(d, 0)?,
                text: str_at(d, 4, 512)?,
            },
        ),
        OP_WW_MARQUEE => (
            ww_who(d, 532)?,
            What::Marquee {
                typ: u32_at(d, 0)?,
                priority: u32_at(d, 4)?,
                fade_in: u32_at(d, 8)?,
                fade_out: u32_at(d, 12)?,
                duration: u32_at(d, 16)?,
                text: str_at(d, 20, 512)?,
            },
        ),
        OP_WW_SIGNAL => {
            let signal = i32_at(d, 1)?;
            let who = match *d.first()? {
                0 => ww_who(d, 5)?,
                1 => Who::AllNpcs,
                _ => return None,
            };
            (who, What::Signal(signal))
        }
        OP_WW_SET_ENTITY_VARIABLE => {
            let what = What::EntityVariable {
                name: str_at(d, 1, 256)?,
                value: str_at(d, 257, 256)?,
            };
            let who = match *d.first()? {
                0 => ww_who(d, 513)?,
                1 => Who::AllNpcs,
                _ => return None,
            };
            (who, what)
        }
        OP_WW_SPELL => (
            ww_who(d, 5)?,
            What::Spell {
                cast: *d.first()? == 0,
                spell_id: u32_at(d, 1)?,
            },
        ),
        OP_WW_TASK_UPDATE => (
            ww_who(d, 14)?,
            What::Task {
                sub: *d.first()?,
                task: u32_at(d, 1)?,
                sub_id: i32_at(d, 5)?,
                count: i32_at(d, 9)?,
                enforce_level: *d.get(13)? != 0,
            },
        ),
        OP_WW_MOVE => {
            let zone = str_at(d, 1, 32)?;
            let who = ww_who(d, 35)?;
            let what = match *d.first()? {
                0 => What::MoveZone {
                    zone,
                    pos: [0.0; 4],
                },
                1 => What::MoveInstance {
                    instance_id: u16::from_le_bytes([*d.get(33)?, *d.get(34)?]),
                    pos: [0.0; 4],
                },
                _ => return None,
            };
            (who, what)
        }
        OP_WW_DIALOGUE_WINDOW => (ww_who(d, 4096)?, What::Dialogue(str_at(d, 0, 4096)?)),
        OP_WW_LDON_UPDATE => (ww_who(d, 9)?, What::Ldon),
        _ => return None,
    };
    Some(Msg { who, what })
}

fn put_str(b: &mut [u8], o: usize, len: usize, s: &str) {
    let e = eq_db_repos::latin1_encode(s);
    let n = e.len().min(len - 1);
    b[o..o + n].copy_from_slice(&e[..n]);
}

fn put_u32(b: &mut [u8], o: usize, v: u32) {
    b[o..o + 4].copy_from_slice(&v.to_le_bytes());
}

fn with_status(mut b: Vec<u8>, at: usize, min: u8, max: u8) -> Vec<u8> {
    b[at] = min;
    b[at + 1] = max;
    b
}

/// The packet a quest function sends to world: the opcode and the C struct, the inverse of `parse`.
pub fn encode(m: &Msg) -> Option<(u16, Vec<u8>)> {
    if let Who::Status { min, max } = m.who {
        return Some(match &m.what {
            What::Message { typ, text } => {
                let mut b = vec![0u8; 518];
                put_u32(&mut b, 0, *typ);
                put_str(&mut b, 4, 512, text);
                (OP_WW_MESSAGE, with_status(b, 516, min, max))
            }
            What::Marquee {
                typ,
                priority,
                fade_in,
                fade_out,
                duration,
                text,
            } => {
                let mut b = vec![0u8; 534];
                for (i, v) in [typ, priority, fade_in, fade_out, duration]
                    .into_iter()
                    .enumerate()
                {
                    put_u32(&mut b, i * 4, *v);
                }
                put_str(&mut b, 20, 512, text);
                (OP_WW_MARQUEE, with_status(b, 532, min, max))
            }
            What::Signal(sig) => {
                let mut b = vec![0u8; 7];
                put_u32(&mut b, 1, *sig as u32);
                (OP_WW_SIGNAL, with_status(b, 5, min, max))
            }
            What::EntityVariable { name, value } => {
                let mut b = vec![0u8; 515];
                put_str(&mut b, 1, 256, name);
                put_str(&mut b, 257, 256, value);
                (OP_WW_SET_ENTITY_VARIABLE, with_status(b, 513, min, max))
            }
            What::MoveZone { zone, .. } => {
                let mut b = vec![0u8; 37];
                put_str(&mut b, 1, 32, zone);
                (OP_WW_MOVE, with_status(b, 35, min, max))
            }
            What::MoveInstance { instance_id, .. } => {
                let mut b = vec![0u8; 37];
                b[0] = 1;
                b[33..35].copy_from_slice(&instance_id.to_le_bytes());
                (OP_WW_MOVE, with_status(b, 35, min, max))
            }
            What::Spell { cast, spell_id } => {
                let mut b = vec![0u8; 7];
                b[0] = u8::from(!*cast);
                put_u32(&mut b, 1, *spell_id);
                (OP_WW_SPELL, with_status(b, 5, min, max))
            }
            What::Task {
                sub,
                task,
                sub_id,
                count,
                enforce_level,
            } => {
                let mut b = vec![0u8; 16];
                b[0] = *sub;
                put_u32(&mut b, 1, *task);
                put_u32(&mut b, 5, *sub_id as u32);
                put_u32(&mut b, 9, *count as u32);
                b[13] = u8::from(*enforce_level);
                (OP_WW_TASK_UPDATE, with_status(b, 14, min, max))
            }
            What::Dialogue(text) => {
                let mut b = vec![0u8; 4098];
                put_str(&mut b, 0, 4096, text);
                (OP_WW_DIALOGUE_WINDOW, with_status(b, 4096, min, max))
            }
            // WWLDoNUpdate_Struct, packed: subtype, theme id, points, min and max status
            What::LdonUpdate {
                subtype,
                theme_id,
                points,
            } => {
                let mut b = vec![0u8; 11];
                b[0] = *subtype;
                put_u32(&mut b, 1, *theme_id);
                put_u32(&mut b, 5, *points as u32);
                (OP_WW_LDON_UPDATE, with_status(b, 9, min, max))
            }
            What::Ldon => return None,
        });
    }
    if matches!(m.who, Who::AllNpcs) {
        return Some(match &m.what {
            What::Signal(sig) => {
                let mut b = vec![0u8; 7];
                b[0] = 1;
                put_u32(&mut b, 1, *sig as u32);
                (OP_WW_SIGNAL, b)
            }
            What::EntityVariable { name, value } => {
                let mut b = vec![0u8; 515];
                b[0] = 1;
                put_str(&mut b, 1, 256, name);
                put_str(&mut b, 257, 256, value);
                (OP_WW_SET_ENTITY_VARIABLE, b)
            }
            _ => return None,
        });
    }
    // (kind, identifier, character name)
    let (kind, id, name) = match &m.who {
        Who::Character(i) => (0u8, *i as i32, String::new()),
        Who::Group(i) => (1, *i as i32, String::new()),
        Who::Raid(i) => (2, *i as i32, String::new()),
        Who::Guild(i) => (3, *i as i32, String::new()),
        Who::Expedition(i) => (4, *i as i32, String::new()),
        Who::Name(n) => (5, 0, n.clone()),
        Who::Npc(i) => (6, *i as i32, String::new()),
        _ => return None,
    };
    // every CZ struct but the move one is (kind u8, [subtype u8,] identifier i32, ...)
    let head = |b: &mut [u8], id_at: usize| {
        b[0] = kind;
        put_u32(b, id_at, id as u32);
    };
    Some(match &m.what {
        What::Message { typ, text } => {
            let mut b = vec![0u8; 585];
            head(&mut b, 1);
            put_u32(&mut b, 5, *typ);
            put_str(&mut b, 9, 512, text);
            put_str(&mut b, 521, 64, &name);
            (OP_CZ_MESSAGE, b)
        }
        What::Marquee {
            typ,
            priority,
            fade_in,
            fade_out,
            duration,
            text,
        } => {
            let mut b = vec![0u8; 601];
            head(&mut b, 1);
            for (i, v) in [typ, priority, fade_in, fade_out, duration]
                .into_iter()
                .enumerate()
            {
                put_u32(&mut b, 5 + i * 4, *v);
            }
            put_str(&mut b, 25, 512, text);
            put_str(&mut b, 537, 64, &name);
            (OP_CZ_MARQUEE, b)
        }
        What::Signal(sig) => {
            let mut b = vec![0u8; 73];
            head(&mut b, 1);
            put_u32(&mut b, 5, *sig as u32);
            put_str(&mut b, 9, 64, &name);
            (OP_CZ_SIGNAL, b)
        }
        What::EntityVariable { name: n, value } => {
            let mut b = vec![0u8; 581];
            head(&mut b, 1);
            put_str(&mut b, 5, 256, n);
            put_str(&mut b, 261, 256, value);
            put_str(&mut b, 517, 64, &name);
            (OP_CZ_SET_ENTITY_VARIABLE, b)
        }
        What::Spell { cast, spell_id } => {
            let mut b = vec![0u8; 74];
            head(&mut b, 2);
            b[1] = u8::from(!*cast);
            put_u32(&mut b, 6, *spell_id);
            put_str(&mut b, 10, 64, &name);
            (OP_CZ_SPELL, b)
        }
        What::Task {
            sub,
            task,
            sub_id,
            count,
            enforce_level,
        } => {
            let mut b = vec![0u8; 83];
            head(&mut b, 2);
            b[1] = *sub;
            put_u32(&mut b, 6, *task);
            put_u32(&mut b, 10, *sub_id as u32);
            put_u32(&mut b, 14, *count as u32);
            b[18] = u8::from(*enforce_level);
            put_str(&mut b, 19, 64, &name);
            (OP_CZ_TASK_UPDATE, b)
        }
        What::Dialogue(text) => {
            let mut b = vec![0u8; 4165];
            head(&mut b, 1);
            put_str(&mut b, 5, 4096, text);
            put_str(&mut b, 4101, 64, &name);
            (OP_CZ_DIALOGUE_WINDOW, b)
        }
        What::MoveZone { zone, pos } => {
            let mut b = vec![0u8; CZ_MOVE_SIZE];
            head(&mut b, 4);
            for (i, v) in pos.iter().enumerate() {
                put_u32(&mut b, 8 + i * 4, v.to_bits());
            }
            put_str(&mut b, 24, 64, &name);
            put_str(&mut b, 24 + 64, 32, zone);
            (OP_CZ_MOVE, b)
        }
        What::MoveInstance { instance_id, pos } => {
            let mut b = vec![0u8; CZ_MOVE_SIZE];
            head(&mut b, 4);
            b[1] = 1;
            b[2..4].copy_from_slice(&instance_id.to_le_bytes());
            for (i, v) in pos.iter().enumerate() {
                put_u32(&mut b, 8 + i * 4, v.to_bits());
            }
            put_str(&mut b, 24, 64, &name);
            (OP_CZ_MOVE, b)
        }
        // CZLDoNUpdate_Struct, packed: kind, subtype, identifier, theme id, points, client name
        What::LdonUpdate {
            subtype,
            theme_id,
            points,
        } => {
            let mut b = vec![0u8; 78];
            b[0] = kind;
            b[1] = *subtype;
            put_u32(&mut b, 2, id as u32);
            put_u32(&mut b, 6, *theme_id);
            put_u32(&mut b, 10, *points as u32);
            put_str(&mut b, 14, 64, &name);
            (OP_CZ_LDON_UPDATE, b)
        }
        What::Ldon => return None,
    })
}

/// CZClientMessageString_Struct, (name, chat type, string id, arguments): string id u32, chat type u16,
/// client name [64], args size u32, then the NUL separated arguments.
pub fn client_message_string(d: &[u8]) -> Option<(String, u32, u32, Vec<&[u8]>)> {
    let (string_id, name, size) = (u32_at(d, 0)?, str_at(d, 6, 64)?, u32_at(d, 70)?);
    let typ = u32::from(u16::from_le_bytes([d[4], d[5]]));
    let args = d.get(74..).unwrap_or_default();
    let args = &args[..args.len().min(size as usize)];
    let args = args.split(|&b| b == 0).filter(|a| !a.is_empty()).collect();
    Some((name, typ, string_id, args))
}

/// The OP_Marquee packet of Client::SendMarqueeMessage; None when there is nothing to show.
pub fn marquee_packet(
    typ: u32,
    priority: u32,
    fade_in: u32,
    fade_out: u32,
    duration: u32,
    text: &str,
) -> Option<Vec<u8>> {
    if duration == 0 || text.is_empty() {
        return None;
    }
    let mut b = Vec::with_capacity(24 + text.len() + 1);
    for v in [typ, 10, priority, fade_in, fade_out, duration] {
        b.extend(v.to_le_bytes());
    }
    b.extend(eq_db_repos::latin1_encode(text));
    b.push(0);
    Some(b)
}

impl Server {
    /// ServerOP_CZ* / ServerOP_WW*
    pub(crate) async fn world_cz_ww(&mut self, op: u16, d: &[u8]) {
        // the LDoN updates are the adventure code's (cz_ldon_update / ww_ldon_update pick their own targets)
        if op == OP_CZ_LDON_UPDATE || op == OP_WW_LDON_UPDATE {
            self.world_adventure(op, d).await;
            return;
        }
        if op == OP_CZ_CLIENT_MESSAGE_STRING {
            self.cz_client_message_string(d);
            return;
        }
        let Some(m) = parse(op, d) else {
            log!(
                Warning,
                "cross zone packet {op:#06x} ({} bytes) ignored",
                d.len()
            );
            return;
        };
        self.apply_cz(m).await;
    }

    /// `ServerOP_CZClientMessageString`: to one character by name
    fn cz_client_message_string(&mut self, d: &[u8]) {
        let Some((name, typ, string_id, args)) = client_message_string(d) else {
            return;
        };
        let Some(id) = self.entity.by_name(name.as_bytes()) else {
            return;
        };
        if let Some(c) = self.cl(id) {
            c.message_string_args(typ, string_id, &args);
        }
    }

    /// The clients of this zone a message is for.
    pub(crate) fn cz_clients(&self, who: &Who) -> Vec<u16> {
        let by_names = |names: Vec<&str>| -> Vec<u16> {
            names
                .into_iter()
                .filter_map(|n| self.entity.by_name(n.as_bytes()))
                .collect()
        };
        let mut ids: Vec<u16> = match who {
            Who::Character(c) => self.entity.by_char_id(*c).into_iter().collect(),
            Who::Group(g) => self.groups.get_group(*g).map_or(vec![], |g| {
                by_names(g.members.iter().map(|m| m.name.as_str()).collect())
            }),
            Who::Raid(r) => self.raids.raids.get(r).map_or(vec![], |r| {
                by_names(r.members.iter().map(|m| m.name.as_str()).collect())
            }),
            Who::Guild(g) => self
                .entity
                .clients
                .values()
                .filter(|c| c.is_in_a_guild() && c.guild_id == *g)
                .map(|c| c.id)
                .collect(),
            Who::Expedition(e) => self.dzs.get(e).map_or(vec![], |dz| {
                self.entity
                    .clients
                    .values()
                    .filter(|c| dz.has_member(c.character_id))
                    .map(|c| c.id)
                    .collect()
            }),
            Who::Name(n) => self.entity.by_name(n.as_bytes()).into_iter().collect(),
            Who::Status { min, max } => self
                .entity
                .clients
                .values()
                .filter(|c| c.admin >= i16::from(*min) && (c.admin <= i16::from(*max) || *max == 0))
                .map(|c| c.id)
                .collect(),
            Who::Npc(_) | Who::AllNpcs => vec![],
        };
        ids.sort_unstable();
        ids.dedup();
        ids
    }

    /// The NPCs a message is for: the first NPC of the type (GetNPCByNPCTypeID), or all of them.
    fn cz_npcs(&self, who: &Who) -> Vec<u16> {
        match who {
            Who::Npc(t) => self
                .entity
                .npcs
                .values()
                .filter(|n| n.npc_type.npc_id == *t)
                .map(|n| n.id)
                .min()
                .into_iter()
                .collect(),
            Who::AllNpcs => {
                let mut v: Vec<u16> = self.entity.npcs.keys().copied().collect();
                v.sort_unstable();
                v
            }
            _ => vec![],
        }
    }

    /// A quest function's cross-zone or world-wide packet goes to world, which sends it to every zone.
    pub(crate) fn send_cz_ww(&mut self, m: &Msg) {
        if let Some((op, b)) = encode(m) {
            self.world.send(op, &b);
        }
    }

    pub(crate) async fn apply_cz(&mut self, m: Msg) {
        let npcs = self.cz_npcs(&m.who);
        for n in npcs {
            match &m.what {
                What::Signal(s) => {
                    self.quest_event_npc(Event::Signal, n, None, &s.to_string(), 0, &[]);
                }
                What::EntityVariable { name, value } => {
                    self.quest_prox
                        .npc_vars
                        .insert((n, name.clone()), value.clone());
                }
                _ => {}
            }
        }
        if let What::Spell { cast, spell_id } = &m.what {
            let targets = self.cz_spell_targets(&m.who);
            self.cz_spell(targets, *cast, *spell_id).await;
            return;
        }
        for id in self.cz_clients(&m.who) {
            self.apply_cz_client(id, &m.what).await;
        }
    }

    async fn apply_cz_client(&mut self, id: u16, what: &What) {
        match what {
            What::Message { typ, text } => {
                if let Some(c) = self.cl(id) {
                    c.message(*typ, text);
                }
            }
            What::Marquee {
                typ,
                priority,
                fade_in,
                fade_out,
                duration,
                text,
            } => {
                if let Some(p) =
                    marquee_packet(*typ, *priority, *fade_in, *fade_out, *duration, text)
                    && let Some(c) = self.cl(id)
                {
                    c.queue(OP_Marquee, p);
                }
            }
            What::Signal(s) => {
                self.quest_event_player(Event::Signal, id, &s.to_string());
            }
            What::EntityVariable { name, value } => {
                self.quest_prox
                    .npc_vars
                    .insert((id, name.clone()), value.clone());
            }
            What::MoveZone { zone, pos } => {
                let zone_id = self.store.zone_id(zone);
                // an unknown zone name is zone 0, which move_pc_mode takes for the current zone: refuse it
                if zone_id == 0 {
                    log!(
                        Warning,
                        "cross zone move to an unknown zone [{zone}] ignored"
                    );
                    return;
                }
                self.cz_move(id, zone_id, 0, *pos);
            }
            What::MoveInstance { instance_id, pos } => {
                let cid = self.cl(id).map_or(0, |c| c.character_id);
                let db = self.db.clone();
                // an instance that does not exist is refused before anybody is added to it
                let zone_id = db.get_instance_zone_id(*instance_id).await;
                if zone_id == 0 {
                    log!(
                        Warning,
                        "cross zone move to an unknown instance [{instance_id}] ignored"
                    );
                    return;
                }
                if !db.check_instance_by_char_id(*instance_id, cid).await {
                    db.add_client_to_instance(*instance_id, cid).await;
                }
                self.cz_move(id, zone_id, u32::from(*instance_id), *pos);
            }
            What::Spell { .. } => {} // apply_cz
            What::Task {
                sub,
                task,
                sub_id,
                count,
                enforce_level,
            } => {
                self.cz_task(id, *sub, *task, *sub_id, *count, *enforce_level)
                    .await
            }
            What::Dialogue(text) => self.dialogue_window(id, text),
            // routed to the adventure code in world_cz_ww before the packet is parsed
            What::Ldon | What::LdonUpdate { .. } => {}
        }
    }

    /// Client::MoveZone / MoveZoneInstance: no coordinates means the zone's safe point.
    fn cz_move(&mut self, id: u16, zone_id: u32, instance_id: u32, pos: [f32; 4]) {
        let mode = if pos.iter().any(|v| *v != 0.0) {
            crate::client::ZoneMode::ZoneSolicited
        } else {
            crate::client::ZoneMode::ZoneToSafeCoords
        };
        self.move_pc_mode(id, zone_id, instance_id, pos, mode);
    }

    /// Who a cross-zone or world-wide spell reaches (worldserver.cpp:2575-2900, 3225-3285): the
    /// clients, with Zone:AllowCrossZoneSpellsOnBots and OnMercs their bots and mercenary (for a group
    /// or raid: its bot and mercenary members), and with OnPets the pets of those (a merc has none).
    fn cz_spell_targets(&self, who: &Who) -> Vec<u16> {
        let bots = self.rules.b("Zone:AllowCrossZoneSpellsOnBots");
        let mercs = self.rules.b("Zone:AllowCrossZoneSpellsOnMercs");
        let merc_of = |owner: u16| {
            self.entity
                .npcs
                .iter()
                .find(|(_, n)| !n.p_depop && n.merc.as_deref().is_some_and(|m| m.owner == owner))
                .map(|(&id, _)| id)
        };
        let mut targets = self.cz_clients(who);
        let members: Option<Vec<&str>> = match who {
            Who::Group(g) => Some(self.groups.get_group(*g).map_or(vec![], |g| {
                g.members.iter().map(|m| m.name.as_str()).collect()
            })),
            Who::Raid(r) => Some(self.raids.raids.get(r).map_or(vec![], |r| {
                r.members.iter().map(|m| m.name.as_str()).collect()
            })),
            _ => None,
        };
        if let Some(names) = members {
            for name in names {
                if bots && let Some(b) = self.bot_entity_by_name(name) {
                    targets.push(b);
                }
                if mercs
                    && let Some((&id, _)) = self.entity.npcs.iter().find(|(_, n)| {
                        !n.p_depop
                            && n.merc.is_some()
                            && n.name.eq_ignore_ascii_case(name.as_bytes())
                    })
                {
                    targets.push(id);
                }
            }
        } else {
            for c in targets.clone() {
                if bots {
                    let cid = self.entity.clients.get(&c).map_or(0, |c| c.character_id);
                    targets.extend(self.bots_of_character(cid, 0));
                }
                if mercs {
                    targets.extend(merc_of(c));
                }
            }
        }
        if self.rules.b("Zone:AllowCrossZoneSpellsOnPets") {
            for t in targets.clone() {
                targets.extend(self.pet_of(t));
            }
        }
        targets
    }

    /// ApplySpellBuff / BuffFadeBySpellID on each target.
    async fn cz_spell(&mut self, targets: Vec<u16>, cast: bool, spell_id: u32) {
        // a u32 from the packet: 65536 + N is not spell N
        let Some(entry) = u16::try_from(spell_id)
            .ok()
            .and_then(|s| self.spells.get(s).cloned())
        else {
            return;
        };
        for t in targets {
            if cast {
                // Mob::ApplySpellBuff: spells without a buff duration do nothing
                if entry.formula.buff_duration == 0 {
                    continue;
                }
                self.spell_on_target(t, t, entry.id).await;
            } else {
                let slots: Vec<usize> = self
                    .buffs_mut(t)
                    .map(|b| {
                        b.slots
                            .iter()
                            .enumerate()
                            .filter(|(_, s)| {
                                s.as_ref()
                                    .is_some_and(|b| u32::from(b.row.spell_id) == spell_id)
                            })
                            .map(|(i, _)| i)
                            .collect()
                    })
                    .unwrap_or_default();
                for s in slots {
                    self.fade_spell_buff(t, s);
                }
            }
        }
    }

    /// Client::ResetTaskActivity / UpdateTaskActivity / AssignTask / DisableTask / EnableTask /
    /// FailTask / RemoveTaskByTaskID
    async fn cz_task(
        &mut self,
        id: u16,
        sub: u8,
        task: u32,
        sub_id: i32,
        count: i32,
        enforce: bool,
    ) {
        use eq_quest_lua::cz_api::*;
        match sub {
            TASK_RESET => self.reset_task_activity(id, task, sub_id).await,
            TASK_UPDATE => {
                // a task or activity that does not exist is ignored
                let valid = self
                    .tasks
                    .get_task(task)
                    .is_some_and(|t| sub_id >= 0 && (sub_id as usize) < t.activities.len());
                if valid {
                    self.update_task_activity(id, task, sub_id as usize, count)
                        .await
                }
            }
            TASK_ASSIGN => {
                self.handle_assign_task(id, sub_id.max(0) as u16, task, enforce)
                    .await
            }
            TASK_DISABLE => self.disable_task(id, task).await,
            TASK_ENABLE => self.enable_task(id, task).await,
            TASK_FAIL => self.fail_task(id, task).await,
            TASK_REMOVE => {
                if let Some((slot, ty)) = self.active_task_slot(id, task) {
                    self.cancel_task(id, slot, ty).await;
                }
            }
            s => log!(
                Warning,
                "cross zone task update subtype {s} is unknown (task {task})"
            ),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::client::{Client, ClientState, ConnState};
    use std::sync::Arc;

    fn put(b: &mut [u8], o: usize, s: &str) {
        b[o..o + s.len()].copy_from_slice(s.as_bytes());
    }

    fn cz_message(kind: u8, id: i32, typ: u32, text: &str, name: &str) -> Vec<u8> {
        let mut b = vec![0u8; 585];
        b[0] = kind;
        b[1..5].copy_from_slice(&id.to_le_bytes());
        b[5..9].copy_from_slice(&typ.to_le_bytes());
        put(&mut b, 9, text);
        put(&mut b, 521, name);
        b
    }

    #[test]
    fn ldon_updates_encode_as_the_packed_adventure_structs() {
        let what = What::LdonUpdate {
            subtype: 1,
            theme_id: 2,
            points: -7,
        };
        let (op, b) = encode(&Msg {
            who: Who::Name("Bob".into()),
            what: what.clone(),
        })
        .unwrap();
        assert_eq!((op, b.len()), (OP_CZ_LDON_UPDATE, 78));
        assert_eq!((b[0], b[1]), (5, 1));
        assert_eq!(&b[2..6], &0u32.to_le_bytes());
        assert_eq!(&b[6..10], &2u32.to_le_bytes());
        assert_eq!(&b[10..14], &(-7i32).to_le_bytes());
        assert_eq!(&b[14..17], b"Bob");
        // a group by id
        let (_, b) = encode(&Msg {
            who: Who::Group(31),
            what: what.clone(),
        })
        .unwrap();
        assert_eq!((b[0], &b[2..6]), (1, &31u32.to_le_bytes()[..]));
        // the world wide one: subtype, theme, points, min and max status
        let (op, b) = encode(&Msg {
            who: Who::Status { min: 3, max: 9 },
            what,
        })
        .unwrap();
        assert_eq!((op, b.len()), (OP_WW_LDON_UPDATE, 11));
        assert_eq!((b[0], b[9], b[10]), (1, 3, 9));
        assert_eq!(&b[1..5], &2u32.to_le_bytes());
        assert_eq!(&b[5..9], &(-7i32).to_le_bytes());
    }

    /// The packet at the offsets of the C++ struct: (offset, bytes) pairs over zeroes.
    fn c_struct(len: usize, fields: &[(usize, &[u8])]) -> Vec<u8> {
        let mut b = vec![0u8; len];
        for (at, v) in fields {
            b[*at..*at + v.len()].copy_from_slice(v);
        }
        b
    }

    /// Every packet is its `common/servertalk.h` struct under `pack(1)`: size and field offsets. Before,
    /// the fields were aligned as if the structs were not packed, so nothing lined up with the C++.
    #[test]
    fn the_packets_are_the_packed_c_structs() {
        let n = |v: u32| v.to_le_bytes();
        let to = |who: Who, what: What| encode(&Msg { who, what }).unwrap().1;
        let bob = || Who::Name("Bob".into());
        let text = || What::Message {
            typ: 15,
            text: "hi".into(),
        };
        let marquee = || What::Marquee {
            typ: 1,
            priority: 2,
            fade_in: 3,
            fade_out: 4,
            duration: 5,
            text: "m".into(),
        };
        let var = || What::EntityVariable {
            name: "a".into(),
            value: "b".into(),
        };
        let spell = || What::Spell {
            cast: false,
            spell_id: 55,
        };
        let task = || What::Task {
            sub: 3,
            task: 1000,
            sub_id: 6,
            count: 7,
            enforce_level: true,
        };
        let dialogue = || What::Dialogue("d".into());
        assert_eq!(
            to(bob(), text()),
            c_struct(585, &[(0, &[5]), (5, &n(15)), (9, b"hi"), (521, b"Bob")])
        );
        assert_eq!(
            to(Who::Group(9), marquee()),
            c_struct(
                601,
                &[
                    (0, &[1]),
                    (1, &n(9)),
                    (5, &n(1)),
                    (9, &n(2)),
                    (13, &n(3)),
                    (17, &n(4)),
                    (21, &n(5)),
                    (25, b"m"),
                ]
            )
        );
        assert_eq!(
            to(Who::Npc(77), What::Signal(9)),
            c_struct(73, &[(0, &[6]), (1, &n(77)), (5, &n(9))])
        );
        assert_eq!(
            to(bob(), var()),
            c_struct(581, &[(0, &[5]), (5, b"a"), (261, b"b"), (517, b"Bob")])
        );
        assert_eq!(
            to(Who::Raid(9), spell()),
            c_struct(74, &[(0, &[2, 1]), (2, &n(9)), (6, &n(55))])
        );
        assert_eq!(
            to(bob(), task()),
            c_struct(
                83,
                &[
                    (0, &[5, 3]),
                    (6, &n(1000)),
                    (10, &n(6)),
                    (14, &n(7)),
                    (18, &[1]),
                    (19, b"Bob"),
                ]
            )
        );
        assert_eq!(
            to(bob(), dialogue()),
            c_struct(4165, &[(0, &[5]), (5, b"d"), (4101, b"Bob")])
        );

        let ww = || Who::Status { min: 10, max: 80 };
        let st: &[u8] = &[10, 80];
        assert_eq!(
            to(ww(), text()),
            c_struct(518, &[(0, &n(15)), (4, b"hi"), (516, st)])
        );
        assert_eq!(to(ww(), marquee()).len(), 534);
        assert_eq!(
            to(ww(), What::Signal(9)),
            c_struct(7, &[(1, &n(9)), (5, st)])
        );
        assert_eq!(
            to(Who::AllNpcs, What::Signal(9)),
            c_struct(7, &[(0, &[1]), (1, &n(9))])
        );
        assert_eq!(
            to(ww(), var()),
            c_struct(515, &[(1, b"a"), (257, b"b"), (513, st)])
        );
        let instance = What::MoveInstance {
            instance_id: 12,
            pos: [0.0; 4],
        };
        assert_eq!(
            to(ww(), instance),
            c_struct(37, &[(0, &[1]), (33, &[12, 0]), (35, st)])
        );
        assert_eq!(
            to(ww(), spell()),
            c_struct(7, &[(0, &[1]), (1, &n(55)), (5, st)])
        );
        assert_eq!(
            to(ww(), task()),
            c_struct(
                16,
                &[
                    (0, &[3]),
                    (1, &n(1000)),
                    (5, &n(6)),
                    (9, &n(7)),
                    (13, &[1]),
                    (14, st),
                ]
            )
        );
        assert_eq!(
            to(ww(), dialogue()),
            c_struct(4098, &[(0, b"d"), (4096, st)])
        );
    }

    #[test]
    fn packets_parse_at_the_c_struct_offsets() {
        let m = parse(OP_CZ_MESSAGE, &cz_message(5, 0, 15, "hi", "Bob")).unwrap();
        assert_eq!(m.who, Who::Name("Bob".into()));
        assert_eq!(
            m.what,
            What::Message {
                typ: 15,
                text: "hi".into()
            }
        );
        // CZSignal: kind 6 is an NPC type id
        let mut b = vec![0u8; 73];
        b[0] = 6;
        b[1..5].copy_from_slice(&77i32.to_le_bytes());
        b[5..9].copy_from_slice(&(-3i32).to_le_bytes());
        let m = parse(OP_CZ_SIGNAL, &b).unwrap();
        assert_eq!((m.who, m.what), (Who::Npc(77), What::Signal(-3)));
        // CZTaskUpdate
        let mut b = vec![0u8; 83];
        b[1] = 2;
        b[2..6].copy_from_slice(&9i32.to_le_bytes());
        b[6..10].copy_from_slice(&1234u32.to_le_bytes());
        b[10..14].copy_from_slice(&5i32.to_le_bytes());
        b[14..18].copy_from_slice(&1i32.to_le_bytes());
        b[18] = 1;
        let m = parse(OP_CZ_TASK_UPDATE, &b).unwrap();
        assert_eq!(m.who, Who::Character(9));
        assert_eq!(
            m.what,
            What::Task {
                sub: 2,
                task: 1234,
                sub_id: 5,
                count: 1,
                enforce_level: true
            }
        );
        // WWMessage {type, message[512], min_status, max_status}
        let mut b = vec![0u8; 518];
        b[0..4].copy_from_slice(&13u32.to_le_bytes());
        put(&mut b, 4, "all");
        b[516] = 10;
        b[517] = 200;
        let m = parse(OP_WW_MESSAGE, &b).unwrap();
        assert_eq!(m.who, Who::Status { min: 10, max: 200 });
        // too short
        assert!(parse(OP_CZ_MESSAGE, &[0u8; 20]).is_none());
        // CZMove names that are numbers are ignored (Strings::IsNumber)
        let mut b = vec![0u8; CZ_MOVE_SIZE];
        put(&mut b, 24 + 64, "12345");
        assert!(parse(OP_CZ_MOVE, &b).is_none());
        put(&mut b, 24 + 64, "bazaar");
        b[8..12].copy_from_slice(&1.5f32.to_le_bytes());
        let m = parse(OP_CZ_MOVE, &b).unwrap();
        assert_eq!(
            m.what,
            What::MoveZone {
                zone: "bazaar".into(),
                pos: [1.5, 0.0, 0.0, 0.0]
            }
        );
    }

    #[test]
    fn the_marquee_packet_is_the_c_struct_and_empty_ones_are_dropped() {
        assert!(marquee_packet(1, 2, 3, 4, 0, "x").is_none());
        assert!(marquee_packet(1, 2, 3, 4, 5, "").is_none());
        let p = marquee_packet(1, 510, 0, 3000, 5000, "hey").unwrap();
        assert_eq!(p.len(), 24 + 4);
        assert_eq!(u32::from_le_bytes(p[4..8].try_into().unwrap()), 10);
        assert_eq!(&p[24..], b"hey\0");
    }

    fn client(s: &mut Server, name: &str, cid: u32, guild: u32, admin: i16) -> u16 {
        let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
        c.client_state = ClientState::Connected;
        c.conn_state = ConnState::ClientConnectFinished;
        c.name = name.as_bytes().to_vec();
        c.character_id = cid;
        c.guild_id = guild;
        c.admin = admin;
        let id = s.entity.add_client(c);
        s.entity.clients.get_mut(&id).unwrap().outbox.clear();
        id
    }

    fn got(s: &Server, id: u16, op: eq_rof2::EmuOp) -> usize {
        s.entity.clients[&id]
            .outbox
            .iter()
            .filter(|(o, _)| *o == op)
            .count()
    }

    #[tokio::test(flavor = "current_thread")]
    async fn targets_are_found_by_character_group_guild_name_and_status() {
        let (mut s, _) = crate::itest::server(0, crate::itest::dead_db(), vec![]);
        let a = client(&mut s, "Alice", 101, 7, 0);
        let b = client(&mut s, "Bob", 102, 7, 80);
        let c = client(&mut s, "Cy", 103, crate::client::GUILD_NONE, 0);
        let mut g = crate::groups::Group::new(5, "Alice".into());
        g.add_member("Alice".into(), 101, false);
        g.add_member("Cy".into(), 103, false);
        s.groups.groups.insert(5, g);
        assert_eq!(s.cz_clients(&Who::Character(102)), vec![b]);
        assert_eq!(s.cz_clients(&Who::Group(5)), vec![a, c]);
        assert_eq!(s.cz_clients(&Who::Guild(7)), vec![a, b]);
        assert_eq!(s.cz_clients(&Who::Name("Cy".into())), vec![c]);
        assert_eq!(s.cz_clients(&Who::Status { min: 0, max: 0 }), vec![a, b, c]);
        assert_eq!(s.cz_clients(&Who::Status { min: 50, max: 100 }), vec![b]);
        assert!(s.cz_clients(&Who::Group(99)).is_empty());

        // a CZMessage to the guild, a WW marquee to status 50+, a signal and an entity variable
        s.world_cz_ww(OP_CZ_MESSAGE, &cz_message(3, 7, 15, "guild news", ""))
            .await;
        assert_eq!(got(&s, a, eq_rof2::ops::OP_SpecialMesg), 1);
        assert_eq!(got(&s, b, eq_rof2::ops::OP_SpecialMesg), 1);
        assert_eq!(got(&s, c, eq_rof2::ops::OP_SpecialMesg), 0);
        let mut m = vec![0u8; 534];
        m[16..20].copy_from_slice(&5000u32.to_le_bytes());
        put(&mut m, 20, "boom");
        m[532] = 50;
        m[533] = 100;
        s.world_cz_ww(OP_WW_MARQUEE, &m).await;
        assert_eq!(got(&s, b, OP_Marquee), 1);
        assert_eq!(got(&s, a, OP_Marquee), 0);
        let mut v = vec![0u8; 581];
        v[0] = 0;
        v[1..5].copy_from_slice(&103i32.to_le_bytes());
        put(&mut v, 5, "flag");
        put(&mut v, 261, "on");
        s.world_cz_ww(OP_CZ_SET_ENTITY_VARIABLE, &v).await;
        assert_eq!(s.quest_prox.npc_vars[&(c, "flag".to_string())], "on");
        let _ = Arc::new(0);
    }

    #[test]
    fn what_the_lua_senders_encode_parses_back_the_same() {
        let msgs = vec![
            Msg {
                who: Who::Name("Bob".into()),
                what: What::Message {
                    typ: 15,
                    text: "hi".into(),
                },
            },
            Msg {
                who: Who::Group(5),
                what: What::Signal(-2),
            },
            Msg {
                who: Who::Npc(77),
                what: What::Signal(9),
            },
            Msg {
                who: Who::Guild(3),
                what: What::EntityVariable {
                    name: "a".into(),
                    value: "b".into(),
                },
            },
            Msg {
                who: Who::Raid(4),
                what: What::Spell {
                    cast: false,
                    spell_id: 55,
                },
            },
            Msg {
                who: Who::Expedition(8),
                what: What::Task {
                    sub: 3,
                    task: 1000,
                    sub_id: -1,
                    count: 1,
                    enforce_level: false,
                },
            },
            Msg {
                who: Who::Character(9),
                what: What::Dialogue("{y}hi~".into()),
            },
            Msg {
                who: Who::Character(9),
                what: What::Marquee {
                    typ: 1,
                    priority: 2,
                    fade_in: 3,
                    fade_out: 4,
                    duration: 5,
                    text: "m".into(),
                },
            },
            Msg {
                who: Who::Name("Cy".into()),
                what: What::MoveZone {
                    zone: "bazaar".into(),
                    pos: [1.0, 2.0, 3.0, 4.0],
                },
            },
            Msg {
                who: Who::Character(2),
                what: What::MoveInstance {
                    instance_id: 12,
                    pos: [0.0; 4],
                },
            },
            Msg {
                who: Who::Status { min: 10, max: 80 },
                what: What::Message {
                    typ: 1,
                    text: "ww".into(),
                },
            },
            Msg {
                who: Who::Status { min: 0, max: 0 },
                what: What::Dialogue("d".into()),
            },
            Msg {
                who: Who::Status { min: 1, max: 2 },
                what: What::Spell {
                    cast: true,
                    spell_id: 7,
                },
            },
            Msg {
                who: Who::Status { min: 1, max: 2 },
                what: What::Task {
                    sub: 1,
                    task: 5,
                    sub_id: 2,
                    count: 3,
                    enforce_level: false,
                },
            },
            Msg {
                who: Who::AllNpcs,
                what: What::Signal(6),
            },
            Msg {
                who: Who::AllNpcs,
                what: What::EntityVariable {
                    name: "n".into(),
                    value: "v".into(),
                },
            },
            Msg {
                who: Who::Status { min: 5, max: 6 },
                what: What::MoveZone {
                    zone: "qeynos".into(),
                    pos: [0.0; 4],
                },
            },
        ];
        for m in msgs {
            let (op, b) = encode(&m).unwrap();
            assert_eq!(parse(op, &b), Some(m.clone()), "{m:?}");
        }
    }

    #[tokio::test(flavor = "current_thread")]
    async fn a_dialogue_window_reaches_a_client_with_its_popup() {
        let (mut s, _) = crate::itest::server(0, crate::itest::dead_db(), vec![]);
        let a = client(&mut s, "Alice", 101, 7, 0);
        s.entity.clients.get_mut(&a).unwrap().data_loaded = true;
        let m = Msg {
            who: Who::Character(101),
            what: What::Dialogue("Hello [there] [friend]".into()),
        };
        let (op, b) = encode(&m).unwrap();
        s.world_cz_ww(op, &b).await;
        let out = &s.entity.clients[&a].outbox;
        assert!(
            out.iter()
                .any(|(o, _)| *o == eq_rof2::ops::OP_OnLevelMessage)
        );
        assert_eq!(
            got(&s, a, eq_rof2::ops::OP_SpecialMesg),
            2,
            "the choice lines"
        );
        assert_eq!(
            s.quest_prox.npc_vars[&(a, "diawind_npc_response_one".to_string())],
            "there"
        );
    }

    /// a cross zone move to a zone name or an instance that does not exist does nothing (the zone id 0 would
    /// otherwise mean "this zone"), and a spell id above 65535 is not the spell of its low 16 bits
    #[tokio::test(flavor = "current_thread")]
    async fn unknown_zones_instances_and_wide_spell_ids_are_refused() {
        let (mut s, _) = crate::itest::server(0, crate::itest::dead_db(), vec![]);
        let a = client(&mut s, "Alice", 101, 0, 0);
        s.entity.clients.get_mut(&a).unwrap().data_loaded = true;
        for what in [
            What::MoveZone {
                zone: "nowhere".into(),
                pos: [0.0; 4],
            },
            What::MoveInstance {
                instance_id: 4242,
                pos: [0.0; 4],
            },
            What::Spell {
                cast: true,
                spell_id: 65536 + 7,
            },
        ] {
            let m = Msg {
                who: Who::Character(101),
                what,
            };
            s.apply_cz(m).await;
        }
        assert!(
            s.entity.clients[&a].outbox.is_empty(),
            "nothing was sent: {:?}",
            s.entity.clients[&a]
                .outbox
                .iter()
                .map(|(o, _)| *o)
                .collect::<Vec<_>>()
        );
    }

    /// Mob::ApplySpellBuff is SpellOnTarget on that one mob: a group spell stays on the listed one.
    #[tokio::test]
    async fn a_cross_zone_group_buff_lands_only_on_the_listed_member() {
        let (mut s, _) = crate::itest::server(
            0,
            crate::itest::dead_db(),
            vec![crate::itest::test_zone_row()],
        );
        s.zone = Some(crate::zone::Zone::new(
            &s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0,
        ));
        let a = client(&mut s, "Ann", 101, 0, 0);
        let b = client(&mut s, "Bob", 102, 0, 0);
        for id in [a, b] {
            let c = s.entity.clients.get_mut(&id).unwrap();
            (c.data_loaded, c.level, c.class_) = (true, 10, 2);
        }
        let mut g = crate::groups::Group::new(1, "Ann".into());
        g.add_member("Ann".into(), 1, false);
        g.add_member("Bob".into(), 2, false);
        s.groups.groups.insert(1, g);
        let mut sp = crate::spell_data::SpellData::from_row(Default::default(), 700);
        sp.formula.target_type = crate::spell_targets::st::GROUP;
        sp.formula.buff_duration = 10;
        sp.formula.buff_duration_formula = 3;
        sp.short_buff = false;
        sp.formula.detrimental = false;
        sp.formula.effect_id = [254; 12];
        sp.formula.classes = [1; 16];
        s.spells.insert_for_test(sp);

        s.cz_spell(vec![a], true, 700).await;
        let has = |s: &mut Server, id| {
            s.buffs_mut(id)
                .is_some_and(|x| x.slots.iter().flatten().any(|x| x.row.spell_id == 700))
        };
        assert!(has(&mut s, a));
        assert!(!has(&mut s, b));
    }

    /// worldserver.cpp:2583-2660: a character's cross-zone spell reaches its bots and mercenary only
    /// with Zone:AllowCrossZoneSpellsOnBots / OnMercs, and their pets and its own only with OnPets;
    /// a group's (worldserver.cpp:2643-2650) its bot members. Before, bots and mercenaries were never
    /// reached.
    #[tokio::test]
    async fn cross_zone_spells_reach_bots_and_mercs_by_their_rules() {
        let (mut s, bot, npc, owner) = crate::bot::spells::casting::tests::world().await;
        {
            let b = s
                .entity
                .npcs
                .get_mut(&bot)
                .unwrap()
                .bot
                .as_deref_mut()
                .unwrap();
            b.owner = Some(owner);
        }
        let merc = npc;
        s.entity.npcs.get_mut(&merc).unwrap().merc = Some(Box::new(crate::merc::MercState {
            owner,
            ..Default::default()
        }));
        let cid = s.entity.clients[&owner].character_id;
        let targets = |s: &mut Server, on_bots: bool, on_mercs: bool| {
            s.rules
                .set("Zone:AllowCrossZoneSpellsOnBots", &on_bots.to_string());
            s.rules
                .set("Zone:AllowCrossZoneSpellsOnMercs", &on_mercs.to_string());
            s.cz_spell_targets(&Who::Character(cid))
        };
        assert_eq!(targets(&mut s, false, false), [owner]);
        assert_eq!(targets(&mut s, true, false), [owner, bot]);
        assert_eq!(targets(&mut s, false, true), [owner, merc]);

        let mut g = crate::groups::Group::new(7, "Owner".into());
        g.add_member(
            String::from_utf8_lossy(&s.entity.npcs[&bot].name).into_owned(),
            0,
            false,
        );
        s.groups.groups.insert(7, g);
        s.rules.set("Zone:AllowCrossZoneSpellsOnBots", "false");
        assert_eq!(s.cz_spell_targets(&Who::Group(7)), [0u16; 0]);
        s.rules.set("Zone:AllowCrossZoneSpellsOnBots", "true");
        assert_eq!(s.cz_spell_targets(&Who::Group(7)), [bot]);

        // worldserver.cpp:2683: a raid's members likewise
        let mut r = crate::raids::Raid::new(9, "Owner");
        r.members.push(crate::raids::RaidMember {
            name: String::from_utf8_lossy(&s.entity.npcs[&bot].name).into_owned(),
            ..Default::default()
        });
        s.raids.raids.insert(9, r);
        assert_eq!(s.cz_spell_targets(&Who::Raid(9)), [bot]);

        // the owner's pet and the bot's, only with OnPets
        let mut pet_of = |owner: u16| {
            let mut n = crate::npc::Npc::new(Default::default(), 0, [0.0; 4], None);
            n.pet = Some(crate::pets::PetState::new(owner, vec![], 2, 0, 0));
            s.add_npc(n)
        };
        let (mine, bots_pet) = (pet_of(owner), pet_of(bot));
        for (on, want) in [
            (false, vec![owner, bot, merc]),
            (true, vec![owner, bot, merc, mine, bots_pet]),
        ] {
            s.rules
                .set("Zone:AllowCrossZoneSpellsOnPets", &on.to_string());
            assert_eq!(s.cz_spell_targets(&Who::Character(cid)), want, "pets {on}");
        }
    }
}
