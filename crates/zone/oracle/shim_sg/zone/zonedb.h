// oracle shim: QueryDatabase records the SQL and answers with canned rows.
#pragma once
#include "common/types.h"
#include <string>
#include <vector>
#include <cstdlib>
#include "fmt/format.h"
#define SQL(...) #__VA_ARGS__
#define LogInfo(...) do {} while (0)
#define LogSpawnsDetail(...) do {} while (0)
struct ShimRows {
	std::vector<std::vector<char *>> rows;
	void add(std::initializer_list<const char *> r) { std::vector<char *> v; for (auto c : r) v.push_back(c ? _strdup(c) : nullptr); rows.push_back(v); }
	struct It {
		std::vector<std::vector<char *>> *r; size_t i;
		bool operator!=(const It &o) const { return i != o.i; }
		It &operator++() { ++i; return *this; }
		char *const *operator*() const { return (*r)[i].data(); }
		char *operator[](int k) const { return (*r)[i][k]; }
		It *operator->() { return this; }
	};
	bool ok = true;
	bool Success() { return ok; }
	It begin() { return It{&rows, 0}; }
	It end() { return It{&rows, rows.size()}; }
	size_t RowCount() { return rows.size(); }
};
class SpawnGroupList;
class ZoneDatabase {
public:
	std::vector<std::string> queries;
	std::vector<ShimRows> answers;
	ShimRows QueryDatabase(const std::string &q) {
		queries.push_back(q);
		if (answers.empty()) return ShimRows{};
		ShimRows r = answers.front(); answers.erase(answers.begin()); return r;
	}
	bool LoadSpawnGroups(const char *zone_name, uint16 version, SpawnGroupList *spawn_group_list);
	bool LoadSpawnGroupsByID(int spawn_group_id, SpawnGroupList *spawn_group_list);
};
extern ZoneDatabase content_db;
namespace Strings {
	inline int ToInt(const char *s) { return s ? atoi(s) : 0; }
	inline float ToFloat(const char *s) { return s ? (float)atof(s) : 0.0f; }
	inline std::string Commify(size_t n) { return std::to_string(n); }
}
inline void strn0cpy(char *d, const char *s, size_t n) { if (!d) return; if (!s) { d[0] = 0; return; } size_t i = 0; for (; i + 1 < n && s[i]; ++i) d[i] = s[i]; d[i] = 0; }
