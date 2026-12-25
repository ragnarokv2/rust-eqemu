//! Expeditions, lockouts and instances (`edz`): a Lua script creates an expedition (a dynamic zone with an instance of
//! the zone), the leader invites a second player, the lockouts a script sets are read back, members quit and are
//! removed. There is no GM command that makes an expedition upstream, so the quest `global_player.lua` of both stacks
//! has one `#` command for each step.

use std::path::Path;
use std::time::Duration;

use eq_bot::net::Capture;
use eq_bot::{Bot, CharSpec, Config};
use eq_rof2::ops;
use mysql_async::prelude::Queryable;

use super::{Window, mark, nap, rows, second_character, see, since};

const EXPEDITION: &str = "Test Expedition";

pub fn seed_sql(_p: &str, _name: &str) -> Vec<String> {
    vec![]
}

pub async fn prepare(c: &mut mysql_async::Conn, _short: &str) -> Result<(), String> {
    // no group or raid is needed for one player; a short removal delay would send a removed player to its bind point
    for q in [
        "REPLACE INTO rule_values (ruleset_id, rule_name, rule_value) VALUES (1, 'DynamicZone:ClientRemovalDelayMS', '600000')",
    ] {
        c.query_drop(q).await.map_err(|e| format!("{q}: {e}"))?;
    }
    Ok(())
}

pub fn write_quests(dir: &Path, short: &str) {
    let q = dir.join("quests").join(short);
    std::fs::create_dir_all(&q).unwrap();
    // the kill: the killer gets a lockout of its own (Client::AddExpeditionLockout)
    std::fs::write(
        q.join("Ekill.lua"),
        format!(
            "function event_death_complete(e)\n  if e.other and e.other.valid and e.other:IsClient() then\n    e.other:CastToClient():AddExpeditionLockout(\"{EXPEDITION}\", \"Kill Event\", 1800)\n  end\nend\n"
        ),
    )
    .unwrap();
    let g = dir.join("quests").join("global");
    std::fs::create_dir_all(&g).unwrap();
    std::fs::write(
        g.join("global_player.lua"),
        format!(
            r#"function event_command(e)
  local m = e.command
  if m == "mkexp" then
    e.self:CreateExpedition({{
      instance = {{ zone = "{short}", version = 1, duration = 3600 }},
      expedition = {{ name = "{EXPEDITION}", min_players = 1, max_players = 6 }},
    }})
    return 1
  elseif m == "lockevent" then
    e.self:GetExpedition():AddLockout("Chest Event", 1800)
    return 1
  elseif m == "replay" then
    e.self:GetExpedition():AddReplayLockout(3600)
    return 1
  elseif m == "lockexp" then
    e.self:GetExpedition():SetLocked(true)
    return 1
  end
  return 0
end
"#
        ),
    )
    .unwrap();
}

/// OP_DzAddPlayer / OP_DzRemovePlayer / OP_DzMakeLeader: two words, the name at 8.
fn named(name: &str) -> Vec<u8> {
    let mut b = vec![0u8; 72];
    b[8..8 + name.len()].copy_from_slice(name.as_bytes());
    b
}

/// OP_DzExpeditionInviteResponse: zone, instance, accepted at 12.
fn answer(accept: bool) -> Vec<u8> {
    let mut b = vec![0u8; 80];
    b[12] = u8::from(accept);
    b
}

/// OP_KickPlayers: the name, and kick_expedition at 68.
fn kick_exp() -> Vec<u8> {
    let mut b = vec![0u8; 72];
    b[68] = 1;
    b
}

async fn notes() -> Vec<String> {
    let mut v = rows(
        "SELECT z.type, z.name, c.name, z.min_players, z.max_players, z.is_locked, z.add_replay FROM {p}dynamic_zones z \
         LEFT JOIN {p}character_data c ON c.id = z.leader_id ORDER BY z.name",
    )
    .await;
    v.extend(
        rows(
            "SELECT c.name FROM {p}dynamic_zone_members m JOIN {p}character_data c ON c.id = m.character_id ORDER BY c.name",
        )
        .await,
    );
    v.extend(
        rows("SELECT event_name, duration FROM {p}dynamic_zone_lockouts ORDER BY event_name").await,
    );
    v.extend(
        rows(
            "SELECT c.name, l.expedition_name, l.event_name, l.duration FROM {p}character_expedition_lockouts l \
             JOIN {p}character_data c ON c.id = l.character_id ORDER BY c.name, l.event_name",
        )
        .await,
    );
    v.extend(
        rows("SELECT id, zone, version, duration DIV 100, never_expires, notes FROM {p}instance_list WHERE id > 100 ORDER BY id")
            .await,
    );
    v.extend(
        rows(
            "SELECT c.name FROM {p}instance_list_player p JOIN {p}character_data c ON c.id = p.charid ORDER BY c.name",
        )
        .await,
    );
    v
}

pub async fn step(
    bot: &mut Bot,
    cap: &Capture,
    cfg_b: Config,
    spec: &CharSpec,
) -> Result<Vec<Window>, (Vec<Window>, String)> {
    let mut w = vec![];
    // the Rust copy of `instance_list` is made after the C++ run, with what that run left (the instance of its
    // expedition, shortened by world when it emptied): the Rust stack starts from the table as the C++ stack did
    rows("DELETE FROM {p}instance_list WHERE id > 100").await;
    let (mut b, name_b, cap_b) = match second_character(cfg_b, spec, &[]).await {
        Ok(x) => x,
        Err(e) => return Err((w, e)),
    };
    let r = run(bot, cap, &mut b, &cap_b, &name_b, &mut w).await;
    eq_bot::time::sleep(Duration::from_secs(1)).await;
    let _ = b.camp(Duration::from_millis(300)).await;
    match r {
        Ok(()) => Ok(w),
        Err(e) => Err((w, e)),
    }
}

macro_rules! window {
    ($w:ident, $name:expr, $cap:expr, $cap_b:expr, $body:block) => {{
        let (fa, fb) = (mark($cap), mark($cap_b));
        $body
        // the zone asks world and world answers: more than a tick
        eq_bot::time::sleep(Duration::from_millis(3000)).await;
        $w.push(Window {
            name: $name.into(),
            notes: notes().await,
            bots: vec![since($cap, fa), since($cap_b, fb)],
        });
    }};
}

async fn run(
    a: &mut Bot,
    cap: &Capture,
    b: &mut Bot,
    cap_b: &Capture,
    name_b: &str,
    w: &mut Vec<Window>,
) -> Result<(), String> {
    let name_a = a.with_model(|m| m.me.name.clone());
    let _ = see(a, name_b).await?;
    let _ = see(b, &name_a).await?;
    window!(w, "A makes an expedition", cap, cap_b, {
        a.say("#mkexp");
    });
    window!(w, "A invites B (/dzadd)", cap, cap_b, {
        a.send_raw(ops::OP_DzAddPlayer, named(name_b));
    });
    window!(w, "B accepts the invitation", cap, cap_b, {
        b.send_raw(ops::OP_DzExpeditionInviteResponse, answer(true));
    });
    window!(
        w,
        "A asks for the player list (/dzplayerlist)",
        cap,
        cap_b,
        {
            a.send_raw(ops::OP_DzPlayerList, vec![]);
        }
    );
    window!(w, "A asks for the replay timers (none yet)", cap, cap_b, {
        a.send_raw(ops::OP_DzListTimers, vec![]);
    });
    window!(
        w,
        "the expedition gets a lockout (a script, the event of a chest)",
        cap,
        cap_b,
        {
            a.say("#lockevent");
        }
    );
    window!(w, "the expedition gets a replay lockout", cap, cap_b, {
        a.say("#replay");
    });
    window!(w, "A asks for the replay timers again", cap, cap_b, {
        a.send_raw(ops::OP_DzListTimers, vec![]);
    });
    // the kill: the NPC's death script gives the killer a lockout
    let id = super::super::walk_to_npc(a, "Ekill", 2.0).await?;
    a.target_id(id);
    nap().await;
    window!(
        w,
        "A kills the NPC whose script sets a lockout",
        cap,
        cap_b,
        {
            a.auto_attack(true);
            let dead = a
                .wait_until(
                    |m| {
                        m.dead.contains_key(&id)
                            || m.spawns.get(&id).is_none_or(|s| s.info.hp_pct == 0)
                    },
                    Duration::from_secs(60),
                )
                .await;
            a.auto_attack(false);
            dead.map_err(|e| format!("Ekill did not die: {e}"))?;
        }
    );
    window!(w, "B quits the expedition (/dzquit)", cap, cap_b, {
        b.send_raw(ops::OP_DzQuit, vec![]);
    });
    window!(w, "A invites B again", cap, cap_b, {
        a.send_raw(ops::OP_DzAddPlayer, named(name_b));
    });
    window!(w, "B declines", cap, cap_b, {
        b.send_raw(ops::OP_DzExpeditionInviteResponse, answer(false));
    });
    window!(w, "A invites B a third time", cap, cap_b, {
        a.send_raw(ops::OP_DzAddPlayer, named(name_b));
    });
    window!(w, "B accepts", cap, cap_b, {
        b.send_raw(ops::OP_DzExpeditionInviteResponse, answer(true));
    });
    window!(
        w,
        "A locks the expedition and invites a name that is not there",
        cap,
        cap_b,
        {
            a.say("#lockexp");
            nap().await;
            a.send_raw(ops::OP_DzAddPlayer, named("Nobodyhere"));
        }
    );
    window!(w, "B tries to remove A (not the leader)", cap, cap_b, {
        b.send_raw(ops::OP_DzRemovePlayer, named(&name_a));
    });
    window!(w, "A makes B the leader", cap, cap_b, {
        a.send_raw(ops::OP_DzMakeLeader, named(name_b));
    });
    window!(w, "B removes A", cap, cap_b, {
        b.send_raw(ops::OP_DzRemovePlayer, named(&name_a));
    });
    window!(w, "B kicks everyone (/kickplayers exp)", cap, cap_b, {
        b.send_raw(ops::OP_KickPlayers, kick_exp());
    });
    // world deletes an emptied expedition and shortens its instance on its own tick: what the tables hold now is a race
    if let Some(last) = w.last_mut() {
        last.notes.clear();
    }
    Ok(())
}
