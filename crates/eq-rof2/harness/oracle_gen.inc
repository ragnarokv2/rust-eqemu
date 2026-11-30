// Input generators + recorder. Output lines (hex bytes):
//   I <ptr> <item record>                      item instance referenced by the next E line
//   E <emu op> <input> | <n> <op>:<bytes> ...  encoder result ("| X" = C++ threw)
//   D <emu op> <input> | <op> <bytes>          decoder result (op OP_Unknown = invalidated)
#include "oracle_consts.inc"

static FILE *F;
static std::mt19937_64 R(20261129);
static uint32_t rnd() { return (uint32_t)R(); }
static uint32_t rr(uint32_t n) { return n ? rnd() % n : 0; }
static void hex(const void *p, size_t n) {
	const uint8_t *b = (const uint8_t *)p;
	static const char *H = "0123456789abcdef";
	for (size_t i = 0; i < n; ++i) { fputc(H[b[i] >> 4], F); fputc(H[b[i] & 15], F); }
	if (!n) fputc('-', F);
}
// random bytes, ~30% zeros so embedded strings terminate
static void fill(void *p, size_t n) { auto b = (uint8_t *)p; for (size_t i = 0; i < n; ++i) b[i] = rr(10) < 3 ? 0 : (uint8_t)rnd(); }
static std::string rs(size_t maxlen) { std::string s; size_t n = rr((uint32_t)maxlen + 1); for (size_t i = 0; i < n; ++i) s += (char)(rr(4) ? 'a' + rr(26) : 0x20 + rr(95)); return s; }
static void rstr(char *dst, size_t cap) { auto s = rs(cap - 1); memset(dst, 0, cap); memcpy(dst, s.data(), s.size()); }
#define RSTR(x) rstr(x, sizeof(x))
template<typename T> static std::vector<uint8_t> bytes_of(const T &t) { return std::vector<uint8_t>((const uint8_t *)&t, (const uint8_t *)&t + sizeof(T)); }
template<typename T> static T rnd_struct() { T t; fill(&t, sizeof(T)); return t; }
static void app(std::vector<uint8_t> &v, const void *p, size_t n) { v.insert(v.end(), (const uint8_t *)p, (const uint8_t *)p + n); }
static void app32(std::vector<uint8_t> &v, uint32_t x) { app(v, &x, 4); }
static void app16(std::vector<uint8_t> &v, uint16_t x) { app(v, &x, 2); }
static void app8(std::vector<uint8_t> &v, uint8_t x) { app(v, &x, 1); }
static void appstr(std::vector<uint8_t> &v, const std::string &s) { app(v, s.c_str(), s.size() + 1); }

// ---- items ----
static std::vector<EQ::ItemInstance *> g_items;
static void rec_item(std::vector<uint8_t> &v, const EQ::ItemInstance *in) {
	app(v, in->GetUnscaledItem(), sizeof(EQ::ItemData));
	int32 serial = in->GetSerialNumber(); app(v, &serial, 4);
	int16 ch = in->GetCharges(); app(v, &ch, 2);
	app32(v, in->GetPrice()); app32(v, in->GetMerchantSlot()); app32(v, (uint32)in->GetMerchantCount());
	app8(v, in->IsAttuned()); app8(v, in->IsScaling()); app32(v, in->GetExp());
	app32(v, in->GetOrnamentationIcon()); app32(v, in->GetOrnamentationIDFile()); { uint32 a = in->GetOrnamentHeroModel(0), b = in->GetOrnamentHeroModel(1); app32(v, a == b ? a : a / 100); }
	app32(v, in->GetRecastTimestamp());
	uint64 eid = in->GetEvolveUniqueID(); app(v, &eid, 8);
	app32(v, in->GetEvolveFinalItemID());
	{ // SerializeItem calls CalculateEvolveProgression(): current amount over the cache's required amount
		uint64 cur = in->GetEvolveCurrentAmount(); app(v, &cur, 8);
		auto &cache = EvolvingItemsManager::Instance()->GetEvolvingItemsCache();
		int64 req = cache.contains(in->GetID()) ? cache.at(in->GetID()).required_amount : 0; app(v, &req, 8);
	}
	app8(v, in->GetEvolveActivated());
	std::vector<std::pair<uint8, EQ::ItemInstance *>> kids;
	for (int i = 0; i < 256; ++i) if (auto c = in->GetItem((uint8)i)) kids.push_back({(uint8)i, c});
	app8(v, (uint8)kids.size());
	for (auto &k : kids) { app8(v, k.first); rec_item(v, k.second); }
}
static uint32 g_hero_raw;
static EQ::ItemData rnd_itemdata() {
	EQ::ItemData d; fill(&d, sizeof(d));
	RSTR(d.Name); RSTR(d.Lore); RSTR(d.IDFile); RSTR(d.CharmFile); RSTR(d.Filename); RSTR(d.Comment);
	RSTR(d.ClickName); RSTR(d.ProcName); RSTR(d.WornName); RSTR(d.FocusName); RSTR(d.ScrollName);
	if (rr(5) == 0) d.Name[0] = 0;
	d.EvolvingItem = rr(4) == 0 ? 1 + rr(2) : 0;
	d.Stackable = rr(2);
	switch (rr(8)) { case 0: d.ID = PARCEL_MONEY_ITEM_ID; break; default: break; }
	if (rr(4) == 0) { d.ItemType = EQ::item::ItemTypeFishingPole; d.SubType = rr(2); }
	return d;
}
static EQ::ItemInstance *rnd_item(int depth = 0) {
	auto d = rnd_itemdata();
	auto in = new EQ::ItemInstance(&d, (int16)rnd());
	in->SetSerialNumber((int32)rnd());
	in->SetPrice(rnd());
	in->SetMerchantSlot(rr(3) ? 0 : rnd());
	in->SetMerchantCount((int32)rnd());
	in->SetAttuned(rr(2));
	in->SetExp(rnd());
	in->SetScaling(rr(2));
	in->SetOrnamentIcon(rr(2) ? 0 : rnd());
	in->SetOrnamentationIDFile(rr(2) ? 0 : rnd());
	in->SetOrnamentHeroModel(rr(3) == 0 ? 0 : (rr(2) ? rr(1000) : rnd()));
	in->SetRecastTimestamp(rnd());
	in->SetEvolveUniqueID(((uint64)rnd() << 32) | rnd());
	in->SetEvolveFinalItemID(rnd());
	in->SetEvolveCurrentAmount(rr(2) ? rnd() : (((uint64)rnd() << 32) | rnd()));
	if (rr(4)) { // not every evolving item id is in the manager's cache; required_amount may be <= 0
		auto &e = EvolvingItemsManager::Instance()->GetEvolvingItemsCache()[in->GetID()];
		e.required_amount = rr(5) == 0 ? (int64)(int32)rnd() : (int64)(rnd() % 2000000);
	}
	in->SetEvolveActivated(rr(2));
	if (depth < 2) for (int i = 0, n = rr(4); i < n; ++i) { auto c = rnd_item(depth + 1); in->PutItem((uint8)rr(12), *c); delete c; }
	return in;
}
struct ISI { int16 slot; uint64 inst; };
static std::vector<uint8_t> isi(int16 slot, EQ::ItemInstance *in) {
	EQ::InternalSerializedItem_Struct s{}; s.slot_id = slot; s.inst = in; return bytes_of(s);
}
static int16 rnd_slot() {
	static const int16 pick[] = {0, 2, 7, 9, 12, 13, 14, 17, 18, 19, 22, 23, 27, 32, 33, 2000, 2010, 2023, 2500, 2501, 3000, 3007, 4000, 4005, 4010, 5000, 6010, 6300, 11010, 11500, 400, 450, 1000, -1, 9999, 56};
	return rr(3) ? pick[rr(sizeof(pick) / sizeof(pick[0]))] : (int16)rnd();
}

// ---- recorders ----
static void enc(EmuOpcode op, const std::vector<uint8_t> &in) {
	for (auto it : g_items) {
		fprintf(F, "I %llx ", (unsigned long long)(uintptr_t)it);
		std::vector<uint8_t> v; rec_item(v, it);
		// GetOrnamentHeroModel(-1) mangles shorthand ids; record the raw member instead
		uint32 a = it->GetOrnamentHeroModel(0), b = it->GetOrnamentHeroModel(1); uint32 raw = a == b ? a : a / 100;
		memcpy(&v[sizeof(EQ::ItemData) + 4 + 2 + 12 + 2 + 4 + 8], &raw, 4);
		hex(v.data(), v.size()); fputc('\n', F);
	}
	if (getenv("ORACLE_TRACE")) { fprintf(stderr, "E %s %zu\n", OpcodeNames[op], in.size()); fflush(stderr); }
	auto s = std::make_shared<CaptureStream>();
	auto *p = new EQApplicationPacket(op, in.empty() ? nullptr : in.data(), (uint32)in.size());
	bool threw = false;
	try { RoF2::struct_strategy.Encode(&p, s, false); } catch (...) { threw = true; }
	// like EQStreamProxy, never touch *p afterwards (some encoders leave it dangling)
	fprintf(F, "E %s ", OpcodeNames[op]); hex(in.data(), in.size());
	if (threw) { fprintf(F, " | X\n"); }
	else {
		fprintf(F, " | %zu", s->out.size());
		for (auto &c : s->out) { fprintf(F, " %s:", OpcodeNames[c.op]); hex(c.data.data(), c.data.size()); }
		fputc('\n', F);
	}
	for (auto it : g_items) delete it;
	g_items.clear();
}
static void dec(EmuOpcode op, const std::vector<uint8_t> &in) {
	auto *p = new EQApplicationPacket(op, in.data(), (uint32)in.size());
	bool threw = false;
	try { RoF2::struct_strategy.Decode(p); } catch (...) { threw = true; }
	fprintf(F, "D %s ", OpcodeNames[op]); hex(in.data(), in.size());
	if (threw) fprintf(F, " | X\n");
	else { fprintf(F, " | %s ", OpcodeNames[p->GetOpcode()]); hex(p->pBuffer, p->size); fputc('\n', F); }
	delete p;
}

// exact-size encoders: random struct, plus +-1 sizes (dropped by ENCODE_LENGTH_EXACT)
template<typename T> static void enc_fixed(EmuOpcode op, int n, bool exact = true) {
	for (int i = 0; i < n; ++i) enc(op, bytes_of(rnd_struct<T>()));
	if (exact) { auto v = bytes_of(rnd_struct<T>()); v.push_back(1); enc(op, v); v.pop_back(); v.pop_back(); enc(op, v); }
}
template<typename T> static void dec_fixed(EmuOpcode op, int n) {
	for (int i = 0; i < n; ++i) dec(op, bytes_of(rnd_struct<T>()));
	auto v = bytes_of(rnd_struct<T>()); v.push_back(1); dec(op, v); v.pop_back(); v.pop_back(); dec(op, v);
}
template<typename T> static std::vector<uint8_t> with_action(uint32 a) { auto t = rnd_struct<T>(); memcpy(&t, &a, 4); return bytes_of(t); }

#include "oracle_gen_enc.inc"
#include "oracle_gen_dec.inc"

int main(int argc, char **argv) {
	if (argc > 1 && !strcmp(argv[1], "consts")) { RoF2::dump_consts(); return 0; }
	F = argc > 1 ? fopen(argv[1], "wb") : stdout;
	gen_encodes();
	gen_decodes();
	fclose(F);
	return 0;
}
