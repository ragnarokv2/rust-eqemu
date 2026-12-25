//! An expedition's instance (`zinst`): a script makes an expedition whose instance is of the second zone (a third
//! zone, as far as world is concerned: the second zone process boots it), the leader is moved into it, stands there
//! and leaves through the zone line the instance's zone has.

use std::path::Path;
use std::time::Duration;

use eq_bot::Bot;
use eq_bot::net::Capture;
use mysql_async::prelude::Queryable;

use super::{Window, here, mark, notes, rows, since, zone_ids};

pub async fn prepare(c: &mut mysql_async::Conn) -> Result<(), String> {
    // a short removal delay would send a removed player to its bind point
    let q = "REPLACE INTO rule_values (ruleset_id, rule_name, rule_value) VALUES (1, 'DynamicZone:ClientRemovalDelayMS', '600000')";
    c.query_drop(q).await.map_err(|e| format!("{q}: {e}"))
}

pub fn write_quests(dir: &Path, _short: &str) {
    let (id, dest) = super::super::DEST_ZONE
        .get()
        .cloned()
        .expect("the destination zone");
    let g = dir.join("quests").join("global");
    std::fs::create_dir_all(&g).unwrap();
    std::fs::write(
        g.join("global_player.lua"),
        format!(
            r#"function event_command(e)
  local m = e.command
  if m == "mkexp" then
    e.self:CreateExpedition({{
      instance = {{ zone = "{dest}", version = 0, duration = 3600 }},
      expedition = {{ name = "Zoning Expedition", min_players = 1, max_players = 6 }},
    }})
    return 1
  elseif m == "enterexp" then
    e.self:MovePCInstance({id}, e.self:GetExpedition():GetInstanceID(), 10, 10, 3, 0)
    return 1
  end
  return 0
end
"#
        ),
    )
    .unwrap();
}

type Out = Result<Vec<Window>, (Vec<Window>, String)>;

pub async fn step(bot: &mut Bot, cap: &Capture) -> Out {
    let mut w = vec![];
    match run(bot, cap, &mut w).await {
        Ok(()) => Ok(w),
        Err(e) => Err((w, e)),
    }
}

async fn state(name: &str, bot: &Bot) -> Vec<String> {
    let mut n = notes(name).await;
    n.extend(
        rows("SELECT zone, version, duration DIV 100, never_expires FROM {p}instance_list WHERE id > 100 ORDER BY id").await,
    );
    n.extend(rows("SELECT type, name, min_players, max_players, is_locked FROM {p}dynamic_zones ORDER BY name").await);
    n.push(here(bot));
    n
}

async fn run(bot: &mut Bot, cap: &Capture, w: &mut Vec<Window>) -> Result<(), String> {
    let name = bot.with_model(|m| m.me.name.clone());
    let (home, dest) = zone_ids(bot)?;
    rows("DELETE FROM {p}instance_list WHERE id > 100").await;
    let f = mark(cap);
    bot.say("#mkexp");
    eq_bot::time::sleep(Duration::from_secs(3)).await;
    w.push(Window {
        name: "a script makes an expedition with an instance".into(),
        notes: state(&name, bot).await,
        bots: vec![since(cap, f)],
    });
    let f = mark(cap);
    bot.say("#enterexp");
    bot.wait_until(
        |m| m.me.zone_id == dest && m.me.instance != 0 && m.zoned_in(),
        Duration::from_secs(60),
    )
    .await
    .map_err(|e| format!("not in the instance of zone {dest}: {e}"))?;
    eq_bot::time::sleep(Duration::from_secs(3)).await;
    w.push(Window {
        name: "the leader is moved into the instance".into(),
        notes: state(&name, bot).await,
        bots: vec![since(cap, f)],
    });
    let f = mark(cap);
    bot.say("hello from the instance");
    eq_bot::time::sleep(Duration::from_secs(2)).await;
    w.push(Window {
        name: "a line of chat in the instance".into(),
        notes: vec![],
        bots: vec![since(cap, f)],
    });
    // out through the zone line of the zone (the line is the same for an instance of it)
    let f = mark(cap);
    bot.zone_to(home, 0);
    bot.wait_until(
        |m| m.me.zone_id == home && m.me.instance == 0 && m.zoned_in(),
        Duration::from_secs(60),
    )
    .await
    .map_err(|e| format!("not back in zone {home}: {e}"))?;
    eq_bot::time::sleep(Duration::from_secs(3)).await;
    w.push(Window {
        name: "out of the instance through a zone line".into(),
        notes: state(&name, bot).await,
        bots: vec![since(cap, f)],
    });
    Ok(())
}
