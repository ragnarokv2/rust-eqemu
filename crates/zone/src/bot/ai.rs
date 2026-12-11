//! `Bot::AI_Process` (zone/bot.cpp:2114), B5b: the checks that come before a fight and the out-of-combat
//! part: `IsAIProcessValid`, the follow mob, `CheckIfIncapacitated`, the hold order, `DoOutOfCombatChecks` and
//! `TryNonCombatMovementChecks` (follow the follow mob, or hold the guard point).
//!
//! An engaged bot falls through to the NPC code (pursuit and swings) until B5c ports the engaged half
//! (`GetBotTarget`, combat range, positioning, `DoClassAttacks`). Not yet here: `TryAutoDefend`,
//! `TryIdleChecks` (idle casting and meditation, B6) and `SetOwnerTarget` (the attack flag, B5c).

use crate::movement::{self, Ctx, Mode};
use crate::npc::Npc;

/// What the pass over the zone's bots works out for one bot before the movement loop (it needs the
/// clients and the groups, which the loop does not hold).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Plan {
    /// the bot is a member of a group (`!bot_group && !raid` makes `IsAIProcessValid` false)
    pub in_group: bool,
    /// where the follow mob stands (`follow_mob->GetPosition()`)
    pub follow_pos: [f32; 4],
}

/// `DistanceSquared` of the positions (x, y, z)
fn dist2(a: [f32; 4], b: [f32; 4]) -> f32 {
    (0..3).map(|i| (a[i] - b[i]).powi(2)).sum()
}

/// `Bot::TryNonCombatMovementChecks` (bot.cpp:2504): true when the bot started or stopped moving. `casting`
/// is `IsCasting()`; a bard may move while it casts.
fn non_combat_movement(ctx: &mut Ctx, n: &mut Npc, follow_pos: [f32; 4], casting: bool) -> bool {
    if !n.ai_movement_timer.check() || (casting && n.class_ != 8) {
        return false;
    }
    let guarding = n.bot.as_deref().is_some_and(|b| b.orders.guard);
    let goal = if guarding { n.guard_point } else { follow_pos };
    let follow = n
        .bot
        .as_deref()
        .map_or(0, |b| b.base_settings.follow_distance_squared) as f32;
    if dist2(n.position, goal) > follow {
        if !n.buffs.rooted {
            if let Some(b) = n.bot.as_deref_mut() {
                b.process.rest.disable();
            }
            // RunTo
            movement::navigate_to(ctx, n, goal[0], goal[1], goal[2], Mode::Running);
            return true;
        }
    } else if n.moving {
        movement::stop_navigation(n);
        return true;
    }
    false
}

/// One pass of the bot's AI for the part ported so far. True when the bot has been dealt with (the NPC
/// code must not move it); false for an engaged bot, which the NPC code still moves.
pub fn step(ctx: &mut Ctx, n: &mut Npc, plan: Plan) -> bool {
    // IsAIProcessValid: no group, no AI
    if !plan.in_group {
        return true;
    }
    let (pause, hold) = match n.bot.as_deref() {
        Some(b) => (b.orders.pause_ai, b.orders.hold),
        None => return false,
    };
    // CheckIfIncapacitated: a paused, stunned, mezzed or dead bot; a rooted bot stops moving
    if pause || n.combat.stun.active() || n.buffs.mezzed || n.appearance == 3 {
        return true;
    }
    if n.buffs.rooted && n.moving {
        movement::stop_navigation(n);
        return true;
    }
    // HOLDING: only the non-combat movement checks
    if hold {
        non_combat_movement(ctx, n, plan.follow_pos, false);
        return true;
    }
    let engaged = !n.combat.hate.is_empty() || n.combat.target.is_some();
    if engaged {
        return false;
    }
    // DoOutOfCombatChecks: the attack, pull and return orders end, the target goes
    if let Some(b) = n.bot.as_deref_mut() {
        b.orders.attack = false;
        b.orders.pull = false;
    }
    non_combat_movement(ctx, n, plan.follow_pos, false);
    true
}

impl crate::Server {
    /// The plan of every bot with an owner in the zone. `IsAIProcessValid`'s dead owner ends the AI: the bot
    /// loses its target and its owner. The follow mob is `GetFollowID()` when that mob is in the bot's group,
    /// else the owner (and the follow id becomes that mob).
    pub(crate) fn bot_ai_plans(&mut self) -> std::collections::HashMap<u16, Plan> {
        let ids: Vec<u16> = self
            .entity
            .npcs
            .iter()
            .filter(|(_, n)| n.bot.as_deref().is_some_and(|b| b.owner.is_some()) && !n.p_depop)
            .map(|(&i, _)| i)
            .collect();
        let mut plans = std::collections::HashMap::new();
        for id in ids {
            let Some(n) = self.entity.npcs.get(&id) else {
                continue;
            };
            let Some(owner) = n.bot.as_deref().and_then(|b| b.owner) else {
                continue;
            };
            let name = eq_db_repos::latin1_decode(&n.name);
            let follow_id = n.follow_id;
            let in_group = self.groups.get_group_by_client_name(&name).is_some();
            let Some(oc) = self.entity.clients.get(&owner) else {
                continue;
            };
            if oc.combat.dead {
                if let Some(n) = self.entity.npcs.get_mut(&id) {
                    n.combat.target = None;
                    if let Some(b) = n.bot.as_deref_mut() {
                        b.owner = None;
                    }
                }
                continue;
            }
            let owner_pos = oc.position;
            let gname = self
                .groups
                .get_group_by_client_name(&name)
                .map(|g| g.members.iter().map(|m| m.name.clone()).collect::<Vec<_>>())
                .unwrap_or_default();
            let in_my_group = |mname: &str| gname.iter().any(|g| g.eq_ignore_ascii_case(mname));
            // the follow mob: GetFollowID() when it is in the group, else the owner
            let followed = (follow_id != 0)
                .then(|| {
                    self.entity
                        .clients
                        .get(&follow_id)
                        .map(|c| (eq_db_repos::latin1_decode(&c.name), c.position))
                        .or_else(|| {
                            self.entity
                                .npcs
                                .get(&follow_id)
                                .map(|f| (eq_db_repos::latin1_decode(&f.name), f.position))
                        })
                })
                .flatten()
                .filter(|(m, _)| in_my_group(m));
            let (fid, follow_pos) = match followed {
                Some((_, p)) => (follow_id, p),
                None => (owner, owner_pos),
            };
            if let Some(n) = self.entity.npcs.get_mut(&id) {
                n.follow_id = fid;
            }
            plans.insert(
                id,
                Plan {
                    in_group,
                    follow_pos,
                },
            );
        }
        plans
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bot::spawn::bot_from_data;
    use crate::rules::Rules;
    use eq_db_repos::tables::bot_data::BotData;
    use eq_map::pathfinder::PathfinderNull;

    #[test]
    fn distances_are_squared_and_three_dimensional() {
        assert_eq!(dist2([0.0, 0.0, 0.0, 0.0], [3.0, 4.0, 12.0, 0.0]), 169.0);
    }

    fn bot() -> Npc {
        let row = BotData {
            bot_id: 7,
            owner_id: 42,
            name: "Warbot".into(),
            race: 1,
            class_: 1,
            level: 20,
            hp: 100,
            ..Default::default()
        };
        let mut n = bot_from_data(&row, None);
        n.id = 5;
        n.bot
            .as_deref_mut()
            .unwrap()
            .base_settings
            .follow_distance_squared = 184 * 184;
        n
    }

    fn run(n: &mut Npc, plan: Plan, now: u32) -> (bool, usize) {
        let rules = Rules::default();
        let mut pf = PathfinderNull;
        let mut out = vec![];
        let mut ctx = Ctx {
            map: None,
            water: None,
            pathing: &mut pf,
            rules: &rules,
            frame_time: 0.05,
            now,
            out: &mut out,
        };
        let r = step(&mut ctx, n, plan);
        (r, n.mv.commands.len())
    }

    /// bot.cpp:3364 `IsAIProcessValid` (no group, no AI), :2504 `TryNonCombatMovementChecks` (run to the
    /// follow mob beyond the follow distance, stand within it), :2186 (hold: movement checks only) and
    /// bot.cpp:2218 (an engaged bot is left to the fight code).
    #[test]
    fn a_grouped_bot_follows_beyond_the_follow_distance_and_an_engaged_one_falls_through() {
        crate::timer::set_for_test(1000);
        let far = Plan {
            in_group: true,
            follow_pos: [500.0, 0.0, 0.0, 0.0],
        };
        let near = Plan {
            in_group: true,
            follow_pos: [50.0, 0.0, 0.0, 0.0],
        };
        let mut n = bot();
        // not in a group: nothing moves
        let (handled, cmds) = run(
            &mut n,
            Plan {
                in_group: false,
                ..far
            },
            1000,
        );
        assert!(handled && cmds == 0);
        // 500 away, follow distance 184: it runs
        crate::timer::set_for_test(2000);
        let (handled, cmds) = run(&mut n, far, 2000);
        assert!(handled);
        assert!(cmds > 0, "it starts to run");
        // within the distance and not moving: nothing to do
        let mut m = bot();
        crate::timer::set_for_test(3000);
        let (handled, cmds) = run(&mut m, near, 3000);
        assert!(handled && cmds == 0);
        // engaged: the NPC code takes over
        let mut e = bot();
        e.combat.target = Some(9);
        crate::timer::set_for_test(4000);
        assert!(!run(&mut e, far, 4000).0);
        // paused: handled, no movement
        let mut p = bot();
        p.bot.as_deref_mut().unwrap().orders.pause_ai = true;
        crate::timer::set_for_test(5000);
        let (handled, cmds) = run(&mut p, far, 5000);
        assert!(handled && cmds == 0);
    }
}
