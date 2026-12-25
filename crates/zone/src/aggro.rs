//! NPC aggro and social aggro (zone/aggro.cpp `CheckWillAggro`, `IsPetAggroExempt`,
//! `EntityList::FleeAllyCount`; zone/npc.cpp `AIYellForHelp`, `DoNpcToNpcAggroScan`;
//! zone/client.cpp `ClientToNpcAggroProcess`), upstream EQEmu 1d9cb5c.

use eq_formulas::exp::con;
use eq_formulas::faction::value;

use crate::Server;
use crate::combat::{Body, dist_squared, in_range};
use crate::npc::Npc;
use crate::random::ZoneRandom;
use crate::rules::Rules;
use crate::timer::Timer;

/// `THREATENINGLY_AGGRO_CHANCE`
pub const THREATENINGLY_AGGRO_CHANCE: i32 = 32;
const PROXIMITY_AGGRO: usize = 45;
const NPC_AGGRO_IMMUNITY: usize = 50;
const AGGRO_IMMUNITY: usize = 24;
/// `SpecialAbility::BeingAggroImmunity`: what has it is never hated
pub(crate) const BEING_AGGRO_IMMUNITY: usize = 25;
const TUNNEL_VISION: usize = 29;
const CLIENT_AGGRO_IMMUNITY: usize = 49;
const BOT_AGGRO_IMMUNITY: usize = 56;
/// `BodyType::Undead`
const UNDEAD: u8 = 3;

/// `zone->random.Roll(chance)`
pub(crate) fn roll(rng: &mut dyn ZoneRandom, chance: i32) -> bool {
    if chance <= 0 {
        return false;
    }
    if chance >= 100 {
        return true;
    }
    rng.int(0, 99) < chance
}

/// What `Mob::CheckWillAggro(mob)` reads about the scanning NPC and the mob it considers.
#[derive(Clone, Copy, Debug, Default)]
pub struct WillAggro {
    /// the mob is a client (else an NPC)
    pub victim_client: bool,
    /// a client that is not connected, linkdead, zoning or a GM (or invisible to the NPC)
    pub victim_blocked: bool,
    /// `GetOwner()` of the NPC: pets never scan
    pub npc_owned: bool,
    /// the mob is a client's pet that `IsPetAggroExempt` protects
    pub victim_pet_exempt: bool,
    /// an NPC victim with `NPCAggroImmunity`
    pub victim_npc_immune: bool,
    /// the mob is this NPC's owner
    pub victim_is_owner: bool,
    /// |dx|, |dy|, |dz| and the squared distance
    pub axis: [f32; 3],
    pub dist2: f32,
    pub aggro_range: f32,
    /// `IsEngaged()`
    pub engaged: bool,
    pub proximity_aggro: bool,
    pub undead: bool,
    /// `IsRooted() && !CombatRange(target)`
    pub frustrated: bool,
    /// `CombatRange(mob)`
    pub in_combat_range: bool,
    pub npc_level: u8,
    pub npc_int: i32,
    pub always_aggro: bool,
    pub victim_sitting: bool,
    /// `mob->GetLevelCon(npc level)`
    pub con: u32,
    pub victim_faction: i32,
    pub npc_faction: i32,
}

/// The rules `CheckWillAggro` reads
#[derive(Clone, Copy, Debug)]
pub struct AggroRules {
    pub use_level_aggro: bool,
    pub min_aggro_level: i32,
    pub undead_always_aggro: bool,
    pub int_threshold: i32,
}

impl AggroRules {
    pub fn from(r: &Rules) -> Self {
        Self {
            use_level_aggro: r.b("Aggro:UseLevelAggro"),
            min_aggro_level: r.i("Aggro:MinAggroLevel"),
            undead_always_aggro: r.b("Aggro:UndeadAlwaysAggro"),
            int_threshold: r.i("Aggro:IntAggroThreshold"),
        }
    }
}

impl WillAggro {
    /// `CheckWillAggro` up to (not including) the line of sight check. `heroic_cha_mod` is
    /// `HeroicCHA / 25` (only read for a threateningly con), `faction` is
    /// `mob->GetReverseFactionCon(this)` (only read once the cheap checks pass), `roll` is
    /// `zone->random.Roll`. The caller checks `CheckLosFN` when this returns true.
    pub fn pass(
        &self,
        r: &AggroRules,
        faction: impl FnOnce() -> i32,
        heroic_cha_mod: impl FnOnce() -> i32,
        rng: &mut dyn ZoneRandom,
    ) -> bool {
        if self.npc_owned || self.victim_pet_exempt || self.victim_npc_immune {
            return false;
        }
        if self.axis.iter().any(|&a| a > self.aggro_range) || self.victim_blocked {
            return false;
        }
        // already fighting: only PROX_AGGRO (out of the mob's reach) or an undead picks up a
        // new one; a rooted NPC with nobody in reach is frustrated and takes anyone
        if !self.frustrated
            && self.engaged
            && ((!self.proximity_aggro && !self.undead)
                || (self.proximity_aggro && !self.in_combat_range))
        {
            return false;
        }
        if self.victim_is_owner {
            return false;
        }
        if self.dist2 > self.aggro_range * self.aggro_range {
            return false;
        }
        let victim_faction = faction();
        let special_minus_four =
            self.victim_faction != self.npc_faction && self.victim_faction == -4 && !self.npc_owned;
        // the heroic charisma mod is read once, however many times the threateningly chance is rolled
        let mut cha_fn = Some(heroic_cha_mod);
        let mut cha = None;
        let mut hostile = |rng: &mut dyn ZoneRandom| {
            victim_faction == value::SCOWLS
                || special_minus_four
                || (victim_faction == value::THREATENINGLY && {
                    let m = *cha.get_or_insert_with(|| cha_fn.take().map_or(0, |f| f()));
                    roll(
                        rng,
                        THREATENINGLY_AGGRO_CHANCE - m.min(THREATENINGLY_AGGRO_CHANCE),
                    )
                })
        };
        let not_gray = self.con != con::GRAY;
        // with Aggro:UseLevelAggro the level test comes first; when it (or its faction roll) fails, the INT test
        // is tried, rolling the threateningly chance again
        (r.use_level_aggro
            && (i32::from(self.npc_level) >= r.min_aggro_level
                || self.undead
                || self.always_aggro
                || (self.victim_client && self.victim_sitting)
                || not_gray)
            && hostile(rng))
            || (((r.undead_always_aggro && self.undead)
                || self.npc_int <= r.int_threshold
                || self.always_aggro
                || (self.victim_client && self.victim_sitting)
                || not_gray)
                && hostile(rng))
    }
}

/// `Mob::IsPetAggroExempt(pet_owner)` for a pet of a client.
pub(crate) fn pet_aggro_exempt(
    aggro_player_pets: bool,
    owner_gm: bool,
    pet_aggro_immunity: bool,
) -> bool {
    !aggro_player_pets || owner_gm || pet_aggro_immunity
}

/// The `AIYellForHelp` candidate test for one NPC `mob` that may come to the sender's aid.
#[derive(Clone, Copy, Debug, Default)]
pub struct AssistCandidate {
    pub is_sender_or_attacker: bool,
    pub primary_faction: i32,
    pub engaged: bool,
    /// a pet whose owner is a client
    pub client_pet: bool,
    pub level: u8,
    pub always_aggro: bool,
    /// `attacker->GetLevelCon(mob level)`
    pub attacker_con: u32,
    pub same_faction_as_sender: bool,
    /// `npc_faction.ignore_primary_assist` of the candidate
    pub ignore_primary_assist: bool,
}

impl AssistCandidate {
    /// Everything before the faction con and line of sight tests.
    pub fn may_assist(&self) -> bool {
        if self.is_sender_or_attacker
            || self.primary_faction == 0
            || self.engaged
            || self.client_pet
        {
            return false;
        }
        if !(self.level >= 50 || self.always_aggro || self.attacker_con != con::GRAY) {
            return false;
        }
        !(self.same_faction_as_sender && self.ignore_primary_assist)
    }
}

/// `sender->GetReverseFactionCon(mob) <= FACTION_AMIABLY`: a friend
pub(crate) fn is_friend(faction: i32) -> bool {
    faction <= value::AMIABLY
}

/// `Mob::AddToHateList`'s bonus for hate off the list: `Aggro:InitialPetAggroBonus` for a charmed NPC,
/// `Aggro:InitialAggroBonus` for any other.
pub(crate) fn initial_aggro_bonus(rules: &crate::rules::Rules, n: &crate::npc::Npc) -> i64 {
    let charmed = n
        .pet
        .as_ref()
        .is_some_and(|p| p.pet_type == crate::pets::pet_type::CHARMED);
    i64::from(rules.i(if charmed {
        "Aggro:InitialPetAggroBonus"
    } else {
        "Aggro:InitialAggroBonus"
    }))
}

/// `SpecialAbility::TunnelVision` in `Mob::AddToHateList`: hate for anyone but the current target is
/// scaled by the ability's percent, else by `Aggro:TunnelVisionAggroMod`.
pub(crate) fn tunnel_vision_hate(
    n: &crate::npc::Npc,
    other: u16,
    hate: i64,
    default_mod: f64,
) -> i64 {
    if n.ai.special[TUNNEL_VISION] == 0 || !n.combat.target.is_some_and(|t| t != other) {
        return hate;
    }
    let pct = n.ai.special_param[TUNNEL_VISION][0];
    if pct != 0 {
        (hate as f64 * (f64::from(pct) / 100.0)) as i64
    } else {
        (hate as f64 * default_mod) as i64
    }
}

/// The range a mob hears `NPC::AIYellForHelp` from (squared). `Combat:EnableSneakPull`: a sneaking attacker
/// is only heard within the flat `Combat:SneakPullAssistRange` (the C++ does not square it, kept), and not at
/// all by a mob the client stands behind.
pub(crate) fn assist_range_squared(
    range: f32,
    sneak_pull: bool,
    sneak_range: f32,
    behind: bool,
) -> f32 {
    if sneak_pull {
        if behind { 0.0 } else { sneak_range }
    } else {
        range * range
    }
}

impl Server {
    /// A mob's body and level for the AI.
    fn ai_level(&self, id: u16) -> Option<u8> {
        self.entity
            .clients
            .get(&id)
            .map(|c| c.level)
            .or_else(|| self.entity.npcs.get(&id).map(|n| n.level))
    }

    /// `Mob::CheckLosFN(mob)` between two NPCs or an NPC and a client; true without a map.
    pub(crate) fn npc_los_to(&self, npc: &Npc, other: Body) -> bool {
        let Some(z) = self.zone.as_ref() else {
            return true;
        };
        z.spawns.map.is_none()
            || crate::movement::check_los_fn(
                z.spawns.map.as_ref(),
                npc,
                other.pos[0],
                other.pos[1],
                other.pos[2],
                other.size,
            )
    }

    /// `Mob::AddToHateList`'s hold rules for a pet (attack.cpp:3109-3118; not for a pet command): a pet on ghold, or on hold and
    /// focus, adds nobody that is not on its list already, and a pet on hold, stop or regroup adds nobody while it is not engaged.
    pub(crate) fn pet_holds_off(n: &Npc, other_on_list: bool) -> bool {
        let Some(p) = n
            .pet
            .as_ref()
            .filter(|p| p.pet_type != crate::pets::pet_type::SWARM)
        else {
            return false;
        };
        ((p.gheld || (p.held && p.focused)) && !other_on_list)
            || ((p.held || p.stop || p.regroup) && !n.is_engaged())
    }

    /// `Mob::AddToHateList`'s refusals for an NPC that is to hate `other`: its own AggroImmunity, the immunity to the kind of mob `other` is
    /// (a bot, a client, an NPC), `other` being the NPC's own owner, and `other` having BeingAggroImmunity (attack.cpp:3121-3150).
    pub(crate) fn hate_refused(&self, npc: u16, other: u16) -> bool {
        // (`GetOwner()` of a swarm pet is the owner its swarm info names: its own owner is refused too)
        self.entity
            .npcs
            .get(&npc)
            .is_some_and(|n| self.hate_refused_by(&n.ai.special, Self::owner_of_npc(n), other))
    }

    /// `hate_refused` for a hater that is not in the zone yet (a swarm pet being made): its special abilities and its owner (the swarm
    /// owner, for the swarm pets being made).
    pub(crate) fn hate_refused_by(&self, special: &[i32], owner: Option<u16>, other: u16) -> bool {
        let is_client = self.entity.clients.contains_key(&other);
        let o = self.entity.npcs.get(&other);
        let other_is_bot = o.is_some_and(|o| o.bot.is_some());
        special[AGGRO_IMMUNITY] != 0
            || (other_is_bot && special[BOT_AGGRO_IMMUNITY] != 0)
            || (is_client && special[CLIENT_AGGRO_IMMUNITY] != 0)
            || (!is_client && !other_is_bot && special[NPC_AGGRO_IMMUNITY] != 0)
            || owner == Some(other)
            || o.is_some_and(|o| o.ai.special[BEING_AGGRO_IMMUNITY] != 0)
    }

    /// `ReplaceWithTarget(old, new)` of the entity list (entity.cpp:1488-1500): nothing without a `new`; every AI mob that had `old` on its
    /// hate list takes it off (`RemoveFromHateList`, which moves its target) and adds `new` with `AddToHateList(new, 1, 0)`.
    /// shortcut: only the NPCs and bots, where C++ walks every `IsAIControlled()` mob, a charmed or feared client too. Upgrade when
    /// a client's hate list matters
    pub(crate) fn replace_with_target(&mut self, old: u16, new: u16) {
        if self.entity.mob_ref(new).is_none() {
            return;
        }
        let ids: Vec<u16> = self.entity.npcs.keys().copied().collect();
        for id in ids {
            if self.npc_remove_from_hate_list(id, old) {
                self.add_to_hate_list_ex(new, id, 1, 0, false, true);
            }
        }
    }

    /// `Mob::AddToHateList(other, hate, 0, yell_for_help)` for an NPC drawn into a fight (not a
    /// swing): the initial aggro bonus, the primary or assist aggro flag, and the owner of a pet
    /// joining the list. The engaged event runs on the next AI pass.
    pub(crate) fn npc_add_to_hate_list(
        &mut self,
        npc: u16,
        other: u16,
        hate: i64,
        yell_for_help: bool,
    ) {
        if npc == other || !self.entity.npcs.contains_key(&npc) {
            return;
        }
        let is_client = self.entity.clients.contains_key(&other);
        if is_client {
            let ok = self
                .entity
                .clients
                .get(&other)
                .is_some_and(|c| c.connected() && !c.zoning);
            if !ok {
                return;
            }
        } else if !self.entity.npcs.contains_key(&other) {
            return;
        }
        let initial = i64::from(self.rules.i("Aggro:InitialAggroBonus"));
        let pet_initial = i64::from(self.rules.i("Aggro:InitialPetAggroBonus"));
        let tunnel_mod = f64::from(self.rules.r("Aggro:TunnelVisionAggroMod"));
        let refused = self.hate_refused(npc, other);
        let Some(n) = self.entity.npcs.get_mut(&npc) else {
            return;
        };
        if yell_for_help {
            n.ai.primary_aggro = true;
        } else {
            n.ai.assist_aggro = true;
        }
        // AddRampage comes before the refusals (attack.cpp:3087)
        let rampage = n.rampage_ability();
        n.combat.add_rampage(other, rampage);
        if Self::pet_holds_off(n, n.combat.hate.contains(other)) {
            return;
        }
        // AggroImmunity, the client/NPC immunities, a pet's own owner and what has BeingAggroImmunity never get on the list
        if refused {
            return;
        }
        let on_list = n.combat.hate.contains(other);
        // a charmed NPC starts with Aggro:InitialPetAggroBonus
        let initial = if n
            .pet
            .as_ref()
            .is_some_and(|p| p.pet_type == crate::pets::pet_type::CHARMED)
        {
            pet_initial
        } else {
            initial
        };
        let add = if on_list {
            hate
        } else {
            hate.saturating_add(initial)
        };
        let add = tunnel_vision_hate(n, other, add, tunnel_mod);
        n.combat.hate.add(other, add, 0);
        self.pet_owner_joins_hate(other, npc);
    }

    /// The end of `Mob::AddToHateList` for an NPC `target` that took `other` onto its list (attack.cpp:3252-3290): `other` goes on
    /// the list of the target's pet; else, when the target is a pet of an NPC, on its owner's; and on the list of every swarm pet
    /// the target owns (`AddTempPetsToHateList`, entity.cpp:4340). Each one adds it with no hate; an entry already there is refreshed (`AddEntToHateList`, hate_list.cpp:220-224).
    pub(crate) fn add_hate_to_pets_of(&mut self, target: u16, other: u16) {
        let other_is_client = self.entity.clients.contains_key(&other);
        let other_is_bot = self
            .entity
            .npcs
            .get(&other)
            .is_some_and(|o| o.bot.is_some());
        let Some(t) = self.entity.npcs.get(&target) else {
            return;
        };
        let target_is_bot = t.bot.is_some();
        let target_special = t.ai.special;
        // (`GetOwner()`: a swarm pet's owner is the one its swarm info names, mob.cpp:4533)
        let target_owner = Self::owner_of_npc(t);
        let mut joins: Vec<u16> = vec![];
        if let Some(pet) = self.pet_of(target) {
            // `can_add_to_hatelist`: no familiar, no AggroImmunity, and for this NPC (or bot) the immunity to its own kind
            let p = &self.entity.npcs[&pet];
            let familiar = p.pet.as_ref().is_some_and(|p| p.is_familiar());
            let s = &p.ai.special;
            let immune = s[AGGRO_IMMUNITY] != 0
                || (target_is_bot && s[BOT_AGGRO_IMMUNITY] != 0)
                || (!target_is_bot && s[NPC_AGGRO_IMMUNITY] != 0);
            // a bot's pet listens only while the bot has it under control
            let listens = !target_is_bot || self.bot_has_controllable_pet(target, 2);
            if !familiar && !immune && listens {
                joins.push(pet);
            }
        } else if let Some(owner) = target_owner.filter(|o| self.entity.npcs.contains_key(o)) {
            // `my_owner->IsAIControlled()`: an NPC owner; a client's pet leaves its owner's list alone
            let o = &self.entity.npcs[&owner];
            let owner_is_bot = o.bot.is_some();
            let immune = o.ai.special[AGGRO_IMMUNITY] != 0
                || (owner_is_bot && target_special[BOT_AGGRO_IMMUNITY] != 0)
                || (!owner_is_bot && target_special[NPC_AGGRO_IMMUNITY] != 0);
            if !immune {
                joins.push(owner);
            }
        }
        // the swarm pets the target owns: the immunities are theirs, to the kind of mob `other` is
        for (&id, n) in &self.entity.npcs {
            if n.swarm.as_ref().is_some_and(|s| s.owner == target) {
                let s = &n.ai.special;
                if s[AGGRO_IMMUNITY] == 0
                    && !(other_is_bot && s[BOT_AGGRO_IMMUNITY] != 0)
                    && !(other_is_client && s[CLIENT_AGGRO_IMMUNITY] != 0)
                    && !(!other_is_client && !other_is_bot && s[NPC_AGGRO_IMMUNITY] != 0)
                {
                    joins.push(id);
                }
            }
        }
        for id in joins {
            // (`id != other` is deliberate: nothing hates itself, and `AddToHateList` returns for `other == this` at its start)
            if id != other
                && let Some(n) = self.entity.npcs.get_mut(&id)
            {
                n.combat.hate.add(other, 0, 0);
            }
        }
    }

    /// `NPC::AIYellForHelp(sender, attacker)`: nearby NPCs of a friendly faction join the fight.
    pub(crate) fn ai_yell_for_help(&mut self, sender: u16, attacker: u16) {
        let Some(s) = self.entity.npcs.get(&sender) else {
            return;
        };
        // no faction: indifferent to everybody; an assist-aggro NPC does not call for more
        if self.primary_faction_of(sender) == 0 || s.ai.assist_aggro {
            return;
        }
        let Some(attacker_level) = self.ai_level(attacker) else {
            return;
        };
        let sender_pos = s.position;
        let sender_body: Body = s.into();
        let sneak_pull = self.rules.b("Combat:EnableSneakPull");
        let sneak_range = self.rules.i("Combat:SneakPullAssistRange") as f32;
        let attacker_is_client = self.entity.clients.contains_key(&attacker);
        let attacker_sneaking = self
            .entity
            .clients
            .get(&attacker)
            .map(|c| c.combat.sneaking)
            .or_else(|| self.entity.npcs.get(&attacker).map(|n| n.combat.sneaking))
            .unwrap_or(false);
        let attacker_body = self.combat_body(attacker);
        let cap = self.rules.i("Combat:NPCAssistCap");
        let mut assisted = 0;
        let mut cap_now = s.ai.assist_cap;
        let ids: Vec<u16> = self.entity.npcs.keys().copied().collect();
        let mut joins = vec![];
        for id in ids {
            let Some(mob) = self.entity.npcs.get(&id) else {
                continue;
            };
            let [dx, dy, dz] = std::array::from_fn(|i| sender_pos[i] - mob.position[i]);
            let behind = attacker_is_client
                && attacker_body.is_some_and(|me| crate::combat::behind(me, mob.into()));
            let assist_range_sq = assist_range_squared(
                mob.assist_range(),
                sneak_pull && attacker_sneaking,
                sneak_range,
                behind,
            );
            if dx * dx + dy * dy + dz * dz > assist_range_sq {
                continue;
            }
            if mob.combat.hate.contains(attacker) {
                continue;
            }
            if cap_now >= cap {
                break;
            }
            let client_pet = mob
                .pet
                .as_ref()
                .is_some_and(|p| self.entity.clients.contains_key(&p.owner));
            let cand = AssistCandidate {
                is_sender_or_attacker: id == sender || id == attacker,
                primary_faction: self.primary_faction_of(id),
                engaged: !mob.combat.hate.is_empty(),
                client_pet,
                level: mob.level,
                always_aggro: mob.npc_type.combat.always_aggro,
                attacker_con: self.rules.f().level_con(
                    &self.rules.formula,
                    attacker_level,
                    mob.level,
                ),
                same_faction_as_sender: self.primary_faction_of(id)
                    == self.primary_faction_of(sender),
                ignore_primary_assist: self
                    .combat_data
                    .ignore_primary_assist
                    .get(&mob.npc_type.combat.faction)
                    .copied()
                    .unwrap_or(false),
            };
            if !cand.may_assist() {
                continue;
            }
            if is_friend(self.reverse_faction_con(sender, id)) && self.npc_los_to(mob, sender_body)
            {
                joins.push(id);
                cap_now += 1;
                assisted += 1;
            }
        }
        let _ = assisted;
        for id in joins {
            self.npc_add_to_hate_list(id, attacker, 25, false);
        }
        if let Some(s) = self.entity.npcs.get_mut(&sender) {
            s.ai.assist_cap = cap_now;
        }
    }

    /// `NPC::DoNpcToNpcAggroScan` for every idle `npc_aggro` NPC whose scan timer ran out.
    pub(crate) fn npc_to_npc_aggro_scan(&mut self) {
        if !self.zone.as_ref().is_some_and(|z| z.can_combat) {
            return;
        }
        let due: Vec<u16> = self
            .entity
            .npcs
            .iter_mut()
            .filter_map(|(&id, n)| {
                // the idle branch of `AI_Process`: not engaged, not casting
                if !n.npc_aggro
                    || n.bot.is_some()
                    || n.asleep
                    || !n.spawned
                    || n.p_depop
                    || n.pet.is_some()
                    || n.aura.is_some()
                    || !n.combat.hate.is_empty()
                    // `if (IsCasting()) return;` comes first (mob_ai.cpp:973): the scan timer is not asked
                    || n.mob.casting.is_casting()
                {
                    return None;
                }
                let due = n.ai.scan_area.as_mut().is_some_and(|t| t.check());
                due.then_some(id)
            })
            .collect();
        // The victims of a scanner are the NPCs `WillAggro::pass` can accept: it refuses, before it rolls
        // anything, an NPC more than the scanner's aggro range away on any axis. A grid over their
        // positions hands over the ones near enough, in id order, so the rolls and the hate list adds come
        // in the order of the full walk. Hate adds can raise script events that move or remove NPCs, so the
        // grid is built again after a scanner that added.
        let eligible = |o: &Npc| {
            // `if (!mob->IsNPC()) continue;`: a bot is no victim of the scan (npc.cpp:4141)
            o.bot.is_none() && o.spawned && !o.p_depop && o.current_hp > 0 && o.aura.is_none()
        };
        let mut grid: Option<crate::spatial_grid::SpatialGrid> = None;
        for id in due {
            // a scanner an earlier add removed still draws its next timer below (as the full walk did)
            let (at, radius) = self
                .entity
                .npcs
                .get(&id)
                .map_or(([0.0; 4], -1.0), |n| (n.position, n.aggro_range()));
            let g = grid.get_or_insert_with(|| {
                crate::spatial_grid::SpatialGrid::from_positions(
                    radius.clamp(50.0, 500.0),
                    self.entity
                        .npcs
                        .iter()
                        .filter(|&(_, n)| eligible(n))
                        .map(|(&o, n)| (o, n.position)),
                )
            });
            let victims: Vec<u16> = if self.entity.npcs.contains_key(&id) {
                g.near(at, radius)
                    .into_iter()
                    .filter(|&other| {
                        other != id && self.entity.npcs.get(&other).is_some_and(|n| eligible(n))
                    })
                    .collect()
            } else {
                vec![]
            };
            let mut hits = vec![];
            for other in victims {
                if self.npc_will_aggro_npc(id, other) {
                    hits.push(other);
                }
            }
            let added = !hits.is_empty();
            for other in hits {
                self.npc_add_to_hate_list(id, other, 0, true);
            }
            if added {
                grid = None;
            }
            let (min, max) = (
                self.rules.i("NPC:NPCToNPCAggroTimerMin"),
                self.rules.i("NPC:NPCToNPCAggroTimerMax"),
            );
            let Some(z) = self.zone.as_mut() else { return };
            let ms = crate::movement::random_timer(z.spawns.random.as_mut(), min, max);
            if let Some(t) = self
                .entity
                .npcs
                .get_mut(&id)
                .and_then(|n| n.ai.scan_area.as_mut())
            {
                t.disable();
                t.start(ms);
            }
        }
    }

    /// `CheckWillAggro(victim)` for an NPC scanner and an NPC victim.
    fn npc_will_aggro_npc(&mut self, scanner: u16, victim: u16) -> bool {
        let (Some(n), Some(v)) = (
            self.entity.npcs.get(&scanner),
            self.entity.npcs.get(&victim),
        ) else {
            return false;
        };
        let (a, b): (Body, Body) = (n.into(), v.into());
        let reach = crate::combat::in_range(a, b, self.rules.r("Combat:HitBoxMod"), true);
        // Mob::IsPetAggroExempt (aggro.cpp:575-600): a client's pet or merc by
        // Aggro:AggroPlayerPets, a bot's pet by Aggro:AggroBotPets, either when the client at the
        // top (GetUltimateOwner) is a GM
        let victim_pet_exempt = self.entity.aggro_owner_of(v).is_some_and(|o| {
            let (rule, client) = if self.entity.clients.contains_key(&o) {
                ("Aggro:AggroPlayerPets", Some(o))
            } else if self.entity.npcs.get(&o).is_some_and(|n| n.bot.is_some()) {
                ("Aggro:AggroBotPets", self.bot_get_owner(o))
            } else {
                return false;
            };
            let gm = client
                .and_then(|c| self.entity.clients.get(&c))
                .is_some_and(|c| c.get_gm());
            pet_aggro_exempt(self.rules.b(rule), gm, v.ai.special[AGGRO_IMMUNITY] != 0)
        });
        let npc_owned = self.entity.aggro_owner_of(n).is_some();
        let w = WillAggro {
            victim_client: false,
            victim_blocked: crate::spell_invis::is_invisible(
                &v.mob,
                false,
                &n.mob,
                n.npc_type.see_hide != 0 || n.npc_type.see_improved_hide != 0,
                v.combat.sneaking && crate::combat::behind(b, a),
            ),
            npc_owned,
            victim_pet_exempt,
            victim_npc_immune: v.ai.special[NPC_AGGRO_IMMUNITY] != 0,
            victim_is_owner: n.pet.as_ref().is_some_and(|p| p.owner == victim),
            axis: std::array::from_fn(|i| (b.pos[i] - a.pos[i]).abs()),
            dist2: dist_squared(a, b),
            aggro_range: n.aggro_range(),
            engaged: !n.combat.hate.is_empty(),
            proximity_aggro: n.ai.special[PROXIMITY_AGGRO] != 0,
            undead: n.bodytype == UNDEAD,
            // CombatRange(nullptr) is false: no target at all is out of reach
            frustrated: n.is_rooted()
                && n.combat.target.is_none_or(|t| {
                    self.combat_body(t)
                        .is_none_or(|tb| !in_range(a, tb, self.rules.r("Combat:HitBoxMod"), true))
                }),
            in_combat_range: reach,
            npc_level: n.level,
            npc_int: n.npc_type.combat.intelligence,
            always_aggro: n.npc_type.combat.always_aggro,
            victim_sitting: false,
            con: self
                .rules
                .f()
                .level_con(&self.rules.formula, v.level, n.level),
            victim_faction: self.primary_faction_of(victim),
            npc_faction: self.primary_faction_of(scanner),
        };
        let rules = AggroRules::from(&self.rules);
        let faction = self.reverse_faction_con(victim, scanner);
        let Some(z) = self.zone.as_mut() else {
            return false;
        };
        let pass = w.pass(&rules, || faction, || 0, z.spawns.random.as_mut());
        pass && self.npc_los_to(
            self.entity.npcs.get(&scanner).unwrap(),
            self.entity.npcs.get(&victim).map(Body::from).unwrap(),
        )
    }

    /// `EntityList::FleeAllyCount(attacker, skipped)`: NPCs on the same faction (or, for a faction
    /// in `Aggro:ExcludedFleeAllyFactionIDs`, of the same race) within the larger of their aggro and
    /// assist range of `skipped`.
    pub(crate) fn flee_ally_count(&self, skipped: u16) -> i32 {
        let Some(me) = self.entity.npcs.get(&skipped) else {
            return 0;
        };
        let my_faction = self.primary_faction_of(skipped);
        // Strings::Split(rule) splits on ',' and the stock value is '|' separated: its single
        // token is not a number, so only faction 0 is "excluded" (kept)
        let excluded = self
            .rules
            .s("Aggro:ExcludedFleeAllyFactionIDs")
            .split(',')
            .any(|t| crate::strings::to_unsigned_int(t) as i32 == my_faction);
        let mut count = 0;
        for (&id, n) in &self.entity.npcs {
            // `npc_list` holds neither bots nor mercs (bot.cpp:7550, entity.cpp:768)
            if id == skipped || n.bot.is_some() || n.merc.is_some() {
                continue;
            }
            let range = n.aggro_range().max(n.assist_range());
            let [dx, dy, dz] = std::array::from_fn(|i| n.position[i] - me.position[i]);
            if dx * dx + dy * dy + dz * dz > range * range {
                continue;
            }
            if excluded {
                // `n->GetBaseRace() != skipped->GetBaseRace() || n->IsCharmedPet()`: only a charmed pet is left out
                let charmed = n
                    .pet
                    .as_ref()
                    .is_some_and(|p| p.pet_type == crate::pets::pet_type::CHARMED);
                if n.npc_type.race != me.npc_type.race || charmed {
                    continue;
                }
            } else if self.primary_faction_of(id) != my_faction {
                continue;
            }
            count += 1;
        }
        count
    }
}

/// The timer a scan-area NPC starts with (`AI_Start`).
pub(crate) fn new_scan_timer(rng: &mut dyn ZoneRandom, rules: &Rules) -> Timer {
    Timer::new(crate::movement::random_timer(
        rng,
        rules.i("NPC:NPCToNPCAggroTimerMin"),
        rules.i("NPC:NPCToNPCAggroTimerMax"),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::random::Scripted;

    fn rules() -> AggroRules {
        AggroRules {
            use_level_aggro: true,
            min_aggro_level: 18,
            undead_always_aggro: true,
            int_threshold: 75,
        }
    }

    fn base() -> WillAggro {
        WillAggro {
            victim_client: true,
            axis: [10.0, 10.0, 0.0],
            dist2: 200.0,
            aggro_range: 70.0,
            npc_level: 10,
            npc_int: 80,
            con: con::DARK_BLUE,
            victim_faction: 0,
            ..Default::default()
        }
    }

    fn rng(v: &[f64]) -> Scripted {
        Scripted::new(v)
    }

    #[test]
    fn kos_faction_aggros_a_visible_victim_in_range() {
        let w = base();
        assert!(w.pass(&rules(), || value::SCOWLS, || 0, &mut rng(&[])));
        // indifferent and amiable never aggro
        assert!(!w.pass(&rules(), || value::INDIFFERENTLY, || 0, &mut rng(&[])));
        assert!(!w.pass(&rules(), || value::AMIABLY, || 0, &mut rng(&[])));
    }

    #[test]
    fn range_is_checked_per_axis_then_squared() {
        let mut w = base();
        w.axis = [71.0, 0.0, 0.0];
        assert!(!w.pass(&rules(), || value::SCOWLS, || 0, &mut rng(&[])));
        // inside every axis but outside the sphere
        let mut w = base();
        w.axis = [60.0, 60.0, 0.0];
        w.dist2 = 7200.0;
        assert!(!w.pass(&rules(), || value::SCOWLS, || 0, &mut rng(&[])));
    }

    #[test]
    fn gray_con_aggros_only_for_the_upstream_exceptions() {
        let mut w = base();
        w.con = con::GRAY;
        assert!(!w.pass(&rules(), || value::SCOWLS, || 0, &mut rng(&[])));
        // a sitting client, an undead, always_aggro or a level at MinAggroLevel
        let mut s = w;
        s.victim_sitting = true;
        assert!(s.pass(&rules(), || value::SCOWLS, || 0, &mut rng(&[])));
        let mut u = w;
        u.undead = true;
        assert!(u.pass(&rules(), || value::SCOWLS, || 0, &mut rng(&[])));
        let mut a = w;
        a.always_aggro = true;
        assert!(a.pass(&rules(), || value::SCOWLS, || 0, &mut rng(&[])));
        let mut l = w;
        l.npc_level = 18;
        assert!(l.pass(&rules(), || value::SCOWLS, || 0, &mut rng(&[])));
        // without level aggro: the INT threshold lets a stupid NPC attack a gray con
        let r = AggroRules {
            use_level_aggro: false,
            ..rules()
        };
        let mut stupid = w;
        stupid.npc_int = 75;
        assert!(stupid.pass(&r, || value::SCOWLS, || 0, &mut rng(&[])));
        assert!(!w.pass(&r, || value::SCOWLS, || 0, &mut rng(&[])));
        // with level aggro too: the INT test is the fallback of a failed level test
        assert!(stupid.pass(&rules(), || value::SCOWLS, || 0, &mut rng(&[])));
    }

    #[test]
    fn threateningly_rolls_32_minus_the_heroic_charisma_mod() {
        let w = base();
        // Roll(32): Int(0, 99) < 32
        assert!(w.pass(&rules(), || value::THREATENINGLY, || 0, &mut rng(&[31.0])));
        // a failed level-test roll falls through to the INT test, which rolls again (as the C++ does)
        assert!(!w.pass(
            &rules(),
            || value::THREATENINGLY,
            || 0,
            &mut rng(&[32.0, 32.0])
        ));
        assert!(w.pass(
            &rules(),
            || value::THREATENINGLY,
            || 0,
            &mut rng(&[32.0, 31.0])
        ));
        // heroic CHA 100 / 25 = 4: Roll(28)
        assert!(w.pass(&rules(), || value::THREATENINGLY, || 4, &mut rng(&[27.0])));
        assert!(!w.pass(
            &rules(),
            || value::THREATENINGLY,
            || 4,
            &mut rng(&[28.0, 28.0])
        ));
        // the modifier is capped at the chance itself: Roll(0) never passes
        assert!(!w.pass(&rules(), || value::THREATENINGLY, || 99, &mut rng(&[0.0])));
    }

    #[test]
    fn special_faction_minus_four_aggros_whatever_the_con() {
        let mut w = base();
        w.victim_faction = -4;
        w.npc_faction = 100;
        assert!(w.pass(&rules(), || value::INDIFFERENTLY, || 0, &mut rng(&[])));
        // the same special faction as the NPC does not
        w.npc_faction = -4;
        assert!(!w.pass(&rules(), || value::INDIFFERENTLY, || 0, &mut rng(&[])));
    }

    #[test]
    fn an_engaged_npc_only_takes_new_victims_with_prox_aggro_or_undead() {
        let mut w = base();
        w.engaged = true;
        assert!(!w.pass(&rules(), || value::SCOWLS, || 0, &mut rng(&[])));
        w.undead = true;
        assert!(w.pass(&rules(), || value::SCOWLS, || 0, &mut rng(&[])));
        w.undead = false;
        w.proximity_aggro = true;
        w.in_combat_range = false;
        assert!(!w.pass(&rules(), || value::SCOWLS, || 0, &mut rng(&[])));
        w.in_combat_range = true;
        assert!(w.pass(&rules(), || value::SCOWLS, || 0, &mut rng(&[])));
        // a rooted NPC with no one in reach is frustrated and takes anyone
        let mut f = base();
        f.engaged = true;
        f.frustrated = true;
        assert!(f.pass(&rules(), || value::SCOWLS, || 0, &mut rng(&[])));
    }

    #[test]
    fn pets_owners_gms_and_immunities_never_aggro() {
        for edit in [
            |w: &mut WillAggro| w.npc_owned = true,
            |w: &mut WillAggro| w.victim_pet_exempt = true,
            |w: &mut WillAggro| w.victim_npc_immune = true,
            |w: &mut WillAggro| w.victim_blocked = true,
            |w: &mut WillAggro| w.victim_is_owner = true,
        ] {
            let mut w = base();
            edit(&mut w);
            assert!(!w.pass(&rules(), || value::SCOWLS, || 0, &mut rng(&[])));
        }
        assert!(pet_aggro_exempt(false, false, false));
        assert!(pet_aggro_exempt(true, true, false));
        assert!(pet_aggro_exempt(true, false, true));
        assert!(!pet_aggro_exempt(true, false, false));
    }

    #[test]
    fn faction_is_only_evaluated_after_the_cheap_checks() {
        let mut w = base();
        w.victim_blocked = true;
        assert!(!w.pass(
            &rules(),
            || panic!("faction read for a blocked victim"),
            || 0,
            &mut rng(&[])
        ));
    }

    #[test]
    fn assist_candidates_follow_ai_yell_for_help() {
        let ok = AssistCandidate {
            primary_faction: 5,
            level: 10,
            attacker_con: con::DARK_BLUE,
            ..Default::default()
        };
        assert!(ok.may_assist());
        let mut c = ok;
        c.engaged = true;
        assert!(!c.may_assist());
        let mut c = ok;
        c.primary_faction = 0;
        assert!(!c.may_assist());
        let mut c = ok;
        c.client_pet = true;
        assert!(!c.may_assist());
        // a gray attacker does not draw a low level helper, a level 50 or always_aggro one does
        let mut c = ok;
        c.attacker_con = con::GRAY;
        assert!(!c.may_assist());
        c.level = 50;
        assert!(c.may_assist());
        c.level = 10;
        c.always_aggro = true;
        assert!(c.may_assist());
        // the same faction as the sender with ignore_primary_assist stays out
        let mut c = ok;
        c.same_faction_as_sender = true;
        c.ignore_primary_assist = true;
        assert!(!c.may_assist());
        c.ignore_primary_assist = false;
        assert!(c.may_assist());
        assert!(is_friend(value::ALLY) && is_friend(value::AMIABLY));
        assert!(!is_friend(value::INDIFFERENTLY));
    }

    /// `npc_to_npc_aggro_scan` hands `npc_will_aggro_npc` only the NPCs its grid returns for the scanner's
    /// aggro range. Every NPC the full walk would have found a victim is among them.
    #[tokio::test(flavor = "current_thread")]
    async fn the_npc_scan_grid_holds_every_victim_the_full_walk_finds() {
        use crate::npc_types::NpcType;
        use std::sync::Arc;
        let (mut s, _rx) = crate::itest::server(
            0,
            crate::itest::dead_db(),
            vec![crate::itest::test_zone_row()],
        );
        let mut z = crate::zone::Zone::new(&s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0);
        z.can_combat = true;
        s.zone = Some(z);
        let mut seed = 11u64;
        let mut rand = move |hi: f32| {
            seed = seed
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            ((seed >> 33) as f32) / (u32::MAX as f32 / 2.0) * hi
        };
        for i in 0..240 {
            let mut t = NpcType {
                class_: 1,
                level: 20,
                max_hp: 1000,
                current_hp: 1000,
                // a mix of ranges, and one that is not a number's friend
                aggroradius: [70, 40, 120, 0][i % 4],
                ..Default::default()
            };
            // the scanners are faction 1, what they fight is faction -4 (`special_minus_four`)
            t.combat.faction = if i % 3 == 0 { 1 } else { -4 };
            let p = [rand(500.0), rand(500.0), 3.0, 0.0];
            let id = s.add_npc(crate::npc::Npc::new(Arc::new(t), 0, p, None));
            let n = s.entity.npcs.get_mut(&id).unwrap();
            n.spawned = true;
            n.npc_aggro = true;
        }
        let ids: Vec<u16> = s.entity.npcs.keys().copied().collect();
        let mut finds = 0;
        for &scanner in &ids {
            let (at, radius) = {
                let n = &s.entity.npcs[&scanner];
                (n.position, n.aggro_range())
            };
            let grid = crate::spatial_grid::SpatialGrid::from_positions(
                radius.clamp(50.0, 500.0),
                s.entity.npcs.iter().map(|(&id, n)| (id, n.position)),
            );
            let near = grid.near(at, radius);
            for &victim in ids.iter().filter(|&&v| v != scanner) {
                if s.npc_will_aggro_npc(scanner, victim) {
                    finds += 1;
                    assert!(near.contains(&victim), "{scanner} -> {victim} at {radius}");
                }
            }
        }
        assert!(finds > 20, "the scan finds victims here: {finds}");
    }

    /// aggro.cpp:400-410 and 575-600: an NPC passes over a bot's pet or swarm pet unless
    /// Aggro:AggroBotPets is on, a merc unless Aggro:AggroPlayerPets is, and over both when the
    /// client behind them is a GM; a bot's swarm pet scans for nobody. Before, the rules did not
    /// reach a swarm pet or a merc, and the GM flag did not reach a bot's pet.
    #[tokio::test(flavor = "current_thread")]
    async fn the_pets_of_bots_and_clients_are_attacked_by_their_rules() {
        let (mut s, _rx) = crate::itest::server(
            0,
            crate::itest::dead_db(),
            vec![crate::itest::test_zone_row()],
        );
        let mut z = crate::zone::Zone::new(&s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0);
        z.can_combat = true;
        s.zone = Some(z);
        let npc = |faction: i32| {
            let mut t = crate::npc_types::NpcType {
                class_: 1,
                level: 20,
                max_hp: 1000,
                current_hp: 1000,
                aggroradius: 70,
                ..Default::default()
            };
            t.combat.faction = faction;
            let mut n = crate::npc::Npc::new(std::sync::Arc::new(t), 0, [0.0; 4], None);
            (n.spawned, n.npc_aggro) = (true, true);
            n
        };
        let scanner = s.add_npc(npc(1));
        let client = crate::client::Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
        let client = s.entity.add_client(client);
        let row = eq_db_repos::tables::bot_data::BotData {
            bot_id: 7,
            class_: 1,
            level: 20,
            ..Default::default()
        };
        let mut bot = crate::bot::spawn::bot_from_data(&row, None);
        bot.bot.as_deref_mut().expect("a bot").owner = Some(client);
        let bot = s.add_npc(bot);
        let pet = crate::pets::PetState::new(bot, vec![], 1, 0, 0);
        let swarm = || crate::pet_kinds::SwarmInfo {
            owner: bot,
            owner_bonus: Default::default(),
            duration: crate::timer::Timer::disabled(),
            target: 0,
        };
        let mut victim = npc(-4);
        victim.pet = Some(pet);
        let bot_pet = s.add_npc(victim);
        let mut victim = npc(-4);
        victim.swarm = Some(swarm());
        let bot_swarm = s.add_npc(victim);
        let mut victim = npc(-4);
        victim.merc = Some(Box::new(crate::merc::MercState {
            owner: client,
            ..Default::default()
        }));
        let merc = s.add_npc(victim);
        for (victim, rule) in [
            (bot_pet, "Aggro:AggroBotPets"),
            (bot_swarm, "Aggro:AggroBotPets"),
            (merc, "Aggro:AggroPlayerPets"),
        ] {
            for (on, gm, attacked) in [(false, 0, false), (true, 0, true), (true, 1, false)] {
                s.rules.set(rule, &on.to_string());
                s.entity.clients.get_mut(&client).unwrap().pp.gm = gm;
                let got = s.npc_will_aggro_npc(scanner, victim);
                assert_eq!(got, attacked, "{victim} {rule}={on} gm {gm}");
            }
        }
        let mut hunter = npc(1);
        hunter.swarm = Some(swarm());
        let hunter = s.add_npc(hunter);
        let prey = s.add_npc(npc(-4));
        assert!(s.npc_will_aggro_npc(scanner, prey));
        assert!(
            !s.npc_will_aggro_npc(hunter, prey),
            "an owned mob never scans"
        );
        // the owners leave: GetOwner() finds nothing, so neither the rule nor the scan asks
        s.rules.set("Aggro:AggroPlayerPets", "false");
        s.entity.clients.remove(&client);
        assert!(s.npc_will_aggro_npc(scanner, merc), "a merc left behind");
        s.entity.npcs.remove(&bot);
        assert!(
            s.npc_will_aggro_npc(hunter, prey),
            "a swarm pet left behind"
        );
    }

    /// The NPC-to-NPC scan is part of the idle branch of `AI_Process`, after `if (IsCasting()) return;` (mob_ai.cpp:973, :1391): a
    /// scanner in the middle of a cast hates nobody and its scan timer is not asked, so it is still due when the cast ends.
    #[tokio::test(flavor = "current_thread")]
    async fn a_casting_npc_does_not_scan_for_npcs_and_keeps_its_timer_due() {
        use crate::npc_types::NpcType;
        use std::sync::Arc;
        for casting in [false, true] {
            let (mut s, _rx) = crate::itest::server(
                0,
                crate::itest::dead_db(),
                vec![crate::itest::test_zone_row()],
            );
            let mut z = crate::zone::Zone::new(&s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0);
            z.can_combat = true;
            s.zone = Some(z);
            crate::timer::set_for_test(10_000);
            let mk = |faction: i32| {
                let mut t = NpcType {
                    class_: 1,
                    level: 20,
                    max_hp: 1000,
                    current_hp: 1000,
                    aggroradius: 70,
                    ..Default::default()
                };
                t.combat.faction = faction;
                crate::npc::Npc::new(Arc::new(t), 0, [10.0, 10.0, 3.0, 0.0], None)
            };
            let scanner = s.add_npc(mk(1));
            let victim = s.add_npc(mk(-4));
            for id in [scanner, victim] {
                let n = s.entity.npcs.get_mut(&id).unwrap();
                n.spawned = true;
            }
            let n = s.entity.npcs.get_mut(&scanner).unwrap();
            n.npc_aggro = true;
            let mut t = Timer::new(5000);
            t.trigger();
            n.ai.scan_area = Some(t);
            if casting {
                n.mob.casting.active = Some(crate::spells::Cast::npc(
                    Arc::new(crate::spell_effects::tests::spell(5303, 193, 1, 0, true)),
                    victim,
                    30_000,
                    0,
                    0,
                ));
            }
            s.npc_to_npc_aggro_scan();
            let n = s.entity.npcs.get_mut(&scanner).unwrap();
            let hated = n.combat.hate.contains(victim);
            let due = n.ai.scan_area.as_mut().unwrap().check();
            if casting {
                assert!(!hated, "a casting NPC scans nothing");
                assert!(due, "and its timer was not asked");
            } else {
                assert!(hated, "the idle NPC hates the NPC it dislikes");
            }
        }
    }
}
