//! The table-driven Lua_Mob / Lua_NPC / Lua_Client methods that read one live value of the zone
//! (`QuestHost::mob_get`, keyed by the Lua name) or change one (`MobOp::Set`). One row per method:
//! the zone answers with a number, the row says how the script sees it.

use mlua::{UserDataMethods, Value, Variadic};

use crate::bindings::Ent;
use crate::host::{EntKind, HostAction, MobOp, MobQuery};

/// Which script class has the method (a call on another kind is the Lua "nil value" error).
#[derive(Clone, Copy, PartialEq)]
enum Who {
    Mob,
    Npc,
    Client,
    /// a `Merc` (`Lua_Merc`: the zone says whether the entity is one)
    Merc,
    /// `Client` and `Merc` both have the method (`Sit`, `Stand`)
    ClientOrMerc,
    /// `Client` and `Bot` both have the method (`GetBaseSTR` ...)
    ClientOrBot,
}

#[derive(Clone, Copy)]
enum Ty {
    Int,
    Float,
    Bool,
    /// an entity id: the script gets the mob (a null one for 0)
    Ent,
    /// text (`QuestHost::mob_get_str`)
    Str,
    /// a table of numbers (`QuestHost::mob_get_list`)
    List,
}
use Ty::*;
use Who::*;

/// (Lua name, class, how the script sees the answer)
const GETTERS: &[(&str, Who, Ty)] = &[
    ("CheckNPCFactionAlly", Npc, Int),
    ("GetReverseFactionCon", Mob, Int),
    ("IsEliteMaterialItem", Mob, Int),
    ("GetHerosForgeModel", Mob, Int),
    ("GetSkill", Mob, Int),
    ("GetSkillDmgAmt", Mob, Int),
    ("GetMeleeDamageMod_SE", Mob, Int),
    ("GetMeleeMinDamageMod_SE", Mob, Int),
    ("GetSkillDmgTaken", Mob, Int),
    ("GetModSkillDmgTaken", Mob, Int),
    ("GetCasterLevel", Mob, Int),
    ("GetSpecializeSkillValue", Mob, Int),
    ("GetHandToHandDamage", Mob, Int),
    ("GetHandToHandDelay", Mob, Int),
    ("GetItemHPBonuses", Mob, Int),
    ("GetSpellHPBonuses", Mob, Int),
    ("IsAlwaysAggro", Mob, Bool),
    ("IsControllableBoat", Mob, Bool),
    ("IsHorse", Mob, Bool),
    ("IsPetOwnerNPC", Mob, Bool),
    ("IsPetOwnerBot", Mob, Bool),
    ("IsPetOwnerOfClientBot", Mob, Bool),
    ("HasSpellEffect", Mob, Bool),
    ("HasProcs", Mob, Bool),
    ("CanThisClassDualWield", Mob, Bool),
    ("CanClassEquipItem", Mob, Bool),
    ("CanRaceEquipItem", Mob, Bool),
    ("GetAllowBeneficial", Mob, Bool),
    ("IsBeneficialAllowed", Mob, Bool),
    ("GetNPCFactionID", Npc, Int),
    ("GetPetOrder", Mob, Int),
    ("GetActSpellDuration", Mob, Int),
    ("GetActSpellCasttime", Mob, Int),
    ("GetActSpellRange", Mob, Float),
    ("AutoSplitEnabled", Client, Bool),
    ("GetBandolierName", Client, Str),
    ("GetBandolierItemName", Client, Str),
    ("GetBandolierItemIcon", Client, Int),
    ("GetPotionBeltItemName", Client, Str),
    ("GetPotionBeltItemIcon", Client, Int),
    ("IsTargetLockPet", Mob, Bool),
    ("IsAnimation", Mob, Bool),
    ("IsTemporaryPet", Mob, Bool),
    ("GetPetSpellID", Npc, Int),
    ("IsAutoFireEnabled", Client, Bool),
    ("GetDuelTarget", Client, Int),
    ("AccountName", Client, Str),
    ("GetClassAbbreviation", ClientOrBot, Str),
    ("GetRaceAbbreviation", ClientOrBot, Str),
    ("IsMultiQuestEnabled", Npc, Bool),
    ("HasAISpellEffect", Npc, Bool),
    ("HasSpecialAbilities", Npc, Bool),
    ("GetSpellScale", Npc, Float),
    ("GetSpellFocusDMG", Npc, Int),
    ("GetRunspeed", Mob, Float),
    ("GetClientMaxLevel", Client, Int),
    ("CalcCurrentWeight", Client, Int),
    ("GetEnvironmentDamageModifier", Client, Int),
    ("GetInvulnerableEnvironmentDamage", Client, Bool),
    ("GetAAEXPPercentage", Client, Int),
    ("GetWalkspeed", Mob, Float),
    ("IsBerserk", Mob, Bool),
    ("IsTargeted", Mob, Bool),
    ("GetSpellFocusHeal", Npc, Int),
    ("GetScore", Npc, Int),
    ("GetHealScale", Npc, Float),
    // ---- NPC state the zone keeps ----
    ("GetAccuracyRating", Npc, Int),
    ("GetAvoidanceRating", Npc, Int),
    ("GetRawAC", Npc, Int),
    ("GetAttackDelay", Npc, Int),
    ("GetAttackSpeed", Npc, Float),
    ("GetSlowMitigation", Mob, Float),
    ("GetFollowDistance", Mob, Int),
    // Perl's Mob::GetEquipmentMaterial / GetEquipmentColor / GetArmorTint (material slot 0..8); the C++
    // Lua classes leave them out, the server's illusion plugins call them
    ("GetEquipmentMaterial", Mob, Int),
    ("GetEquipmentColor", Mob, Int),
    ("GetArmorTint", Mob, Int),
    ("GetFollowCanRun", Mob, Bool),
    ("GetKeepsSoldItems", Mob, Bool),
    ("GetNPCAggro", Npc, Bool),
    ("GetNPCSpellsID", Npc, Int),
    ("GetNPCSpellsEffectsID", Npc, Int),
    ("GetNPCTintIndex", Npc, Int),
    ("GetPrimSkill", Npc, Int),
    ("GetSecSkill", Npc, Int),
    ("IsAnimal", Npc, Bool),
    ("IsGuarding", Npc, Bool),
    ("IsRaidTarget", Mob, Bool),
    ("IsRareSpawn", Mob, Bool),
    ("IsUnderwaterOnly", Mob, Bool),
    ("GetMaxWp", Npc, Int),
    ("GetWaypointMax", Npc, Int),
    ("GetMaxDamage", Npc, Int),
    ("GetNPCHate", Npc, Int),
    // lua_npc.cpp: both return the entity id (an int), 0 without a swarm
    ("GetSwarmOwner", Npc, Int),
    ("GetSwarmTarget", Npc, Int),
    ("IsLDoNTrapped", Npc, Bool),
    ("GetLDoNTrapType", Npc, Int),
    ("GetLDoNTrapSpellID", Npc, Int),
    ("IsLDoNLocked", Npc, Bool),
    ("GetLDoNLockedSkill", Npc, Int),
    ("IsLDoNTrapDetected", Npc, Bool),
    // ---- Entity ----
    ("IsMob", Mob, Bool),
    ("IsAura", Mob, Bool),
    ("IsBeacon", Mob, Bool),
    ("IsDoor", Mob, Bool),
    ("IsEncounter", Mob, Bool),
    ("IsObject", Mob, Bool),
    ("IsTrap", Mob, Bool),
    // ---- Mob state ----
    ("GetAC", Mob, Int),
    ("GetATK", Mob, Int),
    ("CalcATK", Client, Int),
    ("GetModVulnerability", Mob, Int),
    ("GetDisplayAC", Mob, Int),
    ("GetHaste", Mob, Int),
    ("GetExtraHaste", Mob, Int),
    ("GetMana", Mob, Int),
    ("GetManaRatio", Mob, Float),
    ("GetBaseSize", Mob, Float),
    ("GetAggroRange", Mob, Float),
    ("GetAssistRange", Mob, Float),
    ("GetOrigBodyType", Mob, Int),
    ("GetInvisibleLevel", Mob, Int),
    ("GetInvisibleUndeadLevel", Mob, Int),
    ("SeeInvisible", Mob, Int),
    ("SeeInvisibleUndead", Mob, Int),
    ("SeeHide", Mob, Bool),
    ("SeeImprovedHide", Mob, Bool),
    ("GetSpecialAbility", Mob, Int),
    ("GetSpecialAbilityParam", Mob, Int),
    ("GetFlurryChance", Mob, Int),
    ("GetHeroicStrikethrough", Mob, Int),
    ("GetResist", Mob, Int),
    ("GetPhR", Mob, Int),
    ("GetCorruption", Mob, Int),
    ("GetLevelCon", Mob, Int),
    ("IsAIControlled", Mob, Bool),
    ("IsRoamer", Mob, Bool),
    ("IsMoving", Mob, Bool),
    ("IsTargetable", Mob, Bool),
    ("IsBoat", Mob, Bool),
    ("IsDestructibleObject", Mob, Bool),
    ("IsFindable", Mob, Bool),
    ("IsTrackable", Mob, Bool),
    ("IsCharmed", Mob, Bool),
    ("Charmed", Mob, Bool),
    ("IsFamiliar", Mob, Bool),
    ("IsPetOwnerClient", Mob, Bool),
    ("IsWarriorClass", Mob, Bool),
    ("IsPureMeleeClass", Mob, Bool),
    ("IsIntelligenceCasterClass", Mob, Bool),
    ("IsWisdomCasterClass", Mob, Bool),
    ("HasShieldEquipped", Mob, Bool),
    ("HasTwoHanderEquipped", Mob, Bool),
    ("HasTwoHandBluntEquipped", Mob, Bool),
    ("CanThisClassDoubleAttack", Mob, Bool),
    ("CanThisClassParry", Mob, Bool),
    ("CanThisClassDodge", Mob, Bool),
    ("CanThisClassRiposte", Mob, Bool),
    ("CanThisClassBlock", Mob, Bool),
    ("IsAttackAllowed", Mob, Bool),
    ("HasOwner", Mob, Bool),
    ("HasPet", Mob, Bool),
    ("GetPetType", Mob, Int),
    ("GetBuffSlotFromType", Mob, Int),
    ("GetPet", Mob, Ent),
    ("GetUltimateOwner", Mob, Ent),
    ("GetMobTypeIdentifier", Mob, Int),
    ("GetArchetypeName", Mob, Str),
    ("GetClassPlural", Mob, Str),
    ("GetRacePlural", Mob, Str),
    // ---- Client: money, crystals, lists ----
    ("GetMoney", Client, Int),
    ("GetCarriedPlatinum", Client, Int),
    ("GetEndurance", Mob, Int),
    ("GetEndurancePercent", Mob, Int),
    ("GetAAPercent", Client, Int),
    ("GetAAExp", Client, Int),
    ("GetBandolierItemID", Client, Int),
    ("GetPotionBeltItemID", Client, Int),
    ("GetSpellIDByBookSlot", Client, Int),
    ("GetSkillPoints", Client, Int),
    ("GetStartZone", Client, Int),
    ("GetIP", Client, Int),
    ("Connected", Client, Bool),
    ("GetEXPForLevel", Client, Int),
    ("GetEXPPercentage", Client, Int),
    ("GetZoneFlags", Client, List),
    ("GetScribedSpells", Client, List),
    ("GetLearnedDisciplines", Client, List),
    // ---- Client state the profile keeps ----
    ("GetAnon", Client, Int),
    ("GetAFK", Client, Int),
    ("GetBaseFace", Client, Int),
    ("GetFace", Client, Int),
    ("GetBaseSTR", ClientOrBot, Int),
    ("GetBaseSTA", ClientOrBot, Int),
    ("GetBaseCHA", ClientOrBot, Int),
    ("GetBaseDEX", ClientOrBot, Int),
    ("GetBaseINT", ClientOrBot, Int),
    ("GetBaseAGI", ClientOrBot, Int),
    ("GetBaseWIS", ClientOrBot, Int),
    ("GetEXP", Client, Int),
    ("GetPVPPoints", Client, Int),
    ("GetRadiantCrystals", Client, Int),
    ("GetEbonCrystals", Client, Int),
    ("GetRaidPoints", Client, Int),
    ("GetGroupPoints", Client, Int),
    ("GetTotalSecondsPlayed", Client, Int),
    ("GetHorseId", Client, Int),
    ("GetAAPoints", Client, Int),
    ("InZone", Client, Bool),
    ("IsMedding", Client, Bool),
    ("GetTargetRingX", Client, Float),
    ("GetTargetRingY", Client, Float),
    ("GetTargetRingZ", Client, Float),
    ("GetAggroCount", Client, Int),
    ("CalcPriceMod", Client, Float),
    ("TGB", Client, Bool),
    ("GetAA", Mob, Int),
    ("GetAAByAAID", Mob, Int),
    ("GetSkillTrainLevel", Client, Int),
    ("GetHunger", Client, Int),
    ("GetThirst", Client, Int),
    ("GetIntoxication", Client, Int),
    ("GetItemCooldown", Client, Int),
    ("GetDisciplineTimer", Client, Int),
    ("GetMeleeMitigation", Mob, Int),
    ("GetWeaponDamageBonus", Mob, Int),
    ("CalcEXP", Client, Int),
    ("GetInstrumentMod", ClientOrBot, Int),
    // lua_merc.cpp
    ("GetCostFormula", Merc, Int),
    ("GetHatedCount", Merc, Int),
    ("GetMaxMeleeRangeToTarget", Merc, Float),
    ("GetMercenaryCharacterID", Merc, Int),
    ("GetMercenaryID", Merc, Int),
    ("GetMercenaryNameType", Merc, Int),
    ("GetMercenaryOwner", Merc, Ent),
    ("GetMercenarySubtype", Merc, Int),
    ("GetMercenaryTemplateID", Merc, Int),
    ("GetMercenaryType", Merc, Int),
    ("GetOwnerOrSelf", Merc, Ent),
    ("GetProficiencyID", Merc, Int),
    ("GetStance", Merc, Int),
    ("GetTierID", Merc, Int),
    ("HasOrMayGetAggro", Merc, Bool),
    ("IsMercenaryCaster", Merc, Bool),
    ("IsMercenaryCasterCombatRange", Merc, Bool),
];

/// (Lua name, class): `MobOp::Set { key: name, args }` with the numeric arguments of the call
const SETTERS: &[(&str, Who)] = &[
    ("SetAllowBeneficial", Mob),
    ("BreakInvis", Client),
    ("RemovePet", Mob),
    ("RecalculateSkills", Npc),
    ("CheckIncreaseSkill", Client),
    ("CheckSpecializeIncrease", Client),
    ("OpenLFGuildWindow", Client),
    ("ModVulnerability", Mob),
    ("BuffFadeNonPersistDeath", Mob),
    ("SetPet", Mob),
    ("CheckNumHitsRemaining", Mob),
    ("DisplayWaypointInfo", Npc),
    ("DescribeSpecialAbilities", Npc),
    ("ResetLeadershipAA", Client),
    ("ClearXTargets", Client),
    ("SetStats", Client),
    ("IncStats", Client),
    ("SetMaterial", Client),
    ("SetPrimaryWeaponOrnamentation", Client),
    ("SetSecondaryWeaponOrnamentation", Client),
    ("MultiQuestEnable", Npc),
    ("SetPetSpellID", Npc),
    ("SetSpellFocusDMG", Npc),
    ("SetSpellFocusHeal", Npc),
    ("GoFish", Client),
    ("LeaveGroup", Client),
    ("SetItemCooldown", Client),
    ("ResetItemCooldown", Client),
    ("LoadZoneFlags", Client),
    ("SendWearChange", Mob),
    ("SetAFK", Client),
    ("SetSkillPoints", Client),
    ("TrainDisc", Client),
    ("SetBaseClass", Client),
    ("SetFeigned", Client),
    ("SetClientMaxLevel", Client),
    ("SetConsumption", Client),
    ("SetEXPEnabled", Client),
    ("SetEnvironmentDamageModifier", Client),
    ("SetInvulnerableEnvironmentDamage", Client),
    ("AddLDoNLoss", Client),
    ("AddLDoNWin", Client),
    ("RemoveLDoNLoss", Client),
    ("RemoveLDoNWin", Client),
    ("SetLDoNPoints", Client),
    ("SetAAEXPPercentage", Client),
    ("SetSlotTint", Mob),
    ("SetPetOrder", Mob),
    ("SetPetType", Mob),
    ("ResetDisciplineTimer", Client),
    ("ResetAllDisciplineTimers", Client),
    ("ResetCastbarCooldownBySlot", Client),
    ("ResetAllCastbarCooldowns", Client),
    ("ResetCastbarCooldownBySpellID", Client),
    ("ForageItem", Client),
    ("Kick", Client),
    ("WorldKick", Client),
    ("SetDueling", Client),
    ("SetDuelTarget", Client),
    ("AddAISpellEffect", Npc),
    ("RemoveAISpellEffect", Npc),
    ("SetSp2", Npc),
    ("SetFollowDistance", Mob),
    ("WearChange", Mob),
    ("SetFollowCanRun", Mob),
    ("SetKeepsSoldItems", Mob),
    ("SetPrimSkill", Npc),
    ("SetSecSkill", Npc),
    ("SetNPCTintIndex", Npc),
    ("SetSaveWaypoint", Npc),
    ("SetCopper", Npc),
    ("SetSilver", Npc),
    ("SetGold", Npc),
    ("SetPlatinum", Npc),
    ("AddCash", Npc),
    ("SetLDoNTrapped", Npc),
    ("SetLDoNTrapType", Npc),
    ("SetLDoNTrapSpellID", Npc),
    ("SetLDoNLocked", Npc),
    ("SetLDoNLockedSkill", Npc),
    ("SetLDoNTrapDetected", Npc),
    ("AddEbonCrystals", Client),
    ("AddRadiantCrystals", Client),
    ("RemoveEbonCrystals", Client),
    ("RemoveRadiantCrystals", Client),
    ("SetEbonCrystals", Client),
    ("SetRadiantCrystals", Client),
    ("AddPlatinum", Client),
    ("AddPVPPoints", Client),
    ("SetHunger", Client),
    ("Stand", ClientOrMerc),
    ("Sit", ClientOrMerc),
    ("Duck", Client),
    ("Freeze", Client),
    ("UnFreeze", Client),
    ("SetAnon", Client),
    ("SetHorseId", Client),
    ("SetThirst", Client),
    ("ChangeHairColor", Mob),
    ("ChangeBeardColor", Mob),
    ("ChangeEyeColor1", Mob),
    ("ChangeEyeColor2", Mob),
    ("ChangeHairStyle", Mob),
    ("ChangeLuclinFace", Mob),
    ("ChangeBeard", Mob),
    ("ChangeDrakkinHeritage", Mob),
    ("ChangeDrakkinTattoo", Mob),
    ("ChangeDrakkinDetails", Mob),
    ("ChangeHelmTexture", Mob),
    ("RestoreHealth", Mob),
    ("RestoreMana", Mob),
    ("RestoreEndurance", Mob),
    ("SetMana", Mob),
    ("UnStun", Mob),
    ("Gate", Mob),
    ("ResetAA", Client),
    ("RefundAA", Client),
    ("SetAAPoints", Client),
    ("SetStartZone", Client),
    ("CompleteTask", Client),
    ("FailTask", Client),
    ("IncrementAA", Client),
    ("SendToGuildHall", Client),
    ("GrantNameChange", Client),
    ("ClearNameChange", Client),
    ("SetHideMe", Client),
    ("SetLanguageSkill", Client),
    ("IncreaseLanguageSkill", Client),
    ("AddSkill", Client),
    ("MaxSkills", Client),
    ("SetTint", Client),
    ("Undye", Client),
    ("MemSpell", Client),
    ("ScribeSpell", Client),
    ("UnmemSpell", Client),
    ("UnmemSpellBySpellID", Client),
    ("UnmemSpellAll", Client),
    ("UnscribeSpell", Client),
    ("UnscribeSpellBySpellID", Client),
    ("UnscribeSpellAll", Client),
    ("TrainDiscBySpellID", Client),
    ("UntrainDisc", Client),
    ("UntrainDiscBySpellID", Client),
    ("UntrainDiscAll", Client),
    ("LearnDisciplines", Client),
    ("SetDestructibleObject", Mob),
    ("ScaleStats", Merc),
];

fn allowed(e: &Ent, who: Who, name: &str) -> mlua::Result<bool> {
    let is_merc = || e.host.mob_get(e.r.id, "IsMerc", [0.0; 2]) == Some(1.0);
    let ok = match (who, e.r.kind) {
        (_, EntKind::Null) => return Ok(false),
        (Mob, _) => true,
        (Npc, EntKind::Npc) | (Client, EntKind::Client) => true,
        (Merc, EntKind::Npc) => is_merc(),
        (ClientOrMerc, EntKind::Client) => true,
        (ClientOrMerc, EntKind::Npc) => is_merc(),
        (ClientOrBot, EntKind::Client) => true,
        (ClientOrBot, EntKind::Npc) => e.host.mob(e.r.id).is_some_and(|i| i.bot_id != 0),
        _ => false,
    };
    if ok {
        Ok(true)
    } else {
        Err(mlua::Error::runtime(format!(
            "attempt to call method '{name}' (a nil value)"
        )))
    }
}

/// The numbers of a call: numbers as they are, a flag as 0 / 1, an entity as its id.
fn nums(args: &Variadic<Value>) -> [f64; 4] {
    let mut out = [0.0; 4];
    for (o, a) in out.iter_mut().zip(args.iter()) {
        *o = match a {
            Value::Integer(i) => *i as f64,
            Value::Number(n) => *n,
            Value::Boolean(b) => f64::from(u8::from(*b)),
            // a mob by its entity id, a Lua_Item by its item id
            Value::UserData(u) => u.borrow::<Ent>().map_or_else(
                |_| {
                    u.borrow::<crate::item_api::Item>()
                        .map_or(0.0, |i| f64::from(i.id))
                },
                |e| f64::from(e.r.id),
            ),
            _ => 0.0,
        };
    }
    out
}

/// One row of `GETTERS` as a method: `bot_api` registers the rows a bot answers too under the `Bot` class.
pub(crate) fn add_getter<M: UserDataMethods<Ent>>(m: &mut M, name: &'static str) {
    let Some(&(_, who, ty)) = GETTERS.iter().find(|g| g.0 == name) else {
        return;
    };
    m.add_method(name, move |lua, e, args: Variadic<Value>| {
        let a = nums(&args);
        if matches!(ty, List) {
            let v = if allowed(e, who, name)? {
                e.host.mob_get_list(e.r.id, name)
            } else {
                None
            };
            return Ok(Value::Table(
                lua.create_sequence_from(v.unwrap_or_default())?,
            ));
        }
        if matches!(ty, Str) {
            let v = if allowed(e, who, name)? {
                e.host.mob_get_str(e.r.id, name, [a[0], a[1]])
            } else {
                None
            };
            return Ok(Value::String(lua.create_string(v.unwrap_or_default())?));
        }
        let v = if allowed(e, who, name)? {
            e.host.mob_get(e.r.id, name, [a[0], a[1]]).unwrap_or(0.0)
        } else {
            0.0
        };
        Ok(match ty {
            Int => Value::Integer(v as i64),
            Float => Value::Number(v),
            Bool => Value::Boolean(v != 0.0),
            Ent => Value::UserData(crate::api::mk(
                lua,
                &e.host,
                crate::api::kind_of(&e.host, v as u32),
            )?),
            Str | List => Value::Nil,
        })
    });
}

pub(crate) fn add_ent_methods<M: UserDataMethods<Ent>>(m: &mut M) {
    crate::exp_mod_api::add_client_methods(m);
    crate::lockout_api::add_client_methods(m);
    for &(name, _, _) in GETTERS {
        add_getter(m, name);
    }
    // HasNPCSpecialAtk(letters): every letter's special ability is set (Mob::HasNPCSpecialAtk); an unknown
    // letter is false, an empty string true
    m.add_method("HasNPCSpecialAtk", |_, e, parse: String| {
        const LETTERS: &[(char, u32)] = &[
            ('E', 2),
            ('F', 5),
            ('R', 3),
            ('r', 4),
            ('S', 1),
            ('T', 6),
            ('Q', 7),
            ('b', 9),
            ('m', 10),
            ('U', 12),
            ('M', 13),
            ('C', 14),
            ('N', 15),
            ('I', 16),
            ('D', 17),
            ('A', 19),
            ('B', 20),
            ('f', 21),
            ('O', 22),
            ('W', 23),
            ('H', 24),
            ('G', 25),
            ('g', 26),
            ('d', 27),
            ('Y', 11),
            ('L', 8),
            ('t', 29),
            ('n', 30),
            ('p', 31),
            ('J', 32),
            ('j', 33),
            ('o', 34),
            ('Z', 35),
            ('e', 36),
            ('h', 37),
        ];
        if !allowed(e, Mob, "HasNPCSpecialAtk")? {
            return Ok(false);
        }
        Ok(parse.chars().all(|ch| {
            LETTERS.iter().find(|l| l.0 == ch).is_some_and(|&(_, ab)| {
                e.host
                    .mob_get(e.r.id, "GetSpecialAbility", [f64::from(ab), 0.0])
                    .is_some_and(|v| v != 0.0)
            })
        }))
    });
    // GetConsiderColor(mob | level): the color name of the other's level against this mob's
    m.add_method("GetConsiderColor", |lua, e, other: Value| {
        let level = match &other {
            Value::UserData(u) => u.borrow::<Ent>().map_or(0, |o| {
                if o.live() {
                    o.host.mob_level(o.r.id)
                } else {
                    0
                }
            }),
            Value::Integer(i) => *i as i32,
            Value::Number(n) => *n as i32,
            _ => 0,
        };
        let v = if allowed(e, Mob, "GetConsiderColor")? {
            e.host
                .mob_get_str(e.r.id, "GetConsiderColor", [f64::from(level), 0.0])
        } else {
            None
        };
        lua.create_string(v.unwrap_or_default())
    });
    // CanBuffStack(spell_id, caster_level[, fail_if_overwrite]): -1 when it does not stack
    m.add_method(
        "CanBuffStack",
        |_, e, (spell, level, fail): (u32, u8, Option<bool>)| {
            if !allowed(e, Mob, "CanBuffStack")? {
                return Ok(-1);
            }
            let q = MobQuery::CanBuffStack {
                spell,
                level,
                fail_if_overwrite: fail.unwrap_or(false),
            };
            Ok(e.host.mob_query(e.r.id, q) as i32)
        },
    );
    // SetExtraHaste(haste[, need_to_save]): saved by default
    m.add_method(
        "SetExtraHaste",
        |_, e, (haste, save): (i32, Option<bool>)| {
            if allowed(e, Mob, "SetExtraHaste")? {
                e.host.act(HostAction::MobOp {
                    id: e.r.id,
                    op: MobOp::Set {
                        key: "SetExtraHaste",
                        args: [
                            f64::from(haste),
                            f64::from(u8::from(save.unwrap_or(true))),
                            0.0,
                            0.0,
                        ],
                    },
                });
            }
            Ok(())
        },
    );
    // IncreaseSkill(skill[, value = 1])
    m.add_method(
        "IncreaseSkill",
        |_, e, (skill, value): (i32, Option<i32>)| {
            if allowed(e, Client, "IncreaseSkill")? {
                e.host.act(HostAction::MobOp {
                    id: e.r.id,
                    op: MobOp::Set {
                        key: "IncreaseSkill",
                        args: [f64::from(skill), f64::from(value.unwrap_or(1)), 0.0, 0.0],
                    },
                });
            }
            Ok(())
        },
    );
    // SetBindPoint([to_zone[, to_instance[, x[, y[, z]]]]]): the current zone and position without arguments
    // DyeArmorBySlot(material slot, red, green, blue[, use_tint]): the color goes as one 0xRRGGBB number
    m.add_method(
        "DyeArmorBySlot",
        |_, e, (slot, r, g, b, tint): (u8, u8, u8, u8, Option<u8>)| {
            if allowed(e, Client, "DyeArmorBySlot")? {
                let color = (u32::from(r) << 16) | (u32::from(g) << 8) | u32::from(b);
                e.host.act(HostAction::MobOp {
                    id: e.r.id,
                    op: MobOp::Set {
                        key: "DyeArmorBySlot",
                        args: [
                            f64::from(slot),
                            f64::from(color),
                            f64::from(tint.unwrap_or(0)),
                            0.0,
                        ],
                    },
                });
            }
            Ok(())
        },
    );
    // RandomizeFeatures([send_illusion[, set_variables]]): false for a race that is not a player race
    // (IsPlayerRace)
    m.add_method(
        "RandomizeFeatures",
        |_, e, (send, save): (Option<bool>, Option<bool>)| {
            if !allowed(e, Mob, "RandomizeFeatures")? {
                return Ok(false);
            }
            let Some(race) = e.host.mob(e.r.id).map(|i| i.race) else {
                return Ok(false);
            };
            if !((1..=12).contains(&race) || matches!(race, 128 | 130 | 330 | 522)) {
                return Ok(false);
            }
            let flag = |b: Option<bool>| f64::from(u8::from(b.unwrap_or(true)));
            e.host.act(HostAction::MobOp {
                id: e.r.id,
                op: MobOp::Set {
                    key: "RandomizeFeatures",
                    args: [flag(send), flag(save), 0.0, 0.0],
                },
            });
            Ok(true)
        },
    );
    // SetAA(rank_id, value[, charges]): false for a rank of no ability or a value above its max level
    m.add_method(
        "SetAA",
        |_, e, (rank, value, charges): (i32, i32, Option<i32>)| {
            if !allowed(e, Mob, "SetAA")? {
                return Ok(false);
            }
            let ok = e.host.mob_get(
                e.r.id,
                "SetAA:Check",
                [f64::from(rank), f64::from(value as u32)],
            ) == Some(1.0);
            if ok {
                e.host.act(HostAction::MobOp {
                    id: e.r.id,
                    op: MobOp::Set {
                        key: "SetAA",
                        args: [
                            f64::from(rank),
                            f64::from(value as u32),
                            f64::from(charges.unwrap_or(0) as u32),
                            0.0,
                        ],
                    },
                });
            }
            Ok(ok)
        },
    );
    m.add_method("SetBindPoint", |_, e, a: Variadic<Value>| {
        if allowed(e, Client, "SetBindPoint")? {
            let n = |i: usize| match a.get(i) {
                Some(Value::Integer(v)) => *v as f64,
                Some(Value::Number(v)) => *v,
                _ => 0.0,
            };
            // the six argument form is Client::SetBindPoint2: the heading is given too
            if a.len() >= 6 {
                e.host.act(HostAction::MobOp {
                    id: e.r.id,
                    op: MobOp::SetBindPoint2 {
                        to_zone: n(0) as i32,
                        to_instance: n(1) as u32,
                        loc: [n(2) as f32, n(3) as f32, n(4) as f32, n(5) as f32],
                    },
                });
                return Ok(());
            }
            let packed = if a.is_empty() {
                0.0
            } else {
                ((n(0) as i64 + 1) << 16 | (n(1) as i64 & 0xFFFF)) as f64
            };
            e.host.act(HostAction::MobOp {
                id: e.r.id,
                op: MobOp::Set {
                    key: "SetBindPoint",
                    args: [packed, n(2), n(3), n(4)],
                },
            });
        }
        Ok(())
    });
    for &(name, who) in SETTERS {
        m.add_method(name, move |lua, e, args: Variadic<Value>| {
            // a bot sits and stands through `Bot::Sit` / `Bot::Stand` (these instance methods hide the Bot class's)
            if matches!(name, "Sit" | "Stand")
                && e.r.kind == EntKind::Npc
                && e.host.mob(e.r.id).is_some_and(|i| i.bot_id != 0)
            {
                e.host.act(HostAction::MobOp {
                    id: e.r.id,
                    op: MobOp::BotSit { sit: name == "Sit" },
                });
                return Ok(());
            }
            if allowed(e, who, name)? {
                let args = nums(&args);
                if name == "AddPlatinum" {
                    // AddPlatinum -> AddMoneyToPP(platinum * 1000 copper)
                    crate::handin::note_money(lua, e.r.id, 0, 0, 0, args[0] as u32);
                }
                e.host.act(HostAction::MobOp {
                    id: e.r.id,
                    op: MobOp::Set { key: name, args },
                });
            }
            Ok(())
        });
    }
    // Lua_Merc::Suspend: false without an owner in the zone (`Merc::Suspend`), else the merc is suspended once
    // the script's event is over
    m.add_method("Suspend", |_, e, ()| {
        if !allowed(e, Merc, "Suspend")? {
            return Ok(false);
        }
        let ok = e.host.mob_get(e.r.id, "MercHasOwner", [0.0; 2]) == Some(1.0);
        if ok {
            e.host.act(HostAction::MobOp {
                id: e.r.id,
                op: MobOp::Set {
                    key: "MercSuspend",
                    args: [0.0; 4],
                },
            });
        }
        Ok(ok)
    });
}
