//! Character creation: every valid combination of `char_create_combinations` (world packets and the rows written),
//! some that must be refused, and (`sprofile`) the first zone-in of a sample of the new characters.

use std::time::Duration;

use eq_bot::net::Capture;
use eq_bot::{Bot, CharSpec};
use eq_rof2::ops;
use mysql_async::prelude::Queryable;

use super::{Ctx, Obs, all_rows, mark, since};

/// One row of `char_create_combinations` with its stat allocation.
#[derive(Clone, Debug)]
pub struct Combo {
    pub race: u32,
    pub class: u32,
    pub deity: u32,
    pub zone: u32,
    pub base: [u32; 7],
    /// the points a player may add to the stats
    pub points: u32,
}

/// Every combination the server's tables allow, in a fixed order.
pub async fn combos(ctx: &Ctx) -> Vec<Combo> {
    let mut c = ctx.pool.get_conn().await.unwrap();
    #[allow(clippy::type_complexity)]
    let rows: Vec<(u32, u32, u32, u32, u32, u32, u32, u32, u32, u32, u32, u32)> = c
        .query(
            "SELECT c.race, c.class, c.deity, c.start_zone, a.base_str, a.base_dex, a.base_agi, a.base_sta, \
             a.base_int, a.base_wis, a.base_cha, a.alloc_str + a.alloc_sta + a.alloc_dex + a.alloc_agi + a.alloc_int + a.alloc_wis + a.alloc_cha \
             FROM char_create_combinations c JOIN char_create_point_allocations a ON a.id = c.allocation_id \
             ORDER BY c.race, c.class, c.deity, c.start_zone",
        )
        .await
        .unwrap();
    rows.into_iter()
        .map(|r| Combo {
            race: r.0,
            class: r.1,
            deity: r.2,
            zone: r.3,
            base: [r.4, r.5, r.6, r.7, r.8, r.9, r.10],
            points: r.11,
        })
        .collect()
}

/// A name the world accepts: letters only, an upper case first letter, 4 to 15 characters; consonant and vowel pairs
/// so that no word of the name filter is spelled by accident (a refused name is a line of the report like any other).
pub fn name_of(i: usize) -> String {
    const C: &[u8] = b"bdfgklmnprstvz";
    const V: &[u8] = b"aeiou";
    let mut n = String::new();
    let mut k = i;
    for _ in 0..3 {
        let s = k % (C.len() * V.len());
        k /= C.len() * V.len();
        n.push(C[s / V.len()] as char);
        n.push(V[s % V.len()] as char);
    }
    let mut cs = n.chars();
    cs.next().unwrap().to_ascii_uppercase().to_string() + cs.as_str()
}

/// The stats of the creation packet: the base stats, plus every point the player may add on one stat (the stat is
/// picked by `i`: some characters keep the base stats, the others put it all on one).
pub fn stats_of(c: &Combo, i: usize) -> [u32; 7] {
    let mut s = c.base;
    if !i.is_multiple_of(4) {
        s[i % 7] += c.points;
    }
    s
}

pub fn spec(name: &str, c: &Combo, gender: u32, stats: [u32; 7]) -> CharSpec {
    CharSpec {
        name: name.into(),
        race: c.race,
        class: c.class,
        deity: c.deity,
        start_zone: c.zone,
        gender,
        stats,
    }
}

/// OP_ApproveName then OP_CharacterCreate; Ok(true) when the new character list came, Ok(false) when the server
/// refused (OP_ApproveName with 0), without the bot's 30 second wait for a list that does not come.
async fn try_create(bot: &mut Bot, s: &CharSpec) -> Result<bool, String> {
    let mut na = vec![0u8; 72];
    let n = s.name.len().min(63);
    na[..n].copy_from_slice(&s.name.as_bytes()[..n]);
    na[64..68].copy_from_slice(&s.race.to_le_bytes());
    na[68..72].copy_from_slice(&s.class.to_le_bytes());
    bot.world_send(ops::OP_ApproveName, &na)
        .map_err(|e| e.to_string())?;
    let r = bot
        .world_expect(ops::OP_ApproveName, Duration::from_secs(10))
        .await
        .map_err(|e| format!("approve: {e}"))?;
    if r != [1] {
        return Ok(false);
    }
    let mut cc: eq_rof2::structs::rof2::CharCreate_Struct = eq_rof2::pod::zeroed();
    (cc.gender, cc.race, cc.class_, cc.deity, cc.start_zone) =
        (s.gender, s.race, s.class, s.deity, s.start_zone);
    (cc.STR, cc.DEX, cc.AGI, cc.STA, cc.INT, cc.WIS, cc.CHA) = (
        s.stats[0], s.stats[1], s.stats[2], s.stats[3], s.stats[4], s.stats[5], s.stats[6],
    );
    bot.world_send(ops::OP_CharacterCreate, eq_rof2::pod::bytes(&cc))
        .map_err(|e| e.to_string())?;
    // the server answers a refusal with OP_ApproveName 0 and nothing else: a list that comes later than 3 s is no answer
    Ok(bot
        .world_expect(ops::OP_SendCharInfo, Duration::from_secs(3))
        .await
        .is_ok())
}

/// Log in on `account` (made by the loginserver on first use).
async fn account(ctx: &Ctx, account: &str) -> (Bot, Capture) {
    let (cfg, cap) = ctx.capturing();
    let mut bot = Bot::connect(cfg).await.expect("diff_stats: connect");
    bot.login(account, "botpass")
        .await
        .expect("diff_stats: login");
    (bot, cap)
}

/// The characters of one account the world lets a client keep.
const PER_ACCOUNT: usize = 8;

/// Create `list` (name, spec) on as many accounts as it takes; one observation per attempt with the packets of the
/// world session it made.
async fn create_all(ctx: &Ctx, tag: &str, list: &[(String, CharSpec)], obs: &mut Vec<Obs>) {
    for (n, chunk) in list.chunks(PER_ACCOUNT).enumerate() {
        let (mut bot, cap) = account(ctx, &format!("{tag}{n:03}")).await;
        for (label, s) in chunk {
            let from = mark(&cap);
            let r = try_create(&mut bot, s).await;
            obs.push(Obs {
                label: label.clone(),
                entries: since(&cap, from, "world"),
                notes: vec![format!("created: {r:?}")],
            });
        }
    }
}

/// The valid ones, then the refused ones; `sprofile` enters the world with a sample of the new characters.
pub async fn play(kind: &str, ctx: &Ctx) -> Vec<Obs> {
    let all = combos(ctx).await;
    eprintln!("diff_stats {kind}: {} combinations", all.len());
    let mut obs = vec![];
    // which characters: all of them for `screate`, a sample for `sprofile` (it zones in with each)
    let picked: Vec<(usize, &Combo)> = all
        .iter()
        .enumerate()
        .filter(|(i, c)| kind == "screate" || sample(&all, *i, c))
        .take(super::limit())
        .collect();
    let list: Vec<(String, CharSpec)> = picked
        .iter()
        .map(|(i, c)| {
            let name = name_of(*i);
            (
                format!(
                    "create {name} race {} class {} deity {} zone {}",
                    c.race, c.class, c.deity, c.zone
                ),
                // the gender follows the index too: both are valid
                spec(&name, c, (*i as u32 / 2) % 2, stats_of(c, *i)),
            )
        })
        .collect();
    create_all(ctx, "stat", &list, &mut obs).await;
    if kind == "sprofile" {
        for (j, (label, s)) in list.iter().enumerate() {
            obs.extend(zone_in(ctx, j / PER_ACCOUNT, picked[j].1, s, label).await);
        }
    } else {
        refused(ctx, &all, &mut obs).await;
        odd(ctx, &all, &mut obs).await;
    }
    // what the world wrote for every character it made (`sprofile` compares the rows after the camp instead)
    if kind == "screate" {
        for (_, s) in &list {
            obs.push(Obs {
                label: format!("rows {}", s.name),
                entries: vec![],
                notes: all_rows(ctx, &s.name).await,
            });
        }
    }
    obs
}

/// The sample of `sprofile`: one character per class (the first combination of the class that no earlier pick has
/// the race of), one per race, and one per deity of the first human warrior and human cleric.
fn sample(all: &[Combo], i: usize, c: &Combo) -> bool {
    if std::env::var("EQBOT_STATS_ALL").is_ok() {
        return true;
    }
    let first = |f: &dyn Fn(&Combo) -> bool| all.iter().position(f) == Some(i);
    first(&|x| x.class == c.class)
        || first(&|x| x.race == c.race)
        || first(&|x| {
            x.race == c.race
                && x.class == c.class
                && x.deity == c.deity
                && c.race == 1
                && c.class <= 2
        })
        || first(&|x| x.zone == c.zone)
}

/// Combinations and names the world must refuse, each with its own account's world session.
async fn refused(ctx: &Ctx, all: &[Combo], obs: &mut Vec<Obs>) {
    let base = all
        .iter()
        .find(|c| c.race == 1 && c.class == 1)
        .expect("a human warrior")
        .clone();
    let mut cases: Vec<(String, CharSpec)> = vec![];
    let mut add = |what: &str, name: &str, f: &dyn Fn(&mut CharSpec)| {
        let mut s = spec(name, &base, 0, base.base);
        f(&mut s);
        cases.push((format!("refused {what}"), s));
    };
    add("a stat over the allocation", "Rfstatover", &|s| {
        s.stats[0] += base.points + 1
    });
    add("a stat under the base", "Rfstatunder", &|s| s.stats[1] -= 1);
    add("points spread over the maximum", "Rfspread", &|s| {
        s.stats[0] += base.points;
        s.stats[1] += 1;
    });
    add("a deity the race and class lack", "Rfdeity", &|s| {
        s.deity = 999
    });
    add("a start zone the combination lacks", "Rfzone", &|s| {
        s.start_zone = 1_000
    });
    add("a class the race lacks", "Rfclass", &|s| {
        s.race = 10; // ogre
        s.class = 13; // magician
    });
    add("a name with a capital in it", "RfCapital", &|_| {});
    add("a name that starts lower case", "rflower", &|_| {});
    add("a name of three letters", "Rfa", &|_| {});
    add("a name of sixteen letters", "Rfabcdefghijklmn", &|_| {});
    add("a name with a space", "Rf name", &|_| {});
    add("a name on the filter list", "Fuck", &|_| {});
    add("a gender of 2", "Rfgender", &|s| s.gender = 2);
    for (n, (label, s)) in cases.iter().enumerate() {
        let (mut bot, cap) = account(ctx, &format!("refuse{n:03}")).await;
        let from = mark(&cap);
        let r = try_create(&mut bot, s).await;
        obs.push(Obs {
            label: label.clone(),
            entries: since(&cap, from, "world"),
            notes: vec![format!("created: {r:?}")],
        });
    }
    // the same name twice: the second is refused
    let (mut bot, cap) = account(ctx, "dup000").await;
    for (n, s) in [
        spec("Rfdup", &base, 0, base.base),
        spec("Rfdup", &base, 0, base.base),
    ]
    .iter()
    .enumerate()
    {
        let from = mark(&cap);
        let r = try_create(&mut bot, s).await;
        obs.push(Obs {
            label: format!("refused the same name again, try {n}"),
            entries: since(&cap, from, "world"),
            notes: vec![format!("created: {r:?}")],
        });
    }
}

/// Requests no client sends but a forged one: each on an account of its own, what world answers and whether it
/// ends the session.
async fn odd(ctx: &Ctx, all: &[Combo], obs: &mut Vec<Obs>) {
    let base = all
        .iter()
        .find(|c| c.race == 1 && c.class == 1)
        .expect("a human warrior")
        .clone();
    let name = |what: &str| format!("odd {what}");
    let approve = |n: &str, race: u32, class: u32| {
        let mut na = vec![0u8; 72];
        na[..n.len()].copy_from_slice(n.as_bytes());
        na[64..68].copy_from_slice(&race.to_le_bytes());
        na[68..72].copy_from_slice(&class.to_le_bytes());
        na
    };
    let create = |c: &Combo| {
        let mut cc: eq_rof2::structs::rof2::CharCreate_Struct = eq_rof2::pod::zeroed();
        (cc.gender, cc.race, cc.class_, cc.deity, cc.start_zone) =
            (0, c.race, c.class, c.deity, c.zone);
        (cc.STR, cc.DEX, cc.AGI, cc.STA, cc.INT, cc.WIS, cc.CHA) = (
            c.base[0], c.base[1], c.base[2], c.base[3], c.base[4], c.base[5], c.base[6],
        );
        eq_rof2::pod::bytes(&cc).to_vec()
    };
    // (what, packets to send in order: (op, body))
    type Sends = Vec<(eq_rof2::EmuOp, Vec<u8>)>;
    let cases: Vec<(&str, Sends)> = vec![
        (
            "a create without an approved name",
            vec![(ops::OP_CharacterCreate, create(&base))],
        ),
        (
            "an approval of a race that is not a player race",
            vec![(ops::OP_ApproveName, approve("Oddrace", 15, 1))],
        ),
        (
            "an approval of class 0",
            vec![(ops::OP_ApproveName, approve("Oddclassz", 1, 0))],
        ),
        (
            "an approval of class 17",
            vec![(ops::OP_ApproveName, approve("Oddclassx", 1, 17))],
        ),
        (
            "a create of the wrong size",
            vec![
                (ops::OP_ApproveName, approve("Oddsize", 1, 1)),
                (ops::OP_CharacterCreate, create(&base)[..40].to_vec()),
            ],
        ),
        (
            "a create after the approval of another race",
            vec![
                (ops::OP_ApproveName, approve("Oddother", 2, 1)),
                (ops::OP_CharacterCreate, create(&base)),
            ],
        ),
    ];
    for (n, (what, sends)) in cases.iter().enumerate() {
        let (mut bot, cap) = account(ctx, &format!("odd{n:03}")).await;
        let from = mark(&cap);
        for (op, body) in sends {
            let _ = bot.world_send(*op, body);
            eq_bot::time::sleep(Duration::from_millis(400)).await;
        }
        let closed = bot.world_closed(Duration::from_secs(2)).await;
        obs.push(Obs {
            label: name(what),
            entries: since(&cap, from, "world"),
            notes: vec![format!("session closed: {closed}")],
        });
    }
    // more characters than the list holds (RoF2: 12): the list stops and the creates go on
    let (mut bot, cap) = account(ctx, "full000").await;
    for k in 0..14usize {
        let from = mark(&cap);
        let s = spec(&name_of(3000 + k), &base, 0, base.base);
        let r = try_create(&mut bot, &s).await;
        obs.push(Obs {
            label: format!("overfull account, character {k}"),
            entries: since(&cap, from, "world"),
            notes: vec![format!("created: {r:?}")],
        });
    }
}

/// Enter the world as `s` in the scenario's zone (level 1, no gear) and camp: what the zone sent, then the rows.
async fn zone_in(ctx: &Ctx, acct: usize, c: &Combo, s: &CharSpec, label: &str) -> Vec<Obs> {
    let plan = super::stats::Plan {
        label: label.trim_start_matches("create ").to_string(),
        combo: c.clone(),
        level: 1,
        gear: vec![],
        swap: vec![],
    };
    super::stats::one(ctx, acct, &plan, s).await
}
