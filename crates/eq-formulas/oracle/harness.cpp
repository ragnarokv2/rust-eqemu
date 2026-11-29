// Oracle: runs the C++ formula functions (copied verbatim into extracted.inc) on generated inputs and
// writes one vector file per area. Line format (tests/oracle.rs reads it):
//   R <rule>=<v> ...                    rules for the following cases (unlisted rules: defaults)
//   C <function> <input>=<v> ... ; <output>=<v> ... ; <rng draws>
// Inputs are prefixed a. (this) and o. (the other mob); call arguments have no prefix. Floats are
// written as f<hex bits> (float) or d<hex bits> (double). An rng draw is "I lo hi result" (Int) or
// "R lo hi result" (Real, hex bits).
#include "standin.h"

Rules g_rules;
static SPDat_Spell_Struct g_spell_table[6000];
const SPDat_Spell_Struct *spells = g_spell_table;
int32 SPDAT_RECORDS = 6000;
static bool g_detrimental = false;
bool IsDetrimentalSpell(uint16) { return g_detrimental; } // stand-in: IsBeneficialSpell is not ported
Zone g_zone;
Zone *zone = &g_zone;
EntityList entity_list;

#include "extracted.inc"

static std::mt19937 ig(7);
static FILE *out;
static std::string line;

static int R(int lo, int hi) { return std::uniform_int_distribution<int>(lo, hi)(ig); }
static bool P(int pct) { return R(0, 99) < pct; }
static int pick(std::initializer_list<int> l) { return l.begin()[R(0, (int)l.size() - 1)]; }
static std::string fbits(float f)
{
	uint32_t u;
	memcpy(&u, &f, 4);
	char b[16];
	snprintf(b, sizeof b, "f%x", u);
	return b;
}
static std::string dbits(double d)
{
	uint64_t u;
	memcpy(&u, &d, 8);
	char b[24];
	snprintf(b, sizeof b, "d%llx", (unsigned long long)u);
	return b;
}
static void kv(const std::string &k, long long v) { line += " " + k + "=" + std::to_string(v); }
static void kv(const std::string &k, float v) { line += " " + k + "=" + fbits(v); }
static void kv(const std::string &k, double v) { line += " " + k + "=" + dbits(v); }
static void kv(const std::string &k, bool v) { kv(k, (long long)v); }
static void kv(const std::string &k, unsigned long long v) { line += " " + k + "=" + std::to_string(v); }
static void kv(const std::string &k, int v) { kv(k, (long long)v); }
static void kv(const std::string &k, unsigned v) { kv(k, (long long)v); }
static void kv(const std::string &k, short v) { kv(k, (long long)v); }
static void kv(const std::string &k, unsigned short v) { kv(k, (long long)v); }
static void kv(const std::string &k, unsigned char v) { kv(k, (long long)v); }

static void begin(const char *fn)
{
	line = std::string("C ") + fn;
	zone->random.log.clear();
}
static void outputs() { line += " ;"; }
static void end() { fprintf(out, "%s ;%s\n", line.c_str(), zone->random.log.c_str()); }

// ---- rules: randomize a named subset, write the R line
struct RuleRnd {
	std::string l = "R";
	void b(const char *n, bool &r) { r = P(50); l += std::string(" ") + n + "=" + std::to_string((int)r); }
	void i(const char *n, int &r, int lo, int hi) { r = R(lo, hi); l += std::string(" ") + n + "=" + std::to_string(r); }
	void f(const char *n, float &r, float lo, float hi)
	{
		r = lo + (hi - lo) * (R(0, 1000) / 1000.0f);
		l += std::string(" ") + n + "=" + fbits(r);
	}
};
#define RB(cat, name) rr.b(#cat ":" #name, g_rules.name)
#define RI(cat, name, lo, hi) rr.i(#cat ":" #name, g_rules.name, lo, hi)
#define RF(cat, name, lo, hi) rr.f(#cat ":" #name, g_rules.name, lo, hi)

// ---- mob inputs: set a field and record it when non-zero
static std::string pre;
// the inputs a function reads; everything else stays zero so the vectors stay small
static std::vector<std::string> want_list;
static bool want_all = false;
static bool want(const std::string &key)
{
	if (want_list.empty() || want_all)
		return true;
	std::string b = key.substr(0, key.find('['));
	for (const char *p : {"itembonuses.", "aabonuses.", "spellbonuses."})
		if (b.rfind(p, 0) == 0)
			b = "b." + b.substr(strlen(p));
	return std::find(want_list.begin(), want_list.end(), b) != want_list.end();
}
#define WANT(...) want_list = std::vector<std::string>{__VA_ARGS__}
template <class T> static void put(const std::string &k, T &f, T v)
{
	if (!want(k))
		return;
	if (v != f) // f still holds the default here
		kv(pre + k, v);
	f = v;
}
#define S(field, v) put(#field, m.field, (decltype(m.field))(v))
// idx and v are evaluated once (they are often R(...) calls)
template <class Arr> static void put_idx(const char *name, Arr &arr, int idx, long long v)
{
	put(std::string(name) + "[" + std::to_string(idx) + "]", arr[idx], (std::remove_reference_t<decltype(arr[0])>)v);
}
#define SA_M(mob, field, idx, v) put_idx(#field, (mob).field, (idx), (long long)(v))
#define SA(field, idx, v) put_idx(#field, m.field, (idx), (long long)(v))

static const int skill_pool[] = {0, 1, 2, 3, 7, 8, 10, 21, 26, 28, 30, 36, 51, 52, 74, 77};
static EQ::skills::SkillType rnd_skill() { return (EQ::skills::SkillType)skill_pool[R(0, 15)]; }

static void gen_bonuses(Mob &m, StatBonuses Mob::*which, const char *name, int pct)
{
	StatBonuses &b = m.*which;
	b = StatBonuses{};
	std::string p = pre + name + ".";
	auto s = [&](const char *f, auto &v, int lo, int hi) {
		if (P(pct) && want(std::string(name) + "." + f)) {
			v = (std::remove_reference_t<decltype(v)>)R(lo, hi);
			if (v)
				kv(p + f, (long long)v);
		}
	};
	auto a = [&](const char *f, int32 *v, int lo, int hi) {
		for (int k = 0; k < 3; ++k) {
			int idx = k == 0 ? EQ::skills::HIGHEST_SKILL + 1 : skill_pool[R(0, 15)];
			if (P(pct) && want(std::string(name) + "." + f)) {
				v[idx] = R(lo, hi);
				if (v[idx])
					kv(p + f + "[" + std::to_string(idx) + "]", (long long)v[idx]);
			}
		}
	};
	s("AC", b.AC, -50, 400);
	s("ATK", b.ATK, -50, 300);
	s("HeroicDEX", b.HeroicDEX, 0, 400);
	s("HeroicAGI", b.HeroicAGI, 0, 400);
	s("haste", b.haste, -80, 120);
	s("hastetype2", b.hastetype2, 0, 30);
	s("hastetype3", b.hastetype3, 0, 50);
	s("inhibitmelee", b.inhibitmelee, 0, 60);
	s("increase_archery", b.increase_archery, 0, 100);
	s("StrikeThrough", b.StrikeThrough, 0, 60);
	a("CriticalHitChance", b.CriticalHitChance, -150, 300);
	s("CrippBlowChance", b.CrippBlowChance, -20, 80);
	s("AvoidMeleeChance", b.AvoidMeleeChance, -50, 300);
	s("AvoidMeleeChanceEffect", b.AvoidMeleeChanceEffect, -50, 150);
	s("RiposteChance", b.RiposteChance, -50, 150);
	s("DodgeChance", b.DodgeChance, -50, 150);
	s("ParryChance", b.ParryChance, -50, 150);
	s("DualWieldChance", b.DualWieldChance, -20, 150);
	s("DoubleAttackChance", b.DoubleAttackChance, -20, 150);
	s("TripleAttackChance", b.TripleAttackChance, -20, 150);
	s("ResistSpellChance", b.ResistSpellChance, -10, 60);
	s("ResistFearChance", b.ResistFearChance, -10, 60);
	s("Fearless", b.Fearless, 0, 1);
	s("HitChance", b.HitChance, -50, 400);
	a("HitChanceEffect", b.HitChanceEffect, -50, 200);
	a("Accuracy", b.Accuracy, -50, 400);
	a("CritDmgMod", b.CritDmgMod, -150, 300);
	a("CritDmgModNoStack", b.CritDmgModNoStack, -50, 200);
	s("TwoHandBluntBlock", b.TwoHandBluntBlock, 0, 60);
	s("IncreaseBlockChance", b.IncreaseBlockChance, -50, 150);
	s("ShieldBlock", b.ShieldBlock, 0, 60);
	s("BlockBehind", b.BlockBehind, 0, 60);
	s("BerserkSPA", b.BerserkSPA, 0, 1);
	s("Attack_Accuracy_Max_Percent", b.Attack_Accuracy_Max_Percent, -2000, 5000);
	s("AC_Mitigation_Max_Percent", b.AC_Mitigation_Max_Percent, -2000, 5000);
	s("AC_Avoidance_Max_Percent", b.AC_Avoidance_Max_Percent, -2000, 5000);
	s("GiveDoubleAttack", b.GiveDoubleAttack, 0, 100);
	s("SlayUndead[0]", b.SlayUndead[0], 0, 400);
	s("SlayUndead[1]", b.SlayUndead[1], 0, 3000);
	s("CombatStability", b.CombatStability, -20, 100);
	s("Ambidexterity", b.Ambidexterity, 0, 100);
	s("OffhandRiposteFail", b.OffhandRiposteFail, -100, 100);
	s("FinishingBlow[0]", b.FinishingBlow[0], 0, 1000);
	s("FinishingBlow[1]", b.FinishingBlow[1], 0, 30000);
	s("FinishingBlowLvl[0]", b.FinishingBlowLvl[0], 0, 70);
	s("FinishingBlowLvl[1]", b.FinishingBlowLvl[1], 0, 300);
	s("IllusionPersistence", b.IllusionPersistence, 0, 2);
	s("heroic_str_shield_ac", b.heroic_str_shield_ac, 0, 100);
	s("heroic_agi_avoidance", b.heroic_agi_avoidance, 0, 100);
}

static void gen_mob(Mob &m, const char *p, int bonus_pct = 25)
{
	pre = p;
	m = Mob{};
	int kind = R(0, 5); // client, npc, bot, merc, pet npc, plain mob
	S(is_client, kind == 0);
	S(is_npc, kind == 1 || kind == 4);
	S(is_bot, kind == 2);
	S(is_merc, kind == 3);
	S(is_pet, kind == 4);
	S(is_temp_pet, kind == 4 && P(30));
	S(pet_owner_client, kind == 4 && P(50));
	S(pet_owner_bot, kind == 4 && !m.pet_owner_client && P(30));
	S(level, P(80) ? R(1, 70) : R(1, 120));
	S(class_, P(90) ? R(1, 16) : R(0, 40));
	S(pp_classes, P(30) ? R(0, 65535) : (1 << (R(1, 16) - 1)));
	S(race, P(20) ? 128 : R(1, 500));
	S(bodytype, P(30) ? pick({3, 8, 12}) : R(0, 30));
	for (int s : skill_pool)
		if (P(70))
			SA(skill, s, R(0, 400));
	for (int s : {11, 15, 19, 20, 22, 33, 34, 37, 76})
		if (P(80))
			SA(skill, s, R(0, 400));
	for (int s : {11, 15, 19, 20, 22, 33, 34, 37, 76})
		SA(has_skill, s, P(60));
	S(STR, R(0, 600));
	S(STA, R(0, 600));
	S(DEX, R(0, 600));
	S(AGI, R(0, 600));
	S(INT, R(0, 600));
	S(WIS, R(0, 600));
	S(CHA, R(0, 600));
	S(ATK, R(-50, 3000));
	S(heroic_str, P(50) ? R(0, 600) : 0);
	S(heroic_agi, P(50) ? R(0, 600) : 0);
	S(heroic_dex, P(50) ? R(0, 600) : 0);
	S(heroic_cha, P(50) ? R(0, 600) : 0);
	S(intoxication, P(20) ? R(0, 200) : 0);
	S(berserk, P(15));
	S(sitting, P(10));
	S(enraged, P(10));
	S(m_has_riposted, P(30));
	for (int a : {SpecialAbility::CounterAvoidDamage, SpecialAbility::ModifyAvoidDamage, SpecialAbility::StunImmunity,
		 SpecialAbility::MagicImmunity, SpecialAbility::CastingFromRangeImmunity, SpecialAbility::CastingResistDifficulty}) {
		if (P(15)) {
			SA(special, a, 1);
			for (int k = 0; k < 5; ++k)
				if (P(50))
					put(std::string("special_param[") + std::to_string(a) + "][" + std::to_string(k) + "]",
						m.special_param[a][k], R(-100, 100));
		}
	}
	S(accuracy_rating, P(30) ? R(-100, 500) : 0);
	S(avoidance_rating, P(30) ? R(-100, 500) : 0);
	S(mitigation_ac, R(0, 3000));
	S(heroic_strikethrough, P(30) ? R(0, 30) : 0);
	S(AC, R(0, 2000));
	S(pet_avoidance_bonus, P(15) ? R(0, 50) : 0);
	S(pet_ac_bonus, P(15) ? R(0, 200) : 0);
	S(pet_atk_bonus, P(15) ? R(0, 200) : 0);
	S(shield, P(30));
	S(two_hand_blunt, P(20));
	S(two_hander, P(30));
	S(hp_ratio, (float)(R(0, 1000) / 10.0));
	S(extra_haste, P(10) ? R(0, 50) : 0);
	S(weight, R(0, 800));
	S(behind, P(40));
	S(assassinate_damage, P(20) ? R(1, 30000) : 0);
	S(currently_fleeing, P(20));
	S(has_shield_item, P(40));
	put("shield_item.rec_level", m.shield_item.rec_level, P(50) ? R(0, 90) : 0);
	put("shield_item.ac", m.shield_item.ac, R(-10, 200));
	gen_bonuses(m, &Mob::itembonuses, "itembonuses", bonus_pct);
	gen_bonuses(m, &Mob::aabonuses, "aabonuses", bonus_pct);
	gen_bonuses(m, &Mob::spellbonuses, "spellbonuses", bonus_pct);
}

static void gen_hit(DamageHitInfo &h)
{
	h = DamageHitInfo{};
	h.base_damage = P(10) ? 0 : R(1, 5000);
	h.min_damage = P(50) ? R(0, 300) : 0;
	h.damage_done = P(10) ? R(-5, 0) : R(1, 20000);
	h.offense = R(0, 3000);
	h.tohit = P(5) ? -1 : R(1, 4000);
	h.hand = pick({11, 13, 14});
	h.skill = rnd_skill();
	pre = "";
	kv("hit.base_damage", h.base_damage);
	kv("hit.min_damage", h.min_damage);
	kv("hit.damage_done", h.damage_done);
	kv("hit.offense", h.offense);
	kv("hit.tohit", h.tohit);
	kv("hit.hand", h.hand);
	kv("hit.skill", (int)h.skill);
}
static void out_hit(const DamageHitInfo &h)
{
	kv("hit.damage_done", h.damage_done);
	kv("hit.min_damage", h.min_damage);
	kv("hit.critical_type", h.critical_type);
}

static const int N = 400; // cases per function
static const int BLOCK = 50; // cases per rule set

#define CASES(rules_body) CASESN(N, rules_body)
#define CASESN(n, rules_body)                                                                                          \
	for (int i = 0; i < n; ++i)                                                                                  \
		if (i % BLOCK == 0) {                                                                                  \
			g_rules = Rules{};                                                                             \
			RuleRnd rr;                                                                                    \
			if (i)                                                                                         \
				rules_body;                                                                            \
			fprintf(out, "%s\n", rr.l.c_str());                                                            \
		} else

static Client A, O, OWN;

static void combat()
{
	CASES((RB(Combat, UseMobStaticOffenseSkill), RB(Custom, MulticlassingEnabled), RB(Combat, UseEnhancedMobStaticWeaponSkill))) {
		auto s = rnd_skill();
		begin("compute_tohit");
		WANT("skill", "is_npc", "is_client", "intoxication", "berserk", "level", "accuracy_rating");
		pre = "";
		kv("skill", (int)s);
		gen_mob(A, "a.");
		outputs();
		kv("ret", A.compute_tohit(s));
		end();
	}
	CASES((RB(Combat, UseMobStaticOffenseSkill), RB(Custom, MulticlassingEnabled), RI(Combat, PCAccuracyAvoidanceMod2Scale, 0, 300),
		RF(Combat, ArcheryHitPenalty, 0.0f, 1.0f))) {
		begin("GetTotalToHit");
		WANT("skill", "is_npc", "is_client", "intoxication", "berserk", "level", "accuracy_rating", "b.HitChance", "b.Attack_Accuracy_Max_Percent", "b.Accuracy", "b.HitChanceEffect", "b.increase_archery");
		auto s = P(30) ? (EQ::skills::SkillType)(P(50) ? 7 : 51) : rnd_skill();
		int cm = P(10) ? 10000 : P(50) ? R(0, 300) : 0;
		pre = "";
		kv("skill", (int)s);
		kv("chance_mod", cm);
		gen_mob(A, "a.");
		outputs();
		kv("ret", A.GetTotalToHit(s, cm));
		end();
	}
	CASES((RB(Combat, LegacyComputeDefense), RI(Combat, PCAccuracyAvoidanceMod2Scale, 0, 300))) {
		begin("GetTotalDefense");
		WANT("skill", "AGI", "is_client", "is_bot", "level", "heroic_agi", "b.AvoidMeleeChance", "b.heroic_agi_avoidance", "b.AC_Mitigation_Max_Percent", "is_npc", "avoidance_rating", "intoxication", "b.AvoidMeleeChanceEffect", "b.AC_Avoidance_Max_Percent", "pet_avoidance_bonus");
		gen_mob(A, "a.");
		outputs();
		kv("ret", A.GetTotalDefense());
		kv("defense", A.compute_defense());
		end();
	}
	CASES((RB(Combat, LegacyComputeDefense))) {
		begin("CheckHitChance");
		WANT("skill", "AGI", "is_client", "is_bot", "is_merc", "sitting", "level", "heroic_agi", "b.AvoidMeleeChance", "b.heroic_agi_avoidance", "b.AC_Mitigation_Max_Percent", "is_npc", "avoidance_rating", "intoxication", "b.AvoidMeleeChanceEffect", "b.AC_Avoidance_Max_Percent", "pet_avoidance_bonus");
		gen_mob(A, "a.");
		gen_mob(O, "o.");
		DamageHitInfo h;
		gen_hit(h);
		outputs();
		kv("ret", A.CheckHitChance(&O, h));
		end();
	}
	CASES((RB(Combat, UseLiveRiposteMechanics), RB(Custom, MulticlassingEnabled))) {
		begin("AvoidDamage");
		WANT("behind", "special", "special_param", "heroic_strikethrough", "b.RiposteChance", "enraged", "skill", "has_skill", "is_client", "is_npc", "m_has_riposted", "b.HeroicDEX", "b.HeroicAGI", "b.OffhandRiposteFail", "b.BlockBehind", "b.IncreaseBlockChance", "b.ParryChance", "b.DodgeChance", "class_", "pp_classes", "shield", "b.ShieldBlock", "two_hand_blunt", "b.TwoHandBluntBlock");
		gen_mob(A, "a.");
		gen_mob(O, "o.");
		DamageHitInfo h;
		gen_hit(h);
		outputs();
		kv("ret", A.AvoidDamage(&O, h));
		kv("hit.damage_done", h.damage_done);
		kv("o.m_has_riposted", O.m_has_riposted);
		end();
	}
	CASES((RI(Combat, LevelToStopACTwinkControl, 0, 60), RB(Custom, MulticlassingEnabled))) {
		begin("ACSum");
		WANT("b.AC", "shield", "is_client", "is_bot", "has_shield_item", "shield_item.rec_level", "shield_item.ac", "level", "b.heroic_str_shield_ac", "class_", "pp_classes", "weight", "AGI", "race", "is_npc", "AC", "pet_ac_bonus", "skill", "b.CombatStability");
		bool skip = P(20);
		pre = "";
		kv("skip_caps", skip);
		gen_mob(A, "a.");
		outputs();
		kv("ret", A.ACSum(skip));
		end();
	}
	CASES((RB(Combat, UseMobStaticOffenseSkill), RI(Combat, PCAttackPowerScaling, 0, 300), RB(Combat, UseEnhancedMobStaticWeaponSkill))) {
		begin("offense");
		WANT("skill", "is_npc", "is_pet", "is_temp_pet", "level", "STR", "DEX", "is_client", "is_bot", "is_merc", "ATK", "pet_atk_bonus");
		auto s = rnd_skill();
		pre = "";
		kv("skill", (int)s);
		gen_mob(A, "a.");
		outputs();
		kv("ret", A.offense(s));
		end();
	}
	CASES((RI(Combat, LevelDifferenceRollCheck, -1, 20), RF(Combat, LevelDifferenceRollBonus, 0.0f, 1.0f))) {
		begin("MeleeMitigation");
		WANT("mitigation_ac", "is_client", "level", "is_bot", "is_merc", "sitting");
		gen_mob(A, "a.");
		gen_mob(O, "o.");
		DamageHitInfo h;
		gen_hit(h);
		ExtraAttackOptions opts;
		bool use = P(30);
		opts.armor_pen_percent = use ? R(0, 100) / 100.0f : 0.0f;
		opts.armor_pen_flat = use ? R(0, 500) : 0;
		kv("opts", use);
		kv("opts.armor_pen_percent", opts.armor_pen_percent);
		kv("opts.armor_pen_flat", opts.armor_pen_flat);
		outputs();
		A.MeleeMitigation(&O, h, use ? &opts : nullptr);
		out_hit(h);
		end();
	}
	CASES((RB(Custom, MulticlassingEnabled))) {
		begin("ApplyDamageTable");
		WANT("is_client", "is_bot", "class_", "pp_classes", "level");
		gen_mob(A, "a.");
		DamageHitInfo h;
		gen_hit(h);
		outputs();
		A.ApplyDamageTable(h);
		out_hit(h);
		end();
	}
	CASESN(1000, (RI(Combat, ArcheryCritDifficulty, 100, 6000), RI(Combat, ThrowingCritDifficulty, 100, 6000),
		RI(Combat, MeleeCritDifficulty, 100, 9000), RB(Custom, MulticlassingEnabled), RB(Combat, NPCCanCrit),
		RF(Combat, SlayRateMultiplier, 0.0f, 3.0f), RF(Combat, SlayDamageMultiplier, 0.0f, 3.0f),
		RF(Custom, DevastatingFrenzyDamageMultiplier, -0.5f, 2.0f), RB(Combat, FinishingBlowOnlyWhenFleeing),
		RI(Combat, StunDuration, 0, 5000))) {
		begin("TryCriticalHit");
		WANT("is_npc", "is_client", "bodytype", "b.SlayUndead", "skill", "b.CriticalHitChance", "class_", "pp_classes", "level", "DEX", "hp_ratio", "b.FinishingBlowLvl", "b.FinishingBlow", "currently_fleeing", "b.CritDmgMod", "b.CritDmgModNoStack", "behind", "assassinate_damage", "b.BerserkSPA", "b.CrippBlowChance", "berserk", "special");
		gen_mob(A, "a.");
		gen_mob(O, "o.");
		A.is_pet = false; // TryPetCriticalHit is not ported
		DamageHitInfo h;
		gen_hit(h);
		if (P(30))
			h.skill = EQ::skills::SkillFrenzy;
		else if (P(20)) { // rogue throwing from behind: deadly strike
			h.skill = EQ::skills::SkillThrowing;
			pre = "a.";
			Mob &m = A;
			S(class_, Class::Rogue);
			S(behind, true);
		}
		pre = "";
		kv("hit.skill", (int)h.skill);
		outputs();
		kv("base_chance", A.GetBaseCriticalHitChance(h.skill));
		A.TryCriticalHit(&O, h);
		out_hit(h);
		kv("o.stunned_ms", O.stunned_ms);
		end();
	}
	CASES((RB(Custom, MulticlassingEnabled))) {
		begin("Client::CheckDoubleAttack");
		WANT("b.GiveDoubleAttack", "has_skill", "skill", "b.DoubleAttackChance", "class_", "pp_classes", "is_client", "two_hander", "level");
		gen_mob(A, "a.");
		int ranks[] = {0, 602, 603, 604, 1533, 1534, 1535, 4758, 4759, 4760, 5580, 5581, 5582, 10685, 10686, 10687};
		zone->sotk.rank = ranks[R(0, 15)];
		pre = "";
		kv("sotk_rank", zone->sotk.rank);
		outputs();
		kv("ret", A.Client::CheckDoubleAttack());
		end();
	}
	CASES((RB(Custom, MulticlassingEnabled), RB(Combat, ClassicTripleAttack), RI(Combat, ClassicTripleAttackChanceWarrior, 0, 100),
		RI(Combat, ClassicTripleAttackChanceRanger, 0, 100), RI(Combat, ClassicTripleAttackChanceMonk, 0, 100),
		RI(Combat, ClassicTripleAttackChanceBerserker, 0, 100))) {
		begin("Client::CheckTripleAttack");
		WANT("is_client", "level", "class_", "pp_classes", "skill", "b.TripleAttackChance");
		gen_mob(A, "a.");
		if (RuleB(Combat, ClassicTripleAttack)) { // the C++ reads an uninitialized chance otherwise: only feed defined cases
			pre = "a.";
			Mob &m = A;
			S(is_client, true);
			S(level, R(60, 120));
			S(class_, pick({1, 4, 7, 16}));
			S(pp_classes, GetPlayerClassBit(A.class_) | (P(50) ? R(0, 65535) : 0));
			if (!RuleB(Custom, MulticlassingEnabled))
				A.pp_classes = 0;
		}
		outputs();
		kv("ret", A.Client::CheckTripleAttack());
		end();
	}
	CASES(((void)0)) {
		begin("Mob::CheckDoubleAttack");
		WANT("skill", "level", "b.DoubleAttackChance");
		gen_mob(A, "a.");
		outputs();
		kv("ret", A.Mob::CheckDoubleAttack());
		end();
	}
	CASES(((void)0)) {
		begin("Mob::CheckDualWield");
		WANT("skill", "level", "b.Ambidexterity", "b.DualWieldChance");
		gen_mob(A, "a.");
		outputs();
		kv("ret", A.Mob::CheckDualWield());
		end();
	}
	CASES(((void)0)) {
		begin("Client::CheckDualWield");
		WANT("skill", "level", "b.Ambidexterity", "b.DualWieldChance");
		gen_mob(A, "a.");
		outputs();
		kv("ret", A.Client::CheckDualWield());
		end();
	}
	CASES((RB(NPC, NPCIgnoreLevelBasedHasteCaps), RB(Bots, BotsIgnoreLevelBasedHasteCaps), RB(Mercs, MercsIgnoreLevelBasedHasteCaps),
		RI(NPC, NPCHasteCap, 0, 200), RI(Bots, BotsHasteCap, 0, 200), RI(Mercs, MercsHasteCap, 0, 200), RI(NPC, NPCHastev3Cap, 0, 50),
		RI(Bots, BotsHastev3Cap, 0, 50), RI(Mercs, MercsHastev3Cap, 0, 50), RI(Character, Hastev3Cap, 0, 50))) {
		begin("Mob::GetHaste");
		WANT("b.haste", "b.inhibitmelee", "b.hastetype2", "b.hastetype3", "level", "is_npc", "is_bot", "is_merc", "is_pet", "extra_haste");
		gen_mob(A, "a.", 70);
		OWN.level = R(1, 100);
		bool has = (A.is_pet && P(80)) || P(20);
		A.owner = A.is_pet && has ? &OWN : nullptr;
		A.swarm_owner = !A.is_pet && A.is_npc && P(30) ? 1 : 0;
		entity_list.swarm_owner = A.swarm_owner && has ? &OWN : nullptr;
		pre = "";
		Mob *found = A.is_pet ? A.owner : (A.is_npc && A.swarm_owner ? entity_list.swarm_owner : nullptr);
		kv("owner_level", found ? found->level : 0);
		kv("a.swarm_owner", A.swarm_owner);
		outputs();
		kv("ret", A.Mob::GetHaste());
		end();
	}
	CASES((RB(Character, IgnoreLevelBasedHasteCaps), RI(Character, HasteCap, 0, 200), RI(Character, Hastev3Cap, 0, 50))) {
		begin("Client::CalcHaste");
		WANT("b.haste", "b.inhibitmelee", "b.hastetype2", "b.hastetype3", "level", "extra_haste");
		gen_mob(A, "a.", 70);
		outputs();
		kv("ret", A.Client::CalcHaste());
		end();
	}
	CASES((RI(Custom, ScaleAutoAttackHStrSoftCap, 0, 400), RF(Custom, ScaleAutoAttackHStrScaleFloor, 0.0f, 0.9f),
		RF(Custom, ScaleAutoAttackHStrScaleFactor, 0.001f, 0.05f), RI(Custom, ScaleBowHDexSoftCap, 0, 400),
		RF(Custom, ScaleBowHDexScaleFloor, 0.0f, 0.9f), RF(Custom, ScaleBowHDexScaleFactor, 0.001f, 0.05f),
		RF(Custom, ScaleBowByHDexDivide, 0.5f, 10.0f))) {
		begin("HeroicScale");
		WANT();
		float v = (float)R(0, 1500) + (P(30) ? R(0, 99) / 100.0f : 0.0f);
		kv("v", v);
		outputs();
		kv("str", HeroicSTRScale(v));
		kv("dex", HeroicDexScale(v));
		end();
	}
}

static const int effect_pool[] = {0, 1, 2, 3, 4, 10, 11, 12, 15, 18, 21, 23, 27, 30, 31, 58, 79, 86, 132, 148, 149, 189, 209, 254};
static int rnd_effect() { return P(10) ? R(0, 520) : effect_pool[R(0, 23)]; }

// fills g_spell_table[id] and records it under "s." (or `p`)
static void gen_spell(int id, const char *p = "s.", bool with_classes = false)
{
	SPDat_Spell_Struct &m = g_spell_table[id];
	m = SPDat_Spell_Struct{};
	std::string save = pre;
	pre = p;
	want_all = true;
	bool valid = P(95);
	m.player_1[0] = valid ? 'x' : 0;
	kv(pre + "valid", valid);
	if (std::string(p) == "s.") {
		g_detrimental = P(50);
		kv(pre + "detrimental", g_detrimental);
	}
	int n = R(1, 12);
	for (int i = 0; i < 12; ++i) {
		SA(effect_id, i, i < n ? rnd_effect() : 254);
		if (i >= n) // blank slots: no ported formula reads their values
			continue;
		SA(base_value, i, P(20) ? 0 : R(-3000, 3000));
		SA(max_value, i, P(30) ? 0 : R(-3000, 3000));
		SA(formula, i, P(30) ? 100 : R(0, 210));
	}
	S(buff_duration_formula, P(20) ? 0 : R(0, 16));
	S(buff_duration, P(30) ? 0 : R(0, 500));
	S(skill, pick({4, 5, 14, 18, 24, 12, 41, 49, 54, 70, 0}));
	S(no_resist, P(10));
	S(pvp_resist_base, R(-200, 50));
	S(resist_difficulty, R(-300, 100));
	S(target_type, P(30) ? pick({6, 10, 13, 20}) : R(0, 45));
	S(max_resist, P(70) ? 0 : R(0, 300));
	S(min_resist, P(70) ? 0 : R(0, 100));
	S(pvp_duration, R(0, 16));
	S(pvp_duration_cap, R(0, 300));
	S(resist_type, R(0, 9));
	S(no_partial_resist, P(20));
	S(mana, P(20) ? 0 : R(0, 2000));
	S(cast_time, R(0, 12000));
	S(recast_time, P(50) ? 0 : R(0, 60000));
	S(recovery_time, P(50) ? 0 : R(0, 3000));
	S(good_effect, R(0, 2));
	S(endurance_cost, P(50) ? 0 : R(0, 300));
	S(endurance_upkeep, P(80) ? 0 : R(0, 30));
	for (int i = 0; with_classes && i < 16; ++i)
		SA(classes, i, P(50) ? 255 : R(1, 254));
	want_all = false;
	pre = save;
}

static int rnd_spell_id() { return P(85) ? R(2, 5999) : pick({0, 1, 287, 601, 88, 2821, 2774, 2115, 756, 757, 5249, 5027, 5032, 4520}); }

static void spell_cases()
{
	CASES(((void)0)) {
		begin("CalcBuffDuration_formula");
		int lvl = R(0, 120), f = P(80) ? R(0, 16) : pick({50, 51, 100, 199, 200, 250, 3600}), d = P(30) ? 0 : R(0, 3000);
		kv("level", lvl);
		kv("formula", f);
		kv("duration", d);
		outputs();
		kv("ret", CalcBuffDuration_formula(lvl, f, d));
		end();
	}
	CASES(((void)0)) {
		begin("CalcSpellEffectValue_formula");
		WANT("hp_ratio", "max_hp", "current_hp");
		gen_mob(A, "a.");
		{
			pre = "a.";
			Mob &m = A;
			S(max_hp, P(5) ? 0 : R(1, 100000));
			S(current_hp, R(-100, (int)m.max_hp));
		}
		pre = "";
		int id = R(2, 5999);
		kv("spell_id", id);
		gen_spell(id);
		uint32 f = P(60) ? pick({0, 60, 70, 100, 101, 102, 103, 104, 105, 107, 108, 109, 110, 111, 112, 113, 114, 115, 116, 117, 118,
					119, 120, 121, 122, 123, 124, 125, 126, 127, 128, 129, 130, 131, 132, 137, 138, 139, 140, 141, 142,
					143, 144, 201, 203})
				 : pick({R(1, 99), R(1001, 1998), R(2000, 2650), 150, 1999, 3000});
		int64 b = P(10) ? 0 : R(-5000, 5000), mx = P(30) ? 0 : R(-5000, 5000);
		int cl = R(1, 120), tics = R(-5, 600);
		if (f == 138 && A.max_hp < 2) { // the C++ divides by GetMaxHP() / 2: a crash (Rust returns 0), keep it out
			pre = "a.";
			Mob &m = A;
			S(max_hp, R(2, 100000));
			S(current_hp, R(-100, (int)m.max_hp));
			pre = "";
		}
		kv("formula", f);
		kv("base_value", b);
		kv("max_value", mx);
		kv("caster_level", cl);
		kv("ticsremaining", tics);
		outputs();
		A.degenerating_effects = false;
		kv("ret", A.CalcSpellEffectValue_formula(f, b, mx, cl, id, tics));
		kv("degenerating", A.degenerating_effects);
		end();
	}
	CASES((RB(Custom, MulticlassingEnabled))) {
		begin("CalcSpellEffectValue");
		WANT("hp_ratio", "max_hp", "current_hp", "class_", "pp_classes", "is_client", "base_effect_focus", "focus");
		gen_mob(A, "a.");
		gen_mob(O, "o.");
		{
			pre = "o.";
			Mob &m = O;
			S(class_, P(40) ? Class::Bard : m.class_);
			S(base_effect_focus, P(50));
			SA(focus, focusFcBaseEffects, R(-50, 200));
		}
		pre = "";
		int id = rnd_spell_id();
		kv("spell_id", id);
		gen_spell(id);
		int e = R(-1, 12), cl = R(1, 120), im = R(0, 40), tics = R(0, 100);
		if (e >= 0 && e < 12 && P(85)) {
			want_all = true;
			pre = "s.";
			SPDat_Spell_Struct &m = g_spell_table[id];
			SA(effect_id, e, effect_pool[R(0, 19)]);
			SA(base_value, e, R(-3000, 3000));
			SA(max_value, e, P(30) ? 0 : R(-3000, 3000));
			SA(formula, e, P(30) ? 100 : pick({0, 101, 102, 110, 123, 2100, R(1, 99)}));
			want_all = false;
			pre = "";
		}
		bool caster = P(70);
		kv("effect_id", e);
		kv("caster_level", cl);
		kv("instrument_mod", im);
		kv("ticsremaining", tics);
		kv("caster", caster);
		outputs();
		kv("ret", A.CalcSpellEffectValue(id, e, cl, im, caster ? &O : nullptr, tics));
		end();
	}
	CASES((RB(Spells, IllusionsAlwaysPersist))) {
		begin("CalcBuffDuration");
		WANT("is_client", "caster_level", "b.IllusionPersistence");
		gen_mob(A, "a.");
		gen_mob(O, "o.");
		{
			pre = "o.";
			Mob &m = O;
			S(caster_level, R(1, 120));
		}
		pre = "";
		int id = rnd_spell_id();
		kv("spell_id", id);
		gen_spell(id);
		if (P(30)) {
			pre = "s.";
			want_all = true;
			SPDat_Spell_Struct &m = g_spell_table[id];
			SA(effect_id, R(0, 11), SE_Illusion);
			want_all = false;
		}
		int ovr = P(70) ? -1 : R(0, 100);
		pre = "";
		kv("caster_level_override", ovr);
		outputs();
		kv("ret", A.CalcBuffDuration(&O, &A, id, ovr));
		end();
	}
	static Client OWN2;
	CASES((RB(Spells, July242002PetResists), RI(Spells, ResistFalloff, 1, 90), RI(Spells, CharismaEffectivenessCap, 0, 300),
		RI(Spells, CharismaEffectiveness, 1, 20), RB(Spells, EnableResistSoftCap), RI(Spells, SpellResistSoftCap, 0, 400),
		RI(Spells, CharmBreakCheckChance, 1, 100), RI(Spells, RootBreakCheckChance, 1, 100))) {
		begin("ResistSpell");
		WANT("special", "special_param", "in_combat_range", "is_client", "is_npc", "is_bot", "is_pet", "heroic_cha", "focus",
			"b.ResistFearChance", "b.Fearless", "b.ResistSpellChance", "unholy_aura", "FR", "CR", "MR", "DR", "PR", "Corrup",
			"PhR", "level", "pet_owner_client", "pet_owner_bot", "CHA");
		gen_mob(A, "a.");
		gen_mob(O, "o.");
		gen_mob(OWN, "oo.");
		gen_mob(OWN2, "ao.");
		for (Mob *m : {&A, &O, &OWN, &OWN2}) {
			pre = m == &A ? "a." : m == &O ? "o." : m == &OWN ? "oo." : "ao.";
			for (auto f : {&Mob::FR, &Mob::CR, &Mob::MR, &Mob::DR, &Mob::PR, &Mob::Corrup, &Mob::PhR})
				(*m).*f = 0;
			put("FR", m->FR, R(-50, 500));
			put("CR", m->CR, R(-50, 500));
			put("MR", m->MR, R(-50, 500));
			put("DR", m->DR, R(-50, 500));
			put("PR", m->PR, R(-50, 500));
			put("Corrup", m->Corrup, R(-50, 500));
			put("PhR", m->PhR, R(-50, 500));
			put("in_combat_range", m->in_combat_range, P(50));
			put("unholy_aura", m->unholy_aura, P(20));
			SA_M(*m, focus, focusResistRate, P(50) ? 0 : R(-20, 60));
			SA_M(*m, focus, focusFcResistIncoming, P(50) ? 0 : R(-50, 50));
		}
		pre = "";
		bool ao = P(70), oo = P(70);
		kv("a.has_owner", ao);
		kv("o.has_owner", oo);
		A.owner = ao ? &OWN2 : nullptr;
		O.owner = oo ? &OWN : nullptr;
		if (RuleB(Spells, EnableResistSoftCap) && A.level <= 60) { // the C++ reads an uninitialized modifier at 60 and below
			pre = "a.";
			Mob &m = A;
			A.level = 1;
			S(level, R(61, 120));
		}
		pre = "";
		int id = rnd_spell_id();
		kv("spell_id", id);
		gen_spell(id);
		{
			pre = "s.";
			want_all = true;
			SPDat_Spell_Struct &m = g_spell_table[id];
			if (P(25))
				SA(effect_id, R(0, 11), SE_Fear);
			if (P(15))
				SA(effect_id, R(0, 11), pick({SE_Harmony, SE_Lull, SE_ChangeFrenzyRad, SE_CancelMagic}));
			if (P(30)) {
				SA(effect_id, 0, pick({SE_CurrentHP, SE_CurrentHPOnce}));
				SA(base_value, 0, R(-3000, -1));
			}
			want_all = false;
		}
		pre = "a.";
		for (int k = 0; k < 6; ++k)
			if (P(15)) {
				int d = R(0, MAX_RESISTABLE_EFFECTS - 1) * 2;
				StatBonuses &b = (k % 3 == 0 ? A.aabonuses : k % 3 == 1 ? A.itembonuses : A.spellbonuses);
				b.SEResist[d] = P(50) ? g_spell_table[id].effect_id[R(0, 11)] : R(0, 500);
				b.SEResist[d + 1] = R(0, 100);
				const char *nm = k % 3 == 0 ? "aabonuses" : k % 3 == 1 ? "itembonuses" : "spellbonuses";
				kv(pre + nm + ".SEResist[" + std::to_string(d) + "]", b.SEResist[d]);
				kv(pre + nm + ".SEResist[" + std::to_string(d + 1) + "]", b.SEResist[d + 1]);
			}
		pre = "";
		uint8 rt = R(0, 10);
		bool uro = P(20), cc = P(30), ct = P(20), root = P(20), nocaster = P(2);
		int ro = R(-200, 200), lo = P(80) ? -1 : R(0, 120);
		kv("resist_type", rt);
		kv("use_resist_override", uro);
		kv("resist_override", ro);
		kv("CharismaCheck", cc);
		kv("CharmTick", ct);
		kv("IsRoot", root);
		kv("level_override", lo);
		kv("no_caster", nocaster);
		outputs();
		kv("ret", A.ResistSpell(rt, id, nocaster ? nullptr : &O, uro, ro, cc, ct, root, lo));
		end();
	}
	CASES(((void)0)) {
		begin("GetActSpellCost");
		WANT("b.FrenziedDevastation", "b.Clairvoyance", "class_", "level", "skill", "focus");
		gen_mob(A, "a.");
		{
			pre = "a.";
			Mob &m = A;
			if (m.class_ % 17 == 0) // classes[(class % 17) - 1] reads before the array for these
				S(class_, R(1, 16));
			for (int k = 43; k <= 47; ++k)
				SA(skill, k, P(50) ? R(0, 300) : 0);
			SA(focus, focusManaCost, P(20) ? R(90, 120) : R(-20, 60));
		}
		pre = "";
		int id = rnd_spell_id(), id2 = R(2, 5999);
		while (id2 == id)
			id2 = R(2, 5999);
		kv("spell_id", id);
		gen_spell(id, "s.", true);
		gen_spell(id2, "s2.");
		if (P(50)) {
			want_all = true;
			pre = "s2.";
			SPDat_Spell_Struct &m = g_spell_table[id2];
			SA(effect_id, R(0, 11), SE_ReduceManaCost);
			want_all = false;
		}
		A.max_slots = P(50);
		A.buffs[0].spellid = P(80) ? id2 : 0;
		A.calc_focus = P(50) ? 100 : R(0, 99);
		bool full = A.max_slots && A.buffs[0].spellid && IsEffectInSpell(id2, SE_ReduceManaCost) && A.calc_focus == 100;
		pre = "";
		kv("full_focus_buff", full);
		int cost = R(0, 3000);
		kv("cost", cost);
		outputs();
		kv("ret", A.GetActSpellCost(id, cost));
		end();
	}
	CASES(((void)0)) {
		begin("GetActSpellDuration");
		WANT("focus");
		gen_mob(A, "a.");
		pre = "";
		int id = rnd_spell_id();
		kv("spell_id", id);
		gen_spell(id);
		{
			pre = "a.";
			Mob &m = A;
			SA(focus, focusSpellDuration, R(-50, 200));
			SA(focus, focusSpellDurByTic, R(-5, 20));
		}
		pre = "";
		int d = R(-10, 2000);
		kv("duration", d);
		outputs();
		kv("ret", A.GetActSpellDuration(id, d));
		end();
	}
	CASES((RB(Custom, MulticlassingEnabled))) {
		begin("GetActSpellCasttime");
		WANT("focus", "level", "class_", "pp_classes", "is_client");
		gen_mob(A, "a.");
		{
			pre = "a.";
			Mob &m = A;
			SA(focus, focusSpellHaste, R(-20, 80));
			SA(focus, focusFcCastTimeAmt, P(50) ? 0 : R(-500, 3000));
			SA(focus, focusFcCastTimeMod2, P(50) ? 0 : R(-20, 60));
		}
		pre = "";
		int id = rnd_spell_id();
		kv("spell_id", id);
		gen_spell(id);
		int ct = R(0, 15000);
		kv("casttime", ct);
		outputs();
		kv("ret", A.GetActSpellCasttime(id, ct));
		end();
	}
	CASES(((void)0)) {
		begin("GetActSpellRange");
		WANT("focus");
		gen_mob(A, "a.");
		{
			pre = "a.";
			Mob &m = A;
			SA(focus, focusRange, R(-100, 300));
		}
		pre = "";
		float range = R(0, 3000) / 7.0f;
		kv("range", range);
		outputs();
		kv("ret", A.GetActSpellRange(2, range));
		end();
	}
	CASES((RB(Spells, FlatItemExtraSpellAmt), RB(Spells, ItemExtraSpellAmtCalcAsPercent),
		RF(Custom, ItemExtraSpellAmtMaximumPercentage, 0.0f, 2.0f))) {
		begin("GetExtraSpellAmt");
		pre = "";
		int id = R(2, 5999);
		kv("spell_id", id);
		gen_spell(id);
		int64 extra = R(-500, 3000), base = R(-20000, 20000);
		kv("extra_spell_amt", extra);
		kv("base_spell_dmg", base);
		outputs();
		kv("ret", A.GetExtraSpellAmt(id, extra, base));
		end();
	}
}

Database database;
std::vector<CharacterDataEntry> CharacterDataRepository::rows;
std::vector<AddExpCall> g_add_exp_calls;

static const int con_pool[] = {2, 4, 6, 10, 13, 15, 18, 0xFF, 0, 20};

// the zone and client inputs the exp formulas read
static void gen_exp_client(Client &c)
{
	pre = "z.";
	float zm = P(70) ? 1.0f : R(0, 300) / 100.0f;
	if (P(10))
		zm = -1.0f;
	zone->newzone_data.zone_exp_multiplier = zm;
	kv("z.zone_exp_multiplier", zm);
	zone->hotzone = P(20);
	kv("z.hotzone", zone->hotzone);
	zone->level_exp_mod.clear();
	if (P(40)) {
		ZoneEXPModInfo i{P(20) ? 0.0f : R(0, 300) / 100.0f, R(0, 300) / 100.0f};
		zone->level_exp_mod[c.level] = i;
		kv("z.level_exp_mod", 1);
		kv("z.exp_mod", i.ExpMod);
		kv("z.aa_exp_mod", i.AAExpMod);
	}
	zone->exp_modifier = P(60) ? 1.0f : R(0, 400) / 100.0f;
	zone->aa_exp_modifier = P(60) ? 1.0f : R(0, 400) / 100.0f;
	kv("z.exp_modifier", zone->exp_modifier);
	kv("z.aa_exp_modifier", zone->aa_exp_modifier);
	pre = "a.";
	c.XPRate = 100;
	c.m_epp.perAA = 0;
	c.m_pp.exp = 0;
	c.base_race = 1;
	put("XPRate", c.XPRate, P(50) ? 100 : R(0, 300));
	put("per_aa", c.m_epp.perAA, (uint32)(P(30) ? 0 : R(0, 100)));
	put("exp", c.m_pp.exp, (uint32)R(0, 2000000000));
	put("base_race", c.base_race, (uint16)pick({1, 2, 3, 6, 9, 10, 11, 12, 128, R(1, 500)}));
	pre = "";
}

static void exp_cases()
{
	CASES((RB(Character, UseOldRaceExpPenalties), RB(Character, UseOldClassExpPenalties), RB(Custom, MulticlassingEnabled))) {
		begin("Client::GetEXPForLevel");
		WANT("class_", "pp_classes", "is_client", "level", "XPRate", "per_aa", "exp", "base_race");
		gen_mob(A, "a.");
		gen_exp_client(A);
		int l = R(1, 130);
		kv("check_level", l);
		outputs();
		kv("ret", A.GetEXPForLevel(l));
		end();
	}
	CASES((RF(Character, ExpMultiplier, -0.5f, 3.0f), RB(Character, UseRaceClassExpBonuses), RF(Zone, HotZoneBonus, 0.0f, 1.0f),
		RB(Character, UseXPConScaling), RI(Character, GreenModifier, 0, 100), RI(Character, LightBlueModifier, 0, 100),
		RI(Character, BlueModifier, 0, 100), RI(Character, WhiteModifier, 50, 150), RI(Character, YellowModifier, 50, 200),
		RI(Character, RedModifier, 50, 200), RB(Zone, LevelBasedEXPMods), RF(Character, FinalExpMultiplier, -0.5f, 3.0f),
		RB(Character, EnableCharacterEXPMods), RB(Custom, MulticlassingEnabled))) {
		begin("Client::CalcEXP");
		WANT("class_", "pp_classes", "is_client", "level", "XPRate", "per_aa", "exp", "base_race");
		gen_mob(A, "a.");
		gen_exp_client(A);
		uint8 con = con_pool[R(0, 9)];
		bool ign = P(20);
		kv("consider_level", con);
		kv("ignore_modifiers", ign);
		outputs();
		kv("ret", A.CalcEXP(con, ign));
		end();
	}
	CASES(((void)0)) {
		begin("Client::GetExperienceForKill");
		WANT("is_npc", "level", "kill_exp_mod");
		gen_mob(O, "o.");
		{
			pre = "o.";
			Mob &m = O;
			m.kill_exp_mod = 100;
			S(kill_exp_mod, P(50) ? 100 : R(-10, 500));
		}
		pre = "";
		bool against = P(95);
		kv("against", against);
		outputs();
		kv("ret", A.GetExperienceForKill(against ? &O : nullptr));
		end();
	}
	CASES((RI(AA, NormalizedAANumberOfWhiteConPerAA, 1, 50), RI(AA, ExpPerPoint, 1000, 50000000), RI(Character, GreenModifier, 0, 100),
		RI(Character, LightBlueModifier, 0, 100), RI(Character, BlueModifier, 0, 100), RI(Character, WhiteModifier, 50, 150),
		RI(Character, YellowModifier, 50, 200), RI(Character, RedModifier, 50, 200))) {
		begin("Client::CalculateNormalizedAAExp");
		WANT("level", "per_aa");
		gen_mob(A, "a.");
		gen_exp_client(A);
		uint8 con = con_pool[R(0, 9)];
		bool res = P(10);
		uint64 aa = R(0, 100000);
		kv("conlevel", con);
		kv("resexp", res);
		kv("add_aaxp", aa);
		outputs();
		A.CalculateNormalizedAAExp(aa, con, res);
		kv("add_aaxp", aa);
		end();
	}
	CASES((RB(Character, UseXPConScaling), RB(Character, UseRaceClassExpBonuses), RF(Zone, HotZoneBonus, 0.0f, 1.0f),
		RB(Zone, LevelBasedEXPMods), RF(Character, FinalExpMultiplier, -0.5f, 3.0f), RB(Character, EnableCharacterEXPMods),
		RF(Character, AAExpMultiplier, 0.0f, 3.0f), RI(Character, GreenModifier, 0, 100), RI(Character, RedModifier, 50, 200),
		RB(Custom, MulticlassingEnabled))) {
		begin("Client::CalculateStandardAAExp");
		WANT("class_", "pp_classes", "is_client", "level", "XPRate", "per_aa", "exp", "base_race");
		gen_mob(A, "a.");
		gen_exp_client(A);
		uint8 con = con_pool[R(0, 9)];
		bool res = P(10);
		uint64 aa = R(0, 2000000);
		kv("conlevel", con);
		kv("resexp", res);
		kv("add_aaxp", aa);
		outputs();
		A.CalculateStandardAAExp(aa, con, res);
		kv("add_aaxp", aa);
		end();
	}
	CASES((RF(Character, ExpMultiplier, -0.5f, 3.0f), RB(Character, UseRaceClassExpBonuses), RF(Zone, HotZoneBonus, 0.0f, 1.0f),
		RB(Character, UseXPConScaling), RI(Character, GreenModifier, 0, 100), RI(Character, WhiteModifier, 50, 150),
		RI(Character, RedModifier, 50, 200), RB(Zone, LevelBasedEXPMods), RF(Character, FinalExpMultiplier, -0.5f, 3.0f),
		RB(Character, EnableCharacterEXPMods), RI(Character, ExperiencePercentCapPerKill, -1, 30), RB(Custom, MulticlassingEnabled),
		RB(Character, UseOldRaceExpPenalties), RB(Character, UseOldClassExpPenalties))) {
		begin("Client::CalculateExp");
		WANT("class_", "pp_classes", "is_client", "level", "XPRate", "per_aa", "exp", "base_race");
		gen_mob(A, "a.");
		gen_exp_client(A);
		uint8 con = con_pool[R(0, 9)];
		bool res = P(10);
		uint64 in = P(50) ? R(0, 50000) : R(0, 50000000);
		kv("in_add_exp", in);
		kv("conlevel", con);
		kv("resexp", res);
		outputs();
		uint64 add = 0, aa = 0;
		A.CalculateExp(in, add, aa, con, res);
		kv("add_exp", add);
		kv("add_aaxp", aa);
		end();
	}
	CASES((RF(AA, ModernAAScalingStartPercent, 50.0f, 1000.0f), RI(AA, ModernAAScalingAAMinimum, 0, 200),
		RI(AA, ModernAAScalingAALimit, 0, 2000), RB(Custom, UseAAEXPVeterancy))) {
		begin("ScaleAAXPBasedOnCurrentAATotal");
		int earned = R(0, 2500);
		uint64 add = R(0, 10000000);
		kv("earned_aa", earned);
		kv("add_aaxp", add);
		CharacterDataRepository::rows.clear();
		for (int k = R(0, 4); k > 0; --k) {
			uint32 v = R(0, 4000);
			CharacterDataRepository::rows.push_back({v});
			kv("veteran_aa", v);
		}
		outputs();
		kv("ret", ScaleAAXPBasedOnCurrentAATotal(earned, add, &A));
		end();
	}
	CASES((RB(Character, UseOldConSystem))) {
		begin("Mob::GetLevelCon");
		int a = R(1, 120), b = P(80) ? std::clamp(a + R(-30, 8), 1, 255) : R(0, 255);
		kv("mylevel", a);
		kv("other", b);
		outputs();
		kv("ret", Mob::GetLevelCon(a, b));
		kv("in_range", Mob::IsWithinRewardLevelRange(b, a));
		end();
	}
	static Client MEM[6];
	CASES((RB(Character, EnableGroupMemberEXPModifier), RF(Character, GroupMemberEXPModifier, 0.0f, 0.5f),
		RF(Character, FullGroupEXPModifier, 1.0f, 3.0f), RB(Character, EnableGroupEXPModifier), RF(Character, GroupExpMultiplier, 0.0f, 2.0f),
		RB(Character, UseOldConSystem))) {
		begin("Group::SplitExp");
		Group g;
		g.count = R(0, 6);
		int highest = 1;
		for (int k = 0; k < 6; ++k) {
			MEM[k] = Client{};
			MEM[k].member_index = k;
			MEM[k].level = R(1, 70);
			MEM[k].is_client = P(85);
			g.members[k] = P(85) ? &MEM[k] : nullptr;
			if (g.members[k]) {
				kv("m" + std::to_string(k) + ".level", MEM[k].level);
				kv("m" + std::to_string(k) + ".is_client", MEM[k].is_client);
				highest = std::max(highest, (int)MEM[k].level);
			}
		}
		g.highest = P(90) ? highest : R(1, 70);
		kv("count", g.count);
		kv("highest", g.highest);
		O = Client{};
		O.level = std::clamp(g.highest + R(-25, 10), 1, 120);
		O.MerchantType = P(5) ? 1 : 0;
		bool oc = P(5);
		O.owner = oc ? &OWN : nullptr;
		OWN.is_client = true;
		kv("o.level", O.level);
		kv("o.MerchantType", O.MerchantType);
		kv("owner_is_client", oc);
		uint64 exp = R(0, 5000000);
		kv("exp", exp);
		outputs();
		g_add_exp_calls.clear();
		g.SplitExp(ExpSource::Kill, exp, &O);
		for (auto &c : g_add_exp_calls) {
			kv("add." + std::to_string(c.member), c.exp);
			kv("con." + std::to_string(c.member), c.conlevel);
		}
		end();
	}
	CASES((RB(Character, EnableRaidEXPModifier), RF(Character, RaidExpMultiplier, 0.0f, 1.0f), RF(Character, FinalRaidExpMultiplier, 0.0f, 3.0f),
		RB(Character, EnableRaidMemberEXPModifier), RB(Character, UseOldConSystem))) {
		begin("Raid::SplitExp");
		static Raid rd;
		static Client RM[72];
		rd = Raid{};
		rd.count = R(0, 72);
		int highest = 1, n = R(0, 24);
		for (int k = 0; k < n; ++k) {
			RM[k] = Client{};
			RM[k].member_index = k;
			RM[k].level = R(1, 70);
			rd.members[k].member = &RM[k];
			rd.members[k].is_bot = P(10);
			kv("m" + std::to_string(k) + ".level", RM[k].level);
			kv("m" + std::to_string(k) + ".is_bot", rd.members[k].is_bot);
			highest = std::max(highest, (int)RM[k].level);
		}
		rd.highest = P(90) ? highest : R(1, 70);
		kv("count", rd.count);
		kv("highest", rd.highest);
		O = Client{};
		O.level = std::clamp(rd.highest + R(-25, 10), 1, 120);
		O.MerchantType = P(5) ? 1 : 0;
		bool oc = P(5);
		O.owner = oc ? &OWN : nullptr;
		OWN.is_client = true;
		kv("o.level", O.level);
		kv("o.MerchantType", O.MerchantType);
		kv("owner_is_client", oc);
		uint64 exp = R(0, 5000000);
		kv("exp", exp);
		outputs();
		g_add_exp_calls.clear();
		rd.SplitExp(ExpSource::Kill, exp, &O);
		for (auto &c : g_add_exp_calls) {
			kv("add." + std::to_string(c.member), c.exp);
			kv("con." + std::to_string(c.member), c.conlevel);
		}
		end();
	}
}

ZoneDatabase content_db;
std::vector<int32> g_faction_writes;

static Faction g_faction;
// one faction record (id fid) with a few mods, recorded under "f."
static void gen_faction(int fid)
{
	content_db.max_faction = 5000;
	content_db.faction_array.assign(5001, nullptr);
	bool present = P(90);
	kv("f.present", present);
	if (!present)
		return;
	g_faction = Faction{};
	g_faction.base = R(-1500, 1500);
	g_faction.min = R(-3000, 0);
	g_faction.max = R(0, 3000);
	kv("f.base", g_faction.base);
	kv("f.min", g_faction.min);
	kv("f.max", g_faction.max);
	for (int k = R(0, 8); k > 0; --k) {
		char key[8];
		snprintf(key, sizeof key, "%c%d", "crd"[R(0, 2)], R(1, 16));
		int16 v = R(-1000, 1000);
		g_faction.mods[key] = v;
		kv(std::string("f.mod.") + key, v);
	}
	if (fid >= 0 && fid <= 5000)
		content_db.faction_array[fid] = &g_faction;
}

static void faction_rules(RuleRnd &rr)
{
	RI(Faction, AllyFactionMinimum, 900, 1300);
	RI(Faction, WarmlyFactionMinimum, 600, 899);
	RI(Faction, KindlyFactionMinimum, 400, 599);
	RI(Faction, AmiablyFactionMinimum, 50, 399);
	RI(Faction, IndifferentlyFactionMinimum, -150, 49);
	RI(Faction, ApprehensivelyFactionMinimum, -600, -151);
	RI(Faction, DubiouslyFactionMinimum, -800, -601);
	RI(Faction, ThreateninglyFactionMinimum, -1100, -801);
}

static void faction_cases()
{
	CASES(faction_rules(rr)) {
		begin("CalculateFaction");
		FactionMods fm{R(-1000, 1000), (int16)R(-2000, 0), (int16)R(0, 2000), R(-500, 500), R(-500, 500), R(-500, 500)};
		bool has = P(90);
		int32 v = R(-3000, 3000);
		kv("fm", has);
		kv("fm.base", fm.base);
		kv("fm.class_mod", fm.class_mod);
		kv("fm.race_mod", fm.race_mod);
		kv("fm.deity_mod", fm.deity_mod);
		kv("value", v);
		outputs();
		kv("ret", (int)CalculateFaction(has ? &fm : nullptr, v));
		end();
	}
	CASES(((void)0)) {
		begin("IsOfEqualRace");
		int pool[] = {1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 77, 90, 128, 130, 330, 522};
		int a = P(80) ? pool[R(0, 17)] : R(0, 800), b = P(80) ? pool[R(0, 17)] : R(0, 800);
		kv("r1", a);
		kv("r2", b);
		outputs();
		kv("equal", IsOfEqualRace(a, b));
		kv("indiff", IsOfIndiffRace(a, b));
		end();
	}
	CASES(((void)0)) {
		begin("GetFactionData");
		int fid = P(90) ? R(1, 5000) : pick({0, -1, 5001, 9999});
		kv("faction_id", fid);
		gen_faction(fid);
		uint32 c = P(80) ? R(1, 16) : R(0, 30), rc = P(80) ? R(1, 16) : 0, d = P(80) ? R(1, 16) : 0;
		kv("class", c);
		kv("race", rc);
		kv("deity", d);
		outputs();
		FactionMods fm{};
		bool ok = content_db.GetFactionData(&fm, c, rc, d, fid);
		kv("ret", ok);
		if (ok) {
			kv("base", fm.base);
			kv("min", fm.min);
			kv("max", fm.max);
			kv("class_mod", fm.class_mod);
			kv("race_mod", fm.race_mod);
			kv("deity_mod", fm.deity_mod);
		}
		end();
	}
	CASES((RB(Character, UseOldConSystem))) {
		begin("Mob::GetSpecialFactionCon");
		pre = "";
		A.ai_controlled = P(50);
		A.primary_faction = P(70) ? R(-13, -1) : R(0, 500);
		O.ai_controlled = P(50);
		O.primary_faction = P(70) ? R(-13, -1) : R(0, 500);
		bool other = P(95);
		kv("a.ai_controlled", A.ai_controlled);
		kv("a.primary_faction", A.primary_faction);
		kv("o.ai_controlled", O.ai_controlled);
		kv("o.primary_faction", O.primary_faction);
		kv("other", other);
		A.owner = O.owner = nullptr;
		outputs();
		kv("ret", (int)A.GetSpecialFactionCon(other ? &O : nullptr));
		end();
	}
	CASESN(800, (faction_rules(rr), RB(Custom, MulticlassingEnabled))) {
		begin("Client::GetFactionLevel");
		WANT("class_", "pp_classes", "is_client", "is_npc", "MerchantType");
		gen_mob(A, "a.");
		gen_mob(O, "o.");
		pre = "";
		A.sneaking = P(10);
		A.hidden = P(10);
		A.feigned = P(5);
		A.invisible_undead = P(10);
		A.invisible = P(5);
		A.char_id = R(1, 3);
		A.char_faction = R(-2000, 2000);
		A.faction_bonus = P(70) ? 0 : R(-200, 200);
		A.item_faction_bonus = P(70) ? 0 : R(-200, 200);
		zone->can_do_combat = P(95);
		O.see_invis_undead = P(30);
		O.check_aggro = P(10);
		O.ai_controlled = P(50);
		O.primary_faction = R(-13, 5);
		O.owner = P(10) ? &OWN : nullptr;
		OWN.is_client = P(80);
		OWN.char_id = R(1, 3);
		A.ai_controlled = P(10);
		A.primary_faction = R(-13, 5);
		A.owner = nullptr;
		for (auto [k, v] : std::initializer_list<std::pair<const char *, long long>>{{"a.sneaking", A.sneaking}, {"a.hidden", A.hidden},
			 {"a.feigned", A.feigned}, {"a.invisible_undead", A.invisible_undead}, {"a.invisible", A.invisible},
			 {"a.char_id", A.char_id}, {"a.char_faction", A.char_faction}, {"a.faction_bonus", A.faction_bonus},
			 {"a.item_faction_bonus", A.item_faction_bonus}, {"can_do_combat", zone->can_do_combat},
			 {"o.see_invis_undead", O.see_invis_undead}, {"o.check_aggro", O.check_aggro}, {"o.ai_controlled", O.ai_controlled},
			 {"o.primary_faction", O.primary_faction}, {"o.has_owner", O.owner != nullptr}, {"oo.is_client", OWN.is_client},
			 {"oo.char_id", OWN.char_id}, {"a.ai_controlled", A.ai_controlled}, {"a.primary_faction", A.primary_faction}})
			kv(k, v);
		int fid = P(85) ? R(1, 5000) : R(-3, 0);
		uint32 cid = R(1, 3), race = R(1, 16), cls = R(1, 16), deity = R(1, 16);
		kv("faction_id", fid);
		kv("char_id", cid);
		kv("race", race);
		kv("class", cls);
		kv("deity", deity);
		gen_faction(fid);
		bool npc = P(97);
		kv("npc", npc);
		outputs();
		kv("ret", (int)A.GetFactionLevel(cid, 0, race, cls, deity, fid, npc ? &O : nullptr));
		end();
	}
	CASES(((void)0)) {
		begin("Client::UpdatePersonalFaction");
		pre = "";
		A.itembonuses.HeroicCHA = P(50) ? 0 : R(0, 500);
		A.m_pp.gm = P(5);
		int32 npc_value = R(-50, 50), cur = R(-3000, 3000), mn = R(-2000, 0), mx = R(0, 2000);
		kv("a.itembonuses.HeroicCHA", A.itembonuses.HeroicCHA);
		kv("a.gm", A.m_pp.gm);
		kv("npc_value", npc_value);
		kv("current_value", cur);
		kv("min", mn);
		kv("max", mx);
		outputs();
		g_faction_writes.clear();
		A.UpdatePersonalFaction(1, npc_value, 7, &cur, 0, mn, mx);
		kv("current_value", cur);
		kv("written", !g_faction_writes.empty());
		end();
	}
	CASES(((void)0)) {
		begin("Client::GetModCharacterFactionLevel");
		WANT("class_");
		gen_mob(A, "a.");
		pre = "";
		A.char_faction = R(-2000, 2000);
		A.faction_bonus = P(70) ? 0 : R(-200, 200);
		A.item_faction_bonus = P(70) ? 0 : R(-200, 200);
		A.deity = R(0, 16);
		A.faction_race = R(0, 16);
		kv("a.char_faction", A.char_faction);
		kv("a.faction_bonus", A.faction_bonus);
		kv("a.item_faction_bonus", A.item_faction_bonus);
		kv("a.deity", A.deity);
		kv("a.faction_race", A.faction_race);
		int fid = P(90) ? R(1, 5000) : 0;
		kv("faction_id", fid);
		gen_faction(fid);
		outputs();
		kv("ret", A.GetModCharacterFactionLevel(fid));
		end();
	}
}

// base_data rows for the client's level, one per class (recorded as bd<class>.*)
static void gen_base_data(Client &c)
{
	zone->m_base_data.clear();
	for (int k = 1; k <= 16; ++k) {
		if (!P(80))
			continue;
		BaseDataRepository::BaseData b{};
		b.level = P(95) ? c.level : (uint8)R(1, 100);
		b.class_ = k;
		b.hp = R(0, 30000) / 4.0;
		b.mana = R(0, 20000) / 4.0;
		b.end = R(0, 20000) / 4.0;
		b.hp_fac = R(0, 200) / 8.0;
		b.mana_fac = R(0, 200) / 8.0;
		b.end_fac = R(0, 200) / 8.0;
		zone->m_base_data.push_back(b);
		std::string p = "bd" + std::to_string(k) + ".";
		kv(p + "level", b.level);
		kv(p + "hp", b.hp);
		kv(p + "mana", b.mana);
		kv(p + "end", b.end);
		kv(p + "hp_fac", b.hp_fac);
		kv(p + "mana_fac", b.mana_fac);
		kv(p + "end_fac", b.end_fac);
	}
}

static void gen_stat_client(Client &c)
{
	pre = "a.";
	c.client_version = P(80) ? EQ::versions::ClientVersion::RoF2 : EQ::versions::ClientVersion::Titanium;
	kv("a.client_version", (int)c.client_version);
	for (auto f : {&PpStruct::STR, &PpStruct::STA, &PpStruct::DEX, &PpStruct::AGI, &PpStruct::INT, &PpStruct::WIS, &PpStruct::CHA})
		c.m_pp.*f = 0;
	put("pp.STR", c.m_pp.STR, (uint32)R(1, 400));
	put("pp.STA", c.m_pp.STA, (uint32)R(1, 400));
	put("pp.DEX", c.m_pp.DEX, (uint32)R(1, 400));
	put("pp.AGI", c.m_pp.AGI, (uint32)R(1, 400));
	put("pp.INT", c.m_pp.INT, (uint32)R(1, 400));
	put("pp.WIS", c.m_pp.WIS, (uint32)R(1, 400));
	put("pp.CHA", c.m_pp.CHA, (uint32)R(1, 400));
	c.group_lead_hp = c.group_lead_mana = 0;
	put("group_lead_hp", c.group_lead_hp, P(80) ? 0 : R(0, 300));
	put("group_lead_mana", c.group_lead_mana, P(80) ? 0 : R(0, 300));
	c.max_hp = c.current_hp = c.max_mana = c.current_mana = c.max_end = c.current_endurance = 0;
	put("max_hp", c.max_hp, (int64)(P(10) ? 0 : R(1, 100000)));
	put("current_hp", c.current_hp, (int64)R(-100, 120000));
	put("current_mana", c.current_mana, (int64)R(0, 60000));
	put("current_endurance", c.current_endurance, (int64)R(0, 60000));
	// cap/pool bonuses
	for (StatBonuses *b : {&c.itembonuses, &c.spellbonuses, &c.aabonuses}) {
		std::string n = b == &c.itembonuses ? "itembonuses." : b == &c.spellbonuses ? "spellbonuses." : "aabonuses.";
		auto pv = [&](const char *f, auto &v, int lo, int hi) {
			v = 0;
			if (P(40)) {
				v = R(lo, hi);
				kv(pre + n + f, (long long)v);
			}
		};
		pv("STRCapMod", b->STRCapMod, -20, 100);
		pv("STACapMod", b->STACapMod, -20, 100);
		pv("DEXCapMod", b->DEXCapMod, -20, 100);
		pv("AGICapMod", b->AGICapMod, -20, 100);
		pv("INTCapMod", b->INTCapMod, -20, 100);
		pv("WISCapMod", b->WISCapMod, -20, 100);
		pv("CHACapMod", b->CHACapMod, -20, 100);
		pv("STR", b->STR, -50, 300);
		pv("STA", b->STA, -50, 300);
		pv("DEX", b->DEX, -50, 300);
		pv("AGI", b->AGI, -50, 300);
		pv("INT", b->INT, -50, 300);
		pv("WIS", b->WIS, -50, 300);
		pv("CHA", b->CHA, -50, 300);
		pv("HP", b->HP, -500, 40000);
		pv("Mana", b->Mana, -500, 30000);
		pv("Endurance", b->Endurance, -500, 30000);
		pv("PercentMaxHPChange", b->PercentMaxHPChange, -2000, 5000);
		pv("FlatMaxHPChange", b->FlatMaxHPChange, -500, 5000);
		pv("heroic_max_hp", b->heroic_max_hp, 0, 5000);
		pv("heroic_max_mana", b->heroic_max_mana, 0, 5000);
		pv("heroic_max_end", b->heroic_max_end, 0, 5000);
		for (int k = 0; k < 2; ++k) {
			pv(k ? "HPPercCap[1]" : "HPPercCap[0]", b->HPPercCap[k], 0, k ? 50000 : 100);
			pv(k ? "ManaPercCap[1]" : "ManaPercCap[0]", b->ManaPercCap[k], 0, k ? 50000 : 100);
			pv(k ? "EndPercCap[1]" : "EndPercCap[0]", b->EndPercCap[k], 0, k ? 50000 : 100);
		}
	}
	pre = "";
}

static void stats_cases()
{
	CASES((RI(Character, StatCap, 0, 400), RB(Custom, MulticlassingEnabled), RB(Character, SoDClientUseSoDHPManaEnd))) {
		begin("Client::stats");
		WANT("class_", "pp_classes", "is_client", "level", "intoxication", "weight", "STA", "STR", "DEX", "AGI", "INT", "WIS");
		gen_mob(A, "a.");
		gen_stat_client(A);
		gen_base_data(A);
		outputs();
		Client &c = A;
		kv("max_stat", c.GetMaxStat());
		kv("max_resist", c.GetMaxResist());
		kv("level_factor", c.GetClassLevelFactor());
		kv("max_hp", c.CalcMaxHP());
		kv("current_hp", c.current_hp);
		kv("max_mana", c.CalcMaxMana());
		kv("current_mana", c.current_mana);
		c.CalcMaxEndurance();
		kv("max_end", c.max_end);
		kv("current_endurance", c.current_endurance);
		kv("STR", c.CalcSTR());
		kv("STA", c.CalcSTA());
		kv("AGI", c.CalcAGI());
		kv("DEX", c.CalcDEX());
		kv("INT", c.CalcINT());
		kv("WIS", c.CalcWIS());
		kv("CHA", c.CalcCHA());
		end();
	}
}

int main(int argc, char **argv)
{
	std::string dir = argc > 1 ? argv[1] : ".";
	out = fopen((dir + "/rule_defaults.txt").c_str(), "w");
	{
		const Rules def;
#define RULE_INT(cat, rule, v, n) fprintf(out, "%s:%s=%d\n", #cat, #rule, def.rule);
#define RULE_REAL(cat, rule, v, n) fprintf(out, "%s:%s=%s\n", #cat, #rule, fbits(def.rule).c_str());
#define RULE_BOOL(cat, rule, v, n) fprintf(out, "%s:%s=%d\n", #cat, #rule, (int)def.rule);
#include "common/ruletypes.h"
	}
	fclose(out);
	out = fopen((dir + "/combat.txt").c_str(), "w");
	combat();
	fclose(out);
	out = fopen((dir + "/spells.txt").c_str(), "w");
	spell_cases();
	fclose(out);
	out = fopen((dir + "/exp.txt").c_str(), "w");
	exp_cases();
	fclose(out);
	out = fopen((dir + "/faction.txt").c_str(), "w");
	faction_cases();
	fclose(out);
	out = fopen((dir + "/stats.txt").c_str(), "w");
	stats_cases();
	fclose(out);
	return 0;
}
