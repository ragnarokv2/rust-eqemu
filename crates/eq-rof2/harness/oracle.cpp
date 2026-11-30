// C++ oracle for eq-rof2: compiles upstream's real common/patches/rof2.cpp and records what its
// encoders/decoders produce for generated inputs. Output: vectors file read by the Rust tests.
#include <cstdlib>
#include <cstring>
#include <ctime>
#include <new>
#include <vector>
#include <string>
#include <random>
#include <functional>
#include <memory>
#include <sstream>
#include <cstdio>

// Every allocation is zero-filled so bytes the C++ leaves uninitialised are deterministic (0),
// which is also what the Rust port writes.
void *operator new(size_t n) { void *p = calloc(n ? n : 1, 1); if (!p) throw std::bad_alloc(); return p; }
void *operator new[](size_t n) { void *p = calloc(n ? n : 1, 1); if (!p) throw std::bad_alloc(); return p; }
void operator delete(void *p) noexcept { free(p); }
void operator delete[](void *p) noexcept { free(p); }
void operator delete(void *p, size_t) noexcept { free(p); }
void operator delete[](void *p, size_t) noexcept { free(p); }

// OP_TaskDescription reads the wall clock; pin it.
static time_t g_now = 1700000000;
static time_t fake_time(time_t *) { return g_now; }
#define time(x) fake_time(x)
#include "rof2_oracle.cpp" // upstream rof2.cpp with the one change of patch_rof2.py (build.bat)
#undef time

#include "oracle_cases.inc"
