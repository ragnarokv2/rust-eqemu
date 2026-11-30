// Spawn group oracle: the real zone/spawngroup.cpp (SpawnGroup::GetNPCType, the two loads) with
// EntityList::LimitCheckType/LimitCheckGroup (entity.cpp) and EQTime::IsInbetweenTime
// (eqtime.cpp) extracted by build.sh, on shims for the zone, the database and the RNG.
// Writes one vector per line on stdout. GPL-3.0-or-later (part of rust-eqemu).
#include "zone/zone.h"
#include "zone/entity.h"
#include "zone/zonedb.h"
#include <cstdio>

EntityList entity_list;
static Zone g_zone;
Zone *zone = &g_zone;
ZoneDatabase content_db;

#include "extract_sg.inc"
#include "zone/spawngroup.cpp"

static uint32_t lcg = 12345;
static uint32_t rnd(uint32_t n) { lcg = lcg * 1103515245u + 12345u; return ((lcg >> 8) % n); }

int main() {
	// GetNPCType: random groups, limits, hours, filters and rolls
	for (int c = 0; c < 4000; ++c) {
		int gid = 1 + rnd(4);
		int glimit = rnd(4) == 0 ? (int)rnd(3) : 0;
		char name[] = "g";
		SpawnGroup g(gid, name, glimit, 0, 0, 0, 0, 0, 0, 0, 0, 0, false);
		int ne = rnd(6);
		std::printf("GNT %d %d", gid, glimit);
		uint16 filter = rnd(3) == 0 ? (uint16)rnd(3) : 1;
		zone->zone_time.hour = rnd(25);
		std::printf(" %u %d %d", filter, zone->zone_time.hour, ne);
		for (int i = 0; i < ne; ++i) {
			uint32 npc = 100 + rnd(5);
			int chance = rnd(5) == 0 ? 0 : (int)rnd(101);
			uint16 f = rnd(4) == 0 ? (uint16)rnd(3) : 1;
			uint8 lim = rnd(3) == 0 ? (uint8)rnd(3) : 0;
			uint8 mn = rnd(3) == 0 ? (uint8)rnd(27) : 0;
			uint8 mx = rnd(3) == 0 ? (uint8)rnd(27) : 0;
			std::printf(" %u %d %u %u %u %u", npc, chance, f, lim, mn, mx);
			auto e = std::make_unique<SpawnEntry>(npc, chance, f, lim, mn, mx);
			g.AddSpawnEntry(e);
		}
		entity_list.npc_limit_list.clear();
		int nl = rnd(4);
		std::printf(" %d", nl);
		for (int i = 0; i < nl; ++i) {
			uint16 eid = 1 + i;
			SpawnLimitRecord r{(uint32)(1 + rnd(4)), (uint32)(100 + rnd(5))};
			entity_list.npc_limit_list[eid] = r;
			std::printf(" %u %u %u", eid, r.spawngroup_id, r.npc_type);
		}
		zone->random.v.clear();
		zone->random.calls.clear();
		int nr = 1;
		double roll = (double)(int)rnd(400) - 50;
		zone->random.v.push_back(roll);
		std::printf(" %d %d", nr, (int)roll);
		uint32 r = g.GetNPCType(filter);
		std::printf(" = %u %zu", r, zone->random.calls.size() / 3);
		for (size_t i = 0; i < zone->random.calls.size(); ++i) std::printf(" %d", (int)zone->random.calls[i]);
		std::printf("\n");
	}
	// the load queries and the rows they parse
	const char *zones[] = {"felwitheb", "qeynos2"};
	for (int z = 0; z < 2; ++z) {
		for (uint16 v = 0; v < 2; ++v) {
			SpawnGroupList list;
			content_db.queries.clear();
			content_db.answers.clear();
			ShimRows a, b;
			a.add({"5", "grp", "2", "10.5", "1", "-1", "2", "-2", "45000", "1", "100", "15000", "1"});
			a.add({"6", "two", "0", "0", "0", "0", "0", "0", "0", "3", "7", "0", "0"});
			b.add({"5", "77", "100", "0", nullptr, "0", "0"});
			b.add({"6", "78", "40", "2", "3", "4", "9"});
			b.add({"9", "79", "100", "0", "0", "0", "0"});
			content_db.answers = {a, b};
			content_db.LoadSpawnGroups(zones[z], v, &list);
			std::printf("SQL %s %u\t%s\t%s\n", zones[z], v, content_db.queries[0].c_str(), content_db.queries[1].c_str());
			entity_list.npc_limit_list.clear();
			for (int id : {5, 6}) {
				auto g = list.GetSpawnGroup(id);
				std::printf("ROW %d %d %.9g %.9g %.9g %.9g %.9g %d %d %u %d %d\n", g->id, (int)g->wp_spawns, g->roamdist,
					g->roambox[0], g->roambox[1], g->roambox[2], g->roambox[3], g->delay, g->despawn, g->despawn_timer,
					g->min_delay, (int)g->GetNPCType(1));
			}
		}
	}
	content_db.queries.clear();
	SpawnGroupList list;
	content_db.LoadSpawnGroupsByID(1234, &list);
	std::printf("SQLID 1234\t%s\t%s\n", content_db.queries[0].c_str(), content_db.queries[1].c_str());
	return 0;
}
