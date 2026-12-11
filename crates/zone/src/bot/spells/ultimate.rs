//! `Bot::GetUltimateSpellType*` (bot.cpp:11261, 13261-13348): which character's spell type settings apply to a cast
//! on a target (a pet's owner, or the target itself for the types that use its settings), and `Bot::PrecastChecks`
//! (bot.cpp:9524).

use super::settings::{Defaults, SpellSettings};
use super::types as t;
use crate::Server;

/// The holder of the settings a cast reads: a bot (entity id) or a client, whose settings are the class defaults.
// shortcut: a client has no stored spell type settings in the port, so its settings are the Balanced stance defaults
// for its class (what `Client::LoadDefaultBotSettings` gives before any `^` command changes them); give clients their
// own storage when the client side of the bot commands exists.
enum Holder {
    Bot(u16),
    Client(u8),
}

impl Server {
    /// The settings of `spell_type` on the holder: a bot's own, a client's defaults.
    fn bot_settings_of(&self, holder: &Holder, spell_type: u16) -> Option<SpellSettings> {
        match *holder {
            Holder::Bot(id) => self
                .entity
                .npcs
                .get(&id)?
                .bot
                .as_deref()?
                .spell_ai
                .type_setting(spell_type)
                .cloned(),
            Holder::Client(class) => Defaults {
                class,
                rules: &self.rules,
                in_combat_buff_held: false,
            }
            .spell_settings(crate::bot::stance::BALANCED)
            .into_iter()
            .find(|s| s.spell_type == spell_type),
        }
    }

    fn bot_holder(&self, id: u16) -> Option<Holder> {
        if self.entity.npcs.get(&id).is_some_and(|n| n.bot.is_some()) {
            return Some(Holder::Bot(id));
        }
        self.spell_mob(id)
            .filter(|_| self.entity.clients.contains_key(&id))
            .map(|m| Holder::Client(m.class))
    }

    /// The holder and type of `GetUltimateSpellType*`: a pet's owner (with the pet type of the spell type), the
    /// target for the types that use the target's settings, else the bot itself.
    fn bot_ultimate(&self, bot: u16, spell_type: u16, tar: Option<u16>) -> (Holder, u16) {
        if self.bot_target_validation(bot, tar)
            && let Some(tar) = tar
        {
            if let Some(h) = self.pet_owner_of(tar).and_then(|o| self.bot_holder(o)) {
                return (h, t::pet_type(spell_type));
            }
            if t::uses_target_settings(spell_type)
                && let Some(h) = self.bot_holder(tar)
            {
                return (h, spell_type);
            }
        }
        (Holder::Bot(bot), spell_type)
    }

    fn bot_ultimate_setting<T: Default>(
        &self,
        bot: u16,
        spell_type: u16,
        tar: Option<u16>,
        f: impl Fn(&SpellSettings) -> T,
    ) -> T {
        let (h, ty) = self.bot_ultimate(bot, spell_type, tar);
        self.bot_settings_of(&h, ty)
            .map(|s| f(&s))
            .unwrap_or_default()
    }

    /// `Bot::GetUltimateSpellTypeHold`: only a bot that owns the pet gives its setting.
    pub fn bot_ultimate_hold(&self, bot: u16, spell_type: u16, tar: Option<u16>) -> bool {
        let owner_bot = tar
            .filter(|&x| self.bot_target_validation(bot, Some(x)))
            .and_then(|x| self.pet_owner_of(x))
            .filter(|o| self.entity.npcs.get(o).is_some_and(|n| n.bot.is_some()));
        let (id, ty) = match owner_bot {
            Some(o) => (o, t::pet_type(spell_type)),
            None => (bot, spell_type),
        };
        self.bot_settings_of(&Holder::Bot(id), ty)
            .is_some_and(|s| s.hold)
    }

    /// `Bot::GetUltimateSpellTypeDelay`
    pub fn bot_ultimate_delay(&self, bot: u16, spell_type: u16, tar: Option<u16>) -> u16 {
        self.bot_ultimate_setting(bot, spell_type, tar, |s| s.delay)
    }

    /// `Bot::GetUltimateSpellTypeMinThreshold`
    pub fn bot_ultimate_min_threshold(&self, bot: u16, spell_type: u16, tar: Option<u16>) -> u8 {
        self.bot_ultimate_setting(bot, spell_type, tar, |s| s.min_threshold)
    }

    /// `Bot::GetUltimateSpellTypeMaxThreshold`
    pub fn bot_ultimate_max_threshold(&self, bot: u16, spell_type: u16, tar: Option<u16>) -> u8 {
        self.bot_ultimate_setting(bot, spell_type, tar, |s| s.max_threshold)
    }

    /// `Bot::GetUltimateSpellTypeRecastCheck`: whether the type's recast timer of the holder has run out (a client's
    /// has no timer here, so it is always ready).
    pub fn bot_ultimate_recast_check(&self, bot: u16, spell_type: u16, tar: Option<u16>) -> bool {
        let (h, ty) = self.bot_ultimate(bot, spell_type, tar);
        match h {
            Holder::Bot(id) => self
                .entity
                .npcs
                .get(&id)
                .and_then(|n| n.bot.as_deref())
                .is_none_or(|b| {
                    b.spell_ai
                        .spell_type_recast_check(ty, crate::timer::current_time())
                }),
            Holder::Client(_) => true,
        }
    }

    /// `Bot::PrecastChecks` (bot.cpp:9524): the hold, the mana and HP limits, the type's recast timer and the
    /// target's HP thresholds.
    pub fn bot_precast_checks(&mut self, bot: u16, tar: u16, spell_type: u16) -> bool {
        if !self.bot_target_validation(bot, Some(tar)) {
            return false;
        }
        let now = crate::timer::current_time();
        let (commanded, pulling) = self
            .entity
            .npcs
            .get(&bot)
            .and_then(|n| n.bot.as_deref())
            .map_or((false, false), |b| {
                (b.spell_ai.commanded_spell, b.spell_ai.pulling_spell)
            });
        if self.bot_ultimate_hold(bot, spell_type, Some(tar)) {
            if !commanded {
                let delay = self.rules.i("Bots:AICastSpellTypeHeldDelay") as u32;
                if let Some(b) = self
                    .entity
                    .npcs
                    .get_mut(&bot)
                    .and_then(|n| n.bot.as_deref_mut())
                {
                    b.spell_ai.set_spell_type_ai_timer(spell_type, delay, now);
                }
            }
            return false;
        }
        if pulling && t::is_pulling(spell_type) {
            return true;
        }
        let Some(s) = self
            .entity
            .npcs
            .get(&bot)
            .and_then(|n| n.bot.as_deref())
            .and_then(|b| b.spell_ai.type_setting(spell_type))
            .cloned()
        else {
            return false;
        };
        // `GetManaRatio`: 100 for no maximum mana
        let mana = self.entity.mob_ref(bot).map_or(100.0, |m| {
            if m.max_mana == 0 {
                100.0
            } else {
                m.mana as f32 / m.max_mana as f32 * 100.0
            }
        });
        if !(f32::from(s.min_mana_pct)..=f32::from(s.max_mana_pct)).contains(&mana) {
            return false;
        }
        // EQ::ValueWithin(GetHPRatio(), min, max) compares the float
        if !(f32::from(s.min_hp_pct)..=f32::from(s.max_hp_pct))
            .contains(&self.bot_hp_ratio_f32(bot))
        {
            return false;
        }
        if !self.bot_ultimate_recast_check(bot, spell_type, Some(tar)) {
            return false;
        }
        if matches!(spell_type, t::MEZ | t::AE_MEZ) {
            return true;
        }
        (self.bot_ultimate_min_threshold(bot, spell_type, Some(tar))
            ..=self.bot_ultimate_max_threshold(bot, spell_type, Some(tar)))
            .contains(&self.bot_hp_ratio_for_spell_type(bot, spell_type, tar))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bot::spells::casting::tests::world;

    /// bot.cpp:9524-9575: a held type fails; mana, HP and the target's thresholds are ranges; Mez skips the thresholds.
    #[tokio::test]
    async fn precast_checks() {
        let (mut s, bot, npc, owner) = world().await;
        s.entity.npcs.get_mut(&npc).unwrap().current_hp = 50;
        s.entity.npcs.get_mut(&npc).unwrap().max_hp = 100;
        let set = |s: &mut Server, c, ty, v| {
            s.entity
                .npcs
                .get_mut(&bot)
                .unwrap()
                .bot
                .as_deref_mut()
                .unwrap()
                .spell_ai
                .set_type_setting(c, ty, v)
        };
        use crate::bot::spells::settings::category as c;
        set(&mut s, c::SPELL_HOLD, t::NUKE, 0);
        set(&mut s, c::SPELL_MIN_THRESHOLD, t::NUKE, 0);
        set(&mut s, c::SPELL_MAX_THRESHOLD, t::NUKE, 100);
        set(&mut s, c::SPELL_TYPE_MIN_MANA_PCT, t::NUKE, 0);
        set(&mut s, c::SPELL_TYPE_MAX_MANA_PCT, t::NUKE, 100);
        set(&mut s, c::SPELL_TYPE_MIN_HP_PCT, t::NUKE, 0);
        set(&mut s, c::SPELL_TYPE_MAX_HP_PCT, t::NUKE, 100);
        assert!(s.bot_precast_checks(bot, npc, t::NUKE));
        set(&mut s, c::SPELL_MAX_THRESHOLD, t::NUKE, 40);
        assert!(!s.bot_precast_checks(bot, npc, t::NUKE));
        set(&mut s, c::SPELL_MAX_THRESHOLD, t::MEZ, 40);
        // Mez skips the thresholds (its own mana and HP limits are still the defaults')
        let mez = s.bot_precast_checks(bot, npc, t::MEZ);
        assert_eq!(
            mez,
            !s.bot_ultimate_hold(bot, t::MEZ, Some(npc))
                && s.bot_ultimate_recast_check(bot, t::MEZ, Some(npc))
                && mez
        );
        set(&mut s, c::SPELL_MAX_THRESHOLD, t::NUKE, 100);
        set(&mut s, c::SPELL_HOLD, t::NUKE, 1);
        assert!(!s.bot_precast_checks(bot, npc, t::NUKE));
        // a heal on the owner reads the client's (default) settings
        let d = s.bot_ultimate_delay(bot, t::REGULAR_HEAL, Some(owner));
        assert_eq!(
            d,
            s.bot_settings_of(&Holder::Client(1), t::REGULAR_HEAL)
                .unwrap()
                .delay
        );
    }
}
