// oracle shim: the movement vectors run without a map (zone->zonemap is null).
#pragma once
#include "glm/vec3.hpp"
#define BEST_Z_INVALID -99999
class Map {
public:
	float FindBestZ(glm::vec3 &start, glm::vec3 *result) const { return BEST_Z_INVALID; }
	bool CheckLoS(glm::vec3 a, glm::vec3 b) const { return false; }
};
