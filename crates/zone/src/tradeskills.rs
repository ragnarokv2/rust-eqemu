//! zone/tradeskills.cpp (Object::HandleCombine, HandleAutoCombine, Client::TradeskillExecute,
//! CheckIncreaseTradeskill, CanIncreaseTradeskill, CheckTradeskillLoreConflict, LearnRecipe,
//! ScribeRecipes, ZoneDatabase::GetTradeRecipe, UpdateRecipeMadecount) and the recipe handlers of
//! client_packet.cpp (OP_TradeSkillCombine, OP_RecipeAutoCombine, OP_RecipesFavorite,
//! OP_RecipesSearch, OP_RecipeDetails).
//!
//! The quest events EVENT_COMBINE,
//! EVENT_COMBINE_VALIDATE, EVENT_COMBINE_SUCCESS/FAILURE, the player event log (`pe_combine`) and item discovery
//! (CheckItemDiscoverability), EVENT_SKILL_UP, the skill-up titles and the group messages are below. Not
//! ported: the item bonuses
//! (item `skillmod`, and the item part of `ReduceTradeskillFail`, `SalvageChance`, `TradeSkillMastery`;
//! the AA and buff parts are read by `bonus_consumers.rs`). The augmentation sealer (Object::HandleAugmentation) belongs
//! to OP_AugmentItem. World containers are supplied by the objects code through
//! [`State::objects`] (the C++ `m_tradeskill_object`).

use std::collections::HashMap;

use eq_db_repos::tables::tradeskill_recipe_entries::TradeskillRecipeEntries;
use eq_rof2::ops::*;

use crate::db::cell;
use crate::inventory::item_link;
use crate::inventory_profile::{INV_WHERE_PERSONAL, INVALID_INDEX, InventoryProfile, invslot};
use crate::item_data::ItemData;
use crate::item_instance::ItemInstance;
use crate::pod;
use crate::quest::Event;
use crate::random::{StdRandom, ZoneRandom};
use crate::rules::Rules;
use crate::{Server, log};

/// string_ids.h
pub mod string_id {
    pub const TRADESKILL_NOCOMBINE: u32 = 334;
    pub const TRADESKILL_FAILED: u32 = 336;
    pub const TRADESKILL_TRIVIAL: u32 = 338;
    pub const TRADESKILL_SUCCEED: u32 = 339;
    pub const TRADESKILL_MISSING_ITEM: u32 = 3455;
    pub const TRADESKILL_MISSING_COMPONENTS: u32 = 3456;
    pub const TRADESKILL_LEARN_RECIPE: u32 = 3457;
    pub const TRADESKILL_COMBINE_LORE: u32 = 6199;
    pub const TRANSFORM_FAILED: u32 = 6326;
    pub const TRANSFORM_COMPLETE: u32 = 6327;
    pub const DETRANSFORM_FAILED: u32 = 6341;
}
use string_id::*;

/// EQ::skills::SkillType values of the tradeskills
pub mod skill {
    pub const MAKE_POISON: usize = 56;
    pub const TINKERING: usize = 57;
    pub const RESEARCH: usize = 58;
    pub const ALCHEMY: usize = 59;
    pub const BAKING: usize = 60;
    pub const TAILORING: usize = 61;
    pub const BLACKSMITHING: usize = 63;
    pub const FLETCHING: usize = 64;
    pub const BREWING: usize = 65;
    pub const JEWELRY_MAKING: usize = 68;
    pub const POTTERY: usize = 69;
    pub const REMOVE_TRAPS: usize = 75;
    /// the "arbitrary non-tradeskill" of the C++ (Skill1HBlunt)
    pub const HIGHEST_SKILL: usize = 77;
}

/// Chat:: colours
const WHITE: u32 = 0;
const LIGHT_BLUE: u32 = 4;
const RED: u32 = 13;
const EMOTE: u32 = 263;
const SKILLS: u32 = 270;

const MIN_LEVEL_ALCHEMY: u8 = 25;
const CLASS_ROGUE: u8 = 9;
const CLASS_SHAMAN: u8 = 10;
const RACE_GNOME: u16 = 12;
const BAG_TYPE_TRANSFORMATION_MOLD: u8 = 55;
const BAG_TYPE_DETRANSFORMATION_MOLD: u8 = 56;
/// EQ::invtype::WORLD_SIZE (the combine container size)
const WORLD_SIZE: u8 = 10;
const BAG_SLOT_COUNT: u8 = 200;

/// A tradeskill object the client has open (the C++ `Client::m_tradeskill_object`): the object id,
/// its combine type (`Object::m_type`) and the entity id of the object, whose `item` is the container
/// instance (`m_inst`, see `Server::world_inst`).
#[derive(Clone, Debug)]
pub struct WorldContainer {
    pub id: u32,
    pub c_type: u8,
    pub entity: u16,
}

/// Tradeskill state on the [`Server`].
#[derive(Default)]
pub struct State {
    /// `m_tradeskill_object` per client id; the objects code sets and clears it.
    pub objects: HashMap<u16, WorldContainer>,
    /// Test hook: when set, the tradeskill rolls draw from this instead of `zone->random`.
    pub rng: Option<Box<dyn ZoneRandom>>,
    /// (character, recipe) -> made count of the writes still queued or just written: the reads of
    /// `char_recipe_list` see them without waiting for the write-behind queue.
    pub made: std::sync::Mutex<HashMap<(u32, u32), u32>>,
}

/// DBTradeskillRecipe_Struct
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Recipe {
    pub recipe_id: u32,
    pub tradeskill: u32,
    pub skill_needed: i32,
    pub trivial: u32,
    pub nofail: bool,
    pub replace_container: bool,
    pub name: String,
    pub must_learn: u32,
    pub quest: bool,
    pub has_learnt: bool,
    pub madecount: u32,
    pub onsuccess: Vec<(u32, u8)>,
    pub onfail: Vec<(u32, u8)>,
    pub salvage: Vec<(u32, u8)>,
}

// ---- the math --------------------------------------------------------------------------------

/// The result of the stage-1 chance of TradeskillExecute.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Chance {
    pub chance: f32,
    /// TRADESKILL_TRIVIAL is sent (the skill is at or above the trivial and the recipe can fail)
    pub trivial_msg: bool,
}

/// The success chance of TradeskillExecute: `user_skill` is GetSkill (clamped by
/// Skills:TradeSkillClamp), `raw_skill` GetRawSkill. The unsigned subtractions wrap like the
/// C++ `uint16 - uint32`.
pub fn success_chance(
    user_skill: u16,
    raw_skill: u16,
    trivial: u32,
    nofail: bool,
    trivial_no_fail: bool,
) -> Chance {
    let user = u32::from(user_skill);
    let mut chance: f32 = if trivial >= 68 {
        // (user_skill - (0.75*trivial)) + 51.5
        ((f64::from(user) - 0.75 * f64::from(trivial)) + 51.5) as f32
    } else {
        // (user_skill - trivial) + 66 as uint32
        user.wrapping_sub(trivial).wrapping_add(66) as f32
    };
    let over_trivial = i32::from(raw_skill as i16) - i32::from(trivial as i16);
    let mut trivial_msg = false;
    if nofail {
        chance = 100.0;
    } else if over_trivial >= 0 {
        chance = 95.0f32 + (user.wrapping_sub(trivial) as f32 / 40.0f32);
        if trivial_no_fail {
            chance = 100.0;
        }
        trivial_msg = true;
    } else {
        chance = chance.clamp(5.0, 95.0);
    }
    Chance {
        chance,
        trivial_msg,
    }
}

/// `over_trivial` of TradeskillExecute (a skill-up is only tried while it is negative).
pub fn over_trivial(raw_skill: u16, trivial: u32) -> i32 {
    i32::from(raw_skill as i16) - i32::from(trivial as i16)
}

/// The skill-up modifier by tradeskill (Rules Character:TradeskillUp*; 2 for anything else).
pub fn skillup_modifier(tradeskill: usize, rules: &Rules) -> f32 {
    let name = match tradeskill {
        skill::FLETCHING => "Character:TradeskillUpFletching",
        skill::ALCHEMY => "Character:TradeskillUpAlchemy",
        skill::JEWELRY_MAKING => "Character:TradeskillUpJewelcrafting",
        skill::POTTERY => "Character:TradeskillUpPottery",
        skill::BAKING => "Character:TradeskillUpBaking",
        skill::BREWING => "Character:TradeskillUpBrewing",
        skill::BLACKSMITHING => "Character:TradeskillUpBlacksmithing",
        skill::RESEARCH => "Character:TradeskillUpResearch",
        skill::MAKE_POISON => "Character:TradeskillUpMakePoison",
        skill::TINKERING => "Character:TradeskillUpTinkering",
        skill::TAILORING => "Character:TradeskillUpTailoring",
        _ => return 2.0,
    };
    rules.r(name)
}

/// The stage-1 skill-up chance of CheckIncreaseTradeskill.
pub fn skillup_stage1(
    bonusstat: i16,
    stat_modifier: i16,
    skillup_modifier: f32,
    success_modifier: u16,
    min_chance_rule: f32,
) -> f32 {
    let min = min_chance_rule.max(2.5f32);
    let c = (i32::from(bonusstat) - i32::from(stat_modifier)) as f32
        / (skillup_modifier * f32::from(success_modifier));
    // std::max(min, c)
    if min < c { c } else { min }
}

/// The stage-2 skill-up chance (only the current unmodified skill matters).
pub fn skillup_stage2(current_raw_skill: u16, min_chance_rule: f32) -> f32 {
    let min = min_chance_rule.max(2.5f32);
    let raw = i32::from(current_raw_skill);
    let c: f32 = if raw < 15 {
        100.0
    } else if raw < 175 {
        ((200 - raw) / 2) as f32
    } else {
        (12.5 - (0.08 * f64::from(raw - 175))) as f32
    };
    if min < c { c } else { min }
}

/// The two rolls of CheckIncreaseTradeskill (after CanIncreaseTradeskill): true = a skill-up.
/// Stage 2 is rolled even when stage 1 failed (its chance is then 0), as in the C++.
pub fn roll_skillup(
    rng: &mut dyn ZoneRandom,
    current_raw_skill: u16,
    stage1: f32,
    min_chance_rule: f32,
) -> bool {
    let mut stage2 = 0.0f32;
    if f64::from(stage1) > rng.real(0.0, 99.0) {
        stage2 = skillup_stage2(current_raw_skill, min_chance_rule);
    }
    f64::from(stage2) > rng.real(0.0, 99.0)
}

/// Client::CanIncreaseTradeskill: `raw` is m_pp.skills, `maxskill` MaxSkill(tradeskill) and
/// `aa_level` the TradeSkillMastery bonus.
pub fn can_increase_tradeskill(
    raw: &[u32],
    tradeskill: usize,
    maxskill: u16,
    aa_level: u8,
) -> bool {
    let rawskill = raw.get(tradeskill).copied().unwrap_or(0);
    if rawskill >= u32::from(maxskill) {
        return false;
    }
    let over = |s: usize| u8::from(raw.get(s).copied().unwrap_or(0) > 200);
    let skill_total = over(skill::BAKING)
        + over(skill::BLACKSMITHING)
        + over(skill::BREWING)
        + over(skill::FLETCHING)
        + over(skill::JEWELRY_MAKING)
        + over(skill::POTTERY)
        + over(skill::TAILORING);
    match tradeskill {
        skill::BAKING
        | skill::BLACKSMITHING
        | skill::BREWING
        | skill::FLETCHING
        | skill::JEWELRY_MAKING
        | skill::POTTERY
        | skill::TAILORING => {
            if aa_level == 6 {
                return true; // maxed AA
            }
            if skill_total == 0 {
                return true; // first tradeskill freebie
            }
            if skill_total == aa_level + 1 && rawskill > 200 {
                return true; // one of the tradeskills already allowed over 200
            }
            if skill_total > aa_level && rawskill >= 200 {
                return false; // one or more tradeskills already at or beyond the limit
            }
            true
        }
        _ => true,
    }
}

/// Client::MaxSkill / SkillCaps::GetSkillCap: the cap at `level`, the level clamped to the highest
/// level the class has an entry for.
pub fn max_skill<S: std::hash::BuildHasher>(
    caps: &HashMap<(u8, u8, u8), u16, S>,
    class: u8,
    skill_id: usize,
    level: u8,
) -> u16 {
    if !(1..=16).contains(&class) || skill_id > skill::HIGHEST_SKILL + 1 {
        return 0;
    }
    let s = skill_id as u8;
    let max_level = caps
        .keys()
        .filter(|k| k.0 == class && k.2 == s)
        .map(|k| k.1)
        .max()
        .unwrap_or(0);
    // SkillCaps::GetSkillCapMaxLevel holds the table's last level to skill_cap_max_level
    let max_level = max_level.min(crate::combat_data::SKILL_CAP_MAX_LEVEL);
    caps.get(&(class, level.min(max_level), s))
        .copied()
        .unwrap_or(0)
}

/// Object::HandleCombine's per-skill class/race gates: the message when the combine is refused.
pub fn skill_gate(
    tradeskill: usize,
    has_class: &dyn Fn(u8) -> bool,
    race: u16,
    level: u8,
) -> Option<String> {
    match tradeskill {
        skill::ALCHEMY => {
            if !has_class(CLASS_SHAMAN) {
                Some("This tradeskill can only be performed by a shaman.".into())
            } else if level < MIN_LEVEL_ALCHEMY {
                Some(format!(
                    "You cannot perform alchemy until you reach level {MIN_LEVEL_ALCHEMY}."
                ))
            } else {
                None
            }
        }
        skill::TINKERING if race != RACE_GNOME => Some("Only gnomes can tinker.".into()),
        skill::MAKE_POISON if !has_class(CLASS_ROGUE) => {
            Some("Only rogues can mix poisons.".into())
        }
        _ => None,
    }
}

/// The race `Object::HandleCombine` checks the tinkering gate with: `user_pp.race`, the base race (an illusion
/// does not count; `HandleAutoCombine` reads `GetRace()`, which does).
fn combine_race(c: &crate::client::Client) -> u16 {
    c.pp.race as u16
}

/// ItemInstance::CanTransform
pub fn can_transform(to_try: &ItemData, container: &ItemData, allow_all: bool) -> bool {
    let charm = String::from_utf8_lossy(&pod::cstr(&container.CharmFile)).to_lowercase();
    if to_try.ItemType == 27 || charm.is_empty() {
        return false;
    }
    if allow_all
        && !charm.starts_with("itemtransfigshield")
        && !charm.starts_with("itemtransfigbow")
        && matches!(to_try.ItemType, 0..=4 | 35 | 45)
    {
        return true;
    }
    let t = to_try.ItemType;
    let one = match charm.as_str() {
        "itemtransfig1hp" => Some(2),
        "itemtransfig1hs" => Some(0),
        "itemtransfig2hb" => Some(4),
        "itemtransfig2hp" => Some(35),
        "itemtransfig2hs" => Some(1),
        "itemtransfigblunt" => Some(3),
        "itemtransfig1hb" => Some(3),
        "itemtransfigbow" => Some(5),
        "itemtransfighth" => Some(45),
        "itemtransfigshield" => Some(8),
        "itemtransfigslashing" => Some(0),
        _ => None,
    };
    if one == Some(t) {
        return true;
    }
    let two = match charm.as_str() {
        "itemtransfigblunt" => Some(4),
        "itemtransfigslashing" => Some(1),
        _ => None,
    };
    two == Some(t)
}

// ---- helpers ---------------------------------------------------------------------------------

fn num(c: Option<String>) -> i64 {
    c.and_then(|s| s.trim().parse::<i64>().ok()).unwrap_or(0)
}

/// m_pp.skills[skill] (0 past the end); the array is copied because the profile is packed
fn skill_of(c: &crate::client::Client, skill: usize) -> u32 {
    let skills = c.pp.skills;
    skills.get(skill).copied().unwrap_or(0)
}

fn rd32(d: &[u8], at: usize) -> u32 {
    u32::from_le_bytes([d[at], d[at + 1], d[at + 2], d[at + 3]])
}

fn auto_combine_reply(
    object_type: u32,
    some_id: u32,
    unknown1: u32,
    recipe_id: u32,
    code: u32,
) -> Vec<u8> {
    let mut b = Vec::with_capacity(20);
    for v in [object_type, some_id, unknown1, recipe_id, code] {
        b.extend(v.to_le_bytes());
    }
    b
}

impl Server {
    fn ts_real(&mut self, lo: f64, hi: f64) -> f64 {
        if let Some(r) = self.tradeskills.rng.as_mut() {
            return r.real(lo, hi);
        }
        if let Some(z) = self.zone.as_mut() {
            return z.spawns.random.real(lo, hi);
        }
        StdRandom::default().real(lo, hi)
    }

    fn ts_int(&mut self, lo: i32, hi: i32) -> i32 {
        if let Some(r) = self.tradeskills.rng.as_mut() {
            return r.int(lo, hi);
        }
        if let Some(z) = self.zone.as_mut() {
            return z.spawns.random.int(lo, hi);
        }
        StdRandom::default().int(lo, hi)
    }

    fn ts_reply(&mut self, id: u16) {
        if let Some(c) = self.cl(id) {
            c.queue(OP_TradeSkillCombine, vec![]);
        }
    }

    /// Client::SetSkill: the value, SaveCharacterSkill and OP_SkillUpdate.
    pub async fn set_skill(&mut self, id: u16, skill_id: usize, value: u16) {
        if skill_id > self.highest_skill() {
            return;
        }
        let Some(c) = self.cl(id) else { return };
        c.pp.skills[skill_id] = u32::from(value);
        let cid = c.character_id;
        let mut b = (skill_id as u32).to_le_bytes().to_vec();
        b.extend(u32::from(value).to_le_bytes());
        c.queue(OP_SkillUpdate, b);
        let sql = format!(
            "REPLACE INTO `{}` (id, skill_id, value) VALUES ({cid}, {skill_id}, {value})",
            self.db.t("character_skills")
        );
        self.queue_sql(cid, sql).await;
    }

    /// ZoneDatabase::UpdateRecipeMadecount
    pub async fn update_recipe_madecount(&self, recipe_id: u32, char_id: u32, made: u32) {
        let sql = format!(
            "INSERT INTO `{}` SET recipe_id = {recipe_id}, char_id = {char_id}, madecount = {made} ON DUPLICATE KEY UPDATE madecount = {made};",
            self.db.t("char_recipe_list")
        );
        self.tradeskills
            .made
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert((char_id, recipe_id), made);
        self.queue_sql(char_id, sql).await;
    }

    /// A write nobody reads back, queued behind the character's earlier saves.
    pub(crate) async fn queue_sql(&self, cid: u32, sql: String) {
        self.writer
            .submit(cid, move |db| {
                let sql = sql.clone();
                async move {
                    db.raw(&sql).await;
                }
            })
            .await;
    }

    /// ZoneDatabase::GetTradeRecipe(container, c_type, some_id, ...): the recipe the container's
    /// contents make. Err(true) = an augmented component (the caller says so), Err(false) = none.
    pub async fn get_trade_recipe_for(
        &mut self,
        id: u16,
        container: &ItemInstance,
        c_type: u8,
        some_id: u32,
    ) -> Result<Recipe, bool> {
        let t_tre = self.db.t("tradeskill_recipe_entries");
        let t_tr = self.db.t("tradeskill_recipe");
        let containers = if some_id == 0 {
            format!("= {c_type}")
        } else {
            format!("IN ({c_type}, {some_id})")
        };
        let mut ids: Vec<String> = vec![];
        let (mut count, mut sum) = (0u32, 0u32);
        for slot in 0..BAG_SLOT_COUNT {
            let Some(inst) = container.get(slot) else {
                continue;
            };
            if inst.is_augmented() {
                return Err(true);
            }
            ids.push(inst.id().to_string());
            sum = sum.wrapping_add(inst.id());
            count += 1;
        }
        if count == 0 {
            return Err(false);
        }
        let mut buf2 = ids.join(", ");
        let query = format!(
            "SELECT tre.recipe_id FROM {t_tre} AS tre \
             INNER JOIN {t_tr} AS tr ON (tre.recipe_id = tr.id) \
             WHERE tr.enabled AND ((tre.item_id IN ({buf2}) AND tre.componentcount > 0) \
             OR (tre.item_id {containers} AND tre.iscontainer = 1))\
             GROUP BY tre.recipe_id HAVING SUM(tre.componentcount) = {count} \
             AND SUM(tre.item_id * tre.componentcount) = {sum}"
        );
        let Some(mut results) = self.db.raw_ok(&query).await else {
            return Err(false);
        };
        if results.len() > 1 {
            // multiple recipes, partial match: an extra query to get it exact
            let mut list = vec![];
            for (index, row) in results.iter().enumerate() {
                list.push(num(cell(row, 0)).to_string());
                if index == 214 {
                    log!(
                        Error,
                        "Warning: Too many matches. Unable to search all recipe entries. Searched [{}] of [{}] possible entries",
                        index + 1,
                        results.len()
                    );
                    break;
                }
            }
            buf2 = list.join(", ");
            let query = format!(
                "SELECT tre.recipe_id FROM {t_tre} AS tre \
                 WHERE tre.recipe_id IN ({buf2}) GROUP BY tre.recipe_id HAVING sum(tre.componentcount) = {count} \
                 AND sum(tre.item_id * tre.componentcount) = {sum}"
            );
            let Some(r) = self.db.raw_ok(&query).await else {
                return Err(false);
            };
            results = r;
        }
        if results.is_empty() {
            return Err(false);
        }
        if results.len() > 1 {
            // the recipe is not unique: compare the container we are using
            let container_item_id = if some_id != 0 {
                some_id
            } else if c_type != 0 {
                u32::from(c_type)
            } else {
                return Err(false);
            };
            let query = format!(
                "SELECT tre.recipe_id FROM {t_tre} AS tre WHERE tre.recipe_id IN ({buf2}) AND tre.item_id = {container_item_id}"
            );
            let Some(r) = self.db.raw_ok(&query).await else {
                return Err(false);
            };
            results = r;
            if results.is_empty() {
                log!(Error, "Combine error: Incorrect container is being used!");
                return Err(false);
            }
            if results.len() > 1 {
                log!(
                    Error,
                    "Combine error: Recipe is not unique! [{}] matches found for container [{container_item_id}]. Continuing with first recipe match",
                    results.len()
                );
            }
        }
        let recipe_id = num(cell(&results[0], 0)) as u32;
        // verify that ALL of the components are there, not just part (experimentation)
        let query = format!(
            "SELECT item_id, componentcount FROM {t_tre} WHERE componentcount > 0 AND recipe_id = {recipe_id}"
        );
        let comps = self.db.raw_ok(&query).await;
        let Some(comps) = comps.filter(|c| !c.is_empty()) else {
            return self
                .get_trade_recipe_by_id(id, recipe_id, c_type, some_id)
                .await;
        };
        for row in &comps {
            let mut component_count = 0i64;
            for slot in 0..WORLD_SIZE {
                let Some(inst) = container.get(slot) else {
                    continue;
                };
                if inst.is_augmented() {
                    return Err(true);
                }
                if i64::from(inst.id()) == num(cell(row, 0)) {
                    component_count += 1;
                }
            }
            if component_count != num(cell(row, 1)) {
                return Err(false);
            }
        }
        self.get_trade_recipe_by_id(id, recipe_id, c_type, some_id)
            .await
    }

    /// ZoneDatabase::GetTradeRecipe(recipe_id, c_type, some_id, client, spec)
    pub async fn get_trade_recipe_by_id(
        &mut self,
        id: u16,
        recipe_id: u32,
        c_type: u8,
        some_id: u32,
    ) -> Result<Recipe, bool> {
        let Some(char_id) = self.cl(id).map(|c| c.character_id) else {
            return Err(false);
        };
        let t_tre = self.db.t("tradeskill_recipe_entries");
        let t_tr = self.db.t("tradeskill_recipe");
        let filter = if some_id == 0 {
            format!("= {c_type}")
        } else {
            format!("IN ({c_type}, {some_id})")
        };
        let query = format!(
            "SELECT {t_tr}.id, {t_tr}.tradeskill, {t_tr}.skillneeded, {t_tr}.trivial, {t_tr}.nofail, \
             {t_tr}.replace_container, {t_tr}.name, {t_tr}.must_learn, {t_tr}.quest \
             FROM {t_tr} INNER JOIN {t_tre} ON {t_tr}.id = {t_tre}.recipe_id \
             WHERE {t_tr}.id = {recipe_id} AND {t_tre}.item_id {filter} AND {t_tr}.enabled \
             GROUP BY {t_tr}.id"
        );
        let Some(rows) = self.db.raw_ok(&query).await else {
            return Err(false);
        };
        let Some(row) = rows.first() else {
            return Err(false);
        };
        let mut spec = Recipe {
            tradeskill: num(cell(row, 1)) as u32,
            skill_needed: num(cell(row, 2)) as i32,
            trivial: num(cell(row, 3)) as u32,
            nofail: num(cell(row, 4)) != 0,
            replace_container: num(cell(row, 5)) != 0,
            name: cell(row, 6).unwrap_or_default(),
            must_learn: num(cell(row, 7)) as u32,
            quest: num(cell(row, 8)) != 0,
            recipe_id,
            ..Default::default()
        };
        let q = format!(
            "SELECT recipe_id, madecount FROM {} WHERE char_id = {char_id} AND recipe_id = {recipe_id}",
            self.db.t("char_recipe_list")
        );
        let Some(learnt) = self.db.raw_ok(&q).await else {
            return Err(false);
        };
        if let Some(r) = learnt.first()
            && num(cell(r, 0)) != 0
        {
            spec.has_learnt = true;
            spec.madecount = num(cell(r, 1)) as u32;
        }
        if let Some(&m) = self
            .tradeskills
            .made
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(&(char_id, recipe_id))
        {
            spec.has_learnt = true;
            spec.madecount = m;
        }
        let pull = |db: &crate::db::Db, col: &'static str| {
            let q = format!(
                "SELECT item_id, {col} FROM {t_tre} WHERE {col} > 0 AND recipe_id = {recipe_id}"
            );
            let db = db.clone();
            async move {
                db.raw_ok(&q).await.map(|rows| {
                    rows.iter()
                        .map(|r| (num(cell(r, 0)) as u32, num(cell(r, 1)) as u8))
                        .collect::<Vec<_>>()
                })
            }
        };
        let Some(on_success) = pull(&self.db, "successcount").await else {
            return Err(false);
        };
        if on_success.is_empty() && !spec.quest {
            log!(Error, "Error in success: no success items returned");
            return Err(false);
        }
        spec.onsuccess = on_success;
        // a list that could not be read is not an empty one: the combine would consume the
        // components and give back nothing
        let Some(on_fail) = pull(&self.db, "failcount").await else {
            return Err(false);
        };
        spec.onfail = on_fail;
        if spec.nofail {
            return Ok(spec);
        }
        let Some(salvage) = pull(&self.db, "salvagecount").await else {
            return Err(false);
        };
        spec.salvage = salvage;
        Ok(spec)
    }

    /// Client::CheckTradeskillLoreConflict: true (and the message sent) when a result the recipe
    /// hands out is a lore item the character already has.
    pub async fn check_tradeskill_lore_conflict(&mut self, id: u16, recipe_id: u32) -> bool {
        let mut entries: Vec<TradeskillRecipeEntries> = {
            let Ok(mut conn) = self.db.conn().await else {
                return false;
            };
            crate::db::ok(
                self.db
                    .repo::<TradeskillRecipeEntries>()
                    .get_where(
                        &mut conn,
                        &format!("recipe_id = {recipe_id} ORDER BY componentcount DESC"),
                    )
                    .await,
                "GetTradeskillRecipeEntries",
            )
        };
        if entries.is_empty() {
            return false;
        }
        let ids: Vec<u32> = entries
            .iter()
            .filter(|e| e.item_id > 0)
            .map(|e| e.item_id as u32)
            .collect();
        self.load_items(ids).await;
        for i in 0..entries.len() {
            if entries[i].item_id == 0 {
                continue;
            }
            let tre_inst = self.get_item(entries[i].item_id as u32);
            for j in 0..entries.len() {
                let fi_is_valid =
                    entries[j].item_id != 0 && tre_inst.as_ref().is_some_and(|t| t.LoreGroup != 0);
                if !fi_is_valid {
                    continue;
                }
                let upd = self.get_item(entries[j].item_id as u32);
                let Some(upd) = upd.filter(|u| u.LoreGroup != 0) else {
                    continue;
                };
                let tre_lg = tre_inst.as_ref().map_or(0, |t| t.LoreGroup);
                let unique_lore_group_match = tre_lg > 0 && tre_lg == upd.LoreGroup;
                let component_count_is_valid =
                    entries[j].componentcount == 0 && entries[i].componentcount > 0;
                // a component that returns an item of its own lore group is no conflict
                if (entries[j].item_id == entries[i].item_id || unique_lore_group_match)
                    && component_count_is_valid
                {
                    entries[j].item_id = 0;
                }
            }
            if let Some(t) = tre_inst {
                if t.LoreGroup == 0 || entries[i].componentcount > 0 || entries[i].iscontainer != 0
                {
                    continue;
                }
                let conflict = self
                    .cl(id)
                    .is_some_and(|c| crate::inventory::check_lore_conflict(&c.items.inv, &t));
                if conflict {
                    let link = item_link(Some(&t));
                    if let Some(c) = self.cl(id) {
                        c.message_string_args(RED, TRADESKILL_COMBINE_LORE, &[link.as_bytes()]);
                    }
                    return true;
                }
            }
        }
        false
    }

    /// Client::CheckIncreaseTradeskill
    async fn check_increase_tradeskill(
        &mut self,
        id: u16,
        bonusstat: i16,
        stat_modifier: i16,
        skillup_mod: f32,
        success_modifier: u16,
        tradeskill: usize,
    ) {
        let Some(c) = self.cl(id) else { return };
        let raw_now = skill_of(c, tradeskill) as u16;
        let (class, mask, level, skills) = (c.class_, c.class_mask, c.level, c.pp.skills);
        let maxskill = if mask == 0 || mask == crate::hooks::class_mask_bit(class) {
            max_skill(&self.combat_data.caps, class, tradeskill, level)
        } else {
            (1u8..=16)
                .filter(|k| mask & (1u32 << k) != 0)
                .map(|k| max_skill(&self.combat_data.caps, k, tradeskill, level))
                .max()
                .unwrap_or_default()
        };
        // TradeSkillMastery: the AA's and the buffs' (the item bonus is not computed); a uint8 sum
        let mastery = self.bonus_max(id, 263) as u8;
        if !can_increase_tradeskill(&skills, tradeskill, maxskill, mastery) {
            return;
        }
        let min = self.rules.r("Character:TradeskillUpMinChance");
        let stage1 = skillup_stage1(bonusstat, stat_modifier, skillup_mod, success_modifier, min);
        // the two rolls, in the C++ order
        let mut stage2 = 0.0f32;
        if f64::from(stage1) > self.ts_real(0.0, 99.0) {
            stage2 = skillup_stage2(raw_now, min);
        }
        if f64::from(stage2) > self.ts_real(0.0, 99.0) {
            self.set_skill(id, tradeskill, raw_now + 1).await;
            let value = raw_now + 1;
            // EVENT_SKILL_UP: "skill, new value, maximum, is a tradeskill (1)"
            self.quest_event_player(
                crate::quest::Event::SkillUp,
                id,
                &format!("{tradeskill} {value} {maxskill} 1"),
            );
            let u = crate::titles::TitleUnlock::Skill {
                skill: tradeskill,
                value: i32::from(value),
            };
            self.notify_new_title(id, u).await;
        }
    }

    /// EntityList::MessageGroup(sender, true, Chat::Skills, ..): the other clients of the sender's group, and
    /// a client standing at exactly the sender's spot (distance 0)
    pub(crate) fn message_group(&mut self, id: u16, msg: &str) {
        self.message_group_type(id, SKILLS, msg);
    }

    /// EntityList::MessageGroup(sender, true, type, ..) with the chat type
    pub(crate) fn message_group_type(&mut self, id: u16, ty: u32, msg: &str) {
        let Some(name) = self
            .entity
            .clients
            .get(&id)
            .map(|c| String::from_utf8_lossy(&c.name).to_string())
        else {
            return;
        };
        // Fixed vs C++: an ungrouped sender's message does not go to every other ungrouped client (both
        // GetGroup() are null, so upstream's comparison matches)
        let mut members: Vec<u16> = self
            .groups
            .get_group_by_client_name(&name)
            .map(|g| {
                g.members
                    .iter()
                    .filter_map(|m| self.entity.by_name(m.name.as_bytes()))
                    .collect()
            })
            .unwrap_or_default();
        if let Some(at) = self.entity.clients.get(&id).map(|c| c.position) {
            members.extend(
                self.entity
                    .clients
                    .values()
                    .filter(|c| c.position[..3] == at[..3] && !members.contains(&c.id))
                    .map(|c| c.id)
                    .collect::<Vec<_>>(),
            );
        }
        for m in members.into_iter().filter(|&m| m != id) {
            if let Some(c) = self.entity.clients.get_mut(&m) {
                c.message(ty, msg);
            }
        }
    }

    /// Client::TradeskillExecute: true on success.
    pub async fn tradeskill_execute(&mut self, id: u16, spec: &Recipe) -> bool {
        let ts = spec.tradeskill as usize;
        let clamp = self.rules.i("Skills:TradeSkillClamp");
        let trivial_no_fail = self.rules.b("Skills:TrivialTradeskillCombinesNoFail");
        let skillup_mod = skillup_modifier(ts, &self.rules);
        let rules = self.rules.clone();
        let Some(c) = self.cl(id) else { return false };
        // GetRawSkill tells whether the recipe is trivial; GetSkill, with the skill modifier of the worn items
        // (a trophy), gives the chance
        let raw = skill_of(c, ts) as u16;
        let mut user_skill = crate::bonuses::ItemBonuses::calc(c, &rules)
            .modded_skill(ts, u32::from(raw))
            .min(u32::from(u16::MAX)) as u16;
        if clamp != 0 && i32::from(user_skill) > clamp {
            user_skill = clamp as u16;
        }
        let [str_, _sta, dex, _agi, int, wis, _cha] = c.vitals.stats;
        let (mut thirdstat, mut stat_modifier) = (0i16, 15i16);
        if ts == skill::FLETCHING || ts == skill::MAKE_POISON {
            thirdstat = dex as i16;
            stat_modifier = 0;
        } else if ts == skill::BLACKSMITHING {
            thirdstat = str_ as i16;
            stat_modifier = 0;
        }
        let higher_from_int_wis = (int as i16).max(wis as i16);
        let bonusstat = higher_from_int_wis.max(thirdstat);
        let gm = c.get_gm();
        let ch = success_chance(user_skill, raw, spec.trivial, spec.nofail, trivial_no_fail);
        if ch.trivial_msg
            && let Some(c) = self.cl(id)
        {
            c.message_string(EMOTE, TRADESKILL_TRIVIAL);
        }
        let over = over_trivial(raw, spec.trivial);
        let chance = self.mod_value("GetTradeskillChance", &[id], |s| {
            use eq_quest_lua::ModVal::Num;
            vec![
                ("self", s.mod_mob(id)),
                ("chance", Num(ch.chance.into())),
                ("recipe_id", Num(spec.recipe_id.into())),
                ("tradeskill", Num(spec.tradeskill.into())),
                ("trivial", Num(spec.trivial.into())),
            ]
        });
        let chance = chance.map_or(ch.chance, |v| v as f32);
        let res = self.ts_real(0.0, 99.0) as f32;
        // aa_chance: ReduceTradeskillFail of the skill (AA and buffs; the item bonus is not computed)
        let mut ok = ts == skill::REMOVE_TRAPS || gm || chance > res;
        if !ok {
            let aa_chance = self.bonus_sum_limit(id, 268, Some(ts as i32));
            ok = self.ts_int(0, 99) < aa_chance;
        }
        if ok {
            if gm && let Some(c) = self.cl(id) {
                c.message(
                    WHITE,
                    "Your GM flag gives you a 100% chance to succeed in combining this tradeskill.",
                );
            }
            if over < 0 {
                self.check_increase_tradeskill(id, bonusstat, stat_modifier, skillup_mod, 1, ts)
                    .await;
            }
            if let Some(c) = self.cl(id) {
                c.message_string_args(LIGHT_BLUE, TRADESKILL_SUCCEED, &[spec.name.as_bytes()]);
            }
            if !spec.quest {
                for &(item_id, qty) in &spec.onsuccess {
                    self.load_items(vec![item_id]).await;
                    if self.get_item(item_id).is_some() {
                        self.check_item_discoverability(id, item_id).await;
                        self.summon_item(
                            id,
                            item_id,
                            i16::from(qty),
                            [0; 6],
                            false,
                            invslot::slotCursor as u16,
                            (0, 0, 0),
                        )
                        .await;
                        if let (Some(c), Some(item)) =
                            (self.entity.clients.get(&id), self.get_item(item_id))
                        {
                            let msg = format!(
                                "{} has successfully fashioned {}!",
                                String::from_utf8_lossy(&c.name),
                                String::from_utf8_lossy(&pod::cstr(&item.Name))
                            );
                            self.message_group(id, &msg);
                        }
                    } else {
                        log!(
                            Tradeskills,
                            "Failure (null item pointer [id: {item_id}, qty: {qty}]) :: recipe_id:{} tskillid:{} trivial:{} chance:{:4.2}",
                            spec.recipe_id,
                            spec.tradeskill,
                            spec.trivial,
                            ch.chance
                        );
                    }
                    // a task step that asks for this item to be made
                    self.update_tasks_for_item(
                        id,
                        crate::tasks::TaskActivityType::TradeSkill,
                        item_id,
                        i32::from(qty),
                    )
                    .await;
                }
            }
            return true;
        }
        if over < 0 {
            self.check_increase_tradeskill(id, bonusstat, stat_modifier, skillup_mod, 2, ts)
                .await;
        }
        if let Some(c) = self.cl(id) {
            c.message_string(EMOTE, TRADESKILL_FAILED);
        }
        if let Some(c) = self.entity.clients.get(&id) {
            let his = match c.pp.gender {
                0 => "his",
                1 => "her",
                _ => "its",
            };
            let msg = format!(
                "{} was unsuccessful in {his} tradeskill attempt.",
                String::from_utf8_lossy(&c.name)
            );
            self.message_group(id, &msg);
        }
        for &(item_id, qty) in &spec.onfail {
            self.summon_item(
                id,
                item_id,
                i16::from(qty),
                [0; 6],
                false,
                invslot::slotCursor as u16,
                (0, 0, 0),
            )
            .await;
        }
        // salvage: every salvage item rolls once per count (SalvageChance: the AA's and the buffs')
        let salvage = self.bonus_sum_limit(id, 331, None);
        if salvage != 0 && spec.tradeskill != 75 && !spec.quest {
            for &(item_id, count) in &spec.salvage {
                for _ in 0..count {
                    if self.ts_int(0, 99) < salvage {
                        self.summon_item(
                            id,
                            item_id,
                            1,
                            [0; 6],
                            false,
                            invslot::slotCursor as u16,
                            (0, 0, 0),
                        )
                        .await;
                    }
                }
            }
        }
        false
    }

    /// Handle_OP_TradeSkillCombine
    pub async fn handle_trade_skill_combine(&mut self, id: u16, d: &[u8]) {
        if d.len() != 4 {
            log!(
                Error,
                "Invalid size for NewCombine_Struct: Expected: [4], Got: [{}]",
                d.len()
            );
            return;
        }
        let slot = i16::from_le_bytes([d[0], d[1]]);
        // one transaction: what is used up goes only with what is made
        let cid = self.cl(id).map_or(0, |c| c.character_id);
        self.hold_pay(cid);
        self.handle_combine(id, slot).await;
        self.commit_pay(cid).await;
    }

    /// Delete the item at bag index `i` of the container at `slot` from the inventory.
    pub(crate) async fn delete_container_items(&mut self, id: u16, slot: i16, idx: &[u8]) {
        for &i in idx {
            self.delete_item_in_inventory(
                id,
                InventoryProfile::calc_slot_id2(slot, i),
                0,
                true,
                true,
            )
            .await;
        }
    }

    pub(crate) async fn clear_world_container(&mut self, id: u16, obj_id: u32) {
        if let Some(i) = self.world_inst_mut(id) {
            i.clear();
        }
        if let Some(c) = self.cl(id) {
            // OP_ClearObject: Clear = 1
            c.queue(OP_ClearObject, vec![1, 0, 0, 0, 0, 0, 0, 0]);
        }
        // DeleteWorldContainer
        let zone_id = self.zone.as_ref().map_or(0, |z| z.zone_id);
        let sql = format!(
            "DELETE FROM {} WHERE parentid = {obj_id} AND zoneid = {zone_id}",
            self.db.t("object_contents")
        );
        let cid = self.cl(id).map_or(0, |c| c.character_id);
        self.save_in_transaction(cid, vec![crate::inventory::InvOp::Sql(sql)])
            .await;
    }

    /// Object::HandleCombine
    pub async fn handle_combine(&mut self, id: u16, container_slot: i16) {
        let worldo = self.tradeskills.objects.get(&id).cloned();
        let mut c_type: u8 = 0xE8;
        let mut some_id: u32 = 0;
        let mut worldcontainer = false;
        let inst: Option<ItemInstance>;
        if container_slot == invslot::SLOT_TRADESKILL_EXPERIMENT_COMBINE {
            let Some(w) = worldo.as_ref() else {
                if let Some(c) = self.cl(id) {
                    c.message(
                        RED,
                        "Error: Server is not aware of the tradeskill container you are attempting to use",
                    );
                }
                self.ts_reply(id);
                return;
            };
            c_type = w.c_type;
            inst = self.world_inst(id).cloned();
            worldcontainer = true;
            if let Some(i) = &inst {
                some_id = i.id();
            }
        } else {
            let Some(c) = self.cl(id) else { return };
            inst = c.items.inv.get(container_slot).cloned();
            if let Some(i) = &inst
                && i.is_class_bag()
            {
                c_type = i.item.BagType;
                some_id = i.id();
            }
        }
        let Some(container) = inst.filter(|i| i.is_class_bag()) else {
            if let Some(c) = self.cl(id) {
                c.message(
                    RED,
                    "Error: Server does not recognize specified tradeskill container",
                );
            }
            self.ts_reply(id);
            return;
        };

        if container.item.BagType == BAG_TYPE_TRANSFORMATION_MOLD {
            let inner = container.get(0).cloned();
            let allow_all = self.rules.b("Inventory:AllowAnyWeaponTransformation");
            match inner {
                Some(inner) if can_transform(&inner.item, &container.item, allow_all) => {
                    // the C++ reads `inner` after DeleteItemInInventory freed it: a copy is kept
                    self.delete_container_items(id, container_slot, &[0]).await;
                    self.clear_container(id, container_slot, worldcontainer);
                    let idfile = pod::cstr(&container.item.IDFile);
                    let idfile_num = String::from_utf8_lossy(idfile.get(2..).unwrap_or(&[]))
                        .trim()
                        .parse::<i32>()
                        .unwrap_or(0) as u32;
                    let augs = inner.augment_ids();
                    self.summon_item(
                        id,
                        inner.id(),
                        inner.charges,
                        augs,
                        inner.attuned,
                        invslot::slotCursor as u16,
                        (container.item.Icon, idfile_num, 0),
                    )
                    .await;
                    let name = pod::cstr(&inner.item.Name);
                    if let Some(c) = self.cl(id) {
                        c.message_string_args(LIGHT_BLUE, TRANSFORM_COMPLETE, &[&name]);
                    }
                    if self.rules.b("Inventory:DeleteTransformationMold") {
                        self.delete_item_in_inventory(id, container_slot, 0, true, true)
                            .await;
                    }
                }
                Some(inner) => {
                    let name = pod::cstr(&inner.item.Name);
                    if let Some(c) = self.cl(id) {
                        c.message_string_args(LIGHT_BLUE, TRANSFORM_FAILED, &[&name]);
                    }
                }
                None => {}
            }
            // (the C++ logs inner->GetItem()->ID here even for an empty mold: a null dereference)
            self.ts_reply(id);
            return;
        }
        if container.item.BagType == BAG_TYPE_DETRANSFORMATION_MOLD {
            match container.get(0).cloned() {
                Some(inner) if inner.ornament_icon != 0 => {
                    self.delete_container_items(id, container_slot, &[0]).await;
                    self.clear_container(id, container_slot, worldcontainer);
                    let augs = inner.augment_ids();
                    self.summon_item(
                        id,
                        inner.id(),
                        inner.charges,
                        augs,
                        inner.attuned,
                        invslot::slotCursor as u16,
                        (0, 0, 0),
                    )
                    .await;
                    let name = pod::cstr(&inner.item.Name);
                    if let Some(c) = self.cl(id) {
                        c.message_string_args(LIGHT_BLUE, TRANSFORM_COMPLETE, &[&name]);
                    }
                }
                Some(inner) => {
                    let name = pod::cstr(&inner.item.Name);
                    if let Some(c) = self.cl(id) {
                        c.message_string_args(LIGHT_BLUE, DETRANSFORM_FAILED, &[&name]);
                    }
                }
                None => {}
            }
            self.ts_reply(id);
            return;
        }

        // EVENT_COMBINE: a script that returns 1 stops the combine
        if self.quest_event_player(Event::Combine, id, &container_slot.to_string()) == 1 {
            self.ts_reply(id);
            return;
        }
        let spec = match self
            .get_trade_recipe_for(id, &container, c_type, some_id)
            .await
        {
            Ok(s) => s,
            Err(is_augmented) => {
                if let Some(c) = self.cl(id) {
                    if !is_augmented {
                        c.message_string(EMOTE, TRADESKILL_NOCOMBINE);
                    } else {
                        c.message(
                            EMOTE,
                            "You must remove augments from all component items before you can attempt this combine.",
                        );
                    }
                }
                self.ts_reply(id);
                return;
            }
        };
        // must_learn: bit 1 (0x01) can't be experimented, bit 2 (0x02) experiment but not
        // auto-combine until learnt, bit 5 (0x10) no learn message, bit 6 (0x20) unlisted
        if (spec.must_learn & 0xF) == 1 && !spec.has_learnt {
            if let Some(c) = self.cl(id) {
                c.message(LIGHT_BLUE, "You need to learn how to combine these first.");
            }
            self.ts_reply(id);
            return;
        }
        let skill_now = self
            .entity
            .clients
            .get(&id)
            .map_or(0, |c| c.skill_value(spec.tradeskill as usize, &self.rules));
        let Some(c) = self.cl(id) else { return };
        if spec.skill_needed > 0 && (skill_now as i64) < i64::from(spec.skill_needed) {
            c.message(LIGHT_BLUE, "You are not skilled enough.");
            self.ts_reply(id);
            return;
        }
        if let Some(m) = skill_gate(
            spec.tradeskill as usize,
            &|k| c.has_class(k),
            combine_race(c),
            c.level,
        ) {
            c.message(RED, &m);
            self.ts_reply(id);
            return;
        }
        if self
            .check_tradeskill_lore_conflict(id, spec.recipe_id)
            .await
        {
            self.ts_reply(id);
            return;
        }
        // EVENT_COMBINE_VALIDATE ("check_zone <zone id>"): any non-zero return refuses the combine
        let zone_id = self.zone.as_ref().map_or(0, |z| z.zone_id);
        if self.quest_event_player_ex(
            Event::CombineValidate,
            id,
            &format!("check_zone {zone_id}"),
            spec.recipe_id,
            None,
            None,
        ) != 0
        {
            if let Some(c) = self.cl(id) {
                c.message(
                    EMOTE,
                    "You cannot make this combine because the location requirement has not been met.",
                );
            }
            self.ts_reply(id);
            return;
        }
        self.ts_reply(id);

        // clean out the container
        if worldcontainer {
            let obj_id = worldo.as_ref().map_or(0, |w| w.id);
            self.clear_world_container(id, obj_id).await;
        } else {
            let idx: Vec<u8> = (0..WORLD_SIZE)
                .filter(|&i| container.get(i).is_some())
                .collect();
            self.delete_container_items(id, container_slot, &idx).await;
            self.clear_container(id, container_slot, false);
        }
        let success = self.tradeskill_execute(id, &spec).await;
        if success {
            if !spec.has_learnt
                && (spec.must_learn & 0x10) != 0x10
                && let Some(c) = self.cl(id)
            {
                c.message_string_args(LIGHT_BLUE, TRADESKILL_LEARN_RECIPE, &[spec.name.as_bytes()]);
            }
            let cid = self.cl(id).map_or(0, |c| c.character_id);
            self.update_recipe_madecount(spec.recipe_id, cid, spec.madecount + 1)
                .await;
        }
        if success && spec.replace_container {
            if worldcontainer {
                log!(
                    Error,
                    "Replace container combine executed in a world container"
                );
            } else {
                self.delete_item_in_inventory(id, container_slot, 0, true, true)
                    .await;
            }
        }
        self.combine_result_event(id, &spec, success);
    }

    /// EVENT_COMBINE_SUCCESS / EVENT_COMBINE_FAILURE (the recipe name, the recipe id).
    fn combine_result_event(&mut self, id: u16, spec: &Recipe, success: bool) {
        let event = if success {
            Event::CombineSuccess
        } else {
            Event::CombineFailure
        };
        self.pe_combine(
            id,
            success,
            spec.recipe_id,
            &spec.name,
            spec.madecount,
            spec.tradeskill,
        );
        self.quest_event_player_ex(event, id, &spec.name, spec.recipe_id, None, None);
    }

    /// `container->Clear()` on the inventory item (or the world object's instance).
    fn clear_container(&mut self, id: u16, slot: i16, world: bool) {
        if world {
            if let Some(i) = self.world_inst_mut(id) {
                i.clear();
            }
        } else if let Some(c) = self.cl(id)
            && let Some(i) = c.items.inv.get_mut(slot)
        {
            i.clear();
        }
    }

    /// Handle_OP_RecipeAutoCombine / Object::HandleAutoCombine
    pub async fn handle_recipe_auto_combine(&mut self, id: u16, d: &[u8]) {
        if d.len() != 20 {
            log!(
                Error,
                "Invalid size for RecipeAutoCombine_Struct: Expected: [20], Got: [{}]",
                d.len()
            );
            return;
        }
        let (object_type, some_id, unknown1, recipe_id) =
            (rd32(d, 0), rd32(d, 4), rd32(d, 8), rd32(d, 12));
        let reply = |code: u32| auto_combine_reply(object_type, some_id, unknown1, recipe_id, code);
        let fail = reply(0xFFFF_FFF5);
        let queue = |s: &mut Server, b: Vec<u8>| {
            if let Some(c) = s.cl(id) {
                c.queue(OP_RecipeAutoCombine, b);
            }
        };
        let spec = match self
            .get_trade_recipe_by_id(id, recipe_id, object_type as u8, some_id)
            .await
        {
            Ok(s) => s,
            Err(_) => {
                log!(
                    Error,
                    "Unknown recipe for HandleAutoCombine: [{recipe_id}]\n"
                );
                queue(self, fail);
                return;
            }
        };
        if (spec.must_learn & 0xF) != 0 && !spec.has_learnt {
            if let Some(c) = self.cl(id) {
                c.message(LIGHT_BLUE, "You need to learn how to combine these first.");
            }
            queue(self, fail);
            return;
        }
        let skill_now = self
            .entity
            .clients
            .get(&id)
            .map_or(0, |c| c.skill_value(spec.tradeskill as usize, &self.rules));
        let Some(c) = self.cl(id) else { return };
        if spec.skill_needed > 0 && (skill_now as i64) < i64::from(spec.skill_needed) {
            c.message(RED, "You are not skilled enough.");
            queue(self, fail);
            return;
        }
        if let Some(m) = skill_gate(
            spec.tradeskill as usize,
            &|k| c.has_class(k),
            c.race,
            c.level,
        ) {
            // the C++ answers these with an empty OP_TradeSkillCombine, not the auto-combine reply
            c.message(RED, &m);
            self.ts_reply(id);
            return;
        }
        let query = format!(
            "SELECT item_id, componentcount FROM {} WHERE componentcount > 0 AND recipe_id = {recipe_id}",
            self.db.t("tradeskill_recipe_entries")
        );
        let Some(rows) = self.db.raw_ok(&query).await else {
            queue(self, fail);
            return;
        };
        if rows.is_empty() {
            log!(Error, "Error in HandleAutoCombine: no components returned");
            queue(self, fail);
            return;
        }
        if rows.len() > 10 {
            log!(
                Error,
                "Error in HandleAutoCombine: too many components returned ([{}])",
                rows.len()
            );
            queue(self, fail);
            return;
        }
        let mut items = [0u32; 10];
        let mut counts = [0u8; 10];
        // how many of each component the bags hold (up to the count): has_item counts across stacks
        let mut from_inv = [0u8; 10];
        let mut shorts: Vec<(usize, u32, u32)> = vec![];
        // Guard against duplication: the C++ HasItem (tradeskills.cpp:706, :752) also finds an augment
        // socketed in a carried item, which DeleteItemInInventory then cannot take: a free result
        let (mut count, mut needcount) = (0u8, 0u8);
        let mut missing: Vec<u32> = vec![];
        for (n, row) in rows.iter().enumerate() {
            let item = num(cell(row, 0)) as u32;
            let numc = num(cell(row, 1)) as u8;
            needcount = needcount.wrapping_add(numc);
            let have = (1..=numc)
                .rev()
                .find(|k| {
                    self.cl(id).is_some_and(|c| {
                        c.items.inv.has_loose_item(item, *k, INV_WHERE_PERSONAL) != INVALID_INDEX
                    })
                })
                .unwrap_or(0);
            from_inv[n] = have;
            if have < numc {
                shorts.push((n, item, u32::from(numc - have)));
            } else {
                count = count.wrapping_add(numc);
            }
            items[n] = item;
            counts[n] = numc;
        }
        // what a fork can supply from elsewhere for the shortfall (stock: nothing)
        let mut supplied: Vec<(u32, u32)> = vec![];
        if !shorts.is_empty() {
            let asked: Vec<(u32, u32)> = shorts.iter().map(|(_, i, k)| (*i, *k)).collect();
            let hooks = self.hooks.clone();
            let got = hooks.tradeskill_supply(self, id, &asked).await;
            for (j, (n, item, short_by)) in shorts.iter().enumerate() {
                let g = got.get(j).copied().unwrap_or(0).min(*short_by);
                if g == *short_by {
                    count = count.wrapping_add(counts[*n]);
                    supplied.push((*item, g));
                } else {
                    missing.push(*item);
                }
            }
        }
        if count != needcount {
            queue(self, fail);
            if let Some(c) = self.cl(id) {
                c.message_string(SKILLS, TRADESKILL_MISSING_COMPONENTS);
            }
            self.load_items(missing.clone()).await;
            for m in missing {
                if let Some(it) = self.get_item(m)
                    && let Some(c) = self.cl(id)
                {
                    c.message_string_args(SKILLS, TRADESKILL_MISSING_ITEM, &[&pod::cstr(&it.Name)]);
                }
            }
            return;
        }
        if self.check_tradeskill_lore_conflict(id, recipe_id).await {
            queue(self, fail);
            return;
        }
        // what the fork supplies goes first, all or nothing, before anything leaves the bags
        if !supplied.is_empty() {
            let hooks = self.hooks.clone();
            if !hooks.tradeskill_take_supply(self, id, &supplied).await {
                queue(self, fail);
                return;
            }
        }
        // remove the components from the inventory, one at a time (they can be in several stacks); one
        // transaction with what is made: what is used up goes only with it
        let cid = self.cl(id).map_or(0, |c| c.character_id);
        self.hold_pay(cid);
        for r in 0..rows.len() {
            if items[r] == 0 || counts[r] == 0 {
                continue;
            }
            // only the part the bags hold; the rest came from the fork's supply
            for _ in 0..from_inv[r].min(counts[r]) {
                let slot = self.cl(id).map_or(INVALID_INDEX, |c| {
                    c.items.inv.has_loose_item(items[r], 1, INV_WHERE_PERSONAL)
                });
                if slot == INVALID_INDEX {
                    // cannot be undone; just quit
                    queue(self, fail);
                    self.commit_pay(cid).await;
                    return;
                }
                let stackable = self
                    .cl(id)
                    .and_then(|c| c.items.inv.get(slot))
                    .is_some_and(|i| i.is_stackable());
                self.delete_item_in_inventory(id, slot, if stackable { 1 } else { 0 }, true, true)
                    .await;
            }
        }
        queue(self, reply(0));
        let success = self.tradeskill_execute(id, &spec).await;
        if success {
            if !spec.has_learnt
                && (spec.must_learn & 0x10) != 0x10
                && let Some(c) = self.cl(id)
            {
                c.message_string_args(LIGHT_BLUE, TRADESKILL_LEARN_RECIPE, &[spec.name.as_bytes()]);
            }
            let cid = self.cl(id).map_or(0, |c| c.character_id);
            self.update_recipe_madecount(spec.recipe_id, cid, spec.madecount + 1)
                .await;
        }
        self.commit_pay(cid).await;
        // replace_container is not handled in auto-combine (a TODO in the C++)
        self.combine_result_event(id, &spec, success);
    }

    /// Client::SendTradeskillSearchResults: one OP_RecipeReply per recipe the query returns. The query (30 ms for an
    /// open search on PEQ) runs off the loop.
    pub async fn send_tradeskill_search_results(
        &mut self,
        id: u16,
        query: &str,
        objtype: u32,
        someid: u32,
    ) {
        let Some(char_id) = self.cl(id).map(|c| c.character_id) else {
            return;
        };
        let object = self.tradeskills.objects.get(&id).map(|o| o.entity);
        let (db, sql) = (self.db.clone(), query.to_string());
        let read = async move {
            let rows = db.raw_ok(&sql).await?;
            let learned: HashMap<u32, u32> = if rows.is_empty() {
                HashMap::new()
            } else {
                db.raw(&format!(
                    "SELECT recipe_id, madecount FROM {} WHERE char_id = {char_id}",
                    db.t("char_recipe_list")
                ))
                .await
                .iter()
                .map(|r| (num(cell(r, 0)) as u32, num(cell(r, 1)) as u32))
                .collect()
            };
            Some((rows, learned))
        };
        self.off_loop(id, read, move |s, answer| {
            let Some((rows, learned)) = answer else {
                return;
            };
            // the world combiner the search was made in was closed or swapped for another
            if someid == 0 && s.tradeskills.objects.get(&id).map(|o| o.entity) != object {
                return;
            }
            s.send_recipe_replies(id, char_id, &rows, learned, objtype, someid);
        })
        .await;
    }

    fn send_recipe_replies(
        &mut self,
        id: u16,
        char_id: u32,
        rows: &[Vec<Option<Vec<u8>>>],
        mut learned: HashMap<u32, u32>,
        objtype: u32,
        someid: u32,
    ) {
        for (&(c, r), &m) in self
            .tradeskills
            .made
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .iter()
        {
            if c == char_id {
                learned.insert(r, m);
            }
        }
        let limit = self.rules.b("Skills:UseLimitTradeskillSearchSkillDiff");
        let max_diff = self.rules.i("Skills:MaxTradeskillSearchSkillDiff");
        for row in rows {
            if (0..6).any(|i| row.get(i).is_none_or(|c| c.is_none())) {
                continue;
            }
            let recipe_id = num(cell(row, 0)) as u32;
            let name = row[1].clone().unwrap_or_default();
            let trivial = num(cell(row, 2)) as u32;
            let comp_count = num(cell(row, 3)) as u32;
            let tradeskill = num(cell(row, 4)) as u16;
            let must_learn = num(cell(row, 5)) as u16;
            let learned_entry = learned.get(&recipe_id);
            let skill_now = self.entity.clients.get(&id).map_or(0, |c| {
                let raw = c.pp.skills[tradeskill as usize];
                c.vitals.item.modded_skill(tradeskill as usize, raw)
            });
            // recipes that exceed the skill difference are skipped unless made before
            if limit
                && (trivial as i32).wrapping_sub(skill_now as i32) > max_diff
                && learned_entry.copied().unwrap_or(0) == 0
            {
                continue;
            }
            // recipes that must be learned
            if (must_learn & 0xf) != 0 && learned_entry.is_none() {
                continue;
            }
            let mut b = Vec::with_capacity(84);
            for v in [objtype, someid, comp_count, recipe_id, trivial] {
                b.extend(v.to_le_bytes());
            }
            let mut nm = name;
            nm.truncate(63);
            nm.resize(64, 0);
            b.extend(nm);
            if let Some(c) = self.cl(id) {
                c.queue(OP_RecipeReply, b);
            }
        }
    }

    /// The container size of a recipe request: the bag slots of the container item, 10 for a
    /// world combiner or an unknown item.
    async fn combine_object_slots(&mut self, some_id: u32) -> (String, u32) {
        if some_id == 0 {
            return (String::new(), 10);
        }
        self.load_items(vec![some_id]).await;
        match self.get_item(some_id) {
            Some(it) => (String::new(), u32::from(it.BagSlots)),
            None => {
                log!(
                    Error,
                    "Invalid container ID: [{some_id}]. GetItem returned null. Defaulting to BagSlots = 10."
                );
                (String::new(), 10)
            }
        }
    }

    /// Handle_OP_RecipesFavorite
    pub async fn handle_recipes_favorite(&mut self, id: u16, d: &[u8]) {
        if d.len() != 8 + 4 * 500 {
            log!(
                Error,
                "Invalid size for TradeskillFavorites_Struct: Expected: [{}], Got: [{}]",
                8 + 4 * 500,
                d.len()
            );
            return;
        }
        let (object_type, some_id) = (rd32(d, 0), rd32(d, 4));
        // object_type is the combiner type; some_id 0 = world combiner, the item number otherwise
        let containers = if some_id == 0 {
            format!(" = {object_type} ")
        } else {
            format!(" in ({object_type}, {some_id}) ")
        };
        let (_, slots) = self.combine_object_slots(some_id).await;
        let favs: Vec<String> = (0..500)
            .map(|i| rd32(d, 8 + 4 * i))
            .filter(|&v| v != 0)
            .map(|v| v.to_string())
            .collect();
        if favs.is_empty() {
            return;
        }
        let query = format!(
            "SELECT tr.id, tr.name, tr.trivial, SUM(tre.componentcount), tr.tradeskill, tr.must_learn \
             FROM {tr} AS tr LEFT JOIN {tre} AS tre ON tr.id = tre.recipe_id \
             WHERE tr.enabled <> 0 AND tr.id IN ({favs}) AND tr.must_learn & 0x20 <> 0x20 \
             AND ((tr.must_learn & 0x3 <> 0) OR (tr.must_learn & 0x3 = 0)) {filter} \
             GROUP BY tr.id HAVING sum(if(tre.item_id {containers} AND tre.iscontainer > 0, 1, 0)) > 0 \
             AND SUM(tre.componentcount) <= {slots} LIMIT 100",
            tr = self.db.t("tradeskill_recipe"),
            tre = self.db.t("tradeskill_recipe_entries"),
            favs = favs.join(","),
            filter = self.content.filter_criteria(),
        );
        self.send_tradeskill_search_results(id, &query, object_type, some_id)
            .await;
    }

    /// Handle_OP_RecipesSearch
    pub async fn handle_recipes_search(&mut self, id: u16, d: &[u8]) {
        if d.len() != 80 {
            log!(
                Error,
                "Invalid size for RecipesSearch_Struct: Expected: [80], Got: [{}]",
                d.len()
            );
            return;
        }
        let (object_type, some_id, mintrivial, maxtrivial) =
            (rd32(d, 0), rd32(d, 4), rd32(d, 8), rd32(d, 12));
        let mut q = d[16..72].to_vec();
        q[55] = 0; // just to be sure
        let q = pod::cstr_u8(&q);
        let containers = if some_id == 0 {
            format!("= {object_type}")
        } else {
            format!("in ({object_type},{some_id})")
        };
        let (_, slots) = self.combine_object_slots(some_id).await;
        let search_clause = if q.first().is_some_and(|&c| c != 0) {
            format!(
                "name rlike '{}' AND",
                eq_db_repos::escape(&eq_db_repos::latin1_decode(&q))
            )
        } else {
            String::new()
        };
        // an arbitrary limit of 200 recipes
        let query = format!(
            "SELECT tr.id, tr.name, tr.trivial, SUM(tre.componentcount), tr.tradeskill, tr.must_learn \
             FROM {tr} AS tr LEFT JOIN {tre} AS tre ON tr.id = tre.recipe_id \
             WHERE {search_clause} tr.trivial >= {mintrivial} AND tr.trivial <= {maxtrivial} \
             AND tr.enabled <> 0 AND tr.must_learn & 0x20 <> 0x20 \
             AND ((tr.must_learn & 0x3 <> 0) OR (tr.must_learn & 0x3 = 0)) {filter} \
             GROUP BY tr.id HAVING sum(if (tre.item_id {containers} AND tre.iscontainer > 0, 1, 0)) > 0 \
             AND SUM(tre.componentcount) <= {slots} LIMIT 200",
            tr = self.db.t("tradeskill_recipe"),
            tre = self.db.t("tradeskill_recipe_entries"),
            filter = self.content.filter_criteria(),
        );
        self.send_tradeskill_search_results(id, &query, object_type, some_id)
            .await;
    }

    /// Handle_OP_RecipeDetails / Client::SendTradeskillDetails
    pub async fn handle_recipe_details(&mut self, id: u16, d: &[u8]) {
        if d.len() < 4 {
            log!(
                Error,
                "Invalid size for RecipeDetails Request: Expected: [4], Got: [{}]",
                d.len()
            );
            return;
        }
        let recipe_id = rd32(d, 0);
        let query = format!(
            "SELECT tre.item_id,tre.componentcount,i.icon,i.Name FROM {} AS tre \
             LEFT JOIN {} AS i ON tre.item_id = i.id \
             WHERE tre.componentcount > 0 AND tre.recipe_id = {recipe_id}",
            self.db.t("tradeskill_recipe_entries"),
            self.db.t("items")
        );
        let Some(rows) = self.db.raw_ok(&query).await else {
            return;
        };
        if rows.is_empty() {
            log!(
                Error,
                "Error in SendTradeskillDetails: no components returned"
            );
            return;
        }
        if rows.len() > 10 {
            log!(
                Error,
                "Error in SendTradeskillDetails: too many components returned ([{}])",
                rows.len()
            );
            return;
        }
        let mut data: Vec<u8> = vec![];
        let mut count = 0usize;
        for row in &rows {
            // a reference to an item that is not in the items table
            let (Some(Some(icon)), Some(Some(name))) = (row.get(2), row.get(3)) else {
                continue;
            };
            let item = num(cell(row, 0)) as u32;
            let n = num(cell(row, 1)) as u8;
            let icon: u32 = String::from_utf8_lossy(icon)
                .trim()
                .parse::<i64>()
                .unwrap_or(0) as u32;
            let mut nm = name.clone();
            nm.truncate(63);
            // the client wants these in network byte order
            for _ in 0..n {
                if count >= 10 {
                    break;
                }
                data.extend(item.to_be_bytes());
                data.extend(icon.to_be_bytes());
                data.extend(&nm);
                data.push(0);
                count += 1;
            }
        }
        let mut buf = recipe_id.to_be_bytes().to_vec();
        buf.extend(std::iter::repeat_n(0xFFu8, 4 * (10 - count)));
        buf.extend(data);
        if let Some(c) = self.cl(id) {
            c.queue(OP_RecipeDetails, buf);
        }
    }

    /// Client::LearnRecipe
    pub async fn learn_recipe(&mut self, id: u16, recipe_id: u32) {
        let Some(char_id) = self.cl(id).map(|c| c.character_id) else {
            return;
        };
        let Some(mut rows) = self
            .db
            .raw_ok(&format!(
                "select char_id, recipe_id, madecount from {} where char_id = {char_id} and recipe_id = {recipe_id} LIMIT 1",
                self.db.t("char_recipe_list")
            ))
            .await
        else {
            return;
        };
        if rows.is_empty()
            && self
                .tradeskills
                .made
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .contains_key(&(char_id, recipe_id))
        {
            rows.push(vec![]);
        }
        let found = self
            .db
            .raw(&format!(
                "SELECT id, name FROM {} WHERE id = {recipe_id}",
                self.db.t("tradeskill_recipe")
            ))
            .await;
        let Some(name) = found.first().and_then(|r| r.get(1).cloned().flatten()) else {
            log!(Error, "Invalid recipe [{recipe_id}]");
            return;
        };
        if !rows.is_empty() {
            return;
        }
        if let Some(c) = self.cl(id) {
            c.message_string_args(LIGHT_BLUE, TRADESKILL_LEARN_RECIPE, &[&name]);
        }
        self.queue_sql(
            char_id,
            format!(
                "REPLACE INTO {} (recipe_id, char_id, madecount) VALUES ({recipe_id}, {char_id}, 0)",
                self.db.t("char_recipe_list")
            ),
        )
        .await;
        self.tradeskills
            .made
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert((char_id, recipe_id), 0);
    }

    /// Client::ScribeRecipes: every recipe learned by this item, rows that exist stay unchanged.
    pub async fn scribe_recipes(&mut self, id: u16, item_id: u32) {
        let Some(char_id) = self.cl(id).map(|c| c.character_id) else {
            return;
        };
        if item_id == 0 {
            return;
        }
        let rows = self
            .db
            .raw(&format!(
                "SELECT id FROM {} WHERE learned_by_item_id = {item_id} {}",
                self.db.t("tradeskill_recipe"),
                self.content.filter_criteria()
            ))
            .await;
        if rows.is_empty() {
            return;
        }
        let values: Vec<String> = rows
            .iter()
            .map(|r| format!("({char_id},{},0)", num(cell(r, 0))))
            .collect();
        self.queue_sql(
            char_id,
            format!(
                "INSERT INTO {0} (char_id, recipe_id, madecount) VALUES {1} ON DUPLICATE KEY UPDATE char_id=char_id",
                self.db.t("char_recipe_list"),
                values.join(",")
            ),
        )
        .await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::random::Scripted;

    #[test]
    fn chance_below_trivial_is_linear_and_clamped() {
        // trivial < 68: (skill - trivial) + 66
        let c = success_chance(30, 30, 50, false, false);
        assert_eq!(c.chance, 46.0);
        assert!(!c.trivial_msg);
        // trivial >= 68: (skill - 0.75 * trivial) + 51.5
        let c = success_chance(100, 100, 150, false, false);
        assert_eq!(c.chance, 39.0);
        // the floor is 5 and the cap 95 before the trivial
        assert_eq!(success_chance(0, 0, 250, false, false).chance, 5.0);
        assert_eq!(success_chance(10, 10, 20, false, false).chance, 56.0);
        assert_eq!(success_chance(200, 200, 201, false, false).chance, 95.0);
    }

    #[test]
    fn chance_at_trivial_goes_to_95_plus_a_percent_per_40() {
        let c = success_chance(100, 100, 100, false, false);
        assert_eq!((c.chance, c.trivial_msg), (95.0, true));
        let c = success_chance(180, 180, 100, false, false);
        assert_eq!(c.chance, 97.0);
        let c = success_chance(100, 100, 100, false, true);
        assert_eq!((c.chance, c.trivial_msg), (100.0, true));
    }

    #[test]
    fn nofail_is_100_and_has_no_trivial_message() {
        let c = success_chance(200, 200, 100, true, false);
        assert_eq!((c.chance, c.trivial_msg), (100.0, false));
        assert_eq!(success_chance(0, 0, 250, true, false).chance, 100.0);
    }

    #[test]
    fn skillup_stage_chances() {
        // (bonusstat - stat_modifier) / (skillup_modifier * success_modifier), floor 2.5
        assert_eq!(skillup_stage1(115, 15, 2.0, 1, 2.5), 50.0);
        assert_eq!(skillup_stage1(115, 15, 2.0, 2, 2.5), 25.0);
        assert_eq!(skillup_stage1(10, 15, 2.0, 1, 2.5), 2.5);
        // a rule below 2.5 is raised to 2.5, one above stays
        assert_eq!(skillup_stage1(10, 15, 2.0, 1, 1.0), 2.5);
        assert_eq!(skillup_stage1(10, 15, 2.0, 1, 7.0), 7.0);
        assert_eq!(skillup_stage2(0, 2.5), 100.0);
        assert_eq!(skillup_stage2(14, 2.5), 100.0);
        assert_eq!(skillup_stage2(15, 2.5), 92.0); // (200 - 15) / 2 = 92 (integer division)
        assert_eq!(skillup_stage2(100, 2.5), 50.0);
        assert_eq!(skillup_stage2(174, 2.5), 13.0);
        assert_eq!(skillup_stage2(175, 2.5), 12.5);
        assert_eq!(skillup_stage2(300, 2.5), 2.5);
        assert_eq!(skillup_stage2(400, 2.5), 2.5); // 12.5 - 18 < 0: the floor
    }

    #[test]
    fn skillup_rolls_both_stages_even_when_stage1_fails() {
        // stage1 = 50: the first roll 60 fails, the second still draws (and fails at chance 0)
        let mut r = Scripted::new(&[60.0, 0.0]);
        assert!(!roll_skillup(&mut r, 10, 50.0, 2.5));
        // stage1 passes (10 < 50), stage2 = 100 vs 99.5: a skill-up
        let mut r = Scripted::new(&[10.0, 99.5]);
        assert!(roll_skillup(&mut r, 10, 50.0, 2.5));
        // stage1 passes, stage2 = 92 fails against 95
        let mut r = Scripted::new(&[10.0, 95.0]);
        assert!(!roll_skillup(&mut r, 15, 50.0, 2.5));
    }

    #[test]
    fn can_increase_respects_cap_and_the_200_rule() {
        let mut raw = vec![0u32; 100];
        raw[skill::BAKING] = 150;
        assert!(!can_increase_tradeskill(&raw, skill::BAKING, 150, 0)); // at the cap
        assert!(can_increase_tradeskill(&raw, skill::BAKING, 250, 0));
        raw[skill::BAKING] = 201;
        raw[skill::BREWING] = 200;
        // baking is the one allowed above 200 (total 1 == aa 0 + 1, raw > 200)
        assert!(can_increase_tradeskill(&raw, skill::BAKING, 250, 0));
        // brewing is at 200 with a tradeskill already over 200: blocked
        assert!(!can_increase_tradeskill(&raw, skill::BREWING, 250, 0));
        // a maxed mastery AA or a non-limited skill is always fine
        assert!(can_increase_tradeskill(&raw, skill::BREWING, 250, 6));
        assert!(can_increase_tradeskill(&raw, skill::RESEARCH, 250, 0));
    }

    #[test]
    fn max_skill_clamps_the_level_to_the_classes_last_entry() {
        let mut caps = HashMap::new();
        caps.insert((1u8, 1u8, 60u8), 10u16);
        caps.insert((1, 50, 60), 200);
        assert_eq!(max_skill(&caps, 1, 60, 70), 200);
        assert_eq!(max_skill(&caps, 1, 60, 50), 200);
        assert_eq!(max_skill(&caps, 1, 60, 1), 10);
        assert_eq!(max_skill(&caps, 1, 60, 20), 0); // no entry at level 20
        assert_eq!(max_skill(&caps, 20, 60, 50), 0); // not a player class
    }

    /// `Object::HandleCombine` (tradeskills.cpp:463): only a gnome by `user_pp.race` can tinker. Before, the
    /// illusion's race counted: a gnome-illusioned human tinkered and an illusioned gnome could not.
    #[test]
    fn combine_tinkering_gate_reads_the_base_race() {
        let r = Rules::default();
        let mut c = crate::client::Client::new("127.0.0.1:0".parse().unwrap(), 0, &r);
        c.race = 12;
        c.pp.race = 1;
        assert!(skill_gate(skill::TINKERING, &|_| false, combine_race(&c), 60).is_some());
        c.race = 1;
        c.pp.race = 12;
        assert!(skill_gate(skill::TINKERING, &|_| false, combine_race(&c), 60).is_none());
    }

    #[test]
    fn skill_gates() {
        assert!(skill_gate(skill::ALCHEMY, &|c| c == 10, 1, 25).is_none());
        assert_eq!(
            skill_gate(skill::ALCHEMY, &|c| c == 1, 1, 60).unwrap(),
            "This tradeskill can only be performed by a shaman."
        );
        assert_eq!(
            skill_gate(skill::ALCHEMY, &|c| c == 10, 1, 24).unwrap(),
            "You cannot perform alchemy until you reach level 25."
        );
        assert_eq!(
            skill_gate(skill::TINKERING, &|c| c == 1, 1, 1).unwrap(),
            "Only gnomes can tinker."
        );
        assert!(skill_gate(skill::TINKERING, &|c| c == 1, 12, 1).is_none());
        assert_eq!(
            skill_gate(skill::MAKE_POISON, &|c| c == 1, 1, 1).unwrap(),
            "Only rogues can mix poisons."
        );
        assert!(skill_gate(skill::BAKING, &|c| c == 1, 1, 1).is_none());
        // a class mask (a fork's multiclass character) counts: a Warrior-Shaman may do alchemy
        assert!(skill_gate(skill::ALCHEMY, &|c| c == 1 || c == 10, 1, 25).is_none());
    }

    #[test]
    fn skillup_modifier_by_skill() {
        let r = Rules::default();
        assert_eq!(skillup_modifier(skill::BREWING, &r), 3.0);
        assert_eq!(skillup_modifier(skill::POTTERY, &r), 4.0);
        assert_eq!(skillup_modifier(skill::RESEARCH, &r), 1.0);
        assert_eq!(skillup_modifier(skill::REMOVE_TRAPS, &r), 2.0);
    }

    /// A recipe whose fail list cannot be read is not combined with an empty one.
    #[tokio::test]
    async fn a_recipe_that_cannot_be_read_whole_is_refused() {
        use mysql_async::prelude::Queryable;
        if crate::itest::db_pool().await.is_none() {
            return;
        }
        let t = [
            ("tradeskill_recipe", ""),
            ("tradeskill_recipe_entries", ""),
            ("char_recipe_list", ""),
        ];
        crate::itest::with_scratch(&t, |db| async move {
            let (mut s, id, _) = crate::spell_effects::tests::zone_fixture();
            s.db = db.clone();
            let (recipe, entries) = (db.t("tradeskill_recipe"), db.t("tradeskill_recipe_entries"));
            let mut c = db.conn().await.unwrap();
            for q in [
                format!("INSERT INTO {recipe} (id, name, enabled) VALUES (1, 'zz', 1)"),
                format!("INSERT INTO {entries} (recipe_id, item_id, successcount, failcount, componentcount, iscontainer) VALUES (1, 9, 0, 0, 0, 1), (1, 1001, 1, 1, 1, 0)"),
            ] {
                c.query_drop(q).await.unwrap();
            }
            assert!(s.get_trade_recipe_by_id(id, 1, 9, 0).await.is_ok());
            c.query_drop(format!("ALTER TABLE {entries} RENAME COLUMN failcount TO gone")).await.unwrap();
            assert!(s.get_trade_recipe_by_id(id, 1, 9, 0).await.is_err());
        })
        .await;
    }
}

#[cfg(test)]
mod slow_search {
    use crate::client::{Client, ClientState};
    use mysql_async::prelude::Queryable;

    /// The recipe search runs off the loop: with the recipe table locked the handler returns at once, and the replies
    /// reach only a client that is still there with the same combiner open.
    #[tokio::test]
    async fn a_slow_recipe_search_does_not_hold_the_zone() {
        let tables = [
            ("tradeskill_recipe", "id = 0"),
            ("tradeskill_recipe_entries", "id = 0"),
            ("char_recipe_list", ""),
        ];
        crate::itest::with_scratch(&tables, |db| async move {
            let (recipes, entries) = (
                db.t("tradeskill_recipe"),
                db.t("tradeskill_recipe_entries"),
            );
            let mut lock = db.conn().await.unwrap();
            for sql in [
                format!("INSERT INTO {recipes} (id, name, tradeskill, trivial, enabled) VALUES (1, 'Zz', 60, 10, 1)"),
                format!("INSERT INTO {entries} (recipe_id, item_id, componentcount, iscontainer) VALUES (1, 15, 0, 1), (1, 1001, 1, 0)"),
            ] {
                lock.query_drop(sql).await.unwrap();
            }
            let (mut s, _) = crate::itest::server(0, db.clone(), vec![]);
            s.writer.set_sync(false);
            let mut c = Client::new("127.0.0.1:1".parse().unwrap(), 0, &s.rules);
            c.character_id = 5;
            c.client_state = ClientState::Connected;
            let id = s.entity.add_client(c);
            let sent = |s: &mut crate::Server| {
                let c = s.entity.clients.get_mut(&id).unwrap();
                std::mem::take(&mut c.outbox).len()
            };
            let mut search = vec![0u8; 80];
            search[0..4].copy_from_slice(&15u32.to_le_bytes());
            search[12..16].copy_from_slice(&100u32.to_le_bytes());
            for case in ["there", "combiner closed", "gone"] {
                s.tradeskills.objects.insert(
                    id,
                    super::WorldContainer {
                        id: 1,
                        c_type: 15,
                        entity: 9,
                    },
                );
                lock.query_drop(format!("LOCK TABLES {recipes} WRITE"))
                    .await
                    .unwrap();
                tokio::time::timeout(
                    std::time::Duration::from_secs(2),
                    s.handle_recipes_search(id, &search),
                )
                .await
                .expect("the loop does not wait for the query");
                assert_eq!(sent(&mut s), 0);
                match case {
                    "combiner closed" => drop(s.tradeskills.objects.remove(&id)),
                    "gone" => s.entity.clients.get_mut(&id).unwrap().character_id = 6,
                    _ => {}
                }
                lock.query_drop("UNLOCK TABLES").await.unwrap();
                s.finish_one().await;
                assert_eq!(sent(&mut s), usize::from(case == "there"), "{case}");
                s.entity.clients.get_mut(&id).unwrap().character_id = 5;
            }
        })
        .await;
    }
}
