// SPDX-License-Identifier: GPL-3.0-or-later
// Link stubs for the item oracle: only what the upstream item/inventory sources reference but never need for the
// logic under test (rules storage, logging, database). Anything a test path could really reach aborts loudly.
#include "common/rulesys.h"
#include "common/eqemu_logsys.h"
#include "common/shareddb.h"

#include <cstdio>
#include <cstdlib>

[[noreturn]] static void unreachable(const char *what)
{
	std::fprintf(stderr, "oracle stub reached: %s\n", what);
	std::abort();
}

// ---- RuleManager: upstream ruletypes.h defaults, plus the four rules a scenario sets with `reset`.
static int s_int[] = {
#define RULE_INT(cat, rule, def, notes) def,
#include "common/ruletypes.h"
	0};
static float s_real[] = {
#define RULE_REAL(cat, rule, def, notes) float(def),
#include "common/ruletypes.h"
	0};
static bool s_bool[] = {
#define RULE_BOOL(cat, rule, def, notes) def,
#include "common/ruletypes.h"
	false};
static const char *s_string[] = {
#define RULE_STRING(cat, rule, def, notes) def,
#include "common/ruletypes.h"
	""};

void oracle_set_rules(int expansion_settings, bool client_based, int fv_nodrop, bool aug_invisible)
{
	s_int[RuleManager::Int__ExpansionSettings]                 = expansion_settings;
	s_bool[RuleManager::Bool__UseClientBasedExpansionSettings] = client_based;
	s_int[RuleManager::Int__FVNoDropFlag]                      = fv_nodrop;
	s_bool[RuleManager::Bool__AugmentItemAllowInvisibleAugments] = aug_invisible;
}

RuleManager::RuleManager() {}
int RuleManager::GetIntRule(IntType t) const { return s_int[t]; }
float RuleManager::GetRealRule(RealType t) const { return s_real[t]; }
bool RuleManager::GetBoolRule(BoolType t) const { return s_bool[t]; }
std::string RuleManager::GetStringRule(StringType t) const { return s_string[t]; }

// ---- Logging: disabled (LogError & co. check IsLogEnabled first).
EQEmuLogSys::EQEmuLogSys() {}
EQEmuLogSys::~EQEmuLogSys() {}
bool EQEmuLogSys::IsLogEnabled(const Logs::DebugLevel &, const uint16 &) { return false; }
void EQEmuLogSys::Out(Logs::DebugLevel, uint16, const char *, const char *, int, const char *, ...) {}

// ---- Database: only reachable through repository/SharedDatabase code paths the oracle never calls.
MySQLRequestRow::MySQLRequestRow(const MySQLRequestRow &) { unreachable("MySQLRequestRow copy"); }
char *MySQLRequestRow::operator[](int) { unreachable("MySQLRequestRow[]"); }
MySQLRequestResult::~MySQLRequestResult() {}
MySQLRequestResult DBcore::QueryDatabase(const std::string &, bool) { unreachable("DBcore::QueryDatabase"); }
EQ::ItemInstance *SharedDatabase::CreateItem(uint32, int16, uint32, uint32, uint32, uint32, uint32, uint32, bool,
	const std::string &, uint32, uint32, uint32) { unreachable("SharedDatabase::CreateItem"); }
const EQ::ItemData *SharedDatabase::GetItem(uint32) const { unreachable("SharedDatabase::GetItem"); }
