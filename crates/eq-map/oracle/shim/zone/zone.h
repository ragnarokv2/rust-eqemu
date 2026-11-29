#pragma once
#include "../shim_runtime.h"
// zone->newzone_data.underworld / max_z and zone->random, as Map and PathfinderNavmesh use them.
struct ShimNewZone { float underworld = 0.0f; float max_z = 0.0f; };
struct ShimRandom {
	uint64_t state = 0;
	// splitmix64 -> [low, high); the Rust tests replay the same sequence.
	double Real(double low, double high) {
		uint64_t z = (state += 0x9E3779B97F4A7C15ull);
		z = (z ^ (z >> 30)) * 0xBF58476D1CE4E5B9ull;
		z = (z ^ (z >> 27)) * 0x94D049BB133111EBull;
		z = z ^ (z >> 31);
		return low + (double)(z >> 11) * (1.0 / 9007199254740992.0) * (high - low);
	}
};
class Zone { public: ShimNewZone newzone_data; ShimRandom random; };
extern Zone *zone;
