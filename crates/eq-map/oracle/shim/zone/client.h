#pragma once
#include "../common/seperator.h"
#include <map>
#include <glm/vec4.hpp>
namespace Chat { enum { White = 0 }; }
class Mob {
public:
	float GetX() { return 0; }
	float GetY() { return 0; }
	float GetZ() { return 0; }
};
class NPC : public Mob {
public:
	const char *GetName() { return ""; }
	void Depop() {}
	static NPC *SpawnNPC(const char *, const glm::vec4 &) { return nullptr; }
};
class Client : public Mob {
public:
	void Message(int, const char *, ...) {}
	Mob *GetTarget() { return nullptr; }
};
struct EntityList {
	std::map<int, NPC *> npcs;
	std::map<int, NPC *> &GetNPCList() { return npcs; }
};
extern EntityList entity_list;
