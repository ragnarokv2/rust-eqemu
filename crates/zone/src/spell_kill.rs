//! `Mob::TrySpellOnKill` (SE_ProcOnKillShot 360, SE_ProcOnSpellKillShot 365) and `Mob::TrySpellOnDeath`
//! (SE_SpellOnDeath 361): a killer fires spells on itself, a dying mob does before it dies.
//! Kept C++ quirks: the item and buff kill procs use the resist difficulty of the AA bonus's spell (nothing
//! here rolls it: the spell is cast on the caster itself); a buff's death spell is stored (limit, base), an
//! AA's and an item's (base, limit). Not ported: the item bonuses' kill procs of the AA bonus's slot.

use crate::Server;

impl Server {
    /// `Mob::TrySpellOnKill(level, spell_id)` for `id` (the killer).
    pub(crate) async fn try_spell_on_kill(
        &mut self,
        id: u16,
        killed_level: u8,
        spell_id: Option<u16>,
    ) {
        // the killing spell's own kill shot
        if let Some(sp) = spell_id.and_then(|s| self.spells.get(s).cloned()) {
            for i in 0..sp.formula.effect_id.len() {
                if sp.formula.effect_id[i] != 365 {
                    continue;
                }
                let limit = sp.limit_value[i];
                if self.valid_spell(limit)
                    && sp.formula.max_value[i] <= i32::from(killed_level)
                    && self.roll_percent(i64::from(sp.formula.base_value[i]))
                {
                    Box::pin(self.spell_on_target(id, id, limit as u16)).await;
                }
            }
        }
        let Some(m) = self.spell_mob(id) else { return };
        let level = i32::from(killed_level);
        let owner_level = i32::from(m.level);
        let mut casts = vec![];
        for (set, aa) in [
            (m.aabonuses.spell_on_kill, true),
            (m.itembonuses.spell_on_kill, false),
            (m.spellbonuses.spell_on_kill, false),
        ] {
            for e in (0..36).step_by(3) {
                // the AA bonus keeps -1 for "level - 15 of the owner, at least 0"
                let min = if aa && set[e + 2] == -1 {
                    (owner_level - 15).max(0)
                } else {
                    set[e + 2]
                };
                if set[e] != 0 && self.valid_spell(set[e]) && level >= min {
                    casts.push((set[e], set[e + 1]));
                }
            }
        }
        for (spell, chance) in casts {
            if self.roll_percent(i64::from(chance)) {
                Box::pin(self.spell_on_target(id, id, spell as u16)).await;
            }
        }
    }

    /// `Mob::TrySpellOnDeath`: the death spells fire on the dying mob; it always returns false (the mob
    /// dies), and with `Spells:BuffsFadeOnDeath` its buffs go.
    pub(crate) async fn try_spell_on_death(&mut self, id: u16) {
        let Some(m) = self.spell_mob(id) else { return };
        let client = self.entity.clients.contains_key(&id);
        let (aa, item, buff) = (
            m.aabonuses.spell_on_death,
            m.itembonuses.spell_on_death,
            m.spellbonuses.spell_on_death,
        );
        if (!client && item[0] == 0 && buff[0] == 0)
            || (client && aa[0] == 0 && item[0] == 0 && buff[0] == 0)
        {
            return;
        }
        let mut casts = vec![];
        for i in (0..24).step_by(2) {
            if client && aa[i] != 0 && self.valid_spell(aa[i]) {
                casts.push((aa[i], aa[i + 1]));
            }
            if item[i] != 0 && self.valid_spell(item[i]) {
                casts.push((item[i], item[i + 1]));
            }
            if buff[i] != 0 && self.valid_spell(buff[i]) {
                casts.push((buff[i], buff[i + 1]));
            }
        }
        // shortcut: C++ casts these with `SpellFinished(spell, this)` (mob.cpp:6599-6630); `spell_on_target` lands them on the caster
        // alone: a caster-centred area death spell reaches nobody else. `apply_damage` guards the hit a death spell deals to its dying
        // caster
        for (spell, chance) in casts {
            if self.roll_percent(i64::from(chance)) {
                Box::pin(self.spell_on_target(id, id, spell as u16)).await;
            }
        }
        if self.rules.b("Spells:BuffsFadeOnDeath") {
            self.fade_non_persist_buffs(id);
        }
    }
}
