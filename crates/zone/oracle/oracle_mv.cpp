// Movement oracle: the real zone/mob_movement_manager.cpp (commands, NavigateTo, RotateTo,
// StopNavigation, Teleport, Process, SendCommandToClients, FillCommandStruct) with the real
// position.cpp and misc_functions.cpp helpers, on shims for the mob and clients (no map).
// One line per scenario on stdout. GPL-3.0-or-later (part of rust-eqemu).
#include "zone/client.h"
#include "zone/zone.h"
#include <cstdio>
#include <cstring>

double frame_time = 0.0;
static Zone g_zone;
Zone *zone = &g_zone;
EntityList entity_list;
uint32_t Timer::now = 10000;

#include "extract_mv.inc"
#include "zone/mob_movement_manager.cpp"

static uint32_t lcg = 777;
static uint32_t rnd(uint32_t n) { lcg = lcg * 1103515245u + 12345u; return ((lcg >> 8) % n); }
static float q(int range) { return (float)((int)rnd(range * 8) - range * 4) / 4.0f; }
static uint32_t bits(float f) { uint32_t u; memcpy(&u, &f, 4); return u; }

int main() {
	auto &mgr = MobMovementManager::Get();
	const int ms_choices[] = {16, 32, 33, 50, 100, 250, 1000, 5000};
	for (int c = 0; c < 600; ++c) {
		Mob m;
		m.id = 1 + rnd(50);
		m.run = rnd(6) == 0 ? 0 : (int)rnd(120);
		m.walk = rnd(6) == 0 ? 0 : (int)rnd(40);
		m.m_Position = glm::vec4(q(200), q(200), q(20), (float)rnd(512));
		std::printf("MOV %u %d %d %.9g %.9g %.9g %.9g", m.id, m.run, m.walk, m.m_Position.x, m.m_Position.y,
					m.m_Position.z, m.m_Position.w);
		int nc = rnd(4);
		std::vector<Client> clients(nc);
		std::printf(" %d", nc);
		for (auto &cl : clients) {
			cl.pos = glm::vec4(q(800), q(800), q(50), 0);
			std::printf(" %.9g %.9g %.9g", cl.pos.x, cl.pos.y, cl.pos.z);
		}
		mgr.AddMob(&m);
		for (auto &cl : clients) mgr.AddClient(&cl);
		Timer::now = 10000;
		int ns = 10 + rnd(60);
		std::string out;
		std::printf(" %d", ns);
		for (int s = 0; s < ns; ++s) {
			int k = rnd(10);
			char buf[256];
			if (k == 0 || s == 0) {
				float x = m.m_Position.x + q(60), y = m.m_Position.y + q(60), z = m.m_Position.z + q(5);
				if (rnd(5) == 0) { x = m.m_Position.x; y = m.m_Position.y; }
				int mode = rnd(2);
				std::printf(" N %.9g %.9g %.9g %d", x, y, z, mode);
				mgr.NavigateTo(&m, x, y, z, (MobMovementMode) mode);
			} else if (k == 1) {
				float h = (float)rnd(600) - 40.0f;
				int mode = rnd(2);
				std::printf(" R %.9g %d", h, mode);
				mgr.RotateTo(&m, h, (MobMovementMode) mode);
			} else if (k == 2 && rnd(3) == 0) {
				std::printf(" S");
				mgr.StopNavigation(&m);
			} else if (k == 3 && rnd(4) == 0) {
				float x = q(200), y = q(200), z = q(20), h = (float)rnd(700) - 50.0f;
				std::printf(" T %.9g %.9g %.9g %.9g", x, y, z, h);
				mgr.Teleport(&m, x, y, z, h);
			} else {
				int ms = ms_choices[rnd(rnd(3) == 0 ? 8 : 4)];
				std::printf(" P %d", ms);
				Timer::now += ms;
				frame_time = ms / 1000.0;
				for (auto &cl : clients) cl.sent.clear();
				mgr.Process();
				snprintf(buf, sizeof buf, " %08x %08x %08x %08x %d", bits(m.m_Position.x), bits(m.m_Position.y),
						 bits(m.m_Position.z), bits(m.m_Position.w), (int) m.moving);
				out += buf;
				int n = 0;
				for (auto &cl : clients) n += (int) cl.sent.size();
				out += " " + std::to_string(n);
				for (size_t i = 0; i < clients.size(); ++i) {
					for (auto &p : clients[i].sent) {
						out += " " + std::to_string(i) + ":";
						for (auto b : p) { snprintf(buf, sizeof buf, "%02x", b); out += buf; }
					}
				}
			}
		}
		std::printf(" =%s\n", out.c_str());
		for (auto &cl : clients) mgr.RemoveClient(&cl);
		mgr.RemoveMob(&m);
	}
	// FixHeading (misc_functions.cpp) and MobMovementManager::FixHeading
	for (int i = 0; i < 400; ++i) {
		float h = (float)((int)rnd(20000) - 10000) / 7.0f;
		std::printf("FH %08x %08x %08x\n", bits(h), bits(FixHeading(h)), bits(mgr.FixHeading(h)));
	}
	return 0;
}
