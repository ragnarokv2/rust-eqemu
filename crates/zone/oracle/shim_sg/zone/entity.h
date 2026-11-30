// oracle shim: EntityList's spawn limit records (the real LimitCheck* bodies, from entity.cpp).
#pragma once
#include "common/types.h"
#include <map>
struct SpawnLimitRecord { uint32 spawngroup_id; uint32 npc_type; };
class EntityList {
public:
	std::map<uint16, SpawnLimitRecord> npc_limit_list;
	bool LimitCheckType(uint32 npc_type, int count);
	bool LimitCheckGroup(uint32 spawngroup_id, int count);
};
