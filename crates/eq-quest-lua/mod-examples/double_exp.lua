-- Experience from kills, quest rewards and tasks counts twice. Deaths and resurrections stay as they are.
-- Alternate advancement (AA) experience is a separate hook (SetAAEXP) and is not changed.
local QUEST, KILL, TASK = 0, 2, 6

function SetEXP(e)
    local gained = e.set_exp - e.current_exp
    local from = e.exp_source
    if gained > 0 and (from == QUEST or from == KILL or from == TASK) then
        return { ignore_default = true, return_value = e.current_exp + gained * 2 }
    end
end
