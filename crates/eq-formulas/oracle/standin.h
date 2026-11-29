// Stand-in objects for the oracle. The formula functions are copied verbatim from the C++ tree
// (extract.py); they compile against these classes, whose accessors return plain fields the harness
// fills from generated inputs. Each accessor below is the one-line getter the zone code calls; where
// the real getter is itself logic (GetClassesBits, HasClass, CanThisClass*), that logic is copied here
// unchanged and named in the comment.
#pragma once
#define RULESYS_H_ // keep the real rule manager out; RuleB/RuleI/RuleR read g_rules below
#include <algorithm>
#include <cmath>
#include <cstdint>
#include <cstdio>
#include <cstdlib>
#include <cstring>
#include <map>
#include <random>
#include <string>
#include <vector>

#include "common/types.h"

struct Rules {
// fields are named by rule name only: the real RuleI(cat, name) also ignores cat (RuleManager::Int__name)
#define RULE_INT(cat, rule, def, notes) int rule = def;
#define RULE_REAL(cat, rule, def, notes) float rule = def;
#define RULE_BOOL(cat, rule, def, notes) bool rule = def;
#include "common/ruletypes.h"
};
extern Rules g_rules;
#define RuleI(cat, name) (g_rules.name)
#define RuleR(cat, name) (g_rules.name)
#define RuleB(cat, name) (g_rules.name)

#include "common/skills.h"
#include "common/classes.h"
#include "common/races.h"
#include "common/data_verification.h"
#include "common/spdat.h" // also brings emu_constants.h, eq_constants.h, bodytypes.h
#include "common/faction.h"
#include "focus_type.inc" // the focusType enum, copied from zone/common.h by extract.py



#define Log(...) ((void)0)
#define LogCombat(...) ((void)0)
#define LogCombatDetail(...) ((void)0)
#define LogSpells(...) ((void)0)
#define LogDebug(...) ((void)0)
#define LogSpellsDetail(...) ((void)0)
#define LogError(...) ((void)0)

// EQ::Random with every Int/Real draw recorded, so the Rust side can replay the same stream.
struct RecRandom {
	std::mt19937 gen{12345};
	std::string log;
	int Int(int low, int high)
	{
		if (low > high)
			std::swap(low, high);
		int r = std::uniform_int_distribution<int>(low, high)(gen);
		char b[64];
		snprintf(b, sizeof b, " I %d %d %d", low, high, r);
		log += b;
		return r;
	}
	double Real(double low, double high)
	{
		if (low > high)
			std::swap(low, high);
		double r = std::uniform_real_distribution<double>(low, high)(gen);
		uint64_t a, c, d;
		memcpy(&a, &low, 8);
		memcpy(&c, &high, 8);
		memcpy(&d, &r, 8);
		char b[96];
		snprintf(b, sizeof b, " R %llx %llx %llx", (unsigned long long)a, (unsigned long long)c, (unsigned long long)d);
		log += b;
		return r;
	}
	// below: verbatim from common/random.h
	bool Roll(const int required) { return Int(0, 99) < required; }
	bool Roll(const double required) { return Real(0.0, 1.0) <= required; }
	int Roll0(int max)
	{
		if (max - 1 > 0)
			return Int(0, max - 1);
		return 0;
	}
};

// ---- experience collaborators
#include "common/features.h" // EXP_FORMULA
namespace fmt { template <class... A> std::string format(A...) { return ""; } } // only feeds Message()
extern std::vector<int32> g_faction_writes;
struct Database {
	bool loot_buff = false;
	bool LootBuffEnabled() { return loot_buff; }
	template <class M> void SetCharacterFactionLevel(uint32, int32, int32 value, uint8, M &) { g_faction_writes.push_back(value); }
};
class ZoneDatabase { // the faction table (ZoneDatabase::GetFactionData is copied verbatim)
public:
	std::vector<Faction *> faction_array;
	uint32 max_faction = 0;
	bool GetFactionData(FactionMods *fm, uint32 class_mod, uint32 race_mod, uint32 deity_mod, int32 faction_id);
};
extern ZoneDatabase content_db;
extern Database database;
struct CharacterDataEntry {
	uint32_t aa_points_spent;
};
struct CharacterDataRepository { // the AA veterancy query: the other characters' spent AA, fed by the harness
	static std::vector<CharacterDataEntry> rows;
	static std::vector<CharacterDataEntry> GetWhere(Database &, const std::string &) { return rows; }
};
struct ZoneEXPModInfo { // zone/zone.h
	float ExpMod;
	float AAExpMod;
};
struct NewZoneData {
	float zone_exp_multiplier = 1.0f;
};
struct EppStruct {
	uint32 perAA = 0;
};
struct PpStruct {
	uint32 exp = 0;
	uint8 gm = 0;
	uint32 STR = 0, STA = 0, DEX = 0, AGI = 0, INT = 0, WIS = 0, CHA = 0;
};
namespace BaseDataRepository { // common/repositories/base/base_base_data_repository.h (the row)
struct BaseData {
	uint8_t level;
	uint8_t class_;
	double hp, mana, end, hp_regen, end_regen, hp_fac, mana_fac, end_fac;
};
inline BaseData NewEntity() { return BaseData{}; }
}
struct AddExpCall {
	int member;
	uint64 exp;
	uint8 conlevel;
};
extern std::vector<AddExpCall> g_add_exp_calls;

// Client::CheckDoubleAttack looks up the Speed of the Knight AA rank through the zone.
struct AARank {
	int rank = 0;
	int GetMaxLevel(void *) { return rank; }
};
struct Zone {
	RecRandom random;
	AARank sotk;
	AARank *GetAlternateAdvancementAbility(int) { return &sotk; }
	NewZoneData newzone_data;
	bool hotzone = false;
	std::map<uint32, ZoneEXPModInfo> level_exp_mod;
	float exp_modifier = 1.0f, aa_exp_modifier = 1.0f; // GetEXPModifier / GetAAEXPModifier (character_exp_modifiers)
	bool IsHotzone() { return hotzone; }
	std::vector<BaseDataRepository::BaseData> m_base_data;
	BaseDataRepository::BaseData GetBaseData(uint8 level, uint8 class_id);
	bool can_do_combat = true;
	bool CanDoCombat() { return can_do_combat; }
	template <class C> float GetEXPModifier(C *) { return exp_modifier; }
	template <class C> float GetAAEXPModifier(C *) { return aa_exp_modifier; }
};
extern Zone *zone;

#define DMG_BLOCKED -1
#define DMG_PARRIED -2
#define DMG_RIPOSTED -3
#define DMG_DODGED -4
#define DMG_INVULNERABLE -5
#define CRITICAL_HIT_MSG 1
#define CRIPPLING_STRIKE_MSG 2
#define SLAY_UNDEAD_MSG 3
#define DEADLY_STRIKE_MSG 4
#define CLEAVING_BLOW_MSG 5

namespace SBIndex { // zone/common.h
constexpr uint16 SLAYUNDEAD_DMG_MOD = 0, SLAYUNDEAD_RATE_MOD = 1, FINISHING_EFFECT_PROC_CHANCE = 0,
	FINISHING_EFFECT_DMG = 1, FINISHING_EFFECT_LEVEL_MAX = 0, FINISHING_BLOW_LEVEL_HP_RATIO = 1, RESOURCE_PERCENT_CAP = 0,
	RESOURCE_AMOUNT_CAP = 1;
}

struct DamageTable { // zone/common.h
	int32 max_extra;
	int32 chance;
	int32 minusfactor;
};
struct DamageHitInfo { // zone/common.h
	int64 base_damage;
	int64 min_damage;
	int64 damage_done;
	int offense;
	int tohit;
	int hand;
	EQ::skills::SkillType skill;
	int critical_type = 0;
};
struct ExtraAttackOptions { // zone/common.h (the fields the formulas read)
	float armor_pen_percent = 0.0f;
	int armor_pen_flat = 0;
};

constexpr int SK = EQ::skills::HIGHEST_SKILL + 2;
struct StatBonuses { // zone/common.h, the fields the ported formulas read (same types)
	int32 AC, ATK, HeroicDEX, HeroicAGI, haste, hastetype2, hastetype3, inhibitmelee, increase_archery;
	int32 StrikeThrough, CriticalHitChance[SK], CrippBlowChance, AvoidMeleeChance, AvoidMeleeChanceEffect;
	int32 RiposteChance, DodgeChance, ParryChance, DualWieldChance, DoubleAttackChance, TripleAttackChance;
	int32 ResistSpellChance, ResistFearChance;
	bool Fearless;
	int32 HitChance, HitChanceEffect[SK], Accuracy[SK], CritDmgMod[SK], CritDmgModNoStack[SK];
	int32 TwoHandBluntBlock, IncreaseBlockChance, ShieldBlock, BlockBehind;
	bool BerserkSPA;
	int32 Attack_Accuracy_Max_Percent, AC_Mitigation_Max_Percent, AC_Avoidance_Max_Percent;
	uint32 GiveDoubleAttack;
	int32 SlayUndead[2], CombatStability, Ambidexterity, OffhandRiposteFail, FinishingBlow[2];
	uint32 FinishingBlowLvl[2];
	int IllusionPersistence;
	int32 Pet_Crit_Melee_Damage_Pct_Owner;
	int32 heroic_str_shield_ac, heroic_agi_avoidance;
	int32 SEResist[MAX_RESISTABLE_EFFECTS * 2], Clairvoyance, FrenziedDevastation, HeroicCHA;
	int32 STR, STA, DEX, AGI, INT, WIS, CHA, STRCapMod, STACapMod, DEXCapMod, AGICapMod, INTCapMod, WISCapMod, CHACapMod;
	int64 HP, Mana, Endurance, PercentMaxHPChange, FlatMaxHPChange, heroic_max_hp, heroic_max_mana, heroic_max_end;
	int HPPercCap[2], ManaPercCap[2], EndPercCap[2];
};

class Client;
class NPC;
class Mob {
public:
	// ---- inputs (getter results)
	uint8 level = 1, class_ = 1, bodytype = 1;
	uint32 pp_classes = 0; // Client m_pp.classes (NMS multiclass bitmask)
	uint16 race = 1;
	bool is_client = false, is_npc = false, is_bot = false, is_merc = false, is_pet = false, is_temp_pet = false;
	bool pet_owner_client = false, pet_owner_bot = false;
	uint16 skill[EQ::skills::SkillCount + 1] = {};
	bool has_skill[EQ::skills::SkillCount + 1] = {}; // Client::HasSkill
	int32 STR = 0, STA = 0, DEX = 0, AGI = 0, INT = 0, WIS = 0, CHA = 0, ATK = 0; // GetSTR() etc.
	int32 heroic_str = 0, heroic_agi = 0, heroic_dex = 0, heroic_cha = 0; // GetHeroicSTR() etc.
	int32 intoxication = 0;
	bool berserk = false, sitting = false, enraged = false, m_has_riposted = false;
	int special[SpecialAbility::Max] = {};
	int special_param[SpecialAbility::Max][SpecialAbility::MaxParameters] = {};
	int accuracy_rating = 0, avoidance_rating = 0, mitigation_ac = 0, heroic_strikethrough = 0;
	int32 AC = 0; // GetAC()
	int pet_avoidance_bonus = 0, pet_ac_bonus = 0, pet_atk_bonus = 0; // Get*BonusFromOwner()
	bool shield = false, two_hand_blunt = false, two_hander = false; // Has*Equipped()
	float hp_ratio = 100.0f;
	int extra_haste = 0;
	int32 weight = 0; // Client::CalcCurrentWeight()
	int32 CalcCurrentWeight() { return weight; }
	bool has_owner = false;
	uint8 owner_level = 0;
	StatBonuses itembonuses = {}, aabonuses = {}, spellbonuses = {};
	// TryCriticalHit collaborators, fed by the harness
	bool behind = false; // BehindMob(defender, ...)
	int finishing_blow_ret = -1; // unused: TryFinishingBlow is copied verbatim
	int assassinate_damage = 0; // TryAssassinate()
	bool currently_fleeing = false;
	int stunned_ms = -1; // Stun() records here
	int kill_exp_mod = 100; // GetKillExpMod()
	int GetKillExpMod() const { return kill_exp_mod; }
	uint32 MerchantType = 0;
	// faction collaborators
	bool ai_controlled = false, see_invis_undead = false, check_aggro = false;
	bool sneaking = false, hidden = false, invisible_undead = false;
	int primary_faction = 0;
	bool IsAIControlled() const { return ai_controlled; }
	int GetPrimaryFaction() const { return primary_faction; }
	Mob *GetOwnerOrSelf() { return owner ? owner : this; }
	bool SeeInvisibleUndead() { return see_invis_undead; }
	bool CheckAggro(Mob *) { return check_aggro; }
	FACTION_VALUE GetSpecialFactionCon(Mob *iOther);
	uint32 GetClassLevelFactor();
	bool IsIntelligenceCasterClass(uint8 class_id = 0) const;
	bool IsWisdomCasterClass(uint8 class_id = 0) const;
	static uint32 GetLevelCon(uint8 mylevel, uint8 iOtherLevel);
	static bool IsWithinRewardLevelRange(int member_level, int reference_level);
	// spell collaborators
	int64 focus[HIGHEST_FOCUS + 1] = {}; // GetFocusEffect(type, spell)
	int64 GetFocusEffect(focusType t, uint16, Mob * = nullptr, bool = false) { return focus[t]; }
	int32 FR = 0, CR = 0, MR = 0, DR = 0, PR = 0, Corrup = 0, PhR = 0;
	int32 GetFR() const { return FR; }
	int32 GetCR() const { return CR; }
	int32 GetMR() const { return MR; }
	int32 GetDR() const { return DR; }
	int32 GetPR() const { return PR; }
	int32 GetCorrup() const { return Corrup; }
	int32 GetPhR() const { return PhR; }
	bool in_combat_range = false; // CombatRange(target)
	bool CombatRange(Mob *, float = 1.0f, bool = false) { return in_combat_range; }
	template <class... A> void Message(A...) {}
	bool unholy_aura = false; // FindBuff(DISC_UNHOLY_AURA)
	bool FindBuff(uint16) { return unholy_aura; }
	int64 max_hp = 0, current_hp = 0;
	int64 GetMaxHP() const { return max_hp; }
	int64 GetHP() const { return current_hp; }
	bool degenerating_effects = false;
	int caster_level = 1; // GetCasterLevel(spell)
	int GetCasterLevel(uint16) { return caster_level; }
	bool base_effect_focus = false;
	bool HasBaseEffectFocus() { return base_effect_focus; }
	struct BuffSlot { uint16 spellid; } buffs[1] = {};
	int max_slots = 0;
	int GetMaxTotalSlots() const { return max_slots; }
	int64 calc_focus = 0; // CalcFocusEffect(type, buff spell, spell)
	int64 CalcFocusEffect(focusType, uint16, uint16, bool = false) { return calc_focus; }
	Mob *owner = nullptr; // GetOwner()
	uint16 swarm_owner = 0; // NPC::GetSwarmOwner()
	Mob *GetOwner() { return owner; }
	uint16 GetSwarmOwner() { return swarm_owner; }
	void TryPetCriticalHit(Mob *, DamageHitInfo &) { abort(); } // not ported: the harness never takes this branch
	const char *GetCleanName() const { return ""; }

	// ---- getters (zone/mob.h one-liners)
	uint8 GetLevel() const { return level; }
	uint8 GetClass() const { return class_; }
	uint16 GetRace() const { return race; }
	uint8 GetBodyType() const { return bodytype; }
	uint16 GetSkill(EQ::skills::SkillType s) const { return skill[s]; }
	int32 GetSTR() const { return STR; }
	int32 GetSTA() const { return STA; }
	int32 GetDEX() const { return DEX; }
	int32 GetAGI() const { return AGI; }
	int32 GetCHA() const { return CHA; }
	int32 GetINT() const { return INT; }
	int32 GetWIS() const { return WIS; }
	int32 GetATK() const { return ATK; }
	int32 GetAC() const { return AC; }
	int32 GetHeroicSTR() const { return heroic_str; }
	int32 GetHeroicAGI() const { return heroic_agi; }
	int32 GetHeroicDEX() const { return heroic_dex; }
	int32 GetHeroicCHA() const { return heroic_cha; }
	int32 GetHeroicStrikethrough() const { return heroic_strikethrough; }
	int GetMitigationAC() { return mitigation_ac; }
	int32 GetIntoxication() const { return intoxication; }
	bool IsBerserk() { return berserk; }
	bool IsSitting() const { return sitting; }
	bool IsEnraged() { return enraged; }
	float GetHPRatio() const { return hp_ratio; }
	bool IsClient() const { return is_client; }
	bool IsNPC() const { return is_npc; }
	bool IsBot() const { return is_bot; }
	bool IsMerc() const { return is_merc; }
	bool IsPet() const { return is_pet; }
	bool IsTempPet() const { return is_temp_pet; }
	bool IsOfClientBot() const { return is_client || is_bot; }
	bool IsOfClientBotMerc() const { return is_client || is_bot || is_merc; }
	bool IsPetOwnerOfClientBot() const { return pet_owner_client || pet_owner_bot; }
	int GetSpecialAbility(int a) { return (a >= 0 && a < SpecialAbility::Max) ? special[a] : 0; }
	int GetSpecialAbilityParam(int a, int p) { return special_param[a][p]; }
	int GetAccuracyRating() const { return accuracy_rating; }
	int GetAvoidanceRating() const { return avoidance_rating; }
	int GetPetAvoidanceBonusFromOwner() { return pet_avoidance_bonus; }
	int GetPetACBonusFromOwner() { return pet_ac_bonus; }
	int GetPetATKBonusFromOwner() { return pet_atk_bonus; }
	bool HasShieldEquipped() const { return shield; }
	bool HasTwoHandBluntEquipped() const { return two_hand_blunt; }
	bool HasTwoHanderEquipped() const { return two_hander; }
	bool HasSkill(EQ::skills::SkillType s) const { return has_skill[s]; }
	bool BehindMob(Mob *, float, float) { return behind; }
	float GetX() const { return 0; }
	float GetY() const { return 0; }
	int TryAssassinate(Mob *, EQ::skills::SkillType) { return assassinate_damage; }
	void Stun(int ms) { stunned_ms = ms; }
	const char *GetName() const { return ""; }
	void CheckIncreaseSkill(EQ::skills::SkillType, Mob *, int) {} // skill-up: not a formula
	Client *CastToClient() { return reinterpret_cast<Client *>(this); }
	NPC *CastToNPC() { return reinterpret_cast<NPC *>(this); }
	const Client *CastToClient() const { return reinterpret_cast<const Client *>(this); }

	// verbatim from zone/client.cpp Client::GetClassesBits and zone/mob.cpp Mob::GetClassesBits
	uint32 GetClassesBits() const
	{
		if (IsClient()) {
			if (RuleB(Custom, MulticlassingEnabled)) {
				return pp_classes;
			} else {
				return GetPlayerClassBit(class_);
			}
		} else {
			if (IsPlayerClass(GetClass())) {
				return GetPlayerClassBit(GetClass());
			} else {
				return 0;
			}
		}
	}
	bool HasClass(uint8 player_class, uint32 bitmask = 0) const;
	bool IsWarriorClass(uint8 class_id = Class::None) const;
	bool CanThisClassDoubleAttack() const;
	bool CanThisClassParry() const;
	bool CanThisClassDodge() const;
	bool CanThisClassRiposte() const;
	bool CanThisClassBlock() const;

	// ---- copied verbatim (extract.py)
	int compute_tohit(EQ::skills::SkillType skillinuse);
	int GetTotalToHit(EQ::skills::SkillType skill, int chance_mod);
	int compute_defense();
	int GetTotalDefense();
	bool CheckHitChance(Mob *other, DamageHitInfo &hit);
	bool AvoidDamage(Mob *other, DamageHitInfo &hit);
	int GetACSoftcap();
	double GetSoftcapReturns();
	int GetClassRaceACBonus();
	int ACSum(bool skip_caps = false);
	int GetBestMeleeSkill();
	int offense(EQ::skills::SkillType skill);
	double RollD20(int offense, int mitigation);
	void MeleeMitigation(Mob *attacker, DamageHitInfo &hit, ExtraAttackOptions *opts = nullptr);
	const DamageTable &GetDamageTable() const;
	int GetMobFixedOffenseSkill();
	int GetMobFixedWeaponSkill();
	void ApplyDamageTable(DamageHitInfo &hit);
	int GetBaseCriticalHitChance(EQ::skills::SkillType skill);
	int GetCriticalChanceBonus(uint16 skill);
	int16 GetCritDmgMod(uint16 skill, Mob *owner = nullptr);
	int16 GetCrippBlowChance();
	bool TryFinishingBlow(Mob *defender, int64 &damage);
	void TryCriticalHit(Mob *defender, DamageHitInfo &hit, ExtraAttackOptions *opts = nullptr);
	bool CheckDoubleAttack();
	bool CheckDualWield();
	int GetHaste();
	int64 CalcSpellEffectValue(uint16 spell_id, int effect_id, int caster_level = 1, uint32 instrument_mod = 10,
		Mob *caster = nullptr, int ticsremaining = 0, uint16 caster_id = 0);
	int64 CalcSpellEffectValue_formula(uint32 formula, int64 base_value, int64 max_value, int caster_level,
		uint16 spell_id, int ticsremaining = 0);
	int CalcBuffDuration(Mob *caster, Mob *target, uint16 spell_id, int32 caster_level_override = -1);
	int GetResist(uint8 resist_type);
	float ResistSpell(uint8 resist_type, uint16 spell_id, Mob *caster, bool use_resist_override = false,
		int resist_override = 0, bool CharismaCheck = false, bool CharmTick = false, bool IsRoot = false,
		int level_override = -1);
	int ResistPhysical(int level_diff, uint8 caster_level);
	int16 CalcResistChanceBonus();
	int16 CalcFearResistChance();
	bool TrySpellEffectResist(uint16 spell_id);
	uint16 GetSpecializeSkillValue(uint16 spell_id) const;
	int64 GetExtraSpellAmt(uint16 spell_id, int64 extra_spell_amt, int64 base_spell_dmg);
	int32 GetActSpellCost(uint16 spell_id, int32 cost);
	int32 GetActSpellDuration(uint16 spell_id, int32 duration);
	int32 GetActSpellCasttime(uint16 spell_id, int32 casttime, bool skip_display_message = false);
	float GetActSpellRange(uint16 spell_id, float range);

	// the shield AC path of ACSum needs the inventory; the harness feeds the item
	struct Inst {
		int rec_level, ac;
		int GetItemRecommendedLevel(bool) const { return rec_level; }
		int GetItemArmorClass(bool) const { return ac; }
	};
	bool has_shield_item = false;
	Inst shield_item = {};
	struct Inv {
		Mob *m;
		const Inst *GetItem(int) const { return m->has_shield_item ? &m->shield_item : nullptr; }
	};
	Inv GetInv() { return Inv{this}; }
	Mob *CastToBot() { return this; }
	const Inst *GetBotItem(int) { return has_shield_item ? &shield_item : nullptr; }
	int CalcRecommendedLevelBonus(uint8 current_level, uint8 recommended_level, int base_stat);
};

class NPC : public Mob {};

// messages are not formulas; the swarm-owner lookup returns what the harness set
struct EntityList {
	Mob *swarm_owner = nullptr;
	template <class... A> void MessageCloseString(A...) {}
	template <class... A> void FilteredMessageCloseString(A...) {}
	Mob *GetMobID(uint16) { return swarm_owner; }
};
extern EntityList entity_list;
#include <cfloat>
#define FCMP(a, b) (std::abs(a - b) < FLT_EPSILON) // common/misc_functions.h
constexpr int STAGGERS = 0, FINISHING_BLOW = 0; // zone/string_ids.h (messages only)

class Client : public Mob {
public:
	int Haste = 0;
	int XPRate = 100;
	EppStruct m_epp;
	PpStruct m_pp;
	uint16 base_race = 1;
	int member_index = -1;
	uint16 GetBaseRace() const { return base_race; }
	uint32 GetEXP() const { return m_pp.exp; }
	uint32 AccountID() const { return 0; }
	uint32 char_id = 0;
	uint32 CharacterID() const { return char_id; }
	bool feigned = false, invisible = false;
	int32 char_faction = 0, faction_bonus = 0, item_faction_bonus = 0;
	uint32 deity = 0, faction_race = 0;
	std::map<uint32, int16> factionvalues;
	bool GetFeigned() const { return feigned; }
	bool IsInvisible(Mob *) { return invisible; }
	int32 GetCharacterFactionLevel(int32) { return char_faction; }
	int32 GetFactionBonus(uint32) { return faction_bonus; }
	int32 GetItemFactionBonus(uint32) { return item_faction_bonus; }
	uint32 GetDeity() const { return deity; }
	uint32 GetFactionRace() const { return faction_race; }
	FACTION_VALUE GetFactionLevel(uint32 char_id, uint32 npc_id, uint32 p_race, uint32 p_class, uint32 p_deity, int32 pFaction, Mob *tnpc);
	FACTION_VALUE _GetFactionLevel(uint32 char_id, uint32 npc_id, uint32 p_race, uint32 p_class, uint32 p_deity, int32 pFaction, Mob *tnpc);
	void UpdatePersonalFaction(int32 char_id, int32 npc_value, int32 faction_id, int32 *current_value, int32 temp, int32 this_faction_min, int32 this_faction_max);
	int32 GetModCharacterFactionLevel(int32 faction_id);
	// stats
	EQ::versions::ClientVersion client_version = EQ::versions::ClientVersion::RoF2;
	const EQ::versions::ClientVersion ClientVersion() const { return client_version; }
	int64 base_hp = 0, max_mana = 0, current_mana = 0, max_end = 0, current_endurance = 0;
	int group_lead_hp = 0, group_lead_mana = 0;
	int GroupLeadershipAAHealthEnhancement() { return group_lead_hp; }
	int GroupLeadershipAAManaEnhancement() { return group_lead_mana; }
	int32 GetMaxStat() const;
	int32 GetMaxResist() const;
	int32 GetMaxSTR() const;
	int32 GetMaxSTA() const;
	int32 GetMaxDEX() const;
	int32 GetMaxAGI() const;
	int32 GetMaxINT() const;
	int32 GetMaxWIS() const;
	int32 GetMaxCHA() const;
	int64 CalcMaxHP();
	int64 CalcBaseHP();
	int64 _CalcBaseHP(int class_id);
	int64 CalcMaxMana();
	int64 CalcBaseMana();
	int64 _CalcBaseMana(uint8 class_id);
	void CalcMaxEndurance();
	int64 CalcBaseEndurance();
	int64 _CalcBaseEndurance(int class_id);
	int32 CalcAlcoholPhysicalEffect();
	int32 CalcSTR();
	int32 CalcSTA();
	int32 CalcAGI();
	int32 CalcDEX();
	int32 CalcINT();
	int32 CalcWIS();
	int32 CalcCHA();
	// leadership points are not ported: with IsLeadershipEXPOn() false the C++ does nothing here either
	void CalculateLeadershipExp(uint64 &, uint8) {}
	void AddEXP(ExpSource, uint64 exp, uint8 conlevel, bool, NPC *) { g_add_exp_calls.push_back({member_index, exp, conlevel}); }
	uint64 CalcEXP(uint8 consider_level, bool ignore_modifiers = false);
	uint64 GetExperienceForKill(Mob *against);
	void CalculateNormalizedAAExp(uint64 &add_aaxp, uint8 conlevel, bool resexp);
	void CalculateStandardAAExp(uint64 &add_aaxp, uint8 conlevel, bool resexp);
	void CalculateExp(uint64 in_add_exp, uint64 &add_exp, uint64 &add_aaxp, uint8 conlevel, bool resexp);
	uint32 GetEXPForLevel(uint16 check_level);
	uint32 GetRequiredAAExperience();
	bool CheckDoubleAttack();
	bool CheckTripleAttack();
	bool CheckDualWield();
	int CalcHaste();
};


class Group {
public:
	Mob *members[6] = {};
	uint32 count = 0;
	uint8 highest = 0;
	uint32 GroupCount() { return count; }
	uint8 GetHighestLevel() { return highest; }
	void SplitExp(ExpSource exp_source, const uint64 exp, Mob *other);
};
struct RaidMember {
	Client *member = nullptr;
	bool is_bot = false;
};
class Raid {
public:
	RaidMember members[72];
	uint32 count = 0;
	uint8 highest = 0;
	uint32 RaidCount() { return count; }
	uint8 GetHighestLevel() { return highest; }
	void SplitExp(ExpSource exp_source, const uint64 exp, Mob *other);
};
