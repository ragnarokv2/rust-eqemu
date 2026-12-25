//! What a kill gives: a level 30 warrior kills NPCs of other levels one after the other (`dxp`), then kills with a
//! second character near (`dgroup`): alone, grouped and in a raid.

use std::time::Duration;

use eq_bot::net::Capture;
use eq_bot::{Bot, CharSpec, Config};

use super::{Npc, Window, kill, mark, second_character, since};

/// The experience a character of level `n` starts a level with (`Client::GetEXPForLevel`, no race or class penalties
/// in the PEQ rule set), and a little over, so that no kill or loss crosses a level.
fn exp_at(level: u32) -> u64 {
    // the modifiers of `Client::GetEXPForLevel`
    let m = match level {
        0..=30 => 1.0,
        31..=35 => 1.1,
        36..=40 => 1.2,
        41..=45 => 1.3,
        46..=51 => 1.4,
        52 => 1.5,
        53 => 1.6,
        54 => 1.7,
        55 => 1.9,
        56 => 2.1,
        57 => 2.3,
        58 => 2.5,
        59 => 2.7,
        60 => 3.0,
        _ => 3.1,
    };
    ((level - 1) as f64).powi(3).mul_add(1000.0 * m, 0.0) as u64 + 1_000_000
}

const MY_LEVEL: u32 = 30;
const GAPS: [u32; 10] = [5, 13, 20, 24, 27, 30, 33, 36, 42, 50];
/// `dxpaa`: a level 60 character that puts 40 % of what it earns into AA experience, against these NPC levels
const AA_LEVEL: u32 = 60;
const AA_GAPS: [u32; 4] = [52, 57, 60, 64];

fn my_level(kind: &str) -> u32 {
    if kind == "dxpaa" { AA_LEVEL } else { MY_LEVEL }
}

fn gaps(kind: &str) -> &'static [u32] {
    if kind == "dxpaa" { &AA_GAPS } else { &GAPS }
}

pub fn npcs(kind: &str) -> Vec<Npc> {
    let mk = |name: String, level: u32, dx: f32| Npc {
        name,
        level,
        hp: 1,
        dmg: 1,
        faction: 0,
        fac: None,
        clone_of: None,
        dx,
        dy: 0.0,
    };
    if kind == "dxp" || kind == "dxpaa" {
        gaps(kind)
            .iter()
            .enumerate()
            .map(|(i, l)| mk(format!("Dxp{}", (b'a' + i as u8) as char), *l, 0.0))
            .collect()
    } else {
        (0..3)
            .map(|i| mk(format!("Dgr{}", (b'a' + i as u8) as char), 30, 0.0))
            .collect()
    }
}

/// Level 30 with the experience of the level, every skill trained so that one hit in a few swings lands.
pub fn seed_sql(kind: &str, p: &str, name: &str) -> Vec<String> {
    let level = my_level(kind);
    let aa = if kind == "dxpaa" { 40 } else { 0 };
    let mut v = vec![format!(
        "UPDATE {p}character_data SET level = {level}, exp = {}, cur_hp = 99999, e_percent_to_aa = {aa}, aa_exp = 0 WHERE name = '{name}'",
        exp_at(level)
    )];
    for skill in (0..=77).filter(|s| !(43..=47).contains(s)) {
        v.push(format!(
            "REPLACE INTO {p}character_skills (id, skill_id, value) SELECT id, {skill}, 200 FROM {p}character_data WHERE name = '{name}'"
        ));
    }
    v
}

type Out = Result<Vec<Window>, (Vec<Window>, String)>;

pub async fn step(kind: &str, bot: &mut Bot, cap: &Capture, cfg_b: Config, spec: &CharSpec) -> Out {
    let mut w = vec![];
    match run(kind, bot, cap, cfg_b, spec, &mut w).await {
        Ok(()) => Ok(w),
        Err(e) => Err((w, e)),
    }
}

async fn run(
    kind: &str,
    bot: &mut Bot,
    cap: &Capture,
    cfg_b: Config,
    spec: &CharSpec,
    w: &mut Vec<Window>,
) -> Result<(), String> {
    if kind == "dxp" || kind == "dxpaa" {
        for (i, level) in gaps(kind).iter().enumerate() {
            let name = format!("Dxp{}", (b'a' + i as u8) as char);
            let from = mark(cap);
            kill(bot, &name).await?;
            w.push(Window {
                notes: vec![],
                name: format!("level {} kills level {level}", my_level(kind)),
                bots: vec![since(cap, from)],
            });
        }
        return Ok(());
    }
    // dgroup: the second character is level 20
    let seed = vec![format!(
        "UPDATE {{p}}character_data SET level = 20, exp = {}, cur_hp = 99999 WHERE name = '{{name}}'",
        exp_at(20)
    )];
    let (b, name_b, cap_b) = second_character(cfg_b, spec, &seed).await?;
    let name_a = bot.with_model(|m| m.me.name.clone());
    let res = async {
        // 1. alone, the other character standing by
        let (fa, fb) = (mark(cap), mark(&cap_b));
        kill(bot, "Dgra").await?;
        w.push(Window {
            notes: vec![],
            name: "alone, the other character near".into(),
            bots: vec![since(cap, fa), since(&cap_b, fb)],
        });
        // 2. in a group
        let mut ev_b = b.events();
        bot.group_invite(&name_b);
        ev_b.wait_for(
            |e| matches!(e, eq_bot::Event::GroupInvite { .. }),
            Duration::from_secs(5),
        )
        .await
        .map_err(|e| format!("no group invite: {e}"))?;
        b.group_accept(&name_a);
        eq_bot::time::sleep(Duration::from_millis(1500)).await;
        let (fa, fb) = (mark(cap), mark(&cap_b));
        kill(bot, "Dgrb").await?;
        w.push(Window {
            notes: vec![],
            name: "group of two (level 30 and 20)".into(),
            bots: vec![since(cap, fa), since(&cap_b, fb)],
        });
        bot.group_disband();
        eq_bot::time::sleep(Duration::from_millis(1500)).await;
        // 3. in a raid
        let mut ev_b = b.events();
        bot.raid_invite(&name_b);
        ev_b.wait_for(
            |e| matches!(e, eq_bot::Event::RaidInvite { .. }),
            Duration::from_secs(5),
        )
        .await
        .map_err(|e| format!("no raid invite: {e}"))?;
        b.raid_accept(&name_a);
        eq_bot::time::sleep(Duration::from_millis(2000)).await;
        let (fa, fb) = (mark(cap), mark(&cap_b));
        kill(bot, "Dgrc").await?;
        w.push(Window {
            notes: vec![],
            name: "raid of two (level 30 and 20)".into(),
            bots: vec![since(cap, fa), since(&cap_b, fb)],
        });
        Ok::<(), String>(())
    }
    .await;
    eq_bot::time::sleep(Duration::from_secs(1)).await;
    let _ = b.camp(Duration::from_millis(300)).await;
    res
}
