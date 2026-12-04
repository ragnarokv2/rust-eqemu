//! The scenarios `eq-bot-run` runs, in order, on one bot session. Each returns a short detail
//! string on success. Add one by adding a name to `ALL` and an arm to `run_one`.

use std::time::{Duration, Instant};

use crate::bot::{Bot, BotError, Config};
use crate::model::Event;

pub const ALL: &[&str] = &[
    "login",
    "zone_in",
    "sees_spawns",
    "sees_doors",
    "click_door",
    "pickup",
    "say",
    "move",
    "target",
    "find",
    "camp",
];

/// With a GM account (status 255): the GM command answers. `gm_refused` is the same session on a
/// player account: every command above the player status is refused.
pub const GM: &[&str] = &["login", "zone_in", "sees_spawns", "gm_commands", "camp"];
pub const GM_REFUSED: &[&str] = &["login", "zone_in", "gm_refused", "camp"];

pub enum Auth {
    /// loginserver account
    Login { user: String, pass: String },
    /// a session key world already has (no loginserver)
    Key { ls_id: u32, key: String },
}

pub struct Ctx {
    pub cfg: Config,
    pub auth: Auth,
    /// character to play; default the first on the list
    pub character: Option<String>,
    pub bot: Option<Bot>,
    pub chosen: String,
}

#[derive(Debug, PartialEq)]
pub struct Outcome {
    pub name: String,
    pub ok: bool,
    pub ms: u128,
    pub detail: String,
}

fn bot(c: &mut Ctx) -> Result<&mut Bot, BotError> {
    c.bot
        .as_mut()
        .ok_or("no bot (the login scenario failed)".into())
}

async fn run_one(name: &str, c: &mut Ctx) -> Result<String, BotError> {
    let t = Duration::from_secs(10);
    match name {
        "login" => {
            let mut b = Bot::connect(c.cfg.clone()).await?;
            let chars = match &c.auth {
                Auth::Login { user, pass } => b.login(user, pass).await?,
                Auth::Key { ls_id, key } => b.login_world(*ls_id, key).await?,
            };
            let pick = match &c.character {
                Some(n) => chars.iter().find(|x| x.name.eq_ignore_ascii_case(n)),
                None => chars.first(),
            }
            .ok_or("no such character on the account")?;
            c.chosen = pick.name.clone();
            let n = chars.len();
            c.bot = Some(b);
            Ok(format!("{n} character(s), playing {}", c.chosen))
        }
        "zone_in" => {
            let who = c.chosen.clone();
            let b = bot(c)?;
            b.enter_world(&who).await?;
            let (zone, id) = b.with_model(|m| (m.zone_short.clone(), m.me.id));
            Ok(format!("zone {zone}, spawn id {id}"))
        }
        "sees_spawns" => {
            let b = bot(c)?;
            let me = b.with_model(|m| m.me.id);
            b.wait_until(|m| m.spawns.keys().any(|&id| id != me), t)
                .await?;
            let n = b.with_model(|m| m.spawns.len());
            Ok(format!("{n} spawn(s) in the zone"))
        }
        "sees_doors" => {
            let b = bot(c)?;
            b.wait_until(|m| !m.doors.is_empty(), t).await?;
            let (d, o) = b.with_model(|m| (m.doors.len(), m.objects.len()));
            Ok(format!("{d} door(s), {o} object(s)"))
        }
        "click_door" => {
            let b = bot(c)?;
            let (mx, my) = b.with_model(|m| (m.me.x, m.me.y));
            let mut doors: Vec<_> = b.with_model(|m| {
                m.doors
                    .values()
                    .filter(|d| !matches!(d.open_type, 57 | 58)) // not the teleport doors
                    .cloned()
                    .collect()
            });
            doors.sort_by(|a, b| {
                let d = |x: &crate::wire::DoorInfo| (x.x - mx).powi(2) + (x.y - my).powi(2);
                d(a).total_cmp(&d(b))
            });
            for d in doors.iter().take(40) {
                let mut ev = b.events();
                b.click_door(d.id);
                let moved = ev
                    .wait_for(
                        |e| matches!(e, Event::DoorMoved { id, .. } if *id == d.id),
                        Duration::from_millis(1500),
                    )
                    .await;
                if let Ok(Event::DoorMoved { open, .. }) = moved {
                    return Ok(format!(
                        "door {} {} ({})",
                        d.id,
                        if open { "opened" } else { "closed" },
                        d.name
                    ));
                }
            }
            Err("no door moved (all locked?)".into())
        }
        "pickup" => {
            let b = bot(c)?;
            // a ground spawn goes out with object type 0 and a bare model name such as "IT63"
            let Some(o) = b.with_model(|m| {
                m.objects
                    .values()
                    .find(|o| o.kind == 0 && o.name.starts_with("IT") && !o.name.contains('_'))
                    .cloned()
            }) else {
                return Ok("no ground spawn in this zone".into());
            };
            // a client walks up to it: the zone refuses a pickup from afar
            b.move_to(o.x, o.y, o.z);
            let _ = b
                .wait_until(
                    |m| ((m.me.x - o.x).powi(2) + (m.me.y - o.y).powi(2)).sqrt() < 40.0,
                    Duration::from_secs(30),
                )
                .await;
            let mut ev = b.events();
            b.click_object(o.drop_id);
            ev.wait_for(
                |e| matches!(e, Event::ObjectGone(id) if *id == o.drop_id),
                Duration::from_secs(3),
            )
            .await?;
            Ok(format!("picked up {}", o.name))
        }
        "say" => {
            let b = bot(c)?;
            let text = format!("eq-bot hello {}", std::process::id());
            let mut ev = b.events();
            b.say(&text);
            let e = ev
                .wait_for(|e| matches!(e, Event::Chat(c) if c.text == text), t)
                .await?;
            Ok(format!("heard it back: {e:?}"))
        }
        "move" => {
            let b = bot(c)?;
            let (x, y, z) = b.with_model(|m| (m.me.x, m.me.y, m.me.z));
            b.move_to_and_wait(x + 10.0, y, z, t).await?;
            let (nx, ny) = b.with_model(|m| (m.me.x, m.me.y));
            Ok(format!("({x:.1},{y:.1}) -> ({nx:.1},{ny:.1})"))
        }
        "target" => {
            let b = bot(c)?;
            let me = b.with_model(|m| m.me.id);
            let id = b
                .with_model(|m| {
                    m.spawns
                        .values()
                        .find(|s| s.info.id as u16 != me)
                        .map(|s| s.info.id)
                })
                .ok_or("nothing to target")? as u16;
            b.target_id(id);
            b.wait_until(|m| m.target == Some(id), t).await?;
            Ok(format!("targeted spawn {id}"))
        }
        "find" => {
            let b = bot(c)?;
            let me = b.with_model(|m| m.me.id);
            let id = b
                .with_model(|m| {
                    m.spawns
                        .values()
                        .find(|s| s.info.id as u16 != me)
                        .map(|s| s.info.id)
                })
                .ok_or("nothing to find")? as u16;
            let mut ev = b.events();
            b.find_person(id);
            let e = ev.wait_for(|e| matches!(e, Event::FindPath(_)), t).await?;
            let Event::FindPath(p) = e else {
                return Err("no path reply".into());
            };
            // the destination, the route and the destination again
            if p.len() < 3 || p.first() != p.last() {
                return Err(format!("no path to spawn {id}: {} point(s)", p.len()).into());
            }
            Ok(format!("path to spawn {id}: {} point(s)", p.len() - 2))
        }
        "gm_commands" => gm_commands(bot(c)?).await,
        "gm_refused" => gm_refused(bot(c)?).await,
        "camp" => {
            let b = bot(c)?;
            b.camp(Duration::from_millis(500)).await?;
            Ok("camped".into())
        }
        other => Err(format!("unknown scenario {other:?}").into()),
    }
}

/// Say a command and wait for the server text that contains `expect`; returns that text.
pub async fn gm_say(b: &Bot, cmd: &str, expect: &str) -> Result<String, BotError> {
    let mut ev = b.events();
    b.say(cmd);
    let want = expect.to_lowercase();
    let r = ev
        .wait_for(
            |e| matches!(e, Event::Text(_, t) if t.to_lowercase().contains(&want)),
            Duration::from_secs(10),
        )
        .await;
    match r {
        Ok(Event::Text(_, t)) => Ok(t),
        Ok(_) => unreachable!(),
        Err(_) => {
            let seen = b.with_model(|m| m.texts.iter().rev().take(5).cloned().collect::<Vec<_>>());
            Err(format!("`{cmd}`: no answer containing {expect:?} (last texts: {seen:?})").into())
        }
    }
}

/// Say a GM command that answers with a popup window (`#show stats`) and wait for a window whose text
/// contains `expect`. The chat line counts too: the zone sends the stats as chat when the window text
/// is too long for the packet.
pub async fn gm_window(b: &Bot, cmd: &str, expect: &str) -> Result<String, BotError> {
    let mut ev = b.events();
    b.say(cmd);
    let r = ev
        .wait_for(
            |e| matches!(e, Event::Window(_, t) | Event::Text(_, t) if t.contains(expect)),
            Duration::from_secs(10),
        )
        .await;
    match r {
        Ok(Event::Window(..) | Event::Text(..)) => Ok(expect.to_string()),
        Ok(_) => unreachable!(),
        Err(_) => Err(format!("`{cmd}`: no window or text containing {expect:?}").into()),
    }
}

/// The first number after `marker` in `text` ("NPC 1234 | ..." -> 1234)
fn number_after(text: &str, marker: &str) -> Option<u32> {
    let rest = &text[text.find(marker)? + marker.len()..];
    let digits: String = rest
        .trim_start()
        .chars()
        .take_while(char::is_ascii_digit)
        .collect();
    digits.parse().ok()
}

/// GM commands (zone/gm_commands): each one with the answer upstream gives.
async fn gm_commands(b: &mut Bot) -> Result<String, BotError> {
    gm_say(b, "#gm on", "You are now flagged as a GM.").await?;
    // #level is an alias of #set level (command_subsettings): the rewrite is announced
    gm_say(b, "#level 8", "is now located under #set").await?;
    // a client's stats go to the stats window (a popup)
    let stats = gm_window(b, "#showstats", "Level: 8").await?;
    gm_say(b, "#heal", "to full Health").await?;
    gm_say(b, "#invul on", "now invulnerable").await?;
    gm_say(b, "#invul off", "now vulnerable").await?;
    gm_say(
        b,
        "#hideme on",
        "now invisible to players below a status level of 255",
    )
    .await?;
    gm_say(
        b,
        "#hideme off",
        "now visible to players below a status level of 255",
    )
    .await?;
    gm_say(b, "#setxp exp 100", "now have 100 experience").await?;
    gm_say(b, "#setaaxp aa 5", "now have 5 AA Experience").await?;
    gm_say(b, "#spawn Testmob 1 5 0 100", "Name | Testmob").await?;
    // Strings::ZoneTime says PM from hour 13 on, so upstream announces half past noon as "12:30 AM"
    gm_say(b, "#time 12 30", "Setting world time to 12:30 AM").await?;
    gm_say(b, "#weather 1", "Raindrops begin to fall").await?;
    gm_say(b, "#weather 0", "The sky clears").await?;
    gm_say(
        b,
        "#zone nosuchzone99",
        "Could not find zone by short_name [nosuchzone99]",
    )
    .await?;
    gm_say(b, "#reload rules", "Attempting to reload [Rules]").await?;
    // find an NPC type and an item in the database, spawn the NPC, summon the item
    let me = b.with_model(|m| m.me.id);
    let name = b
        .with_model(|m| {
            m.spawns
                .values()
                .find(|s| s.info.is_npc && !s.info.name.starts_with("zone_controller"))
                .map(|s| s.info.name.clone())
        })
        .ok_or("no NPC to find")?;
    let word: String = name
        .chars()
        .take_while(|c| c.is_ascii_alphabetic())
        .collect();
    let found = gm_say(b, &format!("#findnpc {word}"), "NPC ").await?;
    let npc_id = number_after(&found, "NPC ").ok_or("no NPC id in the #findnpc answer")?;
    let before: Vec<u16> = b.with_model(|m| m.spawns.keys().copied().collect());
    gm_say(
        b,
        &format!("#npctypespawn {npc_id}"),
        &format!("({npc_id})"),
    )
    .await?;
    b.wait_until(
        |m| m.spawns.keys().any(|k| !before.contains(k) && *k != me),
        Duration::from_secs(10),
    )
    .await?;
    let spawned = b
        .with_model(|m| m.spawns.keys().copied().find(|k| !before.contains(k)))
        .ok_or("the spawned NPC never arrived")?;
    b.target_id(spawned);
    b.wait_until(|m| m.target == Some(spawned), Duration::from_secs(5))
        .await?;
    let item = gm_say(b, "#finditem a", " | ").await?;
    let item_id = number_after(&item[item.rfind('(').unwrap_or(0)..], "(").ok_or("no item id")?;
    gm_say(b, &format!("#summonitem {item_id}"), "You have summoned").await?;
    gm_say(b, "#kill", "Killing").await?;
    gm_say(b, "#repop", "repopping now").await?;
    Ok(format!(
        "{stats}; spawned npc type {npc_id} as {spawned}, summoned item {item_id}"
    ))
}

/// A player account: the same commands are refused, #help works, unknown commands are unknown.
async fn gm_refused(b: &mut Bot) -> Result<String, BotError> {
    let refused = "Your status is not high enough to use this command.";
    gm_say(b, "#kill", refused).await?;
    gm_say(b, "#summonitem 1001", refused).await?;
    gm_say(b, "#repop", refused).await?;
    gm_say(b, "#level 5", refused).await?;
    // how many commands answer depends on command_settings (a vanilla database also lists
    // #interrogateinv, a player command whose description says "help"), so only the summary is checked
    gm_say(b, "#help help", "listed matching 'help'.").await?;
    gm_say(
        b,
        "#nosuchcommand",
        "Command '#nosuchcommand' not recognized.",
    )
    .await?;
    Ok("refused #kill #summonitem #repop #level".into())
}

/// Run the named scenarios in order, stopping the chain at the first failure (later ones depend on
/// earlier ones; they are reported as skipped).
pub async fn run(names: &[&str], c: &mut Ctx) -> Vec<Outcome> {
    let mut out = vec![];
    let mut failed = false;
    for &n in names {
        if failed {
            out.push(Outcome {
                name: n.into(),
                ok: false,
                ms: 0,
                detail: "skipped (an earlier scenario failed)".into(),
            });
            continue;
        }
        let t0 = Instant::now();
        let r = run_one(n, c).await;
        failed = r.is_err();
        out.push(Outcome {
            name: n.into(),
            ok: r.is_ok(),
            ms: t0.elapsed().as_millis(),
            detail: match r {
                Ok(d) => d,
                Err(e) => e.to_string(),
            },
        });
    }
    out
}

pub fn report(server: &str, outcomes: &[Outcome]) -> serde_json::Value {
    serde_json::json!({
        "server": server,
        "ok": outcomes.iter().all(|o| o.ok),
        "scenarios": outcomes.iter().map(|o| serde_json::json!({
            "name": o.name, "ok": o.ok, "ms": o.ms as u64, "detail": o.detail,
        })).collect::<Vec<_>>(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn later_scenarios_are_skipped_after_a_failure() {
        let mut c = Ctx {
            cfg: Config::new("127.0.0.1:9".parse().unwrap()),
            auth: Auth::Key {
                ls_id: 1,
                key: "k".into(),
            },
            character: None,
            bot: None,
            chosen: String::new(),
        };
        c.cfg.timeout = Duration::from_millis(300);
        let o = run(&["login", "zone_in"], &mut c).await;
        assert!(!o[0].ok && !o[1].ok);
        assert!(o[1].detail.starts_with("skipped"));
        let r = report("x", &o);
        assert_eq!(r["ok"], false);
    }
}
