// Included at the end of oracle.cpp (same TU as rof2.cpp, so RoF2 statics are visible).

struct Captured { int op; std::vector<uint8_t> data; };

class CaptureStream : public EQStreamInterface {
public:
	std::vector<Captured> out;
	void QueuePacket(const EQApplicationPacket *p, bool) override {
		out.push_back({ (int)p->GetOpcode(), std::vector<uint8_t>(p->pBuffer, p->pBuffer + p->size) });
	}
	void FastQueuePacket(EQApplicationPacket **p, bool ack) override { QueuePacket(*p, ack); delete *p; *p = nullptr; }
	EQApplicationPacket *PopPacket() override { return nullptr; }
	void Close() override {}
	void ReleaseFromUse() override {}
	void RemoveData() override {}
	std::string GetRemoteAddr() const override { return ""; }
	uint32 GetRemoteIP() const override { return 0; }
	uint16 GetRemotePort() const override { return 0; }
	bool CheckState(EQStreamState) override { return true; }
	std::string Describe() const override { return "capture"; }
	EQStreamState GetState() override { return ESTABLISHED; }
	void SetOpcodeManager(OpcodeManager **) override {}
	OpcodeManager *GetOpcodeManager() const override { return nullptr; }
	Stats GetStats() const override { return Stats{}; }
	void ResetStats() override {}
	EQStreamManagerInterface *GetManager() const override { return nullptr; }
};

#include "oracle_gen.inc"
