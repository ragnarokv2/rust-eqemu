// oracle shim: the Mob members mob_movement_manager.cpp calls, for an AI-controlled NPC
// without buffs (fixed run/walk speeds) and without a map (FixZ is then a no-op in the C++:
// GetFixedZ returns the same z).
#pragma once
#include "common/types.h"
#include "zone/position.h"
#include "zone/mob_movement_manager.h"
#include "glm/vec4.hpp"
#include <string>
#include "fmt/format.h"
enum GravityBehavior { Ground, Flying, Levitating, Water, Floating, LevitateWhileRunning };
class NPC;
class Mob {
public:
	glm::vec4 m_Position{};
	uint16 id = 1;
	bool moving = false, turning = false, moved = false;
	int run = 50, walk = 18, stuck = 0;
	int hp_restores = 0;
	bool IsAIControlled() const { return true; }
	float GetHeading() const { return m_Position.w; }
	void SetHeading(float h) { m_Position.w = h; }
	void SetMoving(bool m) { moving = m; }
	bool IsMoving() const { return moving; }
	bool IsFeared() const { return false; }
	int GetFearSpeed() const { return 0; }
	int GetRunspeed() const { return run; }
	int GetWalkspeed() const { return walk; }
	float CalculateHeadingToTarget(float x, float y) { return CalculateHeadingAngleBetweenPositions(m_Position.x, m_Position.y, x, y); }
	const glm::vec4 &GetPosition() const { return m_Position; }
	float GetX() const { return m_Position.x; }
	float GetY() const { return m_Position.y; }
	float GetZ() const { return m_Position.z; }
	void FixZ(int = 5, bool = false) {}
	void SetMoved(bool m) { moved = m; }
	bool IsNPC() const { return true; }
	NPC *CastToNPC() { return (NPC *) this; }
	void SetPosition(float x, float y, float z) { m_Position.x = x; m_Position.y = y; m_Position.z = z; }
	bool IsEngaged() { return false; }
	void BuffFadeAll() {}
	void WipeHateList() {}
	void RestoreHealth() { hp_restores++; }
	bool IsClient() const { return false; }
	bool IsBot() const { return false; }
	uint16 GetID() const { return id; }
	const char *GetCleanName() { return "mob"; }
	const char *GetName() { return "mob"; }
	void DrawDebugCoordinateNode(std::string, glm::vec4) {}
	Mob *GetTarget() { return nullptr; }
	GravityBehavior GetFlyMode() const { return Water; }
	bool GetIsBoat() const { return false; }
	bool IsUnderwaterOnly() const { return false; }
	bool CheckLosFN(float, float, float, float) { return false; }
	float GetSize() const { return 6.0f; }
	int GetStuckBehavior() const { return stuck; }
	float GetZOffset() const { return 3.75f; }
};
class NPC : public Mob {};
