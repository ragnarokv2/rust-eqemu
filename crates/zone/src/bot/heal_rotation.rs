//! `HealRotation` (zone/heal_rotation.cpp) and the `Bot` and `Mob` side of it (bot.cpp:8022-8180, mob.cpp:8083-8150,
//! `Bot::AIHealRotation` botspellsai.cpp:830, `Bot::HealRotationChecks` bot.cpp:3350): a group of healer bots that heal a
//! pool of targets in turn.
//!
//! C++ holds a rotation by `shared_ptr` from its member bots and its target mobs; here the [`HealRotations`] store owns
//! them by id and `member_of` / `target_of` are those pointers. A rotation goes away with its last holder.

use std::collections::{HashMap, VecDeque};

use crate::Server;

pub const CASTING_CYCLE_MINIMUM_INTERVAL: u32 = 1000;
pub const CASTING_CYCLE_MAXIMUM_INTERVAL: u32 = 30000;
pub const CASTING_CYCLE_DEFAULT_INTERVAL: u32 = 5000;
pub const POKE_PROPAGATION_DELAY: u32 = 250;
pub const ADVANCE_ROTATION_MINIMUM_INTERVAL: u32 = 100;
pub const HEALING_STATS_RESET_INTERVAL: u32 = 60000;
pub const HEALING_STATS_RESET_INTERVAL_S: u32 = 60;

pub const SAFE_HP_RATIO_ABS: f32 = 100.0;
pub const SAFE_HP_RATIO_BASE: f32 = 95.0;
pub const CRITICAL_HP_RATIO_ABS: f32 = 0.0;
pub const CRITICAL_HP_RATIO_BASE: f32 = 30.0;

/// `ARMOR_TYPE_*`
pub const ARMOR_TYPE_UNKNOWN: u8 = 0;
pub const ARMOR_TYPE_CLOTH: u8 = 1;
pub const ARMOR_TYPE_LEATHER: u8 = 2;
pub const ARMOR_TYPE_CHAIN: u8 = 3;
pub const ARMOR_TYPE_PLATE: u8 = 4;
pub const ARMOR_TYPE_COUNT: usize = 5;

/// `ClassArmorType` (classes.cpp:564)
pub fn class_armor_type(class: u8) -> u8 {
    match class {
        // Ranger, Rogue, Shaman, Berserker
        4 | 9 | 10 | 16 => ARMOR_TYPE_CHAIN,
        // Necromancer, Wizard, Magician, Enchanter
        11..=14 => ARMOR_TYPE_CLOTH,
        // Druid, Monk, Beastlord
        6 | 7 | 15 => ARMOR_TYPE_LEATHER,
        // Warrior, Cleric, Paladin, Shadow Knight, Bard
        1 | 2 | 3 | 5 | 8 => ARMOR_TYPE_PLATE,
        _ => ARMOR_TYPE_UNKNOWN,
    }
}

/// `IsHealRotationMemberClass`: Cleric, Druid, Shaman.
pub fn is_member_class(class: u8) -> bool {
    matches!(class, 2 | 6 | 10)
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct HealingStats {
    pub last_heal_time_ms: u64,
    pub heal_count: u32,
}

/// What a target mob is to the sorting: read from the zone when it happens.
#[derive(Clone, Copy, Debug, Default)]
pub struct MobView {
    pub class: u8,
    pub dead: bool,
    /// `DontHealMeBefore()`
    pub dont_heal_before: u64,
    /// `GetHPRatio()`
    pub hp: f32,
    /// `HasGroup() && GetGroup()->AmIMainTank(GetCleanName())`
    pub tank: bool,
    pub berserk: bool,
}

/// `class HealRotation`
#[derive(Clone, Debug)]
pub struct HealRotation {
    pub creation_time_ms: u64,
    pub last_heal_time_ms: u64,
    pub interval_ms: u32,
    pub next_cast_time_ms: u64,
    pub next_poke_time_ms: u64,
    pub healing_stats_begin_ms: u64,
    pub fast_heals: bool,
    pub adaptive_targeting: bool,
    pub casting_override: bool,
    casting_target_poke: bool,
    active_heal_target: bool,
    is_active: bool,
    consumed: bool,
    pub hot_target: Option<u16>,
    hot_active: bool,
    pub member_pool: Vec<u16>,
    pub cycle_pool: VecDeque<u16>,
    pub target_pool: Vec<u16>,
    member_is_casting: HashMap<u16, bool>,
    stats1: HashMap<u16, HealingStats>,
    stats2: HashMap<u16, HealingStats>,
    safe_hp_ratio: [f32; ARMOR_TYPE_COUNT],
    critical_hp_ratio: [f32; ARMOR_TYPE_COUNT],
    /// `Combat:BerserkerFrenzyEnd` as last given by the zone
    frenzy_end: f32,
}

/// `std::list::sort` of libstdc++ (a bottom-up merge sort): the order the C++ gets from a comparison that is not a
/// strict weak ordering, as these are, depends on the algorithm.
pub fn list_sort<T: Clone>(items: Vec<T>, comp: &dyn Fn(&T, &T) -> bool) -> Vec<T> {
    fn merge<T: Clone>(a: &mut VecDeque<T>, b: &mut VecDeque<T>, comp: &dyn Fn(&T, &T) -> bool) {
        let mut out = VecDeque::with_capacity(a.len() + b.len());
        while !a.is_empty() && !b.is_empty() {
            if comp(&b[0], &a[0]) {
                out.push_back(b.pop_front().unwrap());
            } else {
                out.push_back(a.pop_front().unwrap());
            }
        }
        out.extend(a.drain(..));
        out.extend(b.drain(..));
        *a = out;
    }
    if items.len() < 2 {
        return items;
    }
    let mut list: VecDeque<T> = items.into();
    let mut carry: VecDeque<T> = VecDeque::new();
    let mut tmp: Vec<VecDeque<T>> = (0..64).map(|_| VecDeque::new()).collect();
    let mut fill = 0usize;
    loop {
        carry.push_front(list.pop_front().unwrap());
        let mut counter = 0usize;
        while counter != fill && !tmp[counter].is_empty() {
            merge(&mut tmp[counter], &mut carry, comp);
            std::mem::swap(&mut carry, &mut tmp[counter]);
            counter += 1;
        }
        std::mem::swap(&mut carry, &mut tmp[counter]);
        if counter == fill {
            fill += 1;
        }
        if list.is_empty() {
            break;
        }
    }
    for counter in 1..fill {
        let (lo, hi) = tmp.split_at_mut(counter);
        merge(&mut hi[0], &mut lo[counter - 1], comp);
    }
    tmp.swap_remove(fill - 1).into()
}

impl HealRotation {
    /// `HealRotation::HealRotation(creator, interval_ms, fast_heals, adaptive_targeting, casting_override)`
    pub fn new(
        creator: u16,
        now: u64,
        interval_ms: u32,
        fast_heals: bool,
        adaptive_targeting: bool,
        casting_override: bool,
    ) -> Self {
        let mut r = HealRotation {
            creation_time_ms: now,
            last_heal_time_ms: now,
            interval_ms: interval_ms.max(CASTING_CYCLE_MINIMUM_INTERVAL),
            next_cast_time_ms: now,
            next_poke_time_ms: now,
            healing_stats_begin_ms: now,
            fast_heals,
            adaptive_targeting,
            casting_override,
            casting_target_poke: true,
            active_heal_target: false,
            is_active: false,
            consumed: false,
            hot_target: None,
            hot_active: false,
            member_pool: vec![creator],
            cycle_pool: VecDeque::new(),
            target_pool: Vec::new(),
            member_is_casting: HashMap::new(),
            stats1: HashMap::new(),
            stats2: HashMap::new(),
            safe_hp_ratio: [0.0; ARMOR_TYPE_COUNT],
            critical_hp_ratio: [0.0; ARMOR_TYPE_COUNT],
            frenzy_end: 45.0,
        };
        r.reset_armor_type_hp_limits();
        r
    }

    pub fn set_interval_ms(&mut self, ms: u32) {
        self.interval_ms = ms.clamp(
            CASTING_CYCLE_MINIMUM_INTERVAL,
            CASTING_CYCLE_MAXIMUM_INTERVAL,
        );
    }

    pub fn set_interval_s(&mut self, s: u32) {
        self.set_interval_ms(s.wrapping_mul(1000));
    }

    pub fn interval_s(&self) -> u32 {
        self.interval_ms / 1000
    }

    pub fn is_active(&self) -> bool {
        self.is_active
    }

    pub fn is_hot_active(&self) -> bool {
        self.hot_active
    }

    pub fn is_consumed(&self) -> bool {
        self.consumed
    }

    pub fn casting_ready(&self, now: u64) -> bool {
        now >= self.next_cast_time_ms
    }

    pub fn is_member_in_pool(&self, id: u16) -> bool {
        self.member_pool.contains(&id)
    }

    pub fn is_target_in_pool(&self, id: u16) -> bool {
        self.target_pool.contains(&id)
    }

    pub fn is_hot_target(&self, id: u16) -> bool {
        self.hot_target == Some(id)
    }

    /// `SetHOTTarget`
    pub fn set_hot_target(&mut self, id: u16) -> bool {
        if !self.is_target_in_pool(id) {
            return false;
        }
        self.hot_target = Some(id);
        self.hot_active = true;
        true
    }

    /// `ClearHOTTarget`
    pub fn clear_hot_target(&mut self) {
        self.hot_target = None;
        self.hot_active = false;
    }

    /// `Start`: false (and the HOT target checked) without members or targets.
    pub fn start(&mut self) -> bool {
        self.is_active = false;
        if self.member_pool.is_empty() || self.target_pool.is_empty() {
            self.validate_hot();
            return false;
        }
        self.cycle_pool = self.member_pool.iter().copied().collect();
        self.is_active = true;
        true
    }

    /// `Stop`
    pub fn stop(&mut self) {
        self.is_active = false;
        self.active_heal_target = false;
        self.cycle_pool.clear();
    }

    /// `CastingMember`
    pub fn casting_member(&mut self) -> Option<u16> {
        if !self.is_active && !self.hot_active {
            return None;
        }
        if self.cycle_pool.is_empty() {
            self.cycle_refresh();
            if self.cycle_pool.is_empty() {
                return None;
            }
        }
        self.cycle_pool.front().copied()
    }

    /// `CastingTarget`
    pub fn casting_target(&self) -> Option<u16> {
        if let (Some(t), true) = (self.hot_target, self.hot_active) {
            return Some(t);
        }
        if !self.is_active || !self.active_heal_target {
            return None;
        }
        self.target_pool.first().copied()
    }

    /// `AdvanceRotation(use_interval)`
    pub fn advance_rotation(&mut self, use_interval: bool, now: u64) -> bool {
        self.cycle_pool.pop_front();
        self.next_cast_time_ms = now;
        if use_interval {
            self.next_poke_time_ms = self.next_cast_time_ms;
            self.next_cast_time_ms = self
                .next_cast_time_ms
                .wrapping_add(u64::from(self.interval_ms));
        } else {
            self.next_cast_time_ms = self
                .next_cast_time_ms
                .wrapping_add(u64::from(ADVANCE_ROTATION_MINIMUM_INTERVAL));
        }
        if self.cycle_pool.is_empty() {
            self.cycle_refresh();
        }
        !self.cycle_pool.is_empty()
    }

    pub fn set_member_is_casting(&mut self, id: u16, flag: bool) {
        if self.is_member_in_pool(id) {
            self.member_is_casting.insert(id, flag);
        }
    }

    pub fn member_is_casting(&self, id: u16) -> bool {
        self.member_is_casting.get(&id).copied().unwrap_or(false)
    }

    /// `UpdateTargetHealingStats`
    pub fn update_target_healing_stats(&mut self, id: u16, now: u64) {
        if !self.is_target_in_pool(id) {
            return;
        }
        self.last_heal_time_ms = now;
        let s = self.stats1.entry(id).or_default();
        s.last_heal_time_ms = now;
        s.heal_count += 1;
    }

    /// `StartNewTargetHealingStatsCycle`
    pub fn start_new_target_healing_stats_cycle(&mut self, now: u64) {
        self.stats2 = std::mem::take(&mut self.stats1);
        self.healing_stats_begin_ms = now;
    }

    pub fn heal_count(&self, id: u16) -> u32 {
        self.stats1.get(&id).map_or(0, |s| s.heal_count)
    }

    pub fn extended_heal_count(&self, id: u16) -> u32 {
        self.heal_count(id) + self.stats2.get(&id).map_or(0, |s| s.heal_count)
    }

    pub fn heal_frequency(&self, id: u16, now: u64) -> f32 {
        let mut time_base = 0.0f32;
        let mut heal_count = 0u32;
        if let Some(s) = self.stats1.get(&id) {
            heal_count += s.heal_count;
            time_base = now.wrapping_sub(s.last_heal_time_ms) as f32;
        }
        time_base /= 1000.0;
        if time_base == 0.0 {
            time_base = HEALING_STATS_RESET_INTERVAL_S as f32;
        }
        if heal_count != 0 {
            1.0 / (time_base / heal_count as f32)
        } else {
            1.0 / time_base
        }
    }

    pub fn extended_heal_frequency(&self, id: u16, now: u64) -> f32 {
        let mut heal_count = 0u32;
        // the C++ keeps the time base in a float but adds unsigned values to it
        let mut time_base = 0.0f32;
        if let Some(s) = self.stats1.get(&id) {
            heal_count += s.heal_count;
            time_base =
                now.wrapping_sub(s.last_heal_time_ms)
                    .wrapping_add(u64::from(HEALING_STATS_RESET_INTERVAL)) as f32;
        }
        if let Some(s) = self.stats2.get(&id) {
            heal_count += s.heal_count;
            time_base = now.wrapping_sub(s.last_heal_time_ms) as f32;
        }
        time_base /= 1000.0;
        if time_base == 0.0 {
            time_base = (HEALING_STATS_RESET_INTERVAL_S * 2) as f32;
        }
        if heal_count != 0 {
            1.0 / (time_base / heal_count as f32)
        } else {
            1.0 / time_base
        }
    }

    pub fn target_healing_stats1(&self, id: u16) -> Option<HealingStats> {
        self.stats1.get(&id).copied()
    }

    pub fn target_healing_stats2(&self, id: u16) -> Option<HealingStats> {
        self.stats2.get(&id).copied()
    }

    pub fn set_armor_type_safe_hp_ratio(&mut self, armor: u8, hp: f32) -> bool {
        let a = usize::from(armor);
        if a >= ARMOR_TYPE_COUNT
            || !(CRITICAL_HP_RATIO_ABS..=SAFE_HP_RATIO_ABS).contains(&hp)
            || hp < self.critical_hp_ratio[a]
        {
            return false;
        }
        self.safe_hp_ratio[a] = hp;
        true
    }

    pub fn set_armor_type_critical_hp_ratio(&mut self, armor: u8, hp: f32) -> bool {
        let a = usize::from(armor);
        if a >= ARMOR_TYPE_COUNT
            || !(CRITICAL_HP_RATIO_ABS..=SAFE_HP_RATIO_ABS).contains(&hp)
            || hp > self.safe_hp_ratio[a]
        {
            return false;
        }
        self.critical_hp_ratio[a] = hp;
        true
    }

    pub fn armor_type_safe_hp_ratio(&self, armor: u8) -> f32 {
        let a = usize::from(armor);
        self.safe_hp_ratio[if a < ARMOR_TYPE_COUNT { a } else { 0 }]
    }

    pub fn armor_type_critical_hp_ratio(&self, armor: u8) -> f32 {
        let a = usize::from(armor);
        self.critical_hp_ratio[if a < ARMOR_TYPE_COUNT { a } else { 0 }]
    }

    pub fn reset_armor_type_hp_limits(&mut self) {
        self.safe_hp_ratio = [SAFE_HP_RATIO_BASE, 95.0, 90.0, 80.0, 75.0];
        self.critical_hp_ratio = [CRITICAL_HP_RATIO_BASE, 45.0, 40.0, 35.0, 30.0];
    }

    /// `valid_state`: members that are no healers go, the cycle is refreshed, and the rotation is consumed (its target
    /// pool to be cleared by the caller: true) when it has no members. The second value is `!m_member_pool.empty()`.
    pub fn valid_state(&mut self, class_of: &dyn Fn(u16) -> Option<u8>) -> (bool, bool) {
        self.member_pool
            .retain(|&m| class_of(m).is_some_and(is_member_class));
        self.cycle_refresh();
        let mut consume = false;
        if self.member_pool.is_empty() && !self.consumed {
            self.consumed = true;
            consume = true;
        }
        (consume, !self.member_pool.is_empty())
    }

    /// `AddMemberToPool`: false for a class that does not heal, a full pool or a member already in it.
    pub fn add_member(
        &mut self,
        id: u16,
        class: u8,
        max_members: usize,
        class_of: &dyn Fn(u16) -> Option<u8>,
    ) -> (bool, bool) {
        if !is_member_class(class)
            || self.member_pool.len() >= max_members
            || self.member_pool.contains(&id)
        {
            return (false, false);
        }
        self.member_pool.push(id);
        let (consume, _) = self.valid_state(class_of);
        (true, consume)
    }

    /// `RemoveMemberFromPool`: (found, consume)
    pub fn remove_member(&mut self, id: u16, class_of: &dyn Fn(u16) -> Option<u8>) -> (bool, bool) {
        if !self.member_pool.contains(&id) {
            return (false, false);
        }
        self.member_is_casting.remove(&id);
        self.member_pool.retain(|&m| m != id);
        let (consume, _) = self.valid_state(class_of);
        (true, consume)
    }

    /// `AddTargetToPool` of a mob that is a valid target type: false when the rotation has no members, the pool is full
    /// or the mob is in it. (consume: `valid_state` consumed the rotation)
    pub fn add_target(
        &mut self,
        id: u16,
        max_targets: usize,
        class_of: &dyn Fn(u16) -> Option<u8>,
    ) -> (bool, bool) {
        let (consume, valid) = self.valid_state(class_of);
        if !valid {
            return (false, consume);
        }
        if self.target_pool.len() >= max_targets || self.target_pool.contains(&id) {
            return (false, consume);
        }
        self.target_pool.push(id);
        (true, consume)
    }

    /// [`Self::remove_target`] with `Combat:BerserkerFrenzyEnd` given.
    pub fn remove_target_with(
        &mut self,
        id: u16,
        now: u64,
        view: &dyn Fn(u16) -> Option<MobView>,
        class_of: &dyn Fn(u16) -> Option<u8>,
        frenzy_end: f32,
    ) -> (bool, bool) {
        self.frenzy_end = frenzy_end;
        self.remove_target(id, now, view, class_of)
    }

    /// [`Self::poke_casting_target`] with `Combat:BerserkerFrenzyEnd` given.
    pub fn poke_casting_target_with(
        &mut self,
        now: u64,
        dont_heal_of_front: Option<u64>,
        view: &dyn Fn(u16) -> Option<MobView>,
        frenzy_end: f32,
    ) -> bool {
        self.frenzy_end = frenzy_end;
        self.poke_casting_target(now, dont_heal_of_front, view)
    }

    /// `RemoveTargetFromPool`: (found, consume). Without members the pool is left as it is (and "found").
    pub fn remove_target(
        &mut self,
        id: u16,
        now: u64,
        view: &dyn Fn(u16) -> Option<MobView>,
        class_of: &dyn Fn(u16) -> Option<u8>,
    ) -> (bool, bool) {
        let (consume, valid) = self.valid_state(class_of);
        if !valid {
            return (true, consume);
        }
        if !self.target_pool.contains(&id) {
            return (false, consume);
        }
        if self.hot_target == Some(id) {
            self.hot_target = None;
            self.hot_active = false;
        }
        self.stats2.remove(&id);
        self.stats1.remove(&id);
        self.target_pool.retain(|&t| t != id);
        self.casting_target_poke = false;
        self.bias_targets(now, view);
        (true, consume)
    }

    /// The head of `ClearMemberPool`.
    fn clear_member_pool_head(&mut self) {
        self.is_active = false;
        self.cycle_pool.clear();
        self.casting_target_poke = false;
        self.active_heal_target = false;
    }

    /// The head of `ClearTargetPool`.
    fn clear_target_pool_head(&mut self) {
        self.hot_target = None;
        self.hot_active = false;
        self.is_active = false;
    }

    /// The tail of `ClearTargetPool`.
    fn clear_target_pool_tail(&mut self) -> bool {
        self.casting_target_poke = true;
        self.active_heal_target = false;
        self.target_pool.is_empty()
    }

    /// `cycle_refresh`
    fn cycle_refresh(&mut self) {
        self.is_active = false;
        self.cycle_pool.clear();
        if self.member_pool.is_empty() {
            return;
        }
        self.cycle_pool = self.member_pool.iter().copied().collect();
        self.is_active = true;
    }

    /// `validate_hot`
    fn validate_hot(&mut self) {
        match self.hot_target {
            None => self.hot_active = false,
            Some(t) if !self.is_target_in_pool(t) => self.clear_hot_target(),
            _ => {}
        }
    }

    /// `PokeCastingTarget`: whether there is a target to heal. `dont_heal_of_front` is the casting target's
    /// `DontHealMeBefore()`; `view` gives the mobs for the sort.
    pub fn poke_casting_target(
        &mut self,
        now: u64,
        dont_heal_of_front: Option<u64>,
        view: &dyn Fn(u16) -> Option<MobView>,
    ) -> bool {
        if self.hot_target.is_some() && self.hot_active {
            return true;
        }
        if !self.is_active {
            return false;
        }
        if now < self.next_poke_time_ms {
            if dont_heal_of_front.is_some_and(|d| d > now) {
                self.next_poke_time_ms = now;
            } else {
                return self.active_heal_target;
            }
        }
        self.next_poke_time_ms = now.wrapping_add(u64::from(POKE_PROPAGATION_DELAY));
        if self
            .healing_stats_begin_ms
            .wrapping_add(u64::from(HEALING_STATS_RESET_INTERVAL))
            <= now
        {
            self.start_new_target_healing_stats_cycle(now);
        }
        self.casting_target_poke = false;
        self.bias_targets(now, view);
        self.active_heal_target
    }

    /// `healable_target(use_class_at, critical_only)`: whether the front target needs a heal.
    fn healable_target(
        &self,
        now: u64,
        view: &dyn Fn(u16) -> Option<MobView>,
        use_class_at: bool,
        critical_only: bool,
        berserker_frenzy_end: f32,
    ) -> bool {
        let Some(&front) = self.target_pool.first() else {
            return false;
        };
        let Some(t) = view(front) else {
            return false;
        };
        if t.dont_heal_before > now || t.dead {
            return false;
        }
        let armor = class_armor_type(t.class);
        let (critical, safe) = if use_class_at {
            (
                self.critical_hp_ratio[usize::from(armor)],
                self.safe_hp_ratio[usize::from(armor)],
            )
        } else {
            (CRITICAL_HP_RATIO_BASE, SAFE_HP_RATIO_BASE)
        };
        if critical_only && t.hp > critical {
            return false;
        }
        if t.hp > safe {
            return false;
        }
        if t.berserk && matches!(t.class, 1 | 16) && t.hp <= berserker_frenzy_end && t.hp > critical
        {
            return false;
        }
        true
    }

    /// `bias_targets`: puts the target to heal first. `view` reads a target mob; one it cannot read (gone, not a
    /// valid target mob type) is taken out of the pool.
    pub fn bias_targets(&mut self, now: u64, view: &dyn Fn(u16) -> Option<MobView>) {
        self.bias_targets_with(now, view, self.frenzy_end);
    }

    /// [`Self::bias_targets`] with `Combat:BerserkerFrenzyEnd` given.
    pub fn bias_targets_with(
        &mut self,
        now: u64,
        view: &dyn Fn(u16) -> Option<MobView>,
        frenzy_end: f32,
    ) {
        if self.target_pool.is_empty() {
            self.casting_target_poke = true;
            self.active_heal_target = false;
            return;
        }
        self.target_pool.retain(|&id| view(id).is_some());
        let v = |id: u16| view(id).unwrap_or_default();
        let this = self.clone();
        let tank = |t: &MobView| t.tank;
        let healer = |t: &MobView| is_member_class(t.class);
        // the sorts' predicates (heal_rotation.cpp:bias_targets)
        let alive = |l: &MobView, r: &MobView| !l.dead && !r.dead;
        let gt_alive = |l: &MobView, r: &MobView| !l.dead && r.dead;
        let eq_ready =
            |l: &MobView, r: &MobView| l.dont_heal_before <= now && r.dont_heal_before <= now;
        let gt_ready =
            |l: &MobView, r: &MobView| l.dont_heal_before <= now && r.dont_heal_before > now;
        let lt_hp = |l: &MobView, r: &MobView| l.hp < r.hp;
        let lt_arm =
            |l: &MobView, r: &MobView| class_armor_type(l.class) < class_armor_type(r.class);
        let eq_arm =
            |l: &MobView, r: &MobView| class_armor_type(l.class) == class_armor_type(r.class);
        let crit = |t: &MobView| this.critical_hp_ratio[usize::from(class_armor_type(t.class))];
        let safe = |t: &MobView| this.safe_hp_ratio[usize::from(class_armor_type(t.class))];
        let eq_atcrit = |l: &MobView, r: &MobView| l.hp <= crit(l) && r.hp <= crit(r);
        let gt_atcrit = |l: &MobView, r: &MobView| l.hp <= crit(l) && r.hp > crit(r);
        let eq_atwound = |l: &MobView, r: &MobView| l.hp <= safe(l) && r.hp <= safe(r);
        let gt_atwound = |l: &MobView, r: &MobView| l.hp <= safe(l) && r.hp > safe(r);

        // sorts the pool by the predicate (the common head of every sort: alive, then ready, then the tail)
        let sort_by = |pool: &mut Vec<u16>, tail: &dyn Fn(&MobView, &MobView) -> bool| {
            let comp = |a: &u16, b: &u16| {
                let (l, r) = (v(*a), v(*b));
                gt_alive(&l, &r)
                    || (alive(&l, &r) && gt_ready(&l, &r))
                    || (alive(&l, &r) && eq_ready(&l, &r) && tail(&l, &r))
            };
            *pool = list_sort(std::mem::take(pool), &comp);
        };
        let front_is = |s: &HealRotation, f: &dyn Fn(&MobView) -> bool| {
            s.target_pool.first().is_some_and(|&id| f(&v(id)))
        };

        if self.target_pool.len() > 1 && !self.casting_target_poke && !self.adaptive_targeting {
            // standard behavior
            let mut pool = std::mem::take(&mut self.target_pool);
            sort_by(&mut pool, &|l, r| {
                (tank(l) && !tank(r)) || (tank(l) && tank(r) && lt_hp(l, r))
            });
            self.target_pool = pool;
            let ok =
                |s: &Self, ua: bool, co: bool| s.healable_target(now, view, ua, co, frenzy_end);
            'std: {
                if front_is(self, &tank) && ok(self, false, false) {
                    break 'std;
                }
                let mut pool = std::mem::take(&mut self.target_pool);
                sort_by(&mut pool, &|l, r| {
                    (healer(l) && !healer(r)) || (healer(l) && healer(r) && lt_hp(l, r))
                });
                self.target_pool = pool;
                if front_is(self, &healer) && ok(self, false, false) {
                    break 'std;
                }
                let mut pool = std::mem::take(&mut self.target_pool);
                sort_by(&mut pool, &lt_hp);
                self.target_pool = pool;
            }
        } else if self.target_pool.len() > 1 && !self.casting_target_poke && self.adaptive_targeting
        {
            let this2 = this.clone();
            let freq = |id: u16| this2.heal_frequency(id, now);
            let xfreq = |id: u16| this2.extended_heal_frequency(id, now);
            let cnt = |id: u16| this2.heal_count(id);
            let xcnt = |id: u16| this2.extended_heal_count(id);
            let ok =
                |s: &Self, ua: bool, co: bool| s.healable_target(now, view, ua, co, frenzy_end);
            // (the id based predicates need the ids: sort with a comparison over ids)
            let sort_ids = |pool: &mut Vec<u16>, tail: &dyn Fn(u16, u16) -> bool| {
                let comp = |a: &u16, b: &u16| {
                    let (l, r) = (v(*a), v(*b));
                    gt_alive(&l, &r)
                        || (alive(&l, &r) && gt_ready(&l, &r))
                        || (alive(&l, &r) && eq_ready(&l, &r) && tail(*a, *b))
                };
                *pool = list_sort(std::mem::take(pool), &comp);
            };
            'ad: {
                let mut pool = std::mem::take(&mut self.target_pool);
                sort_ids(&mut pool, &|a, b| freq(a) > freq(b));
                self.target_pool = pool;
                if ok(self, true, true) {
                    break 'ad;
                }
                let mut pool = std::mem::take(&mut self.target_pool);
                sort_ids(&mut pool, &|a, b| cnt(a) > cnt(b));
                self.target_pool = pool;
                if ok(self, true, true) {
                    break 'ad;
                }
                let mut pool = std::mem::take(&mut self.target_pool);
                sort_by(&mut pool, &|l, r| {
                    (tank(l) && !tank(r)) || (tank(l) && tank(r) && lt_hp(l, r))
                });
                self.target_pool = pool;
                if front_is(self, &tank) && ok(self, true, true) {
                    break 'ad;
                }
                let mut pool = std::mem::take(&mut self.target_pool);
                sort_by(&mut pool, &|l, r| {
                    (healer(l) && !healer(r)) || (healer(l) && healer(r) && lt_hp(l, r))
                });
                self.target_pool = pool;
                if front_is(self, &healer) && ok(self, true, true) {
                    break 'ad;
                }
                let mut pool = std::mem::take(&mut self.target_pool);
                sort_by(&mut pool, &|l, r| {
                    gt_atcrit(l, r)
                        || (eq_atcrit(l, r) && lt_arm(l, r))
                        || (eq_atcrit(l, r) && eq_arm(l, r) && lt_hp(l, r))
                });
                self.target_pool = pool;
                if ok(self, true, true) {
                    break 'ad;
                }
                let mut pool = std::mem::take(&mut self.target_pool);
                sort_ids(&mut pool, &|a, b| xfreq(a) > xfreq(b));
                self.target_pool = pool;
                if ok(self, true, false) {
                    break 'ad;
                }
                let mut pool = std::mem::take(&mut self.target_pool);
                sort_ids(&mut pool, &|a, b| xcnt(a) > xcnt(b));
                self.target_pool = pool;
                if ok(self, true, false) {
                    break 'ad;
                }
                let mut pool = std::mem::take(&mut self.target_pool);
                sort_by(&mut pool, &|l, r| {
                    gt_atwound(l, r)
                        || (eq_atwound(l, r) && lt_arm(l, r))
                        || (eq_atwound(l, r) && eq_arm(l, r) && lt_hp(l, r))
                });
                self.target_pool = pool;
                if ok(self, true, false) {
                    break 'ad;
                }
                let mut pool = std::mem::take(&mut self.target_pool);
                sort_by(&mut pool, &lt_hp);
                self.target_pool = pool;
            }
        }
        self.active_heal_target = self.healable_target(now, view, false, false, frenzy_end);
        if !self.active_heal_target {
            self.active_heal_target = self.healable_target(now, view, true, false, frenzy_end);
        }
        self.casting_target_poke = true;
    }
}

/// The rotations of the zone and who holds them (`m_member_of_heal_rotation` of a bot, `m_target_of_heal_rotation` of a
/// mob).
#[derive(Default)]
pub struct HealRotations {
    next_id: u32,
    by_id: HashMap<u32, HealRotation>,
    member_of: HashMap<u16, u32>,
    target_of: HashMap<u16, u32>,
}

impl HealRotations {
    pub fn get(&self, id: u32) -> Option<&HealRotation> {
        self.by_id.get(&id)
    }

    pub fn by_id_mut(&mut self, id: u32) -> Option<&mut HealRotation> {
        self.by_id.get_mut(&id)
    }

    pub fn member_of(&self, bot: u16) -> Option<u32> {
        self.member_of.get(&bot).copied()
    }

    pub fn target_of(&self, mob: u16) -> Option<u32> {
        self.target_of.get(&mob).copied()
    }

    /// The rotation goes when nothing holds it (the last `shared_ptr`).
    fn gc(&mut self, id: u32) {
        let held =
            self.member_of.values().any(|&r| r == id) || self.target_of.values().any(|&r| r == id);
        if !held {
            self.by_id.remove(&id);
        }
    }
}

impl Server {
    /// What a mob in the zone is to the rotation, None for one that is gone or is not a heal rotation target type
    /// (`IsHealRotationTargetMobType`: a client, a bot, or the pet of a client or bot).
    pub fn heal_rotation_view(&self, id: u16) -> Option<MobView> {
        let is_client = self.entity.clients.contains_key(&id);
        let npc = self.entity.npcs.get(&id);
        let is_bot = npc.is_some_and(|n| n.bot.is_some());
        let owner = self.pet_owner_of(id);
        let pet_ok = owner.is_some_and(|o| {
            self.entity.clients.contains_key(&o)
                || self.entity.npcs.get(&o).is_some_and(|n| n.bot.is_some())
        });
        if !(is_client || is_bot || pet_ok) {
            return None;
        }
        let class = self.entity.mob_ref(id)?.class_;
        // (a dead client has no combat `Mob`: its ratio is 0)
        let hp = self.spell_mob(id).map_or(0.0, |m| m.hp_ratio);
        let dead = self.heal_rotation_is_dead(id);
        let name = self.mob_latin1_name(id).unwrap_or_default();
        let tank = (is_client || is_bot)
            && self
                .groups
                .get_group_by_client_name(&name)
                .is_some_and(|g| g.roles.main_tank.eq_ignore_ascii_case(&name));
        let berserk = self
            .entity
            .clients
            .get(&id)
            .is_some_and(|c| c.combat.berserk);
        Some(MobView {
            class,
            dead,
            dont_heal_before: self.ai_gates.get(&id).map_or(0, |g| g.heal),
            hp,
            tank,
            berserk,
        })
    }

    /// `GetAppearance() == eaDead`
    fn heal_rotation_is_dead(&self, id: u16) -> bool {
        if let Some(c) = self.entity.clients.get(&id) {
            return c.combat.dead || c.combat.appearance == crate::npc::EA_DEAD;
        }
        self.entity
            .npcs
            .get(&id)
            .is_some_and(|n| n.appearance == crate::npc::EA_DEAD)
    }

    fn hr_class_of(&self, id: u16) -> Option<u8> {
        self.entity.mob_ref(id).map(|m| m.class_)
    }

    pub(crate) fn hr_rotation(&mut self, id: u32) -> Option<&mut HealRotation> {
        self.heal_rotations.by_id.get_mut(&id)
    }

    /// A mob leaves the zone: `Bot::~Bot` (`LeaveHealRotationMemberPool`) and `Mob::~Mob`
    /// (`LeaveHealRotationTargetPool`).
    pub(crate) fn heal_rotation_entity_gone(&mut self, id: u16) {
        if self.heal_rotations.member_of.contains_key(&id) {
            self.bot_leave_heal_rotation_member_pool(id);
        }
        if self.heal_rotations.target_of.contains_key(&id) {
            self.mob_leave_heal_rotation_target_pool(id);
        }
    }

    /// `Bot::CreateHealRotation(interval_ms, fast_heals, adaptive_targeting, casting_override)`
    pub fn bot_create_heal_rotation(
        &mut self,
        bot: u16,
        interval_ms: u32,
        fast_heals: bool,
        adaptive_targeting: bool,
        casting_override: bool,
    ) -> bool {
        if self.heal_rotations.member_of.contains_key(&bot) {
            return false;
        }
        let Some(class) = self.hr_class_of(bot) else {
            return false;
        };
        if !is_member_class(class) {
            return false;
        }
        let id = self.heal_rotations.next_id;
        self.heal_rotations.next_id += 1;
        let now = crate::timer::current_time64();
        self.heal_rotations.by_id.insert(
            id,
            HealRotation::new(
                bot,
                now,
                interval_ms,
                fast_heals,
                adaptive_targeting,
                casting_override,
            ),
        );
        self.heal_rotations.member_of.insert(bot, id);
        true
    }

    /// `Bot::DestroyHealRotation`
    pub fn bot_destroy_heal_rotation(&mut self, bot: u16) -> bool {
        let Some(id) = self.heal_rotations.member_of(bot) else {
            return true;
        };
        self.hr_clear_target_pool(id);
        self.hr_clear_member_pool(id);
        self.heal_rotations.member_of(bot).is_none()
    }

    /// `Bot::JoinHealRotationMemberPool(rotation)`
    pub fn bot_join_heal_rotation_member_pool(&mut self, bot: u16, rotation: u32) -> bool {
        if self.heal_rotations.member_of.contains_key(&bot)
            || !self.heal_rotations.by_id.contains_key(&rotation)
        {
            return false;
        }
        let Some(class) = self.hr_class_of(bot) else {
            return false;
        };
        if !is_member_class(class) {
            return false;
        }
        let max = self.rules.i("Bots:HealRotationMaxMembers").max(0) as usize;
        let classes: HashMap<u16, u8> = self
            .entity
            .npcs
            .iter()
            .map(|(&i, n)| (i, n.mob.class_))
            .collect();
        let (added, consume) = {
            let Some(r) = self.heal_rotations.by_id.get_mut(&rotation) else {
                return false;
            };
            r.add_member(bot, class, max, &|i| classes.get(&i).copied())
        };
        if consume {
            self.hr_clear_target_pool(rotation);
        }
        if !added {
            return false;
        }
        self.heal_rotations.member_of.insert(bot, rotation);
        true
    }

    /// `Bot::LeaveHealRotationMemberPool`
    pub fn bot_leave_heal_rotation_member_pool(&mut self, bot: u16) -> bool {
        let Some(id) = self.heal_rotations.member_of.get(&bot).copied() else {
            return true;
        };
        let classes: HashMap<u16, u8> = self
            .entity
            .npcs
            .iter()
            .map(|(&i, n)| (i, n.mob.class_))
            .collect();
        let consume = self
            .hr_rotation(id)
            .map(|r| r.remove_member(bot, &|i| classes.get(&i).copied()).1)
            .unwrap_or(false);
        if consume {
            self.hr_clear_target_pool(id);
        }
        self.heal_rotations.member_of.remove(&bot);
        self.heal_rotations.gc(id);
        true
    }

    /// `Mob::JoinHealRotationTargetPool(rotation)`
    pub fn mob_join_heal_rotation_target_pool(&mut self, mob: u16, rotation: u32) -> bool {
        if self.heal_rotations.target_of.contains_key(&mob)
            || !self.heal_rotations.by_id.contains_key(&rotation)
            || self.heal_rotation_view(mob).is_none()
        {
            return false;
        }
        let max = self.rules.i("Bots:HealRotationMaxTargets").max(0) as usize;
        let classes: HashMap<u16, u8> = self
            .entity
            .npcs
            .iter()
            .map(|(&i, n)| (i, n.mob.class_))
            .collect();
        let (added, consume) = self
            .hr_rotation(rotation)
            .map(|r| r.add_target(mob, max, &|i| classes.get(&i).copied()))
            .unwrap_or((false, false));
        if consume {
            self.hr_clear_target_pool(rotation);
        }
        if !added {
            return false;
        }
        self.heal_rotations.target_of.insert(mob, rotation);
        true
    }

    /// `Mob::LeaveHealRotationTargetPool`
    pub fn mob_leave_heal_rotation_target_pool(&mut self, mob: u16) -> bool {
        let Some(id) = self.heal_rotations.target_of.get(&mob).copied() else {
            return true;
        };
        let now = crate::timer::current_time64();
        let classes: HashMap<u16, u8> = self
            .entity
            .npcs
            .iter()
            .map(|(&i, n)| (i, n.mob.class_))
            .collect();
        let frenzy_end = self.rules.i("Combat:BerserkerFrenzyEnd") as f32;
        let views: HashMap<u16, MobView> = self
            .heal_rotations
            .get(id)
            .map(|r| {
                r.target_pool
                    .iter()
                    .filter_map(|&t| self.heal_rotation_view(t).map(|v| (t, v)))
                    .collect()
            })
            .unwrap_or_default();
        let consume = self
            .hr_rotation(id)
            .map(|r| {
                let (_, c) = r.remove_target_with(
                    mob,
                    now,
                    &|i| views.get(&i).copied(),
                    &|i| classes.get(&i).copied(),
                    frenzy_end,
                );
                c
            })
            .unwrap_or(false);
        if consume {
            self.hr_clear_target_pool(id);
        }
        self.heal_rotations.target_of.remove(&mob);
        self.heal_rotations.gc(id);
        true
    }

    /// `HealRotation::ClearTargetPool`: every target leaves.
    pub fn hr_clear_target_pool(&mut self, id: u32) -> bool {
        let targets = match self.hr_rotation(id) {
            Some(r) => {
                r.clear_target_pool_head();
                r.target_pool.clone()
            }
            None => return true,
        };
        for t in targets {
            self.mob_leave_heal_rotation_target_pool(t);
        }
        // (the rotation may be gone with its last holder)
        self.hr_rotation(id)
            .is_none_or(|r| r.clear_target_pool_tail())
    }

    /// `HealRotation::ClearMemberPool`: the targets and every member leave.
    pub fn hr_clear_member_pool(&mut self, id: u32) -> bool {
        let members = match self.hr_rotation(id) {
            Some(r) => {
                r.clear_member_pool_head();
                r.member_pool.clone()
            }
            None => return true,
        };
        self.hr_clear_target_pool(id);
        for m in members {
            self.bot_leave_heal_rotation_member_pool(m);
        }
        true
    }

    // ---- the bot's questions ------------------------------------------------------------------------------------

    fn hr_of_bot(&self, bot: u16) -> Option<&HealRotation> {
        self.heal_rotations
            .member_of(bot)
            .and_then(|id| self.heal_rotations.get(id))
    }

    /// `Bot::UseHealRotationFastHeals`
    pub fn bot_use_heal_rotation_fast_heals(&self, bot: u16) -> bool {
        self.hr_of_bot(bot).is_some_and(|r| r.fast_heals)
    }

    /// `Bot::UseHealRotationAdaptiveTargeting`
    pub fn bot_use_heal_rotation_adaptive_targeting(&self, bot: u16) -> bool {
        self.hr_of_bot(bot).is_some_and(|r| r.adaptive_targeting)
    }

    /// `Bot::IsHealRotationActive`
    pub fn bot_is_heal_rotation_active(&self, bot: u16) -> bool {
        self.hr_of_bot(bot).is_some_and(|r| r.is_active())
    }

    /// `Bot::IsHealRotationReady`
    pub fn bot_is_heal_rotation_ready(&self, bot: u16) -> bool {
        let now = crate::timer::current_time64();
        self.hr_of_bot(bot).is_some_and(|r| r.casting_ready(now))
    }

    /// `Bot::IsHealRotationCaster`: the bot is the rotation's casting member
    pub fn bot_is_heal_rotation_caster(&mut self, bot: u16) -> bool {
        let Some(id) = self.heal_rotations.member_of(bot) else {
            return false;
        };
        self.hr_rotation(id).and_then(|r| r.casting_member()) == Some(bot)
    }

    /// `Bot::HealRotationPokeTarget`
    pub fn bot_heal_rotation_poke_target(&mut self, bot: u16) -> bool {
        let Some(id) = self.heal_rotations.member_of(bot) else {
            return false;
        };
        let now = crate::timer::current_time64();
        let frenzy_end = self.rules.i("Combat:BerserkerFrenzyEnd") as f32;
        let (pool, front) = match self.heal_rotations.get(id) {
            Some(r) => (r.target_pool.clone(), r.casting_target()),
            None => return false,
        };
        let views: HashMap<u16, MobView> = pool
            .iter()
            .filter_map(|&t| self.heal_rotation_view(t).map(|v| (t, v)))
            .collect();
        let dont_heal = front.and_then(|f| views.get(&f).map(|v| v.dont_heal_before));
        self.hr_rotation(id).is_some_and(|r| {
            r.poke_casting_target_with(now, dont_heal, &|i| views.get(&i).copied(), frenzy_end)
        })
    }

    /// `Bot::HealRotationTarget`
    pub fn bot_heal_rotation_target(&self, bot: u16) -> Option<u16> {
        self.hr_of_bot(bot).and_then(|r| r.casting_target())
    }

    /// `Bot::AdvanceHealRotation(use_interval)`
    pub fn bot_advance_heal_rotation(&mut self, bot: u16, use_interval: bool) -> bool {
        let Some(id) = self.heal_rotations.member_of(bot) else {
            return false;
        };
        let now = crate::timer::current_time64();
        self.hr_rotation(id)
            .is_some_and(|r| r.advance_rotation(use_interval, now))
    }

    /// `Bot::IsMyHealRotationSet`
    pub fn bot_is_my_heal_rotation_set(&mut self, bot: u16) -> bool {
        let Some(id) = self.heal_rotations.member_of(bot) else {
            return false;
        };
        let now = crate::timer::current_time64();
        let (ok, casting) = match self.heal_rotations.by_id.get_mut(&id) {
            Some(r) => (
                (r.is_active() || r.is_hot_active())
                    && r.casting_ready(now)
                    && r.casting_member() == Some(bot),
                r.member_is_casting(bot),
            ),
            None => return false,
        };
        ok && !casting && self.bot_heal_rotation_poke_target(bot)
    }

    /// `Bot::AmICastingForHealRotation`
    pub fn bot_am_i_casting_for_heal_rotation(&self, bot: u16) -> bool {
        self.hr_of_bot(bot)
            .is_some_and(|r| r.member_is_casting(bot))
    }

    /// `Bot::SetMyCastingForHealRotation(flag)`
    pub fn bot_set_my_casting_for_heal_rotation(&mut self, bot: u16, flag: bool) {
        if let Some(id) = self.heal_rotations.member_of(bot)
            && let Some(r) = self.hr_rotation(id)
        {
            r.set_member_is_casting(bot, flag);
        }
    }
}

/// What `CheckIfCasting` does about the heal rotation of a bot that is casting.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HrCasting {
    /// the cast was interrupted (a casting override): `CheckIfCasting` goes on (and returns false)
    Interrupted,
    /// the member casts for the rotation: the rotation advanced, `CheckIfCasting` returns true
    CastingForRotation,
    /// nothing of the rotation's: the rest of `CheckIfCasting`
    Other,
}

impl Server {
    /// `Bot::GetFirstBotSpellForSingleTargetHeal(caster, tar, spell_type)` (botspellsai.cpp:1297)
    pub fn bot_first_single_target_heal(
        &mut self,
        bot: u16,
        tar: u16,
        spell_type: u16,
    ) -> super::spells::selectors::BotSpellPick {
        self.bot_best_single_heal(
            bot,
            tar,
            spell_type,
            0,
            "is_regular_single_target_heal_spell",
        )
    }

    /// `Bot::AIHealRotation(tar, use_fast_heals)` (botspellsai.cpp:830): the heal of the rotation on its target.
    pub fn bot_ai_heal_rotation(
        &mut self,
        bot: u16,
        tar: Option<u16>,
        use_fast_heals: bool,
    ) -> bool {
        use super::spells::types as t;
        let Some(tar) = tar else {
            return false;
        };
        let (has_spells, level) = match self.entity.npcs.get(&bot) {
            Some(n) => (
                n.bot.as_deref().is_some_and(|b| b.spell_ai.has_spells()),
                n.mob.level,
            ),
            None => return false,
        };
        if !has_spells {
            return false;
        }
        if self.heal_rotation_is_dead(tar) {
            let feigned = self
                .entity
                .clients
                .get(&tar)
                .is_some_and(|c| c.combat.feigned);
            let is_bot = self.entity.npcs.get(&tar).is_some_and(|n| n.bot.is_some());
            if !(feigned || is_bot) {
                return false;
            }
        }
        let valid = |p: &super::spells::selectors::BotSpellPick| p.spell_id != 0;
        let mut pick;
        if use_fast_heals {
            pick = self.bot_best_single_heal(
                bot,
                tar,
                t::REGULAR_HEAL,
                0,
                "is_regular_single_target_heal_spell",
            );
            if !valid(&pick) {
                pick =
                    self.bot_best_single_heal(bot, tar, t::REGULAR_HEAL, 0, "is_fast_heal_spell");
            }
        } else {
            pick = self.bot_best_percentage_heal(bot, tar, t::COMPLETE_HEAL);
            if !valid(&pick) {
                pick = self.bot_best_single_heal(
                    bot,
                    tar,
                    t::REGULAR_HEAL,
                    0,
                    "is_regular_single_target_heal_spell",
                );
            }
            if !valid(&pick) {
                pick = self.bot_first_single_target_heal(bot, tar, t::REGULAR_HEAL);
            }
            if !valid(&pick) {
                pick = self.bot_first_spell_by_type(bot, t::REGULAR_HEAL);
            }
        }
        let Some(spell) = self
            .spells
            .get(pick.spell_id)
            .cloned()
            .filter(|_| valid(&pick))
        else {
            return false;
        };
        // ST_GroupTeleport 3, ST_Target 5
        if !(matches!(spell.formula.target_type, 3 | 5) || tar == bot)
            && !self.can_buff_stack(tar, &spell, level, true)
        {
            return false;
        }
        let mut casted = false;
        if self.bot_is_valid_spell_range(bot, pick.spell_id, tar) {
            // (the `DontHealMeBefore` out value goes to a local upstream and is not kept)
            casted = self
                .bot_ai_do_spell_cast(
                    bot,
                    pick.spell_index as usize,
                    tar,
                    i32::from(pick.mana_cost),
                )
                .is_some();
        }
        if casted {
            let text = format!(
                "Casting {} on {}, please stay in range!",
                spell.name,
                self.bot_clean_name(tar)
            );
            self.bot_raid_group_say(bot, &text);
        }
        casted
    }

    /// `Bot::HealRotationChecks` (bot.cpp:3350)
    pub fn bot_heal_rotation_checks(&mut self, bot: u16) {
        if !self.bot_is_my_heal_rotation_set(bot) {
            return;
        }
        let target = self.bot_heal_rotation_target(bot);
        let fast = self.bot_use_heal_rotation_fast_heals(bot);
        if self.bot_ai_heal_rotation(bot, target, fast) {
            self.bot_set_my_casting_for_heal_rotation(bot, true);
            if let (Some(id), Some(t)) = (self.heal_rotations.member_of(bot), target) {
                let now = crate::timer::current_time64();
                if let Some(r) = self.hr_rotation(id) {
                    r.update_target_healing_stats(t, now);
                }
            }
            self.bot_advance_heal_rotation(bot, true);
        } else {
            self.bot_set_my_casting_for_heal_rotation(bot, false);
            self.bot_advance_heal_rotation(bot, false);
        }
    }

    /// The heal rotation part of `Bot::CheckIfCasting` (bot.cpp:3377) for a bot that is casting.
    pub fn bot_heal_rotation_check_if_casting(&mut self, bot: u16) -> HrCasting {
        let Some(id) = self.heal_rotations.member_of(bot) else {
            return HrCasting::Other;
        };
        let now = crate::timer::current_time64();
        let (override_ok, casting_for) = match self.heal_rotations.by_id.get_mut(&id) {
            Some(r) => (
                r.casting_override
                    && r.casting_target().is_some()
                    && r.casting_ready(now)
                    && r.casting_member() == Some(bot)
                    && !r.member_is_casting(bot),
                r.member_is_casting(bot) && r.casting_member() == Some(bot),
            ),
            None => return HrCasting::Other,
        };
        if override_ok {
            self.bot_interrupt_spell(bot);
            return HrCasting::Interrupted;
        }
        if casting_for {
            self.bot_advance_heal_rotation(bot, false);
            return HrCasting::CastingForRotation;
        }
        HrCasting::Other
    }

    /// `CheckIfCasting` for a bot that is not casting: a member that is not casting says so.
    pub fn bot_heal_rotation_not_casting(&mut self, bot: u16) {
        self.bot_set_my_casting_for_heal_rotation(bot, false);
    }

    /// The heal rotation part of `Bot::CheckIfIncapacitated` (bot.cpp:3421).
    pub fn bot_heal_rotation_incapacitated(&mut self, bot: u16) {
        let mine = self.bot_is_my_heal_rotation_set(bot);
        let casting_for =
            self.bot_am_i_casting_for_heal_rotation(bot) && self.bot_is_heal_rotation_caster(bot);
        if mine || casting_for {
            self.bot_advance_heal_rotation(bot, false);
            self.bot_set_my_casting_for_heal_rotation(bot, false);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `std::list::sort` of libstdc++ (g++ 13) with a comparison that is no strict weak ordering: the same order.
    #[test]
    fn list_sort_is_the_libstdcxx_merge_sort() {
        let golden = [
            "2: 48 11",
            "3: 85 48 11",
            "4: 85 48 11 21",
            "5: 58 85 48 11 21",
            "6: 58 95 85 48 11 21",
            "7: 85 48 31 11 21 58 95",
            "8: 85 48 31 11 68 21 58 95",
            "9: 4 85 48 31 11 68 21 58 95",
            "10: 41 4 85 48 31 11 68 21 58 95",
            "11: 85 78 41 4 48 31 11 68 21 58 95",
            "12: 85 78 41 4 48 14 31 11 68 21 58 95",
            "13: 51 85 78 41 4 48 14 31 11 68 21 58 95",
            "14: 51 88 85 78 41 4 48 14 31 11 68 21 58 95",
            "15: 85 78 41 48 31 24 11 68 21 58 95 4 14 51 88",
            "16: 85 78 41 48 31 24 11 68 21 58 95 4 61 14 51 88",
            "17: 85 78 41 48 98 31 24 11 68 21 58 95 4 61 14 51 88",
            "18: 85 78 41 48 98 31 24 34 11 68 21 58 95 4 61 14 51 88",
            "19: 85 78 41 48 98 31 24 71 34 11 68 21 58 95 4 61 14 51 88",
            "20: 85 78 41 48 98 31 24 71 34 11 7 68 21 58 95 4 61 14 51 88",
            "21: 85 78 41 48 98 44 31 24 71 34 11 7 68 21 58 95 4 61 14 51 88",
            "22: 85 78 41 48 98 44 81 31 24 71 34 11 7 68 21 58 95 4 61 14 51 88",
            "23: 85 78 41 48 31 24 17 11 98 44 68 21 58 95 4 61 14 51 88 81 71 34 7",
            "24: 85 78 41 48 31 24 17 11 54 98 44 68 21 58 95 4 61 14 51 88 81 71 34 7",
            "25: 85 78 41 48 91 31 24 17 11 54 98 44 68 21 58 95 4 61 14 51 88 81 71 34 7",
            "26: 85 78 41 48 91 31 24 17 11 54 98 44 68 21 58 27 95 4 61 14 51 88 81 71 34 7",
            "27: 85 78 41 48 91 31 24 17 11 54 98 68 21 64 58 95 4 44 61 14 51 27 88 81 71 34 7",
            "28: 85 78 41 48 91 31 24 17 11 54 98 68 21 64 58 95 4 44 61 14 51 27 88 81 71 34 0 7",
            "29: 85 78 41 48 91 37 31 24 17 11 54 98 68 21 64 58 95 4 44 61 14 51 27 88 81 71 34 0 7",
            "30: 85 78 41 48 91 37 74 31 24 17 11 54 98 68 21 64 58 95 4 44 61 14 51 27 88 81 71 34 0 7",
            "31: 85 78 41 48 31 24 17 11 54 68 10 91 98 21 58 95 4 44 61 14 51 88 81 37 74 71 64 27 34 0 7",
            "32: 85 78 41 48 31 24 17 11 54 68 10 47 91 98 21 58 95 4 44 61 14 51 88 81 37 74 71 64 27 34 0 7",
            "33: 85 78 41 48 84 31 24 17 11 54 68 10 47 91 98 21 58 95 4 44 61 14 51 88 81 37 74 71 64 27 34 0 7",
            "34: 85 78 41 48 84 31 24 17 20 11 54 68 10 47 91 98 21 58 95 4 44 61 14 51 88 81 37 74 71 64 27 34 0 7",
            "35: 85 78 41 48 84 31 24 17 57 20 11 54 68 10 47 91 98 21 58 95 4 44 61 14 51 88 81 37 74 71 64 27 34 0 7",
            "36: 85 78 41 48 84 31 24 17 57 20 94 11 54 68 10 47 91 98 21 58 95 4 44 61 14 51 88 81 37 74 71 64 27 34 0 7",
            "37: 85 78 41 48 84 30 31 24 17 57 20 94 11 54 68 10 47 91 98 21 58 95 4 44 61 14 51 88 81 37 74 71 64 27 34 0 7",
            "38: 85 78 41 48 84 30 67 31 24 17 57 20 94 11 54 68 10 47 91 98 21 58 95 4 44 61 14 51 88 81 37 74 71 64 27 34 0 7",
            "39: 85 78 41 48 31 24 17 3 11 84 30 54 68 67 10 47 91 98 21 57 58 20 94 95 4 44 61 14 51 88 81 37 74 71 64 27 34 0 7",
            "40: 85 78 41 48 31 24 17 3 11 40 84 30 54 68 67 10 47 91 98 21 57 58 20 94 95 4 44 61 14 51 88 81 37 74 71 64 27 34 0 7",
        ];
        for line in golden {
            let (n, rest) = line.split_once(':').unwrap();
            let n: i64 = n.parse().unwrap();
            let items: Vec<i64> = (0..n).map(|i| (i * 37 + 11) % 101).collect();
            let sorted = list_sort(items, &|a, b| (a * 31 + b * 17) % 7 < 3);
            let want: Vec<i64> = rest
                .split_whitespace()
                .map(|v| v.parse().unwrap())
                .collect();
            assert_eq!(sorted, want, "n = {n}");
        }
    }

    async fn cleric() -> (Server, u16, u16) {
        let (mut s, owner, _npc) = crate::spell_effects::tests::zone_fixture();
        s.entity.clients.get_mut(&owner).unwrap().character_id = 42;
        let row = eq_db_repos::tables::bot_data::BotData {
            bot_id: 8,
            owner_id: 42,
            spells_id: 3001,
            name: "Healbot".into(),
            class_: 2,
            race: 2,
            level: 20,
            hp: 500,
            mana: 100,
            ..Default::default()
        };
        let n = crate::bot::spawn::bot_from_data(&row, None);
        let bot = s.bot_spawn(n, owner).await.unwrap();
        (s, bot, owner)
    }

    /// heal_rotation.cpp and bot.cpp:8022-8180: a cleric creates a rotation, joins its target pool, the rotation starts,
    /// the poke finds the wounded target, and the checks heal it, count it and advance the rotation by its interval.
    #[tokio::test]
    async fn a_rotation_heals_its_wounded_target() {
        use crate::bot::spells::list::{BotSpell, BotSpellLists, assign_spells_to_types};
        use crate::bot::spells::settings::category as c;
        use crate::bot::spells::types as t;
        let (mut s, bot, owner) = cleric().await;
        crate::timer::set_for_test(11_000);
        assert!(s.bot_create_heal_rotation(bot, 5000, false, false, false));
        assert!(
            !s.bot_create_heal_rotation(bot, 5000, false, false, false),
            "already a member"
        );
        let rid = s.heal_rotations.member_of(bot).unwrap();
        assert!(s.mob_join_heal_rotation_target_pool(bot, rid));
        assert!(
            !s.mob_join_heal_rotation_target_pool(bot, rid),
            "already a target"
        );
        assert!(s.mob_join_heal_rotation_target_pool(owner, rid));
        assert!(s.hr_rotation(rid).unwrap().start());
        // the bot is the more wounded of the two healers (the fixture's druid owner is at 13%): it is first
        {
            let n = s.entity.npcs.get_mut(&bot).unwrap();
            n.max_hp = 500;
            n.current_hp = 5;
            n.mob.mana = 100;
        }
        assert!(s.bot_heal_rotation_poke_target(bot));
        assert_eq!(s.bot_heal_rotation_target(bot), Some(bot));
        // a regular heal in the cleric's list
        let mut heal = crate::spell_effects::tests::spell(990, 0, 400, 0, false);
        heal.range = 1000.0;
        heal.formula.mana = 10;
        heal.formula.target_type = 5;
        heal.formula.cast_time = 3000;
        heal.formula.good_effect = 1;
        s.spells.insert_for_test(heal);
        let lists = BotSpellLists {
            spells: vec![BotSpell {
                spellid: 990,
                r#type: u32::from(t::REGULAR_HEAL),
                manacost: -1,
                priority: 1,
                recast_delay: -1,
                minlevel: 1,
                maxlevel: 255,
                ..Default::default()
            }],
            ..Default::default()
        };
        {
            let b = s
                .entity
                .npcs
                .get_mut(&bot)
                .unwrap()
                .bot
                .as_deref_mut()
                .unwrap();
            b.spell_ai.by_type = assign_spells_to_types(&lists.spells);
            b.spell_ai.lists = Some(lists);
            b.spell_ai.has_los = true;
            for (cat, v) in [
                (c::SPELL_HOLD, 0),
                (c::SPELL_MIN_THRESHOLD, 0),
                (c::SPELL_MAX_THRESHOLD, 100),
                (c::SPELL_TYPE_MIN_HP_PCT, 0),
                (c::SPELL_TYPE_MAX_HP_PCT, 100),
                (c::SPELL_TYPE_MIN_MANA_PCT, 0),
                (c::SPELL_TYPE_MAX_MANA_PCT, 100),
            ] {
                b.spell_ai.set_type_setting(cat, t::REGULAR_HEAL, v);
            }
        }
        assert!(s.bot_is_my_heal_rotation_set(bot));
        s.bot_heal_rotation_checks(bot);
        assert_eq!(
            s.entity.npcs[&bot]
                .mob
                .casting
                .active
                .as_ref()
                .map(|c| c.spell.id),
            Some(990)
        );
        let r = s.heal_rotations.get(rid).unwrap();
        assert!(r.member_is_casting(bot));
        assert_eq!(r.heal_count(bot), 1);
        assert_eq!(r.next_cast_time_ms, 11_000 + 5000);
        // the destroy takes everything down
        assert!(s.bot_destroy_heal_rotation(bot));
        assert!(s.heal_rotations.get(rid).is_none());
        assert!(
            s.heal_rotations.member_of(bot).is_none()
                && s.heal_rotations.target_of(owner).is_none()
        );
    }

    /// bot.cpp:489, mob.cpp:584: a member that leaves the zone takes the rotation (and its targets) with it when it was
    /// the last member; a target that leaves is out of the pool.
    #[tokio::test]
    async fn leaving_the_zone_leaves_the_rotation() {
        let (mut s, bot, owner) = cleric().await;
        assert!(s.bot_create_heal_rotation(bot, 5000, false, false, false));
        let rid = s.heal_rotations.member_of(bot).unwrap();
        assert!(s.mob_join_heal_rotation_target_pool(owner, rid));
        s.heal_rotation_entity_gone(owner);
        assert!(s.heal_rotations.get(rid).unwrap().target_pool.is_empty());
        assert!(s.mob_join_heal_rotation_target_pool(owner, rid));
        s.heal_rotation_entity_gone(bot);
        assert!(
            s.heal_rotations.get(rid).is_none(),
            "the last member took the rotation along"
        );
        assert!(s.heal_rotations.target_of(owner).is_none());
    }

    fn views(list: &[(u16, MobView)]) -> impl Fn(u16) -> Option<MobView> + '_ {
        move |id| list.iter().find(|(i, _)| *i == id).map(|(_, v)| *v)
    }

    fn mob(class: u8, hp: f32) -> MobView {
        MobView {
            class,
            hp,
            ..Default::default()
        }
    }

    /// `HealRotation::bias_targets` (heal_rotation.cpp:623): the standard behavior puts a main tank first, else a
    /// healer class first (lowest hit points among them), else the lowest hit points, as long as the front target
    /// is below the safe ratio; a dead one goes behind the living; one in its `DontHealMeBefore` wait goes behind the
    /// ones that can be healed now.
    #[test]
    fn the_standard_targeting_picks_tank_then_healer_then_the_lowest() {
        // 1 warrior 40%, 2 cleric 20%, 3 wizard 10%: no tank, the healer class wins over the lowest
        let mut list = vec![(1, mob(1, 40.0)), (2, mob(2, 20.0)), (3, mob(12, 10.0))];
        let new = || {
            let mut r = HealRotation::new(9, 1000, 5000, false, false, false);
            r.target_pool = vec![1, 2, 3];
            r.casting_target_poke = false;
            r
        };
        let mut r = new();
        r.bias_targets(1000, &views(&list));
        assert_eq!(r.target_pool.first(), Some(&2), "{:?}", r.target_pool);
        assert!(r.active_heal_target);
        // the warrior is the group's main tank: it comes first although its hit points are higher
        list[0].1.tank = true;
        let mut r = new();
        r.bias_targets(1000, &views(&list));
        assert_eq!(r.target_pool.first(), Some(&1));
        // a tank above the safe ratio is no healable front: the sort goes on, the healer class then leads
        list[0].1.hp = 99.0;
        let mut r = new();
        r.bias_targets(1000, &views(&list));
        assert_eq!(r.target_pool.first(), Some(&2));
        // no healer class: the lowest hit points, the dead behind the living
        let mut list = vec![(1, mob(1, 40.0)), (3, mob(12, 10.0)), (4, mob(12, 5.0))];
        list[2].1.dead = true;
        let mut r = HealRotation::new(9, 1000, 5000, false, false, false);
        r.target_pool = vec![1, 3, 4];
        r.casting_target_poke = false;
        r.bias_targets(1000, &views(&list));
        assert_eq!(r.target_pool, vec![3, 1, 4]);
        // the one that is not to be healed yet goes behind
        list[1].1.dont_heal_before = 5000;
        let mut r = HealRotation::new(9, 1000, 5000, false, false, false);
        r.target_pool = vec![1, 3, 4];
        r.casting_target_poke = false;
        r.bias_targets(1000, &views(&list));
        assert_eq!(r.target_pool.first(), Some(&1));
    }

    /// The adaptive targeting (sorts 101-109): with no heal history the critical target is taken before the one that is
    /// only wounded, whichever comes first in the pool, and a target at its critical ratio of its armor type goes
    /// before one above it.
    #[test]
    fn the_adaptive_targeting_takes_the_critical_target_before_the_wounded() {
        // 1 warrior 90% (above its safe 75), 2 monk-like cloth wizard 40% (cloth critical 45), 3 warrior 70% (wounded)
        let list = vec![(1, mob(1, 90.0)), (2, mob(12, 40.0)), (3, mob(1, 70.0))];
        let mut r = HealRotation::new(9, 1000, 5000, false, true, false);
        r.target_pool = vec![1, 3, 2];
        r.casting_target_poke = false;
        r.bias_targets(1000, &views(&list));
        assert_eq!(r.target_pool.first(), Some(&2), "{:?}", r.target_pool);
        assert!(r.active_heal_target);
        // nobody critical: the sort of wounded ones (at or under the safe ratio of the armor type) takes 3
        let list = vec![(1, mob(1, 90.0)), (2, mob(12, 60.0)), (3, mob(1, 70.0))];
        let mut r = HealRotation::new(9, 1000, 5000, false, true, false);
        r.target_pool = vec![1, 3, 2];
        r.casting_target_poke = false;
        r.bias_targets(1000, &views(&list));
        // 2 is wounded too (60 under cloth safe 95); cloth sorts before plate (LT_ARMTYPE)
        assert_eq!(r.target_pool.first(), Some(&2), "{:?}", r.target_pool);
    }

    /// The next cast time set just before the u32 clock wraps is reached after it (`now` is `current_time64`).
    #[tokio::test]
    async fn a_rotation_casts_again_after_the_clock_wrap() {
        let (mut s, bot, _) = cleric().await;
        let start = u64::from(u32::MAX) - 1_000;
        crate::timer::set_for_test64(start);
        assert!(s.bot_create_heal_rotation(bot, 5000, false, false, false));
        let rid = s.heal_rotations.member_of(bot).unwrap();
        assert!(s.mob_join_heal_rotation_target_pool(bot, rid));
        let r = s.hr_rotation(rid).unwrap();
        assert!(r.start());
        r.advance_rotation(true, crate::timer::current_time64());
        crate::timer::set_for_test64(start + 1);
        assert!(!r.casting_ready(crate::timer::current_time64()));
        crate::timer::set_for_test64(start + 5001);
        assert!(r.casting_ready(crate::timer::current_time64()));
    }
}
