-- the scenario's own script: every call whose return value a quest can use is printed, so that the two zones'
-- answers are compared as text
local function str(v)
	if v == nil then return "nil" end
	return tostring(v)
end

function event_say(e)
	local o = e.other
	if e.message:findi("hail") then
		e.self:Say("Greetings, " .. o:GetCleanName() .. ".")
	elseif e.message:findi("probe") then
		local r = {}
		r[#r + 1] = "level=" .. str(o:GetLevel())
		r[#r + 1] = "class=" .. str(o:GetClass()) .. "/" .. str(o:GetClassName())
		r[#r + 1] = "race=" .. str(o:GetRace()) .. "/" .. str(o:GetRaceName())
		r[#r + 1] = "deity=" .. str(o:GetDeity())
		r[#r + 1] = "exp=" .. str(o:GetEXP())
		r[#r + 1] = "aaexp=" .. str(o:GetAAEXP())
		r[#r + 1] = "gm=" .. str(o:GetGM())
		r[#r + 1] = "faction=" .. str(o:GetFaction(e.self))
		r[#r + 1] = "cfl262=" .. str(o:GetCharacterFactionLevel(262))
		r[#r + 1] = "mcfl262=" .. str(o:GetModCharacterFactionLevel(262))
		r[#r + 1] = "cfl9999=" .. str(o:GetCharacterFactionLevel(9999))
		r[#r + 1] = "has=" .. str(o:HasItem(18770)) .. "/" .. str(o:HasItem(1))
		r[#r + 1] = "count=" .. str(o:CountItem(13945)) .. "/" .. str(o:CountItem(18770))
		r[#r + 1] = "plat=" .. str(o:GetCarriedMoney()) .. "/" .. str(o:GetMoney(3, 0))
		r[#r + 1] = "take=" .. str(o:TakeMoneyFromPP(1000, true)) .. "/" .. str(o:TakeMoneyFromPP(99999999, true))
		r[#r + 1] = "hp=" .. str(o:GetHP()) .. "/" .. str(o:GetMaxHP())
		r[#r + 1] = "npc=" .. str(e.self:GetNPCTypeID()) .. "/" .. str(e.self:GetLevel()) .. "/" .. str(e.self:GetCleanName())
		r[#r + 1] = "con=" .. str(o:GetLevelCon(e.self:GetLevel()))
		r[#r + 1] = "distance=" .. str(math.floor(e.self:CalculateDistance(o:GetX(), o:GetY(), o:GetZ())))
		r[#r + 1] = "zone=" .. str(eq.get_zone_short_name()) .. "/" .. str(eq.get_zone_id())
		e.self:Say(table.concat(r, " "))
	end
end

function event_trade(e)
	local item_lib = require("items")
	local o = e.other
	local t = e.trade
	local r = {}
	r[#r + 1] = "coin=" .. str(t.platinum) .. "." .. str(t.gold) .. "." .. str(t.silver) .. "." .. str(t.copper)
	for i = 1, 4 do
		local inst = t["item" .. i]
		r[#r + 1] = "item" .. i .. "=" .. (inst.valid and (str(inst:GetID()) .. ":" .. str(inst:GetName()) .. ":" .. str(inst:GetCharges())) or "-")
	end
	-- the exact hand-in (item and coin) and the one that asks for more than was given
	r[#r + 1] = "check_more=" .. str(item_lib.check_turn_in(t, { item1 = 13945, item2 = 18770, platinum = 99 }))
	r[#r + 1] = "check=" .. str(item_lib.check_turn_in(t, { item1 = 13945, platinum = 5 }))
	r[#r + 1] = "summon=" .. str(o:SummonItem(13520)) .. "/" .. str(o:SummonItem(99999999))
	r[#r + 1] = "ding=" .. str(o:Ding())
	r[#r + 1] = "fac=" .. str(o:Faction(262, 13, 0)) .. "/" .. str(o:Faction(291, -7, 0))
	r[#r + 1] = "exp=" .. str(o:AddEXP(250)) .. "/" .. str(o:GetEXP())
	r[#r + 1] = "money=" .. str(o:AddMoneyToPP(4, 3, 2, 1, true))
	r[#r + 1] = "reward=" .. str(o:QuestReward(e.self, 7, 6, 5, 4, 13520, 50))
	r[#r + 1] = "after=" .. str(o:GetCarriedMoney()) .. "/" .. str(o:CountItem(13520)) .. "/" .. str(o:GetEXP())
	e.self:Say(table.concat(r, " "))
	item_lib.return_items(e.self, o, t)
end
