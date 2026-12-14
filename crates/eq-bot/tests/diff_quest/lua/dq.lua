-- The probe helper of the quest differential (`DIFF_QUEST.md`): every line a script wants to compare is appended to a file
-- (`__PATH__`, one per stack) and the harness cuts the file into windows. Nothing here changes the zone.
local dq = {}
local path = "__PATH__"
local f
local seq = 0

function dq.log(s)
	if not f then f = io.open(path, "a") end
	seq = seq + 1
	f:write(s, "\n")
	f:flush()
end

local fmt

-- what an object is, by its own name: entity ids differ between the stacks, names do not
local function ud(v)
	local ok, n = pcall(function() return v:GetCleanName() end)
	if ok and n ~= nil then return "<mob " .. tostring(n) .. ">" end
	ok, n = pcall(function() return v:GetName() end)
	if ok and n ~= nil then
		local ok2, id = pcall(function() return v:GetID() end)
		return "<" .. tostring(n) .. "#" .. tostring(ok2 and id or "?") .. ">"
	end
	-- a hate list / close list: the entries it holds (C++ hands a userdata with `entries`, Rust a table)
	local ok3, n3 = pcall(function() return #v.entries end)
	if ok3 and n3 ~= nil then return "<list " .. tostring(n3) .. ">" end
	return "<userdata>"
end

fmt = function(v, depth)
	depth = depth or 0
	local t = type(v)
	if t == "nil" then return "nil" end
	if t == "number" then
		if v == math.floor(v) and math.abs(v) < 1e15 then return string.format("%d", v) end
		return string.format("%.2f", v)
	end
	if t == "boolean" then return tostring(v) end
	if t == "string" then return "'" .. v .. "'" end
	if t == "table" then
		if depth > 2 then return "{...}" end
		-- a list object of the Rust engine (`entries` only): the same line as the userdata of the C++ one
		if v.entries ~= nil and next(v, "entries") == nil and next(v) == "entries" then return "<list " .. tostring(#v.entries) .. ">" end
		local keys = {}
		for k in pairs(v) do keys[#keys + 1] = k end
		table.sort(keys, function(a, b) return tostring(a) < tostring(b) end)
		local parts = {}
		for _, k in ipairs(keys) do parts[#parts + 1] = tostring(k) .. "=" .. fmt(v[k], depth + 1) end
		return "{" .. table.concat(parts, ",") .. "}"
	end
	if t == "userdata" then return ud(v) end
	return "<" .. t .. ">"
end
dq.fmt = fmt

-- an event: the script, the handler and every field of the argument table
function dq.ev(tag, name, e)
	dq.log(tag .. " " .. name .. " " .. fmt(e))
end

-- one call, its result (or "ERR" and no more: the texts of the two stacks' errors are not behaviour)
local function pack(...) return { n = select("#", ...), ... } end

function dq.call(label, fn, ...)
	local r = pack(pcall(fn, ...))
	if not r[1] then
		-- what kind of error: a missing method, a call that does not fit, anything else (the texts differ by stack)
		local m = tostring(r[2])
		local kind = m:find("nil value", 1, true) and "nil" or ((m:find("overload", 1, true) or m:find("bad argument", 1, true)) and "args" or "other")
		dq.log(label .. " = ERR(" .. kind .. ")")
		return
	end
	local parts = {}
	for i = 2, r.n do parts[#parts + 1] = fmt(r[i]) end
	dq.log(label .. " = " .. (#parts == 0 and "(none)" or table.concat(parts, ", ")))
end

-- a timer that fires for the third time is stopped (on the object that raised it)
local tcount = {}
function dq.timer_guard(tag, e)
	local k = tag .. ":" .. tostring(e.timer)
	tcount[k] = (tcount[k] or 0) + 1
	if tcount[k] >= 3 then pcall(eq.stop_timer, e.timer, e.self) end
end

return dq
