//! The spell type settings a client has for itself (`Client::m_bot_spell_settings`, zone/client_bot.cpp:233): the
//! delay and the two thresholds bots read when they cast on the client (`Bot::GetUltimateSpellType*`), kept by
//! `^spelldelays`, `^spellminthresholds` and `^spellmaxthresholds`, loaded and saved with the character
//! (`BotDatabase::LoadBotSettings` / `SaveBotSettings` for a client, bot_database.cpp:2255, 2319).

use eq_db_repos::tables::bot_settings::BotSettings;

use super::spells::names;
use super::spells::settings::{SpellSettings, category};
use super::spells::types as t;
use crate::Server;

/// `Client::GetDefaultSpellTypeDelay` (client_bot.cpp:367)
pub fn default_delay(spell_type: u16) -> u16 {
    match spell_type {
        t::VERY_FAST_HEALS | t::PET_VERY_FAST_HEALS => 1500,
        t::FAST_HEALS | t::PET_FAST_HEALS => 2500,
        t::GROUP_HEALS | t::REGULAR_HEAL | t::PET_REGULAR_HEALS => 4000,
        t::COMPLETE_HEAL | t::GROUP_COMPLETE_HEALS | t::PET_COMPLETE_HEALS => 8000,
        t::GROUP_HOT_HEALS | t::HOT_HEALS | t::PET_HOT_HEALS => 22000,
        t::CURE => 2000,
        t::GROUP_CURES => 3000,
        t::PET_CURES => 5000,
        _ => 100,
    }
}

/// `Client::GetDefaultSpellTypeMinThreshold` (client_bot.cpp:398): 0 for every type
pub fn default_min_threshold(_spell_type: u16) -> u8 {
    0
}

/// `Client::GetDefaultSpellTypeMaxThreshold` (client_bot.cpp:405) for a client of `class`
pub fn default_max_threshold(spell_type: u16, class: u8) -> u8 {
    // Class::Necromancer, Class::Shaman
    let caster = matches!(class, 11 | 10);
    match spell_type {
        t::VERY_FAST_HEALS | t::PET_VERY_FAST_HEALS => 25,
        t::FAST_HEALS | t::PET_FAST_HEALS => 40,
        t::GROUP_HEALS | t::REGULAR_HEAL | t::PET_REGULAR_HEALS => 60,
        t::COMPLETE_HEAL | t::GROUP_COMPLETE_HEALS | t::PET_COMPLETE_HEALS => {
            if caster {
                55
            } else {
                80
            }
        }
        t::GROUP_HOT_HEALS | t::HOT_HEALS | t::PET_HOT_HEALS => {
            if caster {
                70
            } else {
                90
            }
        }
        _ => 100,
    }
}

/// `Client::GetDefaultBotSettings(setting_type, spell_type)` for the categories a client has
fn default_of(category_id: u8, spell_type: u16, class: u8) -> i32 {
    match category_id {
        category::SPELL_DELAY => i32::from(default_delay(spell_type)),
        category::SPELL_MIN_THRESHOLD => i32::from(default_min_threshold(spell_type)),
        category::SPELL_MAX_THRESHOLD => i32::from(default_max_threshold(spell_type, class)),
        _ => 0,
    }
}

/// `Client::LoadDefaultBotSettings`: one entry per spell type with the delay and the thresholds (the other fields stay 0)
pub fn default_settings(class: u8) -> Vec<SpellSettings> {
    (t::START..=t::END)
        .map(|i| SpellSettings {
            spell_type: i,
            delay: default_delay(i),
            min_threshold: default_min_threshold(i),
            max_threshold: default_max_threshold(i, class),
            hold: false,
            resist_limit: 0,
            aggro_check: false,
            min_mana_pct: 0,
            max_mana_pct: 0,
            min_hp_pct: 0,
            max_hp_pct: 0,
            idle_priority: 0,
            engaged_priority: 0,
            pursue_priority: 0,
            ae_or_group_target_count: 0,
            announce_cast: 0,
        })
        .collect()
}

impl Server {
    /// `Client::LoadDefaultBotSettings` and `BotDatabase::LoadBotSettings(client)` (client_packet.cpp:1542):
    /// the defaults, then the saved rows of the character (stance 0).
    pub async fn client_load_bot_settings(&mut self, id: u16) {
        let Some((cid, class)) = self.cl(id).map(|c| (c.character_id, c.class_)) else {
            return;
        };
        let mut list = default_settings(class);
        if let Ok(mut conn) = self.db.conn().await
            && let Ok(rows) = self
                .db
                .repo::<BotSettings>()
                .get_where(
                    &mut conn,
                    &format!("`character_id` = {cid} AND `stance` = 0"),
                )
                .await
        {
            for e in rows {
                if let Some(s) = list.get_mut(usize::from(e.setting_id)) {
                    s.set(e.setting_type, e.value);
                }
            }
        }
        if let Some(c) = self.cl(id) {
            c.bot_spell_settings = list;
        }
    }

    /// `BotDatabase::SaveBotSettings(client)` (bot_database.cpp:2319): the character's rows are deleted and the
    /// delays and thresholds that differ from their defaults written.
    pub async fn client_save_bot_settings(&mut self, id: u16) -> bool {
        let Some((cid, class, list)) = self
            .cl(id)
            .map(|c| (c.character_id, c.class_, c.bot_spell_settings.clone()))
        else {
            return false;
        };
        if list.is_empty() {
            return true;
        }
        let mut rows = Vec::new();
        for c in category::SPELL_DELAY..=category::SPELL_MAX_THRESHOLD {
            for x in t::START..=t::END {
                let value = list
                    .get(usize::from(x))
                    .and_then(|s| s.get(c))
                    .unwrap_or_default();
                if value != default_of(c, x, class) {
                    rows.push(BotSettings {
                        character_id: cid,
                        bot_id: 0,
                        stance: 0,
                        setting_id: x,
                        setting_type: c,
                        value,
                        category_name: names::category_short_name(c).to_string(),
                        setting_name: names::spell_type_name(x).to_string(),
                    });
                }
            }
        }
        // queued behind the character's other saves (the zone loop waits for no query of Client::Save)
        self.writer
            .submit(cid, move |db| {
                let rows = rows.clone();
                async move {
                    let r = async {
                        let mut conn = db.conn().await?;
                        let repo = db.repo::<BotSettings>();
                        let theirs = format!("`character_id` = {cid} AND `stance` = 0");
                        repo.delete_where(&mut conn, &theirs).await?;
                        if !rows.is_empty() {
                            repo.replace_many(&mut conn, &rows).await?;
                        }
                        Ok::<_, mysql_async::Error>(())
                    }
                    .await;
                    crate::db::ok(r, "SaveBotSettings");
                }
            })
            .await;
        true
    }
}

#[cfg(test)]
mod save_tests {
    use super::*;
    use crate::itest::{dead_db, server};

    /// Client::Save runs on the zone loop, and at a zoning every client waits for it: the settings rows are
    /// queued behind the character's other saves, not written by the loop.
    #[tokio::test]
    async fn saving_the_settings_does_not_wait_for_the_database() {
        let (mut s, _rx) = server(0, dead_db(), vec![]);
        s.writer.set_sync(false);
        let id = s.client_new("127.0.0.1:1".parse().unwrap());
        let c = s.cl(id).unwrap();
        c.character_id = 7;
        c.bot_spell_settings = default_settings(c.class_);
        assert!(s.client_save_bot_settings(id).await);
        assert_eq!(s.writer.submitted(7), 1);
    }
}
