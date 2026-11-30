// Waypoint / spawn timer / name / EQ time oracle: functions extracted verbatim by build.sh from
// waypoints.cpp (AI_SetRoambox, UpdateWaypoint, CalculateNewWaypoint, GetClosestWaypoint(s),
// SetWaypointPause, AssignWaypoints), entity.cpp (MakeNameUnique, RemoveNumbers),
// eqtime.cpp (IsTimeBefore, AddMinutes) and spawn2.cpp (Spawn2::Spawn2, resetTimer,
// despawnTimer), compiled on the stand-in classes below. One vector per line on stdout.
// GPL-3.0-or-later (part of rust-eqemu).
#include "common/types.h"
#include "zone/position.h"
#include "glm/vec3.hpp"
#include "glm/vec4.hpp"
#include <algorithm>
#include <cmath>
#include <cstdio>
#include <cstdlib>
#include <cstring>
#include <deque>
#include <list>
#include <map>
#include <memory>
#include <string>
#include <vector>

#define strncasecmp _strnicmp
#define _WINDOWS 1
#define LogPathing(...) do {} while (0)
#define LogAIDetail(...) do {} while (0)
#define LogSpawns(...) do {} while (0)
#define LogError(...) do {} while (0)

// common/timer.h as far as these functions use it (current_time is the oracle's clock)
static uint32 current_time = 100000;
class Timer {
public:
	uint32 timer_time = 0, start_time = 0, set_at_trigger = 0;
	bool enabled = false;
	Timer(uint32 t = 0) { timer_time = t; start_time = current_time; set_at_trigger = t; enabled = t != 0; }
	void Start(uint32 t = 0, bool change = true) {
		start_time = current_time;
		enabled = true;
		if (t != 0) { timer_time = t; if (change) set_at_trigger = t; }
	}
	void Disable() { enabled = false; }
	bool Enabled() { return enabled; }
	void Trigger() { enabled = true; timer_time = set_at_trigger; start_time = current_time - timer_time - 1; }
	uint32 GetRemainingTime() { return enabled ? timer_time : 0xFFFFFFFF; }
};

struct ScriptedRandom {
	std::deque<double> v;
	std::vector<int> calls;
	int Int(int low, int high) {
		if (low > high) std::swap(low, high);
		int r = low;
		if (!v.empty()) {
			r = (int)v.front();
			v.pop_front();
			if (r < low) r = low;
			if (r > high) r = high;
		}
		calls.push_back(low);
		calls.push_back(high);
		calls.push_back(r);
		return r;
	}
	int Roll0(int max) { if (max - 1 > 0) return Int(0, max - 1); return 0; }
};

struct wplist { int index; float x; float y; float z; int pause; float heading; bool centerpoint; };
struct Grid { int id; int zoneid; int type; int type2; };
struct GridEntries { int gridid; int zoneid; int number; float x; float y; float z; float heading; int pause; int centerpoint; };
namespace GridRepository {
	inline Grid GetGrid(const std::vector<Grid> &grids, int grid_id) {
		for (auto &g : grids) if (g.id == grid_id) return g;
		return Grid{0, 0, 0, 0};
	}
}
struct Zone {
	ScriptedRandom random;
	std::vector<Grid> zone_grids;
	std::vector<GridEntries> zone_grid_entries;
};
static Zone g_zone;
static Zone *zone = &g_zone;
enum { GridCircular, GridRandom10, GridRandom, GridPatrol, GridOneWayRepop, GridRand5LoS, GridOneWayDepop,
	GridCenterPoint, GridRandomCenterPoint, GridRandomPath };
struct Roambox { float max_x, max_y, min_x, min_y, distance, dest_x, dest_y, dest_z; uint32 delay, min_delay; };

// the NPC members the extracted functions touch
class NPC {
public:
	int cur_wp = 0, max_wp = 0, save_wp = 0, cur_wp_pause = 0, patrol = 0, wandertype = 0, pausetype = 0, grid = 0;
	bool roamer = false;
	std::vector<wplist> Waypoints;
	glm::vec4 m_CurrentWayPoint{};
	glm::vec4 m_Position{};
	std::unique_ptr<Timer> AI_walking_timer = std::make_unique<Timer>(0);
	Roambox m_roambox{};
	const glm::vec4 &GetPosition() const { return m_Position; }
	float GetX() const { return m_Position.x; }
	float GetY() const { return m_Position.y; }
	float GetSize() const { return 6.0f; }
	// stand-in line of sight: a pure function of the target x, mirrored by the Rust test
	bool CheckLosFN(float x, float, float, float) { return ((int)floorf(x)) % 3 != 0; }
	void SetGrid(int g) { grid = g; }
	NPC *CastToNPC() { return this; }
	const char *GetCleanName() { return "npc"; }
	bool IsNPC() { return true; }
	void AI_SetRoambox(float, float, uint32, uint32);
	void AI_SetRoambox(float, float, float, float, float, uint32, uint32);
	void UpdateWaypoint(int);
	void CalculateNewWaypoint();
	int GetClosestWaypoint(const glm::vec3 &);
	void GetClosestWaypoints(std::list<wplist> &, int, const glm::vec3 &);
	void SetWaypointPause();
	void AssignWaypoints(int32, int);
};

// entity.cpp's name helpers: the mob list is a set of names
struct ShimMob {
	std::string n;
	bool IsMob() { return true; }
	ShimMob *CastToMob() { return this; }
	const char *GetName() { return n.c_str(); }
};
// common/seperator.h IsNumber (verbatim)
namespace Seperator {
	static bool IsNumber(const char *check) {
		bool SeenDec = false;
		int len = (int)strlen(check);
		if (len == 0) return false;
		for (int i = 0; i < len; i++) {
			if (check[i] < '0' || check[i] > '9') {
				if (check[i] == '.' && !SeenDec) SeenDec = true;
				else if (i == 0 && (check[i] == '-' || check[i] == '+') && check[i + 1] != 0) {}
				else return false;
			}
		}
		return true;
	}
}
// common/strings.cpp IsNumber and ToInt (extracted by build.sh)
namespace Strings {
	bool IsNumber(const std::string &s);
	int ToInt(const std::string &s, int fallback = 0);
}
inline void strn0cpy(char *d, const char *s, size_t n) {
	size_t i = 0;
	for (; i + 1 < n && s[i]; ++i) d[i] = s[i];
	d[i] = 0;
}
class EntityList {
public:
	std::map<uint16, ShimMob *> mob_list;
	char *MakeNameUnique(char *name);
	static char *RemoveNumbers(char *name);
};

struct TimeOfDay_Struct { uint8 hour; uint8 minute; uint8 day; uint8 month; uint32 year; };
class EQTime {
public:
	static bool IsTimeBefore(TimeOfDay_Struct *base, TimeOfDay_Struct *test);
	static void AddMinutes(uint32 minutes, TimeOfDay_Struct *to);
};

// spawn2.cpp's Spawn2 timer functions (the class reduced to what they touch)
typedef int EmuAppearance;
class Spawn2 {
public:
	Spawn2(uint32 spawn2_id, uint32 spawngroup_id, float x, float y, float z, float heading, uint32 respawn,
		   uint32 variance, uint32 timeleft = 0, uint32 grid = 0, bool in_path_when_zone_idle = false,
		   uint16 cond_id = 0, int16 min_value = 0, bool in_enabled = true, EmuAppearance anim = 0);
	uint32 resetTimer();
	uint32 despawnTimer(uint32 despawn_timer);
	Timer timer;
	uint32 killcount;
	uint32 spawn2_id, m_respawn_time, spawngroup_id_, currentnpcid, variance_, grid_;
	float x, y, z, heading;
	bool path_when_zone_idle, enabled;
	uint16 condition_id;
	int16 condition_min_value;
	EmuAppearance anim;
	void *npcthis;
};

#include "extract_wp.inc"

static uint32_t lcg = 4242;
static uint32_t rnd(uint32_t n) { lcg = lcg * 1103515245u + 12345u; return ((lcg >> 8) % n); }
static float q(int range) { return (float)((int)rnd(range * 8) - range * 4) / 4.0f; }

static void print_calls() {
	std::printf(" %zu", zone->random.calls.size() / 3);
	for (int c : zone->random.calls) std::printf(" %d", c);
}

static void script(int n, int hi) {
	zone->random.v.clear();
	zone->random.calls.clear();
	std::printf(" %d", n);
	for (int i = 0; i < n; ++i) {
		int v = (int)rnd(hi + 4) - 2;
		zone->random.v.push_back(v);
		std::printf(" %d", v);
	}
}

static void print_npc(NPC &n) {
	std::printf(" = %d %d %d %d %d %d %d %d %.9g %.9g %.9g %.9g %d %u", n.grid, (int)n.roamer, n.wandertype,
				n.pausetype, n.cur_wp, n.max_wp, n.patrol, n.cur_wp_pause, n.m_CurrentWayPoint.x, n.m_CurrentWayPoint.y,
				n.m_CurrentWayPoint.z, n.m_CurrentWayPoint.w, (int)n.AI_walking_timer->Enabled(),
				n.AI_walking_timer->timer_time);
	print_calls();
	std::printf("\n");
}

static void random_waypoints(NPC &n, int count) {
	n.Waypoints.clear();
	for (int i = 0; i < count; ++i) {
		wplist w{i, q(100), q(100), q(10), rnd(4) == 0 ? -1 : (int)rnd(30), (float)rnd(600) - 50, rnd(3) == 0};
		n.Waypoints.push_back(w);
	}
	n.max_wp = count;
}

static void print_waypoints(NPC &n) {
	std::printf(" %zu", n.Waypoints.size());
	for (auto &w : n.Waypoints)
		std::printf(" %.9g %.9g %.9g %d %.9g %d", w.x, w.y, w.z, w.pause, w.heading, (int)w.centerpoint);
}

// true when the C++ would loop forever or read outside Waypoints (not generated)
static bool unsafe_case(NPC &n) {
	int count = (int)n.Waypoints.size();
	bool in_range = n.cur_wp >= 0 && n.cur_wp < count;
	if (n.wandertype == GridRandomCenterPoint && !in_range) return true;
	if (n.wandertype == GridRandomPath && count > 0 && n.cur_wp == n.patrol) {
		if (!in_range) return true;
		int centers = 0, pool = 0;
		for (auto &w : n.Waypoints) {
			if (w.index != n.cur_wp && w.centerpoint) centers++;
			if (w.index != n.cur_wp && w.pause >= 0 && !w.centerpoint) pool++;
		}
		bool uses_centers = !n.Waypoints[n.cur_wp].centerpoint && centers > 0;
		if (!uses_centers && pool == 0) return true;
	}
	return false;
}

int main() {
	// CalculateNewWaypoint, every wander type
	for (int c = 0; c < 4000; ++c) {
		NPC n;
		n.wandertype = rnd(10);
		int count = rnd(14);
		random_waypoints(n, count);
		n.cur_wp = count ? (int)rnd(count) : 0;
		if (rnd(8) == 0) n.cur_wp = (int)rnd(3) - 2;
		n.patrol = rnd(2) == 0 ? n.cur_wp : (count ? (int)rnd(count) : 0);
		n.m_Position = glm::vec4(q(100), q(100), q(10), 0);
		std::printf("CNW %d %d %d %d %.9g %.9g %.9g", n.wandertype, n.cur_wp, n.max_wp, n.patrol, n.m_Position.x,
					n.m_Position.y, n.m_Position.z);
		print_waypoints(n);
		script(6, count + 2);
		if (unsafe_case(n)) {
			std::printf(" = skip\n");
			continue;
		}
		n.CalculateNewWaypoint();
		print_npc(n);
	}
	// SetWaypointPause
	for (int c = 0; c < 600; ++c) {
		NPC n;
		n.pausetype = rnd(4);
		n.cur_wp_pause = (int)rnd(60) - 5;
		std::printf("SWP %d %d", n.pausetype, n.cur_wp_pause);
		script(1, n.cur_wp_pause + 2);
		n.SetWaypointPause();
		print_npc(n);
	}
	// AssignWaypoints with the zone's grids
	for (int c = 0; c < 1500; ++c) {
		NPC n;
		zone->zone_grids.clear();
		zone->zone_grid_entries.clear();
		int ng = rnd(4);
		int grid_id = (int)rnd(6) - 1;
		int start_wp = rnd(4) == 0 ? (int)rnd(8) : 0;
		n.m_Position = glm::vec4(q(100), q(100), q(10), 0);
		std::printf("AWP %d %d %.9g %.9g %.9g %d", grid_id, start_wp, n.m_Position.x, n.m_Position.y, n.m_Position.z, ng);
		for (int g = 0; g < ng; ++g) {
			Grid gr{1 + (int)rnd(4), 1, (int)rnd(10), (int)rnd(3)};
			zone->zone_grids.push_back(gr);
			std::printf(" %d %d %d", gr.id, gr.type, gr.type2);
		}
		int ne = rnd(16);
		std::printf(" %d", ne);
		for (int e = 0; e < ne; ++e) {
			GridEntries ge{1 + (int)rnd(4), 1, e, q(100), q(100), q(10), (float)rnd(512), (int)rnd(20), (int)(rnd(3) == 0)};
			zone->zone_grid_entries.push_back(ge);
			std::printf(" %d %.9g %.9g %.9g %.9g %d %d", ge.gridid, ge.x, ge.y, ge.z, ge.heading, ge.pause, ge.centerpoint);
		}
		script(6, 12);
		Grid g = GridRepository::GetGrid(zone->zone_grids, grid_id);
		// start_wp past the list reads outside Waypoints in UpdateWaypoint's caller paths; the
		// random-path/center types can loop forever: not generated
		int count = 0;
		for (auto &e : zone->zone_grid_entries) if (e.gridid == grid_id) count++;
		if (g.id != 0 && (g.type == GridRandomPath || g.type == GridRandomCenterPoint || start_wp >= count)) {
			std::printf(" = skip\n");
			continue;
		}
		n.AssignWaypoints(grid_id, start_wp);
		print_npc(n);
	}
	// Spawn2 timers: the constructor (timeleft 0 / stored / disabled), resetTimer, despawnTimer
	for (int c = 0; c < 1500; ++c) {
		uint32 respawn = rnd(4) == 0 ? rnd(5) : rnd(4000);
		uint32 variance = rnd(3) == 0 ? 0 : rnd(rnd(4) == 0 ? 20000 : 600);
		uint32 timeleft = rnd(3) == 0 ? 0 : (rnd(5) == 0 ? 0xFFFFFFFF : rnd(900000));
		uint32 dt = rnd(5000);
		std::printf("S2T %u %u %u %u", respawn, variance, timeleft, dt);
		zone->random.v.clear();
		zone->random.calls.clear();
		std::printf(" 3");
		for (int i = 0; i < 3; ++i) {
			int64_t lo = (int64_t)(int)(respawn * 1000 - (variance * 1000) / 2);
			int v = (int)(lo + (int64_t)rnd(variance * 1000 + 3) - 1);
			zone->random.v.push_back(v);
			std::printf(" %d", v);
		}
		Spawn2 s(1, 2, 0, 0, 0, 0, respawn, variance, timeleft);
		uint32 r = s.resetTimer();
		uint32 d = s.despawnTimer(dt);
		std::printf(" = %d %u %u %u", (int)s.timer.Enabled(), s.timer.timer_time, r, d);
		print_calls();
		std::printf("\n");
	}
	// EntityList::RemoveNumbers then MakeNameUnique (what the NPC constructor does)
	const char *bases[] = {"a_rat", "Guard_Tistan", "orc_pawn", "x"};
	for (int c = 0; c < 800; ++c) {
		EntityList el;
		std::vector<ShimMob> mobs;
		const char *base = bases[rnd(4)];
		int nm = rnd(12);
		mobs.reserve(nm);
		for (int i = 0; i < nm; ++i) {
			char b[80];
			switch (rnd(6)) {
				case 0: snprintf(b, sizeof b, "%s%03d", base, (int)rnd(8)); break;
				case 1: snprintf(b, sizeof b, "%s%d", base, (int)rnd(299)); break;
				case 2: snprintf(b, sizeof b, "%s", base); break;
				case 3: snprintf(b, sizeof b, "A_RAT%03d", (int)rnd(5)); break;
				case 4: snprintf(b, sizeof b, "%s%d.5", base, (int)rnd(5)); break;
				default: snprintf(b, sizeof b, "other%d", (int)rnd(5)); break;
			}
			mobs.push_back(ShimMob{b});
		}
		std::printf("MNU %s %d", base, nm);
		for (int i = 0; i < nm; ++i) {
			el.mob_list[(uint16)(i + 1)] = &mobs[i];
			std::printf(" %s", mobs[i].n.c_str());
		}
		char name[64];
		snprintf(name, sizeof name, "%s%d", base, (int)rnd(3) * 7);
		std::printf(" %s", name);
		EntityList::RemoveNumbers(name);
		el.MakeNameUnique(name);
		std::printf(" = %s\n", name);
	}
	// EQTime::IsTimeBefore / AddMinutes
	for (int c = 0; c < 1500; ++c) {
		TimeOfDay_Struct a{(uint8)(1 + rnd(24)), (uint8)rnd(60), (uint8)(1 + rnd(28)), (uint8)(1 + rnd(12)), 3100 + rnd(3)};
		TimeOfDay_Struct b = a;
		switch (rnd(5)) {
			case 0: b.minute = rnd(60); break;
			case 1: b.hour = 1 + rnd(24); break;
			case 2: b.day = 1 + rnd(28); break;
			case 3: b.month = 1 + rnd(12); break;
			default: b.year = 3100 + rnd(3); break;
		}
		uint32 m = rnd(5) == 0 ? rnd(2000000) : rnd(3000);
		std::printf("EQT %u %u %u %u %u %u %u %u %u %u %u", a.hour, a.minute, a.day, a.month, a.year, b.hour, b.minute,
					b.day, b.month, b.year, m);
		int before = EQTime::IsTimeBefore(&a, &b);
		EQTime::AddMinutes(m, &a);
		std::printf(" = %d %u %u %u %u %u\n", before, a.hour, a.minute, a.day, a.month, a.year);
	}
	return 0;
}
