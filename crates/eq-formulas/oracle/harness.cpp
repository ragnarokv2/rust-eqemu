// Oracle: runs the C++ formula functions (copied verbatim into extracted.inc) on generated inputs and
// writes one vector file per area. Line format (tests/oracle.rs reads it):
//   R <rule>=<v> ...                    rules for the following cases (unlisted rules: defaults)
//   C <function> <input>=<v> ... ; <output>=<v> ... ; <rng draws>
// Inputs are prefixed a. (this) and o. (the other mob); call arguments have no prefix. Floats are
// written as f<hex bits> (float) or d<hex bits> (double). An rng draw is "I lo hi result" (Int) or
// "R lo hi result" (Real, hex bits).
#include "standin.h"

Rules g_rules;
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
#define RB(cat, name) rr.b(#cat ":" #name, g_rules.cat##_##name)
#define RI(cat, name, lo, hi) rr.i(#cat ":" #name, g_rules.cat##_##name, lo, hi)
#define RF(cat, name, lo, hi) rr.f(#cat ":" #name, g_rules.cat##_##name, lo, hi)

// ---- mob inputs: set a field and record it when non-zero
static std::string pre;
// the inputs a function reads; everything else stays zero so the vectors stay small
static std::vector<std::string> want_list;
static bool want(const std::string &key)
{
	if (want_list.empty())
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
#define SA(field, idx, v) put(std::string(#field "[") + std::to_string(idx) + "]", m.field[idx], (std::remove_reference_t<decltype(m.field[0])>)(v))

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
	CASESN(1500, (RI(Combat, ArcheryCritDifficulty, 100, 6000), RI(Combat, ThrowingCritDifficulty, 100, 6000),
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

int main(int argc, char **argv)
{
	std::string dir = argc > 1 ? argv[1] : ".";
	out = fopen((dir + "/rule_defaults.txt").c_str(), "w");
	{
		const Rules def;
#define RULE_INT(cat, rule, v, n) fprintf(out, "%s:%s=%d\n", #cat, #rule, def.cat##_##rule);
#define RULE_REAL(cat, rule, v, n) fprintf(out, "%s:%s=%s\n", #cat, #rule, fbits(def.cat##_##rule).c_str());
#define RULE_BOOL(cat, rule, v, n) fprintf(out, "%s:%s=%d\n", #cat, #rule, (int)def.cat##_##rule);
#include "common/ruletypes.h"
	}
	fclose(out);
	out = fopen((dir + "/combat.txt").c_str(), "w");
	combat();
	fclose(out);
	return 0;
}
