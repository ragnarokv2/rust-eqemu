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
    "camp",
];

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
        "camp" => {
            let b = bot(c)?;
            b.camp(Duration::from_millis(500)).await?;
            Ok("camped".into())
        }
        other => Err(format!("unknown scenario {other:?}").into()),
    }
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
