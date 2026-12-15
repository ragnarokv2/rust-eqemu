//! What a player types and clicks (status 0, two players, NPCs of every con colour and of several factions): the chat
//! channels, `/emote`, `/random`, `/consider`, `/target`, `/assist`, `/surname`, `/afk`, `/anon`, `/role`, `/lfg`,
//! `/inspect`, `/sit`. A text with a leading `/` in an `L` line is one of the verbs of `act`; adding one is adding a
//! line to `PLAYER` (and a `match` arm here when the verb is new).

use super::{L, T, by, by_on, g, on};
use crate::diff_social::Ctx;
use eq_bot::wire::channel_message_out;
use eq_rof2::ops;

/// (name, level): ten NPCs from far below a level 30 character to far above.
pub const CON_NPCS: &[(&str, u32)] = &[
    ("Gmcona", 1),
    ("Gmconb", 12),
    ("Gmconc", 18),
    ("Gmcond", 22),
    ("Gmcone", 25),
    ("Gmconf", 28),
    ("Gmcong", 30),
    ("Gmconh", 32),
    ("Gmconi", 34),
    ("Gmconj", 40),
];

/// (name, primary faction): the standings of `STANDING` run from ally to scowls.
pub const FACTION_NPCS: &[(&str, u32)] = &[
    ("Gmfaca", 262),
    ("Gmfacb", 291),
    ("Gmfacc", 217),
    ("Gmfacd", 221),
    ("Gmface", 223),
    ("Gmfacf", 230),
    ("Gmfacg", 236),
    ("Gmfach", 254),
    ("Gmfaci", 265),
    ("Gmfacj", 320),
];

/// The character's standing with each primary faction (none for 223: no row at all; 320 is past the top of the scale).
const STANDING: &[(u32, Option<i32>)] = &[
    (262, Some(1100)),
    (291, Some(800)),
    (217, Some(600)),
    (221, Some(200)),
    (223, None),
    (230, Some(-150)),
    (236, Some(-600)),
    (254, Some(-800)),
    (265, Some(-1100)),
    (320, Some(1900)),
];

pub fn seed_faction(p: &str, name: &str, _i: usize) -> Vec<String> {
    STANDING
        .iter()
        .filter_map(|(f, v)| v.map(|v| (f, v)))
        .map(|(f, v)| {
            format!(
                "REPLACE INTO {p}faction_values (char_id, faction_id, current_value, temp) \
                 SELECT id, {f}, {v}, 0 FROM {p}character_data WHERE name = '{name}'"
            )
        })
        .collect()
}

/// A roll differs between the stacks; one between equal bounds is a fact and stays compared.
fn blank_roll(b: &mut [u8]) {
    if b.len() >= 12 && b[0..4] != b[4..8] {
        b[8..12].fill(0);
    }
}

/// "You have been rate limited, you can send more messages in N seconds.": N is the chat limiter's clock, which each stack
/// started at its own second.
fn blank_rate_limit_seconds(b: &mut [u8]) {
    let needle = b"send more messages in ";
    if let Some(at) = b.windows(needle.len()).position(|w| w == needle) {
        for x in b[at + needle.len()..]
            .iter_mut()
            .take_while(|x| x.is_ascii_digit())
        {
            *x = b'0';
        }
    }
}

pub fn masks() -> Vec<eq_bot::diff::Mask> {
    vec![
        eq_bot::diff::Mask {
            op: "OP_RandomReply",
            from: 0,
            len: 0,
            after_name: false,
            custom: Some(blank_roll),
            why: "a roll: the result of /random between two different bounds",
        },
        eq_bot::diff::Mask {
            op: "OP_SpecialMesg",
            from: 0,
            len: 0,
            after_name: false,
            custom: Some(blank_rate_limit_seconds),
            why: "the seconds left of the chat rate limit, on each stack's own clock",
        },
    ]
}

/// What the player types, in order. Bot 0 is the typist unless the line says `by(1, ..)`.
pub const PLAYER: &[L] = &[
    // the channels
    g("/say hello there"),
    by(1, "/say hello back"),
    g("/say"),
    g("/shout shouting for nobody"),
    by(1, "/shout shouting back"),
    g("/ooc out of character"),
    g("/auction selling stuff"),
    g("/group nobody listens"),
    g("/guild no guild"),
    g("/tell {b1} psst"),
    by(1, "/tell {b1} psst back"),
    g("/tell Nobodyhere hello"),
    g("/tell {b1}"),
    g("/chan 9 an unknown channel"),
    g("/say #notacommand"),
    g(
        "/say a message with a very long tail 0123456789 0123456789 0123456789 0123456789 0123456789 0123456789 0123456789 0123456789 0123456789 0123456789 0123456789 0123456789",
    ),
    // /emote, /random
    g("/emote waves hello"),
    g("/emote"),
    g("/random"),
    g("/random 5 5"),
    g("/random 1 100"),
    g("/random 10 5"),
    g("/random 0 0"),
    g("/random 1 4000000000"),
    // /target
    g("/target Gmconb"),
    g("/target Gmdummy"),
    g("/target nobody"),
    g("/target self"),
    g("/target other"),
    g("/target none"),
    // /consider: every colour, every faction, and what is no mob
    on(T::Npc("Gmcona"), "/consider"),
    on(T::Npc("Gmconb"), "/consider"),
    on(T::Npc("Gmconc"), "/consider"),
    on(T::Npc("Gmcond"), "/consider"),
    on(T::Npc("Gmcone"), "/consider"),
    on(T::Npc("Gmconf"), "/consider"),
    on(T::Npc("Gmcong"), "/consider"),
    on(T::Npc("Gmconh"), "/consider"),
    on(T::Npc("Gmconi"), "/consider"),
    on(T::Npc("Gmconj"), "/consider"),
    on(T::Npc("Gmfaca"), "/consider"),
    on(T::Npc("Gmfacb"), "/consider"),
    on(T::Npc("Gmfacc"), "/consider"),
    on(T::Npc("Gmfacd"), "/consider"),
    on(T::Npc("Gmface"), "/consider"),
    on(T::Npc("Gmfacf"), "/consider"),
    on(T::Npc("Gmfacg"), "/consider"),
    on(T::Npc("Gmfach"), "/consider"),
    on(T::Npc("Gmfaci"), "/consider"),
    on(T::Npc("Gmfacj"), "/consider"),
    on(T::Npc("Gmdummy"), "/consider"),
    on(T::Other, "/consider"),
    g("/consider self"),
    on(T::None, "/consider"),
    g("/consider 60000"),
    // /assist: a target with no target, a target that targets something, a player that targets
    by_on(1, T::Npc("Gmdummy"), "/target Gmdummy"),
    on(T::Other, "/assist"),
    on(T::Npc("Gmcona"), "/assist"),
    on(T::None, "/assist"),
    // /surname (level 30: allowed; a second one is refused for seven days)
    g("/surname Smith"),
    g("/surname Jones"),
    by(1, "/surname x1"),
    by(1, "/surname Thisisaverylongsurnameforsure"),
    by(1, "/surname"),
    by(1, "/surname Brown"),
    // /afk /anon /role /lfg /sit /stand
    g("/afk 1"),
    g("/afk 0"),
    g("/anon 1"),
    g("/anon 0"),
    g("/role 2"),
    g("/anon 0"),
    g("/anon 9"),
    g("/lfg 1"),
    g("/lfg 0"),
    g("/sit"),
    g("/stand"),
    g("/sit"),
    g("/sit"),
    g("/stand"),
    // /inspect
    on(T::Other, "/inspect"),
    by_on(1, T::Other, "/inspect"),
    on(T::Npc("Gmdummy"), "/inspect"),
    on(T::None, "/inspect"),
    g("/inspect 60000"),
    // what a target who moved away would hear, and a command typed as a player (status 0)
    g("#help"),
    g("#hp"),
    g("#gm on"),
    g("#kill"),
    g("#zone qeynos"),
    g("#corpsefix"),
    g("#serverrules"),
];

pub const KNOWN: &[(&str, &str)] = &[];

/// A client action. `rest` is the text after the `/`: the verb, then its arguments.
pub async fn act(c: &mut Ctx, who: usize, rest: &str) {
    let (verb, args) = rest.split_once(' ').unwrap_or((rest, ""));
    let b = &c.bots[who];
    let me = u32::from(c.id(who));
    let target = b.with_model(|m| m.target).map_or(0, u32::from);
    let named = |n: &str| -> u32 {
        match n {
            "self" => me,
            "other" => u32::from(c.id(1 - who)),
            "none" => 0,
            n => n
                .parse()
                .ok()
                .or_else(|| c.npc_id(who, n).map(u32::from))
                .unwrap_or(65000),
        }
    };
    match verb {
        "say" => b.say(args),
        "shout" => b.shout(args),
        "ooc" => b.ooc(args),
        "auction" => b.send_raw(ops::OP_ChannelMessage, channel_message_out(4, "", args)),
        "group" => b.send_raw(ops::OP_ChannelMessage, channel_message_out(2, "", args)),
        "guild" => b.send_raw(ops::OP_ChannelMessage, channel_message_out(0, "", args)),
        "chan" => {
            let (n, text) = args.split_once(' ').unwrap_or((args, ""));
            b.send_raw(
                ops::OP_ChannelMessage,
                channel_message_out(n.parse().unwrap_or(0), "", text),
            );
        }
        "tell" => {
            let (to, text) = args.split_once(' ').unwrap_or((args, ""));
            b.tell(to, text);
        }
        // RoF2's /emote: a type, then the message as a string (the server decodes it into an Emote_Struct)
        "emote" => {
            let mut body = vec![0u8; 4];
            body.extend(args.as_bytes());
            body.push(0);
            b.send_raw(ops::OP_Emote, body);
        }
        // RandomReq_Struct: low, high
        "random" => {
            let mut n = args.split(' ').filter_map(|x| x.parse::<u32>().ok());
            let (lo, hi) = (n.next().unwrap_or(0), n.next().unwrap_or(0));
            let mut body = lo.to_le_bytes().to_vec();
            body.extend(hi.to_le_bytes());
            b.send_raw(ops::OP_RandomReq, body);
        }
        // Consider_Struct: the player, the target, then what the zone fills
        "consider" => {
            let id = if args.is_empty() { target } else { named(args) };
            let mut body = me.to_le_bytes().to_vec();
            body.extend(id.to_le_bytes());
            body.extend([0u8; 20]);
            b.send_raw(ops::OP_Consider, body);
        }
        // ClientTarget_Struct: the new target's id (what /target <name> sends)
        "target" => b.send_raw(ops::OP_TargetCommand, named(args).to_le_bytes().to_vec()),
        // EntityId_Struct: the one to assist (the client's current target)
        "assist" => b.send_raw(ops::OP_Assist, target.to_le_bytes().to_vec()),
        // Surname_Struct: name[64], 4 bytes, lastname[32]
        "surname" => {
            let mut body = vec![0u8; 100];
            let n = c.names[who].clone();
            body[..n.len()].copy_from_slice(n.as_bytes());
            body[68..68 + args.len().min(31)]
                .copy_from_slice(&args.as_bytes()[..args.len().min(31)]);
            c.bots[who].send_raw(ops::OP_Surname, body);
        }
        // SpawnAppearance_Struct: spawn id u16, type u16, parameter u32 (AFK 24, anonymous 21, animation 14)
        "afk" => appearance(c, who, 24, args.parse().unwrap_or(0)),
        "anon" => appearance(c, who, 21, args.parse().unwrap_or(0)),
        "role" => appearance(c, who, 21, args.parse().unwrap_or(2)),
        "sit" => appearance(c, who, 14, 110),
        "stand" => appearance(c, who, 14, 100),
        // LFG_Struct (80 bytes): value at 4, from and to level at 8 and 12, the comment at 16
        "lfg" => {
            let mut body = vec![0u8; 80];
            body[4] = args.parse().unwrap_or(0);
            body[8..12].copy_from_slice(&25u32.to_le_bytes());
            body[12..16].copy_from_slice(&35u32.to_le_bytes());
            body[16..24].copy_from_slice(b"looking\0");
            b.send_raw(ops::OP_LFGCommand, body);
        }
        // Inspect_Struct: the target, the inspector
        "inspect" => {
            let id = if args.is_empty() { target } else { named(args) };
            let mut body = id.to_le_bytes().to_vec();
            body.extend(me.to_le_bytes());
            b.send_raw(ops::OP_InspectRequest, body);
        }
        v => eprintln!("diff_gm: no verb /{v}"),
    }
}

fn appearance(c: &Ctx, who: usize, ty: u16, value: u32) {
    let mut body = c.id(who).to_le_bytes().to_vec();
    body.extend(ty.to_le_bytes());
    body.extend(value.to_le_bytes());
    c.bots[who].send_raw(ops::OP_SpawnAppearance, body);
}
