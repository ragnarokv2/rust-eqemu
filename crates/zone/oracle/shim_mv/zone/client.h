// oracle shim: a client that records the packets queued to it.
#pragma once
#include "zone/mob.h"
#include "common/eq_packet_structs.h"
#include <cmath>
#include <cstring>
#include <unordered_map>
#include <vector>
enum EmuOpcode { OP_Unknown, OP_ClientUpdate };
struct EQApplicationPacket {
	EmuOpcode op; uint32 size; unsigned char *pBuffer;
	EQApplicationPacket(EmuOpcode o, uint32 s) : op(o), size(s) { pBuffer = new unsigned char[s]; memset(pBuffer, 0, s); }
};
class Client {
public:
	glm::vec4 pos{};
	std::unordered_map<uint16, glm::vec4> m_last_seen_mob_position;
	std::vector<std::vector<unsigned char>> sent;
	bool IsIdle() { return false; }
	// Mob::CalculateDistance (waypoints.cpp)
	float CalculateDistance(float x, float y, float z) {
		return sqrtf(((pos.x - x) * (pos.x - x)) + ((pos.y - y) * (pos.y - y)) + ((pos.z - z) * (pos.z - z)));
	}
	void QueuePacket(const EQApplicationPacket *p, bool = true) { sent.emplace_back(p->pBuffer, p->pBuffer + p->size); }
	const char *GetCleanName() { return "client"; }
	template <typename... A> void Message(A...) {}
};
class EntityList { public: void ProcessMove(NPC *, float, float, float) {} };
extern EntityList entity_list;
namespace Chat { const int System = 15; }
