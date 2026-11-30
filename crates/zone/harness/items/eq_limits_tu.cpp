// SPDX-License-Identifier: GPL-3.0-or-later
// Compiles upstream common/eq_limits.cpp unchanged and adds a reset for its file-static lookup caches, so every
// scenario builds its dynamic lookups from its own rule values, exactly like a fresh zone process.
#include "common/eq_limits.cpp"

void oracle_reset_dynamic_lookups()
{
	global_dictionary_init = constants_dictionary_init = inventory_dictionary_init = false;
	behavior_dictionary_init = spells_dictionary_init = false;
	for (auto &p : constants_dynamic_nongm_lookup_entries) p.reset();
	for (auto &p : constants_dynamic_gm_lookup_entries) p.reset();
	for (auto &p : inventory_dynamic_nongm_lookup_entries) p.reset();
	for (auto &p : inventory_dynamic_gm_lookup_entries) p.reset();
	for (auto &p : behavior_dynamic_nongm_lookup_entries) p.reset();
	for (auto &p : behavior_dynamic_gm_lookup_entries) p.reset();
	for (auto &p : spells_dynamic_nongm_lookup_entries) p.reset();
	for (auto &p : spells_dynamic_gm_lookup_entries) p.reset();
	EQ::InitializeDynamicLookups();
}
