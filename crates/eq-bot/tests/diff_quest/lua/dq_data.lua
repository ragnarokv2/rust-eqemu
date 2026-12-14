-- Timers, signals, data buckets, spawns, quest globals and the events the player's own state raises. Every command logs
-- what it saw; what happens later (a timer, a signal) is logged by the event handlers.
local dq = require("dq")
local M = {}
local log = dq.log
local function r10(v) if type(v) ~= "number" then return v end return math.floor(v / 10 + 0.5) * 10 end

-- how many times each timer fired; a timer stops itself at 3 (the script's own `event_timer` of the probe NPC)
local fired = {}
M.fired = fired

function M.on_timer(e)
	local t = e.timer
	fired[t] = (fired[t] or 0) + 1
	log("timer fired " .. t .. " #" .. fired[t] .. " remaining=" .. dq.fmt(r10(eq.get_remaining_time(t))))
	if t == "t_bucket" then
		log("bucket after the wait: " .. dq.fmt(eq.get_data("b_exp")) .. " / " .. dq.fmt(eq.get_data("b_long")) .. " / remaining " .. dq.fmt(eq.get_data_remaining("b_long")))
	elseif t == "t_depop" then
		log("depop timer: spawned=" .. dq.fmt(eq.get_entity_list():GetNPCByNPCTypeID(99990003) ~= nil))
		eq.depop_all(99990003)
		log("depop timer after: spawned=" .. dq.fmt(eq.get_entity_list():GetNPCByNPCTypeID(99990003) ~= nil))
	end
	if fired[t] >= 3 or t == "t_once" or t == "t_bucket" or t == "t_depop" then
		eq.stop_timer(t)
	end
end

function M.timers(e)
	local o, n = e.other, e.self
	eq.set_timer("t_npc", 1500)
	eq.set_timer("t_once", 2500)
	eq.set_timer("t_pause", 1000)
	log("is_paused before: " .. dq.fmt(eq.is_paused_timer("t_pause")))
	eq.pause_timer("t_pause")
	log("is_paused after pause: " .. dq.fmt(eq.is_paused_timer("t_pause")))
	log("remaining: " .. dq.fmt(r10(eq.get_remaining_time("t_npc"))) .. " duration: " .. dq.fmt(eq.get_timer_duration("t_npc")))
	eq.set_timer("t_client", 2000, o)
	eq.set_timer("t_victim", 3000, eq.get_entity_list():GetNPCByNPCTypeID(99990002))
	eq.set_timer("t_stop", 1000)
	eq.stop_timer("t_stop")
	log("remaining of a stopped timer: " .. dq.fmt(r10(eq.get_remaining_time("t_stop"))))
	eq.set_timer("t_resume", 800)
	eq.pause_timer("t_resume")
	eq.resume_timer("t_resume")
	log("is_paused after resume: " .. dq.fmt(eq.is_paused_timer("t_resume")))
	eq.set_timer("t_replace", 60000)
	eq.set_timer("t_replace", 700)
	log("replaced duration: " .. dq.fmt(eq.get_timer_duration("t_replace")))
end

function M.signals(e)
	local o, n = e.other, e.self
	eq.signal(99990002, 7)
	eq.signal(99990002, 8, 1000)
	n:Signal(9)
	local v = eq.get_entity_list():GetNPCByNPCTypeID(99990002)
	if v then v:Signal(10) end
	o:Signal(11)
	log("signals sent")
end

function M.buckets(e)
	local o, n = e.other, e.self
	eq.set_data("b_exp", "short", "3s")
	eq.set_data("b_long", "long", "1h")
	eq.set_data("b_never", "forever")
	log("get now: " .. dq.fmt(eq.get_data("b_exp")) .. " / " .. dq.fmt(eq.get_data("b_long")) .. " / " .. dq.fmt(eq.get_data("b_never")) .. " / " .. dq.fmt(eq.get_data("b_missing")))
	log("expires: " .. dq.fmt(eq.get_data_expires("b_never")) .. " / remaining " .. dq.fmt(eq.get_data_remaining("b_never")) .. " / " .. dq.fmt(eq.get_data_remaining("b_long")) .. " / " .. dq.fmt(eq.get_data_remaining("b_exp")))
	o:SetBucket("c_one", "cv", "1h")
	n:SetBucket("n_one", "nv")
	log("client bucket: " .. dq.fmt(o:GetBucket("c_one")) .. " remaining " .. dq.fmt(o:GetBucketRemaining("c_one")) .. " / npc bucket " .. dq.fmt(n:GetBucket("n_one")))
	eq.set_data("b_over", "one")
	eq.set_data("b_over", "two", "30s")
	log("overwritten: " .. dq.fmt(eq.get_data("b_over")) .. " remaining " .. dq.fmt(eq.get_data_remaining("b_over")))
	eq.delete_data("b_never")
	log("deleted: " .. dq.fmt(eq.get_data("b_never")))
	o:DeleteBucket("c_one")
	log("client bucket deleted: " .. dq.fmt(o:GetBucket("c_one")))
	eq.set_timer("t_bucket", 5000)
end

function M.spawns(e)
	local o, n = e.other, e.self
	local s = eq.spawn2(99990003, 0, 0, n:GetX() + 6, n:GetY(), n:GetZ(), 90)
	log("spawn2: " .. dq.fmt(s) .. " h=" .. dq.fmt(s and s:GetHeading()) .. " lvl=" .. dq.fmt(s and s:GetLevel()))
	local u = eq.unique_spawn(99990003, 0, 0, n:GetX() + 7, n:GetY(), n:GetZ(), 0)
	log("unique_spawn while one exists: " .. dq.fmt(u))
	log("count: " .. dq.fmt(#eq.get_entity_list():GetNPCList().entries))
	eq.set_timer("t_depop", 3000)
end

function M.globals(e)
	local o, n = e.other, e.self
	eq.set_global("g_none", "v0", 0, "F")
	eq.set_global("g_npc", "v1", 1, "F")
	eq.set_global("g_char", "v2", 5, "F")
	eq.set_global("g_zone", "v3", 7, "F")
	eq.set_global("g_all", "v4", 7, "F")
	eq.set_global("g_expire", "v5", 7, "S3")
	eq.set_global("g_option", "v6", 3, "F")
	log("qglobals table of the event: " .. dq.fmt(qglobals))
	local q = eq.get_qglobals(n, o)
	log("get_qglobals after set: " .. dq.fmt(q))
	eq.delete_global("g_none")
	log("get_qglobals after delete: " .. dq.fmt(eq.get_qglobals(n, o)))
	eq.set_timer("t_globals", 5000)
	M._globals_pending = true
end

-- the next event of the same script sees the globals through the `qglobals` table
local base_timer = M.on_timer
function M.on_timer(e)
	if e.timer == "t_globals" then
		log("qglobals table at a later event: " .. dq.fmt(qglobals))
		eq.stop_timer("t_globals")
		return
	end
	base_timer(e)
end

function M.level(e)
	local o, n = e.other, e.self
	local lv = o:GetLevel()
	o:AddEXP(500000)
	log("level after a big AddEXP: " .. dq.fmt(o:GetLevel()) .. " exp " .. dq.fmt(o:GetEXP()))
	o:SetLevel(lv + 2)
	log("level after SetLevel: " .. dq.fmt(o:GetLevel()))
	o:SetLevel(lv)
	log("level back: " .. dq.fmt(o:GetLevel()))
end

function M.kill(e)
	local v = eq.get_entity_list():GetNPCByNPCTypeID(99990002)
	if v then v:Damage(e.other, 1000, 0, 1, false) end
end

function M.cast(e)
	local o, n = e.other, e.self
	log("casting spell __SPELL__ on the player")
	n:CastSpell(__SPELL__, o:GetID())
end

return M
