//! Spell target selection (zone/spells.cpp: Mob::DetermineSpellTargets, Mob::AESpell, BeamDirectional,
//! ConeDirectional; entity.cpp: GetTargetsForConeArea): from the spell's target type to the entities
//! it touches, for a client or an NPC caster alike.
//!
//! Handled: single target (self, target, optional, tap, body type, pet, targets target, pet master),
//! area around the caster or the target (`aoe_range`, `min_range`, `aemaxtargets`, `pcnpc_only_flag`,
//! line of sight unless `npc_no_los`), the caster NPC's hate list (and an area of it), a group (the
//! caster's group members and their pets, only the caster when ungrouped), group client and pet,
//! directional cones (`ConeStartAngle` .. `ConeStopAngle` relative to the caster's heading) and beams (a
//! strip `aoe_range` wide and `range` long in front of the caster).
//!
//! A group spell goes to the caster's group or raid group, or with /tgb to the target's.
//!
//! The undead/summoned/animal/plant/dragon/giant target types take only a target of that body
//! (`body_target_refusal`).
//!
//! `CalcSpellPowerDistanceMod` is set here for every target but the caster; the landing scales the values it
//! computes with `calc_spell_effect_value` (the instant hit point, mana and endurance family, Gate) by it. Not
//! ported: the arms that read their base value themselves take it unscaled.
//! Not ported: Project Illusion, aura and trap exclusions.

use crate::Server;
use crate::spell_data::SpellData;
use eq_map::position::calculate_heading_angle_between_positions as heading_between;

/// SpellTargetType values (spdat.h)
pub mod st {
    pub const TARGET_OPTIONAL: i32 = 1;
    pub const AE_CLIENT_V1: i32 = 2;
    pub const GROUP_TELEPORT: i32 = 3;
    pub const AE_CASTER: i32 = 4;
    pub const TARGET: i32 = 5;
    pub const SELF: i32 = 6;
    pub const AE_TARGET: i32 = 8;
    pub const ANIMAL: i32 = 9;
    pub const UNDEAD: i32 = 10;
    pub const SUMMONED: i32 = 11;
    pub const TAP: i32 = 13;
    /// ST_LDoNChest_Cursed
    pub const LDON_CHEST_CURSED: i32 = 34;
    pub const PET: i32 = 14;
    pub const CORPSE: i32 = 15;
    pub const PLANT: i32 = 16;
    pub const GIANT: i32 = 17;
    pub const DRAGON: i32 = 18;
    pub const TARGET_AE_TAP: i32 = 20;
    pub const UNDEAD_AE: i32 = 24;
    pub const SUMMONED_AE: i32 = 25;
    pub const AE_TARGET_HATE_LIST: i32 = 32;
    pub const HATE_LIST: i32 = 33;
    pub const AREA_CLIENT_ONLY: i32 = 36;
    pub const AREA_NPC_ONLY: i32 = 37;
    pub const SUMMONED_PET: i32 = 38;
    pub const GROUP_NO_PETS: i32 = 39;
    pub const AE_BARD: i32 = 40;
    pub const GROUP: i32 = 41;
    pub const DIRECTIONAL: i32 = 42;
    pub const GROUP_CLIENT_AND_PET: i32 = 43;
    pub const BEAM: i32 = 44;
    pub const RING: i32 = 45;
    pub const TARGETS_TARGET: i32 = 46;
    pub const PET_MASTER: i32 = 47;
    pub const TARGET_AE_NO_PLAYERS_PETS: i32 = 50;
}

/// CastAction_type
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CastAction {
    Single,
    AeCaster,
    AeTarget,
    HateList,
    Group,
    Beam,
    Cone,
}

/// The cast action of a target type (`range` > 0 decides the area types that may be centered on a target).
pub fn cast_action(target_type: i32, range: f32) -> CastAction {
    use st::*;
    match target_type {
        AE_BARD | AE_CASTER | AE_CLIENT_V1 => CastAction::AeCaster,
        HATE_LIST => CastAction::HateList,
        AE_TARGET_HATE_LIST => {
            if range > 0.0 {
                CastAction::AeTarget
            } else {
                CastAction::HateList
            }
        }
        AREA_CLIENT_ONLY | AREA_NPC_ONLY => {
            if range > 0.0 {
                CastAction::AeTarget
            } else {
                CastAction::AeCaster
            }
        }
        UNDEAD_AE | SUMMONED_AE | TARGET_AE_TAP | AE_TARGET | TARGET_AE_NO_PLAYERS_PETS | RING => {
            CastAction::AeTarget
        }
        GROUP_TELEPORT | GROUP | GROUP_NO_PETS => CastAction::Group,
        BEAM => CastAction::Beam,
        DIRECTIONAL => CastAction::Cone,
        _ => CastAction::Single,
    }
}

/// `Mob::DoCastingChecksOnTarget(true)` of a direct SpellFinished finds no target (spells.cpp:753-782): a cone, a hate
/// list and a caster-centred client or NPC area have none, and unlike a ring or a beam are not let through.
pub(crate) fn direct_finish_finds_no_target(spell: &SpellData) -> bool {
    match cast_action(spell.formula.target_type, spell.range) {
        CastAction::Cone | CastAction::HateList => true,
        CastAction::AeCaster => matches!(
            spell.formula.target_type,
            st::AREA_CLIENT_ONLY | st::AREA_NPC_ONLY
        ),
        _ => false,
    }
}

fn d2(a: [f32; 4], b: [f32; 4]) -> f32 {
    (a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2) + (a[2] - b[2]).powi(2)
}

impl Server {
    pub(crate) fn mob_pos(&self, id: u16) -> Option<[f32; 4]> {
        self.entity
            .clients
            .get(&id)
            .filter(|c| !c.combat.dead)
            .map(|c| c.position)
            .or_else(|| {
                self.entity
                    .npcs
                    .get(&id)
                    .filter(|n| !n.p_depop && n.current_hp > 0)
                    .map(|n| n.position)
            })
    }

    /// `Mob::CombatRange(other)` between two mobs
    pub(crate) fn in_combat_range_of(&self, a: u16, b: u16) -> bool {
        use crate::combat::{Body, in_range};
        let body = |id: u16| {
            self.entity
                .clients
                .get(&id)
                .map(Body::from)
                .or_else(|| self.entity.npcs.get(&id).map(Body::from))
        };
        match (body(a), body(b)) {
            (Some(x), Some(y)) => in_range(x, y, self.rules.r("Combat:HitBoxMod"), true),
            _ => false,
        }
    }

    /// `GetTargetRingLocation`: where the client last aimed a ring spell (an NPC: the zero vector).
    pub(crate) fn target_ring_pos(&self, id: u16) -> [f32; 4] {
        self.entity.clients.get(&id).map_or([0.0; 4], |c| {
            let r = c.casting.target_ring;
            [r[0], r[1], r[2], 0.0]
        })
    }

    /// (Mob::DetermineSpellTargets: spell_aim / spell_aim_slot pick the target or AE center, spell_target_list the rest)
    /// The entity a caster aims at when the spell does not use the requested target
    /// (DetermineSpellTargets' spell_target / ae_center).
    pub(crate) fn spell_aim(&self, caster: u16, requested: u16, spell: &SpellData) -> Option<u16> {
        self.spell_aim_slot(caster, requested, spell, false)
    }

    /// [`spell_aim`](Self::spell_aim) for a cast from an item (`item`) or not.
    pub(crate) fn spell_aim_slot(
        &self,
        caster: u16,
        requested: u16,
        spell: &SpellData,
        item: bool,
    ) -> Option<u16> {
        use st::*;
        let f = &spell.formula;
        if self.body_target_refusal(caster, requested, spell).is_some() {
            return None;
        }
        match f.target_type {
            // a group spell is cast on the caster's group, or with /tgb on the target's; ST_GroupNoPets
            // takes no pet target (NO_CAST_ON_PET)
            GROUP | GROUP_TELEPORT | GROUP_NO_PETS => {
                let aim = if self.tgb_target(caster, requested, spell, item) {
                    requested
                } else {
                    caster
                };
                if f.target_type == GROUP_NO_PETS && self.pet_owner_of(aim).is_some() {
                    return None;
                }
                Some(aim)
            }
            SELF | AE_CASTER | AE_CLIENT_V1 | AE_BARD | DIRECTIONAL | BEAM | HATE_LIST | RING => {
                Some(caster)
            }
            AE_TARGET_HATE_LIST | AREA_CLIENT_ONLY | AREA_NPC_ONLY => {
                if spell.range > 0.0 {
                    (requested != 0).then_some(requested)
                } else {
                    Some(caster)
                }
            }
            // ST_Corpse: only a player's corpse (the refusal strings are `no_target_string`)
            CORPSE => self
                .entity
                .corpses
                .get(&requested)
                .is_some_and(|c| c.is_player())
                .then_some(requested),
            PET => self.pet_of(caster),
            PET_MASTER => self
                .entity
                .npcs
                .get(&caster)
                .and_then(|n| n.pet.as_ref())
                .map(|p| p.owner),
            TARGETS_TARGET => {
                let t = if requested == 0 { caster } else { requested };
                // "verified from live": the target's target gets the effect only while its owner is in combat range
                if self.rules.b("Spells:TargetsTargetRequiresCombatRange")
                    && !self.in_combat_range_of(caster, t)
                {
                    return None;
                }
                self.entity
                    .clients
                    .get(&t)
                    .and_then(|c| c.combat.target)
                    .or_else(|| self.entity.npcs.get(&t).and_then(|n| n.combat.target))
            }
            GROUP_CLIENT_AND_PET => (requested != 0).then_some(requested),
            // ST_Target and the other single target types: without a target the cast is refused (SPELL_NEED_TAR), a
            // beneficial one too (spells.cpp:2012-2040; a client names itself when it targets nothing)
            _ => (requested != 0).then_some(requested),
        }
    }

    /// No target for a single target spell: no id, or an id that names no mob and no corpse (`GetMob` gives null).
    pub(crate) fn target_unresolved(&self, requested: u16) -> bool {
        requested == 0
            || (self.entity.mob_ref(requested).is_none()
                && !self.entity.corpses.contains_key(&requested))
    }

    /// The string DetermineSpellTargets tells the caster when it finds no target: NO_PET (255) for a pet spell
    /// without a pet; for ST_Corpse SPELL_NEED_TAR (214) with no target, ONLY_ON_CORPSES (221) for a living one,
    /// CORPSE_NOT_VALID (230) for an NPC's corpse; else 0 (no message of its own).
    pub(crate) fn no_target_string(&self, requested: u16, spell: &SpellData) -> u32 {
        match spell.formula.target_type {
            st::PET => 255,
            st::CORPSE if self.entity.corpses.contains_key(&requested) => 230,
            st::CORPSE if requested == 0 || self.mob_pos(requested).is_none() => 214,
            st::CORPSE => 221,
            // ST_Target, ST_Tap and the cursed LDoN chest: no target says SPELL_NEED_TAR (spells.cpp:2038-2042)
            st::TARGET | st::TAP | st::LDON_CHEST_CURSED if self.target_unresolved(requested) => {
                214
            }
            _ => 0,
        }
    }

    /// The refusals of `DetermineSpellTargets` that need the aim as well (spells.cpp:2011-2036, 2187-2262): an LDoN
    /// object spell (appraise, disarm, unlock) takes only a treasure chest (SPELL_NEED_TAR), and a single target group
    /// spell (ST_GroupClientAndPet) the caster, its pet or owner, or a member of its group (TARGET_GROUP_MEMBER 196).
    pub(crate) fn aim_refusal(&self, caster: u16, aim: u16, spell: &SpellData) -> Option<u32> {
        use st::*;
        const SPELL_NEED_TAR: u32 = 214;
        const TARGET_GROUP_MEMBER: u32 = 196;
        let tt = spell.formula.target_type;
        let ldon = spell
            .formula
            .effect_id
            .iter()
            .any(|e| matches!(e, 164..=166));
        if matches!(tt, TARGET | TAP | LDON_CHEST_CURSED) && ldon {
            let chest = self
                .entity
                .npcs
                .get(&aim)
                .is_some_and(|n| n.class_ == crate::ldon::CLASS_LDON_TREASURE);
            return (!chest).then_some(SPELL_NEED_TAR);
        }
        if tt == GROUP_CLIENT_AND_PET
            && aim != caster
            && !self.group_client_and_pet_same(caster, aim)
        {
            return Some(TARGET_GROUP_MEMBER);
        }
        None
    }

    /// The target of a `ST_GroupClientAndPet` spell is of the caster's side: the pet or the owner, or in the group.
    fn group_client_and_pet_same(&self, caster: u16, aim: u16) -> bool {
        let side = |id: u16| {
            let owner = self.ultimate_owner(id);
            (owner, self.spell_group_members(owner))
        };
        let ((mine, group), (theirs, _)) = (side(caster), side(aim));
        mine == theirs || group.is_some_and(|g| g.contains(&theirs))
    }

    /// DetermineSpellTargets' body type target types: the string the caster is told when `target` is
    /// not of the body the spell wants (SPELL_NEED_TAR, or CANNOT_AFFECT_NPC), else None.
    pub(crate) fn body_target_refusal(
        &self,
        caster: u16,
        target: u16,
        spell: &SpellData,
    ) -> Option<u32> {
        use st::*;
        const SPELL_NEED_TAR: u32 = 214;
        const CANNOT_AFFECT_NPC: u32 = 251;
        let tt = spell.formula.target_type;
        if !matches!(
            tt,
            UNDEAD | SUMMONED | SUMMONED_PET | ANIMAL | PLANT | DRAGON | GIANT
        ) {
            return None;
        }
        let Some(body) = self.entity.mob_ref(target).map(|m| m.bodytype) else {
            return Some(SPELL_NEED_TAR);
        };
        let ok = match tt {
            UNDEAD => matches!(body, 3 | 8 | 12),
            SUMMONED => matches!(body, 24 | 27 | 28),
            SUMMONED_PET => {
                self.pet_of(caster) == Some(target) && matches!(body, 21 | 24 | 27 | 28)
            }
            // a Velious raid giant counts as a giant, a Velious dragon as a dragon
            _ => {
                let want = match tt {
                    PLANT => 25,
                    DRAGON => 26,
                    GIANT => 4,
                    _ => 21,
                };
                (match body {
                    9 => 4,
                    30 => 26,
                    b => b,
                }) == want
            }
        };
        if ok {
            None
        } else if matches!(tt, SUMMONED | SUMMONED_PET) {
            Some(SPELL_NEED_TAR)
        } else {
            Some(CANNOT_AFFECT_NPC)
        }
    }

    /// Is `cand` a legal victim (detrimental) or beneficiary of `caster`'s spell? Clients and their pets
    /// (and bots and mercs) are one side, other NPCs the other; nobody hurts their own side.
    pub(crate) fn spell_affects(&self, caster: u16, cand: u16, detrimental: bool) -> bool {
        let side = |id: u16| -> Option<bool> {
            // true = the players' side
            if self.entity.clients.contains_key(&id) {
                Some(true)
            } else {
                // a merc and a bot fight on their owner's side, like a pet (`IsAttackAllowed`: `GetOwner()`)
                self.entity.npcs.get(&id).map(|n| {
                    n.merc.is_some()
                        || n.bot.is_some()
                        || n.pet
                            .as_ref()
                            .is_some_and(|p| self.is_of_client_bot(p.owner))
                })
            }
        };
        let (Some(a), Some(b)) = (side(caster), side(cand)) else {
            return false;
        };
        if let Some(ok) = self.pvp_spell_allowed(caster, cand, detrimental) {
            return ok;
        }
        if detrimental { a != b } else { a == b }
    }

    /// `IsTGBCompatibleSpell`: a beneficial spell with a duration that is no bard song and no illusion.
    pub(crate) fn tgb_compatible(spell: &SpellData) -> bool {
        use crate::spell_illusion::SE_ILLUSION;
        let f = &spell.formula;
        spell.is_beneficial()
            && f.buff_duration != 0
            && !crate::bard::is_bard_song(spell)
            && !f.effect_id.contains(&SE_ILLUSION)
    }

    /// The group target types of `DetermineSpellTargets`: with `Character:EnableTGB` and the client's /tgb
    /// on, a TGB compatible spell that is not an item's (`Spells:AllowItemTGB`) goes to the group of the
    /// target, when that is a client or a client's pet.
    fn tgb_target(&self, caster: u16, requested: u16, spell: &SpellData, item: bool) -> bool {
        let Some(c) = self.entity.clients.get(&caster) else {
            return false;
        };
        if !(c.tgb && self.rules.b("Character:EnableTGB") && Self::tgb_compatible(spell)) {
            return false;
        }
        if (item || c.casting.item_cast_slot.is_some()) && !self.rules.b("Spells:AllowItemTGB") {
            return false;
        }
        requested != caster
            && self.mob_pos(requested).is_some()
            && (self.entity.clients.contains_key(&requested)
                || self.ultimate_owner(requested) != requested)
    }

    /// The clients in this zone that share a group with the client `of`: its group, else its raid group
    /// (a raid member outside the 12 groups has none).
    pub(crate) fn spell_group_members(&self, of: u16) -> Option<Vec<u16>> {
        let name = eq_db_repos::latin1_decode(&self.entity.clients.get(&of)?.name);
        let in_zone = |n: &str| self.entity.by_name(n.as_bytes());
        if let Some(g) = self.groups.get_group_by_client_name(&name) {
            return Some(g.members.iter().filter_map(|m| in_zone(&m.name)).collect());
        }
        let raid = self.raids.by_member(&name)?;
        let gid = raid.group_of(&name);
        (gid < crate::raids::MAX_RAID_GROUPS).then(|| {
            raid.members
                .iter()
                .filter(|m| m.group == gid)
                .filter_map(|m| in_zone(&m.name))
                .collect()
        })
    }

    /// GROUP_BUFF_PETS: the pet of an owner with Pet Affinity (SE 237) that is not charmed.
    fn affinity_pet(&self, owner: u16) -> Option<u16> {
        let m = self.spell_mob(owner)?;
        if !(m.aabonuses.more.give_pet_group_target
            || m.spellbonuses.more.give_pet_group_target
            || m.itembonuses.more.give_pet_group_target)
        {
            return None;
        }
        self.pet_of(owner).filter(|p| {
            !self
                .entity
                .npcs
                .get(p)
                .and_then(|n| n.pet.as_ref())
                .is_some_and(|p| p.pet_type == crate::pets::pet_type::CHARMED)
        })
    }

    /// The `GroupSpell` action of `Mob::SpellFinished` with `Group::CastGroupSpell` and
    /// `Raid::CastGroupSpell`: the group of `aim` (the caster unless /tgb picked another), or its raid
    /// group. The caster is always touched; another member when it stands within the caster's
    /// `GetAOERange` (and, in a group, beyond the spell's minimum range); a touched member's pet comes
    /// along with Pet Affinity unless the spell is `ST_GroupNoPets`. A raid member outside the raid's
    /// groups is touched alone.
    fn group_spell_targets(&mut self, caster: u16, aim: u16, spell: &SpellData) -> Vec<u16> {
        const BARD: u8 = 8;
        let pets = spell.formula.target_type != st::GROUP_NO_PETS;
        let range = self.caster_aoe_range(caster, spell);
        let (range2, min2) = (range * range, spell.min_range * spell.min_range);
        let Some(cpos) = self.mob_pos(caster) else {
            return vec![];
        };
        // a client's pet that casts on a client's pet (itself): the group of the owner
        let caster_owner = self.ultimate_owner(caster);
        let target = if caster_owner != caster {
            self.ultimate_owner(aim)
        } else {
            aim
        };
        let mut out: Vec<u16> = Vec::new();
        let touch = |s: &Self, out: &mut Vec<u16>, m: u16| {
            out.push(m);
            if pets && let Some(p) = s.affinity_pet(m) {
                out.push(p);
            }
        };
        let name = self
            .entity
            .clients
            .get(&target)
            .map(|c| eq_db_repos::latin1_decode(&c.name));
        let grouped = name
            .as_ref()
            .is_some_and(|n| self.groups.get_group_by_client_name(n).is_some());
        let raid_group = name.as_ref().and_then(|n| {
            self.raids.by_member(n).map(|r| {
                let gid = r.group_of(n);
                let ids: Vec<(u16, u32)> = r
                    .members
                    .iter()
                    .filter_map(|m| Some((self.entity.by_name(m.name.as_bytes())?, m.group)))
                    .collect();
                (gid, ids)
            })
        });
        if grouped {
            let members = self.spell_group_members(target).unwrap_or_default();
            for &m in &members {
                let near = self.mob_pos(m).is_some_and(|p| {
                    let d = d2(cpos, p);
                    d <= range2 && d >= min2
                });
                if m == caster || near {
                    touch(self, &mut out, m);
                }
            }
            // another group's spell reaches its caster too, a bard excepted
            let class = self
                .entity
                .clients
                .get(&caster)
                .map(|c| c.class_)
                .or_else(|| self.entity.npcs.get(&caster).map(|n| n.npc_type.class_))
                .unwrap_or(0);
            if !members.contains(&caster) && class != BARD {
                out.push(caster);
            }
        } else if let Some((gid, members)) = raid_group {
            if gid < crate::raids::MAX_RAID_GROUPS {
                for (m, g) in members {
                    let near = g == gid && self.mob_pos(m).is_some_and(|p| d2(cpos, p) <= range2);
                    if m == caster || near {
                        touch(self, &mut out, m);
                    }
                }
            } else {
                out.push(target);
            }
        } else {
            if target != caster {
                touch(self, &mut out, caster);
            }
            touch(self, &mut out, target);
        }
        let mut seen = std::collections::HashSet::new();
        out.retain(|m| seen.insert(*m));
        out
    }

    /// `Mob::GetAOERange` (and `Bot::GetAOERange`, bot.cpp:5860, the same): the area range, else the range, else 10; a beneficial bard song grows by the caster's
    /// `SongRange` (SE 270, percent). `GetActSpellRange` then applies the range focus.
    pub(crate) fn caster_aoe_range(&mut self, caster: u16, spell: &SpellData) -> f32 {
        let mut range = spell.aoe_range;
        if range == 0.0 {
            range = spell.range;
        }
        if range == 0.0 {
            range = 10.0;
        }
        if crate::bard::is_bard_song(spell)
            && spell.is_beneficial()
            && let Some(m) = self.spell_mob(caster)
        {
            let bonus = m.aabonuses.more.song_range
                + m.spellbonuses.more.song_range
                + m.itembonuses.more.song_range;
            range += range * bonus as f32 / 100.0;
        }
        // GetActSpellRange: the caster's range focus
        let focus = self.focus_effect(caster, crate::spell_mods::FocusKind::Range, spell);
        range * (100.0 + focus as f32) / 100.0
    }

    /// Everything a spell touches: the entities in `targets`, in the order `SpellOnTarget` runs.
    /// `aim` is `spell_aim`'s answer.
    pub(crate) fn spell_target_list(
        &mut self,
        caster: u16,
        aim: u16,
        spell: &SpellData,
    ) -> Vec<u16> {
        use st::*;
        let f = &spell.formula;
        if self.rez_target(aim, spell) {
            return vec![aim];
        }
        let action = cast_action(f.target_type, spell.range);
        // `Bot::DoFinishedSpellGroupTarget`: a bot's group spell lands on whom it says, not on `Group::CastGroupSpell`'s
        if action == CastAction::Group
            && self
                .entity
                .npcs
                .get(&caster)
                .is_some_and(|n| n.bot.is_some())
        {
            return self.bot_group_spell_targets(caster, aim);
        }
        if action == CastAction::Single
            && let Some(out) = self.bot_single_spell_targets(caster, aim, spell)
        {
            return out;
        }
        let (Some(cpos), Some(apos)) = (self.mob_pos(caster), self.mob_pos(aim)) else {
            return vec![];
        };
        let detrimental = f.detrimental;
        let mut out: Vec<u16> = match action {
            CastAction::Single => {
                // `Bot::DetermineSpellTargets` (bot.cpp:6048): a bot's group client and pet spell that is not
                // detrimental (or spell 1768 in zone 202) is a single target spell with no group check
                let bot_single = self
                    .entity
                    .npcs
                    .get(&caster)
                    .is_some_and(|n| n.bot.is_some())
                    && (!detrimental
                        || (spell.id == 1768
                            && self.zone.as_ref().is_some_and(|z| z.zone_id == 202)));
                if f.target_type == GROUP_CLIENT_AND_PET && aim != caster && !bot_single {
                    // the caster's pet or owner, else a member (or a member's pet) of the caster's
                    // group or raid group
                    if self.group_client_and_pet_same(caster, aim) {
                        vec![aim]
                    } else {
                        vec![]
                    }
                } else {
                    vec![aim]
                }
            }
            CastAction::Group => self.group_spell_targets(caster, aim, spell),
            // ST_AETargetHateList with a range: around the aim (spells.cpp:2627)
            CastAction::AeTarget if f.target_type == AE_TARGET_HATE_LIST => {
                return self.hated_around(caster, apos, spell.aoe_range, spell.min_range);
            }
            // CAHateList, an NPC's only (spells.cpp:2720)
            CastAction::HateList => {
                let npc = self
                    .entity
                    .npcs
                    .get(&caster)
                    .is_some_and(|n| n.bot.is_none() && n.merc.is_none());
                let range = spell.range.max(spell.aoe_range);
                return match npc {
                    true => self.hated_around(caster, cpos, range, spell.min_range),
                    false => vec![],
                };
            }
            // ST_Ring: centered on the ground location the caster sent (`spell_target` and `ae_center` are null)
            CastAction::AeTarget if f.target_type == RING => {
                let ring = self.target_ring_pos(caster);
                // a detrimental ring needs sight from the caster to the ring location
                let sight = !detrimental
                    || spell.npc_no_los
                    || self
                        .combat_body(caster)
                        .is_some_and(|a| self.melee_los(a, crate::combat::Body::at(ring)));
                if sight {
                    let mut v = self.ae_candidates(caster, spell, ring, None, None, false, true);
                    v.retain(|&(_, m)| m != caster);
                    v.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal));
                    v.into_iter().map(|(_, m)| m).collect()
                } else {
                    vec![]
                }
            }
            CastAction::AeCaster | CastAction::AeTarget => {
                let (center, cp) = if action == CastAction::AeCaster {
                    (caster, cpos)
                } else {
                    (aim, apos)
                };
                let mut v = self.ae_candidates(
                    caster,
                    spell,
                    cp,
                    self.combat_body(center),
                    Some(center),
                    detrimental && action == CastAction::AeCaster,
                    false,
                );
                v.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal));
                v.into_iter().map(|(_, m)| m).collect()
            }
            // Mob::BeamDirectional / Mob::ConeDirectional: the mobs in the strip or arc in front of the caster
            CastAction::Beam | CastAction::Cone => {
                let ch = cpos[3];
                let (len, width) = if action == CastAction::Beam {
                    (spell.range, spell.aoe_range)
                } else {
                    (spell.aoe_range, spell.aoe_range / 2.0)
                };
                let _ = width;
                self.entity
                    .clients
                    .keys()
                    .chain(self.entity.npcs.keys())
                    .copied()
                    .filter(|&m| m != caster && self.pc_npc_ok(m, spell))
                    // an NPC's beam or cone is harmful to another NPC whatever the spell (spells.cpp:6985, :7069)
                    .filter(|&m| self.npc_ae_faction_ok(caster, m, spell, true))
                    .filter(|&m| {
                        let Some(p) = self.mob_pos(m) else {
                            return false;
                        };
                        let flat = ((p[0] - cpos[0]).powi(2) + (p[1] - cpos[1]).powi(2)).sqrt();
                        if flat > len
                            || flat < spell.min_range
                            || (p[2] - cpos[2]).abs() > len / 2.0
                        {
                            return false;
                        }
                        let to = heading_between(cpos[0], cpos[1], p[0], p[1]);
                        let delta = ((to - ch + 256.0).rem_euclid(512.0) - 256.0)
                            * std::f32::consts::TAU
                            / 512.0;
                        let inside = if action == CastAction::Beam {
                            // in front, and within half the beam width of the line
                            delta.abs() < std::f32::consts::FRAC_PI_2
                                && (flat * delta.sin()).abs() <= spell.aoe_range
                        } else {
                            // degrees relative to the caster's heading, wrapped like the C++
                            let start = spell.cone_start as f32;
                            let stop = spell.cone_stop as f32;
                            let deg = delta.to_degrees().rem_euclid(360.0);
                            let (s, e) = (start.rem_euclid(360.0), stop.rem_euclid(360.0));
                            if s <= e {
                                deg >= s && deg <= e
                            } else {
                                deg >= s || deg <= e
                            }
                        };
                        inside
                            && (spell.npc_no_los
                                || self
                                    .combat_body(caster)
                                    .zip(self.combat_body(m))
                                    .is_some_and(|(a, b)| self.melee_los(a, b)))
                    })
                    .collect()
            }
        };
        // `Mob::SpellFinished` and `EntityList::AESpell`: an NPC caster and a point blank cast (`ST_AECaster`) are not
        // targets of the area loop (`affect_caster`), and a beneficial area spell centered on the caster hits it first by
        // itself (`SpellOnTarget(spell_id, this)`), outside the loop and so outside its target cap
        let mut caster_first = false;
        if matches!(action, CastAction::AeCaster | CastAction::AeTarget) {
            let center = if action == CastAction::AeCaster {
                caster
            } else {
                aim
            };
            if self.entity.npcs.contains_key(&caster) || f.target_type == AE_CASTER {
                out.retain(|&m| m != caster);
            }
            caster_first = center == caster && !detrimental;
        }
        // a single target cast keeps the caster as its own target (a self buff, a self damage spell), and a
        // script's NPC (eq.cast_spell) any target: `Mob::SpellFinished` hands a single target to `SpellOnTarget`
        // as it is ("let NPCs do beneficial spells on anybody", spells.cpp:4170), a plain NPC may hurt another NPC
        let plain_npc = self
            .entity
            .npcs
            .get(&caster)
            .is_some_and(|n| n.pet.is_none());
        // SpellOnTarget's beneficial check is a client's only (`if (IsClient() && spelltar != this)`, spells.cpp:4170): any NPC caster, a
        // pet, a merc or a bot too, gives a beneficial spell to anybody; its detrimental one is `IsAttackAllowed`'s
        let npc_beneficial = !detrimental && self.entity.npcs.contains_key(&caster);
        // and a beneficial harmony spell: `SpellOnTarget` skips the beneficial checks for it (`!IsHarmonySpell(spell_id)`,
        // spells.cpp:4166); a detrimental one still meets `IsAttackAllowed` (spells.cpp:3915)
        let harmony = !detrimental && crate::spell_hate::is_harmony_spell(spell);
        // and a GM's: "GMs can cast on anything" (spells.cpp:4166 skips the whole check of SpellOnTarget)
        let gm_caster = self
            .entity
            .clients
            .get(&caster)
            .is_some_and(|c| c.pp.gm != 0);
        // EntityList::AESpell (effects.cpp:1130-1204) asks `IsAttackAllowed(current_mob)`, which is true for the caster
        // itself ("you can attack yourself", aggro.cpp:737): a player's detrimental area spell centered on a target
        // hits the caster too when it stands inside the area, and a beneficial one never takes it in the loop (it is
        // `caster_first` when the area is centered on it)
        let area = matches!(
            action,
            CastAction::AeCaster | CastAction::AeTarget | CastAction::Beam | CastAction::Cone
        );
        // only a client's beam or cone has beneficial targets (spells.cpp:6992, :7076)
        let harmful = detrimental
            || (matches!(action, CastAction::Beam | CastAction::Cone)
                && !self.entity.clients.contains_key(&caster));
        let can_combat = self.zone.as_ref().is_some_and(|z| z.can_combat);
        out.retain(|&m| {
            if area && m == caster {
                // affect_caster (spells.cpp:2624): never an NPC's own AE, never a PB AE (ST_AECaster)
                let affect_caster = !self.entity.npcs.contains_key(&caster)
                    && spell.formula.target_type != st::AE_CASTER;
                return affect_caster && detrimental && can_combat && !caster_first;
            }
            // the area loops skip in silence what may not be attacked, before the target cap, a GM's too (effects.cpp:1198,
            // spells.cpp:7037, :7129), and a beneficial one skips what may be (effects.cpp:1220), an NPC's caster too
            if area && harmful {
                return self.attack_allowed_rules(caster, m);
            }
            if area && self.attack_allowed_rules(caster, m) {
                return false;
            }
            // `Group::CastGroupSpell` hands every member to `SpellOnTarget` (groups.cpp:826-848), which says who refuses it
            action == CastAction::Group
                || (action == CastAction::Single
                    && (m == caster
                    || plain_npc
                    || npc_beneficial
                    || gm_caster
                    || harmony
                    // an NPC's pet at another NPC (aggro.cpp:882)
                    || (self.entity.npcs.contains_key(&caster)
                        && self.attack_allowed_rules(caster, m))))
                || self.spell_affects(caster, m, detrimental)
        });
        let max = if matches!(action, CastAction::AeCaster | CastAction::AeTarget) {
            self.aoe_max_targets(caster, spell)
        } else {
            spell.ae_max_targets.max(0)
        };
        if max > 0 {
            out.truncate(max as usize);
        }
        if caster_first {
            out.insert(0, caster);
        }
        out
    }

    /// `HateList::SpellCast` (hate_list.cpp:803): who of the caster's hate list is within `range` (0: any distance) of
    /// `center`, no bystander and no cap; `SpellOnTarget` asks the rest of each.
    fn hated_around(&self, caster: u16, center: [f32; 4], range: f32, min_range: f32) -> Vec<u16> {
        let hated = self.entity.npcs.get(&caster);
        hated
            .into_iter()
            .flat_map(|n| n.combat.hate.ids())
            .filter(|&t| {
                self.mob_pos(t).is_some_and(|p| {
                    let d = d2(center, p);
                    range <= 0.0 || (d <= range * range && d >= min_range * min_range)
                })
            })
            .collect()
    }

    /// The mobs of an area spell around `cp`, with their squared distance: in the area (`aoe_range`
    /// and `min_range`), a player or NPC as the spell wants, and in sight of `los_from` (the center
    /// mob or a beacon) unless the spell ignores it. `skip_center` drops the center mob itself.
    #[allow(clippy::too_many_arguments)]
    fn ae_candidates(
        &mut self,
        caster: u16,
        spell: &SpellData,
        cp: [f32; 4],
        los_from: Option<crate::combat::Body>,
        center: Option<u16>,
        skip_center: bool,
        no_los: bool,
    ) -> Vec<(f32, u16)> {
        let aoe = self.caster_aoe_range(caster, spell);
        let r2 = aoe * aoe;
        let min2 = spell.min_range * spell.min_range;
        self.entity
            .clients
            .keys()
            .chain(self.entity.npcs.keys())
            .copied()
            .filter(|&m| !(Some(m) == center && skip_center))
            .filter(|&m| !self.no_players_pets_skip(spell, m))
            .filter(|&m| self.area_only_ok(m, spell))
            .filter(|&m| self.pc_npc_ok(m, spell))
            .filter(|&m| self.npc_ae_faction_ok(caster, m, spell, spell.formula.detrimental))
            .filter_map(|m| {
                let p = self.mob_pos(m)?;
                let d = d2(cp, p);
                let in_area = d <= r2 && d >= min2;
                let los = Some(m) == center
                    || spell.npc_no_los
                    || no_los
                    || los_from
                        .zip(self.combat_body(m))
                        .is_some_and(|(a, b)| self.melee_los(a, b));
                (in_area && los).then_some((d, m))
            })
            .collect()
    }

    /// One wave of a beacon (`EntityList::AESpell` centered on it): the mobs around `pos` the
    /// caster's spell may hit, nearest first, at most `cap` of them (the beacon's count; `None` is
    /// the spell's usual cap).
    pub(crate) fn beacon_wave_targets(
        &mut self,
        caster: u16,
        spell: &SpellData,
        pos: [f32; 4],
        affect_caster: bool,
        cap: Option<i32>,
    ) -> Vec<u16> {
        let detrimental = spell.formula.detrimental;
        let mut v = self.ae_candidates(
            caster,
            spell,
            pos,
            Some(crate::combat::Body::at(pos)),
            None,
            false,
            false,
        );
        let can_combat = self.zone.as_ref().is_some_and(|z| z.can_combat);
        v.retain(|&(_, m)| {
            if m == caster {
                // "you can attack yourself" where combat is done: a detrimental wave takes the caster, a beneficial one
                // leaves it out, and the other way round where none is
                affect_caster && detrimental == can_combat
            } else if detrimental {
                self.attack_allowed_rules(caster, m)
            } else {
                self.spell_affects(caster, m, false) && !self.attack_allowed_rules(caster, m)
            }
        });
        v.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal));
        let max = cap.unwrap_or_else(|| self.aoe_max_targets(caster, spell));
        let mut out: Vec<u16> = v.into_iter().map(|(_, m)| m).collect();
        if max > 0 {
            out.truncate(max as usize);
        }
        out
    }

    /// The target cap of `EntityList::AESpell`: the spell's own `aemaxtargets`, else a player's
    /// detrimental targeted AE (not Lull or Mez) or point blank AE gets its rule, else
    /// `Spells:DefaultAOEMaxTargets`; 0 means no cap. (`Spells:OldRainTargets` only changes how a
    /// rain's count carries over its waves: beacons.rs.)
    pub(crate) fn aoe_max_targets(&self, caster: u16, spell: &SpellData) -> i32 {
        use st::*;
        let f = &spell.formula;
        let is_npc = self.entity.npcs.contains_key(&caster);
        let targetable = matches!(
            f.target_type,
            AE_TARGET
                | TARGET_AE_TAP
                | AE_TARGET_HATE_LIST
                | TARGET_AE_NO_PLAYERS_PETS
                | UNDEAD_AE
                | SUMMONED_AE
        );
        // IsPBAESpell: an aoe_range and no target required
        let pbae = spell.aoe_range > 0.0 && matches!(f.target_type, 2 | SELF | 4 | RING | BEAM);
        let (lull, mez) = (18, 31);
        if spell.ae_max_targets > 0 {
            spell.ae_max_targets
        } else if targetable
            && f.detrimental
            && !is_npc
            && !f.effect_id.contains(&lull)
            && !f.effect_id.contains(&mez)
        {
            self.rules.i("Spells:TargetedAOEMaxTargets")
        } else if pbae && f.detrimental && !is_npc {
            self.rules.i("Spells:PointBlankAOEMaxTargets")
        } else {
            self.rules.i("Spells:DefaultAOEMaxTargets")
        }
    }

    /// `EntityList::AESpell`: an NPC's area spell reaches another NPC (unless it is an NPC only area spell) only by
    /// faction: a detrimental one the caster has aggro on or that scowls or threatens it, a beneficial one an
    /// amiable or better.
    fn npc_ae_faction_ok(&self, caster: u16, m: u16, spell: &SpellData, harmful: bool) -> bool {
        use eq_formulas::faction::value::{AMIABLY, SCOWLS, THREATENINGLY};
        // `Bot::IsNPC()` is false
        let is_npc = |id| self.entity.npcs.get(&id).is_some_and(|n| n.bot.is_none());
        if !is_npc(caster) || !is_npc(m) || spell.formula.target_type == st::AREA_NPC_ONLY {
            return true;
        }
        let con = self.reverse_faction_con(m, caster);
        if harmful {
            self.entity.npcs[&caster].combat.hate.contains(m)
                || matches!(con, THREATENINGLY | SCOWLS)
        } else {
            con <= AMIABLY
        }
    }

    /// `EntityList::AESpell` (effects.cpp:1142): ST_TargetAENoPlayersPets leaves out `IsPetOwnerOfClientBot` mobs, the pets of
    /// players and bots (not a charmed pet), the centre of the area too
    fn no_players_pets_skip(&self, spell: &SpellData, m: u16) -> bool {
        spell.formula.target_type == st::TARGET_AE_NO_PLAYERS_PETS
            && self
                .entity
                .npcs
                .get(&m)
                .is_some_and(|n| self.pet_owner_kind(n).0)
    }

    /// `EntityList::AESpell` (effects.cpp:1146): ST_AreaClientOnly takes players and bots, ST_AreaNPCOnly NPCs (a merc is one,
    /// a bot is not)
    fn area_only_ok(&self, m: u16, spell: &SpellData) -> bool {
        match spell.formula.target_type {
            st::AREA_CLIENT_ONLY => self.is_of_client_bot(m),
            st::AREA_NPC_ONLY => !self.is_of_client_bot(m),
            _ => true,
        }
    }

    /// pcnpc_only_flag: 1 = players only, 2 = NPCs only
    fn pc_npc_ok(&self, id: u16, spell: &SpellData) -> bool {
        // `IsOfClientBotMerc`: a bot or a merc counts as a player here
        let pc = self.entity.clients.contains_key(&id)
            || self.is_merc_entity(id)
            || self.entity.npcs.get(&id).is_some_and(|n| n.bot.is_some());
        match spell.pcnpc_only {
            1 => pc,
            2 => !pc,
            _ => true,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `Mob::CalcSpellPowerDistanceMod`: a spell with distance columns scales its effect values by the caster's
    /// distance to the target (1.0 at `min_dist`, 3.0 at `max_dist` here: 2.0 at half way, 3.0 beyond the end);
    /// a later spell without them lands at its own value. Before, the distance columns were read by nothing
    /// but the quest predicate and every target took the base value.
    #[tokio::test]
    async fn the_distance_mod_scales_a_spell_by_the_distance_to_its_target() {
        let (mut s, caster, npc) = crate::spell_effects::tests::zone_fixture();
        s.entity.clients.get_mut(&caster).unwrap().position = [0.0, 0.0, 0.0, 0.0];
        let far = s.add_npc(Npc::new(
            Arc::new(NpcType {
                class_: 1,
                level: 10,
                max_hp: 100,
                current_hp: 100,
                ..Default::default()
            }),
            0,
            [0.0, 150.0, 0.0, 0.0],
            None,
        ));
        s.entity.npcs.get_mut(&npc).unwrap().position = [30.0, 40.0, 0.0, 0.0];
        let mut nuke = crate::spell_effects::tests::spell(4100, 0, -10, 0, true);
        nuke.formula.target_type = st::TARGET;
        nuke.formula.no_resist = 1;
        nuke.range = 200.0;
        nuke.extra.ints.min_dist = 0.0;
        nuke.extra.ints.max_dist = 100.0;
        nuke.extra.ints.min_dist_mod = 1.0;
        nuke.extra.ints.max_dist_mod = 3.0;
        s.spells.insert_for_test(nuke.clone());
        let nuke = Arc::new(nuke);
        s.spell_finished(caster, npc, &nuke).await;
        s.spell_finished(caster, far, &nuke).await;
        assert_eq!(s.entity.npcs[&npc].current_hp, 80);
        assert_eq!(s.entity.npcs[&far].current_hp, 70);
        let mut plain = crate::spell_effects::tests::spell(4101, 0, -10, 0, true);
        plain.formula.target_type = st::TARGET;
        plain.formula.no_resist = 1;
        plain.range = 200.0;
        s.spells.insert_for_test(plain.clone());
        s.spell_finished(caster, npc, &Arc::new(plain)).await;
        assert_eq!(s.entity.npcs[&npc].current_hp, 70);
    }

    /// `EntityList::AESpell`, `Mob::BeamDirectional` and `Mob::ConeDirectional` ask `IsAttackAllowed` of every victim of a
    /// detrimental spell (effects.cpp:1198, spells.cpp:7037, :7129): a mount or an untargetable NPC is left out without a
    /// word and takes no place under the target cap, a GM's spell too, and in a zone with no combat an NPC's area spell
    /// takes nobody. Before, they filled the cap and each was then told "did not take hold".
    #[tokio::test]
    async fn an_area_spell_leaves_out_what_may_not_be_attacked() {
        let (mut s, caster, npc) = crate::spell_effects::tests::zone_fixture();
        s.zone.as_mut().unwrap().can_combat = true;
        let c = s.entity.clients.get_mut(&caster).unwrap();
        c.position = [0.0; 4];
        c.pp.gm = 1;
        let add = |s: &mut Server, bodytype: u8, y: f32| {
            s.add_npc(Npc::new(
                Arc::new(NpcType {
                    level: 10,
                    max_hp: 100,
                    current_hp: 100,
                    bodytype,
                    ..Default::default()
                }),
                0,
                [0.0, y, 0.0, 0.0],
                None,
            ))
        };
        // the nearest two may not be attacked
        let mount = add(&mut s, 1, 1.0);
        let untargetable = add(&mut s, 11, 2.0);
        s.entity.npcs.get_mut(&mount).unwrap().is_horse = true;
        s.entity.npcs.get_mut(&npc).unwrap().position = [0.0, 5.0, 0.0, 0.0];
        for (target_type, id) in [
            (st::AE_CASTER, 4102),
            (st::BEAM, 4103),
            (st::DIRECTIONAL, 4104),
        ] {
            let mut nova = crate::spell_effects::tests::spell(id, 0, -10, 0, true);
            nova.formula.target_type = target_type;
            nova.range = 50.0;
            nova.aoe_range = 50.0;
            nova.npc_no_los = true;
            nova.ae_max_targets = 1;
            nova.cone_start = 300;
            nova.cone_stop = 60;
            // (the cap of a client's point blank area spell)
            let hit = s.spell_target_list(caster, caster, &nova);
            assert_eq!(hit, vec![npc], "target type {target_type}");
        }
        let mut wave = crate::spell_effects::tests::spell(4105, 0, -10, 0, true);
        wave.aoe_range = 50.0;
        wave.npc_no_los = true;
        let pos = [0.0; 4];
        let hit = s.beacon_wave_targets(caster, &wave, pos, false, None);
        assert!(
            !hit.contains(&mount) && !hit.contains(&untargetable),
            "{hit:?}"
        );
        assert!(hit.contains(&npc));
        // an NPC's area spell at the player, where no combat is done
        wave.formula.target_type = st::AE_CASTER;
        assert_eq!(s.spell_target_list(npc, npc, &wave), vec![caster]);
        s.zone.as_mut().unwrap().can_combat = false;
        assert_eq!(s.spell_target_list(npc, npc, &wave), Vec::<u16>::new());
    }

    /// A spell of `target_type` around 50 units that needs no sight.
    fn nova(id: u16, target_type: i32, detrimental: bool) -> SpellData {
        let mut s = crate::spell_effects::tests::spell(id, 0, -10, 0, detrimental);
        s.formula.target_type = target_type;
        s.formula.good_effect = i8::from(!detrimental);
        s.range = 50.0;
        s.aoe_range = 50.0;
        s.npc_no_los = true;
        s
    }

    /// `Beacon::Process` (beacon.cpp) lets a player's rain reach the player: a detrimental one hits it where combat is done
    /// ("you can attack yourself"), a beneficial one only where none is. Before, a wave never hit its caster and a
    /// beneficial one always took it.
    #[tokio::test]
    async fn a_rain_reaches_its_own_caster_as_is_attack_allowed_says() {
        let (mut s, caster, _npc) = crate::spell_effects::tests::zone_fixture();
        s.entity.clients.get_mut(&caster).unwrap().position = [0.0; 4];
        for (can_combat, detrimental) in
            [(true, true), (true, false), (false, false), (false, true)]
        {
            s.zone.as_mut().unwrap().can_combat = can_combat;
            let wave = nova(4110, st::AE_TARGET, detrimental);
            let hit = s.beacon_wave_targets(caster, &wave, [0.0; 4], true, None);
            assert_eq!(
                hit.contains(&caster),
                can_combat == detrimental,
                "combat {can_combat}, detrimental {detrimental}"
            );
        }
    }

    fn mob(s: &mut Server, y: f32) -> u16 {
        s.add_npc(Npc::new(
            Arc::new(NpcType {
                level: 10,
                max_hp: 100,
                current_hp: 100,
                ..Default::default()
            }),
            0,
            [0.0, y, 0.0, 0.0],
            None,
        ))
    }

    /// A detrimental area spell asks `IsAttackAllowed` of its victims and no side: it takes another mob's summoned pet, and
    /// an NPC's takes the NPCs it hates. An NPC's pet's single target spell reaches a player. Before, every NPC with a pet
    /// state counted as the players' side.
    #[tokio::test]
    async fn an_npcs_pet_is_not_the_players_side() {
        let (mut s, caster, npc) = crate::spell_effects::tests::zone_fixture();
        s.zone.as_mut().unwrap().can_combat = true;
        s.entity.clients.get_mut(&caster).unwrap().position = [0.0; 4];
        let pet = mob(&mut s, 4.0);
        s.entity.npcs.get_mut(&pet).unwrap().pet =
            Some(crate::pets::PetState::new(npc, Vec::new(), 0, 0, 0));
        let blast = nova(4111, st::AE_CASTER, true);
        let hit = s.spell_target_list(caster, caster, &blast);
        assert!(
            hit.contains(&pet),
            "a player's area takes an NPC's pet: {hit:?}"
        );
        let other = mob(&mut s, 6.0);
        s.entity
            .npcs
            .get_mut(&npc)
            .unwrap()
            .combat
            .hate
            .add(other, 1, 0);
        let hit = s.spell_target_list(npc, npc, &blast);
        assert!(
            hit.contains(&other),
            "an NPC's area takes what it hates: {hit:?}"
        );
        let bolt = nova(4112, st::TARGET, true);
        assert_eq!(s.spell_target_list(pet, caster, &bolt), vec![caster]);
    }

    fn player(s: &mut Server, port: u16, pvp: u8) -> u16 {
        let addr = format!("127.0.0.1:{port}").parse().unwrap();
        let mut c = crate::client::Client::new(addr, 0, &s.rules);
        c.client_state = crate::client::ClientState::Connected;
        c.conn_state = crate::client::ConnState::ClientConnectFinished;
        c.position = [0.0, 3.0, 0.0, 0.0];
        c.pp.pvp = pvp;
        s.entity.add_client(c)
    }

    /// ST_AETargetHateList with a range hits the caster's hate list around the target and no bystander, however many
    /// (spells.cpp:2627, hate_list.cpp:803). Before, it was an ordinary targeted area spell with its cap.
    #[tokio::test]
    async fn a_ranged_hate_list_area_hits_the_hate_list_only() {
        let (mut s, _caster, npc) = crate::spell_effects::tests::zone_fixture();
        s.zone.as_mut().unwrap().can_combat = true;
        let hated = [player(&mut s, 11, 0), player(&mut s, 12, 0)];
        let bystander = player(&mut s, 13, 0);
        for id in hated {
            s.entity
                .npcs
                .get_mut(&npc)
                .unwrap()
                .combat
                .hate
                .add(id, 1, 0);
        }
        let mut wrath = nova(4113, st::AE_TARGET_HATE_LIST, true);
        wrath.ae_max_targets = 1;
        let mut hit = s.spell_target_list(npc, hated[0], &wrath);
        hit.sort_unstable();
        assert_eq!(hit, hated, "bystander {bystander}");
    }

    /// A beneficial area spell leaves out whom the caster may attack: a player in PvP, to a caster in PvP (effects.cpp,
    /// `AESpell`). Before, the two counted as one side.
    #[tokio::test]
    async fn a_beneficial_area_leaves_out_an_opponent_in_pvp() {
        let (mut s, caster, _npc) = crate::spell_effects::tests::zone_fixture();
        s.zone.as_mut().unwrap().can_combat = true;
        let c = s.entity.clients.get_mut(&caster).unwrap();
        c.position = [0.0; 4];
        c.pp.pvp = 1;
        let foe = player(&mut s, 14, 1);
        let heal = nova(4114, st::AE_CASTER, false);
        assert!(!s.spell_target_list(caster, caster, &heal).contains(&foe));
        let hit = s.beacon_wave_targets(caster, &heal, [0.0; 4], true, None);
        assert!(!hit.contains(&foe), "{hit:?}");
    }

    /// `BeamDirectional` / `ConeDirectional` (spells.cpp:6985, :7069): an NPC's beam or cone takes another NPC only when it
    /// hates it or looks at it threateningly, a beneficial spell too (`beneficial_targets` is a client's); a bot is no NPC
    /// there. Before, an NPC's frontal breath hit its own adds and guards.
    #[tokio::test]
    async fn an_npcs_beam_and_cone_spare_the_npcs_it_does_not_hate() {
        let (mut s, caster, npc) = crate::spell_effects::tests::zone_fixture();
        s.zone.as_mut().unwrap().can_combat = true;
        s.entity.clients.get_mut(&caster).unwrap().position = [0.0, 3.0, 0.0, 0.0];
        s.entity.npcs.get_mut(&npc).unwrap().position = [0.0; 4];
        let hated = mob(&mut s, 4.0);
        let other = mob(&mut s, 6.0);
        s.entity
            .npcs
            .get_mut(&npc)
            .unwrap()
            .combat
            .hate
            .add(hated, 1, 0);
        for (target_type, detrimental) in [
            (st::BEAM, true),
            (st::DIRECTIONAL, true),
            (st::BEAM, false),
            (st::DIRECTIONAL, false),
        ] {
            let mut breath = nova(4120, target_type, detrimental);
            breath.cone_start = 300;
            breath.cone_stop = 60;
            let mut hit = s.spell_target_list(npc, npc, &breath);
            hit.sort_unstable();
            let mut want = vec![caster, hated];
            want.sort_unstable();
            assert_eq!(hit, want, "type {target_type}, detrimental {detrimental}");
        }
        let row = eq_db_repos::tables::bot_data::BotData {
            name: "Ownbot".into(),
            race: 1,
            class_: 1,
            level: 20,
            hp: 500,
            ..Default::default()
        };
        let bot = s.add_bot(crate::bot::spawn::bot_from_data(&row, None));
        let n = s.entity.npcs.get_mut(&bot).unwrap();
        n.bot.as_mut().unwrap().owner = Some(caster);
        n.position = [0.0; 4];
        let breath = nova(4121, st::BEAM, true);
        let hit = s.spell_target_list(bot, bot, &breath);
        assert!(hit.contains(&other), "a bot is no NPC: {hit:?}");
    }

    /// `AESpell` asks its filters of the mob in the centre too (effects.cpp:1130-1212): an NPC's targeted area spell aimed at
    /// an NPC it does not hate leaves that one out. Before, the aim was hit whatever they said.
    #[tokio::test]
    async fn an_area_spells_centre_meets_the_filters_too() {
        let (mut s, caster, npc) = crate::spell_effects::tests::zone_fixture();
        s.zone.as_mut().unwrap().can_combat = true;
        s.entity.clients.get_mut(&caster).unwrap().position = [0.0, 3.0, 0.0, 0.0];
        s.entity.npcs.get_mut(&npc).unwrap().position = [0.0; 4];
        let other = mob(&mut s, 4.0);
        let mut blast = nova(4124, st::AE_TARGET, true);
        assert_eq!(s.spell_target_list(npc, other, &blast), vec![caster]);
        let hate = &mut s.entity.npcs.get_mut(&npc).unwrap().combat.hate;
        hate.add(other, 1, 0);
        assert!(s.spell_target_list(npc, other, &blast).contains(&other));
        blast.min_range = 2.0;
        assert_eq!(s.spell_target_list(npc, other, &blast), Vec::<u16>::new());
    }

    /// `AESpell` (effects.cpp:1146-1152): ST_AreaClientOnly takes players only, ST_AreaNPCOnly NPCs only and those without a
    /// look at their faction. Before, both took everybody.
    #[tokio::test]
    async fn area_client_only_and_npc_only_spells_take_their_kind() {
        let (mut s, caster, npc) = crate::spell_effects::tests::zone_fixture();
        s.zone.as_mut().unwrap().can_combat = true;
        s.entity.clients.get_mut(&caster).unwrap().position = [0.0, 3.0, 0.0, 0.0];
        s.entity.npcs.get_mut(&npc).unwrap().position = [0.0; 4];
        let other = mob(&mut s, 4.0);
        let hate = &mut s.entity.npcs.get_mut(&npc).unwrap().combat.hate;
        hate.add(other, 1, 0);
        let unhated = mob(&mut s, 6.0);
        for (target_type, want) in [
            (st::AREA_CLIENT_ONLY, vec![caster]),
            (st::AREA_NPC_ONLY, vec![other, unhated]),
        ] {
            let blast = nova(4125, target_type, true);
            let list = s.spell_target_list(npc, npc, &blast);
            let wave = s.beacon_wave_targets(npc, &blast, [0.0; 4], false, None);
            assert_eq!(list, want, "type {target_type}");
            assert_eq!(wave, want, "type {target_type}, a beacon's wave");
        }
    }

    /// `IsAttackAllowed` is true for two plain NPCs (aggro.cpp:882): an NPC's pet's single target nuke reaches another NPC.
    /// Before, the two counted as one side and the cast did nothing.
    #[tokio::test]
    async fn an_npcs_pet_nukes_another_npc() {
        let (mut s, _caster, npc) = crate::spell_effects::tests::zone_fixture();
        s.zone.as_mut().unwrap().can_combat = true;
        let pet = mob(&mut s, 4.0);
        s.entity.npcs.get_mut(&pet).unwrap().pet =
            Some(crate::pets::PetState::new(npc, Vec::new(), 0, 0, 0));
        let other = mob(&mut s, 6.0);
        let bolt = nova(4122, st::TARGET, true);
        assert_eq!(s.spell_target_list(pet, other, &bolt), vec![other]);
        assert!(s.spell_target_list(pet, npc, &bolt).is_empty(), "its owner");
    }

    /// `AESpell` asks `IsAttackAllowed` of a beneficial spell's targets whoever casts (effects.cpp:1220), and two NPCs may
    /// attack each other: an NPC's area heal reaches its own pet, and other amiable NPCs only where no combat is done.
    #[tokio::test]
    async fn an_npcs_area_heal_reaches_amiable_npcs_only_without_combat() {
        let (mut s, _caster, npc) = crate::spell_effects::tests::zone_fixture();
        std::sync::Arc::make_mut(&mut s.combat_data)
            .npc_factions
            .insert(5, 7);
        let friend = mob(&mut s, 4.0);
        let pet = mob(&mut s, 6.0);
        for id in [npc, friend, pet] {
            let n = s.entity.npcs.get_mut(&id).unwrap();
            std::sync::Arc::make_mut(&mut n.npc_type).combat.faction = 5;
        }
        s.entity.npcs.get_mut(&npc).unwrap().position = [0.0; 4];
        s.entity.npcs.get_mut(&pet).unwrap().pet =
            Some(crate::pets::PetState::new(npc, Vec::new(), 0, 0, 0));
        let heal = nova(4123, st::AE_CASTER, false);
        for (can_combat, reached) in [(true, false), (false, true)] {
            s.zone.as_mut().unwrap().can_combat = can_combat;
            let list = s.spell_target_list(npc, npc, &heal);
            let wave = s.beacon_wave_targets(npc, &heal, [0.0; 4], false, None);
            for hit in [list, wave] {
                assert!(hit.contains(&pet), "its pet, combat {can_combat}: {hit:?}");
                assert_eq!(
                    hit.contains(&friend),
                    reached,
                    "combat {can_combat}: {hit:?}"
                );
            }
        }
    }

    /// `CAHateList` (spells.cpp:2720): the hate list within max(range, aoe_range), and past min_range. Before, only
    /// aoe_range counted.
    #[tokio::test]
    async fn a_hate_list_spell_reaches_the_longer_of_its_ranges() {
        let (mut s, _caster, npc) = crate::spell_effects::tests::zone_fixture();
        s.zone.as_mut().unwrap().can_combat = true;
        s.entity.npcs.get_mut(&npc).unwrap().position = [0.0; 4];
        let [close, near, far] = [2.0, 40.0, 80.0].map(|y| mob(&mut s, y));
        for id in [close, near, far] {
            s.entity
                .npcs
                .get_mut(&npc)
                .unwrap()
                .combat
                .hate
                .add(id, 1, 0);
        }
        let mut roar = nova(4124, st::HATE_LIST, true);
        roar.range = 100.0;
        roar.min_range = 10.0;
        let mut hit = s.spell_target_list(npc, npc, &roar);
        hit.sort_unstable();
        assert_eq!(hit, vec![near, far], "not {close}");
    }

    /// `Mob::SpellOnTarget`'s check of a beneficial spell is a client's only (`if (IsClient() && spelltar != this)`, spells.cpp:4170):
    /// an NPC caster, a pet too, gives a beneficial single target spell to an NPC that is not on its side; its detrimental one at its
    /// owner is still dropped (`IsAttackAllowed`). Before, a pet's beneficial spell was dropped by `spell_affects`.
    #[tokio::test]
    async fn a_pets_beneficial_spell_reaches_any_target_its_detrimental_one_does_not() {
        let (mut s, owner, npc) = crate::spell_effects::tests::zone_fixture();
        let mut pet = Npc::new(
            Arc::new(NpcType {
                max_hp: 100,
                current_hp: 100,
                level: 10,
                ..Default::default()
            }),
            0,
            [1.0, 1.0, 0.0, 0.0],
            None,
        );
        pet.pet = Some(crate::pets::PetState::new(
            owner,
            b"Owner".to_vec(),
            crate::pets::pet_type::NORMAL,
            0,
            0,
        ));
        let pet = s.add_npc(pet);
        let mut buff = crate::spell_effects::tests::spell(4103, 0, 5, 0, true);
        buff.formula.target_type = st::TARGET;
        buff.formula.detrimental = false;
        assert_eq!(s.spell_target_list(pet, npc, &buff), vec![npc]);
        let mut nuke = crate::spell_effects::tests::spell(4104, 0, -5, 0, true);
        nuke.formula.target_type = st::TARGET;
        assert!(s.spell_target_list(pet, owner, &nuke).is_empty());
        assert_eq!(s.spell_target_list(pet, npc, &nuke), vec![npc]);
    }

    /// `Mob::SpellOnTarget` skips its beneficial checks for a harmony spell (`!IsHarmonySpell(spell_id)`, spells.cpp:4166): a
    /// player's beneficial lull is cast at an NPC that is not on the players' side, a beneficial buff is not. A detrimental lull
    /// meets `IsAttackAllowed` (spells.cpp:3915) like any other detrimental spell: a pet's at its owner is dropped.
    #[tokio::test]
    async fn a_beneficial_harmony_spell_skips_the_beneficial_check_a_detrimental_one_does_not_skip_the_attack_check()
     {
        let (mut s, owner, npc) = crate::spell_effects::tests::zone_fixture();
        let mut buff = crate::spell_effects::tests::spell(4103, 0, 5, 0, true);
        buff.formula.target_type = st::TARGET;
        buff.formula.detrimental = false;
        let mut lull = crate::spell_effects::tests::spell(4105, 18 /* SE_Lull */, -5, 0, true);
        lull.formula.target_type = st::TARGET;
        lull.formula.detrimental = false;
        assert!(s.spell_target_list(owner, npc, &buff).is_empty());
        assert_eq!(s.spell_target_list(owner, npc, &lull), vec![npc]);
        // a pet's detrimental lull at its owner
        let mut pet = Npc::new(
            Arc::new(NpcType {
                max_hp: 100,
                current_hp: 100,
                level: 10,
                ..Default::default()
            }),
            0,
            [1.0, 1.0, 0.0, 0.0],
            None,
        );
        pet.pet = Some(crate::pets::PetState::new(
            owner,
            b"Owner".to_vec(),
            crate::pets::pet_type::NORMAL,
            0,
            0,
        ));
        let pet = s.add_npc(pet);
        lull.formula.detrimental = true;
        assert!(s.spell_target_list(pet, owner, &lull).is_empty());
    }

    /// `Mob::SpellOnTarget` (spells.cpp:4166): "GMs can cast on anything": a GM's beneficial single target spell is
    /// cast on an NPC that is not on the players' side, a player's is not. Before, the target list dropped it.
    #[tokio::test]
    async fn a_gm_casts_a_beneficial_spell_on_an_npc() {
        let (mut s, caster, npc) = crate::spell_effects::tests::zone_fixture();
        let mut buff = crate::spell_effects::tests::spell(4102, 0, 5, 0, true);
        buff.formula.target_type = st::TARGET;
        buff.formula.detrimental = false;
        let buff = Arc::new(buff);
        assert!(s.spell_target_list(caster, npc, &buff).is_empty());
        s.entity.clients.get_mut(&caster).unwrap().pp.gm = 1;
        assert_eq!(s.spell_target_list(caster, npc, &buff), vec![npc]);
    }

    #[test]
    fn target_types_map_to_cast_actions() {
        assert_eq!(cast_action(st::SELF, 0.0), CastAction::Single);
        assert_eq!(cast_action(st::AE_CASTER, 0.0), CastAction::AeCaster);
        assert_eq!(cast_action(st::AE_TARGET, 100.0), CastAction::AeTarget);
        assert_eq!(cast_action(st::GROUP, 0.0), CastAction::Group);
        assert_eq!(cast_action(st::HATE_LIST, 0.0), CastAction::HateList);
        // an area spell with a range is cast on a target, without one around the caster
        assert_eq!(cast_action(st::AREA_NPC_ONLY, 50.0), CastAction::AeTarget);
        assert_eq!(cast_action(st::AREA_NPC_ONLY, 0.0), CastAction::AeCaster);
        assert_eq!(
            cast_action(st::AE_TARGET_HATE_LIST, 0.0),
            CastAction::HateList
        );
        assert_eq!(cast_action(st::BEAM, 0.0), CastAction::Beam);
        assert_eq!(cast_action(st::DIRECTIONAL, 0.0), CastAction::Cone);
    }

    use std::sync::Arc;

    use crate::client::{Client, ClientState, ConnState};
    use crate::groups::Group;
    use crate::npc::Npc;
    use crate::npc_types::NpcType;
    use eq_db_repos::tables::spells_new::SpellsNew;

    fn spell(target_type: i32, detrimental: bool) -> SpellData {
        let mut s = SpellData::from_row(SpellsNew::default(), 700);
        s.formula.target_type = target_type;
        s.formula.detrimental = detrimental;
        s.range = 200.0;
        s.aoe_range = 50.0;
        s
    }

    fn world() -> Server {
        let (mut s, _) = crate::itest::server(
            0,
            crate::itest::dead_db(),
            vec![crate::itest::test_zone_row()],
        );
        s.zone = Some(crate::zone::Zone::new(
            &s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0,
        ));
        s
    }

    fn client(s: &mut Server, name: &str, pos: [f32; 4]) -> u16 {
        let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
        c.client_state = ClientState::Connected;
        c.conn_state = ConnState::ClientConnectFinished;
        c.name = name.as_bytes().to_vec();
        c.position = pos;
        s.entity.add_client(c)
    }

    fn npc(s: &mut Server, pos: [f32; 4]) -> u16 {
        s.add_npc(Npc::new(
            Arc::new(NpcType {
                max_hp: 50,
                current_hp: 50,
                level: 5,
                ..Default::default()
            }),
            0,
            pos,
            None,
        ))
    }

    /// `Mob::SpellFinished`: a beneficial point blank spell hits the caster by itself first, outside the area loop and its
    /// target cap (`affect_caster` is false for `ST_AECaster`); an NPC caster is no target of its own area spell.
    #[test]
    fn a_beneficial_point_blank_spell_hits_the_caster_outside_the_cap() {
        let mut s = world();
        let me = client(&mut s, "Caster", [0.0; 4]);
        let ally = client(&mut s, "Ally", [10.0, 0.0, 0.0, 0.0]);
        let second = client(&mut s, "Second", [20.0, 0.0, 0.0, 0.0]);
        let mut sp = spell(st::AE_CASTER, false);
        sp.ae_max_targets = 1;
        assert_eq!(
            s.spell_target_list(me, me, &sp),
            vec![me, ally],
            "the caster, then one of the others (the cap counts the loop only)"
        );
        sp.ae_max_targets = 0;
        assert_eq!(s.spell_target_list(me, me, &sp), vec![me, ally, second]);
        // an NPC casting a beneficial area spell on a friend is no target of it
        let boss = npc(&mut s, [100.0, 0.0, 0.0, 0.0]);
        let friend = npc(&mut s, [110.0, 0.0, 0.0, 0.0]);
        let mut heal = spell(st::AE_TARGET, false);
        heal.aoe_range = 50.0;
        heal.range = 200.0;
        let list = s.spell_target_list(boss, friend, &heal);
        assert!(
            !list.contains(&boss),
            "the NPC caster is left out of the loop: {list:?}"
        );
        // two NPCs may attack each other, so `AESpell` leaves the friend out too (aggro.cpp:882, effects.cpp:1220)
        assert!(!list.contains(&friend), "{list:?}");
    }

    #[test]
    fn area_around_the_caster_hits_the_enemies_in_range_nearest_first_up_to_the_limit() {
        let mut s = world();
        let me = client(&mut s, "Caster", [0.0; 4]);
        let (near, mid, far) = (
            npc(&mut s, [10.0, 0.0, 0.0, 0.0]),
            npc(&mut s, [30.0, 0.0, 0.0, 0.0]),
            npc(&mut s, [100.0, 0.0, 0.0, 0.0]),
        );
        let mut sp = spell(st::AE_CASTER, true);
        assert_eq!(s.spell_target_list(me, me, &sp), vec![near, mid]);
        sp.ae_max_targets = 1;
        assert_eq!(s.spell_target_list(me, me, &sp), vec![near]);
        // an area spell centered on a target hits around it (and the target)
        sp.ae_max_targets = 0;
        sp.formula.target_type = st::AE_TARGET;
        assert_eq!(s.spell_target_list(me, far, &sp), vec![far]);
        // the caster, 30 from the center, stands in its own detrimental targeted AE (affect_caster)
        assert_eq!(s.spell_target_list(me, mid, &sp), vec![mid, near, me]);
        // players only: no NPC is hit, the caster (a player in the area) is
        sp.pcnpc_only = 1;
        assert_eq!(s.spell_target_list(me, mid, &sp), vec![me]);
    }

    /// `EntityList::AESpell` treats the caster as attackable by itself (`IsAttackAllowed`: "you can attack yourself"):
    /// a player's detrimental targeted area spell hits the caster when it stands inside the area; a beneficial one
    /// centered on another does not (found by the `spfx` scenario: Sunbeam blinded its own caster upstream).
    #[test]
    fn a_detrimental_target_area_spell_hits_its_own_caster() {
        let mut s = world();
        s.zone.as_mut().unwrap().can_combat = true;
        let me = client(&mut s, "Caster", [0.0; 4]);
        let target = npc(&mut s, [10.0, 0.0, 0.0, 0.0]);
        let mut sp = spell(st::AE_TARGET, true);
        sp.formula.detrimental = true;
        assert_eq!(s.spell_target_list(me, target, &sp), vec![target, me]);
        // not in a no combat zone, where nothing may attack anything
        s.zone.as_mut().unwrap().can_combat = false;
        assert!(!s.spell_target_list(me, target, &sp).contains(&me));
        // a beneficial one centered on another leaves the caster out of the loop
        s.zone.as_mut().unwrap().can_combat = true;
        let mut heal = spell(st::AE_TARGET, false);
        heal.formula.detrimental = false;
        assert!(!s.spell_target_list(me, target, &heal).contains(&me));
    }

    /// `EntityList::AESpell` of ST_TargetAENoPlayersPets (50) leaves out `IsPetOwnerOfClientBot` mobs (upstream effects.cpp:1142):
    /// the pets of players and bots, also a bot's swarm pet and a pet that is the centre of the area; a charmed pet is not
    /// one (`NPC::PetOnSpawn` flags only a pet that is not charmed, and a charm comes after the spawn). Before, they were hit.
    #[test]
    fn a_no_players_pets_area_spell_leaves_the_pets_of_players_and_bots_out() {
        use crate::bot::spawn::bot_from_data;
        use eq_db_repos::tables::bot_data::BotData;
        let mut s = world();
        let me = client(&mut s, "Caster", [0.0; 4]);
        let friend = client(&mut s, "Friend", [5.0, 0.0, 0.0, 0.0]);
        let enemy = npc(&mut s, [10.0, 0.0, 0.0, 0.0]);
        let pet = npc(&mut s, [12.0, 0.0, 0.0, 0.0]);
        let charmed = npc(&mut s, [14.0, 0.0, 0.0, 0.0]);
        let swarm = npc(&mut s, [16.0, 0.0, 0.0, 0.0]);
        let row = BotData {
            bot_id: 7,
            owner_id: 1,
            name: "Botty".into(),
            race: 1,
            class_: 2,
            level: 20,
            hp: 100,
            ..Default::default()
        };
        let bot = s.add_bot(bot_from_data(&row, None));
        let owned = |owner, kind| {
            Some(crate::pets::PetState::new(
                owner,
                b"Owner".to_vec(),
                kind,
                0,
                0,
            ))
        };
        s.entity.npcs.get_mut(&pet).unwrap().pet = owned(friend, crate::pets::pet_type::NORMAL);
        s.entity.npcs.get_mut(&charmed).unwrap().pet =
            owned(friend, crate::pets::pet_type::CHARMED);
        s.entity.npcs.get_mut(&swarm).unwrap().swarm = Some(crate::pet_kinds::SwarmInfo {
            owner: bot,
            owner_bonus: Default::default(),
            duration: crate::timer::Timer::new(60_000),
            target: 0,
        });
        let sp = spell(st::TARGET_AE_NO_PLAYERS_PETS, true);
        let mut hit: Vec<u16> = s
            .ae_candidates(me, &sp, [0.0; 4], None, None, false, true)
            .into_iter()
            .map(|(_, m)| m)
            .collect();
        hit.sort_unstable();
        let mut want = vec![me, friend, enemy, charmed, bot];
        want.sort_unstable();
        assert_eq!(
            hit, want,
            "the pet and the bot's swarm pet are left out, the bot is hit"
        );
        // the pet as the centre target of an NPC's spell is left out too (a client caster could not hit it anyway)
        let foe = npc(&mut s, [3.0, 0.0, 0.0, 0.0]);
        assert!(!s.spell_target_list(foe, pet, &sp).contains(&pet));
    }

    /// A ring spell lands around the ground location of the caster's `OP_CastSpell`, not its target; the
    /// caster is not hit.
    #[test]
    fn a_ring_spell_lands_at_the_ring_location() {
        let mut s = world();
        let me = client(&mut s, "Caster", [0.0; 4]);
        let at_ring = npc(&mut s, [200.0, 0.0, 0.0, 0.0]);
        let near_me = npc(&mut s, [10.0, 0.0, 0.0, 0.0]);
        let mut sp = spell(st::RING, true);
        sp.formula.target_type = st::RING;
        sp.npc_no_los = true;
        s.entity.clients.get_mut(&me).unwrap().casting.target_ring = [200.0, 0.0, 0.0];
        assert_eq!(s.spell_aim(me, near_me, &sp), Some(me));
        assert_eq!(s.spell_target_list(me, me, &sp), vec![at_ring]);
        s.entity.clients.get_mut(&me).unwrap().casting.target_ring = [10.0, 0.0, 0.0];
        assert_eq!(s.spell_target_list(me, me, &sp), vec![near_me]);
    }

    /// `Spells:TargetedAOEMaxTargets` (default 4), `PointBlankAOEMaxTargets` and
    /// `DefaultAOEMaxTargets` cap what an area spell hits; the spell's own limit wins; a Mez never
    /// gets the targeted cap; NPC casters are not capped by those two.
    #[test]
    fn the_aoe_target_cap_rules_apply() {
        let mut s = world();
        let me = client(&mut s, "Caster", [0.0; 4]);
        let foes: Vec<u16> = (1..=6)
            .map(|i| npc(&mut s, [i as f32, 0.0, 0.0, 0.0]))
            .collect();
        let targeted = spell(st::AE_TARGET, true);
        assert_eq!(s.spell_target_list(me, foes[0], &targeted).len(), 4);
        s.rules.set("Spells:TargetedAOEMaxTargets", "2");
        assert_eq!(s.spell_target_list(me, foes[0], &targeted).len(), 2);
        s.rules.set("Spells:TargetedAOEMaxTargets", "0");
        // the six and the caster, who stands in its own detrimental targeted AE
        assert_eq!(s.spell_target_list(me, foes[0], &targeted).len(), 7);
        // point blank
        let pb = spell(st::AE_CASTER, true);
        assert_eq!(s.spell_target_list(me, me, &pb).len(), 6);
        s.rules.set("Spells:PointBlankAOEMaxTargets", "3");
        assert_eq!(s.spell_target_list(me, me, &pb).len(), 3);
        // the spell's own aemaxtargets wins over the rule; the default rule caps the rest
        let mut own = spell(st::AE_CASTER, true);
        own.ae_max_targets = 5;
        assert_eq!(s.spell_target_list(me, me, &own).len(), 5);
        s.rules.set("Spells:PointBlankAOEMaxTargets", "0");
        s.rules.set("Spells:DefaultAOEMaxTargets", "1");
        // the point blank branch wins over the default: its 0 is "no cap"
        assert_eq!(s.spell_target_list(me, me, &pb).len(), 6);
        // a mez is not "targeted" capped: it falls to the default rule
        s.rules.set("Spells:TargetedAOEMaxTargets", "2");
        let mut mez = spell(st::AE_TARGET, true);
        mez.formula.effect_id[0] = 31;
        assert_eq!(s.spell_target_list(me, foes[0], &mez).len(), 1);
        s.rules.set("Spells:DefaultAOEMaxTargets", "0");
        assert_eq!(s.spell_target_list(me, foes[0], &mez).len(), 7);
    }

    #[test]
    fn group_spells_reach_members_and_pets_and_only_the_caster_when_alone() {
        let mut s = world();
        let a = client(&mut s, "Ann", [0.0; 4]);
        let b = client(&mut s, "Bob", [10.0, 0.0, 0.0, 0.0]);
        let far = client(&mut s, "Far", [400.0, 0.0, 0.0, 0.0]);
        let sp = spell(st::GROUP, false);
        assert_eq!(s.spell_target_list(a, a, &sp), vec![a]);
        let mut g = Group::new(1, "Ann".into());
        g.add_member("Ann".into(), 1, false);
        g.add_member("Bob".into(), 2, false);
        g.add_member("Far".into(), 3, false);
        s.groups.groups.insert(1, g);
        let got = s.spell_target_list(a, a, &sp);
        assert!(
            got.contains(&a) && got.contains(&b) && !got.contains(&far),
            "{got:?}"
        );
        // a pet of a member comes along
        let mut pet = Npc::new(
            Arc::new(NpcType {
                max_hp: 9,
                current_hp: 9,
                ..Default::default()
            }),
            0,
            [5.0, 0.0, 0.0, 0.0],
            None,
        );
        pet.pet = Some(crate::pets::PetState::new(b, b"Bob".to_vec(), 0, 1, 0));
        let pid = s.add_npc(pet);
        // ... only when its owner has Pet Affinity (SE 237, here from a worn effect)
        assert!(!s.spell_target_list(a, a, &sp).contains(&pid));
        s.entity
            .clients
            .get_mut(&b)
            .unwrap()
            .vitals
            .worn_fx
            .push(crate::spell_bonuses::Fx {
                id: 237,
                value: 1,
                ..Default::default()
            });
        assert!(s.spell_target_list(a, a, &sp).contains(&pid));
        let mut no_pets = sp.clone();
        no_pets.formula.target_type = st::GROUP_NO_PETS;
        assert!(!s.spell_target_list(a, a, &no_pets).contains(&pid));
        // a heal never reaches a hostile NPC
        let foe = npc(&mut s, [3.0, 0.0, 0.0, 0.0]);
        assert!(!s.spell_target_list(a, a, &sp).contains(&foe));
    }

    /// DetermineSpellTargets: an undead-only spell takes an undead (or a vampire) target and refuses a
    /// humanoid with CANNOT_AFFECT_NPC; a giant spell takes a Velious raid giant. Before, they took any
    /// target.
    #[test]
    fn a_body_type_spell_takes_only_a_target_of_that_body() {
        let mut s = world();
        let me = client(&mut s, "Ann", [0.0; 4]);
        let ghoul = npc(&mut s, [5.0, 0.0, 0.0, 0.0]);
        let orc = npc(&mut s, [5.0, 0.0, 0.0, 0.0]);
        s.mob_mut(ghoul).unwrap().bodytype = 3;
        s.mob_mut(orc).unwrap().bodytype = 1;
        let undead = spell(st::UNDEAD, true);
        assert_eq!(s.spell_aim(me, ghoul, &undead), Some(ghoul));
        assert_eq!(s.spell_aim(me, orc, &undead), None);
        assert_eq!(s.body_target_refusal(me, orc, &undead), Some(251));
        assert_eq!(s.body_target_refusal(me, 0, &undead), Some(214));
        s.mob_mut(orc).unwrap().bodytype = 9;
        assert_eq!(s.spell_aim(me, orc, &spell(st::GIANT, true)), Some(orc));
        assert_eq!(s.spell_aim(me, orc, &spell(st::TARGET, true)), Some(orc));
    }

    /// `SpellFinished` called directly (a GM's #castspell, a script) goes through DetermineSpellTargets too, which tells
    /// the caster why an undead spell will not take a humanoid (CANNOT_AFFECT_NPC); found by the `spfx` scenario.
    #[tokio::test(flavor = "current_thread")]
    async fn spell_finished_tells_the_caster_the_body_is_wrong() {
        let mut s = world();
        let me = client(&mut s, "Ann", [0.0; 4]);
        let orc = npc(&mut s, [5.0, 0.0, 0.0, 0.0]);
        s.mob_mut(orc).unwrap().bodytype = 1;
        let undead = std::sync::Arc::new(spell(st::UNDEAD, true));
        s.spell_finished(me, orc, &undead).await;
        let told: Vec<u32> = s.entity.clients[&me]
            .outbox
            .iter()
            .filter(|(op, _)| *op == eq_rof2::ops::OP_SimpleMessage)
            .map(|(_, b)| u32::from_le_bytes(b[0..4].try_into().unwrap()))
            .collect();
        assert_eq!(told, [251]);
    }

    /// DetermineSpellTargets' refusals that need the aim: an LDoN object spell wants a treasure chest (SPELL_NEED_TAR 214),
    /// a `ST_GroupClientAndPet` spell the caster's own side (TARGET_GROUP_MEMBER 196); found by the `spfx` scenario.
    #[tokio::test(flavor = "current_thread")]
    async fn aim_refusals_of_ldon_object_and_group_member_spells() {
        let mut s = world();
        let me = client(&mut s, "Ann", [0.0; 4]);
        let orc = npc(&mut s, [5.0, 0.0, 0.0, 0.0]);
        let mut appraise = spell(st::TARGET, false);
        appraise.formula.effect_id[0] = 164;
        assert_eq!(s.aim_refusal(me, orc, &appraise), Some(214));
        s.entity.npcs.get_mut(&orc).unwrap().class_ = crate::ldon::CLASS_LDON_TREASURE;
        assert_eq!(s.aim_refusal(me, orc, &appraise), None);
        let single = spell(st::GROUP_CLIENT_AND_PET, false);
        assert_eq!(s.aim_refusal(me, orc, &single), Some(196));
        assert_eq!(s.aim_refusal(me, me, &single), None);
        // and SpellFinished says so
        let sp = std::sync::Arc::new(single);
        s.spell_finished(me, orc, &sp).await;
        let told: Vec<u32> = s.entity.clients[&me]
            .outbox
            .iter()
            .filter(|(op, _)| *op == eq_rof2::ops::OP_SimpleMessage)
            .map(|(_, b)| u32::from_le_bytes(b[0..4].try_into().unwrap()))
            .collect();
        assert_eq!(told, [196]);
    }

    /// A beneficial single target spell a client casts at an enemy NPC sends its cast action ("we do this first", spells.cpp:3957)
    /// and then SPELL_NO_HOLD (263), and lands nothing; found by the `spfx` scenario (Shrink, Bind Affinity on the Dummy).
    #[tokio::test(flavor = "current_thread")]
    async fn a_beneficial_spell_on_an_enemy_does_not_take_hold() {
        let mut s = world();
        let me = client(&mut s, "Ann", [0.0; 4]);
        let orc = npc(&mut s, [5.0, 0.0, 0.0, 0.0]);
        let sp = std::sync::Arc::new(spell(st::TARGET, false));
        s.entity.clients.get_mut(&me).unwrap().outbox.clear();
        s.spell_finished(me, orc, &sp).await;
        let out = &s.entity.clients[&me].outbox;
        assert!(out.iter().any(|(op, _)| *op == eq_rof2::ops::OP_Action));
        let told: Vec<u32> = out
            .iter()
            .filter(|(op, _)| *op == eq_rof2::ops::OP_SimpleMessage)
            .map(|(_, b)| u32::from_le_bytes(b[0..4].try_into().unwrap()))
            .collect();
        assert_eq!(told, [263]);
    }

    fn raid_member(name: &str, group: u32) -> crate::raids::RaidMember {
        crate::raids::RaidMember {
            name: name.into(),
            character_id: 0,
            group,
            class: 1,
            level: 1,
            is_group_leader: false,
            is_raid_leader: false,
            is_looter: false,
            bot_id: 0,
            main_assister: 0,
            main_marker: 0,
        }
    }

    /// `Raid::CastGroupSpell`: the caster and the members of its raid group in range; a member outside the
    /// raid's groups is touched alone.
    #[test]
    fn a_group_spell_reaches_the_raid_group_of_its_caster() {
        let mut s = world();
        let a = client(&mut s, "Ann", [0.0; 4]);
        let b = client(&mut s, "Bob", [10.0, 0.0, 0.0, 0.0]);
        let other = client(&mut s, "Cat", [12.0, 0.0, 0.0, 0.0]);
        let far = client(&mut s, "Far", [400.0, 0.0, 0.0, 0.0]);
        let loose = client(&mut s, "Lou", [5.0, 0.0, 0.0, 0.0]);
        let mut r = crate::raids::Raid::new(9, "Ann");
        for (name, group) in [
            ("Ann", 2),
            ("Bob", 2),
            ("Cat", 3),
            ("Far", 2),
            ("Lou", crate::raids::RAID_GROUPLESS),
            ("Elsewhere", 2),
        ] {
            r.members.push(raid_member(name, group));
        }
        s.raids.raids.insert(9, r);
        let sp = spell(st::GROUP, false);
        assert_eq!(s.spell_target_list(a, a, &sp), vec![a, b]);
        let _ = (other, far);
        assert_eq!(s.spell_target_list(loose, loose, &sp), vec![loose]);
        // the single target group spell (type 43) takes a member of the raid group, not of another
        let single = spell(st::GROUP_CLIENT_AND_PET, false);
        assert_eq!(s.spell_target_list(a, b, &single), vec![b]);
        assert!(s.spell_target_list(a, other, &single).is_empty());
    }

    /// The group target types of `DetermineSpellTargets` with /tgb: a buff with a duration goes to the
    /// target's group and to its caster; a spell without a duration, a caster without /tgb and an NPC
    /// target stay with the caster's own group.
    #[test]
    fn target_group_buff_sends_a_group_buff_to_the_group_of_the_target() {
        let mut s = world();
        let a = client(&mut s, "Ann", [0.0; 4]);
        let mate = client(&mut s, "Mat", [5.0, 0.0, 0.0, 0.0]);
        let b = client(&mut s, "Bob", [10.0, 0.0, 0.0, 0.0]);
        let c = client(&mut s, "Cat", [12.0, 0.0, 0.0, 0.0]);
        let mut g = Group::new(1, "Ann".into());
        g.add_member("Ann".into(), 1, false);
        g.add_member("Mat".into(), 2, false);
        s.groups.groups.insert(1, g);
        let mut g = Group::new(2, "Bob".into());
        g.add_member("Bob".into(), 3, false);
        g.add_member("Cat".into(), 4, false);
        s.groups.groups.insert(2, g);
        let mut buff = spell(st::GROUP, false);
        buff.formula.buff_duration = 100;
        buff.formula.good_effect = 1;
        assert!(buff.is_beneficial());
        // without /tgb the target does not matter
        assert_eq!(s.spell_aim(a, b, &buff), Some(a));
        assert_eq!(s.spell_target_list(a, a, &buff), vec![a, mate]);
        s.entity.clients.get_mut(&a).unwrap().tgb = true;
        assert_eq!(s.spell_aim(a, b, &buff), Some(b));
        assert_eq!(s.spell_target_list(a, b, &buff), vec![b, c, a]);
        // an ungrouped target: the caster and the target
        let lone = client(&mut s, "Lon", [3.0, 0.0, 0.0, 0.0]);
        assert_eq!(s.spell_aim(a, lone, &buff), Some(lone));
        assert_eq!(s.spell_target_list(a, lone, &buff), vec![a, lone]);
        // an NPC that is nobody's pet, no target, and a spell without a duration: the caster's group
        let foe = npc(&mut s, [3.0, 0.0, 0.0, 0.0]);
        assert_eq!(s.spell_aim(a, foe, &buff), Some(a));
        assert_eq!(s.spell_aim(a, 0, &buff), Some(a));
        let mut heal = buff.clone();
        heal.formula.buff_duration = 0;
        assert_eq!(s.spell_aim(a, b, &heal), Some(a));
        // Character:EnableTGB off
        s.rules.set("Character:EnableTGB", "false");
        assert_eq!(s.spell_aim(a, b, &buff), Some(a));
    }

    #[test]
    fn song_range_widens_a_beneficial_bard_songs_area() {
        let mut s = world();
        let a = client(&mut s, "Ann", [0.0; 4]);
        let mut song = spell(st::AE_BARD, false);
        song.formula.classes = [255; 16];
        song.formula.classes[7] = 10;
        song.aoe_range = 0.0;
        song.range = 0.0;
        // no area and no range: 10
        assert_eq!(s.caster_aoe_range(a, &song), 10.0);
        song.aoe_range = 100.0;
        s.entity
            .clients
            .get_mut(&a)
            .unwrap()
            .vitals
            .worn_fx
            .push(crate::spell_bonuses::Fx {
                id: 270,
                value: 50,
                ..Default::default()
            });
        assert_eq!(s.caster_aoe_range(a, &song), 150.0);
        // a spell that is no bard song is not widened
        song.formula.classes[7] = 255;
        assert_eq!(s.caster_aoe_range(a, &song), 100.0);
    }

    #[test]
    fn an_npc_hate_list_spell_hits_whoever_hates_it_in_range() {
        let mut s = world();
        let p1 = client(&mut s, "One", [10.0, 0.0, 0.0, 0.0]);
        let p2 = client(&mut s, "Two", [20.0, 0.0, 0.0, 0.0]);
        let _bystander = client(&mut s, "Three", [15.0, 0.0, 0.0, 0.0]);
        let n = npc(&mut s, [0.0; 4]);
        s.entity.npcs.get_mut(&n).unwrap().combat.hate.add(p1, 5, 0);
        s.entity.npcs.get_mut(&n).unwrap().combat.hate.add(p2, 5, 0);
        let mut sp = spell(st::HATE_LIST, true);
        sp.aoe_range = 0.0;
        let mut got = s.spell_target_list(n, n, &sp);
        got.sort();
        assert_eq!(got, vec![p1, p2]);
    }

    /// `EntityList::AESpell`: an NPC's point blank detrimental spell reaches another NPC only when it has aggro on
    /// it or the faction scowls or threatens; a beneficial one only an amiable or better. Before, it hit any NPC
    /// in range.
    #[test]
    fn an_npcs_area_spell_reaches_another_npc_by_faction() {
        let mut s = world();
        let caster = npc(&mut s, [0.0; 4]);
        let other = npc(&mut s, [10.0, 0.0, 0.0, 0.0]);
        let hurt = spell(st::AE_CASTER, true);
        let help = spell(st::AE_CASTER, false);
        // two NPCs with no faction are indifferent to each other
        assert!(!s.npc_ae_faction_ok(caster, other, &hurt, true));
        assert!(!s.npc_ae_faction_ok(caster, other, &help, false));
        assert!(!s.spell_target_list(caster, caster, &hurt).contains(&other));
        s.entity
            .npcs
            .get_mut(&caster)
            .unwrap()
            .combat
            .hate
            .add(other, 5, 0);
        assert!(s.npc_ae_faction_ok(caster, other, &hurt, true));
        assert!(!s.npc_ae_faction_ok(caster, other, &help, false));
    }

    /// `Mob::SpellFinished` called directly (a proc, `#castspell`, an instant AA) runs DoCastingChecksOnTarget with the
    /// null target DetermineSpellTargets left for a cone or a hate list, and ends there; a finished cast lands it
    /// (spells.cpp:753-782, :2327-2331, :2453-2462). Before, the direct call hit everyone in the cone.
    #[tokio::test]
    async fn a_direct_cast_of_a_cone_lands_on_nobody() {
        let (mut s, caster, orc) = crate::spell_effects::tests::zone_fixture();
        s.entity.clients.get_mut(&caster).unwrap().position = [0.0; 4];
        s.entity.npcs.get_mut(&orc).unwrap().position = [0.0, 20.0, 0.0, 0.0];
        let mut breath = crate::spell_effects::tests::spell(4100, 0, -10, 0, true);
        breath.formula.target_type = st::DIRECTIONAL;
        breath.formula.no_resist = 1;
        breath.aoe_range = 75.0;
        breath.cone_start = -60;
        breath.cone_stop = 60;
        let breath = Arc::new(breath);
        let full = s.entity.npcs[&orc].current_hp;
        s.spell_finished(caster, orc, &breath).await;
        assert!(s.spell_finished_false);
        assert_eq!(s.entity.npcs[&orc].current_hp, full);
        s.spell_finished_unchecked(caster, orc, &breath, false)
            .await;
        assert!(s.entity.npcs[&orc].current_hp < full);
        for (tt, range, refused) in [
            (st::HATE_LIST, 0.0, true),
            (st::AREA_NPC_ONLY, 0.0, true),
            (st::AREA_NPC_ONLY, 50.0, false),
            (st::BEAM, 0.0, false),
            (st::AE_CASTER, 0.0, false),
        ] {
            let mut sp = spell(tt, true);
            sp.range = range;
            assert_eq!(direct_finish_finds_no_target(&sp), refused, "{tt} {range}");
        }
    }

    #[test]
    fn cones_and_beams_cover_the_front_of_the_caster_only() {
        let mut s = world();
        let me = client(&mut s, "Caster", [0.0; 4]);
        let a = npc(&mut s, [0.0, 20.0, 0.0, 0.0]);
        let b = npc(&mut s, [0.0, -20.0, 0.0, 0.0]);
        let mut cone = spell(st::DIRECTIONAL, true);
        cone.cone_start = -60;
        cone.cone_stop = 60;
        let front = s.spell_target_list(me, me, &cone);
        assert_eq!(front.len(), 1, "one of the two is in front: {front:?}");
        let mut beam = spell(st::BEAM, true);
        beam.range = 100.0;
        beam.aoe_range = 10.0;
        let line = s.spell_target_list(me, me, &beam);
        assert_eq!(line, front);
        let _ = (a, b);
        // turned around, the other one is hit
        s.entity.clients.get_mut(&me).unwrap().position[3] = 256.0;
        let other = s.spell_target_list(me, me, &beam);
        assert_eq!(other.len(), 1);
        assert_ne!(other, front);
        // out of reach: nothing
        beam.range = 5.0;
        assert!(s.spell_target_list(me, me, &beam).is_empty());
    }
}
