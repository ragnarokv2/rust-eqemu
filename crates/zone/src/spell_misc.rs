//! Small spell effects of `Mob::SpellEffect`: SE_CurrentEndurance 189 / SE_CurrentEnduranceOnce 198,
//! SE_Levitate 57 (and its fade), SE_ModelSize 89 / SE_ChangeHeight 298.

use crate::Server;

/// `AppearanceType::FlyMode`, `AppearanceType::Size`
const AT_FLY_MODE: u16 = 19;
const AT_SIZE: u16 = 29;
/// `GravityBehavior::Levitating`, `LevitateWhileRunning`
const LEVITATING: u32 = 2;
const LEVITATE_WHILE_RUNNING: u32 = 5;
const SE_LEVITATE: i32 = 57;

impl Server {
    /// A client's endurance changes by the effect value (a buff does it on landing, the regen is the bonus).
    pub(crate) fn endurance_effect(&mut self, target: u16, amount: i64) {
        if let Some(c) = self.entity.clients.get_mut(&target) {
            let end = c.endurance.saturating_add(amount);
            c.set_endurance(end);
        }
    }

    /// SE_Levitate: everybody sees the target float; a limit value of 1 levitates while running.
    pub(crate) fn levitate_effect(&mut self, target: u16, limit: i32) {
        let how = if limit == 1 {
            LEVITATE_WHILE_RUNNING
        } else {
            LEVITATING
        };
        self.send_appearance(target, AT_FLY_MODE, how, true);
    }

    /// The `SE_Levitate` case of the buff reapplication in `Client::CompleteConnect` (upstream client_packet.cpp:701-725): in a
    /// zone that cannot be levitated in, the levitate buffs fade with a red line per Levitate effect of the first one (a GM keeps them,
    /// told so); otherwise the float is shown again to the others.
    pub(crate) fn restore_levitate_buffs(&mut self, id: u16) {
        // (buff slot, limit) for every SE_Levitate effect slot of every buff, in buff order
        let spells: Vec<(usize, i32)> = self.entity.mob_ref(id).map_or_else(Vec::new, |m| {
            m.buffs
                .slots
                .iter()
                .enumerate()
                .filter_map(|(j, b)| b.as_ref().map(|b| (j, b)))
                .flat_map(|(j, b)| {
                    // every SE_Levitate slot of the spell, as the C++ effect loop
                    self.spells
                        .get(b.row.spell_id)
                        .into_iter()
                        .flat_map(move |s| {
                            (0..s.formula.effect_id.len())
                                .filter(|&i| s.formula.effect_id[i] == SE_LEVITATE)
                                .map(move |i| (j, s.limit_value[i]))
                        })
                })
                .collect()
        });
        let mut faded = None;
        for (slot, limit) in spells {
            // after the fade only the rest of that buff's effect loop runs (its spell data stays valid in the C++)
            if faded.is_some_and(|f| f != slot) {
                return;
            }
            let can = self.zone.as_ref().is_none_or(|z| z.can_levitate);
            let gm = self.entity.clients.get(&id).is_some_and(|c| c.pp.gm != 0);
            if !can {
                if !gm {
                    self.send_appearance(id, AT_FLY_MODE, 0, true);
                    self.buff_fade_by_effect(id, SE_LEVITATE, None);
                    if let Some(c) = self.cl(id) {
                        c.message(
                            crate::worldserver::chat::RED,
                            "You can't levitate in this zone.",
                        );
                    }
                    // BuffFadeByEffect took every levitate buff: later buffs fail IsValidSpell
                    faded = Some(slot);
                    continue;
                }
                if let Some(c) = self.cl(id) {
                    c.message(
                        crate::worldserver::chat::WHITE,
                        "Your GM flag allows you to levitate in this zone.",
                    );
                }
            }
            let how = if limit == 1 {
                LEVITATE_WHILE_RUNNING
            } else {
                LEVITATING
            };
            // SendAppearancePacket(FlyMode, how, true, true): the others only, the client has its own
            self.send_appearance(id, AT_FLY_MODE, how, false);
        }
    }

    /// (Mob::AffectedBySpellExcludingSlot(slot, SE_Levitate): the `other` check)
    /// `BuffFadeBySlot`'s SE_Levitate: the float ends unless another buff levitates (`slot` is gone already).
    pub(crate) fn levitate_faded(&mut self, target: u16) {
        let other = self.entity.mob_ref(target).is_some_and(|m| {
            m.buffs.slots.iter().flatten().any(|b| {
                self.spells
                    .get(b.row.spell_id)
                    .is_some_and(|s| s.formula.effect_id.contains(&SE_LEVITATE))
            })
        });
        if !other {
            self.send_appearance(target, AT_FLY_MODE, 0, true);
        }
    }

    /// `Mob::ChangeSize`
    pub(crate) fn change_size(&mut self, id: u16, size: f32, unrestricted: bool) {
        let pet = self.entity.npcs.get(&id).is_some_and(|n| n.pet.is_some());
        let client = self.entity.clients.contains_key(&id);
        let mut s = size.clamp(1.0, 255.0);
        if !unrestricted && (client || pet) {
            s = size.clamp(3.0, 15.0);
        }
        if let Some(n) = self.entity.npcs.get_mut(&id) {
            n.size = s;
        } else if let Some(c) = self.entity.clients.get_mut(&id) {
            c.size = s;
        } else {
            return;
        }
        self.send_appearance(id, AT_SIZE, s as u32, true);
    }

    /// SE_ModelSize / SE_ChangeHeight: a percent of the size, at most two steps from the base size; a
    /// value of 0 or 100 on SE 89 sets the limit value as the size.
    pub(crate) fn model_size_effect(&mut self, target: u16, effect: i32, value: i64, limit: i32) {
        let (size, base) = if let Some(n) = self.entity.npcs.get(&target) {
            (n.size, n.npc_type.size)
        } else if let Some(c) = self.entity.clients.get(&target) {
            (
                c.size,
                crate::npc::race_gender_default_height(i32::from(c.race), i32::from(c.gender)),
            )
        } else {
            return;
        };
        if value != 0 && value != 100 {
            let modify = value as f32 / 100.0;
            let max_mod = base * modify * modify;
            if (size <= base && size > max_mod)
                || (size >= base && size < max_mod)
                || (size <= base && max_mod > 1.0)
                || (size >= base && max_mod < 1.0)
            {
                self.change_size(target, size * modify, false);
            }
        } else if effect == 89 && limit != 0 {
            self.change_size(target, limit as f32, false);
        }
    }
}
