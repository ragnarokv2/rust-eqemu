-- The commands the probe NPC runs when a player says `q:<command> [argument]` to it: each logs what it saw (`dq.log`).
local dq = require("dq")
local L = require("dq_lists")
local M = {}

local function args_of(spec, o, n)
	local a, c = {}, 0
	for tok in spec:gmatch("%S+") do
		c = c + 1
		local k, v = tok:match("^(%a):(.*)$")
		if tok == "C" then a[c] = o
		elseif tok == "S" then a[c] = n
		elseif k == "i" or k == "f" then a[c] = tonumber(v)
		elseif k == "b" then a[c] = (v == "true")
		else a[c] = v end
	end
	return a, c
end

-- the methods with no argument of one class, called on one object
local function methods(prefix, obj, names)
	for _, name in ipairs(names) do
		dq.call(prefix .. ":" .. name, function() return obj[name](obj) end)
	end
end

-- the methods with simple arguments: "Name|i:1 s:a"
local function methods_args(prefix, obj, o, n, specs)
	for _, spec in ipairs(specs) do
		local name, a = spec:match("^([^|]+)|(.*)$")
		dq.call(prefix .. ":" .. name .. "(" .. a .. ")", function()
			local t, c = args_of(a, o, n)
			return obj[name](obj, unpack(t, 1, c))
		end)
	end
end

-- Read, write, read: what a script that changes something and looks right after it sees.
-- `want`: run only the n-th test of a list, one test to an event (an async call in the middle of an event leaves
-- the rest of it reading what the zone has not done yet; `order done` ends the loop of the harness)
local want, idx = nil, 0
local function begin(arg)
	want, idx = tonumber(arg), 0
end
local function finish()
	if want and want > idx then dq.log("order done") end
end
local function rw(label, read, write, restore)
	idx = idx + 1
	if want and idx ~= want then return end
	local a = read()
	local ok, ret = pcall(write)
	local b = read()
	-- what the probe changed goes back, so that the next one starts from the same NPC
	if restore then pcall(restore) end
	dq.log("order " .. label .. ": " .. dq.fmt(a) .. " -> " .. (ok and "" or "ERR ") .. dq.fmt(b) .. " (ret " .. dq.fmt(ret) .. ")")
end

function M.order_client(e, arg)
	begin(arg)
	local o = e.other
	rw("AddEXP", function() return o:GetEXP() end, function() return o:AddEXP(100) end)
	rw("SetEXP", function() return o:GetEXP() end, function() return o:SetEXP(o:GetEXP() + 50, o:GetAAExp()) end)
	rw("SetEXP aa", function() return o:GetAAExp() end, function() return o:SetEXP(o:GetEXP(), o:GetAAExp() + 9) end)
	rw("AddAAPoints", function() return o:GetAAPoints() end, function() return o:AddAAPoints(3) end)
	rw("SetAAPoints", function() return o:GetAAPoints() end, function() return o:SetAAPoints(11) end)
	rw("AddMoneyToPP", function() return { o:GetCarriedMoney(), o:GetMoney(3, 0), o:GetMoney(0, 0) } end, function() return o:AddMoneyToPP(1, 2, 3, 4, true) end)
	rw("TakeMoneyFromPP", function() return o:GetCarriedMoney() end, function() return o:TakeMoneyFromPP(500, true) end)
	rw("AddPlatinum", function() return o:GetCarriedPlatinum() end, function() return o:AddPlatinum(2) end)
	rw("SummonItem", function() return { o:CountItem(13945), o:HasItem(13945) } end, function() return o:SummonItem(13945, 1) end)
	rw("SummonItem x2", function() return { o:CountItem(13945), o:HasItem(13945) } end, function() o:SummonItem(13945, 1); return o:SummonItem(13945, 1) end)
	rw("RemoveItem", function() return o:CountItem(13945) end, function() return o:RemoveItem(13945, 1) end)
	rw("NukeItem", function() return o:CountItem(13945) end, function() return o:NukeItem(13945) end)
	rw("SetSkill", function() return o:GetSkill(0) end, function() return o:SetSkill(0, 33) end)
	rw("SetLanguageSkill", function() return o:GetLanguageSkill(1) end, function() return o:SetLanguageSkill(1, 7) end)
	rw("ScribeSpell", function() return o:HasSpellScribed(200) end, function() return o:ScribeSpell(200, 40) end)
	rw("UnscribeSpell", function() return o:HasSpellScribed(200) end, function() return o:UnscribeSpell(40) end)
	rw("SetZoneFlag", function() return o:HasZoneFlag(2) end, function() return o:SetZoneFlag(2) end)
	rw("ClearZoneFlag", function() return o:HasZoneFlag(2) end, function() return o:ClearZoneFlag(2) end)
	rw("SetBindPoint", function() return { o:GetBindZoneID(), o:GetBindX() } end, function() return o:SetBindPoint(2, 0, 11, 12, 13) end)
	rw("SetGM", function() return o:GetGM() end, function() return o:SetGM(true) end)
	rw("SetGM off", function() return o:GetGM() end, function() return o:SetGM(false) end)
	rw("SetAFK", function() return o:GetAFK() end, function() return o:SetAFK(1) end)
	rw("SetAnon", function() return o:GetAnon() end, function() return o:SetAnon(1) end)
	rw("SetPVP", function() return o:GetPVP() end, function() o:SetPVP(true); local on = o:GetPVP(); o:SetPVP(false); return on end)
	rw("ChangeSize", function() return o:GetSize() end, function() return o:ChangeSize(9) end)
	rw("ChangeSize back", function() return o:GetSize() end, function() return o:ChangeSize(6) end)
	rw("SetHP", function() return o:GetHP() end, function() return o:SetHP(77) end)
	rw("SetMana", function() return o:GetMana() end, function() return o:SetMana(5) end)
	rw("SetEndurance", function() return o:GetEndurance() end, function() return o:SetEndurance(5) end)
	rw("Heal", function() return { o:GetHP(), o:GetMana() } end, function() return o:Heal() end)
	rw("SetLevel", function() return { o:GetLevel(), o:GetMaxHP() } end, function() return o:SetLevel(o:GetLevel() + 1) end)
	rw("SetLevel back", function() return { o:GetLevel(), o:GetMaxHP() } end, function() return o:SetLevel(o:GetLevel() - 1) end)
	rw("SetGender", function() return o:GetGender() end, function() return o:SetGender(1) end)
	rw("SetRace", function() return o:GetRace() end, function() return o:SetRace(2) end)
	rw("SetRace back", function() return o:GetRace() end, function() return o:SetRace(o:GetBaseRace()) end)
	rw("SetTexture", function() return o:GetTexture() end, function() return o:SetTexture(3) end)
	rw("SetInvul", function() return o:GetInvul() end, function() return o:SetInvul(true) end)
	rw("SetInvul off", function() return o:GetInvul() end, function() return o:SetInvul(false) end)
	rw("SetEntityVariable", function() return o:GetEntityVariable("dq") end, function() return o:SetEntityVariable("dq", "1") end)
	rw("DeleteEntityVariable", function() return o:GetEntityVariable("dq") end, function() return o:DeleteEntityVariable("dq") end)
	rw("SetBucket", function() return o:GetBucket("dq_c") end, function() return o:SetBucket("dq_c", "v1") end)
	rw("DeleteBucket", function() return o:GetBucket("dq_c") end, function() return o:DeleteBucket("dq_c") end)
	rw("Message then read", function() return o:GetEXP() end, function() o:Message(15, "msg"); return o:AddEXP(1) end)
	finish()
end

function M.order_npc(e, arg)
	begin(arg)
	local o, n = e.other, e.self
	local x, y, z, h = n:GetX(), n:GetY(), n:GetZ(), n:GetHeading()
	rw("NPC SetHP", function() return n:GetHP() end, function() return n:SetHP(5) end, function() n:Heal() end)
	rw("NPC Heal", function() return n:GetHP() end, function() return n:Heal() end)
	rw("NPC Damage", function() return n:GetHP() end, function() return n:Damage(o, 10, 0, 1, false) end)
	rw("NPC SetLevel", function() return { n:GetLevel(), n:GetMaxHP() } end, function() return n:SetLevel(40) end, function() n:SetLevel(30) end)
	rw("NPC ChangeSize", function() return n:GetSize() end, function() return n:ChangeSize(12) end, function() n:ChangeSize(6) end)
	rw("NPC SetRace", function() return n:GetRace() end, function() return n:SetRace(9) end, function() n:SetRace(1) end)
	rw("NPC SetGender", function() return n:GetGender() end, function() return n:SetGender(2) end, function() n:SetGender(0) end)
	rw("NPC SetBodyType", function() return n:GetBodyType() end, function() return n:SetBodyType(3, true) end, function() n:SetBodyType(1, true) end)
	rw("NPC SetInvul", function() return n:GetInvul() end, function() return n:SetInvul(true) end, function() n:SetInvul(false) end)
	rw("NPC SetNPCFactionID", function() return n:GetNPCFactionID() end, function() return n:SetNPCFactionID(262) end, function() n:SetNPCFactionID(0) end)
	rw("NPC AddItem", function() return { n:CountLoot(), n:HasItem(13945) } end, function() return n:AddItem(13945, 1) end)
	rw("NPC RemoveItem", function() return { n:CountLoot(), n:HasItem(13945) } end, function() return n:RemoveItem(13945, 1) end)
	rw("NPC AddCash", function() return { n:GetCopper(), n:GetSilver(), n:GetGold(), n:GetPlatinum() } end, function() return n:AddCash(1, 2, 3, 4) end)
	rw("NPC RemoveCash", function() return { n:GetCopper(), n:GetPlatinum() } end, function() return n:RemoveCash() end)
	rw("NPC GMMove", function() return { n:GetX(), n:GetY(), n:GetHeading() } end, function() return n:GMMove(x + 3, y, z, 33) end)
	rw("NPC GMMove back", function() return { n:GetX(), n:GetY(), n:GetHeading() } end, function() return n:GMMove(x, y, z, h) end)
	rw("NPC SetHeading", function() return n:GetHeading() end, function() return n:SetHeading(77) end)
	rw("NPC SetSwarmTarget", function() return n:GetSwarmTarget() end, function() return n:SetSwarmTarget(0) end)
	rw("NPC SetFollowID", function() return n:GetFollowID() end, function() return n:SetFollowID(0) end)
	rw("NPC SetEntityVariable", function() return n:GetEntityVariable("dq") end, function() return n:SetEntityVariable("dq", "n1") end)
	rw("NPC ClearEntityVariables", function() return n:GetEntityVariable("dq") end, function() return n:ClearEntityVariables() end)
	rw("NPC SetBucket", function() return n:GetBucket("dq_n") end, function() return n:SetBucket("dq_n", "n1") end)
	rw("NPC SetAppearance", function() return n:GetAppearance() end, function() return n:SetAppearance(1) end)
	rw("NPC SetAppearance back", function() return n:GetAppearance() end, function() return n:SetAppearance(0) end)
	rw("NPC SetMana", function() return n:GetMana() end, function() return n:SetMana(7) end)
	rw("NPC Stun", function() return n:IsStunned() end, function() return n:Stun(2000) end)
	rw("NPC Mesmerize", function() return n:IsMezzed() end, function() return n:Mesmerize() end)
	rw("NPC Spin", function() return n:GetHeading() end, function() return n:Spin() end)
	rw("NPC AddToHateList", function() return { n:IsEngaged(), n:GetHateTop() } end, function() return n:AddToHateList(o, 1) end, function() n:WipeHateList() end)
	rw("NPC WipeHateList", function() return { n:IsEngaged(), n:GetHateTop() } end, function() return n:WipeHateList() end)
	rw("NPC SetPrimaryAggro", function() return n:GetHateTop() end, function() return n:SetPrimaryAggro(false) end)
	finish()
end

-- spawn, find, depop within one event (the type 99990003 is the scenario's `Qspawn`)
function M.order_spawn(e)
	begin(nil)
	local o, n = e.other, e.self
	local el = eq.get_entity_list()
	local function count() return el:GetNPCByNPCTypeID(99990003) ~= nil and 1 or 0 end
	rw("eq.spawn2", count, function() local s = eq.spawn2(99990003, 0, 0, n:GetX() + 8, n:GetY(), n:GetZ(), 0); return s and s:GetCleanName() end)
	rw("spawned name", function() local s = el:GetNPCByNPCTypeID(99990003); return s and s:GetCleanName() end, function() return 0 end)
	rw("eq.depop", count, function() return eq.depop(99990003) end)
	rw("eq.unique_spawn", count, function() local s = eq.unique_spawn(99990003, 0, 0, n:GetX() + 8, n:GetY(), n:GetZ(), 0); return s and s:GetCleanName() end)
	rw("NPC Depop", count, function() local s = el:GetNPCByNPCTypeID(99990003); return s and s:Depop() end)
	rw("eq.spawn2 x2", function() return #el:GetNPCList().entries end, function() eq.spawn2(99990003, 0, 0, n:GetX() + 8, n:GetY(), n:GetZ(), 0); eq.spawn2(99990003, 0, 0, n:GetX() + 9, n:GetY(), n:GetZ(), 0) end)
	rw("eq.depop_all", function() return #el:GetNPCList().entries end, function() return eq.depop_all(99990003) end)
	rw("eq.depop_with_timer", count, function() eq.spawn2(99990003, 0, 0, n:GetX() + 8, n:GetY(), n:GetZ(), 0); return eq.depop_with_timer(99990003) end)
	rw("eq.get_entity_list", function() return el:Count() end, function() eq.spawn2(99990003, 0, 0, n:GetX() + 8, n:GetY(), n:GetZ(), 0) end)
	eq.depop_all(99990003)
end

function M.order_data(e)
	begin(nil)
	local o, n = e.other, e.self
	rw("eq.set_data", function() return eq.get_data("dq_k") end, function() return eq.set_data("dq_k", "v1") end)
	rw("eq.set_data update", function() return eq.get_data("dq_k") end, function() return eq.set_data("dq_k", "v2") end)
	rw("eq.set_data expires", function() return { eq.get_data("dq_e"), eq.get_data_expires("dq_e"), eq.get_data_remaining("dq_e") } end, function() return eq.set_data("dq_e", "ev", "1h") end)
	rw("eq.delete_data", function() return eq.get_data("dq_k") end, function() return eq.delete_data("dq_k") end)
	rw("eq.set_global", function() local q = eq.get_qglobals(n, o); return q.dq_g end, function() return eq.set_global("dq_g", "gv", 5, "F") end)
	rw("qglobals table", function() return qglobals and qglobals.dq_g end, function() return eq.set_global("dq_g2", "gv2", 5, "F") end)
	rw("eq.del_global", function() local q = eq.get_qglobals(n, o); return q.dq_g end, function() return eq.delete_global("dq_g") end)
	rw("zone var", function() return eq.get_zone_variable and eq.get_zone_variable("dq") end, function() return eq.set_zone_variable and eq.set_zone_variable("dq", "z1") end)
	rw("eq.set_timer", function() return { math.floor(eq.get_remaining_time("dq_t") / 10 + 0.5) * 10 } end, function() return eq.set_timer("dq_t", 60000) end)
	rw("eq.stop_timer", function() return { math.floor(eq.get_remaining_time("dq_t") / 10 + 0.5) * 10 } end, function() return eq.stop_timer("dq_t") end)
	rw("eq.pause_timer", function() return { eq.is_paused_timer("dq_t2") } end, function() eq.set_timer("dq_t2", 60000); return eq.pause_timer("dq_t2") end)
	eq.stop_timer("dq_t2")
end

-- chat and effects interleaved: the order a player receives them in is the script's order
function M.order_chat(e)
	local o, n = e.other, e.self
	n:Say("chat 1: say")
	o:AddEXP(10)
	n:Say("chat 2: say after AddEXP")
	o:Message(15, "chat 3: message")
	o:SummonItem(13945, 1)
	n:Say("chat 4: say after SummonItem")
	o:AddMoneyToPP(0, 0, 0, 1, true)
	n:Emote("chat 5: emote after AddMoneyToPP")
	o:Message(15, "chat 6: message after money")
	n:Shout("chat 7: shout")
	o:Message(15, "chat 7b: message")
	n:Say("chat 8: say after Ding")
	o:SetLevel(o:GetLevel() + 1)
	n:Say("chat 9: say after SetLevel")
	o:SetLevel(o:GetLevel() - 1)
	n:Say("chat 10: end")
end

function M.api(e, what)
	local o, n = e.other, e.self
	if what == "client" then
		methods("client", o, L.client)
		methods_args("client", o, o, n, L.client_args)
		methods("entity(client)", o, L.entity)
	elseif what == "mob" then
		methods("mob(npc)", n, L.mob)
		methods_args("mob(npc)", n, o, n, L.mob_args)
		methods("mob(client)", o, L.mob)
		methods_args("mob(client)", o, o, n, L.mob_args)
	elseif what == "npc" then
		methods("npc", n, L.npc)
		methods_args("npc", n, o, n, L.npc_args)
		methods("entity(npc)", n, L.entity)
	elseif what == "eq" then
		for _, name in ipairs(L.eq) do
			-- the uptime of the zone is when the probe ran
			if name ~= "get_zone_uptime" then
				dq.call("eq." .. name, function() return eq[name]() end)
			end
		end
		for _, spec in ipairs(L.eq_args) do
			local name, a = spec:match("^([^|]+)|(.*)$")
			dq.call("eq." .. name .. "(" .. a .. ")", function()
				local t, c = args_of(a, o, n)
				return eq[name](unpack(t, 1, c))
			end)
		end
	end
end

return M
