//! `Client` / `Mob` methods that change a state a getter shows (gate G7). A global player script runs the
//! statements of a round when the bot says `#g7csN` (unknown commands go to `event_command`) and, after the
//! zone has applied them, answers each check when it says `#g7cgN`: the answer is left in a data bucket and the
//! scenario compares it with what the C++ returns. Round 2 undoes parts of round 1 (delete, clear, remove).
//! Runs a real stack (scratch tables); skips without `EQEMU_SERVER_DIR`.

use std::collections::HashMap;
use std::time::Duration;

use crate::common::*;
use mysql_async::prelude::Queryable;

/// (statements, check expression, expected text) of round 1
const ROUND1: &[(&str, &str, &str)] = &[
    ("e.self:SetDeity(396)", "e.self:GetDeity()", "396"),
    ("e.self:SetHunger(1234)", "e.self:GetHunger()", "1234"),
    ("e.self:SetThirst(1235)", "e.self:GetThirst()", "1235"),
    ("e.self:SetAnon(1)", "e.self:GetAnon()", "1"),
    (
        "e.self:SetAFK(1)",
        "tostring(e.self:GetAFK() == true or e.self:GetAFK() == 1)",
        "true",
    ),
    ("e.self:SetPVP(true)", "e.self:GetPVP()", "true"),
    (
        "e.self:AddMoneyToPP(40, 30, 20, 100, true); e.self:AddPlatinum(5); e.self:TakePlatinum(2)",
        "e.self:GetMoney(3, 0) .. ',' .. e.self:GetMoney(2, 0) .. ',' .. e.self:GetMoney(1, 0) .. ',' .. e.self:GetMoney(0, 0)",
        // TakePlatinum is TakeMoneyFromPP(2000 copper): it spends the copper, the silver and part of the gold first
        // and gives change (Client::TakeMoneyFromPP)
        "105,3,4,0",
    ),
    ("", "e.self:GetCarriedMoney()", "105340"),
    (
        "e.self:SetEbonCrystals(11); e.self:AddEbonCrystals(4); e.self:RemoveEbonCrystals(1)",
        "e.self:GetEbonCrystals()",
        "14",
    ),
    (
        "e.self:SetRadiantCrystals(20); e.self:AddRadiantCrystals(5); e.self:RemoveRadiantCrystals(2)",
        "e.self:GetRadiantCrystals()",
        "23",
    ),
    // a warrior can have one handed slashing: with a value above 0 it has the skill
    ("", "tostring(e.self:HasSkill(0))", "true"),
    (
        "e.self:SetSkill(0, 33); e.self:SetSkill(15, 44)",
        "e.self:GetRawSkill(0) .. ',' .. e.self:GetSkill(0) .. ',' .. e.self:GetSkill(15)",
        "33,33,44",
    ),
    (
        "e.self:SetLanguageSkill(3, 55)",
        "e.self:GetLanguageSkill(3)",
        "55",
    ),
    ("e.self:SetAAPoints(10)", "e.self:GetAAPoints()", "10"),
    ("e.self:SetSkillPoints(9)", "e.self:GetSkillPoints()", "9"),
    (
        "e.self:SetBindPoint(1, 0, 11.5, 22.5, 33.5)",
        "e.self:GetBindZoneID(0) .. ',' .. e.self:GetBindX(0) .. ',' .. e.self:GetBindY(0) .. ',' .. e.self:GetBindZ(0)",
        "1,11.5,22.5,33.5",
    ),
    (
        "e.self:ChangeBeard(2); e.self:ChangeBeardColor(3); e.self:ChangeEyeColor1(4); e.self:ChangeEyeColor2(5); e.self:ChangeHairColor(6); e.self:ChangeHairStyle(7)",
        "e.self:GetBeard() .. ',' .. e.self:GetBeardColor() .. ',' .. e.self:GetEyeColor1() .. ',' .. e.self:GetEyeColor2() .. ',' .. e.self:GetHairColor() .. ',' .. e.self:GetHairStyle()",
        "2,3,4,5,6,7",
    ),
    (
        "e.self:ChangeDrakkinHeritage(1); e.self:ChangeDrakkinTattoo(2); e.self:ChangeDrakkinDetails(3); e.self:ChangeLuclinFace(4)",
        "e.self:GetDrakkinHeritage() .. ',' .. e.self:GetDrakkinTattoo() .. ',' .. e.self:GetDrakkinDetails() .. ',' .. e.self:GetLuclinFace()",
        "1,2,3,4",
    ),
    (
        "e.self:ChangeLastName('Newlast')",
        "e.self:GetLastName()",
        "Newlast",
    ),
    (
        "e.self:SetBucket('g7c_k', 'v1'); e.self:SetBucket('g7c_e', 'v2', '3600')",
        "e.self:GetBucket('g7c_k') .. ',' .. e.self:GetBucket('g7c_e') .. ',' .. tostring(tonumber(e.self:GetBucketRemaining('g7c_e')) > 3500 and tonumber(e.self:GetBucketRemaining('g7c_e')) <= 3600)",
        "v1,v2,true",
    ),
    (
        "e.self:SetAccountBucket('g7c_a', 'va', '3600')",
        "e.self:GetAccountBucket('g7c_a') .. ',' .. tostring(tonumber(e.self:GetAccountBucketRemaining('g7c_a')) > 3500 and tonumber(e.self:GetAccountBucketRemaining('g7c_a')) <= 3600)",
        "va,true",
    ),
    (
        "e.self:SetGlobal('g7c_g', 'gv', 5, 'F')",
        "e.self:GetGlobal('g7c_g')",
        "gv",
    ),
    (
        "e.self:SetEntityVariable('g7c_v', 'ev')",
        "tostring(e.self:EntityVariableExists('g7c_v')) .. ',' .. e.self:GetEntityVariable('g7c_v') .. ',' .. table.concat(e.self:GetEntityVariables(), '|')",
        "true,ev,g7c_v",
    ),
    (
        "e.self:SetZoneFlag(2)",
        "tostring(e.self:HasZoneFlag(2)) .. ',' .. table.concat(e.self:GetZoneFlags(), '|')",
        "true,2",
    ),
    (
        "e.self:SetPEQZoneFlag(3)",
        "tostring(e.self:HasPEQZoneFlag(3))",
        "true",
    ),
    (
        "e.self:KeyRingAdd(8001)",
        "e.self:KeyRingCheck(8001)",
        "true",
    ),
    (
        "e.self:SetAlternateCurrencyValue(1, 50)",
        "e.self:GetAlternateCurrencyValue(1)",
        "50",
    ),
    (
        "e.self:SetLDoNPoints(1, 7); e.self:AddLDoNWin(2); e.self:AddLDoNLoss(3)",
        "e.self:GetLDoNPointsTheme(1) .. ',' .. e.self:GetLDoNWinsTheme(2) .. ',' .. e.self:GetLDoNWins() .. ',' .. e.self:GetLDoNLossesTheme(3) .. ',' .. e.self:GetLDoNLosses()",
        "7,1,1,1,1",
    ),
    (
        "e.self:SummonItem(1425); e.self:AddItem({item_id = 3646, slot_id = 23})",
        "e.self:CountItem(1425) .. ',' .. e.self:CountItem(3646)",
        "1,1",
    ),
    // slot 23 holds the item just added, a bare slot is -1
    (
        "",
        "e.self:GetItemIDAt(23) .. ',' .. e.self:GetItemIDAt(22)",
        "3646,-1",
    ),
    (
        "e.self:ScribeSpell(200, 0); e.self:MemSpell(200, 1)",
        "tostring(e.self:HasSpellScribed(200)) .. ',' .. e.self:FindSpellBookSlotBySpellID(200) .. ',' .. e.self:GetSpellIDByBookSlot(0) .. ',' .. e.self:FindMemmedSpellBySlot(1) .. ',' .. e.self:FindMemmedSpellBySpellID(200) .. ',' .. e.self:MemmedCount()",
        "true,0,200,200,1,1",
    ),
    // the lists of the book and of the memorised spells, the next free book slot (0 is taken) and memory slot (1 is)
    (
        "",
        "table.concat(e.self:GetMemmedSpells(), ',') .. '|' .. table.concat(e.self:GetScribedSpells(), ',') .. '|' .. e.self:GetNextAvailableSpellBookSlot() .. ',' .. e.self:GetNextAvailableSpellBookSlot(2) .. '|' .. e.self:FindEmptyMemSlot()",
        "200|200|1,2|0",
    ),
    (
        "e.self:SetTimerMS('g7c_t', 600000)",
        "tostring(e.self:HasTimer('g7c_t')) .. ',' .. e.self:GetTimerDurationMS('g7c_t') .. ',' .. tostring(e.self:GetRemainingTimeMS('g7c_t') > 590000 and e.self:GetRemainingTimeMS('g7c_t') <= 600000)",
        "true,600000,true",
    ),
    ("e.self:SetGMStatus(150)", "e.self:GetGMStatus()", "150"),
    ("e.self:SetIPExemption(2)", "e.self:GetIPExemption()", "2"),
    ("e.self:SetFeigned(true)", "e.self:GetFeigned()", "true"),
    // after the feign: Mob::SetFeigned(true) dismounts (SetHorseId(0), mob.cpp:8072)
    ("e.self:SetHorseId(7)", "e.self:GetHorseId()", "7"),
    ("e.self:SetInvul(true)", "e.self:GetInvul()", "true"),
    (
        "e.self:SetTargetable(false)",
        "e.self:IsTargetable()",
        "false",
    ),
    (
        "e.self:SetDisableMelee(true)",
        "e.self:IsMeleeDisabled()",
        "true",
    ),
    ("e.self:SetDueling(true)", "e.self:IsDueling()", "true"),
    (
        "e.self:SetEXPEnabled(false)",
        "e.self:IsEXPEnabled()",
        "false",
    ),
    // Sit sets how others see the client; IsSitting is the posture the client reports back (client.h:1000), and the
    // bot reports none
    ("e.self:Sit()", "tostring(e.self:IsSitting())", "false"),
    // the base race and gender in the middle of other statements: a save in between does not undo them
    (
        "e.self:SetBaseRace(3); e.self:SetBaseGender(1)",
        "e.self:GetBaseRace() .. ',' .. e.self:GetBaseGender()",
        "3,1",
    ),
    // the start zone must be a zone of the zone table: 2 is South Qeynos
    ("e.self:SetStartZone(2)", "e.self:GetStartZone()", "2"),
    ("e.self:SetEndurance(1)", "e.self:GetEndurance()", "1"),
    ("e.self:AddPVPPoints(9)", "e.self:GetPVPPoints()", "9"),
    (
        "e.self:SetClientMaxLevel(40)",
        "e.self:GetClientMaxLevel()",
        "40",
    ),
    ("e.self:SetDuelTarget(7)", "e.self:GetDuelTarget()", "7"),
    (
        "e.self:SetEnvironmentDamageModifier(5); e.self:SetInvulnerableEnvironmentDamage(true)",
        "e.self:GetEnvironmentDamageModifier() .. ',' .. tostring(e.self:GetInvulnerableEnvironmentDamage())",
        "5,true",
    ),
    (
        "e.self:SetAccountFlag('g7c', 'val')",
        "e.self:GetAccountFlag('g7c')",
        "val",
    ),
    // SetHunger(1234) and SetThirst(1235) above leave the character hungry and thirsty
    (
        "",
        "tostring(e.self:Hungry()) .. ',' .. tostring(e.self:Thirsty())",
        "true,true",
    ),
    (
        "",
        "tostring(e.self:Connected()) .. ',' .. tostring(e.self:InZone()) .. ',' .. tostring(e.self:IsLD()) .. ',' .. e.self:GetCorpseCount()",
        "true,true,false,0",
    ),
    (
        "",
        "tostring(e.self:IsAutoAttackEnabled()) .. ',' .. tostring(e.self:IsAutoFireEnabled())",
        "false,false",
    ),
];

/// Round 2: what undoes round 1
const ROUND2: &[(&str, &str, &str)] = &[
    // AA points: 10 from round 1, plus 5, minus 2; the spent points stay; the AA experience bar is not the percentage
    // the player sets; ResetAA with no ranks bought refunds nothing
    (
        "e.self:AddAAPoints(5); e.self:RemoveAAPoints(2); e.self:SetAAEXPPercentage(50); e.self:ResetAA()",
        "e.self:GetAAPoints() .. ',' .. e.self:GetSpentAA() .. ',' .. e.self:GetAAEXPPercentage()",
        "13,0,0",
    ),
    ("e.self:Stand()", "tostring(e.self:IsStanding())", "true"),
    ("e.self:SetStartZone(0)", "e.self:GetStartZone()", "0"),
    (
        "e.self:ClearAccountFlag('g7c')",
        "e.self:GetAccountFlag('g7c')",
        "",
    ),
    ("e.self:SetLevel(25)", "e.self:GetLevel()", "25"),
    (
        "e.self:DeleteBucket('g7c_k'); e.self:DeleteAccountBucket('g7c_a')",
        "e.self:GetBucket('g7c_k') .. '|' .. e.self:GetAccountBucket('g7c_a')",
        "|",
    ),
    (
        "e.self:DelGlobal('g7c_g')",
        "e.self:GetGlobal('g7c_g')",
        "Undefined",
    ),
    (
        "e.self:ClearEntityVariables()",
        "e.self:EntityVariableExists('g7c_v')",
        "false",
    ),
    ("e.self:ClearZoneFlag(2)", "e.self:HasZoneFlag(2)", "false"),
    (
        "e.self:ClearPEQZoneFlag(3)",
        "e.self:HasPEQZoneFlag(3)",
        "false",
    ),
    (
        "e.self:KeyRingRemove(8001)",
        "e.self:KeyRingCheck(8001)",
        "false",
    ),
    (
        "e.self:RemoveAlternateCurrencyValue(1, 20)",
        "e.self:GetAlternateCurrencyValue(1)",
        "30",
    ),
    (
        "e.self:RemoveLDoNWin(2); e.self:RemoveLDoNLoss(3)",
        "e.self:GetLDoNWins() .. ',' .. e.self:GetLDoNLosses()",
        "0,0",
    ),
    (
        "e.self:RemoveItem(1425); e.self:RemoveItem(3646, 1)",
        "e.self:CountItem(1425) .. ',' .. e.self:CountItem(3646)",
        "0,0",
    ),
    (
        "e.self:UnmemSpell(1); e.self:UnscribeSpell(0)",
        "e.self:MemmedCount() .. ',' .. tostring(e.self:HasSpellScribed(200))",
        "0,false",
    ),
    (
        "e.self:StopAllTimers()",
        "e.self:HasTimer('g7c_t')",
        "false",
    ),
];

/// Rounds 3 to 7: the spell calls that take spells away, one at a time (each round reads what the last one did);
/// round 2 left no spell scribed
const ROUND3: &[(&str, &str, &str)] = &[(
    "e.self:ScribeSpell(200, 0); e.self:MemSpell(200, 1)",
    "tostring(e.self:HasSpellScribed(200)) .. ',' .. e.self:MemmedCount()",
    "true,1",
)];
const ROUND4: &[(&str, &str, &str)] = &[(
    "e.self:UnmemSpellBySpellID(200)",
    "e.self:MemmedCount() .. ',' .. tostring(e.self:HasSpellScribed(200))",
    "0,true",
)];
const ROUND5: &[(&str, &str, &str)] = &[(
    "e.self:UnscribeSpellBySpellID(200)",
    "tostring(e.self:HasSpellScribed(200)) .. ',' .. e.self:FindSpellBookSlotBySpellID(200)",
    "false,-1",
)];
const ROUND6: &[(&str, &str, &str)] = &[(
    "e.self:ScribeSpell(200, 3); e.self:MemSpell(200, 0)",
    "tostring(e.self:HasSpellScribed(200)) .. ',' .. e.self:MemmedCount()",
    "true,1",
)];
const ROUND7: &[(&str, &str, &str)] = &[(
    "e.self:UnmemSpellAll(); e.self:UnscribeSpellAll()",
    "e.self:MemmedCount() .. ',' .. tostring(e.self:HasSpellScribed(200))",
    "0,false",
)];

/// Rounds 8 to 14: the disciplines. `DISC_X` is a discipline of the warrior (a spell with no mana and an endurance
/// cost) the test picks from the spell table.
const ROUND8: &[(&str, &str, &str)] = &[(
    "e.self:TrainDiscBySpellID(DISC_X)",
    "tostring(e.self:HasDisciplineLearned(DISC_X)) .. ',' .. e.self:GetDiscSlotBySpellID(DISC_X) .. ',' .. e.self:GetNextAvailableDisciplineSlot() .. ',' .. e.self:GetNextAvailableDisciplineSlot(0) .. ',' .. table.concat(e.self:GetLearnedDisciplines(), ',')",
    "true,0,1,1,DISC_X",
)];
const ROUND9: &[(&str, &str, &str)] = &[(
    "e.self:UntrainDiscBySpellID(DISC_X)",
    "tostring(e.self:HasDisciplineLearned(DISC_X)) .. ',' .. e.self:GetDiscSlotBySpellID(DISC_X) .. ',' .. e.self:GetNextAvailableDisciplineSlot()",
    "false,-1,0",
)];
// no check for a double: a discipline trained twice fills two slots
const ROUND10: &[(&str, &str, &str)] = &[(
    "e.self:TrainDiscBySpellID(DISC_X); e.self:TrainDiscBySpellID(DISC_X)",
    "#e.self:GetLearnedDisciplines()",
    "2",
)];
const ROUND11: &[(&str, &str, &str)] = &[(
    "e.self:UntrainDisc(0)",
    "#e.self:GetLearnedDisciplines() .. ',' .. e.self:GetNextAvailableDisciplineSlot()",
    "1,0",
)];
const ROUND12: &[(&str, &str, &str)] = &[(
    "e.self:UntrainDiscAll()",
    "#e.self:GetLearnedDisciplines() .. ',' .. tostring(#e.self:GetLearnableDisciplines(1, 20) > 0)",
    "0,true",
)];
const ROUND13: &[(&str, &str, &str)] = &[(
    "e.self:LearnDisciplines(1, 20)",
    "tostring(#e.self:GetLearnedDisciplines() > 0) .. ',' .. #e.self:GetLearnableDisciplines(1, 20)",
    "true,0",
)];
const ROUND14: &[(&str, &str, &str)] = &[(
    "e.self:UntrainDiscAll(); e.self:ResetDisciplineTimer(1); e.self:ResetAllDisciplineTimers()",
    "#e.self:GetLearnedDisciplines() .. ',' .. e.self:GetDisciplineTimer(1)",
    "0,0",
)];

/// Round 15 (alone, so no other statement touches the profile): the base race and gender change what the getters of
/// the base answer; the mob's own race stays
const ROUND15: &[(&str, &str, &str)] = &[(
    "e.self:SetBaseRace(2); e.self:SetBaseGender(1)",
    "e.self:GetBaseRace() .. ',' .. e.self:GetBaseGender() .. ',' .. e.self:GetRace()",
    "2,1,1",
)];

/// Round 16 (what a fresh GM warrior of level 1 answers; the harness character): no aggro, no points, an empty
/// account flag table and auto login name, no items worn, no corpse, a key ring with the one key
/// round 1 added, the figures of a client that has not cast, the base faction values of the character
const ROUND16: &[(&str, &str, &str)] = &[
    (
        "e.self:Duck()",
        "e.self:GetAggroCount() .. ',' .. e.self:GetGroupPoints() .. ',' .. e.self:GetRaidPoints() .. ',' .. tostring(e.self:GetEndurancePercent() >= 0) .. ',' .. tostring(e.self:IsCrouching())",
        "0,0,0,true,false",
    ),
    (
        "",
        "tostring(e.self:GetAccountAge() >= 0) .. ',' .. tostring(e.self:IsNameChangeAllowed()) .. ',' .. '[' .. e.self:GetAutoLoginCharacterName() .. ']' .. ',' .. tostring(next(e.self:GetAccountFlags()) == nil)",
        "true,false,[],true",
    ),
    (
        "",
        "e.self:GetItemIDAt(2) .. ',' .. e.self:GetAugmentIDAt(23, 0) .. ',' .. e.self:GetRawItemAC()",
        // an empty slot and a slot without augment are -1
        "-1,-1,0",
    ),
    (
        "e.self:KeyRingList()",
        "tostring(e.self:HasItemOnCorpse(1001)) .. ',' .. e.self:GetCorpseID(1) .. ',' .. e.self:GetCorpseItemAt(0, 0) .. ',' .. #e.self:GetKeyRing()",
        "false,0,0,0",
    ),
    (
        "",
        "e.self:GetHealAmount() .. ',' .. e.self:GetSpellDamage() .. ',' .. e.self:GetInstrumentMod(200) .. ',' .. e.self:CalcATK() .. ',' .. tostring(e.self:CalcPriceMod(nil) == 1)",
        "0,0,10,0,true",
    ),
    // the faction value of the character: its stored value (0) and the race (50) and deity (round 1 left deity 396,
    // which has no entry) mods; 219 and an unknown faction have nothing
    (
        "",
        "e.self:GetModCharacterFactionLevel(221) .. ',' .. e.self:GetModCharacterFactionLevel(219) .. ',' .. e.self:GetModCharacterFactionLevel(99999999)",
        "50,0,0",
    ),
    // a feigned client is indifferent to all: stand up first
    (
        "e.self:SetFeigned(false)",
        "e.self:GetFactionLevel(e.self:CharacterID(), 0, 1, 1, 201, 221, nil) .. ',' .. e.self:GetFactionLevel(e.self:CharacterID(), 0, 1, 1, 201, 219, nil)",
        "4,5",
    ),
];

/// Round 17: the name change, the auto login name, base stats, the skills, the GM and title calls
const ROUND17: &[(&str, &str, &str)] = &[
    (
        "e.self:GrantNameChange(); e.self:GrantPetNameChange(); e.self:SetAutoLoginCharacterName('Cliauto')",
        "tostring(e.self:IsNameChangeAllowed()) .. ',' .. e.self:GetAutoLoginCharacterName()",
        "true,Cliauto",
    ),
    (
        "e.self:SetStats(0, 77); e.self:SetStats(1, 50); e.self:IncStats(1, 5)",
        "e.self:GetBaseSTR() .. ',' .. e.self:GetBaseSTA()",
        "77,60",
    ),
    (
        "e.self:SetSkill(7, 20); e.self:IncreaseSkill(7, 5); e.self:AddSkill(1, 500); e.self:MaxSkills()",
        // AddSkill and MaxSkills raise a skill to its cap for the level (the cap depends on the level earlier rounds left)
        "tostring(e.self:GetRawSkill(1) >= 10) .. ',' .. tostring(e.self:GetRawSkill(2) >= 10) .. ',' .. tostring(e.self:GetRawSkill(7) >= 21)",
        "true,true,true",
    ),
    (
        "e.self:SetGM(true); e.self:SetHideMe(false); e.self:SetTitleSuffix('g7c'); e.self:EnableTitleSet(1)",
        "tostring(e.self:GetGM())",
        "true",
    ),
    ("e.self:KeyRingClear()", "'ok'", "ok"),
    // a GM is not moved by SetFactionLevel and SetFactionLevel2
    (
        "e.self:SetFactionLevel(e.self:CharacterID(), 0, 1, 1, 201); e.self:SetFactionLevel2(e.self:CharacterID(), 221, 1, 1, 201, 50, 0)",
        "e.self:GetModCharacterFactionLevel(221)",
        "50",
    ),
];

/// Round 18: the name change is cleared again, the key ring is empty
const ROUND18: &[(&str, &str, &str)] = &[(
    "e.self:ClearNameChange()",
    "tostring(e.self:IsNameChangeAllowed()) .. ',' .. #e.self:GetKeyRing()",
    "false,0",
)];

/// Round 19: the packets and the cooldown, bandolier and belt reads of a client with nothing set (the bot counts the
/// packets); an item cooldown set for 120 seconds reads back as about that
const ROUND19: &[(&str, &str, &str)] = &[
    (
        "e.self:SendSound(); e.self:PlayMP3('g7c.mp3'); e.self:SendWebLink('http://g7c.invalid/'); e.self:SendMarqueeMessage(10, 510, 0, 3000, 3000, 'g7c-marquee2'); e.self:OpenLFGuildWindow(); e.self:SendZoneFlagInfo(e.self); e.self:SendPEQZoneFlagInfo(e.self)",
        "'ok'",
        "ok",
    ),
    (
        "e.self:EnableAreaHPRegen(5); e.self:EnableAreaManaRegen(5); e.self:EnableAreaEndRegen(5); e.self:DisableAreaHPRegen(); e.self:DisableAreaManaRegen(); e.self:DisableAreaEndRegen(); e.self:EnableAreaRegens(5); e.self:DisableAreaRegens()",
        "'ok'",
        "ok",
    ),
    (
        "e.self:ResetAllCastbarCooldowns(); e.self:ResetCastbarCooldownBySlot(0); e.self:ResetCastbarCooldownBySpellID(200)",
        "'ok'",
        "ok",
    ),
    (
        "e.self:SetItemCooldown(1425, false, 120)",
        "tostring(e.self:GetItemCooldown(1425) > 100 and e.self:GetItemCooldown(1425) <= 120) .. ',' .. e.self:GetItemCooldown(99999999)",
        "true,0",
    ),
    // an empty bandolier and potion belt: no name, no item, no icon; out of range the same
    (
        "",
        "e.self:GetBandolierName(0) .. ',' .. e.self:GetBandolierItemID(0, 0) .. ',' .. e.self:GetBandolierItemIcon(0, 0) .. ',' .. e.self:GetBandolierItemName(0, 0) .. ',' .. e.self:GetPotionBeltItemID(0) .. ',' .. e.self:GetPotionBeltItemIcon(0) .. ',' .. e.self:GetPotionBeltItemName(0) .. ',' .. e.self:GetBandolierItemID(9, 9) .. ',' .. e.self:GetPotionBeltItemID(9)",
        ",0,0,,0,0,,0,0",
    ),
    (
        "e.self:SetTint(2, 16711680); e.self:SetMaterial(0, 99999999); e.self:DyeArmorBySlot(2, 10, 20, 30, 1); e.self:Undye()",
        "tostring(e.self:SendGMCommand('#version'))",
        "true",
    ),
];

/// Round 20: the item cooldown is gone again
const ROUND20: &[(&str, &str, &str)] = &[(
    "e.self:ResetItemCooldown(1425)",
    "e.self:GetItemCooldown(1425)",
    "0",
)];

/// Round 21: the level and the points the alternate advancement rounds spend
const ROUND21: &[(&str, &str, &str)] = &[(
    "e.self:SetLevel(60); e.self:SetAAPoints(20)",
    "e.self:GetLevel() .. ',' .. e.self:GetAAPoints()",
    "60,20",
)];

/// Round 22: a grant of two ranks of ability 1 (Innate Strength: five ranks of cost 1 and level 51) costs two points
const ROUND22: &[(&str, &str, &str)] = &[(
    "e.self:GrantAlternateAdvancementAbility(1, 2, false)",
    "e.self:GetAAByAAID(1) .. ',' .. e.self:GetAA(2) .. ',' .. e.self:GetAAPoints()",
    "2,2,18",
)];

/// Round 23: IncrementAA takes a rank id and grants the next rank for free
const ROUND23: &[(&str, &str, &str)] = &[(
    "e.self:IncrementAA(2)",
    "e.self:GetAAByAAID(1) .. ',' .. e.self:GetAAPoints()",
    "3,18",
)];

/// Round 24: resetting the ability takes it away without a refund
const ROUND24: &[(&str, &str, &str)] = &[(
    "e.self:ResetAlternateAdvancementRank(1)",
    "e.self:GetAAByAAID(1) .. ',' .. e.self:GetAAPoints()",
    "0,18",
)];

/// Round 25: a free grant of three ranks keeps the points
const ROUND25: &[(&str, &str, &str)] = &[(
    "e.self:GrantAlternateAdvancementAbility(1, 3, true)",
    "e.self:GetAAByAAID(1) .. ',' .. e.self:GetAAPoints()",
    "3,18",
)];

/// Round 26: a refund takes every rank and gives the points back (more than before)
const ROUND26: &[(&str, &str, &str)] = &[(
    "e.self:RefundAA()",
    "e.self:GetAAByAAID(1) .. ',' .. tostring(e.self:GetAAPoints() > 18)",
    "0,true",
)];

/// Round 27: GrantAllAAPoints(70) grants every rank the class may have at that level for free; the leadership points
/// of a group (type 0) and of a raid (type 1) add up; the title goes to the zone; a tome that is not there is
/// refused; a discipline the client has not learned is not used
const ROUND27: &[(&str, &str, &str)] = &[
    (
        "e.self:GrantAllAAPoints(70); e.self:UpdateGroupAAs(5, 0); e.self:UpdateGroupAAs(3, 1); e.self:SetAATitle('g7c title'); e.self:TrainDisc(99999999)",
        "e.self:GetAAByAAID(1) .. ',' .. e.self:GetGroupPoints() .. ',' .. e.self:GetRaidPoints()",
        "5,5,3",
    ),
    ("", "tostring(e.self:UseDiscipline(99999999, 0))", "false"),
];

/// Round 28: the leadership points are gone again
const ROUND28: &[(&str, &str, &str)] = &[(
    "e.self:ResetLeadershipAA()",
    "e.self:GetGroupPoints() .. ',' .. e.self:GetRaidPoints()",
    "0,0",
)];

/// Round 29: an item in slot 25
const ROUND29: &[(&str, &str, &str)] = &[(
    "e.self:AddItem({item_id = 1425, slot_id = 25, charges = 5})",
    "e.self:GetItemIDAt(25)",
    "1425",
)];

/// Round 30: the instance goes into slot 26 and onto the cursor (slot 33)
const ROUND30: &[(&str, &str, &str)] = &[(
    "local inst = e.self:GetInventory():GetItem(25); e.self:PutItemInInventory(26, inst); e.self:PushItemOnCursor(inst)",
    "e.self:GetItemIDAt(26) .. ',' .. e.self:GetItemIDAt(25) .. ',' .. e.self:GetItemIDAt(33)",
    "1425,1425,1425",
)];

/// Round 31: both slots are cleared
const ROUND31: &[(&str, &str, &str)] = &[(
    "e.self:DeleteItemInInventory(25, 0, true); e.self:DeleteItemInInventory(26, 0, false)",
    "e.self:GetItemIDAt(25) .. ',' .. e.self:GetItemIDAt(26)",
    "-1,-1",
)];

/// Round 32: NukeItem takes every copy (the cursor too)
const ROUND32: &[(&str, &str, &str)] = &[(
    "e.self:NukeItem(1425)",
    "e.self:CountItem(1425) .. ',' .. e.self:GetItemIDAt(33)",
    "0,-1",
)];

/// Round 33: an item to drop (the short sword may be dropped, a no-drop item would be deleted instead)
const ROUND33: &[(&str, &str, &str)] = &[(
    "e.self:AddItem({item_id = 5001, slot_id = 25})",
    "e.self:GetItemIDAt(25)",
    "5001",
)];

/// Round 34: DropItem makes a ground object and empties the slot
const ROUND34: &[(&str, &str, &str)] = &[(
    "g7o0 = #eq.get_entity_list():GetObjectList().entries; e.self:DropItem(25)",
    "tostring(#eq.get_entity_list():GetObjectList().entries > g7o0) .. ',' .. e.self:GetItemIDAt(25)",
    "true,-1",
)];

/// Round 35: a bag with an item in it lands on the cursor
const ROUND35: &[(&str, &str, &str)] = &[(
    "e.self:SummonBaggedItems(32601, {{item_id = 1425, charges = 1}})",
    "e.self:GetItemIDAt(33)",
    "32601",
)];

/// Round 36: the bag goes again; the data buckets reload
const ROUND36: &[(&str, &str, &str)] = &[(
    "e.self:NukeItem(32601); e.self:NukeItem(1425)",
    "e.self:CountItem(32601) .. ',' .. tostring(e.self:ReloadDataBuckets())",
    "0,true",
)];

/// Round 37: CashReward adds 1 copper, 2 silver, 3 gold and 4 platinum
const ROUND37: &[(&str, &str, &str)] = &[(
    "g7m0 = e.self:GetCarriedMoney(); e.self:CashReward(1, 2, 3, 4)",
    "e.self:GetCarriedMoney() - g7m0",
    "4321",
)];

/// Round 38: TakeMoneyFromPP takes the copper back (and gives change)
const ROUND38: &[(&str, &str, &str)] = &[(
    "e.self:TakeMoneyFromPP(321, true)",
    "e.self:GetCarriedMoney() - g7m0",
    "4000",
)];

/// Round 39: QuestReward gives the same coins (no item, no experience)
const ROUND39: &[(&str, &str, &str)] = &[(
    "g7m1 = e.self:GetCarriedMoney(); e.self:QuestReward(e.self, 1, 2, 3, 4, 0, 0)",
    "e.self:GetCarriedMoney() - g7m1",
    "4321",
)];

/// Round 40: experience by the level (level 60 is over the maximum level of the rules, so the experience becomes the
/// maximum level's: 83200000), a warrior has no spells to scribe, the random calls only must not break
const ROUND40: &[(&str, &str, &str)] = &[(
    "e.self:AddLevelBasedExp(50); e.self:LearnRecipe(99999999); e.self:CheckSpecializeIncrease(200); e.self:ForageItem(); e.self:GoFish()",
    "e.self:GetEXP() .. ',' .. tostring(e.self:CalcEXP(60) >= 0) .. ',' .. #e.self:GetScribeableSpells(1, 60) .. ',' .. e.self:ScribeSpells(1, 60)",
    "83200000,true,0,0",
)];

/// Round 41: packets of the misc calls (the bot counts them below): fling, compass, appearance; food and drink; a GM may enter the zone
const ROUND41: &[(&str, &str, &str)] = &[(
    "e.self:Fling(10, 5, 5, 5); e.self:Freeze(); e.self:UnFreeze(); e.self:Escape(); e.self:BreakInvis(); e.self:ClearXTargets(); e.self:MarkSingleCompassLoc(1, 2, 3, 1); e.self:ClearCompassMark(); e.self:SetConsumption(1000, 2000); e.self:SendPath(nil)",
    "e.self:GetHunger() .. ',' .. e.self:GetThirst() .. ',' .. tostring(e.self:CanEnterZone('qcat'))",
    "1000,2000,true",
)];

/// Round 42: the zone asks the client to change zone (to this one); the bot follows
const ROUND42: &[(&str, &str, &str)] = &[("e.self:MovePC(45, 100, 200, 30, 64)", "'ok'", "ok")];

/// Round 43: the zone asks the client to change zone (to this one); the bot follows
const ROUND43: &[(&str, &str, &str)] = &[("e.self:MoveZone('qcat', 11, 22, 33)", "'ok'", "ok")];

/// Round 44: the zone asks the client to change zone (to this one); the bot follows
const ROUND44: &[(&str, &str, &str)] = &[("e.self:MoveZoneGroup('qcat')", "'ok'", "ok")];

/// Round 45: the zone asks the client to change zone (to this one); the bot follows
const ROUND45: &[(&str, &str, &str)] = &[("e.self:MoveZoneRaid('qcat')", "'ok'", "ok")];

/// Round 46: the zone asks the client to change zone (to this one); the bot follows
const ROUND46: &[(&str, &str, &str)] = &[(
    "e.self:TeleportToPlayerByName(e.self:GetCleanName())",
    "'ok'",
    "ok",
)];

/// Round 47: the zone asks the client to change zone (to this one); the bot follows
const ROUND47: &[(&str, &str, &str)] = &[(
    "e.self:TeleportToPlayerByCharID(e.self:CharacterID())",
    "'ok'",
    "ok",
)];

/// Round 48: the zone asks the client to change zone (to this one); the bot follows
const ROUND48: &[(&str, &str, &str)] = &[(
    "e.self:TeleportGroupToPlayerByName(e.self:GetCleanName())",
    "'ok'",
    "ok",
)];

/// Round 49: the zone asks the client to change zone (to this one); the bot follows
const ROUND49: &[(&str, &str, &str)] = &[(
    "e.self:TeleportGroupToPlayerByCharID(e.self:CharacterID())",
    "'ok'",
    "ok",
)];

/// Round 50: the zone asks the client to change zone (to this one); the bot follows
const ROUND50: &[(&str, &str, &str)] = &[(
    "e.self:TeleportRaidToPlayerByName(e.self:GetCleanName())",
    "'ok'",
    "ok",
)];

/// Round 51: the zone asks the client to change zone (to this one); the bot follows
const ROUND51: &[(&str, &str, &str)] = &[(
    "e.self:TeleportRaidToPlayerByCharID(e.self:CharacterID())",
    "'ok'",
    "ok",
)];

/// the rounds that ask the client to change zone: the bot answers the request and zones in again
const ZONING_ROUNDS: [usize; 14] = [42, 43, 44, 45, 46, 47, 48, 49, 50, 51, 58, 59, 60, 61];

/// Round 52: small calls: leaving a group alone, reloading flags, the admin level of the account, a language skill, the target ring, the inventory slot list
const ROUND52: &[(&str, &str, &str)] = &[(
    "e.self:LeaveGroup(); e.self:LoadZoneFlags(); e.self:LoadPEQZoneFlags(); e.self:ResetTrade(); e.self:NotifyNewTitlesAvailable(); e.self:UpdateAdmin(true); e.self:SetLanguageSkill(5, 10); e.self:IncreaseLanguageSkill(5, 2)",
    "tostring(e.self:Admin() >= 100) .. ',' .. e.self:GetLanguageSkill(5) .. ',' .. type(e.self:GetPEQZoneFlags()) .. ',' .. e.self:GetTargetRingX() .. ',' .. e.self:GetTargetRingY() .. ',' .. e.self:GetTargetRingZ() .. ',' .. tostring(#e.self:GetInventorySlots() > 100) .. ',' .. type(e.self:IsMedding()) .. ',' .. type(e.self:TGB())",
    "true,12,table,0,0,0,true,boolean,boolean",
)];

/// Round 53: a stack of three flasks for SendItemScale and DecreaseByID
const ROUND53: &[(&str, &str, &str)] = &[(
    "e.self:AddItem({item_id = 3646, slot_id = 25, charges = 3})",
    "e.self:GetItemIDAt(25) .. ',' .. e.self:GetInventory():GetItem(25):GetCharges()",
    "3646,3",
)];

/// Round 54: the item scale goes to the client; DecreaseByID takes two of the three (they are in the possessions)
const ROUND54: &[(&str, &str, &str)] = &[(
    "e.self:SendItemScale(e.self:GetInventory():GetItem(25)); e.self:DecreaseByID(3646, 2)",
    "e.self:GetInventory():GetItem(25):GetCharges()",
    "1",
)];

/// Round 55: a spell on the client (and its group, raid: only itself here) and the duration set for it. Round 1 made
/// the client invulnerable and no zone change since (rounds 42 to 51 stay in the zone) made a new one, so the first
/// call is refused (`Mob::SpellOnTarget`, spells.cpp:4086-4113; the bot checks the line below)
const ROUND55: &[(&str, &str, &str)] = &[(
    "e.self:ApplySpell(BUFF_X, 60); e.self:SetInvul(false); e.self:ApplySpell(BUFF_X, 60); e.self:ApplySpellGroup(BUFF_X, 60); e.self:ApplySpellRaid(BUFF_X, 60); e.self:SetSpellDuration(BUFF_X, 120); e.self:SetSpellDurationGroup(BUFF_X, 120); e.self:SetSpellDurationRaid(BUFF_X, 120)",
    "tostring(e.self:FindBuff(BUFF_X))",
    "true",
)];

/// Round 56: a filtered message to the client itself (the bot checks the line below), the expiry of an account bucket
const ROUND56: &[(&str, &str, &str)] = &[(
    "e.self:FilteredMessage(e.self, 15, 1, 'g7c-filtered'); e.self:SetAccountBucket('g7c_a2', 'v', '3600')",
    "tostring(tonumber(e.self:GetAccountBucketExpires('g7c_a2')) > 1700000000)",
    "true",
)];

/// Round 57: an instance of this zone for the character to join (its id goes in a data bucket: a zone change starts
/// the scripts anew); the harness has a spare zone process for one instance only, so SendToInstance (a second
/// instance) is not used
const ROUND57: &[(&str, &str, &str)] = &[(
    "local i = eq.create_instance('qcat', 0, 3600); eq.set_data('g7cinst', tostring(i)); e.self:AssignToInstance(i)",
    "tostring(tonumber(eq.get_data('g7cinst')) > 0)",
    "true",
)];

/// Round 58: the client is sent into the instance (the harness has one spare zone process for it); the bot follows
const ROUND58: &[(&str, &str, &str)] = &[(
    "e.self:MovePCInstance(45, tonumber(eq.get_data('g7cinst')), 10, 20, 30, 0)",
    "'ok'",
    "ok",
)];

/// Round 59: the client is sent into the instance (the harness has one spare zone process for it); the bot follows
const ROUND59: &[(&str, &str, &str)] = &[(
    "e.self:MoveZoneInstance(tonumber(eq.get_data('g7cinst')))",
    "'ok'",
    "ok",
)];

/// Round 60: the client is sent into the instance (the harness has one spare zone process for it); the bot follows
const ROUND60: &[(&str, &str, &str)] = &[(
    "e.self:MoveZoneInstanceGroup(tonumber(eq.get_data('g7cinst')))",
    "'ok'",
    "ok",
)];

/// Round 61: the client is sent into the instance (the harness has one spare zone process for it); the bot follows
const ROUND61: &[(&str, &str, &str)] = &[(
    "e.self:MoveZoneInstanceRaid(tonumber(eq.get_data('g7cinst')))",
    "'ok'",
    "ok",
)];

fn round_script(rounds: &[&[(&str, &str, &str)]]) -> String {
    let mut s = String::from(
        "local function r(k, f)\n  local ok, v = pcall(f)\n  if not ok then eq.set_data('g7c:e' .. k, tostring(v)) end\nend\nlocal function g(k, f)\n  local ok, v = pcall(f)\n  eq.set_data('g7c:v' .. k, ok and tostring(v) or ('ERR ' .. tostring(v)))\nend\nfunction event_command(e)\n",
    );
    for (n, round) in rounds.iter().enumerate() {
        let n = n + 1;
        s += &format!("  if e.command == 'g7cs{n}' then\n");
        for (i, (setup, _, _)) in round.iter().enumerate() {
            if !setup.is_empty() {
                s += &format!("    r('{n}_{i}', function() {setup} end)\n");
            }
        }
        s += &format!("  elseif e.command == 'g7cg{n}' then\n");
        for (i, (_, expr, _)) in round.iter().enumerate() {
            s += &format!("    g('{n}_{i}', function() return {expr} end)\n");
        }
        s += &format!("    eq.set_data('g7c:done{n}', '1')\n  end\n");
    }
    s += "end\n";
    s
}

const ALL_ROUNDS: [&[(&str, &str, &str)]; 61] = [
    ROUND1, ROUND2, ROUND3, ROUND4, ROUND5, ROUND6, ROUND7, ROUND8, ROUND9, ROUND10, ROUND11,
    ROUND12, ROUND13, ROUND14, ROUND15, ROUND16, ROUND17, ROUND18, ROUND19, ROUND20, ROUND21,
    ROUND22, ROUND23, ROUND24, ROUND25, ROUND26, ROUND27, ROUND28, ROUND29, ROUND30, ROUND31,
    ROUND32, ROUND33, ROUND34, ROUND35, ROUND36, ROUND37, ROUND38, ROUND39, ROUND40, ROUND41,
    ROUND42, ROUND43, ROUND44, ROUND45, ROUND46, ROUND47, ROUND48, ROUND49, ROUND50, ROUND51,
    ROUND52, ROUND53, ROUND54, ROUND55, ROUND56, ROUND57, ROUND58, ROUND59, ROUND60, ROUND61,
];

#[test]
fn group7c_client_state_round_trips() {
    let qdir = std::env::temp_dir().join(format!("eq-bot-quests-{}", std::process::id()));
    let global = qdir.join("quests").join("global");
    std::fs::create_dir_all(&global).unwrap();
    let tweaks = vec![
        "INSERT IGNORE INTO {p}items SELECT * FROM items WHERE id IN (1425, 3646, 32601, 5001)".to_string(),
        // a self buff of the real table (Armor Class, a duration) for the ApplySpell calls
        "INSERT IGNORE INTO {p}spells_new SELECT * FROM spells_new WHERE id = (SELECT MIN(id) FROM (SELECT id FROM spells_new WHERE id < 30000 AND effectid1 = 1 AND buffduration > 0 AND goodEffect = 1 AND targettype = 6 AND effectid2 = 254) t)".to_string(),
        // one ability of five ranks (Innate Strength, level 51, cost 1) for the alternate advancement rounds; the loader
        // wants a row in every AA table
        "INSERT IGNORE INTO {p}aa_ability SELECT * FROM aa_ability WHERE id = 1".to_string(),
        "INSERT IGNORE INTO {p}aa_ranks SELECT * FROM aa_ranks WHERE id BETWEEN 2 AND 6".to_string(),
        "INSERT IGNORE INTO {p}aa_rank_effects SELECT * FROM aa_rank_effects WHERE rank_id BETWEEN 2 AND 6".to_string(),
        "INSERT IGNORE INTO {p}aa_rank_prereqs SELECT * FROM aa_rank_prereqs LIMIT 1".to_string(),
        // the factions the character-level checks of round 16 read
        "INSERT IGNORE INTO {p}faction_list SELECT * FROM faction_list WHERE id IN (219, 221)".to_string(),
        "INSERT IGNORE INTO {p}faction_list_mod SELECT * FROM faction_list_mod WHERE faction_id IN (219, 221)".to_string(),
        "INSERT IGNORE INTO {p}spells_new SELECT * FROM spells_new WHERE id = 200".to_string(),
        "INSERT INTO {p}alternate_currency (id, item_id) VALUES (1, 1425)".to_string(),
        // the disciplines of the warrior (and every other class) up to level 20
        "INSERT IGNORE INTO {p}spells_new SELECT * FROM spells_new WHERE id < 30000 AND mana = 0 AND (EndurCost > 0 OR EndurUpkeep > 0) AND classes1 BETWEEN 1 AND 20".to_string(),
    ];
    run_with(tweaks, |st| async move {
        let disc: u32 = st
            .conn()
            .await
            .query_first(format!(
                "SELECT MIN(id) FROM {}spells_new WHERE id < 30000 AND mana = 0 AND (EndurCost > 0 OR EndurUpkeep > 0) AND classes1 BETWEEN 1 AND 20",
                st.prefix
            ))
            .await
            .unwrap()
            .expect("a warrior discipline in the spell table");
        let buff: u32 = st
            .conn()
            .await
            .query_first(format!(
                "SELECT MIN(id) FROM {}spells_new WHERE id < 30000 AND effectid1 = 1 AND buffduration > 0 AND goodEffect = 1 AND targettype = 6 AND effectid2 = 254",
                st.prefix
            ))
            .await
            .unwrap()
            .expect("a self buff in the spell table");
        std::fs::write(
            global.join("global_player.lua"),
            round_script(&ALL_ROUNDS)
                .replace("DISC_X", &disc.to_string())
                .replace("BUFF_X", &buff.to_string()),
        )
        .unwrap();
        eq_bot::time::sleep(Duration::from_millis(3000)).await;
        let p = st.prefix.clone();
        let mut bot = st.new_character("statebot", "Statebot").await;
        st.conn()
            .await
            .query_drop(format!(
                "DELETE FROM {p}inventory WHERE character_id = (SELECT id FROM {p}character_data WHERE name = 'Statebot')"
            ))
            .await
            .unwrap();
        st.conn()
            .await
            .query_drop(format!(
                "REPLACE INTO {p}character_currency (id) SELECT id FROM {p}character_data WHERE name = 'Statebot'"
            ))
            .await
            .unwrap();
        st.enter(&mut bot, "Statebot").await;
        let mut c = st.conn().await;
        let mut have: HashMap<String, String> = HashMap::new();
        for (n, round) in ALL_ROUNDS.iter().enumerate() {
            let n = n + 1;
            let watch = [
                eq_rof2::ops::OP_Sound,
                eq_rof2::ops::OP_PlayMP3,
                eq_rof2::ops::OP_Weblink,
                eq_rof2::ops::OP_Marquee,
                eq_rof2::ops::OP_LFGuild,
                eq_rof2::ops::OP_SpawnAppearance,
            ];
            let before = watch.map(|op| bot.op_count(op));
            let before_zone = bot.op_count(eq_rof2::ops::OP_RequestClientZoneChange);
            bot.say(&format!("#g7cs{n}"));
            eq_bot::time::sleep(Duration::from_millis(2500)).await;
            if ZONING_ROUNDS.contains(&n) {
                // the zone asked the client to change zone (a request at all: the bot answers it)
                assert!(
                    bot.op_count(eq_rof2::ops::OP_RequestClientZoneChange) > before_zone,
                    "round {n}: no zone change request arrived"
                );
                bot.wait_until(|m| m.zoned_in(), Duration::from_secs(60))
                    .await
                    .unwrap_or_else(|_| panic!("round {n}: the bot never zoned in again"));
                eq_bot::time::sleep(Duration::from_millis(4000)).await;
                if n == 58 {
                    // the instance process has to boot first
                    eq_bot::time::sleep(Duration::from_secs(10)).await;
                    bot.wait_until(|m| m.zoned_in(), Duration::from_secs(60))
                        .await
                        .unwrap_or_else(|_| panic!("round {n}: the bot never zoned in again"));
                }
            }
            bot.say(&format!("#g7cg{n}"));
            for _ in 0..60 {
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
                if have.contains_key(&format!("done{n}")) {
                    break;
                }
                eq_bot::time::sleep(Duration::from_millis(300)).await;
            }
            assert!(
                have.contains_key(&format!("done{n}")),
                "round {n} never answered"
            );
            let mut bad = Vec::new();
            for (i, (setup, expr, want)) in round.iter().enumerate() {
                let got = have.get(&format!("v{n}_{i}")).cloned().unwrap_or_default();
                let want = &want
                    .replace("DISC_X", &disc.to_string())
                    .replace("BUFF_X", &buff.to_string());
                if got != *want {
                    let err = have.get(&format!("e{n}_{i}")).cloned().unwrap_or_default();
                    bad.push(format!(
                        "{setup} => {expr}: want {want:?} got {got:?} {err}"
                    ));
                }
            }
            // round 41: a fling, two compass updates (set and clear), food and drink, a path
            if n == 41 {
                for (op, what) in [
                    (eq_rof2::ops::OP_Fling, "OP_Fling"),
                    (eq_rof2::ops::OP_DzCompass, "OP_DzCompass"),
                    (eq_rof2::ops::OP_Stamina, "OP_Stamina"),
                    (eq_rof2::ops::OP_FindPersonReply, "OP_FindPersonReply"),
                ] {
                    assert!(bot.op_count(op) > 0, "round 41: no {what} arrived");
                }
            }
            // round 19: one packet each of sound, mp3, web link, marquee and guild window, and one appearance packet
            // for each of the twelve area regen calls
            if n == 19 {
                let need = [1, 1, 1, 1, 1, 12];
                for (i, op) in watch.iter().enumerate() {
                    assert!(
                        bot.op_count(*op) >= before[i] + need[i],
                        "round 19: opcode {} arrived {} times, wanted {}",
                        op.0,
                        bot.op_count(*op) - before[i],
                        need[i]
                    );
                }
            }
            let errs: Vec<_> = have
                .iter()
                .filter(|(k, _)| k.starts_with(&format!("e{n}_")))
                .collect();
            assert!(
                bad.is_empty(),
                "round {n}: {} wrong: {:#?}\nsetup errors: {errs:?}",
                bad.len(),
                bad
            );
        }
        // TrainDisc of an item that is not there is refused with a red line; SetAATitle tells the zone the title
        assert!(
            bot.with_model(|m| m
                .texts
                .iter()
                .any(|x| x.contains("Unable to find the tome you turned in!"))),
            "no tome line arrived"
        );
        assert!(
            bot.op_count(eq_rof2::ops::OP_SetTitleReply) >= 1,
            "no title reply arrived"
        );
        assert!(
            bot.with_model(|m| m.texts.iter().any(|x| x.contains("g7c-filtered"))),
            "no filtered line arrived"
        );
        // round 55's first ApplySpell, on the invulnerable client, was refused
        assert!(
            bot.with_model(|m| m
                .texts
                .iter()
                .any(|x| x.contains("because you are invulnerable"))),
            "no invulnerable refusal line arrived"
        );
        // KeyRingList tells the client the keys it has
        assert!(
            bot.with_model(|m| m.texts.iter().any(|x| x.contains("Keys on Keyring:"))),
            "no key ring line arrived"
        );
        let _ = std::fs::remove_file(global.join("global_player.lua"));
    });
}
