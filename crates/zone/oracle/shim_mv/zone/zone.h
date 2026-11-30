// oracle shim: the zone movement reads (no map, no water map: UpdatePath's simple branch).
#pragma once
#include "zone/map.h"
#include "zone/water_map.h"
#include "zone/pathfinder_interface.h"
#include <cstdint>
class Zone {
public:
	Map *zonemap = nullptr;
	WaterMap *watermap = nullptr;
	IPathfinder *pathing = nullptr;
	bool HasMap() { return zonemap != nullptr; }
	bool HasWaterMap() { return watermap != nullptr; }
};
namespace Timer { extern uint32_t now; inline uint32_t GetCurrentTime() { return now; } }
#define RuleB(c, n) shim_rule_b_##n
#define RuleR(c, n) shim_rule_r_##n
#define RuleI(c, n) shim_rule_i_##n
static const bool shim_rule_b_FixZWhenPathing = true;
static const bool shim_rule_b_MobPathingVisualDebug = false;
static const float shim_rule_r_ShortMovementUpdateRange = 130.0f;
static const float shim_rule_r_NavmeshStepSize = 100.0f;
static const int shim_rule_i_MobCloseScanDistance = 600;
#define LogPositionUpdate(...) do {} while (0)
#define LogDebug(...) do {} while (0)
