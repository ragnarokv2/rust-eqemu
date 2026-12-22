//! `namespace MyBots` and `namespace ActionableBots` (zone/bot_command.h:44 and 573): which bots a command
//! acts on. A bot is an [`Npc`](crate::npc::Npc) with `bot: Some(..)`; its owner is the client entity id in
//! `BotState::owner`.
//!
//! Not yet (B7, groups and raids with bots): bots are in no group or raid, so `ownergroup`, `ownerraid`,
//! `targetgroup`, `namesgroup` and the heal rotation types find none; `mmr` needs the bot setting
//! `MaxMeleeRange` (B2/B6) and finds none.

use super::chat;
use crate::Server;
use crate::raids::{MAX_RAID_GROUPS, RAID_GROUPLESS};

/// `ActionableBots::ABType`
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
pub enum AbType {
    None = 0,
    Target,
    ByName,
    OwnerGroup,
    OwnerRaid,
    TargetGroup,
    NamesGroup,
    HealRotation,
    HealRotationMembers,
    HealRotationTargets,
    Mmr,
    Class,
    Race,
    Spawned,
    All,
}

/// `ActionableBots::ABMask`
pub mod abm {
    use super::AbType;
    const fn bit(t: AbType) -> u32 {
        1 << (t as u32 - 1)
    }
    pub const TARGET: u32 = bit(AbType::Target);
    pub const BY_NAME: u32 = bit(AbType::ByName);
    pub const OWNER_GROUP: u32 = bit(AbType::OwnerGroup);
    pub const OWNER_RAID: u32 = bit(AbType::OwnerRaid);
    pub const TARGET_GROUP: u32 = bit(AbType::TargetGroup);
    pub const NAMES_GROUP: u32 = bit(AbType::NamesGroup);
    pub const HEAL_ROTATION: u32 = bit(AbType::HealRotation);
    pub const HEAL_ROTATION_MEMBERS: u32 = bit(AbType::HealRotationMembers);
    pub const HEAL_ROTATION_TARGETS: u32 = bit(AbType::HealRotationTargets);
    pub const MMR: u32 = bit(AbType::Mmr);
    pub const CLASS: u32 = bit(AbType::Class);
    pub const RACE: u32 = bit(AbType::Race);
    pub const SPAWNED: u32 = bit(AbType::Spawned);
    /// `ABM_Spawned_All` (3 << (ABT_Spawned - 1))
    pub const SPAWNED_ALL: u32 = 3 << (AbType::Spawned as u32 - 1);
    pub const TYPE1: u32 = TARGET
        | BY_NAME
        | OWNER_GROUP
        | OWNER_RAID
        | TARGET_GROUP
        | NAMES_GROUP
        | HEAL_ROTATION_TARGETS
        | SPAWNED
        | MMR
        | CLASS
        | RACE;
    pub const TYPE2: u32 = BY_NAME
        | OWNER_GROUP
        | OWNER_RAID
        | NAMES_GROUP
        | HEAL_ROTATION
        | SPAWNED
        | MMR
        | CLASS
        | RACE;
}

impl Server {
    /// `MyBots::IsMyBot(bot_owner, my_bot)`: `mob` is a bot whose owner is the client `owner`.
    pub(crate) fn is_my_bot(&self, owner: u16, mob: u16) -> bool {
        self.entity.clients.contains_key(&owner)
            && self
                .entity
                .npcs
                .get(&mob)
                .and_then(|n| n.bot.as_deref())
                .is_some_and(|b| b.owner == Some(owner))
    }

    /// `Mob::GetTarget` of a client
    pub(crate) fn cmd_target(&self, id: u16) -> Option<u16> {
        self.entity.clients.get(&id)?.combat.target
    }

    /// `ActionableBots::AsTarget_ByBot`
    pub(crate) fn bot_as_target(&self, owner: u16) -> Option<u16> {
        self.cmd_target(owner).filter(|&t| self.is_my_bot(owner, t))
    }

    /// `EntityList::GetBotsByBotOwnerCharacterID` (`PopulateSBL_BySpawnedBots`): the spawned bots of
    /// the client's character, in entity id order.
    pub(crate) fn spawned_bots_of(&self, owner: u16) -> Vec<u16> {
        let Some(cid) = self.entity.clients.get(&owner).map(|c| c.character_id) else {
            return vec![];
        };
        let mut v: Vec<u16> = self
            .entity
            .npcs
            .iter()
            .filter(|&(&id, n)| {
                !n.p_depop
                    && n.bot
                        .as_deref()
                        .is_some_and(|b| b.owner_character_id == cid)
                    && self.bot_get_owner(id).is_some()
            })
            .map(|(&id, _)| id)
            .collect();
        v.sort_unstable();
        v
    }

    /// The clean name of a bot (or any mob in the entity lists), latin1 as text
    pub(crate) fn bot_name_of(&self, id: u16) -> String {
        self.entity
            .npcs
            .get(&id)
            .map(|n| eq_db_repos::latin1_decode(&n.name))
            .unwrap_or_default()
    }

    /// `ActionableBots::PopulateSBL(bot_owner, ab_type_arg, sbl, ab_mask, name, classrace, true, false)`:
    /// the type the argument named and the bots it selects; `AbType::None` (with the message) when it
    /// selects none, except for `all`.
    pub(crate) fn bot_populate_sbl(
        &mut self,
        owner: u16,
        arg: &str,
        mask: u32,
        name: Option<&str>,
        classrace: u16,
    ) -> (AbType, Vec<u16>) {
        if !self.entity.clients.contains_key(&owner) {
            return (AbType::None, vec![]);
        }
        let ab_type = match arg {
            "target" | "" => AbType::Target,
            "byname" => AbType::ByName,
            "ownergroup" => AbType::OwnerGroup,
            "ownerraid" => AbType::OwnerRaid,
            "targetgroup" => AbType::TargetGroup,
            "namesgroup" => AbType::NamesGroup,
            "healrotation" => AbType::HealRotation,
            "healrotationmembers" => AbType::HealRotationMembers,
            "healrotationtargets" => AbType::HealRotationTargets,
            "mmr" => AbType::Mmr,
            "byclass" => AbType::Class,
            "byrace" => AbType::Race,
            "spawned" => AbType::Spawned,
            "all" => AbType::All,
            _ => AbType::None,
        };
        let arg = if arg.is_empty() { "target" } else { arg };
        let spawned = self.spawned_bots_of(owner);
        let has = |bit: u32| mask & bit != 0;
        let sbl: Vec<u16> = match ab_type {
            AbType::Target if has(abm::TARGET) => self.bot_as_target(owner).into_iter().collect(),
            AbType::ByName if has(abm::BY_NAME) => name
                .and_then(|nm| {
                    spawned
                        .iter()
                        .copied()
                        .find(|&b| self.bot_name_of(b).eq_ignore_ascii_case(nm))
                })
                .into_iter()
                .collect(),
            AbType::Class if has(abm::CLASS) && classrace != 0 => spawned
                .iter()
                .copied()
                .filter(|b| self.entity.npcs[b].class_ as u16 == classrace)
                .collect(),
            // GetBaseRace: what an illusion does not change
            AbType::Race if has(abm::RACE) && classrace != 0 => spawned
                .iter()
                .copied()
                .filter(|b| {
                    self.entity.npcs[b]
                        .bot
                        .as_deref()
                        .is_some_and(|s| s.base_race == classrace)
                })
                .collect(),
            AbType::Spawned | AbType::All if has(abm::SPAWNED_ALL) => spawned,
            // PopulateSBL_ByHealRotation / ...Members / ...Targets
            AbType::HealRotation if has(abm::HEAL_ROTATION) => {
                self.hr_actionable(owner, name, true, true)
            }
            AbType::HealRotationMembers if has(abm::HEAL_ROTATION_MEMBERS) => {
                self.hr_actionable(owner, name, true, false)
            }
            AbType::HealRotationTargets if has(abm::HEAL_ROTATION_TARGETS) => {
                self.hr_actionable(owner, name, false, true)
            }
            AbType::OwnerGroup if has(abm::OWNER_GROUP) => self.sbl_my_grouped_bots(owner),
            AbType::OwnerRaid if has(abm::OWNER_RAID) => self.sbl_my_raid_bots(owner),
            AbType::TargetGroup if has(abm::TARGET_GROUP) => self.sbl_targets_grouped_bots(owner),
            AbType::NamesGroup if has(abm::NAMES_GROUP) => self.sbl_names_grouped_bots(owner, name),
            // PopulateSBL_ByAtMMR: the bots that stay at their max melee range (`GetMaxMeleeRange()`)
            AbType::Mmr if has(abm::MMR) => spawned
                .iter()
                .copied()
                .filter(|b| {
                    self.entity.npcs[b].bot.as_deref().is_some_and(|s| {
                        s.get_base_setting(crate::bot::spells::settings::base::MAX_MELEE_RANGE) != 0
                    })
                })
                .collect(),
            _ => vec![],
        };
        if sbl.is_empty() && ab_type != AbType::All {
            let text = if mask == 0 {
                "Command passed null 'ActionableBot' criteria".to_string()
            } else if mask & (ab_type as u32) != 0 {
                // the C++ ands the mask with the type's enum value, not its bit
                if classrace != 0 {
                    format!(
                        "You have no spawned bots meeting this criteria - type: '{arg}', {}: '{classrace}'",
                        if mask & abm::CLASS != 0 {
                            "class"
                        } else if mask & abm::RACE != 0 {
                            "race"
                        } else {
                            ""
                        }
                    )
                } else {
                    format!(
                        "You have no spawned bots meeting this criteria - type: '{arg}', name: '{}'",
                        name.unwrap_or("")
                    )
                }
            } else {
                format!("This command does not allow 'ActionableBot' criteria '{arg}'")
            };
            self.bot_msg(owner, chat::WHITE, &text);
            return (AbType::None, vec![]);
        }
        (ab_type, sbl)
    }

    /// The bots of the owner among the members of the raid (every group of it, or the one `gid` names), in raid order.
    fn sbl_raid_bots(&self, owner: u16, rid: u32, gid: Option<u32>) -> Vec<u16> {
        let Some(r) = self.raids.raids.get(&rid) else {
            return vec![];
        };
        r.members
            .iter()
            .filter(|m| gid.is_none_or(|g| m.group == g))
            .filter_map(|m| self.bot_entity_by_name(&m.name))
            .filter(|&b| self.is_my_bot(owner, b))
            .collect()
    }

    /// `bot_owner->GetGroup()->GetBotList` filtered by `IsMyBot`. shortcut: the C++ dereferences the owner's group
    /// without a check, which crashes for an owner with no group (a raid only); here it selects none.
    fn sbl_owner_group_bots(&self, owner: u16) -> Vec<u16> {
        let name = self.name_of(owner);
        self.groups
            .get_group_by_client_name(&name)
            .map(|g| {
                g.members
                    .iter()
                    .filter_map(|m| self.bot_entity_by_name(&m.name))
                    .filter(|&b| self.is_my_bot(owner, b))
                    .collect()
            })
            .unwrap_or_default()
    }

    /// `MyBots::PopulateSBL_ByMyGroupedBots`: the owner's raid group (a raid member) or group.
    fn sbl_my_grouped_bots(&self, owner: u16) -> Vec<u16> {
        let name = self.name_of(owner);
        if self.groups.get_group_by_client_name(&name).is_none() && self.raid_id_of(&name).is_none()
        {
            return vec![];
        }
        match self.raid_id_of(&name) {
            Some(rid) => {
                let gid = self
                    .raids
                    .raids
                    .get(&rid)
                    .map_or(RAID_GROUPLESS, |r| r.group_of(&name));
                if gid >= MAX_RAID_GROUPS {
                    return vec![];
                }
                self.sbl_raid_bots(owner, rid, Some(gid))
            }
            None => self.sbl_owner_group_bots(owner),
        }
    }

    /// `MyBots::PopulateSBL_ByMyRaidBots`: the bots of the owner in its raid.
    fn sbl_my_raid_bots(&self, owner: u16) -> Vec<u16> {
        let name = self.name_of(owner);
        self.raid_id_of(&name)
            .map(|rid| self.sbl_raid_bots(owner, rid, None))
            .unwrap_or_default()
    }

    /// The bots of the owner in the group of `member` (a client or bot with a group or raid): a raid's group of that
    /// member when the owner is in a raid (`only_mine`: and the member is the owner's bot), else the owner's group.
    fn sbl_grouped_with(&self, owner: u16, member: u16, only_mine: bool) -> Vec<u16> {
        let is_client_or_bot = self.entity.clients.contains_key(&member)
            || self
                .entity
                .npcs
                .get(&member)
                .is_some_and(|n| n.bot.is_some());
        let mname = self.mob_latin1_name(member).unwrap_or_default();
        if !is_client_or_bot
            || (self.groups.get_group_by_client_name(&mname).is_none()
                && self.raid_id_of(&mname).is_none())
        {
            return vec![];
        }
        let oname = self.name_of(owner);
        match self.raid_id_of(&oname) {
            Some(rid) => {
                if only_mine && !self.is_my_bot(owner, member) {
                    return vec![];
                }
                let gid = self
                    .raids
                    .raids
                    .get(&rid)
                    .map_or(RAID_GROUPLESS, |r| r.group_of(&mname));
                if gid >= MAX_RAID_GROUPS {
                    return vec![];
                }
                self.sbl_raid_bots(owner, rid, Some(gid))
            }
            None => self.sbl_owner_group_bots(owner),
        }
    }

    /// `MyBots::PopulateSBL_ByTargetsGroupedBots`
    fn sbl_targets_grouped_bots(&self, owner: u16) -> Vec<u16> {
        match self.cmd_target(owner) {
            Some(t) => self.sbl_grouped_with(owner, t, true),
            None => vec![],
        }
    }

    /// `MyBots::PopulateSBL_ByNamesGroupedBots`: the named mob has to be one of the owner's bots.
    fn sbl_names_grouped_bots(&self, owner: u16, name: Option<&str>) -> Vec<u16> {
        let Some(name) = name else {
            return vec![];
        };
        match self
            .spawned_bots_of(owner)
            .into_iter()
            .find(|&b| self.bot_name_of(b).eq_ignore_ascii_case(name))
        {
            Some(b) => self.sbl_grouped_with(owner, b, false),
            None => vec![],
        }
    }

    /// `PopulateSBL_ByHealRotation*`: the bots of the owner among the members and/or targets of the rotation of the
    /// named (else targeted) bot.
    fn hr_actionable(
        &self,
        owner: u16,
        name: Option<&str>,
        members: bool,
        targets: bool,
    ) -> Vec<u16> {
        if name.is_none() && self.cmd_target(owner).is_none() {
            return vec![];
        }
        let bot = match name {
            Some(n) => self
                .spawned_bots_of(owner)
                .into_iter()
                .find(|&b| self.bot_name_of(b).eq_ignore_ascii_case(n)),
            None => self.bot_as_target(owner),
        };
        let Some(r) = bot
            .and_then(|b| self.heal_rotations.member_of(b))
            .and_then(|id| self.heal_rotations.get(id))
        else {
            return vec![];
        };
        let mut sbl = vec![];
        let mut add =
            |ids: &[u16]| sbl.extend(ids.iter().copied().filter(|&i| self.is_my_bot(owner, i)));
        if members {
            add(&r.member_pool);
        }
        if targets {
            add(&r.target_pool);
        }
        sbl
    }

    /// `Mob::IsInGroupOrRaid(other, same_raid_group)` for a client or a bot (`bot_is_in_group_or_raid`).
    pub(crate) fn mob_in_group_or_raid(&self, a: u16, b: u16, same_raid_group: bool) -> bool {
        self.bot_is_in_group_or_raid(a, Some(b), same_raid_group)
    }
}
