// oracle shim: the zone pieces spawngroup.cpp reads (a scripted random, the time of day).
#pragma once
#include "common/types.h"
#include "zone/spawngroup.h"
#include <deque>
#include <vector>
#include <cmath>
struct ScriptedRandom {
	std::deque<double> v;
	std::vector<double> calls; // lo, hi, result
	int Int(int low, int high) {
		if (low > high) std::swap(low, high);
		int r = low;
		if (!v.empty()) { r = (int)v.front(); v.pop_front(); if (r < low) r = low; if (r > high) r = high; }
		calls.push_back(low); calls.push_back(high); calls.push_back(r);
		return r;
	}
};
struct ShimTime {
	int hour = 0;
	bool IsInbetweenTime(uint8 min_time, uint8 max_time);
};
class Zone {
public:
	ScriptedRandom random;
	ShimTime zone_time;
	SpawnGroupList spawn_group_list;
	const char *GetShortName() { return "felwitheb"; }
	uint16 GetInstanceVersion() { return 0; }
};
struct TimeOfDay_Struct { uint8 hour; uint8 minute; uint8 day; uint8 month; uint32 year; };
