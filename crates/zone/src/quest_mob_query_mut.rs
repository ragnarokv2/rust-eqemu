//! The `Lua_Mob` reads whose answer changes the zone as it is worked out (a roll on the zone random, the
//! numhits of a focus): `GetActSpellDamage`, `GetActDoTDamage`, `GetActSpellHealing`,
//! `GetActReflectedSpellDamage`, `GetActSpellCost`, `CheckAggroAmount`, `CheckHealAggroAmount`,
//! `IsImmuneToSpell`, `ResistSpell`, `TryFinishingBlow`, `GetFcDamageAmtIncoming` and `GetWeaponDamage`,
//! answered from the `&mut Server` a quest ask gets.

use eq_formulas::spells::ResistOptions;
use eq_quest_lua::MobQuery;

use crate::Server;
use crate::combat::FormulaRandom;
use crate::spell_mods::FocusKind;

impl Server {
    /// `QuestHost::mob_query` for the keys above (None: another key)
    pub(crate) fn quest_mob_query_mut(&mut self, id: u16, q: MobQuery) -> Option<i64> {
        let spell = |s: &Self, sp: u32| {
            u16::try_from(sp)
                .ok()
                .and_then(|sp| s.spells.get(sp).cloned())
        };
        Some(match q {
            MobQuery::ActSpellDamage {
                spell: sp,
                value,
                target,
            } => {
                let sp = spell(self, sp)?;
                self.act_spell_damage(id, &sp, value, target as u16)
            }
            MobQuery::ActDotDamage {
                spell: sp,
                value,
                target,
            } => {
                let sp = spell(self, sp)?;
                self.act_dot_damage(id, &sp, value, target as u16)
            }
            MobQuery::ActSpellHealing {
                spell: sp,
                value,
                target,
            } => {
                let sp = spell(self, sp)?;
                self.act_spell_healing(id, &sp, value, target as u16)
            }
            MobQuery::ActReflectedSpellDamage {
                spell: sp,
                value,
                effectiveness,
            } => {
                let sp = spell(self, sp)?;
                self.act_reflected_spell_damage(id, &sp, value, effectiveness)
            }
            // Mob::GetActSpellCost (the full focus of a mana cost buff is not looked for)
            MobQuery::ActSpellCost { spell: sp, cost } => {
                let sp = spell(self, sp)?;
                let m = self.spell_mob(id)?;
                let z = self.zone.as_mut()?;
                let mut rng = FormulaRandom(z.spawns.random.as_mut());
                i64::from(self.rules.f().act_spell_cost(
                    &m,
                    sp.id,
                    &sp.formula,
                    cost,
                    false,
                    &mut rng,
                ))
            }
            // CheckAggroAmount(spell_id, nullptr, is_proc) / CheckHealAggroAmount(spell_id, nullptr, heal)
            MobQuery::CheckAggroAmount { spell: sp, is_proc } => {
                let sp = spell(self, sp)?;
                self.check_aggro_amount(id, &sp, 0, is_proc)
            }
            MobQuery::CheckHealAggroAmount { spell: sp, heal } => {
                let sp = spell(self, sp)?;
                self.check_heal_aggro_amount(id, &sp, 0, heal)
            }
            // Mob::CanBuffStack: the slot the buff would take (-1 when it does not stack, -2 with no room), a client told when
            // CheckStackConflict says why (it rolls on the zone's random)
            MobQuery::CanBuffStack {
                spell: sp,
                level,
                fail_if_overwrite,
            } => {
                let Some(sp) = spell(self, sp) else {
                    return Some(-1);
                };
                i64::from(self.can_buff_stack_slot(id, &sp, level, fail_if_overwrite))
            }
            // the mob is the target, `caster` casts
            MobQuery::IsImmuneToSpell { spell: sp, caster } => {
                let sp = spell(self, sp)?;
                i64::from(self.is_immune_to_spell(caster as u16, id, &sp))
            }
            // Mob::ResistSpell: the effectiveness (0 resisted .. 100) as f32 bits
            MobQuery::ResistSpell {
                resist_type,
                spell: sp,
                caster,
                use_resist_override,
                resist_override,
                charisma_check,
            } => {
                let sp = spell(self, sp)?;
                let defender = self.spell_mob(id)?;
                let caster_id = caster as u16;
                let mut caster = self.spell_mob(caster_id);
                // a Harm Touch of a caster under the Unholy Aura discipline resists as disease after the first rolls
                if let Some(c) = caster.as_mut() {
                    c.unholy_aura = self.has_unholy_aura(caster_id, sp.id);
                }
                // `caster->CombatRange(this)` of ResistSpell's CastingFromRangeImmunity test
                if defender.special_ability(eq_formulas::mob::special::CASTING_FROM_RANGE_IMMUNITY)
                    != 0
                    && let Some(c) = caster.as_mut()
                {
                    c.in_combat_range = self.in_combat_range_of(caster_id, id);
                }
                let z = self.zone.as_mut()?;
                let mut rng = FormulaRandom(z.spawns.random.as_mut());
                let v = self.rules.f().resist_spell(
                    &defender,
                    &self.rules.formula,
                    resist_type,
                    sp.id,
                    &sp.formula,
                    caster.as_ref(),
                    None,
                    ResistOptions {
                        use_resist_override,
                        resist_override,
                        charisma_check,
                        ..Default::default()
                    },
                    &mut rng,
                );
                i64::from(v.to_bits())
            }
            // Mob::TryFinishingBlow(defender, damage): whether it fires (the script's damage is a copy); when it does,
            // "%1 scores a Finishing Blow!!" to those close by (Chat::MeleeCrit, FilterMeleeCrits)
            MobQuery::TryFinishingBlow { defender, damage } => {
                let (Some(a), Some(d)) = (self.fighter(id), self.fighter(defender as u16)) else {
                    return Some(0);
                };
                let z = self.zone.as_mut()?;
                let mut rng = FormulaRandom(z.spawns.random.as_mut());
                let mut damage = damage;
                let fired = self.rules.f().try_finishing_blow(
                    &a,
                    &self.rules.formula,
                    &d,
                    &mut damage,
                    &mut rng,
                );
                if fired {
                    let name = self.clean_name(id);
                    let range = self.rules.i("Range:CriticalDamage") as f32;
                    self.filtered_message_close_string(
                        id,
                        false,
                        range,
                        301,
                        crate::filtered_msgs::F_MELEE_CRITS,
                        eq_formulas::combat::FINISHING_BLOW_MSG as u32,
                        None,
                        &[&name],
                    );
                }
                i64::from(fired)
            }
            // Mob::GetFcDamageAmtIncoming
            // the mob is the target: SPA 297 and 484 foci for the caster's spell
            MobQuery::FcDamageAmtIncoming { caster, spell: sp } => {
                let sp = spell(self, sp)?;
                let c = Some(caster as u16);
                i64::from(self.focus_effect_from(id, FocusKind::DamageAmtIncoming, &sp, false, c))
                    + i64::from(self.focus_effect_from(
                        id,
                        FocusKind::DamageAmtIncomingPc,
                        &sp,
                        false,
                        c,
                    ))
            }
            // Mob::GetWeaponDamage(against, weapon): 0 when the weapon cannot hurt it (no weapon: a fist)
            MobQuery::WeaponDamage { against, item_id } => {
                let d = self.fighter(against as u16)?;
                let (race, class) = self.entity.mob_ref(id).map(|m| (m.race, m.class_))?;
                let mask = self.entity.clients.get(&id).map_or(0, |c| c.class_mask);
                let view = self.get_item(item_id).map(|data| {
                    let inst = crate::item_instance::ItemInstance::new(
                        data,
                        0,
                        &mut crate::item_instance::Serials::default(),
                    );
                    crate::special_attacks::view_of(&inst, race, class, mask)
                });
                let gm = self
                    .entity
                    .clients
                    .get(&(against as u16))
                    .is_some_and(|c| c.gminvul);
                self.weapon_damage_rolled(id, &d, view.as_ref(), gm)
            }
            // Client::UseDiscipline up to its CastSpell (the cast follows as the "UseDiscipline" set)
            MobQuery::UseDiscipline { spell: sp, target } => {
                // Lua_Merc::UseDiscipline: `Merc::UseDiscipline(spell_id, target_id)` (uint16 arguments)
                if self.entity.npcs.get(&id).is_some_and(|n| n.merc.is_some()) {
                    return Some(i64::from(self.merc_use_discipline(
                        id,
                        sp as u16,
                        target as u16,
                    )));
                }
                if !self.entity.clients.contains_key(&id) {
                    return Some(0);
                }
                let sp = u16::try_from(sp).ok()?;
                i64::from(self.use_discipline(id, sp).is_ok())
            }
            _ => return None,
        })
    }

    /// `Lua_Mob::SpellEffect(caster, spell_id, partial)`: `Mob::SpellEffect` on the mob (boxed: see
    /// `Server::swap_world_container`)
    #[inline(never)]
    pub(crate) fn quest_spell_effect(
        &mut self,
        target: u16,
        caster: u16,
        spell: u32,
        partial: f32,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = ()> + Send + '_>> {
        Box::pin(async move {
            let Some(entry) = u16::try_from(spell)
                .ok()
                .and_then(|sp| self.spells.get(sp).cloned())
            else {
                return;
            };
            // a script without a caster: the mob casts on itself
            let caster = if self.entity.mob_ref(caster).is_some() {
                caster
            } else {
                target
            };
            let (Some(m), Some(defender)) =
                (self.spell_mob_for(caster, &entry), self.spell_mob(target))
            else {
                return;
            };
            let imod = self.instrument_mod(caster, &entry);
            self.spell_effect(
                caster, target, &m, &entry, &defender, partial, imod, 0, false,
            )
            .await;
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::spell_effects::tests::{spell, zone_fixture};

    /// Lua `Mob:SpellEffect(caster, spell, 100)`: the spell's effect lands on the mob without a resist roll
    /// and without the action packet of a cast. Before, the call was nil.
    #[tokio::test]
    async fn a_script_lands_a_spell_effect() {
        let (mut s, c, npc) = zone_fixture();
        s.spells.insert_for_test(spell(990, 0, -30, 0, true));
        s.entity.clients.get_mut(&c).unwrap().outbox.clear();
        s.quest_spell_effect(npc, c, 990, 100.0).await;
        assert_eq!(s.entity.npcs[&npc].current_hp, 70);
        let action = s.entity.clients[&c]
            .outbox
            .iter()
            .any(|(op, _)| *op == eq_rof2::ops::OP_Action);
        assert!(!action);
        // an unknown spell does nothing
        s.quest_spell_effect(npc, c, 9999, 100.0).await;
        assert_eq!(s.entity.npcs[&npc].current_hp, 70);
    }

    /// Lua `Mob:TryFinishingBlow(defender, damage)`: a blow that fires says "%1 scores a Finishing Blow!!"
    /// (FINISHING_BLOW 1009) to those close by; one that does not says nothing.
    #[tokio::test]
    async fn a_scripted_finishing_blow_is_announced() {
        let (mut s, c, npc) = zone_fixture();
        s.rules.set("Combat:FinishingBlowOnlyWhenFleeing", "false");
        let q = MobQuery::TryFinishingBlow {
            defender: u32::from(npc),
            damage: 10,
        };
        s.entity.clients.get_mut(&c).unwrap().outbox.clear();
        assert_eq!(s.quest_mob_query_mut(c, q), Some(0));
        assert!(s.entity.clients[&c].outbox.is_empty());
        {
            let cl = s.entity.clients.get_mut(&c).unwrap();
            cl.aa.bonuses.finishing_blow = [1000, 500];
            cl.aa.bonuses.finishing_blow_lvl = [60, 0];
        }
        s.entity.npcs.get_mut(&npc).unwrap().current_hp = 5;
        assert_eq!(s.quest_mob_query_mut(c, q), Some(1));
        let said = s.entity.clients[&c].outbox.iter().any(|(op, b)| {
            *op == eq_rof2::ops::OP_FormattedMessage
                && b.windows(4).any(|w| w == 1009u32.to_le_bytes())
        });
        assert!(said);
    }

    /// `Bot::TryFinishingBlow` (bot.cpp:5115): a bot's finishing blow reads the AA bonuses only (a spell's does
    /// not count), at under 10 percent of the defender's hit points, up to the AA's level.
    #[tokio::test]
    async fn a_bots_finishing_blow_reads_the_aa_bonuses_only() {
        let (mut s, _c, npc) = zone_fixture();
        s.rules.set("Combat:FinishingBlowOnlyWhenFleeing", "false");
        let row = eq_db_repos::tables::bot_data::BotData {
            bot_id: 7,
            owner_id: 42,
            name: "Fbbot".into(),
            race: 1,
            class_: 1,
            level: 60,
            ..Default::default()
        };
        let bot = s.add_bot(crate::bot::spawn::bot_from_data(&row, None));
        let q = MobQuery::TryFinishingBlow {
            defender: u32::from(npc),
            damage: 10,
        };
        s.entity.npcs.get_mut(&npc).unwrap().current_hp = 5;
        // a spell's finishing blow does not count for a bot
        s.entity
            .npcs
            .get_mut(&bot)
            .unwrap()
            .mob
            .buffs
            .stats
            .finishing_blow = [1000, 500];
        s.entity
            .npcs
            .get_mut(&bot)
            .unwrap()
            .mob
            .buffs
            .stats
            .finishing_blow_lvl = [60, 0];
        assert_eq!(s.quest_mob_query_mut(bot, q), Some(0));
        let mut aa = crate::aa::ClientAa::default();
        aa.bonuses.finishing_blow = [1000, 500];
        aa.bonuses.finishing_blow_lvl = [60, 0];
        s.entity.npcs.get_mut(&bot).unwrap().aa = Some(Box::new(aa));
        assert_eq!(s.quest_mob_query_mut(bot, q), Some(1));
    }

    /// A slow on an NPC with `slow_mitigation` 50 tells the client caster SLOW_PARTIALLY_SUCCESSFUL (9030),
    /// `Mob::SlowMitigation`. Before, the caster heard nothing.
    #[tokio::test]
    async fn a_mitigated_slow_tells_the_caster() {
        let (mut s, c, npc) = zone_fixture();
        s.spells.insert_for_test(spell(991, 11, 70, 10, true));
        let n = s.entity.npcs.get_mut(&npc).unwrap();
        std::sync::Arc::make_mut(&mut n.npc_type)
            .combat
            .slow_mitigation = 50;
        s.entity.clients.get_mut(&c).unwrap().outbox.clear();
        s.quest_spell_effect(npc, c, 991, 100.0).await;
        let heard = s.entity.clients[&c].outbox.iter().any(|(op, d)| {
            *op == eq_rof2::ops::OP_SimpleMessage && d[..4] == 9030u32.to_le_bytes()
        });
        assert!(heard);
    }

    /// `Mob::CountDispellableBuffs` (an NPC only casts a dispel at a target with one): a beneficial buff
    /// counts, a detrimental one or one with counters does not. Before, the NPC dispelled whatever it fought.
    #[test]
    fn only_beneficial_buffs_without_counters_are_dispellable() {
        use crate::buffs::Buff;
        use eq_db_repos::tables::character_buffs::CharacterBuffs;
        let (mut s, c, _) = zone_fixture();
        for (id, detrimental) in [(992u16, false), (993, true), (994, false)] {
            let mut sp = spell(id, 1, 10, 100, detrimental);
            // mob.cpp:5607 reads goodEffect
            sp.formula.good_effect = i8::from(!detrimental);
            s.spells.insert_for_test(sp);
        }
        let add = |s: &mut Server, spell_id: u16, counters: u32| {
            let sp = s.spells.get(spell_id).cloned().unwrap();
            let row = CharacterBuffs {
                spell_id,
                caster_level: 30,
                ticsremaining: 50,
                counters,
                ..Default::default()
            };
            s.add_spell_buff(c, &sp, Buff { row, caster: c }).unwrap();
        };
        assert_eq!(s.count_dispellable_buffs(c), 0);
        add(&mut s, 993, 0);
        add(&mut s, 994, 3);
        assert_eq!(s.count_dispellable_buffs(c), 0);
        add(&mut s, 992, 0);
        assert_eq!(s.count_dispellable_buffs(c), 1);
    }

    /// `Mob::NegateSpellEffect`: an NPC with a buff that negates SE_CurrentHP (382, base 1, limit 0) takes no
    /// damage from a nuke, and the caster hears that the spell lost its effectiveness. Before, the effect landed.
    #[tokio::test]
    async fn a_negated_effect_does_not_land() {
        use crate::buffs::Buff;
        use eq_db_repos::tables::character_buffs::CharacterBuffs;
        let (mut s, c, npc) = zone_fixture();
        s.spells.insert_for_test(spell(990, 0, -30, 0, true));
        let negate = spell(995, 382, 1, 100, false);
        s.spells.insert_for_test(negate.clone());
        let row = CharacterBuffs {
            spell_id: 995,
            caster_level: 30,
            ticsremaining: 50,
            ..Default::default()
        };
        s.add_spell_buff(npc, &negate, Buff { row, caster: npc })
            .unwrap();
        s.recalculate_buffs(npc);
        s.entity.clients.get_mut(&c).unwrap().outbox.clear();
        s.quest_spell_effect(npc, c, 990, 100.0).await;
        assert_eq!(s.entity.npcs[&npc].current_hp, 100);
        let told = s.entity.clients[&c]
            .outbox
            .iter()
            .any(|(_, d)| d.windows(14).any(|w| w == b"lost its effec"));
        assert!(told);
    }

    /// `Mob::HasPersistDeathIllusion` at death (`BuffFadeNonPersistDeath`): with Spells:IllusionsAlwaysPersist a
    /// beneficial illusion buff stays; without, it fades. Before, every illusion faded.
    #[test]
    fn an_illusion_persists_through_death_under_the_rule() {
        use crate::buffs::Buff;
        use eq_db_repos::tables::character_buffs::CharacterBuffs;
        let (mut s, c, _) = zone_fixture();
        let mut illusion = spell(996, 58, 1, 100, false);
        illusion.formula.good_effect = 1;
        s.spells.insert_for_test(illusion.clone());
        for (always, kept) in [("true", true), ("false", false)] {
            s.rules.set("Spells:IllusionsAlwaysPersist", always);
            let row = CharacterBuffs {
                spell_id: 996,
                caster_level: 30,
                ticsremaining: 50,
                ..Default::default()
            };
            s.add_spell_buff(c, &illusion, Buff { row, caster: c })
                .unwrap();
            s.fade_non_persist_buffs(c);
            let has = s.entity.clients[&c]
                .buffs
                .slots
                .iter()
                .flatten()
                .any(|b| b.row.spell_id == 996);
            assert_eq!(has, kept, "IllusionsAlwaysPersist {always}");
        }
    }

    /// The live state reads of a script: a spell without foci keeps its damage and cost, a resist answers an
    /// effectiveness, a fist hurts an NPC, an unknown spell answers nothing. Before, the calls were nil.
    #[test]
    fn the_live_state_reads_answer_from_the_zone() {
        let (mut s, c, npc) = zone_fixture();
        s.spells.insert_for_test(spell(990, 0, -30, 0, true));
        let q = |s: &mut Server, id, q| s.quest_mob_query_mut(id, q);
        let target = u32::from(npc);
        let dmg = q(
            &mut s,
            c,
            MobQuery::ActSpellDamage {
                spell: 990,
                value: -100,
                target,
            },
        );
        assert!(dmg.is_some_and(|d| d <= -100), "{dmg:?}");
        let cost = q(
            &mut s,
            c,
            MobQuery::ActSpellCost {
                spell: 990,
                cost: 10,
            },
        );
        assert!(cost.is_some_and(|v| (0..=10).contains(&v)), "{cost:?}");
        let r = q(
            &mut s,
            npc,
            MobQuery::ResistSpell {
                resist_type: 1,
                spell: 990,
                caster: u32::from(c),
                use_resist_override: false,
                resist_override: 0,
                charisma_check: false,
            },
        )
        .map(|b| f32::from_bits(b as u32));
        assert!(r.is_some_and(|v| (0.0..=100.0).contains(&v)), "{r:?}");
        let fist = q(
            &mut s,
            c,
            MobQuery::WeaponDamage {
                against: target,
                item_id: 0,
            },
        );
        assert!(fist.is_some_and(|v| v > 0), "{fist:?}");
        assert_eq!(
            q(
                &mut s,
                c,
                MobQuery::ActSpellCost {
                    spell: 9999,
                    cost: 10
                }
            ),
            None
        );
        assert_eq!(q(&mut s, c, MobQuery::HateDamageTop), None);
    }

    /// `Mob::ResistSpell` of a script: a target with CastingFromRangeImmunity resists every spell of a caster that is out of its
    /// combat range, and does not resist by that rule from within it (mob.cpp's `caster->CombatRange(this)`). Before, the
    /// script's caster never counted as in range.
    #[test]
    fn a_scripts_resist_spell_of_a_range_immune_npc_asks_the_casters_reach() {
        let (mut s, c, npc) = zone_fixture();
        s.spells.insert_for_test(spell(990, 0, -30, 0, true));
        s.entity.npcs.get_mut(&npc).unwrap().npc_type =
            std::sync::Arc::new(crate::npc_types::NpcType {
                level: 20,
                max_hp: 100,
                current_hp: 100,
                special_abilities: "26,1".into(),
                ..Default::default()
            });
        s.entity.clients.get_mut(&c).unwrap().position = [0.0; 4];
        let resists = |s: &mut Server, at: f32| -> Vec<f32> {
            s.entity.npcs.get_mut(&npc).unwrap().position = [at, 0.0, 0.0, 0.0];
            (0..40)
                .filter_map(|_| {
                    s.quest_mob_query_mut(
                        npc,
                        MobQuery::ResistSpell {
                            resist_type: 1,
                            spell: 990,
                            caster: u32::from(c),
                            use_resist_override: false,
                            resist_override: 0,
                            charisma_check: false,
                        },
                    )
                })
                .map(|b| f32::from_bits(b as u32))
                .collect()
        };
        assert!(
            resists(&mut s, 1000.0).iter().all(|&v| v == 0.0),
            "out of reach"
        );
        assert!(resists(&mut s, 0.0).iter().any(|&v| v > 0.0), "in reach");
    }

    /// Lua `CanBuffStack` is `Mob::CanBuffStack`, which runs CheckStackConflict: a client its Screech check refuses is told
    /// (SCREECH_BUFF_BLOCK, string 12448 on channel 289). Before, the script question was silent.
    #[test]
    fn a_script_can_buff_stack_tells_a_client_of_a_screech_refusal() {
        let (mut s, c, _npc) = zone_fixture();
        let mut keeper = spell(31300, 123, 1, 100, false);
        keeper.formula.detrimental = false;
        keeper.formula.effect_id[1] = 4;
        let mut bad = spell(31301, 123, -1, 100, false);
        bad.formula.detrimental = false;
        s.spells.insert_for_test(keeper);
        s.spells.insert_for_test(bad);
        let b = s.buffs_mut(c).unwrap();
        b.slots.resize_with(crate::buffs::DISC_SLOT + 1, || None);
        b.slots[0] = Some(crate::buffs::Buff {
            row: eq_db_repos::tables::character_buffs::CharacterBuffs {
                spell_id: 31300,
                caster_level: 10,
                ticsremaining: 50,
                ..Default::default()
            },
            caster: c,
        });
        b.stats.more.screech = 1;
        s.entity.clients.get_mut(&c).unwrap().outbox.clear();
        let q = MobQuery::CanBuffStack {
            spell: 31301,
            level: 10,
            fail_if_overwrite: false,
        };
        assert_eq!(s.quest_mob_query_mut(c, q), Some(-1));
        let told: Vec<(u32, u32)> = s.entity.clients[&c]
            .outbox
            .iter()
            .filter(|(op, _)| *op == eq_rof2::ops::OP_FormattedMessage)
            .map(|(_, d)| {
                (
                    u32::from_le_bytes(d[4..8].try_into().unwrap()),
                    u32::from_le_bytes(d[8..12].try_into().unwrap()),
                )
            })
            .collect();
        assert_eq!(told, vec![(12448, 289)]);
        // an unknown spell is -1, nobody told
        let q = MobQuery::CanBuffStack {
            spell: 31999,
            level: 10,
            fail_if_overwrite: false,
        };
        assert_eq!(s.quest_mob_query_mut(c, q), Some(-1));
    }

    /// Lua `ResistSpell` of a Harm Touch with a caster under the Unholy Aura discipline resists as disease, as the spell's
    /// own landing does: a resist type NONE spell is never resisted, but the switch makes it a disease one. Before, the script
    /// call never told the formula about the aura.
    #[test]
    fn a_script_resist_spell_of_a_harm_touch_knows_the_unholy_aura() {
        for aura in [false, true] {
            let (mut s, c, npc) = zone_fixture();
            let mut ht = spell(crate::spells::SPELL_HARM_TOUCH, 0, -30, 0, true);
            ht.formula.resist_type = 0;
            s.spells.insert_for_test(ht);
            if aura {
                let b = s.buffs_mut(c).unwrap();
                b.slots.resize_with(4, || None);
                b.slots[0] = Some(crate::buffs::Buff {
                    row: eq_db_repos::tables::character_buffs::CharacterBuffs {
                        spell_id: 4520,
                        ticsremaining: 50,
                        ..Default::default()
                    },
                    caster: c,
                });
            }
            let resists: Vec<f32> = (0..40)
                .filter_map(|_| {
                    s.quest_mob_query_mut(
                        npc,
                        MobQuery::ResistSpell {
                            resist_type: 0,
                            spell: u32::from(crate::spells::SPELL_HARM_TOUCH),
                            caster: u32::from(c),
                            use_resist_override: true,
                            resist_override: 1000,
                            charisma_check: false,
                        },
                    )
                })
                .map(|b| f32::from_bits(b as u32))
                .collect();
            assert_eq!(resists.len(), 40);
            assert_eq!(
                resists.iter().any(|&v| v < 100.0),
                aura,
                "aura {aura}: {resists:?}"
            );
        }
    }

    /// `Mob::CanBuffStack` asks the stacking rules without a change: the free slot, -1 for the same spell or a refusal, the
    /// slot of the buff a stronger one would overwrite (-1 with `fail_if_overwrite`), and -2 with no room.
    #[test]
    fn can_buff_stack_asks_the_stacking_rules_without_a_change() {
        use crate::buffs::Buff;
        use eq_db_repos::tables::character_buffs::CharacterBuffs;
        let (mut s, _c, id) = zone_fixture();
        let spell = |sid: u16, effect: i32, value: i32| {
            let mut sp = spell(sid, effect, value, 100, false);
            sp.formula.target_type = 5;
            sp
        };
        s.entity.npcs.get_mut(&id).unwrap().current_hp = 100;
        s.spells.insert_for_test(spell(31400, 1, 10));
        s.spells.insert_for_test(spell(31401, 2, 10));
        let ask = |s: &mut Server, sid: u32, fail: bool| {
            s.quest_mob_query_mut(
                id,
                MobQuery::CanBuffStack {
                    spell: sid,
                    level: 50,
                    fail_if_overwrite: fail,
                },
            )
        };
        let buff = |sid: u16| Buff {
            row: CharacterBuffs {
                spell_id: sid,
                caster_level: 50,
                ticsremaining: 10,
                ..Default::default()
            },
            caster: 0,
        };
        // nothing on: anything stacks; an unknown spell is -1
        assert_eq!(ask(&mut s, 31400, false), Some(0));
        assert_eq!(ask(&mut s, 4321, false), Some(-1));
        s.entity.npcs.get_mut(&id).unwrap().mob.buffs.slots = vec![Some(buff(31400))];
        // another effect stacks, into the first free slot; the same spell is never recast (-1)
        assert_eq!(ask(&mut s, 31401, false), Some(1));
        assert_eq!(ask(&mut s, 31400, false), Some(-1));
        assert_eq!(ask(&mut s, 31400, true), Some(-1));
        // a stronger spell of the same effect overwrites slot 0, which fail_if_overwrite refuses
        s.spells.insert_for_test(spell(31402, 1, 50));
        assert_eq!(ask(&mut s, 31402, false), Some(0));
        assert_eq!(ask(&mut s, 31402, true), Some(-1));
        // every slot taken by a buff the new spell stacks with: no room
        let total = crate::buffs::NpcSlots::of(&s.rules).total;
        let mut slots = vec![];
        for i in 0..total {
            let sid = 31500 + i as u16;
            s.spells.insert_for_test(spell(sid, 100 + i as i32, 10));
            slots.push(Some(buff(sid)));
        }
        s.entity.npcs.get_mut(&id).unwrap().mob.buffs.slots = slots;
        assert_eq!(ask(&mut s, 31401, false), Some(-2));
    }

    /// CheckStackConflict says why a complete heal buff blocks another (spells.cpp:3094-3096): the client is told, as the
    /// buff itself does. Before, only the Screech block was.
    #[test]
    fn a_script_can_buff_stack_tells_a_client_of_the_complete_heal_blocker() {
        let (mut s, c, _npc) = zone_fixture();
        let heal = |sid: u16| spell(sid, 101, 1, 100, false);
        s.spells.insert_for_test(heal(31410));
        s.spells.insert_for_test(heal(31411));
        let b = s.buffs_mut(c).unwrap();
        b.slots.resize_with(crate::buffs::DISC_SLOT + 1, || None);
        b.slots[0] = Some(crate::buffs::Buff {
            row: eq_db_repos::tables::character_buffs::CharacterBuffs {
                spell_id: 31410,
                caster_level: 10,
                ticsremaining: 50,
                ..Default::default()
            },
            caster: c,
        });
        s.entity.clients.get_mut(&c).unwrap().outbox.clear();
        let q = MobQuery::CanBuffStack {
            spell: 31411,
            level: 10,
            fail_if_overwrite: false,
        };
        assert_eq!(s.quest_mob_query_mut(c, q), Some(-1));
        let told = s.entity.clients[&c].outbox.iter().any(|(op, b)| {
            *op == eq_rof2::ops::OP_SpecialMesg
                && String::from_utf8_lossy(b).contains("You must wait before you can be affected")
        });
        assert!(told);
    }
}
