//! Alternate advancement: zone/aa.cpp, aa_ability.cpp and the AA parts of client.cpp,
//! client_packet.cpp and exp.cpp. The ability/rank tables (`AaData`, `Zone::aa`) are loaded once
//! per zone; a client's purchased ranks are a `ClientAa` (`Mob::aa_ranks`). The rule checks and
//! the packet builders are plain functions over an `Env`, so they are tested without a server.
//!
//! Kept C++ behavior: SaveAA writes nothing when no rank is purchased, `AutoGrantAAPoints`
//! always resends the AA tables. Fixed (memory safety): `SendAlternateAdvancementPoints` wrote
//! one entry per purchased ability past the 240-entry array, and `LoadAlternateAdvancement`
//! filled `aa_array` slots past its end; both stop at `MAX_PP_AA_ARRAY`. A rank chain that loops
//! would hang `LoadAlternateAdvancement`; each ability's chain stops at the first repeated rank.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;

use eq_db_repos::tables::aa_ability::AaAbility;
use eq_db_repos::tables::aa_rank_effects::AaRankEffects;
use eq_db_repos::tables::aa_rank_prereqs::AaRankPrereqs;
use eq_db_repos::tables::aa_ranks::AaRanks;
use eq_db_repos::tables::character_alternate_abilities::CharacterAlternateAbilities;
use eq_formulas::StatBonuses;
use eq_rof2::ops::*;

use crate::Server;
use crate::client::Client;
use crate::combat::client_mob;
use crate::db::{Db, ok};
use crate::inventory::chat_color;
use crate::item_data::{deity_bitmask, player_race_bit};
use crate::log;
use crate::rules::Rules;

/// EQ::constants MAX_PP_AA_ARRAY of the emu structs
pub const MAX_PP_AA_ARRAY: usize = 240;
/// RoF2's 300-entry array minus the emu struct's
#[allow(non_upper_case_globals)]
const RoF2_EXTRA_AA: usize = 60;
/// AccountStatus::Guide
const STATUS_GUIDE: i16 = 50;
/// AACategory
pub const CATEGORY_SHROUD_PASSIVE: i32 = 3;
pub const CATEGORY_SHROUD_ACTIVE: i32 = 4;
/// string ids (zone/string_ids.h)
const AA_OFF: u32 = 119;
const AA_ON: u32 = 121;
const AA_GAIN_ABILITY: u32 = 410;
const AA_IMPROVE: u32 = 411;
const AA_POINT: u32 = 1197;
const AA_POINTS: u32 = 1215;
/// AA_Action::action (aa.h)
const ACTION_ACTIVATE: u32 = 0;
const ACTION_SET_EXP: u32 = 1;
const ACTION_DISABLE_EXP: u32 = 2;
const ACTION_BUY: u32 = 3;

/// AA::RankEffect
#[derive(Clone, Debug, PartialEq)]
pub struct RankEffect {
    pub effect_id: i32,
    pub base_value: i32,
    pub limit_value: i32,
    pub slot: i32,
}

/// AA::Rank
#[derive(Clone, Debug, Default)]
pub struct Rank {
    pub id: i32,
    pub upper_hotkey_sid: i32,
    pub lower_hotkey_sid: i32,
    pub title_sid: i32,
    pub desc_sid: i32,
    pub cost: i32,
    pub level_req: i32,
    pub spell: i32,
    pub spell_type: i32,
    pub recast_time: i32,
    pub expansion: i32,
    pub prev_id: i32,
    pub next_id: i32,
    pub total_cost: i32,
    /// 1 for the first rank of its ability
    pub current_value: i32,
    pub effects: Vec<RankEffect>,
    /// ability id -> ranks needed (std::map: ordered by ability id)
    pub prereqs: BTreeMap<i32, i32>,
    /// `base_ability`: set when a rank chain reaches this rank
    pub ability: Option<i32>,
    /// `next` / `prev`
    pub next: Option<i32>,
    pub prev: Option<i32>,
}

/// AA::Ability
#[derive(Clone, Debug, Default)]
pub struct Ability {
    pub id: i32,
    pub name: String,
    pub category: i32,
    /// the database column shifted left one bit (the EQ client counts classes from 1)
    pub classes: i32,
    pub races: i32,
    pub deities: i32,
    pub drakkin_heritage: i32,
    pub status: i32,
    pub grant_only: bool,
    pub reset_on_death: bool,
    pub auto_grant_enabled: bool,
    pub r#type: i32,
    pub charges: i32,
    pub first_rank_id: i32,
}

/// Zone::aa_abilities and aa_ranks
#[derive(Clone, Debug, Default)]
pub struct AaData {
    pub abilities: BTreeMap<i32, Ability>,
    pub ranks: HashMap<i32, Rank>,
}

impl AaData {
    /// The tables `load` reads.
    pub const TABLES: [&'static str; 4] = {
        use eq_db_repos::Entity;
        [
            AaAbility::TABLE,
            AaRanks::TABLE,
            AaRankEffects::TABLE,
            AaRankPrereqs::TABLE,
        ]
    };

    /// ZoneDatabase::LoadAlternateAdvancementAbilities + Zone::LoadAlternateAdvancement. Like the
    /// C++, an empty table anywhere leaves no AA data at all.
    pub async fn load(db: &Db) -> AaData {
        let loaded = async {
            let mut c = db.conn().await?;
            let abilities = db
                .repo::<AaAbility>()
                .get_where(&mut c, "`enabled` = 1")
                .await?;
            let ranks = db.repo::<AaRanks>().all(&mut c).await?;
            let effects = db.repo::<AaRankEffects>().all(&mut c).await?;
            let prereqs = db.repo::<AaRankPrereqs>().all(&mut c).await?;
            Ok((abilities, ranks, effects, prereqs))
        }
        .await;
        let (abilities, ranks, effects, prereqs) = ok(loaded, "LoadAlternateAdvancementAbilities");
        if abilities.is_empty() {
            log!(Error, "Failed to load Alternate Advancement Abilities.");
            return AaData::default();
        }
        log!(
            Info,
            "Loaded [{}] Alternate Advancement Abilit{}.",
            abilities.len(),
            if abilities.len() != 1 { "ies" } else { "y" }
        );
        if ranks.is_empty() {
            log!(Error, "Failed to load Alternate Advancement Ability Ranks.");
            return AaData::default();
        }
        log!(
            Info,
            "Loaded [{}] Alternate Advancement Ability Rank{}.",
            ranks.len(),
            if ranks.len() != 1 { "s" } else { "" }
        );
        if effects.is_empty() {
            log!(
                Error,
                "Failed to load Alternate Advancement Ability Rank Effects."
            );
            return AaData::default();
        }
        log!(
            Info,
            "Loaded [{}] Alternate Advancement Ability Rank Effect{}.",
            effects.len(),
            if effects.len() != 1 { "s" } else { "" }
        );
        if prereqs.is_empty() {
            log!(
                Error,
                "Failed to load Alternate Advancement Ability Rank Prerequisites."
            );
            return AaData::default();
        }
        log!(
            Info,
            "Loaded [{}] Alternate Advancement Ability Rank Prerequisite{}.",
            prereqs.len(),
            if prereqs.len() != 1 { "s" } else { "" }
        );
        AaData::from_rows(abilities, ranks, effects, prereqs)
    }

    /// The row conversion of LoadAlternateAdvancementAbilities and the rank-chain pass of
    /// Zone::LoadAlternateAdvancement.
    pub fn from_rows(
        abilities: Vec<AaAbility>,
        ranks: Vec<AaRanks>,
        effects: Vec<AaRankEffects>,
        prereqs: Vec<AaRankPrereqs>,
    ) -> AaData {
        let mut d = AaData::default();
        for e in abilities {
            d.abilities.insert(
                e.id as i32,
                Ability {
                    id: e.id as i32,
                    name: e.name,
                    category: e.category,
                    classes: e.classes.wrapping_shl(1),
                    races: e.races,
                    deities: e.deities,
                    drakkin_heritage: e.drakkin_heritage,
                    status: e.status,
                    grant_only: e.grant_only != 0,
                    reset_on_death: e.reset_on_death != 0,
                    auto_grant_enabled: e.auto_grant_enabled != 0,
                    r#type: e.r#type,
                    charges: e.charges,
                    first_rank_id: e.first_rank_id,
                },
            );
        }
        for e in ranks {
            d.ranks.insert(
                e.id as i32,
                Rank {
                    id: e.id as i32,
                    upper_hotkey_sid: e.upper_hotkey_sid,
                    lower_hotkey_sid: e.lower_hotkey_sid,
                    title_sid: e.title_sid,
                    desc_sid: e.desc_sid,
                    cost: e.cost,
                    level_req: e.level_req,
                    spell: e.spell,
                    spell_type: e.spell_type,
                    recast_time: e.recast_time,
                    next_id: e.next_id,
                    expansion: e.expansion,
                    prev_id: -1,
                    ..Default::default()
                },
            );
        }
        for e in effects {
            if (e.slot as i32) < 1 {
                continue;
            }
            if let Some(r) = d.ranks.get_mut(&(e.rank_id as i32)) {
                r.effects.push(RankEffect {
                    effect_id: e.effect_id,
                    base_value: e.base1,
                    limit_value: e.base2,
                    slot: e.slot as i32,
                });
            }
        }
        for e in prereqs {
            if e.aa_id <= 0 || e.points <= 0 {
                continue;
            }
            if let Some(r) = d.ranks.get_mut(&(e.rank_id as i32)) {
                r.prereqs.insert(e.aa_id, e.points);
            }
        }
        d.link_ranks();
        d
    }

    /// Zone::LoadAlternateAdvancement: walk each ability's chain from its first rank.
    fn link_ranks(&mut self) {
        let ability_ids: Vec<(i32, i32)> = self
            .abilities
            .values()
            .map(|a| (a.id, a.first_rank_id))
            .collect();
        for (ability, first) in ability_ids {
            let mut seen = HashSet::new();
            let mut current = self.ranks.contains_key(&first).then_some(first);
            let (mut i, mut prev_id) = (1, -1);
            while let Some(cid) = current {
                if !seen.insert(cid) {
                    break;
                }
                let next_id = self.ranks[&cid].next_id;
                let next = self.ranks.contains_key(&next_id).then_some(next_id);
                let prev = self.ranks.contains_key(&prev_id).then_some(prev_id);
                let prev_rank = prev.map(|p| {
                    let p = &self.ranks[&p];
                    (p.total_cost, p.prereqs.clone())
                });
                let r = self.ranks.get_mut(&cid).unwrap();
                r.prev_id = prev_id;
                r.prev = prev;
                r.next = next;
                r.ability = Some(ability);
                r.current_value = i;
                if let Some((prev_total, prev_prereqs)) = prev_rank {
                    r.total_cost = r.cost.wrapping_add(prev_total);
                    for (aa, points) in prev_prereqs {
                        // a prerequisite the previous rank has: keep the higher requirement
                        let e = r.prereqs.entry(aa).or_insert(points);
                        *e = (*e).max(points);
                    }
                } else {
                    r.prev_id = -1;
                    r.total_cost = r.cost;
                }
                if next.is_none() {
                    r.next_id = -1;
                }
                i += 1;
                prev_id = cid;
                current = next;
            }
        }
    }

    pub fn ability(&self, id: i32) -> Option<&Ability> {
        self.abilities.get(&id)
    }

    pub fn rank(&self, id: i32) -> Option<&Rank> {
        self.ranks.get(&id)
    }

    /// Zone::GetAlternateAdvancementAbilityByRank
    pub fn ability_by_rank(&self, rank_id: i32) -> Option<&Ability> {
        self.rank(rank_id)
            .and_then(|r| r.ability)
            .and_then(|a| self.ability(a))
    }

    /// Ability::GetRankByPointsSpent: the rank after `level - 1` steps, or the last one in the
    /// chain when `level` runs past it; none for level 0.
    pub fn rank_by_points(&self, ability: &Ability, level: i32) -> Option<&Rank> {
        if level == 0 {
            return None;
        }
        let mut current = self.rank(ability.first_rank_id)?;
        let mut i = 1;
        while let Some(next) = current.next.and_then(|n| self.rank(n)) {
            if i == level {
                break;
            }
            i += 1;
            current = next;
        }
        Some(current)
    }

    /// Zone::GetAlternateAdvancementAbilityAndRank
    pub fn ability_and_rank(&self, id: i32, points: i32) -> Option<(&Ability, &Rank)> {
        let a = self.ability(id)?;
        Some((a, self.rank_by_points(a, points)?))
    }

    fn next_of(&self, r: &Rank) -> Option<&Rank> {
        r.next.and_then(|n| self.rank(n))
    }

    fn prev_of(&self, r: &Rank) -> Option<&Rank> {
        r.prev.and_then(|n| self.rank(n))
    }
}

/// The rules the AA checks read
#[derive(Clone, Copy, Debug, Default)]
pub struct AaRules {
    pub current_expansion: i32,
    pub use_current_expansion_only: bool,
}

impl AaRules {
    pub fn from_rules(r: &Rules) -> AaRules {
        AaRules {
            current_expansion: r.i("Expansion:CurrentExpansion"),
            use_current_expansion_only: r.b("Expansion:UseCurrentExpansionAAOnly"),
        }
    }
}

/// The mob the checks are made for (a client)
#[derive(Clone, Copy, Debug, Default)]
pub struct Subject {
    pub class: u8,
    /// `1 << class` bits of every class the subject can use abilities of (Hooks::class_mask)
    pub class_mask: u32,
    pub level: u8,
    pub base_race: u16,
    pub deity: u32,
    pub admin: i16,
    pub expansions: u32,
    pub drakkin_heritage: u32,
}

/// `ZoneHooks::class_mask` as the zone keeps it (`Client::class_mask`, `Subject::class_mask`): a stock character's
/// answer is its own class bit, which is "0: its one class". Only a mask with other classes is a multiclass one:
/// it alone makes `rank_packet` tell the client every class may use a rank, as a fork's AA window wants.
pub(crate) fn stored_class_mask(mask: u32, class: u8) -> u32 {
    if Some(mask) == 1u32.checked_shl(u32::from(class)) {
        0
    } else {
        mask
    }
}

impl Subject {
    pub fn of(c: &Client) -> Subject {
        Subject {
            class: c.class_,
            class_mask: c.class_mask,
            level: c.level,
            base_race: c.pp.race as u16,
            deity: c.deity,
            admin: c.admin,
            expansions: c.pp.expansions,
            drakkin_heritage: c.pp.drakkin_heritage,
        }
    }

    /// An NPC: its own class, the zone's expansions (World:ExpansionSettings), no status, no heritage
    pub fn of_npc(n: &crate::npc::Npc, expansions: u32) -> Subject {
        Subject {
            class: n.class_,
            class_mask: 0,
            level: n.level,
            base_race: n.npc_type.race,
            deity: n.deity,
            admin: 0,
            expansions,
            drakkin_heritage: 0,
        }
    }
}

/// Mob::aa_ranks: ability id -> (rank value, charges)
#[derive(Clone, Debug, Default)]
pub struct ClientAa {
    pub ranks: BTreeMap<i32, (u32, u32)>,
    /// CalcAABonuses of the purchased ranks (the data path for the bonus aggregation)
    pub bonuses: StatBonuses,
    /// the usable ranks past the emu profile's `MAX_PP_AA_ARRAY` entries (at most the RoF2 array's
    /// 60 more), in load order: `Hooks::send_extra_aa` puts them in the profile
    pub overflow: Vec<(u32, u32, u32)>,
}

pub struct Env<'a> {
    pub data: &'a AaData,
    pub rules: AaRules,
    pub who: Subject,
    /// GetRequiredAAExperience
    pub required_exp: u32,
}

impl<'a> Env<'a> {
    /// The abilities `Hooks::aa_timer_slots` is asked about: a recast, not grant only, and the AA table tells the client
    /// every class may use it: an ability of all classes, or (a subject with a class mask) one of its classes that it
    /// can use (`rank_packet` sends 0xFFF_FFFF for those, and the fork's `aai->classes == 0xFFFFFFF` check hands them
    /// a slot). Before only the all-class abilities got one, so a class AA (Rage of Rallos Zek) kept its rank's stock
    /// `spell_type` and shared its recast with every other AA of that `spell_type`.
    pub fn timer_slot_abilities(&self) -> Vec<i32> {
        self.data
            .abilities
            .values()
            .filter(|a| !a.grant_only)
            .filter(|a| {
                a.classes as u32 == 0xFFF_FFFF
                    || (self.who.class_mask != 0
                        && a.classes as u32 & self.who.class_mask != 0
                        && self.can_use(self.data.rank(a.first_rank_id)))
            })
            .filter(|a| {
                self.data
                    .rank(a.first_rank_id)
                    .is_some_and(|r| r.recast_time > 0)
            })
            .map(|a| a.id)
            .collect()
    }

    /// Mob::CanUseAlternateAdvancementRank (RoF2 only: the Titanium charges exclusion is moot)
    pub fn can_use(&self, rank: Option<&Rank>) -> bool {
        let Some(rank) = rank else { return false };
        let Some(a) = rank.ability.and_then(|a| self.data.ability(a)) else {
            return false;
        };
        let who = &self.who;
        let mask = match who.class_mask {
            0 => 1u32.checked_shl(u32::from(who.class)).unwrap_or(0),
            m => m,
        };
        if a.classes as u32 & mask == 0 {
            return false;
        }
        if a.category == CATEGORY_SHROUD_PASSIVE || a.category == CATEGORY_SHROUD_ACTIVE {
            return false;
        }
        if self.rules.use_current_expansion_only
            && self.rules.current_expansion >= 0
            && rank.expansion > self.rules.current_expansion
        {
            return false;
        }
        if rank.expansion != 0
            && (who.expansions & 1u32.checked_shl(rank.expansion as u32 - 1).unwrap_or(0)) == 0
        {
            return false;
        }
        // GetPlayerRaceValue: a race past Drakkin (or an unknown one) counts as Human
        let race_bit = match player_race_bit(who.base_race) {
            0 => 1,
            b => i32::from(b),
        };
        if a.races & race_bit == 0 {
            return false;
        }
        if (a.deities as u32) & deity_bitmask(who.deity) == 0 {
            return false;
        }
        if i32::from(who.admin) < a.status {
            return false;
        }
        if who.base_race == 522 {
            let bit = 1u32.checked_shl(who.drakkin_heritage).unwrap_or(0);
            if (a.drakkin_heritage as u32) & bit == 0 {
                return false;
            }
        }
        true
    }

    /// `Bot::LoadAAs` (bot.cpp:1307): the ranks a mob of this level, class, race and expansions can use, by the
    /// points of each ability (expendables and abilities without a first rank are skipped), and their bonuses.
    pub fn load_bot_aas(&self) -> ClientAa {
        let mut state = ClientAa::default();
        let level = i32::from(self.who.level);
        for a in self.data.abilities.values() {
            let Some(first) = self.data.rank(a.first_rank_id) else {
                continue;
            };
            if a.charges > 0 || first.level_req > level {
                continue;
            }
            let mut points = 0;
            let mut current = Some(first);
            let mut seen = HashSet::new();
            while let Some(r) = current {
                if !seen.insert(r.id) || r.level_req > level || !self.can_use(Some(r)) {
                    break;
                }
                current = self.data.next_of(r);
                points += 1;
            }
            if points > 0 {
                self.set_aa(&mut state, first.id, points, 0);
            }
        }
        state.bonuses = self.calc_bonuses(&state);
        state
    }

    /// Ability::GetMaxLevel
    pub fn max_level(&self, ability: &Ability) -> i32 {
        let mut max = 0;
        let mut current = self.data.rank(ability.first_rank_id);
        let mut seen = HashSet::new();
        while let Some(r) = current {
            if !seen.insert(r.id) || !self.can_use(Some(r)) {
                return max;
            }
            max += 1;
            current = self.data.next_of(r);
        }
        max
    }

    /// Mob::GetAA(rank_id, &charges): (rank value, charges) of the ability the rank belongs to
    pub fn get_aa(&self, state: &ClientAa, rank_id: i32) -> (u32, u32) {
        let Some(a) = self.data.ability_by_rank(rank_id) else {
            return (0, 0);
        };
        state.ranks.get(&a.id).copied().unwrap_or((0, 0))
    }

    /// Mob::SetAA
    pub fn set_aa(&self, state: &mut ClientAa, rank_id: i32, value: u32, charges: u32) -> bool {
        let Some(a) = self.data.ability_by_rank(rank_id) else {
            return false;
        };
        if i64::from(value) > i64::from(self.max_level(a)) {
            return false;
        }
        state.ranks.insert(a.id, (value, charges));
        true
    }

    /// Client::HasAlreadyPurchasedRank
    pub fn has_purchased(&self, state: &ClientAa, rank: &Rank) -> bool {
        let Some(ability) = rank.ability else {
            return false;
        };
        let Some(&(value, _)) = state.ranks.get(&ability) else {
            return false;
        };
        let mut current = self
            .data
            .ability_and_rank(ability, value as i32)
            .map(|x| x.1);
        let mut steps = 0;
        while let Some(c) = current {
            if c.id == rank.id {
                return true;
            }
            steps += 1;
            if steps > self.data.ranks.len() {
                break;
            }
            current = self.data.prev_of(c);
        }
        false
    }

    /// Mob::CanPurchaseAlternateAdvancementRank for a client with `aapoints` unspent points
    pub fn can_purchase(
        &self,
        state: &ClientAa,
        aapoints: u32,
        rank: &Rank,
        check_price: bool,
        check_grant: bool,
    ) -> bool {
        let Some(a) = rank.ability.and_then(|a| self.data.ability(a)) else {
            return false;
        };
        if !self.can_use(Some(rank)) || self.has_purchased(state, rank) {
            return false;
        }
        // grant only abilities can only be assigned
        if check_grant && a.grant_only {
            return false;
        }
        if rank.level_req > i32::from(self.who.level) {
            return false;
        }
        let (points, charges) = self.get_aa(state, rank.id);
        // the previous rank must be owned (a grant skips this)
        if check_grant
            && let Some(prev) = self.data.prev_of(rank)
            && i64::from(points) != i64::from(prev.current_value)
        {
            return false;
        }
        if i64::from(points) >= i64::from(rank.current_value) {
            return false;
        }
        // an expendable AA is only bought with no charges left
        if a.charges > 0 && charges > 0 {
            return false;
        }
        for (&aa, &needed) in &rank.prereqs {
            if self.data.ability(aa).is_some() {
                let first = self.data.ability(aa).map_or(-1, |p| p.first_rank_id);
                if i64::from(self.get_aa(state, first).0) < i64::from(needed) {
                    return false;
                }
            }
        }
        !(check_price && i64::from(rank.cost) > i64::from(aapoints))
    }

    /// Client::SendAlternateAdvancementRank: the OP_SendAATable body (AARankInfo_Struct, the
    /// effects, then the prerequisite pairs), or None when the client cannot use the rank.
    pub fn rank_packet(&self, aa_id: i32, level: i32) -> Option<Vec<u8>> {
        let (ability, rank) = self.data.ability_and_rank(aa_id, level)?;
        let own = (ability.classes as u32)
            .checked_shr(u32::from(self.who.class))
            .unwrap_or(0)
            & 1
            != 0;
        // a subject with a class mask (`Hooks::class_mask`, != 0) also gets every ability of its other classes,
        // and the client is told every class may use the rank (the ability's own mask is not
        // sent), so its window lists them
        let multi = self.who.class_mask != 0 && ability.classes as u32 & self.who.class_mask != 0;
        if !own && !multi {
            return None;
        }
        if !self.can_use(Some(rank)) {
            return None;
        }
        let next = self.data.next_of(rank);
        let next_id = if (next.is_some() && !self.can_use(next)) || ability.charges > 0 {
            -1
        } else {
            rank.next_id
        };
        let mut b = Vec::with_capacity(93 + rank.effects.len() * 16 + rank.prereqs.len() * 8);
        let w = |b: &mut Vec<u8>, v: i32| b.extend(v.to_le_bytes());
        w(&mut b, rank.id);
        w(&mut b, rank.upper_hotkey_sid);
        w(&mut b, rank.lower_hotkey_sid);
        w(&mut b, rank.title_sid);
        w(&mut b, rank.desc_sid);
        w(&mut b, rank.level_req);
        w(&mut b, rank.cost);
        w(&mut b, aa_id); // seq
        w(&mut b, level); // current_level
        w(&mut b, ability.r#type);
        w(&mut b, rank.spell);
        w(&mut b, rank.spell_type);
        w(&mut b, rank.recast_time); // spell_refresh
        w(
            &mut b,
            if self.who.class_mask != 0 {
                0xFFF_FFFF
            } else {
                ability.classes
            },
        );
        w(&mut b, self.max_level(ability));
        w(&mut b, rank.prev_id);
        w(&mut b, next_id);
        w(&mut b, rank.total_cost);
        w(&mut b, rank.expansion);
        w(&mut b, ability.category);
        w(&mut b, ability.charges);
        b.push(u8::from(ability.grant_only));
        w(&mut b, rank.effects.len() as i32);
        w(&mut b, rank.prereqs.len() as i32);
        debug_assert_eq!(b.len(), 93);
        for e in &rank.effects {
            w(&mut b, e.effect_id);
            w(&mut b, e.base_value);
            w(&mut b, e.limit_value);
            w(&mut b, e.slot);
        }
        for (&aa, &points) in &rank.prereqs {
            w(&mut b, aa);
            w(&mut b, points);
        }
        Some(b)
    }

    /// Client::SendAlternateAdvancementTable: every ability the client can use, at its current
    /// rank and the next one.
    pub fn table_packets(&self, state: &ClientAa) -> Vec<Vec<u8>> {
        let mut out = vec![];
        for (&id, ability) in &self.data.abilities {
            let (ranks, _) = self.get_aa(state, ability.first_rank_id);
            let ranks = ranks as i32;
            if ranks > 0 {
                out.extend(self.rank_packet(id, ranks));
                if self.max_level(ability) != ranks {
                    out.extend(self.rank_packet(id, ranks + 1));
                }
            } else {
                out.extend(self.rank_packet(id, 1));
            }
        }
        out
    }

    /// Client::SendAlternateAdvancementPoints: the OP_RespondAA body (AATable_Struct)
    pub fn points_packet(&self, state: &ClientAa, spent: u32) -> Vec<u8> {
        let mut b = vec![0u8; 4 + MAX_PP_AA_ARRAY * 12];
        let mut i = 0;
        for ability in self.data.abilities.values() {
            let (ranks, charges) = self.get_aa(state, ability.first_rank_id);
            if ranks == 0 {
                continue;
            }
            let Some(rank) = self.data.rank_by_points(ability, ranks as i32) else {
                continue;
            };
            if i >= MAX_PP_AA_ARRAY {
                break;
            }
            let at = 4 + i * 12;
            b[at..at + 4].copy_from_slice(&(rank.id as u32).to_le_bytes());
            b[at + 4..at + 8].copy_from_slice(&(rank.total_cost as u32).to_le_bytes());
            b[at + 8..at + 12].copy_from_slice(&charges.to_le_bytes());
            i += 1;
        }
        b[..4].copy_from_slice(&spent.to_le_bytes());
        b
    }

    /// Client::CalcAABonuses / Mob::ApplyAABonuses for the effects the bonus structure has
    /// (see `aa_bonuses`).
    /// `Mob::CalcAABonuses`
    pub fn calc_bonuses(&self, state: &ClientAa) -> StatBonuses {
        let mut n = StatBonuses::default();
        for (&id, &(value, _)) in &state.ranks {
            let Some((_, rank)) = self.data.ability_and_rank(id, value as i32) else {
                continue;
            };
            for e in &rank.effects {
                let v = e.base_value;
                if e.effect_id == 0 && v == 0 && e.limit_value == 0 {
                    continue;
                }
                crate::aa_bonuses::apply_aa_bonus(&mut n, e.effect_id, v, e.limit_value);
            }
        }
        n
    }
}

impl Server {
    /// Who the AA checks are made for: a client, else an NPC
    pub(crate) fn aa_subject(&self, id: u16) -> Option<Subject> {
        match self.entity.clients.get(&id) {
            Some(c) => Some(Subject::of(c)),
            None => self.entity.npcs.get(&id).map(|n| match n.bot.as_deref() {
                // Mob::CanUseAlternateAdvancementRank: a bot's expansions and its own race
                Some(b) => Subject {
                    base_race: b.base_race,
                    ..Subject::of_npc(n, self.bot_expansions(b) as u32)
                },
                None => Subject::of_npc(n, self.rules.i("World:ExpansionSettings") as u32),
            }),
        }
    }

    /// `ApplyAABonuses` SpellEffect::ForageSkill (372): an AA that grants Forage gives a client without the skill a point
    /// of it (`SetSkill(SkillForage, 1)` when the raw skill is 0).
    pub(crate) async fn grant_forage_skill(&mut self, id: u16) {
        const SKILL_FORAGE: usize = 27;
        if self.aa_effects(id, 372).is_empty() {
            return;
        }
        if self
            .entity
            .clients
            .get(&id)
            .is_some_and(|c| c.pp.skills[SKILL_FORAGE] == 0)
        {
            self.set_skill(id, SKILL_FORAGE, 1).await;
        }
    }

    /// Client::GrantAlternateAdvancementAbility: ranks 1..=`points` of an ability are bought in
    /// order (the price unless `ignore_cost`), those the character cannot take are skipped
    pub async fn grant_aa(&mut self, id: u16, aa_id: i32, points: i32, ignore_cost: bool) -> bool {
        let Some((data, _, required)) = self.aa_parts(id) else {
            return false;
        };
        let mut granted = false;
        for i in 1..=points {
            let Some((_, rank)) = data.ability_and_rank(aa_id, i) else {
                continue;
            };
            if rank.ability.is_none() {
                continue;
            }
            let Some(c) = self.entity.clients.get_mut(&id) else {
                return granted;
            };
            let env = Env {
                data: &data,
                rules: AaRules::from_rules(&self.rules),
                who: Subject::of(c),
                required_exp: required,
            };
            if !env.can_purchase(&c.aa, c.pp.aapoints, rank, !ignore_cost, false) {
                continue;
            }
            granted = true;
            if c.finish_aa_purchase(&env, rank.id, ignore_cost, true) {
                self.aa_bought_event(id, rank, ignore_cost);
                if let Some(c) = self.entity.clients.get_mut(&id) {
                    c.calc_bonuses(&self.combat_data, &self.rules);
                }
                self.grant_forage_skill(id).await;
                if !ignore_cost && rank.cost != 0 {
                    self.notify_new_aa_title(id).await;
                }
                self.save_aa(id).await;
            }
        }
        granted
    }

    /// FinishAlternateAdvancementPurchase: a purchase that cost points may reach an AA title
    async fn notify_new_aa_title(&mut self, id: u16) {
        let Some(c) = self.entity.clients.get(&id) else {
            return;
        };
        let u = crate::titles::TitleUnlock::Aa {
            spent: c.pp.aapoints_spent as i32,
            class: c.class_,
        };
        self.notify_new_title(id, u).await;
    }

    /// EVENT_AA_BUY of FinishAlternateAdvancementPurchase: cost, rank id, previous and next rank
    pub(crate) fn aa_bought_event(&mut self, id: u16, rank: &Rank, ignore_cost: bool) {
        self.sync_max_xtargets(id);
        let cost = if ignore_cost { 0 } else { rank.cost };
        if self.pe_enabled(crate::player_events::kind::AA_PURCHASE) {
            let data = crate::pe_body!(
                "aa_id" => rank.id as u32,
                "aa_cost" => cost,
                "aa_previous_id" => rank.prev_id,
                "aa_next_id" => rank.next_id,
            );
            self.record_player_event(id, crate::player_events::kind::AA_PURCHASE, data);
        }
        self.quest_event_player(
            crate::quest::Event::AaBuy,
            id,
            &format!("{cost} {} {} {}", rank.id, rank.prev_id, rank.next_id),
        );
    }

    /// Client::GrantAllAAPoints: every rank the character may use, up to `unlock_level` (0: the
    /// character's level), is given for free; the tables are sent again
    pub async fn grant_all_aa_points(&mut self, id: u16, unlock_level: u8, skip_grant_only: bool) {
        let Some((data, _, required)) = self.aa_parts(id) else {
            return;
        };
        let Some(c) = self.entity.clients.get_mut(&id) else {
            return;
        };
        let level = if unlock_level != 0 {
            i32::from(unlock_level)
        } else {
            i32::from(c.level)
        };
        let mut bought = vec![];
        for ability in data.abilities.values() {
            if ability.charges > 0 || (ability.grant_only && skip_grant_only) {
                continue;
            }
            let mut rank = data.rank(ability.first_rank_id);
            let mut seen = HashSet::new();
            while let Some(r) = rank {
                let env = Env {
                    data: &data,
                    rules: AaRules::from_rules(&self.rules),
                    who: Subject::of(c),
                    required_exp: required,
                };
                if !seen.insert(r.id) || !env.can_use(Some(r)) {
                    break;
                }
                if r.level_req <= level && !env.has_purchased(&c.aa, r) {
                    c.finish_aa_purchase(&env, r.id, true, false);
                    bought.push((r.id, r.prev_id, r.next_id));
                }
                rank = data.next_of(r);
            }
        }
        c.calc_bonuses(&self.combat_data, &self.rules);
        self.grant_forage_skill(id).await;
        for (rank, prev, next) in bought {
            self.quest_event_player(
                crate::quest::Event::AaBuy,
                id,
                &format!("0 {rank} {prev} {next}"),
            );
        }
        self.save_aa(id).await;
        let Some(c) = self.cl(id) else { return };
        c.queue(OP_ClearLeadershipAbilities, vec![]);
        c.queue(OP_ClearAA, vec![]);
        self.send_aa_table(id);
        self.send_aa_points(id);
        self.send_aa_stats(id);
    }
}

/// the spell effects the AA activation reads
const SE_HASTENED_AA_SKILL: i32 = 264;
const SE_BUY_AA_RANK: i32 = 472;
/// ST_Pet, ST_SummonedPet
const ST_PET: i32 = 14;
const ST_SUMMONED_PET: i32 = 38;
const SPELL_FAILURE: u32 = 289;
const SPELLS: u32 = 264;
const ABILITY_FAILED: u32 = 116;
const SNEAK_RESTRICT: u32 = 9240;
const STAND_TO_CAST: u32 = 12441;

impl Server {
    /// Client::ActivateAlternateAdvancementAbility: an AA's spell cast from a hotkey, with its
    /// re-use timer and expendable charge, or the toggle of a passive.
    pub async fn activate_aa(&mut self, id: u16, rank_id: i32, mut target_id: u16) {
        let Some((data, rules, required)) = self.aa_parts(id) else {
            return;
        };
        let Some(rank) = data.rank(rank_id) else {
            return;
        };
        let Some(ability) = rank.ability.and_then(|a| data.ability(a)) else {
            return;
        };
        let Ok(spell_id) = u16::try_from(rank.spell) else {
            return;
        };
        let Some(entry) = self.spells.get(spell_id).cloned() else {
            return;
        };
        let Some(c) = self.entity.clients.get(&id) else {
            return;
        };
        let env = Env {
            data: &data,
            rules,
            who: Subject::of(c),
            required_exp: required,
        };
        if !env.can_use(Some(rank)) {
            return;
        }
        let toggle = self.use_toggle_passive_hotkey(&data, rank);
        // a passive has effects: only the toggle hotkeys may be activated
        if !rank.effects.is_empty() && !toggle {
            return;
        }
        let (value, charges) = env.get_aa(&c.aa, rank_id);
        // we do not have the AA or this rank of it (upstream looks only at the AA), or it is expendable and
        // has no charge left
        if value == 0 || !env.has_purchased(&c.aa, rank) || (ability.charges > 0 && charges < 1) {
            return;
        }
        // GetDynamicAATimer: an AA the table gave no slot (no recast on its first rank, grant only) takes one now
        if self
            .entity
            .clients
            .get(&id)
            .is_some_and(|c| !c.aa_timer_slots.contains_key(&ability.id))
        {
            let new = self.hooks.clone().aa_timer_slots(self, id, &[ability.id]);
            if let Some(c) = self.cl(id) {
                c.aa_timer_slots.extend(new);
            }
        }
        let slot = self.entity.clients.get(&id).map_or(rank.spell_type, |c| {
            c.aa_slot(Some(ability.id), rank.spell_type)
        });
        if self
            .hooks
            .clone()
            .aa_activate(self, id, ability.id as u32, slot as u32, rank.recast_time)
            .await
        {
            return;
        }
        let timer_type = slot as u32 + crate::ptimer::AA_START;
        let now = crate::unix_now() as u32;
        // the cooldown
        let Some(c) = self.cl(id) else { return };
        if !c.ptimers.expired(timer_type, false, now) {
            let remain = c.ptimers.remaining(timer_type, now);
            let (hr, min, sec) = (remain / 3600, (remain / 60) % 60, remain % 60);
            let msg = if hr >= 1 {
                format!(
                    "You can use this ability again in {hr} hour(s) {min} minute(s) {sec} seconds"
                )
            } else {
                format!("You can use this ability again in {min} minute(s) {sec} seconds")
            };
            c.message(chat_color::RED, &msg);
            return;
        }
        let reduction = self.aa_cooldown_reduction(&data, id, ability.id);
        let timer_duration = (rank.recast_time - reduction).max(0) as u32;
        if !(entry.cast_not_standing || entry.sneak) {
            self.common_break_invisible(id);
        }
        if entry.sneak {
            let c = &self.entity.clients[&id];
            let since = crate::timer::current_time().wrapping_sub(c.combat.tm_hidden);
            if !c.combat.hidden || since < 4000 {
                if let Some(c) = self.cl(id) {
                    c.message_string(SPELL_FAILURE, SNEAK_RESTRICT);
                }
                return;
            }
        }
        // modern clients do not need the pet targeted for an AA cast on it
        if matches!(entry.formula.target_type, ST_PET | ST_SUMMONED_PET) {
            target_id = self.pet_of(id).unwrap_or(0);
        }
        // a spell that cannot be cast sitting needs us standing
        if !entry.cast_not_standing {
            if self.entity.clients[&id].combat.appearance == crate::npc::EA_SITTING {
                self.stand_up(id);
            }
            // aa.cpp:1322-1329
            if self.entity.clients[&id].combat.appearance != crate::npc::EA_STANDING {
                if let Some(c) = self.cl(id) {
                    c.message_string(SPELL_FAILURE, STAND_TO_CAST);
                }
                return;
            }
        }
        // Spells:UseSpellImpliedTargeting: `CastSpell` of an AA's spell passes through a target that does not suit it
        if !toggle && self.rules.b("Spells:UseSpellImpliedTargeting") {
            match self.implied_target(id, target_id, &entry) {
                Some(t) => target_id = t,
                None => return,
            }
        }
        if toggle {
            self.toggle_passive_aa(id, &data, rank, ability.id).await;
        } else if self.caster_requirement_fails(id, &entry) {
            // CastSpell / DoCastingChecksOnCaster: the caster requirement of the AA's spell
        } else {
            // a bard casts a 0 cast time AA while casting (SpellFinished at once); the hook may make
            // any AA take that path
            let c = &self.entity.clients[&id];
            let bard_instant = c.class_ == crate::bard::BARD
                && c.casting.is_casting()
                && entry.formula.cast_time == 0;
            let timer = (timer_type, timer_duration);
            if bard_instant || self.hooks.aa_instant_cast(self, id, spell_id) {
                let _ = self
                    .instant_aa_cast(id, entry, target_id, rank_id, timer)
                    .await;
            } else {
                let _ = self
                    .begin_aa_cast(id, entry, target_id, rank_id, timer)
                    .await;
            }
        }
    }

    fn spell_buys_aa_rank(&self, spell: i32) -> bool {
        u16::try_from(spell)
            .ok()
            .and_then(|s| self.spells.get(s))
            .is_some_and(|e| e.formula.effect_id.contains(&SE_BUY_AA_RANK))
    }

    /// Client::UseTogglePassiveHotkey: the rank's spell, or the previous rank's, buys the next rank
    fn use_toggle_passive_hotkey(&self, data: &AaData, rank: &Rank) -> bool {
        self.spell_buys_aa_rank(rank.spell)
            || (rank.prev_id != -1
                && data
                    .rank(rank.prev_id)
                    .is_some_and(|p| self.spell_buys_aa_rank(p.spell)))
    }

    /// Mob::GetAlternateAdvancementCooldownReduction: HastenedAASkill effects of the owned ranks
    pub(crate) fn aa_cooldown_reduction(&self, data: &AaData, id: u16, ability_id: i32) -> i32 {
        let Some(ranks) = self
            .entity
            .clients
            .get(&id)
            .map(|c| &c.aa.ranks)
            .or_else(|| {
                self.entity
                    .npcs
                    .get(&id)
                    .and_then(|n| n.aa.as_ref())
                    .map(|a| &a.ranks)
            })
        else {
            return 0;
        };
        let mut total = 0i32;
        for (&aa, &(value, _)) in ranks {
            let Some((_, rank)) = data.ability_and_rank(aa, value as i32) else {
                continue;
            };
            for e in &rank.effects {
                if e.effect_id == SE_HASTENED_AA_SKILL && e.limit_value == ability_id {
                    total = total.wrapping_add(e.base_value);
                }
            }
        }
        total
    }

    /// Client::TogglePassiveAlternativeAdvancement (the weapon stance part is in weapon_stance.rs)
    async fn toggle_passive_aa(&mut self, id: u16, data: &AaData, rank: &Rank, ability_id: i32) {
        let has_stance = |r: &Rank| r.effects.iter().any(|e| e.effect_id == 476);
        if self.spell_buys_aa_rank(rank.spell) {
            self.toggle_purchase_aa(id, rank.next_id).await;
            if let Some(c) = self.cl(id) {
                c.message(SPELLS, "You enable an ability.");
            }
            // special case: a weapon stance AA is on
            if data.rank(rank.next_id).is_some_and(has_stance) {
                Box::pin(self.weapon_stance_effect(id, true)).await;
            }
        } else {
            self.reset_aa_rank(id, data, ability_id).await;
            self.toggle_purchase_aa(id, rank.prev_id).await;
            if let Some(c) = self.cl(id) {
                c.message(SPELLS, "You disable an ability.");
            }
            if has_stance(rank) {
                self.weapon_stance_aa_off(id);
            }
        }
    }

    /// Client::TogglePurchaseAlternativeAdvancementRank: a purchase without messages or price
    async fn toggle_purchase_aa(&mut self, id: u16, rank_id: i32) {
        let Some((data, rules, required)) = self.aa_parts(id) else {
            return;
        };
        let Some(c) = self.entity.clients.get_mut(&id) else {
            return;
        };
        let env = Env {
            data: &data,
            rules,
            who: Subject::of(c),
            required_exp: required,
        };
        let Some(rank) = data.rank(rank_id) else {
            return;
        };
        let Some(ability) = rank.ability.and_then(|a| data.ability(a)) else {
            return;
        };
        if !env.can_purchase(&c.aa, c.pp.aapoints, rank, false, false) {
            return;
        }
        env.set_aa(
            &mut c.aa,
            ability.first_rank_id,
            rank.current_value as u32,
            0,
        );
        if let Some(next) = data.next_of(rank)
            && let Some(p) = env.rank_packet(ability.id, next.current_value)
        {
            c.queue_aa_rank(p);
        }
        c.aa.bonuses = env.calc_bonuses(&c.aa);
        c.calc_bonuses(&self.combat_data, &self.rules);
        self.save_aa(id).await;
        self.grant_forage_skill(id).await;
        self.send_aa_points(id);
        self.send_aa_stats(id);
    }

    /// Client::ResetAlternateAdvancementRank: the ability goes back to baseline
    pub(crate) async fn reset_aa_rank(&mut self, id: u16, data: &AaData, ability_id: i32) {
        let Some(c) = self.cl(id) else { return };
        let Some(ability) = data.ability(ability_id) else {
            return;
        };
        if c.aa.ranks.remove(&ability_id).is_some() {
            let filter = format!(
                "`id` = {} AND `aa_id` = {}",
                c.character_id, ability.first_rank_id
            );
            self.remove_expended_aa(&filter).await;
            self.save_aa(id).await;
            self.send_aa_points(id);
        }
    }

    /// Client::RemoveExpendedAA: the row of an ability that is gone
    async fn remove_expended_aa(&mut self, filter: &str) {
        // a row left behind is the ability back at the next login
        let db = &self.db;
        repeat(3, "RemoveExpendedAA", || async move {
            let mut conn = db.conn().await?;
            db.repo::<CharacterAlternateAbilities>()
                .delete_where(&mut conn, filter)
                .await?;
            Ok(())
        })
        .await;
    }

    /// Mob::ExpendAlternateAdvancementCharge
    pub(crate) async fn expend_aa_charge(&mut self, id: u16, ability_id: i32) {
        let Some(data) = self.zone.as_ref().map(|z| z.aa.clone()) else {
            return;
        };
        let Some(c) = self.cl(id) else { return };
        let Some(&(value, charges)) = c.aa.ranks.get(&ability_id) else {
            return;
        };
        if charges == 0 {
            return;
        }
        let Some(ability) = data.ability(ability_id) else {
            return;
        };
        if charges == 1 {
            if let Some(r) = data.rank_by_points(ability, value as i32) {
                c.epp.expended_aa = c.epp.expended_aa.wrapping_add(r.cost as u32);
            }
            let filter = format!(
                "`id` = {} AND `aa_id` = {}",
                c.character_id, ability.first_rank_id
            );
            c.aa.ranks.remove(&ability_id);
            self.remove_expended_aa(&filter).await;
        } else if let Some(e) = c.aa.ranks.get_mut(&ability_id) {
            e.1 = charges - 1;
        }
        self.save_aa(id).await;
        self.send_aa_points(id);
    }

    /// The AA part of Mob::SpellFinished (spells.cpp): the charge is spent, the client is told the
    /// timer runs, and the persistent timer starts
    pub(crate) async fn aa_cast_finished(
        &mut self,
        id: u16,
        rank_id: i32,
        timer: Option<(u32, u32)>,
    ) {
        let Some(zone) = self.zone.as_ref() else {
            return;
        };
        let Some(rank) = zone.aa.rank(rank_id) else {
            return;
        };
        let ability = rank.ability;
        let spell_type = self
            .entity
            .clients
            .get(&id)
            .map_or(rank.spell_type, |c| c.aa_slot(ability, rank.spell_type));
        if let Some(a) = ability {
            self.expend_aa_charge(id, a).await;
        }
        self.send_aa_timer(id, spell_type as u32, 0, 0);
        if let Some((ty, duration)) = timer
            && let Some(c) = self.cl(id)
        {
            c.ptimers.start(ty, duration, crate::unix_now() as u32);
        }
    }

    /// Mob::InterruptSpell / StopCasting of an AA cast: the timer is reset
    pub(crate) fn aa_cast_failed(&mut self, id: u16, rank_id: i32) {
        if let Some(c) = self.cl(id) {
            c.message_string(SPELL_FAILURE, ABILITY_FAILED);
        }
        self.reset_aa_timer(id, rank_id);
    }

    /// (the hiding half is Mob::CancelSneakHide)
    /// Mob::CommonBreakInvisible: invisibility spells and hiding end
    pub(crate) fn common_break_invisible(&mut self, id: u16) {
        self.break_invisible_spells(id);
        let Some(c) = self.cl(id) else { return };
        if !c.combat.hidden {
            return;
        }
        c.combat.hidden = false;
        c.combat.improved_hidden = false;
        c.queue(OP_CancelSneakHide, vec![]);
        let mut b = id.to_le_bytes().to_vec();
        b.extend(3u16.to_le_bytes());
        b.extend(0u32.to_le_bytes());
        self.entity
            .queue_clients(Some(id), true, OP_SpawnAppearance, &b);
    }

    /// Client::SetAppearance(eaStanding)
    pub(crate) fn stand_up(&mut self, id: u16) {
        if let Some(c) = self.cl(id) {
            c.combat.appearance = crate::npc::EA_STANDING;
        }
        let mut b = id.to_le_bytes().to_vec();
        b.extend(14u16.to_le_bytes());
        b.extend(100u32.to_le_bytes());
        self.entity
            .queue_clients(Some(id), false, OP_SpawnAppearance, &b);
    }
}

/// Client::SendAlternateAdvancementStats: the OP_AAExpUpdate body (AltAdvStats_Struct)
pub fn stats_packet(exp_aa: u32, required: u32, unspent: u32, per_aa: u32) -> Vec<u8> {
    let mut b = vec![0u8; 12];
    let bar = if required == 0 {
        0
    } else {
        ((330.0f32 * exp_aa as f32 / required as f32) as u32).min(330)
    };
    b[..4].copy_from_slice(&bar.to_le_bytes());
    b[4..6].copy_from_slice(&(unspent as u16).to_le_bytes());
    b[8] = per_aa as u8;
    b
}

/// ZoneDatabase::LoadAlternateAdvancement: the purchased ranks of a character that the character
/// can still use, with the PlayerProfile entries (first 240 only) in database order.
pub fn load_character_aa(
    env: &Env,
    rows: &[CharacterAlternateAbilities],
) -> (ClientAa, Vec<(u32, u32, u32)>) {
    let mut state = ClientAa::default();
    let mut slots = vec![];
    for e in rows {
        let aa_id = i32::from(e.aa_id);
        let Some(ability) = env.data.rank(aa_id).and_then(|r| r.ability) else {
            continue;
        };
        let Some(ability) = env.data.ability(ability) else {
            continue;
        };
        let rank = env.data.rank_by_points(ability, i32::from(e.aa_value));
        if env.can_use(rank) {
            let entry = (
                u32::from(e.aa_id),
                u32::from(e.aa_value),
                u32::from(e.charges),
            );
            if slots.len() < MAX_PP_AA_ARRAY {
                slots.push(entry);
            } else if state.overflow.len() < RoF2_EXTRA_AA {
                state.overflow.push(entry);
            }
            env.set_aa(
                &mut state,
                aa_id,
                u32::from(e.aa_value),
                u32::from(e.charges),
            );
        }
    }
    state.bonuses = env.calc_bonuses(&state);
    (state, slots)
}

/// Client::SaveAA: the rows to write and the points spent
pub fn save_rows(
    env: &Env,
    state: &ClientAa,
    character_id: u32,
) -> (Vec<CharacterAlternateAbilities>, u32) {
    let mut v = vec![];
    let mut spent = 0u32;
    for (&id, &(value, charges)) in &state.ranks {
        let Some(a) = env.data.ability(id) else {
            continue;
        };
        if value == 0 {
            continue;
        }
        let Some(r) = env.data.rank_by_points(a, value as i32) else {
            continue;
        };
        spent = spent.wrapping_add(r.total_cost as u32);
        v.push(CharacterAlternateAbilities {
            id: character_id,
            aa_id: a.first_rank_id as u16,
            aa_value: value as u16,
            charges: charges as u16,
        });
    }
    (v, spent)
}

fn num(v: impl ToString) -> Vec<u8> {
    v.to_string().into_bytes()
}

impl Client {
    /// The AA_IMPROVE / AA_GAIN_ABILITY message of a purchase
    fn aa_purchase_message(&mut self, rank: &Rank, prev_value: Option<i32>, cost: i32) {
        let points = num(if cost == 1 { AA_POINT } else { AA_POINTS });
        match prev_value {
            Some(prev) => self.message_string_args(
                chat_color::YELLOW,
                AA_IMPROVE,
                &[&num(rank.title_sid), &num(prev), &num(cost), &points],
            ),
            None => self.message_string_args(
                chat_color::YELLOW,
                AA_GAIN_ABILITY,
                &[&num(rank.title_sid), &num(cost), &points],
            ),
        }
    }

    /// Client::SendAlternateAdvancementStats
    pub fn send_aa_stats(&mut self, required: u32) {
        let p = stats_packet(self.pp.expAA, required, self.pp.aapoints, self.epp.perAA);
        self.queue(OP_AAExpUpdate, p);
    }

    /// Client::SendAlternateAdvancementPoints
    pub fn send_aa_points(&mut self, env: &Env) {
        let p = env.points_packet(&self.aa, self.pp.aapoints_spent);
        self.queue(OP_RespondAA, p);
    }

    /// The slot the client's timer of `ability` uses: the fork's (`aa_timer_slots`) or the rank's `spell_type`
    pub fn aa_slot(&self, ability: Option<i32>, spell_type: i32) -> i32 {
        ability
            .and_then(|a| self.aa_timer_slots.get(&a))
            .copied()
            .unwrap_or(spell_type)
    }

    /// An AARankInfo body with the fork's timer slot of its ability (`seq` at 28, `spell_type` at 44)
    fn queue_aa_rank(&mut self, mut p: Vec<u8>) {
        if p.len() >= 48 {
            let ability = i32::from_le_bytes(p[28..32].try_into().unwrap());
            if let Some(&s) = self.aa_timer_slots.get(&ability) {
                p[44..48].copy_from_slice(&s.to_le_bytes());
            }
        }
        self.queue(OP_SendAATable, p);
    }

    /// Client::SendAlternateAdvancementTable
    pub fn send_aa_table(&mut self, env: &Env) {
        for p in env.table_packets(&self.aa) {
            self.queue_aa_rank(p);
        }
    }

    /// Client::FinishAlternateAdvancementPurchase (the events, titles and QS log are not ported)
    pub fn finish_aa_purchase(
        &mut self,
        env: &Env,
        rank_id: i32,
        ignore_cost: bool,
        send_message_and_save: bool,
    ) -> bool {
        let Some(rank) = env.data.rank(rank_id) else {
            return false;
        };
        let Some(ability) = rank.ability.and_then(|a| env.data.ability(a)) else {
            return false;
        };
        let first = ability.first_rank_id;
        if ability.charges != 0 {
            if env.get_aa(&self.aa, first).1 != 0 {
                return false;
            }
            env.set_aa(
                &mut self.aa,
                first,
                rank.current_value as u32,
                ability.charges as u32,
            );
        } else {
            env.set_aa(&mut self.aa, first, rank.current_value as u32, 0);
            // not the last rank: send the next one
            if let Some(next) = env.data.next_of(rank)
                && send_message_and_save
                && let Some(p) = env.rank_packet(ability.id, next.current_value)
            {
                self.queue_aa_rank(p);
            }
        }
        let cost = if ignore_cost { 0 } else { rank.cost };
        self.pp.aapoints = self.pp.aapoints.wrapping_sub(cost as u32);
        if send_message_and_save {
            // Client::SaveAA only sets the spent points here; the rows are written by the caller
            let (_, spent) = save_rows(env, &self.aa, self.character_id);
            self.pp.aapoints_spent = spent.wrapping_add(self.epp.expended_aa);
            self.send_aa_points(env);
            self.send_aa_stats(env.required_exp);
        }
        let prev = env.data.prev_of(rank).map(|p| p.current_value);
        if send_message_and_save {
            self.aa_purchase_message(rank, prev, cost);
        }
        // CalcBonuses
        self.aa.bonuses = env.calc_bonuses(&self.aa);
        true
    }
}

impl Server {
    /// The zone's AA data, the AA rules and the client's required AA experience
    pub(crate) fn aa_parts(&mut self, id: u16) -> Option<(Arc<AaData>, AaRules, u32)> {
        let data = self.zone.as_ref()?.aa.clone();
        let rules = AaRules::from_rules(&self.rules);
        let c = self.entity.clients.get(&id)?;
        let m = client_mob(c, &self.combat_data, &self.rules);
        let required = self
            .rules
            .f()
            .required_aa_experience(&m, &self.rules.formula);
        Some((data, rules, required))
    }

    /// Client::SendAlternateAdvancementStats
    pub fn send_aa_stats(&mut self, id: u16) {
        let Some((_, _, required)) = self.aa_parts(id) else {
            return;
        };
        if let Some(c) = self.cl(id) {
            c.send_aa_stats(required);
        }
    }

    /// Handle_Connect_OP_SendAATable
    pub fn send_aa_table(&mut self, id: u16) {
        let Some((data, rules, required)) = self.aa_parts(id) else {
            return;
        };
        let Some(c) = self.entity.clients.get(&id) else {
            return;
        };
        let env = Env {
            data: &data,
            rules,
            who: Subject::of(c),
            required_exp: required,
        };
        let abilities = env.timer_slot_abilities();
        let slots = self.hooks.clone().aa_timer_slots(self, id, &abilities);
        let Some(c) = self.cl(id) else { return };
        c.aa_timer_slots = slots;
        c.send_aa_table(&env);
    }

    /// Handle_Connect_OP_UpdateAA
    pub fn send_aa_points(&mut self, id: u16) {
        let Some((data, rules, required)) = self.aa_parts(id) else {
            return;
        };
        let Some(c) = self.cl(id) else { return };
        let env = Env {
            data: &data,
            rules,
            who: Subject::of(c),
            required_exp: required,
        };
        c.send_aa_points(&env);
    }

    /// ZoneDatabase::LoadAlternateAdvancement (the character is still loading: `pp` is passed in)
    pub async fn load_alternate_advancement(
        &mut self,
        id: u16,
        pp: &mut crate::structs::emu::PlayerProfile_Struct,
        admin: i16,
        rows: Option<Vec<CharacterAlternateAbilities>>,
    ) -> (ClientAa, bool) {
        let cid = self.cl(id).map_or(0, |c| c.character_id);
        let rows = match rows {
            Some(r) => r,
            None => load_aa_rows(&self.db, cid).await,
        };
        let data = self.zone.as_ref().map(|z| z.aa.clone()).unwrap_or_default();
        let env = Env {
            data: &data,
            rules: AaRules::from_rules(&self.rules),
            who: Subject {
                class: pp.class_ as u8,
                class_mask: stored_class_mask(
                    self.hooks.class_mask(id, pp.class_ as u8),
                    pp.class_ as u8,
                ),
                level: pp.level as u8,
                base_race: pp.race as u16,
                deity: pp.deity,
                admin,
                expansions: pp.expansions,
                drakkin_heritage: pp.drakkin_heritage,
            },
            required_exp: 0,
        };
        let (state, slots) = load_character_aa(&env, &rows);
        for (i, (aa, value, charges)) in slots.into_iter().enumerate() {
            pp.aa_array[i].AA = aa;
            pp.aa_array[i].value = value;
            pp.aa_array[i].charges = charges;
        }
        (state, true)
    }

    /// Client::SaveAA
    pub async fn save_aa(&mut self, id: u16) -> bool {
        let Some((data, rules, required)) = self.aa_parts(id) else {
            return false;
        };
        let Some(c) = self.cl(id) else { return false };
        let env = Env {
            data: &data,
            rules,
            who: Subject::of(c),
            required_exp: required,
        };
        let (rows, spent) = save_rows(&env, &c.aa, c.character_id);
        c.pp.aapoints_spent = spent.wrapping_add(c.epp.expended_aa);
        if rows.is_empty() {
            return true;
        }
        let (cid, unspent, spent) = (c.character_id, { c.pp.aapoints }, { c.pp.aapoints_spent });
        // as in delete_aa_rows: not for a locked character, nor under a queued save with the old points
        if self.writer.is_locked(cid) || self.writer.wait_at(cid, "SaveAA").await.is_err() {
            return false;
        }
        // Fixed vs C++: the points go with the rows. Left to the next character save, a crash before
        // it keeps a bought rank and the points it cost
        let sql = format!(
            "UPDATE {} SET aa_points = {unspent}, aa_points_spent = {spent} WHERE id = {cid}",
            self.db.t("character_data")
        );
        // a job of the save queue: without an answer it is written again until there is one, so a
        // purchase is taken back only when the write was given up and the rows are not there
        let job = Arc::new((rows, sql));
        let mark = self.writer.mark(cid);
        self.writer
            .submit(cid, move |db| {
                let job = job.clone();
                async move {
                    let (rows, sql) = &*job;
                    let written = async {
                        let mut conn = db.conn().await?;
                        let mut tx = conn.start_transaction(Default::default()).await?;
                        db.repo::<CharacterAlternateAbilities>()
                            .replace_many(&mut tx, rows)
                            .await?;
                        eq_db_repos::repo::query_affected(&mut tx, sql).await?;
                        tx.commit().await?;
                        Ok::<_, mysql_async::Error>(())
                    }
                    .await;
                    ok(written, "SaveAA");
                }
            })
            .await;
        if self.writer.wait_at(cid, "SaveAA").await.is_err() {
            log!(Debug, "The AA ranks of character {cid} are still queued");
        }
        !mark.lost()
    }

    /// Client::PurchaseAlternateAdvancementRank
    pub async fn purchase_aa_rank(&mut self, id: u16, rank_id: i32) {
        let Some((data, rules, required)) = self.aa_parts(id) else {
            return;
        };
        let Some(c) = self.entity.clients.get_mut(&id) else {
            return;
        };
        let env = Env {
            data: &data,
            rules,
            who: Subject::of(c),
            required_exp: required,
        };
        let Some(rank) = data.rank(rank_id) else {
            return;
        };
        if rank.ability.is_none() || !env.can_purchase(&c.aa, c.pp.aapoints, rank, true, true) {
            return;
        }
        let before = (c.aa.clone(), c.pp.aapoints, c.pp.aapoints_spent);
        let queued = c.outbox.len();
        if c.finish_aa_purchase(&env, rank_id, false, true) {
            // the rows first: points spent on a rank that is not stored are gone at the next login
            if !self.save_aa(id).await && !self.db.is_none() {
                if let Some(c) = self.cl(id) {
                    (c.aa, c.pp.aapoints, c.pp.aapoints_spent) = before;
                    // nothing has gone out yet: the client is not told it has the rank
                    c.outbox.truncate(queued);
                    c.message(chat_color::RED, "The purchase could not be saved.");
                }
                self.send_aa_table(id);
                self.send_aa_points(id);
                self.send_aa_stats(id);
                return;
            }
            self.aa_bought_event(id, rank, false);
            let Some(c) = self.entity.clients.get_mut(&id) else {
                return;
            };
            // CalcBonuses: the new rank's bonuses reach the vitals
            c.calc_bonuses(&self.combat_data, &self.rules);
            // CalcAABonuses: SpellEffect::ForageSkill grants the skill
            self.grant_forage_skill(id).await;
            if rank.cost != 0 {
                self.notify_new_aa_title(id).await;
            }
        }
    }

    /// Client::SendAlternateAdvancementTimer: one OP_AAAction timer entry
    pub fn send_aa_timer(&mut self, id: u16, ability: u32, begin: u32, end: u32) {
        let Some(c) = self.cl(id) else { return };
        let mut b = begin.to_le_bytes().to_vec();
        b.extend(ability.to_le_bytes());
        b.extend(end.to_le_bytes());
        c.queue(OP_AAAction, b);
    }

    /// Client::SendAlternateAdvancementTimers: every running AA timer
    pub fn send_aa_timers(&mut self, id: u16) {
        let now = crate::unix_now() as u32;
        let Some(c) = self.entity.clients.get(&id) else {
            return;
        };
        for (ty, start) in c
            .ptimers
            .range(crate::ptimer::AA_START, crate::ptimer::AA_END)
        {
            self.send_aa_timer(id, ty - crate::ptimer::AA_START, start, now);
        }
    }

    /// Client::ResetAlternateAdvancementTimer: the timer of the rank of a failed cast
    pub(crate) fn reset_aa_timer(&mut self, id: u16, rank_id: i32) {
        let Some(rank) = self
            .zone
            .as_ref()
            .and_then(|z| z.aa.rank(rank_id))
            .map(|r| (r.ability, r.spell_type))
        else {
            return;
        };
        let rank = self
            .entity
            .clients
            .get(&id)
            .map_or(rank.1, |c| c.aa_slot(rank.0, rank.1));
        self.send_aa_timer(id, rank as u32, 0, crate::unix_now() as u32);
        if let Some(c) = self.cl(id) {
            c.ptimers.clear(rank as u32 + crate::ptimer::AA_START);
        }
    }

    /// Client::ResetAlternateAdvancementTimers: every AA timer is told to end and cleared
    pub fn reset_aa_timers(&mut self, id: u16) {
        let now = crate::unix_now() as u32;
        let Some(c) = self.entity.clients.get(&id) else {
            return;
        };
        let timers = c
            .ptimers
            .range(crate::ptimer::AA_START, crate::ptimer::AA_END);
        for (ty, _) in timers {
            self.send_aa_timer(id, ty - crate::ptimer::AA_START, 0, now);
            if let Some(c) = self.cl(id) {
                c.ptimers.clear(ty);
            }
        }
    }

    /// Client::ResetOnDeathAlternateAdvancement: the timers of the AAs that reset on death (only
    /// the database needs it: the client is dying)
    pub(crate) fn reset_on_death_aa(&mut self, id: u16) {
        let Some(data) = self.zone.as_ref().map(|z| z.aa.clone()) else {
            return;
        };
        let Some(c) = self.cl(id) else { return };
        let aa_slots = c.aa_timer_slots.clone();
        let types: Vec<u32> =
            c.aa.ranks
                .iter()
                .filter_map(|(&ability, &(value, _))| data.ability_and_rank(ability, value as i32))
                .filter(|(a, _)| a.reset_on_death)
                .map(|(a, r)| {
                    aa_slots.get(&a.id).copied().unwrap_or(r.spell_type) as u32
                        + crate::ptimer::AA_START
                })
                .collect();
        for ty in types {
            c.ptimers.clear(ty);
        }
    }

    /// Handle_OP_AAAction
    pub async fn handle_aa_action(&mut self, id: u16, d: &[u8]) {
        if d.len() != 16 {
            log!(AA, "Error! OP_AAAction size didnt match!");
            return;
        }
        let word = |i: usize| u32::from_le_bytes(d[i * 4..i * 4 + 4].try_into().unwrap());
        let (action, ability, _target, exp_value) = (word(0), word(1), word(2), word(3));
        match action {
            ACTION_ACTIVATE => {
                log!(AA, "Activating AA [{ability}]");
                self.activate_aa(id, ability as i32, _target as u16).await;
            }
            ACTION_BUY => self.purchase_aa_rank(id, ability as i32).await,
            ACTION_DISABLE_EXP => {
                if let Some(c) = self.cl(id) {
                    if c.epp.perAA > 0 {
                        c.message_string(chat_color::WHITE, AA_OFF);
                    }
                    c.epp.perAA = 0;
                }
                self.send_aa_stats(id);
            }
            ACTION_SET_EXP => {
                if let Some(c) = self.cl(id) {
                    if c.epp.perAA == 0 {
                        c.message_string(chat_color::WHITE, AA_ON);
                    }
                    c.epp.perAA = exp_value;
                    if c.epp.perAA > 100 {
                        c.epp.perAA = 0; // stop exploit with sanity check
                    }
                }
                self.send_aa_stats(id);
                self.send_aa_table(id);
            }
            _ => log!(
                AA,
                "Unknown AA action : [{action}] [{ability}] [{_target}] [{exp_value}]"
            ),
        }
    }

    /// Client::AutoGrantAAPoints
    pub fn auto_grant_aa_points(&mut self, id: u16) {
        let auto_grant_expansion = self.rules.i("Expansion:AutoGrantAAExpansion");
        if auto_grant_expansion == -1 {
            return;
        }
        let Some((data, rules, required)) = self.aa_parts(id) else {
            return;
        };
        let Some(c) = self.entity.clients.get_mut(&id) else {
            return;
        };
        let env = Env {
            data: &data,
            rules,
            who: Subject::of(c),
            required_exp: required,
        };
        for ability in data.abilities.values() {
            if ability.grant_only || ability.charges > 0 || !ability.auto_grant_enabled {
                continue;
            }
            let mut rank = data.rank(ability.first_rank_id);
            let mut seen = HashSet::new();
            while let Some(r) = rank {
                if !seen.insert(r.id) || !env.can_use(Some(r)) {
                    break;
                }
                if r.expansion <= auto_grant_expansion
                    && r.level_req <= i32::from(c.level)
                    && !env.has_purchased(&c.aa, r)
                {
                    c.finish_aa_purchase(&env, r.id, true, false);
                    let prev = data.prev_of(r).map(|p| p.current_value);
                    c.aa_purchase_message(r, prev, 0);
                }
                rank = data.next_of(r);
            }
        }
        c.calc_bonuses(&self.combat_data, &self.rules);
        c.queue(OP_ClearLeadershipAbilities, vec![]);
        c.queue(OP_ClearAA, vec![]);
        c.send_aa_table(&env);
        c.send_aa_points(&env);
        c.send_aa_stats(required);
    }

    /// Handle_OP_ResetAA
    pub async fn handle_reset_aa(&mut self, id: u16) {
        if self
            .entity
            .clients
            .get(&id)
            .is_none_or(|c| c.admin < STATUS_GUIDE)
        {
            return;
        }
        if let Some(c) = self.cl(id) {
            c.message(chat_color::WHITE, "Resetting AA points.");
        }
        self.reset_aa(id).await;
    }

    /// Refunds every purchased rank the client can no longer use (its `class_mask` changed: a fork's
    /// class removal; a fork's refund of unusable AAs). Grant-only abilities and charged abilities
    /// with no charge left stay. The refunded rows leave the database too (the C++ SaveAA only
    /// replaces rows, so they came back at the next login). Returns the points refunded.
    pub async fn refund_unusable_aa(&mut self, id: u16) -> i32 {
        let Some((data, rules, required)) = self.aa_parts(id) else {
            return 0;
        };
        let Some(c) = self.entity.clients.get_mut(&id) else {
            return 0;
        };
        let env = Env {
            data: &data,
            rules,
            who: Subject::of(c),
            required_exp: required,
        };
        let mut refunded = 0i32;
        let mut gone = vec![];
        for (&aa, &(value, charges)) in &c.aa.ranks {
            let Some((ability, rank)) = data.ability_and_rank(aa, value as i32) else {
                continue;
            };
            if (ability.charges > 0 && charges < 1) || ability.grant_only || env.can_use(Some(rank))
            {
                continue;
            }
            refunded = refunded.wrapping_add(rank.total_cost);
            gone.push(aa);
        }
        // Guard: the rows go before the points come back, or both are there at the next login
        if !gone.is_empty() {
            let cid = c.character_id;
            let list = gone
                .iter()
                .map(i32::to_string)
                .collect::<Vec<_>>()
                .join(",");
            let points = c.pp.aapoints.wrapping_add(refunded.max(0) as u32);
            let filter = format!("`id` = {cid} AND `aa_id` IN ({list})");
            if !self.delete_aa_rows(cid, &filter, Some(points)).await {
                return 0;
            }
        }
        let Some(c) = self.entity.clients.get_mut(&id) else {
            return 0;
        };
        let env = Env {
            data: &data,
            rules: env.rules,
            who: Subject::of(c),
            required_exp: required,
        };
        for aa in &gone {
            c.aa.ranks.remove(aa);
        }
        if refunded > 0 {
            c.pp.aapoints = c.pp.aapoints.wrapping_add(refunded as u32);
        }
        if !gone.is_empty() {
            for e in c.pp.aa_array.iter_mut() {
                *e = crate::pod::zeroed();
            }
            let mut slot = 0;
            for (&aa, &(value, charges)) in &c.aa.ranks {
                if data.ability_and_rank(aa, value as i32).is_none() || slot >= MAX_PP_AA_ARRAY {
                    continue;
                }
                c.pp.aa_array[slot].AA = aa as u32;
                c.pp.aa_array[slot].value = value;
                c.pp.aa_array[slot].charges = charges;
                slot += 1;
            }
            c.aa.bonuses = env.calc_bonuses(&c.aa);
            c.calc_bonuses(&self.combat_data, &self.rules);
        }
        c.queue(OP_ClearAA, vec![]);
        c.send_aa_table(&env);
        c.send_aa_points(&env);
        c.send_aa_stats(required);
        if !gone.is_empty() {
            self.save_aa(id).await;
            self.client_save(id, 0).await;
        }
        refunded
    }

    /// Client::ResetAA (`#resetaa aa` runs it on its target without the status check of the opcode)
    pub(crate) async fn reset_aa(&mut self, id: u16) {
        self.reset_or_refund_aa(id, true).await;
    }

    /// Client::RefundAA, the scripts' call: ResetAA without the cleared window. The rows are deleted
    /// here too: C++ leaves them, and the refunded ranks come back at the next login.
    pub(crate) async fn refund_aa(&mut self, id: u16) {
        self.reset_or_refund_aa(id, false).await;
    }

    async fn reset_or_refund_aa(&mut self, id: u16, clear: bool) {
        let Some((data, rules, required)) = self.aa_parts(id) else {
            return;
        };
        let Some(c) = self.entity.clients.get(&id) else {
            return;
        };
        // ResetAA's DeleteCharacterAAs: grant-only abilities stay. Guard: the rows go in one transaction with
        // the points they give back (before anything else), and, as the C++ order, again after SaveAA
        let cid = c.character_id;
        let mut filter = format!(
            "`id` = {cid} AND `aa_id` NOT IN (SELECT a.first_rank_id FROM {} a WHERE a.grant_only != 0)",
            self.db.t("aa_ability")
        );
        // what RefundAA below gives back
        let given: Vec<(i32, i32, &Ability)> =
            c.aa.ranks
                .iter()
                .filter_map(|(&aa, &(value, charges))| {
                    let (ability, rank) = data.ability_and_rank(aa, value as i32)?;
                    let kept = (ability.charges > 0 && charges < 1) || ability.grant_only;
                    (!kept).then_some((aa, rank.total_cost, ability))
                })
                .collect();
        let back = given.iter().map(|g| g.1).fold(0i32, i32::wrapping_add);
        // RefundAA alone deletes only what it gives back: a stored rank the load left out keeps its row
        if !clear {
            // the load takes a row stored under any rank of the ability, so all of them go
            let ids: String = given
                .iter()
                .flat_map(|g| {
                    std::iter::successors(data.rank(g.2.first_rank_id), |r| data.next_of(r))
                        .take(data.ranks.len())
                })
                .map(|r| format!(",{}", r.id))
                .collect();
            filter = format!("`id` = {cid} AND `aa_id` IN (0{ids})");
        }
        let points = c.pp.aapoints.wrapping_add(back.max(0) as u32);
        if !self.delete_aa_rows(cid, &filter, Some(points)).await {
            if let Some(c) = self.cl(id) {
                c.message(chat_color::RED, "Your AA points could not be reset.");
            }
            return;
        }
        let Some(c) = self.entity.clients.get_mut(&id) else {
            return;
        };
        let env = Env {
            data: &data,
            rules,
            who: Subject::of(c),
            required_exp: required,
        };
        if clear {
            c.queue(OP_ClearAA, vec![]);
        }
        // RefundAA: everything but grant-only and charged abilities with no charge left
        let mut refunded = 0i32;
        let ids: Vec<i32> = c.aa.ranks.keys().copied().collect();
        for aa in ids {
            let (value, charges) = c.aa.ranks[&aa];
            let Some((ability, rank)) = data.ability_and_rank(aa, value as i32) else {
                continue;
            };
            if (ability.charges > 0 && charges < 1) || ability.grant_only {
                continue;
            }
            refunded = refunded.wrapping_add(rank.total_cost);
            c.aa.ranks.remove(&aa);
        }
        let refund = refunded > 0;
        if refund {
            c.pp.aapoints = c.pp.aapoints.wrapping_add(refunded as u32);
        }
        // the remaining ranks refill the profile array
        for e in c.pp.aa_array.iter_mut() {
            *e = crate::pod::zeroed();
        }
        let mut slot = 0;
        for (&aa, &(value, charges)) in &c.aa.ranks {
            if data.ability_and_rank(aa, value as i32).is_none() || slot >= MAX_PP_AA_ARRAY {
                continue;
            }
            c.pp.aa_array[slot].AA = aa as u32;
            c.pp.aa_array[slot].value = value;
            c.pp.aa_array[slot].charges = charges;
            slot += 1;
        }
        c.aa.bonuses = env.calc_bonuses(&c.aa);
        c.calc_bonuses(&self.combat_data, &self.rules);
        if refund {
            self.save_aa(id).await;
            self.client_save(id, 0).await;
        }
        self.sync_max_xtargets(id);
        if let Some(c) = self.cl(id) {
            c.send_aa_table(&env);
            c.send_aa_points(&env);
            c.send_aa_stats(required);
        }
        self.delete_aa_rows(cid, &filter, None).await;
    }

    /// Deletes AA rows; with `points`, the character's unspent points become that in the same
    /// transaction: rows gone with the points only queued would lose both in a crash.
    async fn delete_aa_rows(&self, cid: u32, filter: &str, points: Option<u32>) -> bool {
        // the points are character state: not written for a locked character, and not while a queued
        // save with the old points is still to be written over them
        if points.is_some()
            && (self.writer.is_locked(cid) || self.writer.wait_at(cid, "aa refund").await.is_err())
        {
            return false;
        }
        let db = &self.db.clone();
        // the same twice gives the same, so a lost COMMIT reply is answered by doing it again: the
        // ranks would stay in memory over deleted rows, to come back with the next SaveAA
        repeat(2, "DeleteCharacterAAs", || async move {
            let mut conn = db.conn().await?;
            let mut tx = conn.start_transaction(Default::default()).await?;
            db.repo::<CharacterAlternateAbilities>()
                .delete_where(&mut tx, filter)
                .await?;
            if let Some(p) = points {
                let sql = format!(
                    "UPDATE {} SET aa_points = {p} WHERE id = {cid}",
                    db.t("character_data")
                );
                eq_db_repos::repo::query_affected(&mut tx, &sql).await?;
            }
            tx.commit().await?;
            Ok(())
        })
        .await
    }
}

/// An idempotent write, run up to `tries` times until it is answered.
/// shortcut: a failure that comes after 1 s or more is not tried again, as the zone waits on each try;
/// queue the rows through the writer if that is ever seen
async fn repeat<F>(tries: u32, what: &str, mut write: impl FnMut() -> F) -> bool
where
    F: Future<Output = crate::db::R<()>>,
{
    let started = std::time::Instant::now();
    for _ in 0..tries {
        let r = write().await;
        let done = r.is_ok();
        ok(r, what);
        if done {
            return true;
        }
        if started.elapsed().as_secs() >= 1 {
            break;
        }
    }
    false
}

/// The character_alternate_abilities rows of LoadAlternateAdvancement.
pub async fn load_aa_rows(db: &Db, cid: u32) -> Vec<CharacterAlternateAbilities> {
    ok(
        async {
            let mut c = db.conn().await?;
            db.repo::<CharacterAlternateAbilities>()
                .get_where(&mut c, &format!("`id` = {cid}"))
                .await
        }
        .await,
        "LoadAlternateAdvancement",
    )
}
