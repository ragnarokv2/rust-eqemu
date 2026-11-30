#pragma once
#include "glm/vec3.hpp"
class WaterMap {
public:
	bool InLiquid(const glm::vec3 &p) const { return false; }
};
