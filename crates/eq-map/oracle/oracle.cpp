// eq-map oracle: loads real zones with the PUBLIC EQEmu map / water / pathfinder sources
// (zone/map.cpp, raycast_mesh.cpp, water_map*.cpp, oriented_bounding_box.cpp,
// pathfinder_nav_mesh.cpp, pathfinder_null.cpp, position.cpp + recastnavigation Detour)
// and writes the answers to generated queries, one line per query. The Rust tests replay
// every line and require the same answer. Floats are written as their 32-bit pattern (hex).
//
// Usage: oracle <maps dir> <out dir> <zone>[@subdir] ...
// GPL-3.0-or-later (part of rust-eqemu). Built by build.sh; see there.

#include <memory>
#include <algorithm>
#include "zone/map.h"
#include "zone/raycast_mesh.h"
#include "zone/water_map.h"
#include "zone/pathfinder_nav_mesh.h"
#include "zone/pathfinder_null.h"
#include "zone/position.h"
#include "zone/zone.h"
#include "zone/client.h"

#include <cstdio>
#include <cstring>
#include <string>
#include <vector>
#include <sys/stat.h>

// ---- shim globals ----------------------------------------------------------------------
int shim_rule_FindBestZHeightAdjust = 1;  // ruletypes.h defaults
int shim_rule_MaxNavmeshNodes = 1024;
float shim_rule_NavmeshStepSize = 100.0f;
static PathManager g_paths;
PathManager *PathManager::Instance() { return &g_paths; }
static Zone g_zone;
Zone *zone = &g_zone;
EntityList entity_list;
const ZoneConfig *Config = nullptr;

// ---- mesh capture: map.cpp calls this, it records the mesh and builds the real one -------
RaycastMesh *createRaycastMesh_real(RmUint32, const RmReal *, RmUint32, const RmUint32 *, RmUint32, RmUint32, RmReal);
static struct {
	uint64_t hash;
	uint32_t vcount, tcount;
	float bmin[3], bmax[3];
} g_mesh;

static uint64_t fnv(uint64_t h, uint32_t v) {
	for (int i = 0; i < 4; ++i) {
		h ^= (v >> (i * 8)) & 0xff;
		h *= 0x100000001b3ull;
	}
	return h;
}

RaycastMesh *createRaycastMesh(RmUint32 vcount, const RmReal *vertices, RmUint32 tcount, const RmUint32 *indices,
							   RmUint32 maxDepth, RmUint32 minLeafSize, RmReal minAxisSize) {
	uint64_t h = 0xcbf29ce484222325ull;
	g_mesh.bmin[0] = g_mesh.bmin[1] = g_mesh.bmin[2] = 0;
	g_mesh.bmax[0] = g_mesh.bmax[1] = g_mesh.bmax[2] = 0;
	for (RmUint32 i = 0; i < vcount * 3; ++i) {
		uint32_t b;
		memcpy(&b, &vertices[i], 4);
		h = fnv(h, b);
		int a = i % 3;
		if (i < 3 || vertices[i] < g_mesh.bmin[a]) g_mesh.bmin[a] = i < 3 ? vertices[i] : vertices[i];
		if (i < 3 || vertices[i] > g_mesh.bmax[a]) g_mesh.bmax[a] = vertices[i];
	}
	for (RmUint32 i = 0; i < tcount * 3; ++i)
		h = fnv(h, indices[i]);
	g_mesh.hash = h;
	g_mesh.vcount = vcount;
	g_mesh.tcount = tcount;
	return createRaycastMesh_real(vcount, vertices, tcount, indices, maxDepth, minLeafSize, minAxisSize);
}

// ---- input generator (independent of zone->random) -----------------------------------
static uint64_t g_seed;
static double rnd() {
	uint64_t z = (g_seed += 0x9E3779B97F4A7C15ull);
	z = (z ^ (z >> 30)) * 0xBF58476D1CE4E5B9ull;
	z = (z ^ (z >> 27)) * 0x94D049BB133111EBull;
	z = z ^ (z >> 31);
	return (double)(z >> 11) * (1.0 / 9007199254740992.0);
}
static float rf(float lo, float hi) { return (float)(lo + (hi - lo) * rnd()); }
static int ri(int n) { return (int)(rnd() * n); }

static FILE *g_out;
static void H(float f) {
	uint32_t b;
	memcpy(&b, &f, 4);
	fprintf(g_out, " %08x", b);
}
static void HV(const glm::vec3 &v) { H(v.x); H(v.y); H(v.z); }
static void D(double d) {
	uint64_t b;
	memcpy(&b, &d, 8);
	fprintf(g_out, " %016llx", (unsigned long long)b);
}

static bool file_exists(const std::string &p) {
	struct stat st;
	return stat(p.c_str(), &st) == 0;
}

static const glm::vec3 SENT(1.5f, -2.25f, 3.125f);  // sentinel for untouched out-params

static void path_out(const IPathfinder::IPath &p) {
	fprintf(g_out, " %d", (int)p.size());
	for (auto &n : p) {
		fprintf(g_out, " %d", n.teleport ? 1 : 0);
		HV(n.pos);
	}
}

// ---- per zone --------------------------------------------------------------------------
static void run_zone(const std::string &maps_root, const std::string &spec, int zone_index) {
	std::string name = spec, sub;
	auto at = spec.find('@');
	if (at != std::string::npos) {
		name = spec.substr(0, at);
		sub = spec.substr(at + 1);
	}
	std::string dir = sub.empty() ? maps_root : maps_root + "/" + sub;
	g_paths.maps = dir;
	g_seed = 0x1234567ull;
	for (char c : spec) g_seed = g_seed * 131 + (unsigned char)c;
	zone->random.state = g_seed ^ 0x5555ull;

	memset(&g_mesh, 0, sizeof(g_mesh));
	Map map;
	bool loaded = map.Load(dir + "/base/" + name + ".map");
	glm::vec3 bmin(g_mesh.bmin[0], g_mesh.bmin[1], g_mesh.bmin[2]);
	glm::vec3 bmax(g_mesh.bmax[0], g_mesh.bmax[1], g_mesh.bmax[2]);
	float zr = bmax.z - bmin.z;
	float underworld = 0, maxz = 0;
	if (zone_index % 3 == 0) {
		underworld = bmin.z + zr * 0.3f;
		maxz = bmax.z - zr * 0.3f;
	} else if (zone_index % 3 == 1) {
		underworld = bmin.z + zr * 0.1f;
	}
	zone->newzone_data.underworld = underworld;
	zone->newzone_data.max_z = maxz;
	fprintf(g_out, "ZONE %s %s %d %016llx %u %u", name.c_str(), sub.empty() ? "-" : sub.c_str(), loaded ? 1 : 0,
			(unsigned long long)g_mesh.hash, g_mesh.vcount, g_mesh.tcount);
	HV(bmin); HV(bmax); H(underworld); H(maxz);
	fprintf(g_out, "\n");

	float dx = (bmax.x - bmin.x) * 0.05f, dy = (bmax.y - bmin.y) * 0.05f;
	auto rand_pt = [&]() { return glm::vec3(rf(bmin.x - dx, bmax.x + dx), rf(bmin.y - dy, bmax.y + dy), rf(bmin.z, bmax.z)); };
	// ground points as a mob would stand on them (FindBestZ from high up)
	std::vector<glm::vec3> ground;
	for (int i = 0; i < 4000 && ground.size() < 600; ++i) {
		glm::vec3 p(rf(bmin.x, bmax.x), rf(bmin.y, bmax.y), bmax.z + 10.0f);
		glm::vec3 hit;
		glm::vec3 s = p;
		float z = map.FindBestZ(s, &hit);
		if (z != BEST_Z_INVALID) ground.push_back(glm::vec3(p.x, p.y, z));
	}
	auto gpt = [&]() { return ground.empty() ? rand_pt() : ground[ri((int)ground.size())]; };
	auto near_pt = [&](const glm::vec3 &a, float r) {
		if (ground.empty()) return rand_pt();
		for (int k = 0; k < 20; ++k) {
			auto b = ground[ri((int)ground.size())];
			if (Distance(a, b) < r) return b;
		}
		return glm::vec3(a.x + rf(-r, r), a.y + rf(-r, r), a.z + rf(-10, 10));
	};

	if (loaded) {
		for (int i = 0; i < 400; ++i) {
			glm::vec3 s = i % 2 ? gpt() + glm::vec3(0, 0, rf(-5, 20)) : rand_pt();
			glm::vec3 in = s, r = SENT;
			float z = map.FindBestZ(s, &r);
			fprintf(g_out, "BZ"); HV(in); fprintf(g_out, " |"); H(z); HV(r); H(s.z); fprintf(g_out, "\n");
		}
		for (int i = 0; i < 300; ++i) {
			glm::vec3 s = i % 2 ? gpt() + glm::vec3(0, 0, rf(-5, 20)) : rand_pt();
			int kind = i % 3;
			glm::vec3 r = SENT;
			float z = kind == 0 ? map.FindClosestZ(s, &r) : kind == 1 ? map.FindCeiling(s, &r) : map.FindGround(s, &r);
			fprintf(g_out, "%s", kind == 0 ? "CZ" : kind == 1 ? "CE" : "GR"); HV(s); fprintf(g_out, " |"); H(z); HV(r); fprintf(g_out, "\n");
		}
		for (int i = 0; i < 500; ++i) {
			glm::vec3 a, b;
			if (i % 2) {
				a = gpt() + glm::vec3(0, 0, rf(2, 8));
				b = near_pt(a, 400) + glm::vec3(0, 0, rf(2, 8));
			} else {
				a = rand_pt();
				b = rand_pt();
			}
			if (i % 50 == 0) b = a;  // zero-length ray
			int kind = i % 3;
			if (kind == 0) {
				bool los = map.CheckLoS(a, b);
				fprintf(g_out, "LOS"); HV(a); HV(b); fprintf(g_out, " | %d\n", los ? 1 : 0);
			} else if (kind == 1) {
				glm::vec3 r = SENT;
				bool hit = map.LineIntersectsZone(a, b, 0.0f, &r);
				fprintf(g_out, "LI"); HV(a); HV(b); fprintf(g_out, " | %d", hit ? 1 : 0); HV(r); fprintf(g_out, "\n");
			} else {
				glm::vec3 n = SENT;
				float d = 7.75f;
				bool hit = map.DoCollisionCheck(a, b, n, d);
				fprintf(g_out, "CC"); HV(a); HV(b); fprintf(g_out, " | %d", hit ? 1 : 0); HV(n); H(d); fprintf(g_out, "\n");
			}
		}
		for (int i = 0; i < 60; ++i) {
			glm::vec3 a = gpt() + glm::vec3(0, 0, 5);
			glm::vec3 b = near_pt(a, 250) + glm::vec3(0, 0, 5);
			if (i % 20 == 0) b = a;
			if (i % 20 == 1) b = glm::vec3(a.x, a.y + 30, a.z);  // axis-aligned
			float step = (i % 3 == 0) ? 1.0f : (i % 3 == 1) ? 5.0f : 20.0f;
			glm::vec3 r = SENT;
			bool hit = map.LineIntersectsZoneNoZLeaps(a, b, step, &r);
			fprintf(g_out, "NZ"); HV(a); HV(b); H(step); fprintf(g_out, " | %d", hit ? 1 : 0); HV(r); fprintf(g_out, "\n");
		}
	}

	// water
	WaterMap *wm = WaterMap::LoadWaterMapfile(name);
	fprintf(g_out, "WATER %d\n", wm ? 1 : 0);
	if (wm) {
		// region-centred samples for V2 files (parsed here only to choose points)
		std::vector<glm::vec3> centres;
		std::vector<float> radii;
		FILE *f = fopen((dir + "/water/" + name + ".wtr").c_str(), "rb");
		if (f) {
			char magic[10];
			uint32_t ver = 0, cnt = 0;
			if (fread(magic, 10, 1, f) == 1 && fread(&ver, 4, 1, f) == 1 && ver == 2 && fread(&cnt, 4, 1, f) == 1) {
				for (uint32_t i = 0; i < cnt; ++i) {
					uint32_t t;
					float v[12];
					if (fread(&t, 4, 1, f) != 1 || fread(v, 4, 12, f) != 12) break;
					centres.push_back(glm::vec3(v[1], v[0], v[2]));  // stored y/x swapped
					float r = std::max(std::abs(v[9] * v[6]), std::max(std::abs(v[10] * v[7]), std::abs(v[11] * v[8])));
					radii.push_back(std::min(r * 1.5f + 1.0f, 2000.0f));
				}
			}
			fclose(f);
		}
		for (int i = 0; i < 800; ++i) {
			glm::vec3 p;
			int kind = i % 4;
			if (kind == 3 && !centres.empty()) {
				int k = ri((int)centres.size());
				float r = radii[k];
				p = centres[k] + glm::vec3(rf(-r, r), rf(-r, r), rf(-r, r));
			} else if (kind >= 1) {
				p = gpt() - glm::vec3(0, 0, rf(-5, 40));
			} else {
				p = rand_pt();
			}
			int t = (int)wm->ReturnRegionType(p);
			int mask = (wm->InWater(p) ? 1 : 0) | (wm->InVWater(p) ? 2 : 0) | (wm->InLava(p) ? 4 : 0) |
					   (wm->InLiquid(p) ? 8 : 0) | (wm->InPvP(p) ? 16 : 0) | (wm->InZoneLine(p) ? 32 : 0);
			fprintf(g_out, "WT"); HV(p); fprintf(g_out, " | %d %d\n", t, mask);
		}
		delete wm;
	}

	// navmesh
	std::string nav_path = dir + "/nav/" + name + ".nav";
	bool has_nav = file_exists(nav_path);
	fprintf(g_out, "NAV %d\n", has_nav ? 1 : 0);
	if (!has_nav) return;
	PathfinderNavmesh nav(nav_path);
	for (int i = 0; i < 400; ++i) {
		glm::vec3 a = gpt() + glm::vec3(0, 0, 2.0f);
		glm::vec3 b = (i % 2) ? near_pt(a, 300) + glm::vec3(0, 0, 2.0f) : gpt() + glm::vec3(0, 0, 2.0f);
		if (i % 40 == 0) b = a;
		if (i % 40 == 1) b = rand_pt();
		bool partial = false, stuck = false;
		int kind = i % 8;
		if (kind < 2) {
			int flags = kind == 0 ? PathingNotDisabled : (PathingNotDisabled ^ PathingWater ^ PathingLava);
			auto p = nav.FindRoute(a, b, partial, stuck, flags);
			fprintf(g_out, "RT %d", flags); HV(a); HV(b); fprintf(g_out, " | %d %d", partial ? 1 : 0, stuck ? 1 : 0);
			path_out(p);
			fprintf(g_out, "\n");
		} else {
			PathfinderOptions o;
			if (kind == 3) o.smooth_path = false;
			if (kind == 4) o.step_size = shim_rule_NavmeshStepSize;
			if (kind == 5) {
				for (int k = 0; k < 10; ++k) o.flag_cost[k] = rf(0.1f, 5.0f);
				o.offset = rf(0.0f, 6.0f);
				o.step_size = rf(3.0f, 60.0f);
			}
			if (kind == 6) {
				o.flags = PathingNotDisabled ^ PathingWater ^ PathingLava;
				o.step_size = 25.0f;
			}
			if (kind == 7) {
				o.flags = PathingAll;
				o.smooth_path = (i % 16) < 8;
			}
			auto p = nav.FindPath(a, b, partial, stuck, o);
			fprintf(g_out, "FP %d %d", o.flags, o.smooth_path ? 1 : 0); H(o.step_size); H(o.offset);
			for (int k = 0; k < 10; ++k) H(o.flag_cost[k]);
			HV(a); HV(b); fprintf(g_out, " | %d %d", partial ? 1 : 0, stuck ? 1 : 0);
			path_out(p);
			fprintf(g_out, "\n");
		}
	}
	for (int i = 0; i < 80; ++i) {
		glm::vec3 a = gpt() + glm::vec3(0, 0, 2.0f);
		if (i == 0) a = glm::vec3(0, 0, 5);
		int flags = (i % 4 == 3) ? (PathingNotDisabled ^ PathingWater) : PathingNotDisabled;
		glm::vec3 r = nav.GetRandomLocation(a, flags);
		fprintf(g_out, "RL %d", flags); HV(a); fprintf(g_out, " |"); HV(r); fprintf(g_out, "\n");
	}
}

// ---- position.cpp helpers --------------------------------------------------------------
static float pf() {
	switch (ri(6)) {
	case 0: return 0.0f;
	case 1: return (float)(ri(41) - 20);
	case 2: return rf(-1.0f, 1.0f);
	case 3: return rf(-512.0f, 512.0f);
	default: return rf(-5000.0f, 5000.0f);
	}
}
static glm::vec4 pv4() { return glm::vec4(pf(), pf(), pf(), rf(0, 512)); }

static void run_position() {
	g_seed = 42;
	for (int i = 0; i < 3000; ++i) {
		glm::vec4 a = pv4(), b = pv4(), c = pv4();
		if (i % 7 == 0) b = a;
		if (i % 11 == 0) b = a + glm::vec4(rf(-0.0002f, 0.0002f), rf(-0.0002f, 0.0002f), rf(-1, 1), 0);
		glm::vec3 a3(a), b3(b), c3(c);
		glm::vec2 a2(a), b2(b), c2(c);
		float h1 = rf(-600, 600), h2 = (i % 3 == 0) ? h1 + rf(-0.02f, 0.02f) : rf(-600, 600);
		float r = rf(0, 300), ht = rf(0, 100), ze = rf(0, 5);
		uint32_t off = (uint32_t)ri(400), rad = (uint32_t)ri(300), lim = (uint32_t)ri(300), area = (uint32_t)ri(100000);
		if (i % 13 == 0) rad = 70000;  // radius*radius overflows uint32
		fprintf(g_out, "PO");
		H(a.x); H(a.y); H(a.z); H(a.w); H(b.x); H(b.y); H(b.z); H(b.w); H(c.x); H(c.y); H(c.z); H(c.w);
		H(h1); H(h2); H(r); H(ht); H(ze); fprintf(g_out, " %u %u %u %u |", off, rad, lim, area);
		fprintf(g_out, " %d%d%d%d%d", IsWithinAxisAlignedBox(a3, b3, c3), IsWithinAxisAlignedBox(a2, b2, c2), IsOrigin(a3),
				IsOrigin(a), IsHeadingEqual(h1, h2));
		fprintf(g_out, "%d%d%d%d%d", IsPositionEqual(a2, b2), IsPositionEqual(a3, b3), IsPositionEqual(a, b),
				IsPositionEqualWithinCertainZ(a3, b3, ze), IsPositionEqualWithinCertainZ(a, b, ze));
		fprintf(g_out, "%d%d%d%d", IsPositionWithinSimpleCylinder(a3, b3, r, ht), IsPositionWithinSimpleCylinder(a, b, r, ht),
				IsWithinCircularArc(a, b, off, rad, lim), IsWithinSquare(a, area, b));
		H(DistanceSquared(a2, b2)); H(Distance(a2, b2)); H(DistanceSquared(a3, b3)); H(Distance(a3, b3));
		H(DistanceNoZ(a3, b3)); H(DistanceSquaredNoZ(a3, b3)); H(DistanceSquared(a, b)); H(Distance(a, b));
		H(DistanceNoZ(a, b)); H(DistanceSquaredNoZ(a, b)); H(GetReciprocalHeading(a)); H(GetReciprocalHeading(h1));
		H(CalculateHeadingAngleBetweenPositions(a.x, a.y, b.x, b.y));
		fprintf(g_out, " %s %s %s\n", to_string(a).c_str(), to_string(a3).c_str(), to_string(a2).c_str());
	}
}

int main(int argc, char **argv) {
	if (argc < 3) {
		fprintf(stderr, "usage: oracle <maps dir> <out dir> <zone>[@subdir] ...\n");
		return 1;
	}
	std::string maps = argv[1], out = argv[2];
	g_paths.server = maps + "/..";
	g_out = fopen((out + "/position.txt").c_str(), "w");
	run_position();
	fclose(g_out);
	for (int i = 3; i < argc; ++i) {
		std::string spec = argv[i];
		std::string fname = spec;
		for (auto &c : fname) if (c == '@') c = '_';
		g_out = fopen((out + "/" + fname + ".txt").c_str(), "w");
		run_zone(maps, spec, i - 3);
		fclose(g_out);
		fprintf(stderr, "%s done\n", spec.c_str());
	}
	return 0;
}
