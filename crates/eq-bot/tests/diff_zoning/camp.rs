//! Camping out and logging back in (`zcamp`): the character walks to a spot, camps (the server's camp timer runs
//! out), logs in again and enters the world where it was saved.

use std::time::Duration;

use eq_bot::net::Capture;
use eq_bot::{Bot, Config};

use super::{Window, here, mark, notes, since};

type Out = Result<Vec<Window>, (Vec<Window>, String)>;

pub async fn step(bot: &mut Bot, cap: &Capture, cfg: Config) -> Out {
    let mut w = vec![];
    match run(bot, cap, cfg, &mut w).await {
        Ok(()) => Ok(w),
        Err(e) => Err((w, e)),
    }
}

async fn run(
    bot: &mut Bot,
    cap: &Capture,
    mut cfg: Config,
    w: &mut Vec<Window>,
) -> Result<(), String> {
    let name = bot.with_model(|m| m.me.name.clone());
    let (x, y, z) = bot.with_model(|m| (m.me.x, m.me.y, m.me.z));
    bot.move_to_and_wait(x + 25.0, y + 10.0, z, Duration::from_secs(20))
        .await
        .map_err(|e| format!("walk: {e}"))?;
    eq_bot::time::sleep(Duration::from_secs(1)).await;
    // /camp: the client's countdown is longer than the server's 29 s timer, which ends the session
    let f = mark(cap);
    bot.camp(Duration::from_secs(45))
        .await
        .map_err(|e| format!("camp: {e}"))?;
    eq_bot::time::sleep(Duration::from_secs(2)).await;
    w.push(Window {
        name: "camp: the server's timer ends the session".into(),
        notes: notes(&name).await,
        bots: vec![since(cap, f)],
    });
    // the same character logs in again: what character select shows and the zone-in at the saved spot
    let f = mark(cap);
    cfg.capture = Some(cap.clone());
    cfg.timeout = Duration::from_secs(30);
    let mut b = Bot::connect(cfg)
        .await
        .map_err(|e| format!("connect: {e}"))?;
    b.login("botuser", "botpass")
        .await
        .map_err(|e| format!("login: {e}"))?;
    b.enter_world(&name)
        .await
        .map_err(|e| format!("enter_world: {e}"))?;
    eq_bot::time::sleep(Duration::from_secs(3)).await;
    let mut n = notes(&name).await;
    n.push(here(&b));
    w.push(Window {
        name: "log in again: the zone-in at the saved spot".into(),
        notes: n,
        bots: vec![since(cap, f)],
    });
    // the harness camps the bot it holds at the end
    *bot = b;
    Ok(())
}
