// SPDX-License-Identifier: GPL-3.0-or-later
// Item/inventory oracle: runs a scenario file against the REAL upstream EQEmu ItemInstance/InventoryProfile code and
// echoes it with a `= <result>` line after every command. See gen.py for the scenario language.
#include "common/inventory_profile.h"

#include <cstdio>
#include <cstdlib>
#include <fcntl.h>
#include <io.h>
#include <iostream>
#include <map>
#include <memory>
#include <sstream>
#include <string>
#include <unordered_set>
#include <vector>
#include <windows.h>

// upstream globals (item_instance.cpp, non-static): the serial counter and the reserved-serial set
extern int32 next_item_serial_number;
extern std::unordered_set<uint64> guids;
void oracle_set_rules(int expansion_settings, bool client_based, int fv_nodrop, bool aug_invisible); // stubs.cpp
void oracle_reset_dynamic_lookups(); // eq_limits_tu.cpp

static const int32 kInitialSerial = 1; // value of next_item_serial_number at program start (item_instance.cpp)

struct Profile : EQ::InventoryProfile {
	void dump_map(const std::map<int16, EQ::ItemInstance *> &m, std::string &out)
	{
		for (auto &[slot, inst] : m) {
			if (inst) entry(std::to_string(slot), inst, out);
		}
	}
	static void entry(const std::string &name, const EQ::ItemInstance *inst, std::string &out)
	{
		out += ' ';
		out += fmt::format("{}:{}:{}:{}:{}", name, inst->GetID(), inst->GetCharges(), inst->IsAttuned() ? 1 : 0, inst->GetSerialNumber());
		for (int i = 0; i <= 255; ++i) { // m_contents is keyed by uint8; GetItem(index) is a plain map lookup
			if (auto c = inst->GetItem(static_cast<uint8>(i))) entry(name + "/" + std::to_string(i), c, out);
		}
	}
	std::string dump()
	{
		std::string out = "=";
		dump_map(m_worn, out);
		dump_map(m_inv, out);
		dump_map(m_bank, out);
		dump_map(m_shbank, out);
		dump_map(m_trade, out);
		int i = 0;
		for (auto it = m_cursor.cbegin(); it != m_cursor.cend(); ++it, ++i) {
			if (*it) entry("c" + std::to_string(i), *it, out);
		}
		return out;
	}
};

static std::unique_ptr<Profile> g_inv;
static std::map<uint32, EQ::ItemData> g_items;
static int g_line = 0;

[[noreturn]] static void die(const std::string &msg)
{
	std::fflush(stdout);
	std::fprintf(stderr, "oracle: line %d: %s\n", g_line, msg.c_str());
	std::exit(2);
}

static long long num(const std::string &s)
{
	char *end = nullptr;
	long long v = std::strtoll(s.c_str(), &end, 10);
	if (s.empty() || *end) die("bad number '" + s + "'");
	return v;
}

static const EQ::ItemData *def(const std::string &id)
{
	auto it = g_items.find(static_cast<uint32>(num(id)));
	if (it == g_items.end()) die("undefined item " + id);
	return &it->second;
}

// SharedDatabase::CreateBaseItem, minus the Initialize() branch (scenarios keep CharmFileID 0 and LoreGroup < 1000)
static EQ::ItemInstance *create(const EQ::ItemData *item, int16 charges)
{
	if (charges == 0 && item->MaxCharges == -1) charges = 1;
	if (charges <= 0 && item->Stackable) charges = 1;
	return new EQ::ItemInstance(item, charges);
}

static void csv(const std::string &v, uint8 *out)
{
	std::stringstream ss(v);
	std::string part;
	for (int i = 0; i < EQ::invaug::SOCKET_COUNT && std::getline(ss, part, ','); ++i) out[i] = static_cast<uint8>(num(part));
}

static void define_item(const std::vector<std::string> &a)
{
	EQ::ItemData d{};
	d.ID = static_cast<uint32>(num(a.at(1)));
	snprintf(d.Name, sizeof(d.Name), "item%u", d.ID);
	snprintf(d.IDFile, sizeof(d.IDFile), "IT63");
	for (size_t i = 2; i < a.size(); ++i) {
		auto eq = a[i].find('=');
		if (eq == std::string::npos) die("bad key " + a[i]);
		std::string k = a[i].substr(0, eq), v = a[i].substr(eq + 1);
		if (k == "augslottype") { csv(v, d.AugSlotType); continue; }
		if (k == "augslotvisible") { csv(v, d.AugSlotVisible); continue; }
		long long n = num(v);
		if (k == "class") d.ItemClass = n;
		else if (k == "bagslots") d.BagSlots = n;
		else if (k == "bagsize") d.BagSize = n;
		else if (k == "bagtype") d.BagType = n;
		else if (k == "size") d.Size = n;
		else if (k == "stackable") d.Stackable = n != 0;
		else if (k == "stacksize") d.StackSize = n;
		else if (k == "slots") d.Slots = n;
		else if (k == "classes") d.Classes = n;
		else if (k == "races") d.Races = n;
		else if (k == "deity") d.Deity = n;
		else if (k == "reqlevel") d.ReqLevel = n;
		else if (k == "loregroup") { d.LoreGroup = n; d.LoreFlag = n != 0; }
		else if (k == "itemtype") d.ItemType = n;
		else if (k == "maxcharges") d.MaxCharges = n;
		else if (k == "nodrop") d.NoDrop = n;
		else if (k == "norent") d.NoRent = n;
		else if (k == "augtype") d.AugType = n;
		else if (k == "attuneable") d.Attuneable = n != 0;
		else if (k == "fvnodrop") d.FVNoDrop = n;
		else if (k == "clicktype") d.Click.Type = n;
		else if (k == "color") d.Color = n;
		else if (k == "herosforgemodel") d.HerosForgeModel = n;
		else if (k == "icon") d.Icon = n;
		else if (k == "damage") d.Damage = n;
		else if (k == "delay") d.Delay = n;
		else if (k == "light") d.Light = n;
		else die("unknown key " + k);
	}
	g_items[d.ID] = d;
}

static void reset(const std::vector<std::string> &a)
{
	if (a.size() != 6) die("reset takes 5 arguments");
	g_inv.reset();
	EQ::InventoryProfile::CleanDirty();
	g_items.clear();
	oracle_set_rules(num(a[1]), num(a[2]) != 0, num(a[4]), num(a[5]) != 0);
	oracle_reset_dynamic_lookups();
	next_item_serial_number = kInitialSerial;
	guids.clear();
	g_inv = std::make_unique<Profile>();
	g_inv->SetInventoryVersion(EQ::versions::MobVersion::RoF2);
	g_inv->SetGMInventory(num(a[3]) != 0);
}

static std::string b(bool v) { return v ? "1" : "0"; }

// returns the result text (without "= ")
static std::string run(const std::vector<std::string> &a)
{
	const std::string &c = a[0];
	auto need = [&](size_t n) { if (a.size() != n + 1) die(c + " takes " + std::to_string(n) + " arguments"); };
	auto i16 = [&](size_t i) { return static_cast<int16>(num(a[i])); };
	auto u8 = [&](size_t i) { return static_cast<uint8>(num(a[i])); };
	auto &inv = *g_inv;

	// refuse the upstream data-loss / use-after-free cases gen.py must avoid (see its docstring)
	if ((c == "put" || (c == "delete" && a.size() == 3 && num(a[2]) > 0)) && a.size() > 1 && i16(1) == EQ::invslot::slotCursor && inv.CursorSize() >= 2)
		die("avoided case: " + c + " on slot 33 with 2+ cursor items");
	if (c == "swap" && a.size() == 7 && i16(1) != i16(2) && (EQ::InventoryProfile::CalcSlotId(i16(1)) == i16(2) || EQ::InventoryProfile::CalcSlotId(i16(2)) == i16(1)) && i16(1) != -1 && i16(2) != -1)
		die("avoided case: swap between a container slot and its own bag slot");

	if (c == "put") {
		need(3);
		std::unique_ptr<EQ::ItemInstance> inst(create(def(a[2]), i16(3)));
		return std::to_string(inv.PutItem(i16(1), *inst));
	}
	if (c == "cursor") {
		need(2);
		std::unique_ptr<EQ::ItemInstance> inst(create(def(a[1]), i16(2)));
		return std::to_string(inv.PushCursor(*inst));
	}
	if (c == "putaug") {
		need(3);
		auto inst = inv.GetItem(i16(1));
		if (!inst) return "none";
		std::unique_ptr<EQ::ItemInstance> aug(create(def(a[3]), 0));
		inst->PutAugment(u8(2), *aug);
		return "ok";
	}
	if (c == "swap") {
		need(6);
		EQ::InventoryProfile::SwapItemFailState fs;
		bool ok = inv.SwapItem(i16(1), i16(2), fs, static_cast<uint16>(num(a[3])), u8(4), static_cast<uint32>(num(a[5])), u8(6));
		return b(ok) + " " + std::to_string(static_cast<int>(fs));
	}
	if (c == "delete") { need(2); return b(inv.DeleteItem(i16(1), i16(2))); }
	if (c == "pop") {
		need(1);
		EQ::ItemInstance *p = inv.PopItem(i16(1));
		std::string r = std::to_string(p ? p->GetID() : 0);
		delete p;
		return r;
	}
	if (c == "findfree") { need(4); return std::to_string(inv.FindFreeSlot(num(a[1]) != 0, num(a[2]) != 0, u8(3), num(a[4]) != 0)); }
	if (c == "findtrade") {
		need(4);
		std::unique_ptr<EQ::ItemInstance> inst(create(def(a[1]), i16(2)));
		return std::to_string(inv.FindFreeSlotForTradeItem(inst.get(), i16(3), u8(4)));
	}
	if (c == "firstfit") { need(1); return std::to_string(inv.FindFirstFreeSlotThatFitsItem(def(a[1]))); }
	if (c == "firstfitstack") {
		need(2);
		std::unique_ptr<EQ::ItemInstance> inst(create(def(a[1]), i16(2)));
		return std::to_string(inv.FindFirstFreeSlotThatFitsItemWithStacking(inst.get()));
	}
	if (c == "hasitem") { need(3); return std::to_string(inv.HasItem(static_cast<uint32>(num(a[1])), u8(2), u8(3))); }
	if (c == "hasuse") { need(3); return std::to_string(inv.HasItemByUse(u8(1), u8(2), u8(3))); }
	if (c == "haslore") { need(2); return std::to_string(inv.HasItemByLoreGroup(static_cast<uint32>(num(a[1])), u8(2))); }
	if (c == "hasspace") { need(2); return b(inv.HasSpaceForItem(def(a[1]), i16(2))); }
	if (c == "canfit") { need(2); return b(EQ::InventoryProfile::CanItemFitInContainer(def(a[1]), def(a[2]))); }
	if (c == "nodrop") { need(2); return b(inv.CheckNoDrop(i16(1), num(a[2]) != 0)); }
	if (c == "slotallowed") {
		need(2);
		std::unique_ptr<EQ::ItemInstance> inst(create(def(a[1]), 0));
		return b(inst->IsSlotAllowed(i16(2)));
	}
	if (c == "equipable") { need(3); return b(def(a[1])->IsEquipable(static_cast<uint16>(num(a[2])), static_cast<uint16>(num(a[3])))); }
	if (c == "augslot") {
		need(2);
		auto inst = inv.GetItem(i16(1));
		return inst ? std::to_string(static_cast<int>(inst->AvailableAugmentSlot(static_cast<int32>(num(a[2]))))) : "none";
	}
	if (c == "custom") {
		if (a.size() != 2 && a.size() != 3) die("custom takes 1 or 2 arguments");
		auto inst = inv.GetItem(i16(1));
		if (!inst) return "none";
		inst->SetCustomDataString(a.size() == 3 ? a[2] : "");
		return inst->GetCustomDataString();
	}
	if (c == "calc") {
		need(1);
		int16 s = i16(1);
		return fmt::format("{} {} {} {}", EQ::InventoryProfile::CalcSlotId(s), static_cast<int>(EQ::InventoryProfile::CalcBagIdx(s)),
			b(EQ::InventoryProfile::SupportsContainers(s)), static_cast<int>(EQ::InventoryProfile::CalcMaterialFromSlot(s)));
	}
	if (c == "calc2") { need(2); return std::to_string(EQ::InventoryProfile::CalcSlotId(i16(1), u8(2))); }
	if (c == "light") { need(0); return std::to_string(static_cast<int>(inv.FindBrightestLightType())); }
	die("unknown command " + c);
}

// SEH guard: a C++ access violation inside upstream code is reported instead of silently killing the run
static int guarded(const std::vector<std::string> *a, std::string *out)
{
	__try {
		[&]() { *out = run(*a); }();
		return 0;
	} __except (EXCEPTION_EXECUTE_HANDLER) {
		return static_cast<int>(GetExceptionCode());
	}
}

int main(int argc, char **argv)
{
	if (argc != 2) {
		std::fprintf(stderr, "usage: oracle <scenario.txt>\n");
		return 1;
	}
	_setmode(_fileno(stdout), _O_BINARY);
	FILE *f = std::fopen(argv[1], "rb");
	if (!f) die(std::string("cannot open ") + argv[1]);
	std::string text;
	char buf[65536];
	for (size_t n; (n = std::fread(buf, 1, sizeof(buf), f)) > 0;) text.append(buf, n);
	std::fclose(f);

	std::string out;
	std::stringstream lines(text);
	for (std::string line; std::getline(lines, line);) {
		++g_line;
		if (!line.empty() && line.back() == '\r') line.pop_back();
		out += line;
		out += '\n';
		std::vector<std::string> a;
		std::stringstream ss(line);
		for (std::string w; ss >> w;) a.push_back(w);
		if (a.empty() || a[0][0] == '#') continue;
		if (a[0] == "reset") { reset(a); continue; }
		if (!g_inv) die("command before first reset");
		if (a[0] == "item") { define_item(a); continue; }
		if (a[0] == "dump") {
			out += g_inv->dump();
			out += '\n';
			continue;
		}
		std::string r;
		if (int code = guarded(&a, &r)) {
			std::fwrite(out.data(), 1, out.size(), stdout);
			die(fmt::format("C++ crashed (SEH 0x{:08X}) on: {}", static_cast<unsigned>(code), line));
		}
		out += "= " + r + "\n";
		EQ::InventoryProfile::CleanDirty(); // zone does this every Zone::Process tick
	}
	std::fwrite(out.data(), 1, out.size(), stdout);
	return 0;
}
