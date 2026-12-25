//! `^healrotation` and its subcommands (zone/bot_commands/bot_heal_rotation.cpp) and the heal rotation rows of
//! `BotDatabase` (bot_database.cpp:1873-2160).

use super::chat;
use super::is_help_or_usage;
use crate::Server;
use crate::bot::heal_rotation::*;
use crate::gmcmd::{Sep, to_float, to_int};
use eq_db_repos::tables::{
    bot_heal_rotation_members::BotHealRotationMembers,
    bot_heal_rotation_targets::BotHealRotationTargets, bot_heal_rotations::BotHealRotations,
};

/// `HP_RATIO_DELTA`
const HP_RATIO_DELTA: f32 = 5.0;
const NOT_A_MEMBER: &str =
    "You must <target> or [name] a current member as a bot that you own to use this command";

impl Server {
    /// `MyBots::PopulateSBL_ByNamedBot`: the spawned bot of the client's character with this name.
    fn hr_named_bot(&self, owner: u16, name: &str) -> Option<u16> {
        if name.is_empty() {
            return None;
        }
        self.spawned_bots_of(owner)
            .into_iter()
            .find(|&b| self.bot_name_of(b).eq_ignore_ascii_case(name))
    }

    /// `MyBots::PopulateSBL_ByTargetedBot`: the client's target when it is one of its bots.
    fn hr_targeted_bot(&self, owner: u16) -> Option<u16> {
        self.bot_as_target(owner)
    }

    /// The named bot, else the targeted one.
    fn hr_named_or_targeted(&self, owner: u16, name: &str) -> Option<u16> {
        self.hr_named_bot(owner, name)
            .or_else(|| self.hr_targeted_bot(owner))
    }

    /// `EntityList::GetMob(name)`: a client or NPC by its name.
    fn hr_mob_by_name(&self, name: &str) -> Option<u16> {
        self.entity.by_name(name.as_bytes()).or_else(|| {
            self.entity
                .npcs
                .iter()
                .find(|(_, n)| n.name.eq_ignore_ascii_case(name.as_bytes()))
                .map(|(&id, _)| id)
        })
    }

    fn say(&mut self, c: u16, text: &str) {
        self.bot_msg(c, chat::WHITE, text);
    }

    /// The members' rotation of a bot.
    fn hr_id(&self, bot: u16) -> Option<u32> {
        self.heal_rotations.member_of(bot)
    }

    fn hr_on_off(on: bool) -> &'static str {
        if on { "on" } else { "off" }
    }

    /// `bot_command_heal_rotation`
    pub(crate) async fn bot_command_heal_rotation(&mut self, c: u16, sep: &Sep) {
        let list = [
            "healrotationadaptivetargeting",
            "healrotationaddmember",
            "healrotationaddtarget",
            "healrotationadjustcritical",
            "healrotationadjustsafe",
            "healrotationcastoverride",
            "healrotationchangeinterval",
            "healrotationclearhot",
            "healrotationcleartargets",
            "healrotationcreate",
            "healrotationdelete",
            "healrotationfastheals",
            "healrotationlist",
            "healrotationremovemember",
            "healrotationremovetarget",
            "healrotationresetlimits",
            "healrotationsave",
            "healrotationsethot",
            "healrotationstart",
            "healrotationstop",
        ];
        if self.bot_alias_fail(c, "bot_command_heal_rotation", &sep.a(0), "healrotation") {
            return;
        }
        self.bot_send_subcommands(c, "bot heal rotation", &list)
            .await;
    }

    /// The first part of the option commands (`adaptive targeting`, `casting override`, `fast heals`): the named bot
    /// and the option argument after it, else the targeted bot and the first argument. None after the message.
    fn hr_option_member(&mut self, c: u16, sep: &Sep) -> Option<(u16, String)> {
        let (member, arg) = match self.hr_named_bot(c, &sep.a(1)) {
            Some(b) => (b, sep.a(2)),
            None => (self.hr_targeted_bot(c)?, sep.a(1)),
        };
        Some((member, arg))
    }

    /// The common head: the member bot of the rotation (named at `arg`, else targeted), with the messages when there is
    /// none or it is in no rotation (`not_member` is the message of the command).
    fn hr_member(&mut self, c: u16, name: &str, not_member: &str) -> Option<(u16, u32)> {
        let Some(m) = self.hr_named_or_targeted(c, name) else {
            self.say(c, NOT_A_MEMBER);
            return None;
        };
        let Some(id) = self.hr_id(m) else {
            let n = self.bot_name_of(m);
            self.say(c, &not_member.replace("%s", &n));
            return None;
        };
        Some((m, id))
    }

    const CURRENT: &'static str = "%s is not a current member of a Heal Rotation";
    const A_MEMBER: &'static str = "%s is not a member of a Heal Rotation";

    /// `bot_command_heal_rotation_adaptive_targeting`
    pub(crate) fn bot_command_heal_rotation_adaptive_targeting(&mut self, c: u16, sep: &Sep) {
        if self.bot_alias_fail(
            c,
            "bot_command_heal_rotation_adaptive_targeting",
            &sep.a(0),
            "healrotationadaptivetargeting",
        ) {
            return;
        }
        if is_help_or_usage(&sep.a(1)) {
            self.say(
                c,
                &format!(
                    "usage: (<target_member>) {} ([member_name]) ([option: on | off])",
                    sep.a(0)
                ),
            );
            return;
        }
        let Some((m, arg)) = self.hr_option_member(c, sep) else {
            self.say(c, NOT_A_MEMBER);
            return;
        };
        let name = self.bot_name_of(m);
        let Some(id) = self.hr_id(m) else {
            self.say(c, &Self::CURRENT.replace("%s", &name));
            return;
        };
        let mut on = false;
        if arg == "on" {
            on = true;
        } else if arg != "off" {
            let cur = self
                .heal_rotations
                .get(id)
                .is_some_and(|r| r.adaptive_targeting);
            self.say(
                c,
                &format!(
                    "Adaptive targeting is currently '{}' for {name}'s Heal Rotation",
                    Self::hr_on_off(cur)
                ),
            );
            return;
        }
        if let Some(r) = self.hr_rotation(id) {
            r.adaptive_targeting = on;
        }
        self.say(
            c,
            &format!(
                "Adaptive targeting is now '{}' for {name}'s Heal Rotation",
                Self::hr_on_off(on)
            ),
        );
    }

    /// `bot_command_heal_rotation_add_member`
    pub(crate) fn bot_command_heal_rotation_add_member(&mut self, c: u16, sep: &Sep) {
        if self.bot_alias_fail(
            c,
            "bot_command_heal_rotation_add_member",
            &sep.a(0),
            "healrotationaddmember",
        ) {
            return;
        }
        if is_help_or_usage(&sep.a(1)) {
            self.say(
                c,
                &format!(
                    "usage: (<target_member>) {} [new_member_name] ([member_name])",
                    sep.a(0)
                ),
            );
            return;
        }
        let Some(new_member) = self.hr_named_bot(c, &sep.a(1)) else {
            self.say(
                c,
                "You must [name] a new member as a bot that you own to use this command",
            );
            return;
        };
        let new_name = self.bot_name_of(new_member);
        if self.hr_id(new_member).is_some() {
            self.say(c, &format!("{new_name} is already a current member of a Heal Rotation and can not join another one"));
            return;
        }
        let Some(cur) = self.hr_named_or_targeted(c, &sep.a(2)) else {
            self.say(c, NOT_A_MEMBER);
            return;
        };
        let Some(id) = self.hr_id(cur) else {
            let n = self.bot_name_of(cur);
            self.say(c, &Self::CURRENT.replace("%s", &n));
            return;
        };
        if !self.bot_join_heal_rotation_member_pool(new_member, id) {
            self.say(
                c,
                &format!("Failed to add {new_name} as a current member of this Heal Rotation"),
            );
            return;
        }
        self.say(
            c,
            &format!("Successfully added {new_name} as a current member of this Heal Rotation"),
        );
    }

    /// `bot_command_heal_rotation_add_target`
    pub(crate) fn bot_command_heal_rotation_add_target(&mut self, c: u16, sep: &Sep) {
        if self.bot_alias_fail(
            c,
            "bot_command_heal_rotation_add_target",
            &sep.a(0),
            "healrotationaddtarget",
        ) {
            return;
        }
        if is_help_or_usage(&sep.a(1)) {
            self.say(
                c,
                &format!(
                    "usage: (<target_member>) {} [heal_target_name] ([member_name])",
                    sep.a(0)
                ),
            );
            return;
        }
        let Some((cur, id)) = self.hr_member(c, &sep.a(2), Self::A_MEMBER) else {
            return;
        };
        let cur_name = self.bot_name_of(cur);
        let Some(target) = self.hr_mob_by_name(&sep.a(1)) else {
            self.say(c, &format!("No target exists by the name '{}'", sep.a(1)));
            return;
        };
        let tname = self.bot_clean_name(target);
        if self.heal_rotation_view(target).is_none() {
            self.say(
                c,
                &format!("{tname}'s entity type is not an allowable heal target"),
            );
            return;
        }
        if !self.mob_join_heal_rotation_target_pool(target, id) {
            self.say(
                c,
                &format!("Failed to add heal target with a name of '{tname}'"),
            );
            return;
        }
        self.say(
            c,
            &format!("Successfully added heal target {tname} to {cur_name}'s Heal Rotation"),
        );
    }

    /// `bot_command_heal_rotation_adjust_critical` / `_safe`: `critical` picks which.
    fn hr_adjust(&mut self, c: u16, sep: &Sep, critical: bool) {
        let (handler, command) = if critical {
            (
                "bot_command_heal_rotation_adjust_critical",
                "healrotationadjustcritical",
            )
        } else {
            (
                "bot_command_heal_rotation_adjust_safe",
                "healrotationadjustsafe",
            )
        };
        if self.bot_alias_fail(c, handler, &sep.a(0), command) {
            return;
        }
        if is_help_or_usage(&sep.a(1)) {
            self.say(
                c,
                &format!(
                    "usage: (<target_member>) {} [armor_type] [value: {:.1}-{:.1} | + | -] ([member_name])",
                    sep.a(0),
                    CRITICAL_HP_RATIO_BASE,
                    SAFE_HP_RATIO_BASE
                ),
            );
            self.say(
                c,
                &format!(
                    "armor_types: {}(Base), {}(Cloth), {}(Leather), {}(Chain), {}(Plate)",
                    ARMOR_TYPE_UNKNOWN,
                    ARMOR_TYPE_CLOTH,
                    ARMOR_TYPE_LEATHER,
                    ARMOR_TYPE_CHAIN,
                    ARMOR_TYPE_PLATE
                ),
            );
            return;
        }
        let value_arg = sep.a(2);
        // uint8 armor_type_value = 255; if IsNumber: ToInt (narrowed to uint8)
        let armor: u8 = if sep.is_number(1) {
            to_int(&sep.a(1)) as u8
        } else {
            255
        };
        if armor > ARMOR_TYPE_PLATE {
            self.say(
                c,
                &format!(
                    "You must specify a valid [armor_type: {}-{}] to use this command",
                    ARMOR_TYPE_UNKNOWN, ARMOR_TYPE_PLATE
                ),
            );
            return;
        }
        let Some((cur, id)) = self.hr_member(c, &sep.a(3), Self::CURRENT) else {
            return;
        };
        let name = self.bot_name_of(cur);
        let (current, other) = {
            let Some(r) = self.heal_rotations.get(id) else {
                return;
            };
            if critical {
                (
                    r.armor_type_critical_hp_ratio(armor),
                    r.armor_type_safe_hp_ratio(armor),
                )
            } else {
                (
                    r.armor_type_safe_hp_ratio(armor),
                    r.armor_type_critical_hp_ratio(armor),
                )
            }
        };
        let mut ratio = if critical {
            CRITICAL_HP_RATIO_BASE
        } else {
            SAFE_HP_RATIO_BASE
        };
        if sep.is_number(2) {
            ratio = to_float(&value_arg);
        } else if value_arg == "+" {
            ratio = current + HP_RATIO_DELTA;
        } else if value_arg == "-" {
            ratio = current - HP_RATIO_DELTA;
        }
        ratio = ratio.clamp(CRITICAL_HP_RATIO_ABS, SAFE_HP_RATIO_ABS);
        let ok = self.hr_rotation(id).is_some_and(|r| {
            if critical {
                r.set_armor_type_critical_hp_ratio(armor, ratio)
            } else {
                r.set_armor_type_safe_hp_ratio(armor, ratio)
            }
        });
        if !ok {
            let text = if critical {
                format!(
                    "Critical value {ratio:.1}%({armor}) exceeds safe value {other:.1}%({armor}) for {name}'s Heal Rotation"
                )
            } else {
                format!(
                    "Safe value {ratio:.1}%({armor}) does not exceed critical value {other:.1}%({armor}) for {name}'s Heal Rotation"
                )
            };
            self.say(c, &text);
            return;
        }
        let now = self.heal_rotations.get(id).map_or(0.0, |r| {
            if critical {
                r.armor_type_critical_hp_ratio(armor)
            } else {
                r.armor_type_safe_hp_ratio(armor)
            }
        });
        let kind = if critical { "critical" } else { "safe" };
        self.say(
            c,
            &format!(
                "Class Armor Type {armor} {kind} value {now:.1}% set for {name}'s Heal Rotation"
            ),
        );
    }

    pub(crate) fn bot_command_heal_rotation_adjust_critical(&mut self, c: u16, sep: &Sep) {
        self.hr_adjust(c, sep, true);
    }

    pub(crate) fn bot_command_heal_rotation_adjust_safe(&mut self, c: u16, sep: &Sep) {
        self.hr_adjust(c, sep, false);
    }

    /// `bot_command_heal_rotation_casting_override`
    pub(crate) fn bot_command_heal_rotation_casting_override(&mut self, c: u16, sep: &Sep) {
        if self.bot_alias_fail(
            c,
            "bot_command_heal_rotation_casting_override",
            &sep.a(0),
            "healrotationcastingoverride",
        ) {
            return;
        }
        if is_help_or_usage(&sep.a(1)) {
            self.say(
                c,
                &format!(
                    "usage: (<target_member>) {} ([member_name]) ([option: on | off])",
                    sep.a(0)
                ),
            );
            return;
        }
        let Some((m, arg)) = self.hr_option_member(c, sep) else {
            self.say(c, NOT_A_MEMBER);
            return;
        };
        let name = self.bot_name_of(m);
        let Some(id) = self.hr_id(m) else {
            self.say(c, &Self::CURRENT.replace("%s", &name));
            return;
        };
        let mut on = false;
        if arg == "on" {
            on = true;
        } else if arg != "off" {
            let cur = self
                .heal_rotations
                .get(id)
                .is_some_and(|r| r.casting_override);
            self.say(
                c,
                &format!(
                    "Casting override is currently '{}' for {name}'s Heal Rotation",
                    Self::hr_on_off(cur)
                ),
            );
            return;
        }
        if let Some(r) = self.hr_rotation(id) {
            r.casting_override = on;
        }
        self.say(
            c,
            &format!(
                "Casting override is now '{}' for {name}'s Heal Rotation",
                Self::hr_on_off(on)
            ),
        );
    }

    /// `bot_command_heal_rotation_change_interval`
    pub(crate) fn bot_command_heal_rotation_change_interval(&mut self, c: u16, sep: &Sep) {
        if self.bot_alias_fail(
            c,
            "bot_command_heal_rotation_change_interval",
            &sep.a(0),
            "healrotationchangeinterval",
        ) {
            return;
        }
        if is_help_or_usage(&sep.a(1)) {
            self.say(
                c,
                &format!(
                    "usage: (<target_member>) {} ([member_name]) ([interval={}: {}-{}(seconds)])",
                    sep.a(0),
                    CASTING_CYCLE_DEFAULT_INTERVAL / 1000,
                    CASTING_CYCLE_MINIMUM_INTERVAL / 1000,
                    CASTING_CYCLE_MAXIMUM_INTERVAL / 1000
                ),
            );
            return;
        }
        let Some((m, arg)) = self.hr_option_member(c, sep) else {
            self.say(c, NOT_A_MEMBER);
            return;
        };
        let name = self.bot_name_of(m);
        let Some(id) = self.hr_id(m) else {
            self.say(c, &Self::CURRENT.replace("%s", &name));
            return;
        };
        let plural = |s: u32| if s == 1 { "" } else { "s" };
        if arg.is_empty() {
            let s = self.heal_rotations.get(id).map_or(0, |r| r.interval_s());
            self.say(
                c,
                &format!(
                    "Casting interval is currently '{s}' second{} for {name}'s Heal Rotation",
                    plural(s)
                ),
            );
            return;
        }
        let mut s = to_int(&arg) as u32;
        if !(CASTING_CYCLE_MINIMUM_INTERVAL / 1000..=CASTING_CYCLE_MAXIMUM_INTERVAL / 1000)
            .contains(&s)
        {
            s = CASTING_CYCLE_DEFAULT_INTERVAL / 1000;
        }
        if let Some(r) = self.hr_rotation(id) {
            r.set_interval_s(s);
        }
        let s = self.heal_rotations.get(id).map_or(0, |r| r.interval_s());
        self.say(
            c,
            &format!(
                "Casting interval is now '{s}' second{} for {name}'s Heal Rotation",
                plural(s)
            ),
        );
    }

    /// `bot_command_heal_rotation_clear_hot`
    pub(crate) fn bot_command_heal_rotation_clear_hot(&mut self, c: u16, sep: &Sep) {
        if self.bot_alias_fail(
            c,
            "bot_command_heal_rotation_clear_hot",
            &sep.a(0),
            "healrotationclearhot",
        ) {
            return;
        }
        if is_help_or_usage(&sep.a(1)) {
            self.say(
                c,
                &format!("usage: (<target_member>) {} ([member_name])", sep.a(0)),
            );
            return;
        }
        let Some((m, id)) = self.hr_member(c, &sep.a(1), Self::CURRENT) else {
            return;
        };
        let name = self.bot_name_of(m);
        if let Some(r) = self.hr_rotation(id) {
            r.clear_hot_target();
        }
        // (the failure message is followed by the success one upstream, as ClearHOTTarget cannot fail)
        self.say(
            c,
            &format!("Succeeded in clearing {name}'s Heal Rotation HOT"),
        );
    }

    /// `bot_command_heal_rotation_clear_targets`
    pub(crate) fn bot_command_heal_rotation_clear_targets(&mut self, c: u16, sep: &Sep) {
        if self.bot_alias_fail(
            c,
            "bot_command_heal_rotation_clear_targets",
            &sep.a(0),
            "healrotationcleartargets",
        ) {
            return;
        }
        if is_help_or_usage(&sep.a(1)) {
            self.say(
                c,
                &format!("usage: (<target_member>) {} ([member_name])", sep.a(0)),
            );
            return;
        }
        let Some((m, id)) = self.hr_member(c, &sep.a(1), Self::A_MEMBER) else {
            return;
        };
        let name = self.bot_name_of(m);
        if !self.hr_clear_target_pool(id) {
            self.say(
                c,
                &format!("Failed to clear all targets from {name}'s Heal Rotation"),
            );
            return;
        }
        self.say(
            c,
            &format!("All targets have been cleared from {name}'s Heal Rotation"),
        );
    }

    /// `bot_command_heal_rotation_delete`
    pub(crate) async fn bot_command_heal_rotation_delete(&mut self, c: u16, sep: &Sep) {
        if self.bot_alias_fail(
            c,
            "bot_command_heal_rotation_delete",
            &sep.a(0),
            "healrotationdelete",
        ) {
            return;
        }
        if is_help_or_usage(&sep.a(1)) {
            self.say(
                c,
                &format!(
                    "usage: (<target_member>) {} ([option: all]) ([member_name])",
                    sep.a(0)
                ),
            );
            return;
        }
        let (all, name_arg) = if sep.a(1).eq_ignore_ascii_case("all") {
            (true, 2)
        } else {
            (false, 1)
        };
        if all {
            let cid = self.entity.clients.get(&c).map_or(0, |x| x.character_id);
            self.db_delete_all_heal_rotations(cid).await;
            return;
        }
        let Some(m) = self.hr_named_or_targeted(c, &sep.a(name_arg)) else {
            self.say(c, NOT_A_MEMBER);
            return;
        };
        let bot_id = self
            .entity
            .npcs
            .get(&m)
            .and_then(|n| n.bot.as_deref())
            .map_or(0, |b| b.bot_id);
        if !self.db_delete_heal_rotation(bot_id).await {
            return;
        }
        let name = self.bot_name_of(m);
        self.say(c, &format!("Succeeded in deleting {name}'s heal rotation"));
    }

    /// `bot_command_heal_rotation_fast_heals`
    pub(crate) fn bot_command_heal_rotation_fast_heals(&mut self, c: u16, sep: &Sep) {
        if self.bot_alias_fail(
            c,
            "bot_command_heal_rotation_fast_heals",
            &sep.a(0),
            "healrotationfastheals",
        ) {
            return;
        }
        if is_help_or_usage(&sep.a(1)) {
            self.say(
                c,
                &format!(
                    "usage: (<target_member>) {} ([member_name]) ([option: on | off])",
                    sep.a(0)
                ),
            );
            return;
        }
        let Some((m, arg)) = self.hr_option_member(c, sep) else {
            self.say(c, NOT_A_MEMBER);
            return;
        };
        let name = self.bot_name_of(m);
        let Some(id) = self.hr_id(m) else {
            self.say(c, &Self::CURRENT.replace("%s", &name));
            return;
        };
        let mut on = false;
        if arg == "on" {
            on = true;
        } else if arg != "off" {
            let cur = self.heal_rotations.get(id).is_some_and(|r| r.fast_heals);
            self.say(
                c,
                &format!(
                    "Fast heals are currently '{}' for {name}'s Heal Rotation",
                    Self::hr_on_off(cur)
                ),
            );
            return;
        }
        if let Some(r) = self.hr_rotation(id) {
            r.fast_heals = on;
        }
        self.say(
            c,
            &format!(
                "Fast heals are now '{}' for {name}'s Heal Rotation",
                Self::hr_on_off(on)
            ),
        );
    }

    /// `bot_command_heal_rotation_list`
    pub(crate) fn bot_command_heal_rotation_list(&mut self, c: u16, sep: &Sep) {
        if self.bot_alias_fail(
            c,
            "bot_command_heal_rotation_list",
            &sep.a(0),
            "healrotationlist",
        ) {
            return;
        }
        if is_help_or_usage(&sep.a(1)) {
            self.say(
                c,
                &format!("usage: (<target_member>) {} ([member_name])", sep.a(0)),
            );
            return;
        }
        let Some((_, id)) = self.hr_member(c, &sep.a(1), Self::CURRENT) else {
            return;
        };
        let Some(r) = self.heal_rotations.get(id).cloned() else {
            return;
        };
        let state = |b: bool| if b { "active" } else { "inactive" };
        let hot = r
            .hot_target
            .map_or("null".to_string(), |t| self.bot_clean_name(t));
        self.say(c, "Heal Rotation Settings:");
        self.say(c, &format!("Current state: {}", state(r.is_active())));
        self.say(c, &format!("Casting interval: {} seconds", r.interval_s()));
        self.say(
            c,
            &format!("Fast heals: '{}'", Self::hr_on_off(r.fast_heals)),
        );
        self.say(
            c,
            &format!(
                "Adaptive targeting: '{}'",
                Self::hr_on_off(r.adaptive_targeting)
            ),
        );
        self.say(
            c,
            &format!(
                "Casting override: '{}'",
                Self::hr_on_off(r.casting_override)
            ),
        );
        self.say(c, &format!("HOT state: {}", state(r.is_hot_active())));
        self.say(c, &format!("HOT target: {hot}"));
        for (label, a) in [
            ("Base", ARMOR_TYPE_UNKNOWN),
            ("Cloth", ARMOR_TYPE_CLOTH),
            ("Leather", ARMOR_TYPE_LEATHER),
            ("Chain", ARMOR_TYPE_CHAIN),
            ("Plate", ARMOR_TYPE_PLATE),
        ] {
            self.say(
                c,
                &format!(
                    "{label} hp limits - critical: {:.1}%, safe: {:.1}%",
                    r.armor_type_critical_hp_ratio(a),
                    r.armor_type_safe_hp_ratio(a)
                ),
            );
        }
        self.say(c, "Heal Rotation Members:");
        for (i, m) in r.member_pool.iter().enumerate() {
            let n = self.bot_clean_name(*m);
            self.say(c, &format!("({}) {n}", i + 1));
        }
        if r.member_pool.is_empty() {
            self.say(c, "(0) None");
        }
        self.say(c, "Heal Rotation Targets:");
        for (i, t) in r.target_pool.iter().enumerate() {
            let n = self.bot_clean_name(*t);
            self.say(c, &format!("({}) {n}", i + 1));
        }
        if r.target_pool.is_empty() {
            self.say(c, "(0) None");
        }
    }

    /// `bot_command_heal_rotation_remove_member`
    pub(crate) fn bot_command_heal_rotation_remove_member(&mut self, c: u16, sep: &Sep) {
        if self.bot_alias_fail(
            c,
            "bot_command_heal_rotation_remove_member",
            &sep.a(0),
            "healrotationremovemember",
        ) {
            return;
        }
        if is_help_or_usage(&sep.a(1)) {
            self.say(
                c,
                &format!("usage: (<target_member>) {} ([member_name])", sep.a(0)),
            );
            return;
        }
        let Some((m, _)) = self.hr_member(c, &sep.a(1), Self::CURRENT) else {
            return;
        };
        let name = self.bot_name_of(m);
        if !self.bot_leave_heal_rotation_member_pool(m) {
            self.say(
                c,
                &format!("Failed to remove {name} from their Heal Rotation"),
            );
            return;
        }
        self.say(
            c,
            &format!("{name} has been removed from their Heal Rotation"),
        );
    }

    /// `bot_command_heal_rotation_remove_target`
    pub(crate) fn bot_command_heal_rotation_remove_target(&mut self, c: u16, sep: &Sep) {
        if self.bot_alias_fail(
            c,
            "bot_command_heal_rotation_remove_target",
            &sep.a(0),
            "healrotationremovetarget",
        ) {
            return;
        }
        if is_help_or_usage(&sep.a(1)) {
            self.say(
                c,
                &format!(
                    "usage: (<target_member>) {} [heal_target_name] ([member_name])",
                    sep.a(0)
                ),
            );
            return;
        }
        let Some((m, id)) = self.hr_member(c, &sep.a(2), Self::CURRENT) else {
            return;
        };
        let name = self.bot_name_of(m);
        let Some(target) = self.hr_mob_by_name(&sep.a(1)) else {
            self.say(c, &format!("No target exists by the name '{}'", sep.a(1)));
            return;
        };
        let tname = self.bot_clean_name(target);
        let in_pool = self
            .heal_rotations
            .get(id)
            .is_some_and(|r| r.is_target_in_pool(target));
        if !in_pool || !self.mob_leave_heal_rotation_target_pool(target) {
            self.say(
                c,
                &format!("Failed to remove heal target with a name of '{tname}'"),
            );
            return;
        }
        self.say(
            c,
            &format!("Successfully removed heal target {tname} from {name}'s Heal Rotation"),
        );
    }

    /// `bot_command_heal_rotation_reset_limits`
    pub(crate) fn bot_command_heal_rotation_reset_limits(&mut self, c: u16, sep: &Sep) {
        if self.bot_alias_fail(
            c,
            "bot_command_heal_rotation_reset_limits",
            &sep.a(0),
            "healrotationresetlimits",
        ) {
            return;
        }
        if is_help_or_usage(&sep.a(1)) {
            self.say(
                c,
                &format!("usage: (<target_member>) {} ([member_name])", sep.a(0)),
            );
            return;
        }
        let Some((m, id)) = self.hr_member(c, &sep.a(1), Self::CURRENT) else {
            return;
        };
        if let Some(r) = self.hr_rotation(id) {
            r.reset_armor_type_hp_limits();
        }
        let name = self.bot_name_of(m);
        self.say(c, &format!("Class Armor Type HP limit criteria has been set to default values for {name}'s Heal Rotation"));
    }

    /// `bot_command_heal_rotation_save`
    pub(crate) async fn bot_command_heal_rotation_save(&mut self, c: u16, sep: &Sep) {
        if self.bot_alias_fail(
            c,
            "bot_command_heal_rotation_save",
            &sep.a(0),
            "healrotationsave",
        ) {
            return;
        }
        if is_help_or_usage(&sep.a(1)) {
            self.say(
                c,
                &format!("usage: (<target_member>) {} ([member_name])", sep.a(0)),
            );
            return;
        }
        let Some((m, id)) = self.hr_member(c, &sep.a(1), Self::CURRENT) else {
            return;
        };
        let name = self.bot_name_of(m);
        let Some((ok, member_fail, target_fail)) = self.db_save_heal_rotation(m, id).await else {
            return;
        };
        if !ok {
            return;
        }
        if member_fail {
            self.say(c, "Failed to save heal rotation members");
        }
        if target_fail {
            self.say(c, "Failed to save heal rotation targets");
        }
        self.say(c, &format!("Succeeded in saving {name}'s heal rotation"));
    }

    /// `bot_command_heal_rotation_set_hot`
    pub(crate) fn bot_command_heal_rotation_set_hot(&mut self, c: u16, sep: &Sep) {
        if self.bot_alias_fail(
            c,
            "bot_command_heal_rotation_set_hot",
            &sep.a(0),
            "healrotationsethot",
        ) {
            return;
        }
        if is_help_or_usage(&sep.a(1)) {
            self.say(
                c,
                &format!(
                    "usage: (<target_member>) {} [heal_override_target_name] ([member_name])",
                    sep.a(0)
                ),
            );
            return;
        }
        let Some((m, id)) = self.hr_member(c, &sep.a(2), Self::A_MEMBER) else {
            return;
        };
        let name = self.bot_name_of(m);
        let Some(hot) = self.hr_mob_by_name(&sep.a(1)) else {
            self.say(c, &format!("No target exists by the name '{}'", sep.a(1)));
            return;
        };
        let hname = self.bot_clean_name(hot);
        if !self
            .heal_rotations
            .get(id)
            .is_some_and(|r| r.is_target_in_pool(hot))
        {
            self.say(
                c,
                &format!("{hname} is not a target in {name}'s Heal Rotation"),
            );
            return;
        }
        if !self.hr_rotation(id).is_some_and(|r| r.set_hot_target(hot)) {
            self.say(
                c,
                &format!("Failed to set {hname} as the HOT in {name}'s Heal Rotation"),
            );
            return;
        }
        self.say(
            c,
            &format!("Succeeded in setting {hname} as the HOT in {name}'s Heal Rotation"),
        );
    }

    /// `bot_command_heal_rotation_start`
    pub(crate) fn bot_command_heal_rotation_start(&mut self, c: u16, sep: &Sep) {
        if self.bot_alias_fail(
            c,
            "bot_command_heal_rotation_start",
            &sep.a(0),
            "healrotationstart",
        ) {
            return;
        }
        if is_help_or_usage(&sep.a(1)) {
            self.say(
                c,
                &format!("usage: (<target_member>) {} ([member_name])", sep.a(0)),
            );
            return;
        }
        let Some((m, id)) = self.hr_member(c, &sep.a(1), Self::CURRENT) else {
            return;
        };
        let name = self.bot_name_of(m);
        if self.heal_rotations.get(id).is_some_and(|r| r.is_active()) {
            self.say(c, &format!("{name}'s Heal Rotation is already active"));
            return;
        }
        if !self.hr_rotation(id).is_some_and(|r| r.start()) {
            self.say(c, &format!("Failed to start {name}'s Heal Rotation"));
            return;
        }
        self.say(c, &format!("{name}'s Heal Rotation is now active"));
    }

    /// `bot_command_heal_rotation_stop`
    pub(crate) fn bot_command_heal_rotation_stop(&mut self, c: u16, sep: &Sep) {
        if self.bot_alias_fail(
            c,
            "bot_command_heal_rotation_stop",
            &sep.a(0),
            "healrotationstop",
        ) {
            return;
        }
        if is_help_or_usage(&sep.a(1)) {
            self.say(
                c,
                &format!("usage: (<target_member>) {} ([member_name])", sep.a(0)),
            );
            return;
        }
        let Some((m, id)) = self.hr_member(c, &sep.a(1), Self::CURRENT) else {
            return;
        };
        let name = self.bot_name_of(m);
        if !self.heal_rotations.get(id).is_some_and(|r| r.is_active()) {
            self.say(c, &format!("{name}'s Heal Rotation is already inactive"));
            return;
        }
        if let Some(r) = self.hr_rotation(id) {
            r.stop();
        }
        self.say(c, &format!("{name}'s Heal Rotation is now inactive"));
    }

    /// `bot_command_heal_rotation_create`
    pub(crate) async fn bot_command_heal_rotation_create(&mut self, c: u16, sep: &Sep) {
        if self.bot_alias_fail(
            c,
            "bot_command_heal_rotation_create",
            &sep.a(0),
            "healrotationcreate",
        ) {
            return;
        }
        if is_help_or_usage(&sep.a(1)) {
            self.say(
                c,
                &format!(
                    "usage: (<target_creator>) {} ([creator_name]) ([interval={}: {}-{}(seconds)] [fastheals=off: on | off] [adaptivetargeting=off: on | off] [castingoverride=off: on | off])",
                    sep.a(0),
                    CASTING_CYCLE_DEFAULT_INTERVAL / 1000,
                    CASTING_CYCLE_MINIMUM_INTERVAL / 1000,
                    CASTING_CYCLE_MAXIMUM_INTERVAL / 1000
                ),
            );
            return;
        }
        let (creator, base) = match self.hr_named_bot(c, &sep.a(1)) {
            Some(b) => (b, 2),
            None => match self.hr_targeted_bot(c) {
                Some(b) => (b, 1),
                None => {
                    self.say(c, "You must <target> or [name] a creator as a bot that you own to use this command");
                    return;
                }
            },
        };
        let (interval_arg, fast_arg, adaptive_arg, override_arg) = (
            sep.a(base),
            sep.a(base + 1),
            sep.a(base + 2),
            sep.a(base + 3),
        );
        let cname = self.bot_name_of(creator);
        if self.hr_id(creator).is_some() {
            self.say(
                c,
                &format!("{cname} is already a current member of a Heal Rotation"),
            );
            return;
        }
        let mut interval_s = CASTING_CYCLE_DEFAULT_INTERVAL / 1000;
        let (mut fast, mut adaptive, mut over) = (false, false, false);
        if override_arg == "on" || override_arg == "off" {
            over = override_arg == "on";
            adaptive = adaptive_arg == "on";
            fast = fast_arg == "on";
            interval_s = to_int(&interval_arg) as u32;
        }
        if !(CASTING_CYCLE_MINIMUM_INTERVAL / 1000..=CASTING_CYCLE_MAXIMUM_INTERVAL / 1000)
            .contains(&interval_s)
        {
            interval_s = CASTING_CYCLE_DEFAULT_INTERVAL / 1000;
        }
        if !self.bot_create_heal_rotation(creator, interval_s * 1000, fast, adaptive, over) {
            self.say(
                c,
                &format!("Failed to add {cname} as a current member to a new Heal Rotation"),
            );
            return;
        }
        let Some(id) = self.hr_id(creator) else {
            return;
        };
        let bot_id = self
            .entity
            .npcs
            .get(&creator)
            .and_then(|n| n.bot.as_deref())
            .map_or(0, |b| b.bot_id);
        let Some((members, targets, member_fail, target_fail)) =
            self.db_load_heal_rotation(bot_id, id).await
        else {
            self.say(
                c,
                &format!("Successfully added {cname} as a current member to a new Heal Rotation"),
            );
            return;
        };
        if !member_fail {
            let spawned = self.spawned_bots_of(c);
            for m in members {
                if m == 0 || m == bot_id {
                    continue;
                }
                let found = spawned.iter().copied().find(|&b| {
                    self.entity
                        .npcs
                        .get(&b)
                        .and_then(|n| n.bot.as_deref())
                        .is_some_and(|x| x.bot_id == m)
                });
                match found {
                    Some(b) => {
                        if !self.bot_join_heal_rotation_member_pool(b, id) {
                            let n = self.bot_name_of(b);
                            self.say(c, &format!("Failed to add member '{n}'"));
                        }
                    }
                    None => self.say(c, &format!("Could not locate member with bot id '{m}'")),
                }
            }
        }
        if !target_fail {
            for t in targets {
                if t.is_empty() {
                    continue;
                }
                let Some(mob) = self.hr_mob_by_name(&t) else {
                    self.say(c, &format!("Could not locate target '{t}'"));
                    continue;
                };
                if !self.mob_join_heal_rotation_target_pool(mob, id) {
                    let n = self.bot_clean_name(mob);
                    self.say(c, &format!("Failed to add target '{n}'"));
                }
            }
        }
        self.say(c, &format!("Successfully loaded {cname}'s Heal Rotation"));
    }

    // ---- BotDatabase --------------------------------------------------------------------------------------------

    /// `BotDatabase::DeleteHealRotation(creator_id)`
    pub(crate) async fn db_delete_heal_rotation(&self, creator_id: u32) -> bool {
        if creator_id == 0 {
            return false;
        }
        let Ok(mut conn) = self.db.conn().await else {
            return false;
        };
        let rows = self
            .db
            .repo::<BotHealRotations>()
            .get_where(&mut conn, &format!("`bot_id` = {creator_id} LIMIT 1"))
            .await
            .unwrap_or_default();
        let Some(index) = rows
            .first()
            .map(|e| e.heal_rotation_index)
            .filter(|&i| i != 0)
        else {
            return true;
        };
        let w = format!("`heal_rotation_index` = {index}");
        crate::db::ok(
            self.db
                .repo::<BotHealRotationTargets>()
                .delete_where(&mut conn, &w)
                .await,
            "heal rotation targets delete",
        );
        crate::db::ok(
            self.db
                .repo::<BotHealRotationMembers>()
                .delete_where(&mut conn, &w)
                .await,
            "heal rotation members delete",
        );
        crate::db::ok(
            self.db
                .repo::<BotHealRotations>()
                .delete_where(&mut conn, &w)
                .await,
            "heal rotation delete",
        );
        true
    }

    /// `BotDatabase::DeleteAllHealRotations(owner_id)`
    pub(crate) async fn db_delete_all_heal_rotations(&self, owner_id: u32) -> bool {
        if owner_id == 0 {
            return false;
        }
        let Ok(mut conn) = self.db.conn().await else {
            return false;
        };
        let rows = self
            .db
            .repo::<BotHealRotations>()
            .get_where(
                &mut conn,
                &format!(
                    "`bot_id` IN (SELECT `bot_id` FROM `{}` WHERE `owner_id` = {owner_id})",
                    self.db.t("bot_data")
                ),
            )
            .await
            .unwrap_or_default();
        drop(conn);
        for e in rows {
            self.db_delete_heal_rotation(e.bot_id).await;
        }
        true
    }

    /// `BotDatabase::LoadHealRotation`: the saved settings go on rotation `rotation` of the creator `bot_id`; None
    /// without a saved rotation, else (members' bot ids, target names, member failed, target failed).
    pub(crate) async fn db_load_heal_rotation(
        &mut self,
        bot_id: u32,
        rotation: u32,
    ) -> Option<(Vec<u32>, Vec<String>, bool, bool)> {
        if bot_id == 0 {
            return None;
        }
        let mut conn = self.db.conn().await.ok()?;
        let rows = self
            .db
            .repo::<BotHealRotations>()
            .get_where(&mut conn, &format!("`bot_id` = {bot_id} LIMIT 1"))
            .await
            .ok()?;
        let e = rows
            .into_iter()
            .next()
            .filter(|e| e.heal_rotation_index != 0)?;
        if let Some(r) = self.heal_rotations.by_id_mut(rotation) {
            r.set_interval_s(e.interval_);
            r.fast_heals = e.fast_heals != 0;
            r.adaptive_targeting = e.adaptive_targeting != 0;
            r.casting_override = e.casting_override != 0;
            r.set_armor_type_safe_hp_ratio(ARMOR_TYPE_UNKNOWN, e.safe_hp_base);
            r.set_armor_type_safe_hp_ratio(ARMOR_TYPE_CLOTH, e.safe_hp_cloth);
            r.set_armor_type_safe_hp_ratio(ARMOR_TYPE_LEATHER, e.safe_hp_leather);
            r.set_armor_type_safe_hp_ratio(ARMOR_TYPE_CHAIN, e.safe_hp_chain);
            r.set_armor_type_safe_hp_ratio(ARMOR_TYPE_PLATE, e.safe_hp_plate);
            r.set_armor_type_critical_hp_ratio(ARMOR_TYPE_UNKNOWN, e.critical_hp_base);
            r.set_armor_type_critical_hp_ratio(ARMOR_TYPE_CLOTH, e.critical_hp_cloth);
            r.set_armor_type_critical_hp_ratio(ARMOR_TYPE_LEATHER, e.critical_hp_leather);
            r.set_armor_type_critical_hp_ratio(ARMOR_TYPE_CHAIN, e.critical_hp_chain);
            r.set_armor_type_critical_hp_ratio(ARMOR_TYPE_PLATE, e.critical_hp_plate);
        }
        let w = format!("`heal_rotation_index` = {}", e.heal_rotation_index);
        let members = self
            .db
            .repo::<BotHealRotationMembers>()
            .get_where(&mut conn, &w)
            .await;
        let targets = self
            .db
            .repo::<BotHealRotationTargets>()
            .get_where(&mut conn, &w)
            .await;
        Some((
            members
                .as_ref()
                .map(|l| l.iter().map(|m| m.bot_id).collect())
                .unwrap_or_default(),
            targets
                .as_ref()
                .map(|l| l.iter().map(|t| t.target_name.clone()).collect())
                .unwrap_or_default(),
            members.is_err(),
            targets.is_err(),
        ))
    }

    /// `BotDatabase::SaveHealRotation`: (saved, members failed, targets failed); None when the old rows could not go.
    pub(crate) async fn db_save_heal_rotation(
        &mut self,
        bot: u16,
        rotation: u32,
    ) -> Option<(bool, bool, bool)> {
        let bot_id = self
            .entity
            .npcs
            .get(&bot)
            .and_then(|n| n.bot.as_deref())
            .map(|b| b.bot_id)?;
        if !self.db_delete_heal_rotation(bot_id).await {
            return None;
        }
        let r = self.heal_rotations.get(rotation)?.clone();
        let members: Vec<u32> = r
            .member_pool
            .iter()
            .filter_map(|&m| {
                self.entity
                    .npcs
                    .get(&m)
                    .and_then(|n| n.bot.as_deref())
                    .map(|b| b.bot_id)
            })
            .collect();
        let targets: Vec<String> = r
            .target_pool
            .iter()
            .map(|&t| self.bot_clean_name(t))
            .collect();
        let mut conn = self.db.conn().await.ok()?;
        let e = BotHealRotations {
            heal_rotation_index: 0,
            bot_id,
            interval_: r.interval_s(),
            fast_heals: u32::from(r.fast_heals),
            adaptive_targeting: u32::from(r.adaptive_targeting),
            casting_override: u32::from(r.casting_override),
            safe_hp_base: r.armor_type_safe_hp_ratio(ARMOR_TYPE_UNKNOWN),
            safe_hp_cloth: r.armor_type_safe_hp_ratio(ARMOR_TYPE_CLOTH),
            safe_hp_leather: r.armor_type_safe_hp_ratio(ARMOR_TYPE_LEATHER),
            safe_hp_chain: r.armor_type_safe_hp_ratio(ARMOR_TYPE_CHAIN),
            safe_hp_plate: r.armor_type_safe_hp_ratio(ARMOR_TYPE_PLATE),
            critical_hp_base: r.armor_type_critical_hp_ratio(ARMOR_TYPE_UNKNOWN),
            critical_hp_cloth: r.armor_type_critical_hp_ratio(ARMOR_TYPE_CLOTH),
            critical_hp_leather: r.armor_type_critical_hp_ratio(ARMOR_TYPE_LEATHER),
            critical_hp_chain: r.armor_type_critical_hp_ratio(ARMOR_TYPE_CHAIN),
            critical_hp_plate: r.armor_type_critical_hp_ratio(ARMOR_TYPE_PLATE),
        };
        let Ok(e) = self
            .db
            .repo::<BotHealRotations>()
            .insert_one(&mut conn, e)
            .await
        else {
            return Some((false, false, false));
        };
        if e.heal_rotation_index == 0 {
            return Some((false, false, false));
        }
        let rv: Vec<BotHealRotationMembers> = members
            .iter()
            .map(|&b| BotHealRotationMembers {
                member_index: 0,
                heal_rotation_index: e.heal_rotation_index,
                bot_id: b,
            })
            .collect();
        let member_fail = self
            .db
            .repo::<BotHealRotationMembers>()
            .insert_many(&mut conn, &rv)
            .await
            .unwrap_or(0)
            == 0;
        let tv: Vec<BotHealRotationTargets> = targets
            .iter()
            .map(|t| BotHealRotationTargets {
                target_index: 0,
                heal_rotation_index: e.heal_rotation_index,
                target_name: t.clone(),
            })
            .collect();
        let target_fail = self
            .db
            .repo::<BotHealRotationTargets>()
            .insert_many(&mut conn, &tv)
            .await
            .unwrap_or(0)
            == 0;
        Some((true, member_fail, target_fail))
    }
}
