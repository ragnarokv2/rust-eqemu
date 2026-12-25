//! Guildmaster training: client_packet.cpp `Handle_OP_GMTraining`, `Handle_OP_GMTrainSkill`,
//! `Handle_OP_GMEndTraining`, client_process.cpp `Client::OPGMTraining`, `OPGMTrainSkill`,
//! `OPGMEndTraining` and client.cpp `GetMaxSkillAfterSpecializationRules`.
//!
//! The trainer window opens when a client hails a class trainer NPC (class 20..=35, the "GM"
//! classes): the server answers OP_GMTraining with the highest skill the character can be trained
//! to, then every OP_GMTrainSkill raises one skill (or language) by one point for a price, and
//! OP_GMEndTraining closes the window. The bonuses to a skill cap
//! (`RaiseSkillCap`, `GrantForage`) and `SecondaryForte` (a second spell specialization) are read by
//! `max_skill_after_specialization`. Not ported: the pre-RoF2 Berserker piercing swap.

use eq_rof2::ops::*;

use crate::inventory::{USE_NPC_RANGE2, chat_color};
use crate::{Server, log};

/// Class::WarriorGM and Class::BerserkerGM (the trainer classes)
const WARRIOR_GM: u8 = 20;
const BERSERKER_GM: u8 = 35;
/// EQ::skills::HIGHEST_SKILL (Skill2HPiercing)
const HIGHEST_SKILL: usize = 77;
const SKILL_TINKERING: usize = 57;
const SKILL_SPECIALIZE_ABJURE: usize = 43;
const SKILL_SPECIALIZE_EVOCATION: usize = 47;
const RACE_GNOME: u16 = 12;
const MORE_SKILLED_THAN_I: u32 = 12931;
/// the size of GMTrainee_Struct: npcid, playerid, skills[100], unknown[40]
const GM_TRAINEE_SIZE: usize = 448;
/// the tradeskills with `Skills:MaxTrainTradeskills`, research, and the specializations
const TRADESKILLS: [usize; 10] = [65, 56, 57, 59, 60, 61, 63, 64, 68, 69];
const SKILL_RESEARCH: usize = 58;

impl Server {
    /// The three checks every trainer packet makes: the NPC is a class trainer, it trains this
    /// character's class (unless `Character:AllowCrossClassTrainers`) and is within reach.
    fn trainer_for(&self, id: u16, npc_id: u16) -> bool {
        let Some(n) = self.entity.npcs.get(&npc_id) else {
            return false;
        };
        if !(WARRIOR_GM..=BERSERKER_GM).contains(&n.class_) {
            return false;
        }
        let Some(c) = self.entity.clients.get(&id) else {
            return false;
        };
        if !self.rules.b("Character:AllowCrossClassTrainers")
            && c.class_ != n.class_ - (WARRIOR_GM - 1)
        {
            return false;
        }
        let d: [f32; 3] = std::array::from_fn(|i| c.position[i] - n.position[i]);
        d[0] * d[0] + d[1] * d[1] + d[2] * d[2] <= USE_NPC_RANGE2
    }

    /// Client::GetMaxSkillAfterSpecializationRules
    pub(crate) fn max_skill_after_specialization(
        &mut self,
        id: u16,
        skill: usize,
        max_skill: u16,
    ) -> u16 {
        let mut result = max_skill;
        // aabonuses.SecondaryForte (SE 248) allows a second primary specialization
        let max_specializations: usize = if self.aa_effects(id, 248).iter().any(|e| e.0 > 0) {
            2
        } else {
            1
        };
        let raise = self.bonus_max_limit(id, 247, skill as i32);
        // aabonuses.GrantForage (SE 372) raises the cap of Forage (skill 55)
        let raise = if skill == 55 {
            self.aa_effects(id, 372)
                .iter()
                .fold(raise, |a, e| a.wrapping_add(e.0))
        } else {
            raise
        };
        let Some(c) = self.entity.clients.get(&id) else {
            return result;
        };
        if !(SKILL_SPECIALIZE_ABJURE..=SKILL_SPECIALIZE_EVOCATION).contains(&skill) {
            return result.wrapping_add(raise as u16);
        }
        let (mut primary, mut secondary_forte) = (0usize, 0usize);
        let (mut primary_value, mut secondary_value) = (0u32, 0u32);
        let mut has_primary = false;
        let mut primaries = 0;
        let skills = c.pp.skills;
        for (i, &v) in skills
            .iter()
            .enumerate()
            .take(SKILL_SPECIALIZE_EVOCATION + 1)
            .skip(SKILL_SPECIALIZE_ABJURE)
        {
            if v > 50 {
                has_primary = true;
                primaries += 1;
            }
            if v > primary_value {
                if primary_value > secondary_value {
                    secondary_value = primary_value;
                    secondary_forte = primary;
                }
                primary = i;
                primary_value = v;
            } else if v > secondary_value {
                secondary_forte = i;
                secondary_value = v;
            }
        }
        if secondary_value <= 50 {
            secondary_forte = 0;
        }
        if has_primary {
            if primaries <= max_specializations {
                if max_specializations == 1 {
                    if skill != primary {
                        result = 50;
                    }
                } else if skill != primary && (skill == secondary_forte || secondary_forte == 0) {
                    if primary_value > 100 || secondary_forte == 0 {
                        result = 100;
                    }
                } else if skill != primary {
                    result = 50;
                }
            } else {
                if let Some(c) = self.entity.clients.get_mut(&id) {
                    c.message(
                        chat_color::RED,
                        &format!(
                            "Your spell casting specializations skills have been reset. Only {max_specializations} primary specialization skill is allowed."
                        ),
                    );
                }
                // SetSkill(i, 1) for each, saved with the other skill changes (`flush_skill_saves`)
                for i in SKILL_SPECIALIZE_ABJURE..=SKILL_SPECIALIZE_EVOCATION {
                    if let Some(c) = self.entity.clients.get_mut(&id) {
                        c.pp.skills[i] = 1;
                        let mut b = (i as u32).to_le_bytes().to_vec();
                        b.extend(1u32.to_le_bytes());
                        c.queue(eq_rof2::ops::OP_SkillUpdate, b);
                        self.skill_saves.push((c.character_id, i, 1));
                    }
                }
                log!(
                    Info,
                    "Reset [{id}]'s caster specialization skills to 1: too many specializations skills were above 50."
                );
            }
        }
        result.wrapping_add(raise as u16)
    }

    /// `Client::CheckLanguageSkillIncrease` for the lesson `Client::channel_message_send` found in a group
    /// message: 5 % and a tenth of what the speaker knows more, by `Character:SkillUpModifier`. The
    /// speaker's own message teaches only by `Skills:SelfLanguageLearning`.
    pub(crate) async fn language_lesson(
        &mut self,
        id: u16,
        lesson: Option<crate::chat::LanguageLesson>,
    ) {
        let Some((language, teacher, own)) = lesson else {
            return;
        };
        if own && !self.rules.b("Skills:SelfLanguageLearning") {
            return;
        }
        let Some(c) = self.entity.clients.get(&id) else {
            return;
        };
        // dead, unconscious or not in control of itself
        if c.combat.dead || c.combat_hp() <= 0 || self.client_ai_controlled(id) {
            return;
        }
        let mine = c.pp.languages[usize::from(language)];
        if mine >= 100 {
            return;
        }
        let chance = (5 + (i32::from(teacher) - i32::from(mine)) / 10)
            * self.rules.i("Character:SkillUpModifier")
            / 100;
        if self.roll_real(0.0, 100.0) < f64::from(chance) {
            self.increase_language_skill(id, usize::from(language))
                .await;
        }
    }

    /// Client::IncreaseLanguageSkill (by one): the value, the OP_SkillUpdate (skill 100 + language),
    /// "Your language skills have improved." and the save.
    async fn increase_language_skill(&mut self, id: u16, language: usize) {
        let Some(c) = self.entity.clients.get_mut(&id) else {
            return;
        };
        if language >= c.pp.languages.len() {
            return;
        }
        c.pp.languages[language] = c.pp.languages[language].saturating_add(1).min(100);
        let v = c.pp.languages[language];
        let mut b = (100 + language as u32).to_le_bytes().to_vec();
        b.extend(u32::from(v).to_le_bytes());
        c.queue(OP_SkillUpdate, b);
        c.message_string(270, 449); // Chat::Skills, LANG_SKILL_IMPROVED
        let cid = c.character_id;
        // EVENT_LANGUAGE_SKILL_UP: "language, new value, maximum"
        self.quest_event_player(
            crate::quest::Event::LanguageSkillUp,
            id,
            &format!("{language} {v} 100"),
        );
        // SaveCharacterLanguage
        let sql = format!(
            "REPLACE INTO `{}` (id, lang_id, value) VALUES ({cid}, {language}, {v})",
            self.db.t("character_languages")
        );
        self.queue_sql(cid, sql).await;
    }

    /// Handle_OP_GMTraining + Client::OPGMTraining
    pub async fn handle_gm_training(&mut self, id: u16, d: &[u8]) {
        if d.len() != GM_TRAINEE_SIZE {
            log!(
                Debug,
                "Size mismatch in OP_GMTraining expected [{GM_TRAINEE_SIZE}] got [{}]",
                d.len()
            );
            return;
        }
        let npc_id = u32::from_le_bytes([d[0], d[1], d[2], d[3]]);
        let Ok(npc_id) = u16::try_from(npc_id) else {
            return;
        };
        if !self.trainer_for(id, npc_id) {
            return;
        }
        let Some(c) = self.entity.clients.get(&id) else {
            return;
        };
        let (class, race, mask) = (c.class_, c.race, c.class_mask);
        let max_level = self.rules.i("Character:MaxLevel") as u8;
        let mut out = d.to_vec();
        for sk in 0..=self.highest_skill() {
            let v = if sk == SKILL_TINKERING && race != RACE_GNOME {
                // non gnomes can't tinker
                0
            } else {
                let cap = self.combat_data.client_cap(class, mask, max_level, sk);
                // the highest level the trainer can train to; the client enforces it
                self.max_skill_after_specialization(id, sk, cap)
            };
            out[8 + sk * 4..12 + sk * 4].copy_from_slice(&u32::from(v).to_le_bytes());
        }
        let mut ending = vec![0x34, 0x87, 0x8a, 0x3f, 0x01];
        ending.extend([0xC9; 32]);
        ending.extend([0x76, 0x75, 0x3f]);
        let at = out.len() - 40;
        out[at..].copy_from_slice(&ending);
        let name = self.clean_name(id);
        if let Some(c) = self.entity.clients.get_mut(&id) {
            c.queue(OP_GMTraining, out);
        }
        // the welcome speech
        let line = self
            .zone
            .as_mut()
            .map_or(1204, |z| z.spawns.random.int(1204, 1207)) as u32;
        self.pet_say_close(npc_id, line, &[name]);
    }

    /// Handle_OP_GMEndTraining + Client::OPGMEndTraining
    pub async fn handle_gm_end_training(&mut self, id: u16, d: &[u8]) {
        if d.len() != 8 {
            log!(
                Debug,
                "Size mismatch in OP_GMEndTraining expected [8] got [{}]",
                d.len()
            );
            return;
        }
        // the window closes whatever the trainer is
        if let Some(c) = self.entity.clients.get_mut(&id) {
            c.queue(OP_GMEndTrainingResponse, vec![]);
        }
        let Ok(npc_id) = u16::try_from(u32::from_le_bytes([d[0], d[1], d[2], d[3]])) else {
            return;
        };
        if !self.trainer_for(id, npc_id) {
            return;
        }
        let name = self.clean_name(id);
        let line = self
            .zone
            .as_mut()
            .map_or(1208, |z| z.spawns.random.int(1208, 1211)) as u32;
        self.pet_say_close(npc_id, line, &[name]);
    }

    /// The trainer refuses: "You are more skilled than I!"
    fn more_skilled_than_i(&mut self, id: u16, npc_id: u16) {
        let name = self.clean_name(npc_id);
        if let Some(c) = self.entity.clients.get_mut(&id) {
            c.message_string_args(chat_color::RED, MORE_SKILLED_THAN_I, &[&name]);
        }
    }

    /// The training costs copper: the character must carry that much.
    fn can_pay_for_training(&self, id: u16, cost: i64) -> bool {
        self.entity.clients.get(&id).is_some_and(|c| {
            let carried = i64::from(c.pp.platinum) * 1000
                + i64::from(c.pp.gold) * 100
                + i64::from(c.pp.silver) * 10
                + i64::from(c.pp.copper);
            carried >= cost
        })
    }

    /// Handle_OP_GMTrainSkill + Client::OPGMTrainSkill (GMSkillChange_Struct: npcid u16, 2,
    /// skillbank u16, 2, skill_id u16, 2)
    pub async fn handle_gm_train_skill(&mut self, id: u16, d: &[u8]) {
        if d.len() != 12 {
            log!(
                Debug,
                "Size mismatch in OP_GMTrainSkill expected [12] got [{}]",
                d.len()
            );
            return;
        }
        let Some(c) = self.entity.clients.get(&id) else {
            return;
        };
        if { c.pp.points } == 0 {
            return;
        }
        let npc_id = u16::from_le_bytes([d[0], d[1]]);
        let bank = u16::from_le_bytes([d[4], d[5]]);
        let skill_id = u16::from_le_bytes([d[8], d[9]]);
        if !self.trainer_for(id, npc_id) {
            return;
        }
        let mut cost: i64 = 0;
        if bank == 1 {
            // languages
            if skill_id > 25 {
                log!(Debug, "Wrong Training Skill (languages)");
                return;
            }
            let adjusted =
                i64::from(self.entity.clients[&id].pp.languages[usize::from(skill_id)]) - 10;
            if adjusted > 0 {
                cost = adjusted * adjusted * adjusted / 100;
            }
            // stricter than upstream, which trains first and takes what money there is
            if !self.can_pay_for_training(id, cost) {
                return;
            }
            self.increase_language_skill(id, usize::from(skill_id))
                .await;
        } else if bank == 0 {
            let skill = usize::from(skill_id);
            if skill > self.highest_skill() {
                log!(Debug, "Wrong Training Skill (abilities)");
                return;
            }
            let (class, mask, level) = {
                let c = &self.entity.clients[&id];
                (c.class_, c.class_mask, c.level)
            };
            let max_level = self.rules.i("Character:MaxLevel") as u8;
            // CanHaveSkill
            if self.combat_data.client_cap(class, mask, max_level, skill) == 0 {
                log!(
                    Debug,
                    "Tried to train skill [{skill}], which is not allowed"
                );
                return;
            }
            let max_skill = self.combat_data.client_cap(class, mask, level, skill);
            if max_skill == 0 {
                log!(
                    Debug,
                    "Tried to train skill [{skill}], but training is not allowed at this level"
                );
                return;
            }
            let have = self.entity.clients[&id].pp.skills[skill] as u16;
            if have == 0 {
                // a new skill: SkillCaps::GetSkillTrainLevel finds the cap row (and says level 1)
                // with more than one class in the mask, for any of them, as `client_cap` above
                let single = mask == 0 || mask == crate::hooks::class_mask_bit(class);
                let classes = if single {
                    crate::hooks::class_mask_bit(class)
                } else {
                    mask
                };
                let t_level = u16::from((1u8..=16).any(|c| {
                    let key = (c, max_level, skill as u8);
                    classes & (1u32 << c) != 0 && self.combat_data.caps.contains_key(&key)
                }));
                if t_level == 0 {
                    log!(
                        Debug,
                        "Tried to train a new skill [{skill}] which is invalid for this race/class."
                    );
                    return;
                }
                self.set_skill(id, skill, t_level).await;
            } else {
                let limit = if TRADESKILLS.contains(&skill) {
                    Some(self.rules.i("Skills:MaxTrainTradeskills"))
                } else if skill == SKILL_RESEARCH {
                    Some(self.rules.i("Skills:MaxTrainResearch"))
                } else if (SKILL_SPECIALIZE_ABJURE..=SKILL_SPECIALIZE_EVOCATION).contains(&skill) {
                    Some(self.rules.i("Skills:MaxTrainSpecializations"))
                } else {
                    None
                };
                if limit.is_some_and(|l| i32::from(have) >= l) {
                    self.more_skilled_than_i(id, npc_id);
                    self.set_skill(id, skill, have).await;
                    return;
                }
                // never over the maximum
                if have >= max_skill {
                    self.more_skilled_than_i(id, npc_id);
                    self.set_skill(id, skill, have).await;
                    return;
                }
                if (SKILL_SPECIALIZE_ABJURE..=SKILL_SPECIALIZE_EVOCATION).contains(&skill) {
                    let max_spec = self.max_skill_after_specialization(id, skill, max_skill);
                    if have >= max_spec {
                        self.more_skilled_than_i(id, npc_id);
                        self.set_skill(id, skill, have).await;
                        return;
                    }
                }
                let adjusted = i64::from(have) - 10;
                if adjusted > 0 {
                    cost = adjusted * adjusted * adjusted / 100;
                }
                if !self.can_pay_for_training(id, cost) {
                    return;
                }
                self.set_skill(id, skill, have + 1).await;
            }
        } else {
            // a bank other than skills (0) and languages (1): nothing to train
            return;
        }
        // SoF and later: the confirmation lowers the points in the window and prints the message
        // GMTrainSkillConfirm_Struct {SkillID, Cost, NewSkill, TrainerName[64]}
        let trainer = self.clean_name(npc_id);
        let c = &self.entity.clients[&id];
        let mut p = if bank == 1 {
            u32::from(skill_id) + 100
        } else {
            u32::from(skill_id)
        }
        .to_le_bytes()
        .to_vec();
        let new_skill = if bank == 1 {
            c.pp.languages[usize::from(skill_id)] == 1
        } else {
            c.pp.skills[usize::from(skill_id).min(HIGHEST_SKILL)] == 1
        };
        p.extend((cost as u32).to_le_bytes());
        p.push(u8::from(new_skill));
        let mut name = [0u8; 64];
        let n = trainer.len().min(63);
        name[..n].copy_from_slice(&trainer[..n]);
        p.extend(name);
        if let Some(c) = self.entity.clients.get_mut(&id) {
            c.queue(OP_GMTrainSkillConfirm, p);
            if cost > 0 {
                c.take_money_from_pp(cost as u64, true);
            }
            c.pp.points = c.pp.points.wrapping_sub(1);
            // TakeMoneyFromPP's SaveCurrency
            if cost > 0 {
                let (cid, pp) = (c.character_id, c.saved_pp());
                crate::writer::save_currency(&self.writer, cid, &pp).await;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::client::{Client, ClientState, ConnState};
    use crate::npc::Npc;
    use crate::npc_types::NpcType;
    use std::sync::Arc;

    /// A cleric trainer (class 21) next to a level 20 human cleric with 5 training points.
    fn fixture() -> (Server, u16, u16) {
        crate::timer::set_for_test(10_000);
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
        c.class_ = 2;
        c.race = 1;
        c.level = 20;
        c.pp.points = 5;
        c.pp.platinum = 10;
        let id = s.entity.add_client(c);
        let t = NpcType {
            class_: 21,
            level: 50,
            ..Default::default()
        };
        let npc = s.add_npc(Npc::new(Arc::new(t), 0, [1.0, 1.0, 0.0, 0.0], None));
        // skill 8 (backstab) is not a cleric skill; 33 (offense), 24 (evocation), 57 (tinkering)
        // and 44 (specialize alteration) are, with a cap for level 20 and level 65
        for (skill, cap20, cap65) in [
            (33u8, 100u16, 200u16),
            (24, 50, 90),
            (57, 10, 20),
            (44, 50, 90),
        ] {
            std::sync::Arc::make_mut(&mut s.combat_data)
                .caps
                .insert((2, 20, skill), cap20);
            std::sync::Arc::make_mut(&mut s.combat_data)
                .caps
                .insert((2, 65, skill), cap65);
        }
        (s, id, npc)
    }

    fn packet(npc: u16, skillbank: u16, skill_id: u16) -> Vec<u8> {
        let mut b = vec![0u8; 12];
        b[0..2].copy_from_slice(&npc.to_le_bytes());
        b[4..6].copy_from_slice(&skillbank.to_le_bytes());
        b[8..10].copy_from_slice(&skill_id.to_le_bytes());
        b
    }

    /// A new skill is started when any class of the client's mask has it: the training skill of a second class was
    /// looked up with the profile class only, and refused.
    #[tokio::test]
    async fn a_new_skill_of_another_class_of_the_mask_is_started() {
        for (mask, started) in [((1u32 << 8) | (1 << 2), 1), (1 << 8, 0)] {
            let (mut s, id, npc) = fixture();
            s.rules.set("Character:AllowCrossClassTrainers", "true");
            let c = s.cl(id).unwrap();
            (c.class_, c.class_mask) = (8, mask);
            c.pp.skills[24] = 0;
            s.handle_gm_train_skill(id, &packet(npc, 0, 24)).await;
            let now = s.cl(id).unwrap().pp.skills[24];
            assert_eq!(now, started, "mask {mask:#x}");
        }
    }

    fn out(s: &mut Server, id: u16, op: eq_rof2::EmuOp) -> Vec<Vec<u8>> {
        let c = s.entity.clients.get_mut(&id).unwrap();
        let (hit, rest): (Vec<_>, Vec<_>) = c.outbox.drain(..).partition(|(o, _)| *o == op);
        c.outbox.extend(rest);
        hit.into_iter().map(|(_, b)| b).collect()
    }

    fn open(npc: u16) -> Vec<u8> {
        let mut b = vec![0u8; GM_TRAINEE_SIZE];
        b[0..4].copy_from_slice(&u32::from(npc).to_le_bytes());
        b
    }

    #[tokio::test]
    async fn the_trainer_window_lists_what_the_class_can_be_trained_to() {
        let (mut s, id, npc) = fixture();
        s.handle_gm_training(id, &open(npc)).await;
        let w = out(&mut s, id, OP_GMTraining);
        assert_eq!(w.len(), 1);
        let w = &w[0];
        assert_eq!(w.len(), GM_TRAINEE_SIZE);
        let skill = |n: usize| u32::from_le_bytes(w[8 + n * 4..12 + n * 4].try_into().unwrap());
        // the cap at the maximum level; tinkering is a gnome skill
        assert_eq!((skill(33), skill(24), skill(57), skill(8)), (200, 90, 0, 0));
        assert_eq!(skill(44), 90, "no primary specialization yet");
        assert_eq!(
            &w[w.len() - 40..w.len() - 35],
            &[0x34, 0x87, 0x8a, 0x3f, 0x01]
        );
        assert_eq!(&w[w.len() - 3..], &[0x76, 0x75, 0x3f]);
        // the trainer greets (an OP_FormattedMessage with one of the string ids)
        assert!(!out(&mut s, id, OP_FormattedMessage).is_empty());
        // with a primary specialization (over 50) in another school, this one stops at 50
        s.entity.clients.get_mut(&id).unwrap().pp.skills[45] = 60;
        s.handle_gm_training(id, &open(npc)).await;
        let w = out(&mut s, id, OP_GMTraining).remove(0);
        assert_eq!(
            u32::from_le_bytes(w[8 + 44 * 4..12 + 44 * 4].try_into().unwrap()),
            50
        );
        // a gnome can tinker
        s.entity.clients.get_mut(&id).unwrap().race = 12;
        s.handle_gm_training(id, &open(npc)).await;
        let w = out(&mut s, id, OP_GMTraining).remove(0);
        assert_eq!(
            u32::from_le_bytes(w[8 + 57 * 4..12 + 57 * 4].try_into().unwrap()),
            20
        );
    }

    #[tokio::test]
    async fn only_your_own_class_trainer_within_reach_opens_the_window() {
        let (mut s, id, npc) = fixture();
        // another class
        s.entity.clients.get_mut(&id).unwrap().class_ = 1;
        s.handle_gm_training(id, &open(npc)).await;
        assert!(out(&mut s, id, OP_GMTraining).is_empty());
        s.entity.clients.get_mut(&id).unwrap().class_ = 2;
        // too far
        s.entity.clients.get_mut(&id).unwrap().position = [500.0, 0.0, 0.0, 0.0];
        s.handle_gm_training(id, &open(npc)).await;
        assert!(out(&mut s, id, OP_GMTraining).is_empty());
        // not a trainer at all, and a bad size
        s.entity.clients.get_mut(&id).unwrap().position = [0.0; 4];
        s.handle_gm_training(id, &open(id)).await;
        s.handle_gm_training(id, &[0; 8]).await;
        assert!(out(&mut s, id, OP_GMTraining).is_empty());
    }

    #[tokio::test]
    async fn training_a_skill_costs_money_and_a_point_and_stops_at_the_cap() {
        let (mut s, id, npc) = fixture();
        s.entity.clients.get_mut(&id).unwrap().pp.skills[33] = 60;
        // the skill's own save, measured alone
        let cid = s.entity.clients[&id].character_id;
        let n0 = s.writer.submitted(cid);
        s.set_skill(id, 33, 60).await;
        let skill_saves = s.writer.submitted(cid) - n0;
        let n1 = s.writer.submitted(cid);
        s.handle_gm_train_skill(id, &packet(npc, 0, 33)).await;
        // TakeMoneyFromPP's SaveCurrency comes with the skill's save; before, the cost was not saved
        assert_eq!(s.writer.submitted(cid) - n1, skill_saves + 1);
        let c = &s.entity.clients[&id];
        assert_eq!({ c.pp.skills[33] }, 61);
        assert_eq!({ c.pp.points }, 4);
        // (60 - 10)^3 / 100 = 1250 copper
        assert_eq!(
            i64::from({ c.pp.platinum }) * 1000
                + i64::from({ c.pp.gold }) * 100
                + i64::from({ c.pp.silver }) * 10
                + i64::from({ c.pp.copper }),
            10_000 - 1250
        );
        let confirm = out(&mut s, id, OP_GMTrainSkillConfirm);
        assert_eq!(confirm.len(), 1);
        assert_eq!(&confirm[0][0..4], &33u32.to_le_bytes());
        assert_eq!(&confirm[0][4..8], &1250u32.to_le_bytes());
        // a new skill starts at the train level
        s.handle_gm_train_skill(id, &packet(npc, 0, 24)).await;
        assert_eq!({ s.entity.clients[&id].pp.skills[24] }, 1);
        // at the cap of the level (100 for offense): refused with the trainer's speech
        s.entity.clients.get_mut(&id).unwrap().pp.skills[33] = 100;
        out(&mut s, id, OP_FormattedMessage);
        let before = { s.entity.clients[&id].pp.points };
        s.handle_gm_train_skill(id, &packet(npc, 0, 33)).await;
        assert_eq!({ s.entity.clients[&id].pp.points }, before);
        assert_eq!(out(&mut s, id, OP_FormattedMessage).len(), 1);
        // a skill the class cannot have, and no points
        s.handle_gm_train_skill(id, &packet(npc, 0, 8)).await;
        assert_eq!({ s.entity.clients[&id].pp.skills[8] }, 0);
        s.entity.clients.get_mut(&id).unwrap().pp.points = 0;
        s.handle_gm_train_skill(id, &packet(npc, 0, 33)).await;
        assert_eq!({ s.entity.clients[&id].pp.skills[33] }, 100);
    }

    #[tokio::test]
    async fn a_player_who_cannot_pay_is_not_trained() {
        let (mut s, id, npc) = fixture();
        {
            let c = s.entity.clients.get_mut(&id).unwrap();
            c.pp.skills[33] = 60;
            (c.pp.platinum, c.pp.gold, c.pp.silver, c.pp.copper) = (0, 0, 0, 1000);
        }
        s.handle_gm_train_skill(id, &packet(npc, 0, 33)).await;
        let c = &s.entity.clients[&id];
        assert_eq!({ c.pp.skills[33] }, 60);
        assert_eq!({ c.pp.points }, 5);
    }

    #[tokio::test]
    async fn languages_are_trained_and_the_window_always_closes() {
        let (mut s, id, npc) = fixture();
        s.entity.clients.get_mut(&id).unwrap().pp.languages[3] = 50;
        s.handle_gm_train_skill(id, &packet(npc, 1, 3)).await;
        let c = &s.entity.clients[&id];
        assert_eq!(c.pp.languages[3], 51);
        // (50 - 10)^3 / 100 = 640 copper
        assert_eq!(
            i64::from({ c.pp.platinum }) * 1000
                + i64::from({ c.pp.gold }) * 100
                + i64::from({ c.pp.silver }) * 10
                + i64::from({ c.pp.copper }),
            10_000 - 640
        );
        // 103 = 100 + the language
        assert_eq!(
            &out(&mut s, id, OP_GMTrainSkillConfirm)[0][0..4],
            &103u32.to_le_bytes()
        );
        // a language past the 25th is refused
        s.handle_gm_train_skill(id, &packet(npc, 1, 26)).await;
        // the end of the training answers even when the trainer is no trainer
        let mut end = vec![0u8; 8];
        end[0..4].copy_from_slice(&u32::from(id).to_le_bytes());
        s.handle_gm_end_training(id, &end).await;
        assert_eq!(out(&mut s, id, OP_GMEndTrainingResponse).len(), 1);
        s.handle_gm_end_training(id, &[0; 3]).await;
        assert!(out(&mut s, id, OP_GMEndTrainingResponse).is_empty());
    }
}
