//! `^follow`, `^guard`, `^hold` and `^attack` (zone/bot_commands/bot_follow.cpp, bot_guard.cpp, bot_hold.cpp,
//! bot_attack.cpp): the orders a bot's AI reads. The flags are set here; what a bot does with them in combat
//! is B5 (`Bot::AI_Process`).

use super::actionable::{AbType, abm};
use super::chat;
use super::is_help_or_usage;
use crate::Server;
use crate::bot::stance;
use crate::gmcmd::{Sep, to_int};

/// The order flags of `Bot` (`m_guard_flag`, `m_hold_flag`, `m_attack_flag`, and `Mob::m_manual_follow`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Orders {
    pub guard: bool,
    pub hold: bool,
    pub attack: bool,
    pub manual_follow: bool,
    /// `_pauseAI` (`^suspend`, `^release`)
    pub pause_ai: bool,
    /// `m_pull_flag` (`^pull`; B5 acts on it)
    pub pull: bool,
    /// `GetAttackingFlag`, `GetPullingFlag`, `GetReturningFlag` (set by the AI, bot/ai.rs)
    pub attacking: bool,
    pub pulling: bool,
    pub returning: bool,
    /// `_botCharmer` (`^petremove`)
    pub charmer: bool,
    /// `_botInspectMessage` (`^botinspectmessage`)
    pub inspect_message: Vec<u8>,
}

/// `Mob::bot_attack_flag_timer` (10000)
const ATTACK_FLAG_MS: u32 = 10_000;

impl Server {
    fn bot_orders_mut(&mut self, bot: u16) -> Option<&mut Orders> {
        self.entity
            .npcs
            .get_mut(&bot)
            .and_then(|n| n.bot.as_deref_mut())
            .map(|b| &mut b.orders)
    }

    /// The name of a client or NPC mob
    fn bot_mob_name(&self, id: u16) -> Option<String> {
        self.entity
            .clients
            .get(&id)
            .map(|c| eq_db_repos::latin1_decode(&c.name))
            .or_else(|| {
                self.entity
                    .npcs
                    .get(&id)
                    .map(|n| eq_db_repos::latin1_decode(&n.name))
            })
    }

    /// The arguments every actionable command ends with: `(class_race_check, name or None, class/race id)`.
    fn ab_args(sep: &Sep, ab_arg: usize) -> (Option<String>, u16) {
        let a = sep.a(ab_arg);
        let class_race = a == "byclass" || a == "byrace";
        let next = sep.a(ab_arg + 1);
        if class_race {
            (None, to_int(&next) as u16)
        } else {
            (Some(next), 0)
        }
    }

    /// `bot_command_follow` (bot_follow.cpp:20)
    pub(crate) fn bot_command_follow(&mut self, id: u16, sep: &Sep) {
        if self.bot_alias_fail(id, "bot_command_follow", &sep.a(0), "follow") {
            self.bot_msg(
                id,
                chat::WHITE,
                "note: Sets bots of your choosing to follow your target, view their current following state or reset their following state.",
            );
            return;
        }
        let arg0 = sep.a(0);
        if is_help_or_usage(&sep.a(1)) {
            let p = crate::gmcmd_rest::CommandHelp {
                description: vec!["Sets bots of your choosing to follow your target, view their current following state or reset their following state.".into()],
                notes: vec!["- You can only follow players, bots or mercenaries belonging to your group or raid.".into()],
                example_format: vec![format!("{arg0} [optional] [actionable]")],
                examples_one: vec![
                    "To set all Clerics to follow your target:".into(),
                    format!("{arg0} byclass 2"),
                ],
                examples_two: vec![
                    "To check the current state of all bots:".into(),
                    format!("{arg0} current spawned"),
                ],
                examples_three: vec![
                    "To reset all bots:".into(),
                    format!("{arg0} reset spawned"),
                ],
                actionables: vec!["target, byname, ownergroup, ownerraid, targetgroup, namesgroup, healrotationtargets, mmr, byclass, byrace, spawned".into()],
                ..Default::default()
            };
            let text = self.command_help_window(&p);
            self.send_popup(id, &arg0, &format!("<table>{text}</table>"));
            return;
        }
        let mut chain = false;
        let mut reset = false;
        let mut current = false;
        let mut ab_arg = 1;
        let mut target_mob: Option<u16> = None;
        let optional = sep.a(1);
        if optional == "reset" {
            target_mob = Some(id);
            reset = true;
            ab_arg += 1;
        } else if optional == "current" {
            current = true;
            ab_arg += 1;
        } else {
            target_mob = self.cmd_target(id);
            let ok = target_mob.is_some_and(|t| {
                (self.entity.clients.contains_key(&t)
                    || self.entity.npcs.get(&t).is_some_and(|n| n.bot.is_some()))
                    && self.mob_in_group_or_raid(id, t, false)
            });
            if !ok {
                self.bot_msg(
                    id,
                    chat::YELLOW,
                    "You must <target> a friendly player, bot or merc within your group or raid to use this command",
                );
                return;
            }
            if optional == "chain" {
                chain = true;
                ab_arg += 1;
            }
        }
        let (name, classrace) = Self::ab_args(sep, ab_arg);
        let (t, sbl) =
            self.bot_populate_sbl(id, &sep.a(ab_arg), abm::TYPE2, name.as_deref(), classrace);
        if t == AbType::None {
            return;
        }
        let mut bot_count = sbl.len();
        let mut prev: Option<u16> = None;
        for &b in &sbl {
            let bot_name = self.bot_name_of(b);
            if current {
                let follow = self
                    .entity
                    .npcs
                    .get(&b)
                    .map(|n| n.follow_id)
                    .and_then(|f| self.bot_mob_name(f));
                self.bot_msg(
                    id,
                    chat::GREEN,
                    &format!(
                        "{bot_name} says, 'I am currently following {}.'",
                        follow.as_deref().unwrap_or("no one")
                    ),
                );
                if follow.is_none() && self.rules.b("Bots:DoResponseAnimations") {
                    self.do_anim(b, 28);
                }
                continue;
            }
            if Some(b) == target_mob {
                if bot_count == 1 {
                    self.bot_msg(
                        id,
                        chat::YELLOW,
                        &format!(
                            "{bot_name} says, 'I cannot follow myself, you want me to run circles?"
                        ),
                    );
                    if self.rules.b("Bots:DoResponseAnimations") {
                        self.do_anim(b, 60);
                    }
                    return;
                }
                self.bot_wipe_hate_list(b);
                bot_count -= 1;
                continue;
            }
            let tm = target_mob.unwrap_or(0);
            if !self.mob_in_group_or_raid(b, tm, false) {
                bot_count -= 1;
                continue;
            }
            self.bot_wipe_hate_list(b);
            // `!GetGroup() && !GetRaid()`
            let bot_name = self.mob_latin1_name(b).unwrap_or_default();
            let grouped = self.groups.get_group_by_client_name(&bot_name).is_some()
                || self.raid_id_of(&bot_name).is_some();
            if !grouped {
                self.set_bot_follow(b, 0, false);
            } else if reset {
                self.set_bot_follow(b, id, false);
            } else {
                let next = if chain { prev.unwrap_or(tm) } else { tm };
                if chain {
                    prev = Some(b);
                }
                self.set_bot_follow(b, next, true);
            }
            // the bot's pet: WipeHateList and SetFollowID(the bot)
            if let Some(n) = self.pet_of(b).and_then(|p| self.entity.npcs.get_mut(&p)) {
                n.combat.hate.clear();
                n.follow_id = b;
            }
        }
        if current || bot_count == 0 {
            return;
        }
        let mut follow_mob = target_mob;
        if bot_count == 1 {
            let first = sbl[0];
            follow_mob = self.entity.npcs.get(&first).map(|n| n.follow_id);
            let fname = follow_mob.and_then(|f| self.bot_mob_name(f));
            let name = self.bot_name_of(first);
            self.bot_msg(
                id,
                chat::GREEN,
                &format!(
                    "{name} says, 'Following {}.'",
                    fname.as_deref().unwrap_or("you")
                ),
            );
        } else if reset {
            self.bot_msg(
                id,
                chat::GREEN,
                &format!("{bot_count} of your bots are following you."),
            );
        } else {
            let fname = follow_mob.and_then(|f| self.bot_mob_name(f));
            self.bot_msg(
                id,
                chat::GREEN,
                &format!(
                    "{bot_count} of your bots are {} {}.",
                    if chain {
                        "chain following"
                    } else {
                        "following"
                    },
                    fname.as_deref().unwrap_or("you")
                ),
            );
        }
    }

    /// `Mob::SetFollowID(id)` and `SetManualFollow(manual)`
    fn set_bot_follow(&mut self, bot: u16, follow: u16, manual: bool) {
        if let Some(n) = self.entity.npcs.get_mut(&bot) {
            n.follow_id = follow;
            if let Some(b) = n.bot.as_deref_mut() {
                b.orders.manual_follow = manual;
            }
        }
    }

    /// `Mob::WipeHateList`: an engaged mob whose hate list ends up empty is no longer engaged.
    fn bot_wipe_hate_list(&mut self, bot: u16) {
        let engaged = self.entity.npcs.get(&bot).is_some_and(|n| n.is_engaged());
        if let Some(n) = self.entity.npcs.get_mut(&bot) {
            n.combat.hate.clear();
        }
        if engaged {
            self.ai_event_no_longer_engaged(bot);
        }
    }

    /// `bot_command_guard` (bot_guard.cpp:20)
    pub(crate) fn bot_command_guard(&mut self, id: u16, sep: &Sep) {
        self.bot_guard_or_hold(id, sep, true);
    }

    /// `bot_command_hold` (bot_hold.cpp:20)
    pub(crate) fn bot_command_hold(&mut self, id: u16, sep: &Sep) {
        self.bot_guard_or_hold(id, sep, false);
    }

    /// The two commands are one text: guard sets `m_guard_flag` and the guard point, hold `m_hold_flag`.
    fn bot_guard_or_hold(&mut self, id: u16, sep: &Sep, guard: bool) {
        let (handler, command) = if guard {
            ("bot_command_guard", "guard")
        } else {
            ("bot_command_hold", "hold")
        };
        if self.bot_alias_fail(id, handler, &sep.a(0), command) {
            return;
        }
        if is_help_or_usage(&sep.a(1)) {
            self.bot_msg(
                id,
                chat::WHITE,
                &format!(
                    "usage: {} ([option: clear]) [actionable: byname | ownergroup | ownerraid | namesgroup | healrotation | mmr | byclass | byrace | default: spawned] ([actionable_name])",
                    sep.a(0)
                ),
            );
            return;
        }
        let mut clear = false;
        let (mut ab_arg, mut name_arg) = (1, 2);
        if sep.a(1) == "clear" {
            clear = true;
            ab_arg += 1;
            name_arg += 1;
        }
        let a = sep.a(ab_arg);
        let class_race = a == "byclass" || a == "byrace";
        let next = sep.a(name_arg);
        let (t, sbl) = self.bot_populate_sbl(
            id,
            &a,
            abm::TARGET | abm::TYPE2,
            (!class_race).then_some(next.as_str()),
            if class_race { to_int(&next) as u16 } else { 0 },
        );
        if t == AbType::None {
            return;
        }
        for &b in &sbl {
            if guard {
                if clear {
                    if let Some(o) = self.bot_orders_mut(b) {
                        o.guard = false;
                    }
                } else if let Some(n) = self.entity.npcs.get_mut(&b) {
                    // Bot::SetGuardMode: StopMoving, m_GuardPoint = GetPosition(), SetGuardFlag()
                    crate::movement::stop_navigation(n);
                    n.save_guard_spot(n.position);
                    if let Some(s) = n.bot.as_deref_mut() {
                        s.orders.guard = true;
                    }
                }
            } else if let Some(o) = self.bot_orders_mut(b) {
                // Bot::SetHoldMode: SetHoldFlag()
                o.hold = !clear;
            }
        }
        if sbl.len() == 1 {
            let text = match (guard, clear) {
                (true, true) => "No longer guarding this position.",
                (true, false) => "Guarding this position.",
                (false, true) => "No longer holding my attacks.",
                (false, false) => "Holding my attacks.",
            };
            self.bot_raid_group_say(sbl[0], text);
        } else if guard {
            self.bot_msg(
                id,
                chat::WHITE,
                &format!(
                    "{} of your bots are {}guarding their positions.",
                    sbl.len(),
                    if clear { "no longer " } else { "" }
                ),
            );
        } else {
            self.bot_msg(
                id,
                chat::WHITE,
                &format!(
                    "{} of your bots are {}holding their attacks.",
                    sbl.len(),
                    if clear { "no longer " } else { "" }
                ),
            );
        }
    }

    /// `Mob::HasBotAttackFlag(target)` for a client: its character is in the target's flags (they run out
    /// after `bot_attack_flag_timer`, 10 s).
    fn has_bot_attack_flag(&mut self, client: u16, target: u16) -> bool {
        let Some(cid) = self.entity.clients.get(&client).map(|c| c.character_id) else {
            return false;
        };
        let now = crate::timer::current_time();
        let flags = &mut self.bot_commands.attack_flags;
        if let Some((_, started)) = flags.get(&target)
            && now.wrapping_sub(*started) >= ATTACK_FLAG_MS
        {
            flags.remove(&target);
        }
        flags.get(&target).is_some_and(|(l, _)| l.contains(&cid))
    }

    /// `Bot::ValidStateCheck(other)` (bot.cpp:12487)
    pub(super) fn bot_valid_state(&self, bot: u16, other: u16) -> bool {
        let Some(n) = self.entity.npcs.get(&bot) else {
            return false;
        };
        let Some(b) = n.bot.as_deref() else {
            return false;
        };
        !(b.stance == stance::PASSIVE
            || b.orders.hold
            || n.appearance == crate::npc::EA_DEAD
            || n.mob.buffs.feared
            || n.ai.is_feared()
            || n.mob.buffs.silenced
            || n.mob.buffs.amnesiac
            || n.current_hp < 0
            || !self.mob_in_group_or_raid(bot, other, false))
    }

    /// `bot_command_attack` (bot_attack.cpp:20)
    pub(crate) fn bot_command_attack(&mut self, id: u16, sep: &Sep) {
        if self.bot_alias_fail(id, "bot_command_attack", &sep.a(0), "attack") {
            return;
        }
        if is_help_or_usage(&sep.a(1)) {
            self.bot_msg(
                id,
                chat::WHITE,
                &format!(
                    "usage: <enemy_target> {} [actionable: byname | ownergroup | ownerraid | namesgroup | healrotation | mmr | byclass | byrace | default: spawned] ([actionable_name])",
                    sep.a(0)
                ),
            );
            self.bot_msg(
                id,
                chat::WHITE,
                "note: Orders bots to attack a designated target",
            );
            return;
        }
        // ActionableTarget::AsSingle_ByAttackable
        let target = self
            .cmd_target(id)
            .filter(|&t| t != id && self.is_attack_allowed(id, t));
        let Some(target) = target else {
            self.bot_msg(
                id,
                chat::YELLOW,
                "You must <target> an enemy to use this command",
            );
            return;
        };
        let tname = self.bot_mob_name(target).unwrap_or_default();
        if self.rules.b("Bots:BotsRequireLoS") && !self.do_los_checks(id, target) {
            self.bot_msg(
                id,
                chat::RED,
                "You must have Line of Sight to use this command.",
            );
            return;
        }
        let a1 = sep.a(1);
        let ab_arg = if a1.is_empty() {
            "spawned".to_string()
        } else {
            a1.clone()
        };
        let class_race = a1 == "byclass" || a1 == "byrace";
        let a2 = sep.a(2);
        let (t, sbl) = self.bot_populate_sbl(
            id,
            &ab_arg,
            abm::TYPE2,
            (!class_race).then_some(a2.as_str()),
            if class_race { to_int(&a2) as u16 } else { 0 },
        );
        if t == AbType::None {
            return;
        }
        if !self.has_bot_attack_flag(id, target) {
            let cid = self.entity.clients.get(&id).map_or(0, |c| c.character_id);
            let now = crate::timer::current_time();
            let e = self
                .bot_commands
                .attack_flags
                .entry(target)
                .or_insert_with(|| (vec![], now));
            e.0.push(cid);
            e.1 = now;
        }
        let (mut count, mut first) = (0usize, None);
        for &b in &sbl {
            if !self.bot_valid_state(b, id) {
                continue;
            }
            first.get_or_insert(b);
            count += 1;
            if let Some(o) = self.bot_orders_mut(b) {
                o.attack = true;
            }
        }
        if first.is_some() {
            let text = if count == 1 {
                format!("Attacking {tname}.")
            } else {
                format!("{} of your bots are attacking {tname}.", sbl.len())
            };
            self.bot_msg(id, chat::GREEN, &text);
        } else {
            self.bot_msg(
                id,
                chat::YELLOW,
                &format!("None of your bots are capable of attacking {tname}."),
            );
        }
    }
}
