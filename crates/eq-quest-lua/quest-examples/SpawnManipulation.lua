-- utils/scripts/Examples/SpawnManipulation.pl of EQEmu, as a Lua quest script.
-- An NPC that turns the spawn point 10842 of its zone off, on, or makes it spawn now, on being told
-- "despawn", "enable" or "spawn".

local function said(e, word)
	return string.find(string.lower(e.message), word, 1, true) ~= nil
end

function event_say(e)
	if said(e, "despawn") then
		eq.disable_spawn2(10842)
		e.self:Say("Yes sir!")
	elseif said(e, "enable") then
		eq.enable_spawn2(10842)
		e.self:Say("Yes sir!")
	elseif said(e, "spawn") then
		eq.spawn_from_spawn2(10842)
		e.self:Say("Yes sir!")
	end
end
