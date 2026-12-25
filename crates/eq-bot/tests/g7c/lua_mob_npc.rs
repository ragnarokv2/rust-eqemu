//! `Mob` methods on an NPC (gate G7): a GM bot spawns an NPC type whose `npc_types` row holds known values; a global
//! NPC script reads the stats, names, flags and ownership the C++ answers from that row when the NPC spawns and,
//! after setting state (extra haste, special abilities, nimbus effects, damage modifiers ...), a second later. The
//! answers go to data buckets and the scenario compares them with what the C++ gives. Runs a real stack (scratch
//! tables); skips without `EQEMU_SERVER_DIR`.

use std::collections::HashMap;
use std::time::Duration;

use crate::common::*;
use mysql_async::prelude::Queryable;

const TYPE: u32 = 1900101;
/// a second NPC next to the first (pets, combat range)
const OTHER: u32 = 1900102;
/// a third NPC that has nothing to fight (the first one has always_aggro and keeps to the GM), for the movement calls
const MOVER: u32 = 1900103;

/// (phase, statements, check expression, expected text): phase 0 is read when the NPC spawns plus a second, phase 1 is
/// set after that and read a second later
const CASES: &[(u8, &str, &str, &str)] = &[
    (
        0,
        "",
        "e.self:GetSTR() .. ',' .. e.self:GetSTA() .. ',' .. e.self:GetDEX() .. ',' .. e.self:GetINT() .. ',' .. e.self:GetWIS() .. ',' .. e.self:GetCHA()",
        "101,102,103,105,106,107",
    ),
    (
        0,
        "",
        "e.self:GetMR() .. ',' .. e.self:GetCR() .. ',' .. e.self:GetDR() .. ',' .. e.self:GetFR() .. ',' .. e.self:GetPR() .. ',' .. e.self:GetPhR() .. ',' .. e.self:GetCorruption()",
        "11,12,13,14,15,17,16",
    ),
    (
        0,
        "",
        "e.self:GetGender() .. ',' .. e.self:GetBaseGender() .. ',' .. e.self:GetBaseRace() .. ',' .. e.self:GetBodyType() .. ',' .. e.self:GetOrigBodyType()",
        "1,1,1,21,21",
    ),
    (
        0,
        "",
        "e.self:GetRaceName() .. ',' .. e.self:GetBaseRaceName() .. ',' .. e.self:GetRacePlural() .. ',' .. e.self:GetClassName() .. ',' .. e.self:GetClassPlural()",
        "Human,Human,Humans,Cleric,Clerics",
    ),
    (
        0,
        "",
        "e.self:GetTexture() .. ',' .. e.self:GetHelmTexture() .. ',' .. e.self:GetHerosForgeModel(0) .. ',' .. e.self:GetHerosForgeModel(7)",
        // the hero's forge model 7 of the row is 7 * 100 + the material slot
        "3,2,700,707",
    ),
    (0, "", "e.self:GetExtraHaste()", "0"),
    (
        0,
        "",
        "string.format('%.2f,%.2f', e.self:GetRunspeed(), e.self:GetWalkspeed())",
        // the NPC ctor scales the row (run 1.25 -> 50, walk 0.5 -> 18), as upstream does
        "50.00,18.00",
    ),
    (
        0,
        "",
        "tostring(e.self:IsAlwaysAggro()) .. ',' .. tostring(e.self:IsFindable()) .. ',' .. tostring(e.self:IsTrackable()) .. ',' .. tostring(e.self:IsAIControlled())",
        "true,true,true,true",
    ),
    (
        0,
        "",
        "tostring(e.self:IsHorse()) .. ',' .. tostring(e.self:IsBoat()) .. ',' .. tostring(e.self:IsControllableBoat()) .. ',' .. tostring(e.self:IsMoving()) .. ',' .. tostring(e.self:IsFamiliar()) .. ',' .. tostring(e.self:IsTemporaryPet()) .. ',' .. tostring(e.self:IsTargetLockPet())",
        "false,false,false,false,false,false,false",
    ),
    (
        0,
        "",
        "tostring(e.self:HasOwner()) .. ',' .. e.self:GetOwnerID() .. ',' .. tostring(e.self:GetOwner().null) .. ',' .. tostring(e.self:GetUltimateOwner().null) .. ',' .. tostring(e.self:IsPetOwnerClient()) .. ',' .. tostring(e.self:IsPetOwnerNPC()) .. ',' .. tostring(e.self:IsPetOwnerBot()) .. ',' .. tostring(e.self:IsPetOwnerOfClientBot())",
        "false,0,true,false,false,false,false,false",
    ),
    (
        0,
        "",
        "tostring(e.self:IsWarriorClass()) .. ',' .. tostring(e.self:IsPureMeleeClass()) .. ',' .. tostring(e.self:IsIntelligenceCasterClass()) .. ',' .. tostring(e.self:IsWisdomCasterClass())",
        "false,false,false,true",
    ),
    (
        0,
        "",
        "e.self:GetHPRatio() .. ',' .. e.self:GetMana() .. ',' .. e.self:GetManaRatio()",
        "100,200,100",
    ),
    (
        0,
        "",
        "e.self:BuffCount() .. ',' .. #e.self:GetBuffSpellIDs() .. ',' .. tostring(e.self:HasSpellEffect(1))",
        "0,0,false",
    ),
    (1, "e.self:SetMana(50)", "e.self:GetMana()", "50"),
    // SetGender is an illusion: the base gender stays
    (
        1,
        "e.self:SetGender(0)",
        "e.self:GetGender() .. ',' .. e.self:GetBaseGender()",
        "0,1",
    ),
    (
        1,
        "e.self:SetBodyType(5, true)",
        "e.self:GetBodyType() .. ',' .. e.self:GetOrigBodyType()",
        "5,5",
    ),
    (
        1,
        "e.self:SetExtraHaste(30); e.self:SetFlurryChance(5)",
        "e.self:GetExtraHaste() .. ',' .. e.self:GetFlurryChance()",
        "30,5",
    ),
    (
        1,
        "e.self:SetAllowBeneficial(true); e.self:SetDestructibleObject(true)",
        "tostring(e.self:GetAllowBeneficial()) .. ',' .. tostring(e.self:IsDestructibleObject())",
        "true,true",
    ),
    (
        1,
        "e.self:SetSpecialAbility(1, 1); e.self:SetSpecialAbilityParam(1, 0, 77)",
        "e.self:GetSpecialAbility(1) .. ',' .. e.self:GetSpecialAbilityParam(1, 0)",
        "1,77",
    ),
    (
        1,
        "e.self:AddNimbusEffect(5); e.self:AddNimbusEffect(8)",
        "e.self:GetNimbusEffect1() .. ',' .. e.self:GetNimbusEffect2() .. ',' .. e.self:GetNimbusEffect3()",
        "5,8,0",
    ),
    (
        1,
        "e.self:ModSkillDmgTaken(1, 25); e.self:ModVulnerability(2, 33)",
        "e.self:GetModSkillDmgTaken(1) .. ',' .. e.self:GetModVulnerability(2)",
        "25,33",
    ),
    (
        0,
        "",
        "e.self:GetArchetypeName() .. ',' .. e.self:GetDeityName() .. ',' .. e.self:GetPetType() .. ',' .. e.self:GetPetTypeName() .. ',' .. e.self:GetPetOrder()",
        "Caster,UNKNOWN DEITY,255,None,0",
    ),
    // hand to hand of a non monk: damage 2, delay 35
    (
        0,
        "",
        "e.self:GetHandToHandDamage() .. ',' .. e.self:GetHandToHandDelay() .. ',' .. e.self:GetHaste()",
        "2,35,100",
    ),
    // con at level 5 (the new con system): level 1 dark blue 4, 5 white 10, 10 and 20 red 13
    (
        0,
        "",
        "e.self:GetLevelCon(1) .. ',' .. e.self:GetLevelCon(5) .. ',' .. e.self:GetLevelCon(10) .. ',' .. e.self:GetLevelCon(20)",
        "4,10,13,13",
    ),
    (
        0,
        "",
        "e.self:GetConsiderColor(1) .. ',' .. e.self:GetConsiderColor(5) .. ',' .. e.self:GetConsiderColor(10) .. ',' .. e.self:GetConsiderColor(20)",
        "Dark Blue,White,Red,Red",
    ),
    // the type id of an NPC
    (0, "", "e.self:GetMobTypeIdentifier()", "1900101"),
    // an NPC may attack a client, and may not cast a beneficial spell on one
    (
        0,
        "",
        "tostring(e.self:IsAttackAllowed(gm)) .. ',' .. tostring(e.self:IsBeneficialAllowed(gm)) .. ',' .. tostring(e.self:IsAttackAllowed(e.self))",
        "true,false,true",
    ),
    (
        0,
        "",
        "e.self:GetSkillDmgAmt(1) .. ',' .. e.self:GetSkillDmgTaken(1)",
        "0,0",
    ),
    // the AI has started: the aggro and assist ranges are 70; the max stats are the stats; no ATK scale row
    (
        0,
        "eq.spawn2(1900102, 0, 0, e.self:GetX() + 2, e.self:GetY(), e.self:GetZ(), 0)",
        "e.self:GetAggroRange() .. ',' .. e.self:GetAssistRange() .. ',' .. e.self:GetATK() .. ',' .. tostring(e.self:CombatRange(m))",
        "70,70,0,true",
    ),
    (
        0,
        "",
        "e.self:GetMaxSTR() .. ',' .. e.self:GetMaxSTA() .. ',' .. e.self:GetMaxDEX() .. ',' .. e.self:GetMaxAGI() .. ',' .. e.self:GetMaxINT() .. ',' .. e.self:GetMaxWIS() .. ',' .. e.self:GetMaxCHA()",
        "101,102,103,104,105,106,107",
    ),
    // no map: everything is in sight and there is no ground
    (
        0,
        "",
        "tostring(e.self:CheckLoS(gm)) .. ',' .. tostring(e.self:CheckLoSToLoc(1, 2, 3)) .. ',' .. e.self:FindGroundZ(1, 2, 0) .. ',' .. tostring(e.self:IsAnimation())",
        "true,true,-99999,false",
    ),
    (0, "", "tostring(e.self:IsImmuneToSpell(200, gm))", "false"),
    // the row's levels 100 and 200 are 2 and 3 exactly (v % 100 == 0 needs no roll)
    (
        0,
        "",
        "e.self:SeeInvisible() .. ',' .. e.self:SeeInvisibleUndead() .. ',' .. tostring(e.self:SeeHide()) .. ',' .. tostring(e.self:SeeImprovedHide())",
        "2,3,true,true",
    ),
    // GetResist(type): 1 magic, 2 fire, 3 cold, 4 poison, 5 disease, 6 chromatic (the lowest of the five),
    // 7 prismatic (their average), 8 physical, 9 corruption, anything else 0
    (
        0,
        "",
        "e.self:GetResist(1) .. ',' .. e.self:GetResist(2) .. ',' .. e.self:GetResist(3) .. ',' .. e.self:GetResist(4) .. ',' .. e.self:GetResist(5) .. ',' .. e.self:GetResist(6) .. ',' .. e.self:GetResist(7) .. ',' .. e.self:GetResist(8) .. ',' .. e.self:GetResist(9) .. ',' .. e.self:GetResist(10)",
        "11,14,12,15,13,11,13,17,16,0",
    ),
    (
        0,
        "",
        "tostring(e.self:IsRooted()) .. ',' .. tostring(e.self:IsSilenced()) .. ',' .. tostring(e.self:IsAmnesiad()) .. ',' .. tostring(e.self:IsEnraged()) .. ',' .. tostring(e.self:IsBerserk()) .. ',' .. tostring(e.self:IsRoamer())",
        "false,false,false,false,false,false",
    ),
    // SetSeeInvisibleLevel is the best of the bonuses and this innate level, the undead level is set as it is
    (
        1,
        "e.self:SetSeeInvisibleLevel(5); e.self:SetSeeInvisibleUndeadLevel(7); e.self:SetPseudoRoot(true)",
        "e.self:SeeInvisible() .. ',' .. e.self:SeeInvisibleUndead() .. ',' .. tostring(e.self:IsRooted())",
        // a pseudo root only makes the NPC stand its ground: IsRooted is the rooted and permarooted flags
        "5,7,false",
    ),
    (
        1,
        "e.self:SetRunning(true)",
        "tostring(e.self:IsRunning())",
        "true",
    ),
    // a pet: SetPet gives the NPC the other one (a charmed pet type does not depop it), RemovePet takes it away again
    (
        1,
        "m:SetPetType(3); e.self:SetPet(m); e.self:SetPetOrder(2); e.self:SetPetType(3)",
        "tostring(e.self:GetPet():GetID() == m:GetID()) .. ',' .. e.self:GetPetOrder() .. ',' .. e.self:GetPetType() .. ',' .. e.self:GetPetTypeName()",
        "true,2,3,Charmed",
    ),
    (
        2,
        "e.self:RemovePet()",
        "tostring(e.self:GetPet().null) .. ',' .. tostring(m.valid)",
        "true,true",
    ),
    // TempName: digits are stripped and a unique number is added to the name; the clean name has none
    (
        2,
        "e.self:TempName('Tempy')",
        "e.self:GetName() .. ',' .. e.self:GetCleanName()",
        "Tempy000,Tempy",
    ),
    // an NPC of level 4 to 50 double attacks and dual wields (npc.cpp sets both skills); nothing is equipped, no
    // procs or specials; the default human size is 6 for either gender; nobody targets it (only a client's
    // OP_TargetMouse counts); a client without a faction is indifferent (5) to it; no buffs, no items, no bonuses
    (
        0,
        "",
        "tostring(e.self:CanThisClassDoubleAttack()) .. ',' .. tostring(e.self:CanThisClassDualWield())",
        "true,true",
    ),
    (
        0,
        "",
        "tostring(e.self:HasShieldEquipped()) .. ',' .. tostring(e.self:HasTwoHanderEquipped()) .. ',' .. tostring(e.self:HasTwoHandBluntEquipped()) .. ',' .. tostring(e.self:HasProcs()) .. ',' .. tostring(e.self:HasNPCSpecialAtk('E'))",
        "false,false,false,false,false",
    ),
    (
        0,
        "",
        "math.floor(e.self:GetDefaultRaceSize()) .. ',' .. math.floor(e.self:GetDefaultRaceSize(1)) .. ',' .. math.floor(e.self:GetDefaultRaceSize(1, 1))",
        "6,6,6",
    ),
    (
        0,
        "",
        "tostring(e.self:IsTargeted()) .. ',' .. e.self:GetReverseFactionCon(gm) .. ',' .. tostring(e.self:FindType(0))",
        "false,5,false",
    ),
    (
        0,
        "",
        "e.self:GetItemStat(1425, 'hp') .. ',' .. e.self:GetItemHPBonuses() .. ',' .. e.self:GetSpellHPBonuses() .. ',' .. e.self:GetMeleeMitigation() .. ',' .. e.self:GetHeroicStrikethrough() .. ',' .. e.self:IsEliteMaterialItem(0)",
        "0,0,0,0,0,0",
    ),
    // an item id the database lacks fits no class and no race
    (
        0,
        "",
        "tostring(e.self:CanClassEquipItem(99999999)) .. ',' .. tostring(e.self:CanRaceEquipItem(99999999))",
        "false,false",
    ),
    // SetRace/SetTexture send an illusion: the race changes (the base race does not), a player race flips the gender
    // to the default (0) and the helm texture stays
    (
        3,
        "e.self:SetRace(3); e.self:SetTexture(5)",
        "e.self:GetRace() .. ',' .. e.self:GetBaseRace() .. ',' .. e.self:GetGender() .. ',' .. e.self:GetTexture() .. ',' .. e.self:GetHelmTexture()",
        "3,1,0,5,2",
    ),
    (
        3,
        "e.self:SetHP(10); e.self:Heal()",
        "tostring(e.self:GetHP() == e.self:GetMaxHP())",
        "true",
    ),
    // an NPC has no endurance to restore
    (
        3,
        "e.self:SetMana(0); e.self:RestoreMana(); e.self:RestoreEndurance()",
        "e.self:GetMana() .. ',' .. e.self:GetEndurance()",
        "200,0",
    ),
    // a free NPC for the movement calls (this one keeps to the GM); SetCurrentWP reads back through GetWaypointID; the rest only sends packets or has no getter
    (
        3,
        "eq.spawn2(1900103, 0, 0, e.self:GetX() + 10, e.self:GetY(), e.self:GetZ(), 0); e.self:SetCurrentWP(3); e.self:SetFlyMode(1); e.self:SetOOCRegen(5); e.self:InterruptSpell(); e.self:RandomizeFeatures(false, false)",
        "e.self:GetWaypointID()",
        "3",
    ),
    // OP_WearChange and OP_Animation go to the client (the bot counts them below)
    (
        3,
        "e.self:WearChange(7, 1, 0); e.self:SetSlotTint(7, 10, 20, 30); e.self:SendWearChange(7); e.self:DoAnim(1)",
        "'sent'",
        "sent",
    ),
    // Kill: the second NPC dies (OP_Death) and is a corpse, no longer an NPC
    (
        3,
        "m:Kill()",
        "tostring(eq.get_entity_list():GetNPCByNPCTypeID(1900102).valid)",
        "false",
    ),
    // RemoveNimbusEffect zeroes the matching slot; SendToFixZ moves at once (no map: z + 0.1); the visual calls only
    // send packets (the bot counts them below; Opcode checks below)
    (
        4,
        // without its guard spot, or the idle NPC walks back to where it was spawned after each move
        "mv:SaveGuardSpot(true); e.self:RemoveNimbusEffect(5); g7sx, g7sy, g7sz = mv:GetX(), mv:GetY(), mv:GetZ(); mv:SendToFixZ(g7sx + 2, g7sy, g7sz); e.self:SendAppearanceEffect(1, 0, 0, 0, 0); e.self:SendSpellEffect(2, 1000, 0, false, 0); e.self:CameraEffect(500, 1.0); e.self:SendBeginCast(200, 1000); e.self:ProjectileAnimation(gm, 0, true, 1.0)",
        "e.self:GetNimbusEffect1() .. ',' .. e.self:GetNimbusEffect2() .. ',' .. e.self:GetNimbusEffect3() .. ',' .. tostring(mv:GetX() - g7sx > 1)",
        "0,8,0,true",
    ),
    // RunTo, WalkTo and NavigateTo each send the NPC toward a new point (a command to the same place is ignored while
    // it walks; none replans within half a second); a few seconds later it has moved
    (
        5,
        "g7x0, g7y0 = mv:GetX(), mv:GetY(); mv:RunTo(g7x0 + 30, g7y0, mv:GetZ())",
        "'run'",
        "run",
    ),
    (6, "mv:WalkTo(g7x0 + 60, g7y0, mv:GetZ())", "'walk'", "walk"),
    (
        7,
        "mv:NavigateTo(g7x0 + 90, g7y0, mv:GetZ())",
        "'navigate'",
        "navigate",
    ),
    (8, "", "tostring(math.abs(mv:GetX() - g7x0) > 0.05)", "true"),
    // StopNavigation: the NPC stands where it was a second later (within a step)
    (9, "g7x1 = mv:GetX(); mv:StopNavigation()", "'stop'", "stop"),
    (10, "", "tostring(math.abs(mv:GetX() - g7x1) < 3)", "true"),
    // TryMoveAlong moves the NPC along its heading; RemoveAllNimbusEffects clears the slots; Mesmerize mezzes
    (
        11,
        "g7px, g7py = mv:GetX(), mv:GetY(); mv:TryMoveAlong(10, 0, false)",
        "math.floor(math.sqrt((mv:GetX() - g7px) ^ 2 + (mv:GetY() - g7py) ^ 2)) > 5 and 'moved' or 'stayed'",
        "moved",
    ),
    (
        26,
        "e.self:RemoveAllNimbusEffects(); e.self:Mesmerize()",
        "e.self:GetNimbusEffect1() .. ',' .. e.self:GetNimbusEffect2() .. ',' .. e.self:GetNimbusEffect3() .. ',' .. tostring(e.self:IsMezzed())",
        "0,0,0,true",
    ),
    // a cleric has no block, dodge (at level 5), parry or riposte; the spell figures of a plain NPC are the spell's own,
    // but for the cleric's innate 5% of healing (spell 200 is Minor Healing)
    (
        0,
        "",
        "tostring(e.self:CanThisClassBlock()) .. ',' .. tostring(e.self:CanThisClassDodge()) .. ',' .. tostring(e.self:CanThisClassParry()) .. ',' .. tostring(e.self:CanThisClassRiposte())",
        "false,false,false,false",
    ),
    (
        0,
        "",
        "e.self:GetActSpellDamage(200, -100) .. ',' .. e.self:GetActSpellHealing(200, 100) .. ',' .. e.self:GetActDoTDamage(200, -100, gm) .. ',' .. e.self:GetActReflectedSpellDamage(200, -100, 50) .. ',' .. e.self:GetActSpellCost(200, 50) .. ',' .. e.self:GetActSpellDuration(200, 60) .. ',' .. e.self:GetActSpellCasttime(200, 3000) .. ',' .. math.floor(e.self:GetActSpellRange(200, 100))",
        "-100,105,-100,-50,50,60,3000,100",
    ),
    // HealDamage adds the amount (up to the maximum)
    (
        12,
        "e.self:SetHP(10); e.self:HealDamage(20, gm)",
        "tostring(e.self:GetHP() >= 30 and e.self:GetHP() <= 45)",
        "true",
    ),
    // NPCSpecialAttacks("SE") replaces the abilities with Summon and Enrage; ProcessSpecialAbilities takes id,level,params;
    // ClearSpecialAbilities zeroes them
    (
        13,
        "e.self:NPCSpecialAttacks('SE', 0)",
        "e.self:GetSpecialAbility(1) .. ',' .. e.self:GetSpecialAbility(2) .. ',' .. tostring(e.self:HasNPCSpecialAtk('S')) .. ',' .. tostring(e.self:HasNPCSpecialAtk('SE')) .. ',' .. tostring(e.self:HasNPCSpecialAtk('SR')) .. ',' .. e.self:GetSpecialAbility(99)",
        "1,1,true,true,false,0",
    ),
    (
        14,
        "e.self:ProcessSpecialAbilities('1,1^2,1,7')",
        "e.self:GetSpecialAbility(1) .. ',' .. e.self:GetSpecialAbility(2) .. ',' .. e.self:GetSpecialAbilityParam(2, 0)",
        "1,1,7",
    ),
    (
        15,
        "e.self:ClearSpecialAbilities()",
        "e.self:GetSpecialAbility(1) .. ',' .. e.self:GetSpecialAbility(2) .. ',' .. e.self:GetSpecialAbilityParam(2, 0)",
        "0,0,0",
    ),
    // SetTarget, FaceTarget (a moment later the NPC looks at the GM) and QuestSay (the bot checks the line below)
    (
        16,
        "e.self:SetTarget(gm); e.self:FaceTarget(gm); e.self:QuestSay(gm, 'g7c-questsay')",
        "'ok'",
        "ok",
    ),
    (
        17,
        "",
        "tostring((function() local d = math.abs(e.self:GetHeading() - e.self:CalculateHeadingToTarget(gm:GetX(), gm:GetY())) % 512 return d < 8 or d > 504 end)())",
        "true",
    ),
    // Spin turns the NPC by 5
    (
        18,
        "g7h1 = e.self:GetHeading(); e.self:Spin()",
        "string.format('%.0f', (e.self:GetHeading() - g7h1) % 512)",
        "5",
    ),
    // the attack calls: a melee skill attack with no weapon damage hurts nobody but gets the NPC hating the target; the
    // others only hurt (never heal); knockback and throwing do nothing for an NPC; no finishing blow
    (
        19,
        "e.self:DoMeleeSkillAttackDmg(mv, 0, 1, 0, 0, false); e.self:DoSpecialAttackDamage(gm, 1, 10, 1, -1, 0); e.self:DoArcheryAttackDmg(gm); e.self:DoThrowingAttackDmg(gm); e.self:DoKnockback(gm, 5, 5); e.self:ThrowingAttack(gm); e.self:RangedAttack(gm)",
        "tostring(gm:GetHP() <= gm:GetMaxHP()) .. ',' .. tostring(e.self:TryFinishingBlow(gm, 100))",
        "true,false",
    ),
    // GotoBind and Gate put an NPC back at its spawn point (the mover, then the first NPC)
    (
        20,
        "mv:SendToFixZ(g7sx + 7, g7sy, g7sz)",
        "tostring(math.abs(mv:GetX() - g7sx) > 4)",
        "true",
    ),
    (
        21,
        "mv:GotoBind()",
        "tostring(math.abs(mv:GetX() - g7sx) < 1)",
        "true",
    ),
    // Gate sends "{name} gates." (string 1031) and puts the NPC at its spawn point
    (
        22,
        "mv:Gate()",
        "tostring(math.abs(mv:GetX() - g7sx) < 1)",
        "true",
    ),
    // CloneAppearance copies race and gender (not the base race), not the name
    (
        24,
        "e.self:CloneAppearance(mv)",
        "e.self:GetRace() .. ',' .. e.self:GetGender() .. ',' .. e.self:GetBaseRace() .. ',' .. e.self:GetName()",
        "1,0,1,Tempy000",
    ),
    // idle values: behind itself, not charmed, nothing to stack with; an unknown AA rank is not set
    (
        25,
        "",
        "tostring(e.self:BehindMob()) .. ',' .. tostring(e.self:BehindMob(e.self)) .. ',' .. tostring(e.self:Charmed()) .. ',' .. e.self:CanBuffStack(200, 5) .. ',' .. tostring(e.self:SetAA(99999999, 1)) .. ',' .. e.self:GetAA(99999999) .. ',' .. e.self:GetAAByAAID(99999999)",
        "true,true,false,0,false,0,0",
    ),
];

#[test]
fn group7c_mob_calls_on_an_npc() {
    let qdir = std::env::temp_dir().join(format!("eq-bot-quests-{}", std::process::id()));
    let global = qdir.join("quests").join("global");
    std::fs::create_dir_all(&global).unwrap();
    let mut script = format!(
        "local function r(k, f)\n  local ok, v = pcall(f)\n  if not ok then eq.set_data('g7c:e' .. k, tostring(v)) end\nend\nlocal function g(k, f)\n  local ok, v = pcall(f)\n  eq.set_data('g7c:v' .. k, ok and tostring(v) or ('ERR ' .. tostring(v)))\nend\nfunction event_spawn(e)\n  if e.self:GetNPCTypeID() ~= {TYPE} then return end\n  local gm = eq.get_entity_list():GetClientByName('Mobnpcgm')\n  local m = eq.get_entity_list():GetNPCByNPCTypeID({OTHER})\n"
    );
    let setups = |phase: u8| {
        CASES
            .iter()
            .enumerate()
            .filter(|(_, c)| c.0 == phase && !c.1.is_empty())
            .map(|(i, (_, setup, _, _))| format!("  r({i}, function() {setup} end)\n"))
            .collect::<String>()
    };
    let checks = |phase: u8| {
        CASES
            .iter()
            .enumerate()
            .filter(|(_, c)| c.0 == phase)
            .map(|(i, (_, _, expr, _))| format!("  g({i}, function() return {expr} end)\n"))
            .collect::<String>()
    };
    let last = CASES.iter().map(|c| c.0).max().unwrap();
    script += &setups(0);
    script += &format!(
        "  eq.set_timer('t0', 1000)\nend\nfunction event_timer(e)\n  local gm = eq.get_entity_list():GetClientByName('Mobnpcgm')\n  local m = eq.get_entity_list():GetNPCByNPCTypeID({OTHER})\n  local mv = eq.get_entity_list():GetNPCByNPCTypeID({MOVER})\n"
    );
    for p in 0..=last {
        script += &format!("  if e.timer == 't{p}' then\n  eq.stop_timer('t{p}')\n");
        script += &checks(p);
        if p < last {
            script += &setups(p + 1);
            script += &format!("  eq.set_timer('t{}', 1000)\n", p + 1);
        } else {
            script += "  eq.set_data('g7c:done', '1')\n";
        }
        script += "  end\n";
    }
    script += "end\n";
    // a human cleric (race 1, class 2, a type mana of 200) with distinct stats, textures and speeds
    let tweaks = vec![
        format!(
            "INSERT INTO {{p}}npc_types (id, name, level, race, class, hp, mana, gender, bodytype, STR, STA, DEX, AGI, _INT, WIS, CHA, MR, CR, DR, FR, PR, PhR, Corrup, texture, helmtexture, herosforgemodel, runspeed, walkspeed, always_aggro, findable, trackable, see_invis, see_invis_undead, see_hide, see_improved_hide) \
         VALUES ({TYPE}, 'MobNpc', 5, 1, 2, 100, 200, 1, 21, 101, 102, 103, 104, 105, 106, 107, 11, 12, 13, 14, 15, 17, 16, 3, 2, 7, 1.25, 0.5, 1, 1, 1, 100, 200, 1, 1)"
        ),
        format!(
            "INSERT INTO {{p}}npc_types (id, name, level, race, class, hp, gender, bodytype, mindmg, maxdmg) VALUES ({OTHER}, 'MobOther', 1, 1, 1, 1000, 0, 1, 0, 1)"
        ),
        format!(
            "INSERT INTO {{p}}npc_types (id, name, level, race, class, hp, gender, bodytype, mindmg, maxdmg, runspeed, walkspeed) VALUES ({MOVER}, 'MobMover', 1, 1, 1, 1000, 0, 1, 0, 1, 1.25, 0.7)"
        ),
        "INSERT IGNORE INTO {p}spells_new SELECT * FROM spells_new WHERE id = 200".to_string(),
    ];
    run_with(tweaks, |st| async move {
        std::fs::write(global.join("global_npc.lua"), script).unwrap();
        eq_bot::time::sleep(Duration::from_millis(3000)).await;
        let p = st.prefix.clone();
        let mut gm = st.new_gm("mobnpcgm", "Mobnpcgm").await;
        st.enter(&mut gm, "Mobnpcgm").await;
        gm.say(&format!("#npctypespawn {TYPE}"));
        let mut c = st.conn().await;
        let mut have: HashMap<String, String> = HashMap::new();
        for _ in 0..100 {
            let rows: Vec<(String, String)> = c
                .query(format!(
                    "SELECT `key`, `value` FROM {p}data_buckets WHERE `key` LIKE '%g7c:%'"
                ))
                .await
                .unwrap();
            have = rows
                .into_iter()
                .map(|(k, v)| (k.rsplit("g7c:").next().unwrap().to_string(), v))
                .collect();
            if have.contains_key("done") {
                break;
            }
            eq_bot::time::sleep(Duration::from_millis(300)).await;
        }
        assert!(have.contains_key("done"), "the NPC script never answered");
        let mut bad = Vec::new();
        for (i, (_, setup, expr, want)) in CASES.iter().enumerate() {
            let got = have.get(&format!("v{i}")).cloned().unwrap_or_default();
            if got != *want {
                let err = have.get(&format!("e{i}")).cloned().unwrap_or_default();
                bad.push(format!(
                    "{setup} => {expr}: want {want:?} got {got:?} {err}"
                ));
            }
        }
        assert!(bad.is_empty(), "{} wrong: {:#?}", bad.len(), bad);
        // QuestSay sends the line to the client
        assert!(
            gm.with_model(|m| m.texts.iter().any(|x| x.contains("g7c-questsay"))),
            "the client never got the QuestSay line"
        );
        // Gate told the zone "gates." (string 1031)
        assert!(
            gm.with_model(|m| m.messages.contains(&1031)),
            "no gates line arrived"
        );
        // the packets the appearance calls send, and the death of the killed NPC
        for (op, what) in [
            (eq_rof2::ops::OP_WearChange, "OP_WearChange"),
            (eq_rof2::ops::OP_Animation, "OP_Animation"),
            (eq_rof2::ops::OP_Death, "OP_Death"),
            (eq_rof2::ops::OP_LevelAppearance, "OP_LevelAppearance"),
            (eq_rof2::ops::OP_SpellEffect, "OP_SpellEffect"),
            (eq_rof2::ops::OP_CameraEffect, "OP_CameraEffect"),
            (eq_rof2::ops::OP_BeginCast, "OP_BeginCast"),
            (eq_rof2::ops::OP_RemoveNimbusEffect, "OP_RemoveNimbusEffect"),
        ] {
            assert!(gm.op_count(op) >= 1, "no {what} arrived");
        }
        let _ = std::fs::remove_file(global.join("global_npc.lua"));
    });
}
