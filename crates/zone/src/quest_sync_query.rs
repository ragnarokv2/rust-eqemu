//! The script reads that change the zone and so run on the zone thread while the script waits
//! (`QuestHost::mob_query_mut`, `Back::AskMut`): the spell numbers that roll the zone's random numbers
//! (`GetActSpellDamage` ...), the hate of a spell, the immunity check (which sends its messages).
//! The C++ runs them in the script's call, so each draw takes its turn in the zone's random stream.

use crate::Server;

impl Server {
    /// `QuestHost::mob_query_mut`: `a` are the numbers of the Lua call (an entity argument as its id, 0 for none).
    pub(crate) fn quest_mob_query_mut(&mut self, id: u16, key: &str, a: [f64; 4]) -> Option<f64> {
        let spell = self.spells.get(u16::try_from(a[0] as i64).ok()?)?.clone();
        let (value, other) = (a[1] as i64, u16::try_from(a[2] as i64).unwrap_or(0));
        Some(match key {
            "GetActSpellDamage" => self.act_spell_damage(id, &spell, value, other) as f64,
            "GetActDoTDamage" => self.act_dot_damage(id, &spell, value, other) as f64,
            "GetActSpellHealing" => self.act_spell_healing(id, &spell, value, other) as f64,
            "GetActReflectedSpellDamage" => {
                self.act_reflected_spell_damage(id, &spell, value, a[2] as i64 as i32) as f64
            }
            // (spell_id[, is_proc]): the target is none
            "CheckAggroAmount" => self.check_aggro_amount(id, &spell, 0, a[1] != 0.0) as f64,
            // (spell_id[, heal_possible])
            "CheckHealAggroAmount" => self.check_heal_aggro_amount(id, &spell, 0, value) as f64,
            // `mob:IsImmuneToSpell(spell_id, caster)`
            "IsImmuneToSpell" => {
                let caster = u16::try_from(a[1] as i64).unwrap_or(0);
                f64::from(u8::from(self.is_immune_to_spell(caster, id, &spell)))
            }
            _ => return None,
        })
    }
}

#[cfg(test)]
mod tests {
    use eq_quest_lua::Event;

    use crate::client::{Client, ClientState, ConnState};
    use crate::random::Scripted;

    /// A script's `GetActSpellDamage` runs on the zone thread in the script's own call order: the two
    /// calls of one event take the next two draws of the zone's random numbers (a critical chance of 50:
    /// a draw of 99 misses, a draw of 0 hits), and the answers come back to the script.
    #[tokio::test]
    async fn a_synchronous_read_takes_its_turn_in_the_zone_random_stream() {
        crate::timer::set_for_test(0);
        let (mut s, _) = crate::itest::server(
            0,
            crate::itest::dead_db(),
            vec![crate::itest::test_zone_row()],
        );
        s.zone = Some(crate::zone::Zone::new(
            &s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0,
        ));
        let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
        c.client_state = ClientState::Connected;
        c.conn_state = ConnState::ClientConnectFinished;
        c.class_ = 5;
        c.level = 30;
        let cid = s.entity.add_client(c);
        // a nuke, and a buff of the caster: SE_SpellCritChance 50 and SE_SpellCritDmgIncrease 50
        let nuke = eq_db_repos::tables::spells_new::SpellsNew {
            id: 10,
            ..Default::default()
        };
        let mut nuke = crate::spell_data::SpellData::from_row(nuke, 10);
        nuke.formula.effect_id = [254; 12];
        nuke.formula.detrimental = true;
        nuke.formula.target_type = 5;
        s.spells.insert_for_test(nuke);
        let mut buff = crate::spell_data::SpellData::from_row(Default::default(), 900);
        buff.formula.effect_id = [254; 12];
        buff.formula.effect_id[0] = 170;
        buff.formula.formula[0] = 100;
        buff.formula.base_value[0] = 50;
        buff.formula.effect_id[1] = 155;
        buff.formula.formula[1] = 100;
        buff.formula.base_value[1] = 50;
        buff.formula.buff_duration = 50;
        s.spells.insert_for_test(buff);
        let buffs = s.buffs_mut(cid).unwrap();
        buffs.slots.push(Some(crate::buffs::Buff {
            row: eq_db_repos::tables::character_buffs::CharacterBuffs {
                spell_id: 900,
                caster_level: 30,
                ticsremaining: 50,
                ..Default::default()
            },
            caster: 0,
        }));
        s.zone.as_mut().unwrap().spawns.random = Box::new(Scripted::new(&[99.0, 0.0]));
        let dir = std::env::temp_dir().join(format!("zz_sync_query_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("global")).unwrap();
        std::fs::write(
            dir.join("global/player.lua"),
            "function event_say(e)
               e.self:SetEntityVariable('before', 'yes')
               local a = e.self:GetActSpellDamage(10, -100, 0)
               local b = e.self:GetActSpellDamage(10, -100, 0)
               e.self:SetEntityVariable('answers', a .. ',' .. b)
             end",
        )
        .unwrap();
        s.quests = Some(std::sync::Arc::new(crate::quest::Quests::start(
            vec![dir.clone()],
            vec![],
            "qeynos2",
            0,
            s.spells.valid(),
            std::collections::HashMap::new(),
            (2, 0, "North Qeynos".into()),
            None,
        )));
        s.quest_event_player(Event::Say, cid, "x");
        let var = |k: &str| s.quest_prox.npc_vars.get(&(cid, k.to_string())).cloned();
        assert_eq!(var("answers").as_deref(), Some("-100,-150"));
        assert_eq!(var("before").as_deref(), Some("yes"));
        s.quests = None;
        let _ = std::fs::remove_dir_all(dir);
    }
}
