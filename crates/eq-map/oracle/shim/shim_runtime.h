// Oracle shim: the few zone-runtime services the public map/water/pathfinder sources use.
// Not EQEmu code; replaces common/ and zone/ headers that would pull in the whole server.
#pragma once
#define FMT_HEADER_ONLY
#include <fmt/format.h>
#include <string>
#include <stdint.h>
#include <string.h>
#include <memory>
#include "common/types.h"

#define strcasecmp _stricmp
#define safe_delete(d) do { delete d; d = nullptr; } while (0)

#define LogInfo(...) do {} while (0)
#define LogError(...) do {} while (0)
#define LogDebug(...) do {} while (0)

// Rule defaults from common/ruletypes.h (overridable by the harness).
extern int shim_rule_FindBestZHeightAdjust;
extern int shim_rule_MaxNavmeshNodes;
extern float shim_rule_NavmeshStepSize;
#define RuleI(cat, name) shim_rule_##name
#define RuleR(cat, name) shim_rule_##name

class PathManager {
public:
	static PathManager *Instance();
	const std::string &GetMapsPath() const { return maps; }
	const std::string &GetServerPath() const { return server; }
	std::string maps;
	std::string server;
};
