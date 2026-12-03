//! GM commands of the gap list, part A (zone/gm_commands/*.cpp) - upstream 1d9cb5c. On the dispatcher of
//! gmcmd.rs and the helpers of gmcmd_cmds.rs; each command keeps the upstream usage text and answers.
//!
//! Rules and disciplines: acceptrules, serverrules, untraindiscs, untraindisc, traindisc, resetdisc_timer.
//! AA and experience: resetaa, resetaa_timer, grantaa, exptoggle. Looks: undye, dye, doanim,
//! illusion_block. Pets: makepet, petname, petitems. Players: clearxtargets, kick, interrupt,
//! refreshgroup, emote, chat. Factions: faction_association, faction. Zones and places: flagedit, nudge,
//! zone_instance, gmzone. Corpses: corpsefix, summonburiedplayercorpse.
//!
//! The `Client::`, `Mob::` and `EntityList::` functions only these commands use are ported here next to
//! them (the discipline list, `ResetLeadershipAA`, `SetEXPEnabled`, `Undye`, `DyeArmorBySlot`,
//! `SendBotCommandHelpWindow`, `InterruptSpell(message, color)`, `RefreshGroupFromDB`, `CorpseFix`).
//!
//! Left out, each for a part the Rust zone does not have: push (forced movement of NPCs),
//! appearanceeffects (saved appearance effects), feature and randomfeatures (a mob's looks apart from
//! the profile or the NPC type), interrogateinv (`Client::InterrogateInventory`), copycharacter
//! (`Database::CopyCharacter`), augmentitem (`Object::HandleAugmentation`), corpse (the graveyard, corpse
//! locks and `Corpse::QueryLoot`), peqzone (`Mob::IsInvisible`, mesmerize and the PEQZone flags of a
//! character), scale (the NPC scale manager), gearup (it installs its table from a download).

use eq_db_repos::tables::character_disciplines::CharacterDisciplines;
use eq_db_repos::tables::character_material::CharacterMaterial;
use eq_rof2::ops::*;

use crate::Server;
use crate::client::ZoneMode;
use crate::gmcmd::{Sep, to_bool, to_int};
use crate::gmcmd_cmds::Tgt;
use crate::inventory::Save;
use crate::inventory_profile::InventoryProfile;
use crate::worldserver::chat::{RED, WHITE, YELLOW};

/// MAX_PP_DISCIPLINES
const MAX_PP_DISCIPLINES: usize = 100;
/// pTimerDisciplineReuseStart / pTimerDisciplineReuseEnd
const DISCIPLINE_REUSE_START: u32 = 14;
const DISCIPLINE_REUSE_END: u32 = 24;
/// MAX_DISCIPLINE_TIMERS
const MAX_DISCIPLINE_TIMERS: u32 = 20;
/// EQ::skills::SkillTigerClaw
const SKILL_TIGER_CLAW: i32 = 52;
/// EQ::textures::LastTexture (the secondary hand)
const LAST_TEXTURE: usize = 8;
/// AppearanceType::Animation and Animation::Standing
const APPEARANCE_ANIMATION: u16 = 14;
const ANIMATION_STANDING: u32 = 100;
/// The Vial of Prismatic Dye of #dye
const PRISMATIC_DYE: u32 = 32557;
/// pTimerClearXTarget
const CLEAR_XTARGET_TIMER: u32 = 50;
/// Language::MaxValue
const LANGUAGE_MAX_VALUE: u8 = 100;

impl Server {
    /// The commands of this file. False = not one of them.
    pub(crate) async fn run_command_gap_a(&mut self, id: u16, func: &str, sep: &Sep) -> bool {
        match func {
            "command_acceptrules" => self.cmd_acceptrules(id).await,
            "command_serverrules" => self.client_send_rules(id),
            "command_untraindiscs" => self.cmd_untraindiscs(id).await,
            "command_untraindisc" => self.cmd_untraindisc(id, sep).await,
            "command_traindisc" => self.cmd_traindisc(id, sep).await,
            "command_resetdisc_timer" => self.cmd_resetdisc_timer(id, sep),
            "command_resetaa" => self.cmd_resetaa(id, sep).await,
            "command_resetaa_timer" => self.cmd_resetaa_timer(id, sep),
            "command_grantaa" => self.cmd_grantaa(id, sep).await,
            "command_exptoggle" => self.cmd_exptoggle(id, sep).await,
            "command_undye" => self.cmd_undye(id).await,
            "command_dye" => self.cmd_dye(id, sep).await,
            "command_makepet" => self.cmd_makepet(id, sep).await,
            "command_petname" => self.cmd_petname(id, sep),
            "command_petitems" => self.cmd_petitems(id).await,
            "command_clearxtargets" => self.cmd_clearxtargets(id, sep),
            "command_kick" => self.cmd_kick(id, sep),
            "command_emote" => self.cmd_emote(id, sep),
            "command_chat" => self.cmd_chat(id, sep),
            "command_faction_association" => self.cmd_faction_association(id, sep).await,
            "command_faction" => self.cmd_faction(id, sep).await,
            "command_doanim" => self.cmd_doanim(id, sep),
            "command_illusion_block" => self.cmd_illusion_block(id, sep),
            "command_flagedit" => self.cmd_flagedit(id, sep).await,
            "command_nudge" => self.cmd_nudge(id, sep),
            "command_corpsefix" => self.cmd_corpsefix(id),
            "command_summonburiedplayercorpse" => self.cmd_summonburiedplayercorpse(id).await,
            "command_zone_instance" => self.cmd_zone_instance(id, sep).await,
            "command_gmzone" => self.cmd_gmzone(id, sep).await,
            "command_interrupt" => self.cmd_interrupt(id, sep),
            "command_refreshgroup" => self.cmd_refreshgroup(id).await,
            _ => return false,
        }
        true
    }

    // ---- rules --------------------------------------------------------------------------

    /// command_acceptrules (gm_commands/acceptrules.cpp): records that the account agreed to the server
    /// rules and lets the character stand up (zone-in froze it). `Database::SetAgreementFlag` rewrites the
    /// whole account row upstream; here only `rulesflag` is written.
    async fn cmd_acceptrules(&mut self, id: u16) {
        let account = self.entity.clients.get(&id).map_or(0, |c| c.account_id);
        let table = self.db.t("account");
        // Database::GetAgreementFlag: 0 when the account is not found
        let flag = self
            .db
            .raw(&format!(
                "SELECT `rulesflag` FROM `{table}` WHERE `id` = {account} LIMIT 1"
            ))
            .await
            .first()
            .and_then(|r| crate::db::cell(r, 0))
            .map_or(0, |v| to_int(&v) as u8);
        if flag != 0 {
            self.gm_msg(id, "You have already agreed to the rules.");
            return;
        }
        let _ = self
            .db
            .raw_ok(&format!(
                "UPDATE `{table}` SET `rulesflag` = 1 WHERE `id` = {account}"
            ))
            .await;
        self.send_appearance(id, APPEARANCE_ANIMATION, ANIMATION_STANDING, true);
        self.gm_msg(id, "It is recorded you have agreed to the rules.");
    }

    /// command_serverrules (gm_commands/serverrules.cpp), Client::SendRules: the World:Rules rule, or
    /// the `Rules` variable when the rule is empty, one numbered line per `|` separated part.
    fn client_send_rules(&mut self, id: u16) {
        let mut rules = self.rules.s("World:Rules").to_string();
        if rules.is_empty() {
            match self.variable("Rules") {
                Some(v) => rules = v.to_string(),
                None => return,
            }
        }
        for (i, line) in rules.split('|').enumerate() {
            self.gm_msg(id, &format!("{}. {line}", i + 1));
        }
    }

    // ---- disciplines --------------------------------------------------------------------

    /// Client::SendDisciplineUpdate
    fn send_discipline_update(&mut self, t: u16) {
        if let Some(c) = self.cl(t) {
            let d = c.pp.disciplines;
            c.queue(OP_DisciplineUpdate, crate::pod::to_vec(&d));
        }
    }

    /// Client::HasDisciplineLearned
    fn has_discipline_learned(&self, t: u16, spell_id: u16) -> bool {
        self.entity.clients.get(&t).is_some_and(|c| {
            let values = c.pp.disciplines.values;
            values.contains(&u32::from(spell_id))
        })
    }

    /// Client::SaveDisciplines: the empty slots' rows are deleted, the others replaced
    async fn save_disciplines(&mut self, t: u16) {
        let Some(c) = self.entity.clients.get(&t) else {
            return;
        };
        let cid = c.character_id;
        let values = c.pp.disciplines.values;
        let mut rows = vec![];
        let mut delete_slots = vec![];
        for (slot, &spell) in values.iter().enumerate() {
            if self.spells.is_valid(spell) {
                rows.push(CharacterDisciplines {
                    id: cid,
                    slot_id: slot as u16,
                    disc_id: spell as u16,
                });
            } else {
                delete_slots.push(slot.to_string());
            }
        }
        let repo = self.db.repo::<CharacterDisciplines>();
        let Ok(mut conn) = self.db.conn().await else {
            return;
        };
        if !delete_slots.is_empty() {
            crate::db::ok(
                repo.delete_where(
                    &mut conn,
                    &format!(
                        "`id` = {cid} AND `slot_id` IN ({})",
                        delete_slots.join(", ")
                    ),
                )
                .await,
                "SaveDisciplines",
            );
        }
        if !rows.is_empty() {
            crate::db::ok(repo.replace_many(&mut conn, &rows).await, "SaveDisciplines");
        }
    }

    /// command_untraindiscs (gm_commands/untraindiscs.cpp), Client::UntrainDiscAll: every learned
    /// discipline of the caller, or of a GM's player target, is forgotten. As upstream the list is sent
    /// once per forgotten discipline and the answer goes to the one who lost them.
    async fn cmd_untraindiscs(&mut self, id: u16) {
        let t = self.gm_client_target(id);
        for slot in 0..MAX_PP_DISCIPLINES {
            let learned = self
                .entity
                .clients
                .get(&t)
                .is_some_and(|c| c.pp.disciplines.values[slot] != 0);
            if !learned {
                continue;
            }
            // UntrainDisc(slot, update_client = true, defer_save = true)
            if let Some(c) = self.cl(t) {
                c.pp.disciplines.values[slot] = 0;
            }
            self.send_discipline_update(t);
        }
        self.save_disciplines(t).await;
        if let Some(c) = self.cl(t) {
            c.message(YELLOW, "All disciplines removed.");
        }
    }

    /// command_untraindisc (gm_commands/untraindisc.cpp), Client::UntrainDiscBySpellID: one discipline
    /// of the caller, or of a GM's player target, is forgotten.
    async fn cmd_untraindisc(&mut self, id: u16, sep: &Sep) {
        if sep.argnum == 0 || !sep.is_number(1) {
            self.gm_msg(
                id,
                "Usage: #untraindisc [Spell ID] - Untrain your or your target's discipline by Spell ID",
            );
            return;
        }
        let t = self.gm_client_target(id);
        let spell = to_int(&sep.a(1)).clamp(0, 65535) as u16;
        let Some(name) = self.spells.get(spell).map(|s| s.name.clone()) else {
            self.gm_msg(id, &format!("Spell ID {spell} could not be found."));
            return;
        };
        let d = self.target_desc(id, Tgt::Client(t), false);
        let slot = self.entity.clients.get(&t).and_then(|c| {
            let values = c.pp.disciplines.values;
            values.iter().position(|&v| v == u32::from(spell))
        });
        let Some(slot) = slot else {
            self.gm_msg(
                id,
                &format!(
                    "{d} {} not have {name} ({spell}) trained.",
                    if t == id { "do" } else { "does" }
                ),
            );
            return;
        };
        // UntrainDisc(slot, update_client = true, defer_save = false)
        let Some(c) = self.cl(t) else { return };
        c.pp.disciplines.values[slot] = 0;
        let cid = c.character_id;
        if let Ok(mut conn) = self.db.conn().await {
            crate::db::ok(
                self.db
                    .repo::<CharacterDisciplines>()
                    .delete_where(&mut conn, &format!("`id` = {cid} AND `slot_id` = {slot}"))
                    .await,
                "DeleteCharacterDiscipline",
            );
        }
        self.send_discipline_update(t);
        self.gm_msg(id, &format!("Untraining {name} ({spell}) for {d}."));
    }

    /// Client::GetLearnableDisciplines. The Spells:EnableSpellGlobals / EnableSpellBuckets checks (both
    /// off by default) are not ported, as in #scribespells.
    fn learnable_disciplines(&self, t: u16, min_level: u8, max_level: u8) -> Vec<u16> {
        let Some(c) = self.entity.clients.get(&t) else {
            return vec![];
        };
        let class = usize::from(c.class_).saturating_sub(1).min(15);
        let cha_hack = self.rules.b("Spells:UseCHAScribeHack");
        let mut ids = vec![];
        for sid in 0..self.spells.records.min(u32::from(u16::MAX)) as u16 {
            let Some(sp) = self.spells.get(sid) else {
                continue;
            };
            let f = &sp.formula;
            let lvl = f.classes[class];
            if !self.rules.f().is_discipline(sid, f)
                || f.classes[0] == 0
                || (max_level != 0 && lvl > max_level)
                || (min_level > 1 && lvl < min_level)
                || f.skill == SKILL_TIGER_CLAW
                || (cha_hack && f.effect_id[11] == eq_formulas::spells::se::CHA)
                || self.has_discipline_learned(t, sid)
            {
                continue;
            }
            ids.push(sid);
        }
        ids
    }

    /// Client::GetNextAvailableDisciplineSlot
    fn next_discipline_slot(&self, t: u16, from: usize) -> Option<usize> {
        let values = self.entity.clients.get(&t)?.pp.disciplines.values;
        (from..MAX_PP_DISCIPLINES).find(|&i| !self.spells.is_valid(values[i]))
    }

    /// Client::LearnDisciplines: the disciplines of the class in the level range go into the free
    /// slots; the number learned.
    async fn learn_disciplines(&mut self, t: u16, min_level: u8, max_level: u8) -> u16 {
        let mut slot = self.next_discipline_slot(t, 0);
        let mut learned = 0u16;
        for sid in self.learnable_disciplines(t, min_level, max_level) {
            let Some(cur) = slot else {
                let name = self
                    .spells
                    .get(sid)
                    .map_or(String::new(), |s| s.name.clone());
                if let Some(c) = self.cl(t) {
                    c.message(
                        RED,
                        &format!(
                            "Unable to learn {name} ({sid}) because your Discipline slots are full."
                        ),
                    );
                }
                break;
            };
            if self.has_discipline_learned(t, sid) {
                continue;
            }
            if let Some(c) = self.cl(t) {
                c.pp.disciplines.values[cur] = u32::from(sid);
            }
            slot = self.next_discipline_slot(t, cur);
            learned += 1;
        }
        if learned > 0 {
            let m = if learned == 1 {
                "a new discipline".to_string()
            } else {
                format!("{learned} new disciplines")
            };
            if let Some(c) = self.cl(t) {
                c.message(WHITE, &format!("You have learned {m}!"));
            }
            self.send_discipline_update(t);
            self.save_disciplines(t).await;
        }
        learned
    }

    /// command_traindisc (gm_commands/traindisc.cpp): the caller, or a GM's player target, learns the
    /// disciplines of its class between the two levels.
    async fn cmd_traindisc(&mut self, id: u16, sep: &Sep) {
        let t = self.gm_client_target(id);
        if sep.argnum < 1 || !sep.is_number(1) {
            self.gm_msg(id, "Usage: #traindisc [Max Level] [Min Level]");
            return;
        }
        let rule_max = self.rules.i("Character:MaxLevel") as u8;
        let mut max_level = to_int(&sep.a(1)) as u8;
        let mut min_level = if sep.is_number(2) {
            to_int(&sep.a(2)) as u8
        } else {
            1
        };
        let gm = self.entity.clients.get(&id).is_some_and(|c| c.get_gm());
        if !gm {
            max_level = max_level.min(rule_max);
            min_level = min_level.min(rule_max);
        }
        if max_level < 1 || min_level < 1 {
            self.gm_msg(id, "Level must be greater than or equal to 1.");
            return;
        }
        if min_level > max_level {
            self.gm_msg(
                id,
                "Minimum Level must be less than or equal to Maximum Level.",
            );
            return;
        }
        let learned = self.learn_disciplines(t, min_level, max_level).await;
        if t != id {
            let m = match learned {
                0 => "No new disciplines".to_string(),
                1 => "A new discipline".to_string(),
                n => format!("{n} New disciplines"),
            };
            let d = self.target_desc(id, Tgt::Client(t), false);
            self.gm_msg(id, &format!("{m} learned for {d}."));
        }
    }

    /// Client::ResetDisciplineTimer: the persistent timer goes and the client's timer is zeroed
    /// (`SendDisciplineTimer(timer_id, 0)`, only the 20 timers the client has).
    fn reset_discipline_timer(&mut self, t: u16, timer_id: u32) {
        // pTimerType is 16 bits wide
        let ty = u32::from(DISCIPLINE_REUSE_START.wrapping_add(timer_id) as u16);
        let Some(c) = self.cl(t) else { return };
        if c.ptimers.enabled(ty) {
            c.ptimers.clear(ty);
        }
        if timer_id < MAX_DISCIPLINE_TIMERS {
            // DisciplineTimer_Struct {TimerID, Duration}
            let mut p = timer_id.to_le_bytes().to_vec();
            p.extend(0u32.to_le_bytes());
            c.queue(OP_DisciplineTimer, p);
        }
    }

    /// command_resetdisc_timer (gm_commands/resetdisc_timer.cpp): one discipline reuse timer, or all of
    /// them, of the caller or its player target.
    fn cmd_resetdisc_timer(&mut self, id: u16, sep: &Sep) {
        if sep.argnum == 0 {
            self.gm_msg(
                id,
                "Usage: #resetdisc_timer all - Reset all Discipline timers",
            );
            self.gm_msg(
                id,
                "Usage: #resetdisc_timer [Timer ID] - Reset Discipline timer by ID",
            );
            return;
        }
        let t = self.client_target(id);
        let d = self.target_desc(id, Tgt::Client(t), false);
        if sep.a(1).eq_ignore_ascii_case("all") {
            self.gm_msg(id, &format!("Reset all Discipline timers for {d}."));
            // Client::ResetAllDisciplineTimers
            for ty in DISCIPLINE_REUSE_START..=DISCIPLINE_REUSE_END {
                self.reset_discipline_timer(t, ty - DISCIPLINE_REUSE_START);
            }
            return;
        }
        if sep.is_number(1) {
            let timer_id = crate::strings::to_unsigned_int(&sep.a(1));
            self.gm_msg(id, &format!("Reset Discipline timer {timer_id} for {d}."));
            self.reset_discipline_timer(t, timer_id);
        }
    }

    // ---- AA and experience --------------------------------------------------------------

    /// Client::ResetLeadershipAA: the leadership ranks, points and experience go, in the profile and
    /// in character_leadership_abilities.
    async fn client_reset_leadership_aa(&mut self, t: u16) {
        let Some(c) = self.cl(t) else { return };
        c.queue(OP_ClearLeadershipAbilities, vec![]);
        c.pp.leader_abilities.ranks = [0; 32];
        c.pp.group_leadership_points = 0;
        c.pp.raid_leadership_points = 0;
        c.pp.group_leadership_exp = 0;
        c.pp.raid_leadership_exp = 0;
        let cid = c.character_id;
        // DeleteCharacterLeadershipAbilities
        let _ = self
            .db
            .raw_ok(&format!(
                "DELETE FROM `{}` WHERE `id` = {cid}",
                self.db.t("character_leadership_abilities")
            ))
            .await;
    }

    /// command_resetaa (gm_commands/resetaa.cpp): refunds the AAs, or wipes the leadership AAs, of the
    /// caller or its player target.
    async fn cmd_resetaa(&mut self, id: u16, sep: &Sep) {
        let t = self.client_target(id);
        let is_aa = sep.a(1).eq_ignore_ascii_case("aa");
        let is_leadership = sep.a(1).eq_ignore_ascii_case("leadership");
        if sep.argnum == 0 || (!is_aa && !is_leadership) {
            self.gm_msg(id, "Usage: #resetaa aa - Resets and refunds a player's AAs");
            self.gm_msg(
                id,
                "Usage: #resetaa leadership - Resets a player's Leadership AAs",
            );
            return;
        }
        if is_aa {
            self.client_reset_aa(t).await;
        } else {
            self.client_reset_leadership_aa(t).await;
        }
        let d = self.target_desc(id, Tgt::Client(t), false);
        self.gm_msg(
            id,
            &format!(
                "Successfully reset all{} AAs for {d}.",
                if is_aa { "" } else { " Leadership" }
            ),
        );
    }

    /// command_resetaa_timer (gm_commands/resetaa_timer.cpp): the AA reuse timers of the caller or its
    /// player target. Kept from upstream: `Client::ResetAlternateAdvancementTimer(int ability)` ignores
    /// its argument and resets the timer of the AA the client is casting, so the Timer ID form only
    /// does something while the target casts an AA.
    fn cmd_resetaa_timer(&mut self, id: u16, sep: &Sep) {
        if sep.argnum == 0 {
            self.gm_msg(
                id,
                "Usage: #resetaa_timer all - Reset all Alternate Advancement timers",
            );
            self.gm_msg(
                id,
                "Usage: #resetaa_timer [Timer ID] - Reset Alternate Advancement timer by ID",
            );
            return;
        }
        let t = self.client_target(id);
        let d = self.target_desc(id, Tgt::Client(t), false);
        if sep.a(1).eq_ignore_ascii_case("all") {
            self.gm_msg(
                id,
                &format!("Reset all Alternate Advancement timers for {d}."),
            );
            self.reset_aa_timers(t);
        } else if sep.is_number(1) {
            let timer_id = to_int(&sep.a(1)) as i32;
            self.gm_msg(
                id,
                &format!("Reset Alternate Advancement timer {timer_id} for {d}."),
            );
            let casting_aa = self
                .entity
                .clients
                .get(&t)
                .and_then(|c| c.casting.active.as_ref())
                .map_or(0, |cast| cast.aa_rank);
            self.reset_aa_timer(t, casting_aa);
        }
    }

    /// command_grantaa (gm_commands/grantaa.cpp): every AA the targeted player may use is granted, up
    /// to a level when one is given. The answer keeps the missing space of upstream before "except".
    async fn cmd_grantaa(&mut self, id: u16, sep: &Sep) {
        let Some(Tgt::Client(t)) = self.gm_target(id) else {
            self.gm_msg(id, "You must target a player to use this command.");
            return;
        };
        let unlock_level = if sep.is_number(1) {
            crate::strings::to_unsigned_int(&sep.a(1)) as u8
        } else {
            0
        };
        let skip_grant_only = sep.is_number(2) && to_bool(&sep.a(2));
        self.grant_all_aa_points(t, unlock_level, skip_grant_only)
            .await;
        let d = self.target_desc(id, Tgt::Client(t), false);
        let up_to = if unlock_level != 0 {
            format!(" up to level {unlock_level}")
        } else {
            String::new()
        };
        self.gm_msg(
            id,
            &format!(
                "Successfully granted all Alternate Advancements for {d}{up_to}{}.",
                if skip_grant_only {
                    "except for grant only AAs"
                } else {
                    ""
                }
            ),
        );
    }

    /// command_exptoggle (gm_commands/exptoggle.cpp), Client::SetEXPEnabled: experience gain of the
    /// caller, or of a GM's player target, on or off. As upstream the flag in memory only follows when
    /// the character_data row changed.
    async fn cmd_exptoggle(&mut self, id: u16, sep: &Sep) {
        if sep.argnum == 0 || sep.argnum > 1 {
            self.gm_msg(
                id,
                "Usage: #exptoggle [Toggle] - Toggle your or your target's experience gain.",
            );
            return;
        }
        let t = self.gm_client_target(id);
        let enabled = to_bool(&sep.a(1));
        let cid = self.entity.clients.get(&t).map_or(0, |c| c.character_id);
        // the saves queued for the character go first, so they do not write the old flag back
        self.writer.flush(cid).await;
        let sql = format!(
            "UPDATE `{}` SET `exp_enabled` = {} WHERE `id` = {cid}",
            self.db.t("character_data"),
            u8::from(enabled)
        );
        let updated = match self.db.conn().await {
            Ok(mut conn) => eq_db_repos::repo::query_affected(&mut conn, &sql)
                .await
                .is_ok_and(|n| n > 0),
            Err(_) => false,
        };
        if updated && let Some(c) = self.cl(t) {
            c.exp_enabled = enabled;
        }
        let d = self.target_desc(id, Tgt::Client(t), false);
        self.gm_msg(
            id,
            &format!(
                "Experience gain for {d} is now {}abled.",
                if enabled { "en" } else { "dis" }
            ),
        );
    }

    // ---- looks --------------------------------------------------------------------------

    /// command_undye (gm_commands/undye.cpp), Client::Undye: the worn armor of the caller, or of a GM's
    /// player target, gets its item colors back and the tints of the profile go.
    async fn cmd_undye(&mut self, id: u16) {
        let t = self.gm_client_target(id);
        for slot in 0..=LAST_TEXTURE {
            let inv_slot = InventoryProfile::calc_slot_from_material(slot as u8);
            let Some(c) = self.cl(t) else { return };
            let worn = c
                .items
                .inv
                .get_mut(inv_slot)
                .map(|inst| inst.color = inst.item.Color)
                .is_some();
            c.pp.item_tint.Slot[slot].Color = 0;
            if worn {
                self.inv_save(t, Save::Slot(inv_slot)).await;
            }
            self.send_wear_change(t, slot);
        }
        // DeleteCharacterMaterialColor
        let cid = self.entity.clients.get(&t).map_or(0, |c| c.character_id);
        if let Ok(mut conn) = self.db.conn().await {
            crate::db::ok(
                self.db
                    .repo::<CharacterMaterial>()
                    .delete_where(&mut conn, &format!("`id` = {cid}"))
                    .await,
                "DeleteCharacterMaterialColor",
            );
        }
        let d = self.target_desc(id, Tgt::Client(t), false);
        self.gm_msg(id, &format!("Undyed armor for {d}."));
    }

    /// Client::DyeArmorBySlot. Upstream indexes the nine tints of the profile with any slot number (a
    /// write past the array from slot 9 on); here a slot that is not a material slot does nothing.
    async fn dye_armor_by_slot(
        &mut self,
        t: u16,
        slot: u8,
        red: u8,
        green: u8,
        blue: u8,
        tint: u8,
    ) {
        let i = usize::from(slot);
        if i > LAST_TEXTURE {
            return;
        }
        let inv_slot = InventoryProfile::calc_slot_from_material(slot);
        let color = (u32::from(red) << 16) | (u32::from(green) << 8) | u32::from(blue);
        let Some(c) = self.cl(t) else { return };
        let cid = c.character_id;
        let worn = c
            .items
            .inv
            .get_mut(inv_slot)
            .map(|inst| inst.color = color)
            .is_some();
        if worn {
            // SaveCharacterMaterialColor
            if let Ok(mut conn) = self.db.conn().await {
                crate::db::ok(
                    self.db
                        .repo::<CharacterMaterial>()
                        .replace_one(
                            &mut conn,
                            &CharacterMaterial {
                                id: cid,
                                slot,
                                blue,
                                green,
                                red,
                                use_tint: u8::MAX,
                                color,
                            },
                        )
                        .await,
                    "SaveCharacterMaterialColor",
                );
            }
            self.inv_save(t, Save::Slot(inv_slot)).await;
        }
        if let Some(c) = self.cl(t) {
            // Tint_Struct: blue, green, red, use tint
            let old = c.pp.item_tint.Slot[i].Color;
            let use_tint = if worn {
                if tint != 0 { 0xFF00_0000 } else { 0 }
            } else {
                old & 0xFF00_0000
            };
            c.pp.item_tint.Slot[i].Color = use_tint | color;
        }
        self.send_wear_change(t, i);
    }

    /// command_dye (gm_commands/dye.cpp): the caller's armor in a material slot takes a color. With
    /// Command:DyeCommandRequiresDyes a Vial of Prismatic Dye is used up. The item link of the refusal
    /// is plain text here.
    async fn cmd_dye(&mut self, id: u16, sep: &Sep) {
        const SYNTAX: &str =
            "Command Syntax: #dye help | #dye [slot] [red] [green] [blue] [use_tint]";
        let args = sep.argnum;
        if args == 0 {
            self.gm_msg(id, SYNTAX);
            return;
        }
        if args == 1 && sep.a(1).eq_ignore_ascii_case("help") {
            self.gm_msg(id, SYNTAX);
            self.gm_msg(id, "Red, Green, and Blue go from 0 to 255.");
            let slots: Vec<String> = ["Helmet", "Chest", "Arms", "Wrist", "Hands", "Legs", "Feet"]
                .iter()
                .enumerate()
                .map(|(i, s)| format!("({i}) {s}"))
                .collect();
            self.gm_msg(id, &format!("Slots are as follows: {}", slots.join(", ")));
            return;
        }
        let arg = |i: usize, default: u8| {
            if args >= i && sep.is_number(i) {
                to_int(&sep.a(i)) as u8
            } else {
                default
            }
        };
        let (slot, red, green, blue, use_tint) = (
            arg(1, 0),
            arg(2, 255),
            arg(3, 255),
            arg(4, 255),
            arg(5, 255),
        );
        if self.rules.b("Command:DyeCommandRequiresDyes") {
            if self.count_item(id, PRISMATIC_DYE) >= 1 {
                self.remove_item_by_id(id, PRISMATIC_DYE, 1).await;
            } else {
                self.load_items(vec![PRISMATIC_DYE]).await;
                let link = crate::inventory::item_link(self.get_item(PRISMATIC_DYE).as_deref());
                self.gm_msg(id, &format!("This command requires a {link} to use."));
                return;
            }
        }
        self.dye_armor_by_slot(id, slot, red, green, blue, use_tint)
            .await;
    }

    // ---- pets ---------------------------------------------------------------------------

    /// command_makepet (gm_commands/makepet.cpp): `MakePet(0, name)`, a pet of the `pets` table type
    /// the argument names (upstream calls the argument a pet name), with the caller's pet focus.
    async fn cmd_makepet(&mut self, id: u16, sep: &Sep) {
        let pet_type = sep.a(1);
        if sep.argnum == 0 || pet_type.is_empty() {
            self.gm_msg(id, "Usage: #makepet [Pet Name]");
            return;
        }
        self.make_powered_pet(id, 0, &pet_type, -1, None, 0.0).await;
    }

    /// The owner of an NPC that `Mob::IsPet` holds for (a swarm pet has no owner id upstream).
    fn pet_owner_of(&self, npc: u16) -> Option<u16> {
        self.entity
            .npcs
            .get(&npc)
            .and_then(|n| n.pet.as_ref())
            .filter(|p| p.pet_type != crate::pets::pet_type::SWARM)
            .map(|p| p.owner)
    }

    /// command_petname (gm_commands/petname.cpp): the caller's targeted pet gets a temporary name.
    /// Kept from upstream: `sep->arg[1]` is never null, so the command without a name renames the pet
    /// to the empty name (made unique) and "Restored the original name." is never reached.
    fn cmd_petname(&mut self, id: u16, sep: &Sep) {
        let pet = match self.gm_target(id) {
            Some(Tgt::Npc(n)) if self.pet_owner_of(n) == Some(id) => n,
            _ => {
                self.gm_msg(id, "You must target your pet to use this command.");
                return;
            }
        };
        let old_name = self.gm_name(Tgt::Npc(pet));
        let new_name = sep.a(1);
        self.quest_temp_name(pet, Some(new_name.clone()));
        self.gm_msg(
            id,
            &format!("Renamed your pet from {old_name} to {new_name}."),
        );
    }

    /// command_petitems (gm_commands/petitems.cpp) with NPC::QueryLoot(c, true): the items the caller's
    /// pet (or the targeted pet, when it is the caller's) carries. The bot owner check has no bots to
    /// apply to; the item links carry no augments.
    async fn cmd_petitems(&mut self, id: u16) {
        let mut t = self.pet_of(id);
        if let Some(Tgt::Npc(n)) = self.gm_target(id) {
            t = Some(n);
        }
        let Some((t, owner)) = t.and_then(|t| Some((t, self.pet_owner_of(t)?))) else {
            self.gm_msg(
                id,
                "You must have a pet or target a bot's pet to use this command.",
            );
            return;
        };
        let pet_owner = if self.entity.clients.contains_key(&owner) {
            if owner != id {
                self.gm_msg(id, "You do not own the targeted pet.");
                return;
            }
            "Your".to_string()
        } else if self.entity.npcs.contains_key(&owner) {
            // an owner that is not a client is named as a bot by the upstream text
            let name = self.gm_name(Tgt::Npc(owner));
            format!(
                "Your bot {name}{}",
                if name.ends_with('s') { "'" } else { "'s" }
            )
        } else {
            self.gm_msg(id, "Invalid owner for pet.");
            return;
        };
        let items: Vec<(u32, u16)> = self.entity.npcs.get(&t).map_or(vec![], |n| {
            n.loot_items
                .iter()
                .map(|l| (l.item_id, l.charges))
                .collect()
        });
        self.load_items(items.iter().map(|i| i.0).collect()).await;
        let mut number = 0;
        for &(item_id, charges) in &items {
            let Some(item) = self.get_item(item_id).filter(|_| item_id != 0) else {
                crate::log!(Error, "Database error, invalid item.");
                continue;
            };
            number += 1;
            let link = crate::inventory::item_link(Some(&item));
            let amount = if charges > 1 {
                format!(" Amount: {charges}")
            } else {
                String::new()
            };
            self.gm_msg(id, &format!("Item {number} | {link} ({item_id}){amount}"));
        }
        let n = items.len();
        self.gm_msg(
            id,
            &format!(
                "{pet_owner} pet has {n} item{}.",
                if n != 1 { "s" } else { "" }
            ),
        );
    }

    // ---- extended targets ---------------------------------------------------------------

    /// Client::ClearXTargets: every used slot lets its mob go and is sent empty.
    fn client_clear_xtargets(&mut self, cid: u16) {
        let max = self
            .entity
            .clients
            .get(&cid)
            .map_or(0, |c| usize::from(c.xt.max).min(crate::xtargets::HARDCAP));
        for i in 0..max {
            let held = self
                .entity
                .clients
                .get(&cid)
                .map_or(0, |c| c.xt.slots[i].id);
            if held == 0 {
                continue;
            }
            if self.entity.mob_ref(held).is_some() {
                self.client_remove_xtarget(cid, held);
            }
            if let Some(c) = self.cl(cid) {
                c.xt.slots[i].id = 0;
                c.xt.slots[i].name.clear();
            }
            self.send_xtarget_slot(cid, i);
        }
    }

    /// command_clearxtargets (gm_commands/clearxtargets.cpp): empties the caller's Extended Target
    /// window, at most once per Character:ClearXTargetDelay seconds. Difference from upstream: this port
    /// works the auto targets out from the hate lists once a second (xtargets.rs), so a mob that still
    /// hates the caller is listed again; a slot whose mob is gone stays empty.
    fn cmd_clearxtargets(&mut self, id: u16, sep: &Sep) {
        let reuse = self.rules.i("Character:ClearXTargetDelay");
        if sep.argnum > 0 && sep.a(1).eq_ignore_ascii_case("help") {
            self.gm_msg(id, "Usage: #clearxtargets");
            self.gm_msg(
                id,
                "Note: Use this if your Extended Target window is bugged or has lingering targets that are invalid.",
            );
            if reuse != 0 {
                self.gm_msg(
                    id,
                    &format!(
                        "Note: This can only be used every {}.",
                        crate::strings::seconds_to_time(i64::from(reuse))
                    ),
                );
            }
            return;
        }
        let now = crate::unix_now() as u32;
        if reuse != 0 {
            let Some(c) = self.cl(id) else { return };
            let left = c.ptimers.remaining(CLEAR_XTARGET_TIMER, now);
            if !c.ptimers.expired(CLEAR_XTARGET_TIMER, false, now) {
                c.message(
                    WHITE,
                    &format!(
                        "You must wait {} before using this command again.",
                        crate::strings::seconds_to_time(i64::from(left))
                    ),
                );
                return;
            }
        }
        self.client_clear_xtargets(id);
        self.gm_msg(id, "Extended Target window has been cleared.");
        if reuse != 0
            && let Some(c) = self.cl(id)
        {
            c.ptimers.start(CLEAR_XTARGET_TIMER, reuse as u32, now);
        }
    }

    // ---- kick and messages --------------------------------------------------------------

    /// command_kick (gm_commands/kick.cpp): a character of this zone that does not outrank the caller
    /// gets OP_GMKick and is kicked; one that is not here is kicked through the world server. As
    /// upstream, nothing is said when the character here has a higher status.
    fn cmd_kick(&mut self, id: u16, sep: &Sep) {
        if sep.argnum == 0 {
            self.gm_msg(id, "Usage: #kick [Character Name]");
            return;
        }
        let name = sep.a(1);
        let (admin, my_name) = self
            .entity
            .clients
            .get(&id)
            .map_or((0, vec![]), |c| (c.admin, c.name.clone()));
        if let Some(t) = self.entity.by_name(&eq_db_repos::latin1_encode(&name)) {
            let Some(c) = self.cl(t) else { return };
            if c.admin <= admin {
                c.queue(OP_GMKick, vec![]);
                c.kick("Ordered kicked by command");
                self.gm_msg(id, &format!("{name} has been kicked from the server."));
            }
        } else if !self.world.connected() {
            self.gm_msg(id, "The world server is currently disconnected.");
        } else {
            // ServerKickPlayer_Struct {adminname[64], adminrank, name[64], account_id}
            let mut b = vec![0u8; 134];
            let n = my_name.len().min(63);
            b[..n].copy_from_slice(&my_name[..n]);
            b[64..66].copy_from_slice(&admin.to_le_bytes());
            let who = eq_db_repos::latin1_encode(&name);
            let n = who.len().min(63);
            b[66..66 + n].copy_from_slice(&who[..n]);
            self.world.send(crate::servertalk::OP_KICK_PLAYER, &b);
        }
    }

    /// command_emote (gm_commands/emote.cpp): a message of a chat type to a player, the world or this
    /// zone; `^` splits it into several messages.
    fn cmd_emote(&mut self, id: u16, sep: &Sep) {
        if sep.argnum < 3 || !sep.is_number(2) {
            self.gm_msg(id, "Usage: #emote [Name] [Type] [Message]");
            self.gm_msg(id, "Usage: #emote world [Type] [Message]");
            self.gm_msg(id, "Usage: #emote zone [Type] [Message]");
            return;
        }
        if !self.world.connected() {
            self.gm_msg(id, "Error: World server disconnected!");
            return;
        }
        let to = sep.a(1);
        let is_world = to.eq_ignore_ascii_case("world");
        let is_zone = to.eq_ignore_ascii_case("zone");
        let message = sep.plus(3);
        let typ = crate::strings::to_unsigned_int(&sep.a(2));
        for m in message.split('^') {
            if is_zone {
                // EntityList::Message(0, type, message)
                for c in self.entity.clients.values_mut() {
                    c.message(typ, m);
                }
            } else {
                let name = eq_db_repos::latin1_encode(&to);
                let to = (!is_world).then_some(name.as_slice());
                self.send_emote_message(to, 0, typ, m);
            }
        }
    }

    /// command_chat (gm_commands/chat.cpp): a message from the server ("ZServer") on a chat channel,
    /// through the world server.
    fn cmd_chat(&mut self, id: u16, sep: &Sep) {
        if sep.argnum < 2 || !sep.is_number(1) {
            self.gm_msg(id, "Usage: #chat [Channel ID] [Message]");
            return;
        }
        let channel = crate::strings::to_unsigned_int(&sep.a(1)) as u8;
        let message = eq_db_repos::latin1_encode(&sep.plus(2));
        // Language::CommonTongue with Language::MaxValue skill; entity 0 is no client ("ZServer")
        if !self.send_channel_message(0, None, channel, 0, 0, LANGUAGE_MAX_VALUE, &message) {
            self.gm_msg(id, "World server is disconnected.");
        }
    }

    // ---- factions -----------------------------------------------------------------------

    /// command_faction_association (gm_commands/faction_association.cpp): `Client::RewardFaction` for
    /// the caller or its player target, a faction hit that also moves the associated factions.
    async fn cmd_faction_association(&mut self, id: u16, sep: &Sep) {
        if sep.argnum < 2 || !sep.is_number(1) || !sep.is_number(2) {
            self.gm_msg(id, "Usage: #factionassociation <factionid> <amount>");
            self.gm_msg(id, "  Defaults to self, unless target is also a client.");
            return;
        }
        let t = self.client_target(id);
        self.reward_faction(t, to_int(&sep.a(1)) as i32, to_int(&sep.a(2)) as i32)
            .await;
    }

    /// ZoneDatabase::GetFactionName(faction_id): empty for an unknown faction
    fn faction_name(&self, faction_id: i32) -> String {
        self.combat_data
            .faction_names
            .get(&faction_id)
            .cloned()
            .unwrap_or_default()
    }

    /// command_faction (gm_commands/faction.cpp): review or reset the faction hits of the targeted
    /// player, or view the primary faction of the targeted NPC. The Reset saylink of a review line is
    /// plain text, and the search text is escaped for the query (upstream pastes it in as typed).
    async fn cmd_faction(&mut self, id: u16, sep: &Sep) {
        const RESET_USAGE: &str = "Usage: #faction reset [Faction ID] - Reset Targeted Player's Faction to Base Faction Value";
        if sep.argnum == 0 {
            self.gm_msg(
                id,
                "Usage: #faction review [Search Criteria | All] - Review Targeted Player's Faction Hits",
            );
            self.gm_msg(id, RESET_USAGE);
            self.gm_msg(
                id,
                "Usage: #faction view - Displays Target NPC's Primary Faction",
            );
            return;
        }
        let filter = sep.a(2).to_lowercase();
        let sub = sep.a(1).to_lowercase();
        let target = self.gm_target(id);
        match sub.as_str() {
            "review" => {
                let Some(Tgt::Client(t)) = target else {
                    self.gm_msg_red(id, "Player Target Required for faction review");
                    return;
                };
                let cid = self.entity.clients.get(&t).map_or(0, |c| c.character_id);
                let (list, values) = (self.db.t("faction_list"), self.db.t("faction_values"));
                let mut sql = format!(
                    "SELECT id, `name`, current_value FROM {list} INNER JOIN {values} ON {list}.id = {values}.faction_id WHERE "
                );
                if filter != "all" {
                    sql += &format!("`name` like '%{}%' and ", eq_db_repos::escape(&filter));
                }
                sql += &format!("char_id = {cid}");
                let rows = self.db.raw_ok(&sql).await.unwrap_or_default();
                if rows.is_empty() {
                    if let Some(c) = self.cl(id) {
                        c.message(YELLOW, "No faction hits found. All are at base level.");
                    }
                    return;
                }
                let cell =
                    |r: &[Option<Vec<u8>>], i: usize| crate::db::cell(r, i).unwrap_or_default();
                for (i, r) in rows.iter().enumerate() {
                    let faction_id = crate::strings::to_unsigned_int(&cell(r, 0));
                    self.gm_msg(
                        id,
                        &format!(
                            "Faction {} | Name: {} ({faction_id}) Value: {} [Reset]",
                            i + 1,
                            cell(r, 1),
                            cell(r, 2)
                        ),
                    );
                }
                let found = match rows.len() {
                    1 => "A Faction was".to_string(),
                    n => format!("{n} Factions were"),
                };
                self.gm_msg(id, &format!("{found} found."));
            }
            "reset" => {
                if filter.is_empty() {
                    self.gm_msg(id, RESET_USAGE);
                    return;
                }
                let Some(Tgt::Client(t)) = target else {
                    self.gm_msg(id, "You must target a PC for this command.");
                    return;
                };
                let calm = |s: &Self, who: u16| {
                    s.entity
                        .clients
                        .get(&who)
                        .is_some_and(|c| !c.combat.feigned && c.vitals.aggro_count == 0)
                };
                if !calm(self, id) && !calm(self, t) {
                    self.gm_msg(
                        id,
                        "You cannot reset factions while you or your target is in combat or feigned.",
                    );
                    return;
                }
                let faction_id = crate::strings::to_unsigned_int(&filter);
                let (cid, who) = self.entity.clients.get(&t).map_or((0, String::new()), |c| {
                    (c.character_id, eq_db_repos::latin1_decode(&c.name))
                });
                // Client::ReloadCharacterFaction: SetCharacterFactionLevel(char, faction, 0, 0)
                let table = self.db.t("faction_values");
                let saved = self
                    .db
                    .raw_ok(&format!(
                        "INSERT INTO `{table}` (`char_id`, `faction_id`, `current_value`, `temp`) VALUES ({cid}, {}, 0, 0) ON DUPLICATE KEY UPDATE `current_value`=0,`temp`=0",
                        faction_id as i32
                    ))
                    .await
                    .is_some();
                let name = self.faction_name(faction_id as i32);
                if saved {
                    if let Some(c) = self.cl(t) {
                        c.combat.factions.insert(faction_id as i32, 0);
                    }
                    self.gm_msg(
                        id,
                        &format!("Faction Reset | {name} ({faction_id}) was reset for {who}."),
                    );
                } else {
                    self.gm_msg(
                        id,
                        &format!(
                            "Faction Reset Failed | {name} ({faction_id}) was unable to be reset for {who}."
                        ),
                    );
                }
            }
            "view" => {
                if let Some(Tgt::Npc(n)) = target {
                    let faction = self.primary_faction_of(n);
                    let d = self.target_desc(id, Tgt::Npc(n), false);
                    let name = self.faction_name(faction);
                    self.gm_msg(
                        id,
                        &format!("{d} has a Primary Faction of {name} ({faction})."),
                    );
                }
            }
            _ => {}
        }
    }

    // ---- animations ---------------------------------------------------------------------

    /// command_doanim (gm_commands/doanim.cpp): the target (or the caller) plays an animation, named by
    /// its number, its dialogue window name or a part of its display name. A speed that is a multiple
    /// of 256 plays at the default speed here (upstream sends the byte 0).
    fn cmd_doanim(&mut self, id: u16, sep: &Sep) {
        if sep.argnum == 0 {
            self.gm_msg(id, "Usage: #doanim [Name|Number] [Speed]");
            return;
        }
        let t = self.any_target(id);
        let display = |a: i64| {
            ANIMATION_NAMES
                .iter()
                .find(|(n, _)| i64::from(*n) == a)
                .map(|(_, s)| *s)
        };
        let (animation_id, name) = if sep.is_number(1) {
            let a = i64::from(to_int(&sep.a(1)) as i32);
            let Some(name) = display(a) else {
                self.gm_msg(
                    id,
                    &format!("Animation ID {a} does not exist or is invalid."),
                );
                return;
            };
            (a, name)
        } else {
            let search = sep.a(1);
            let lower = search.to_lowercase();
            let by_name = crate::dialogue_tables::ANIMATIONS
                .iter()
                .find(|(n, _)| *n == lower)
                .map(|(_, a)| i64::from(*a));
            match by_name {
                Some(a) => (a, display(a).unwrap_or("")),
                None => {
                    let found = ANIMATION_NAMES
                        .iter()
                        .find(|(_, s)| s.to_lowercase().contains(&lower));
                    let Some((a, name)) = found else {
                        self.gm_msg(
                            id,
                            &format!("No Animation could be found matching '{search}'."),
                        );
                        return;
                    };
                    (i64::from(*a), *name)
                }
            }
        };
        let speed = if sep.is_number(2) {
            to_int(&sep.a(2)) as i32
        } else {
            0
        };
        let d = self.target_desc(id, t, true);
        self.gm_msg(
            id,
            &format!(
                "{d} {} now performing the {name} ({animation_id}) animation{}.",
                if t == Tgt::Client(id) { "are" } else { "is" },
                if speed != 0 {
                    format!(" at speed {speed}")
                } else {
                    String::new()
                }
            ),
        );
        self.do_anim_speed(t.id(), animation_id as u8, speed as u8);
    }

    // ---- illusion block -----------------------------------------------------------------

    /// DialogueWindow::ColorMessage, inside a table cell and row (`GetCommandHelpHeader` and the rows of
    /// `SplitCommandHelpText`)
    fn help_row(color: &str, message: &str) -> String {
        let colored = match crate::dialogue_tables::HTML_COLORS
            .iter()
            .find(|(n, _)| *n == color)
        {
            Some((_, hex)) if !message.is_empty() => format!("<c \"{hex}\">{message}</c>"),
            _ => message.to_string(),
        };
        format!("<tr><td>{colored}</td></tr>")
    }

    /// Client::SplitCommandHelpText: every text as table rows, split at a space when it is longer than
    /// `max_length`; the first text takes the secondary color when there is one.
    fn split_help_text(msg: &[String], color: &str, max_length: u16, secondary: &str) -> String {
        let max = i32::from(max_length);
        let mut out = String::new();
        for (i, text) in msg.iter().enumerate() {
            let b = text.as_bytes();
            // the terminating NUL of the C string counts
            let at = |i: i32| b.get(i as usize).copied().unwrap_or(0);
            let sub = |from: i32, len: i32| {
                let from = (from.max(0) as usize).min(b.len());
                let to = (from + len.max(0) as usize).min(b.len());
                String::from_utf8_lossy(&b[from..to]).into_owned()
            };
            let length = b.len() as i32 + 1;
            let mut parts = vec![];
            let mut x = 0;
            while x < length {
                let mut end = length.min(x + length.min(max));
                if length - (x + 1) > max {
                    let mut y = end;
                    while y >= x {
                        if at(y) == b' ' {
                            parts.push(sub(x, y - x));
                            end = y + 1;
                            break;
                        }
                        if y == x {
                            parts.push(sub(x, max));
                            break;
                        }
                        y -= 1;
                    }
                } else {
                    parts.push(sub(x, (length - 1) - x));
                    break;
                }
                x = end;
            }
            let color = if !secondary.is_empty() && i == 0 {
                secondary
            } else {
                color
            };
            for p in &parts {
                out += &Self::help_row(color, p);
            }
        }
        out
    }

    /// Client::SendBotCommandHelpWindow for the parts #illusion_block fills in: the description, the
    /// notes, the example format and two examples (the options and actionables of the bot commands are
    /// not built).
    fn command_help_window(&self, p: &HelpParams) -> String {
        let max = self.rules.i("Command:MaxHelpLineLength") as u16;
        let filler = Self::help_row(
            "dark_grey",
            "--------------------------------------------------------------------",
        );
        let mut text = String::new();
        if !p.description.is_empty() {
            text += &Self::help_row("indian_red", "[Description]");
            text += &Self::split_help_text(&p.description, "light_grey", max, "");
        }
        if !p.notes.is_empty() {
            text += "<br><br>";
            text += &Self::help_row("indian_red", "[Notes]");
            text += &Self::split_help_text(&p.notes, "dark_orange", max, "");
        }
        if !p.example_format.is_empty() {
            text += &filler;
            text += &Self::help_row("indian_red", "[Examples]");
            text += &Self::split_help_text(&p.example_format, "goldenrod", max, "");
        }
        if !p.examples_one.is_empty() {
            text += "<br><br>";
            text += &Self::split_help_text(&p.examples_one, "goldenrod", max, "slate_blue");
        }
        if !p.examples_two.is_empty() {
            text += &Self::split_help_text(&p.examples_two, "goldenrod", max, "slate_blue");
        }
        format!("<table>{text}</table>")
    }

    /// command_illusion_block (gm_commands/illusion_block.cpp): whether the caller blocks the illusions
    /// of spells cast by players. Without an argument, or with "help", a help window opens (its text is
    /// wrapped in a table twice, as upstream does).
    fn cmd_illusion_block(&mut self, id: u16, sep: &Sep) {
        let command = sep.a(0);
        let arg = sep.a(1);
        if sep.argnum == 0 || arg.eq_ignore_ascii_case("help") {
            let p = HelpParams {
                description: vec![
                    "Toggles whether or not you will block the illusion effects of spells cast by players or bots."
                        .into(),
                ],
                notes: vec![
                    "- This will still allow other portions of a spell to land on you.".into(),
                    "- Spells cast by NPCs will ignore this setting and land as normal.".into(),
                ],
                example_format: vec![format!("{command} [value]")],
                examples_one: vec!["To enable illusion block:".into(), format!("{command} 1")],
                examples_two: vec!["To disable illusion block:".into(), format!("{command} 0")],
            };
            let text = format!("<table>{}</table>", self.command_help_window(&p));
            self.send_popup(id, &command, &text);
            return;
        }
        let Some(c) = self.cl(id) else { return };
        if sep.is_number(1) {
            // atoi
            let status = to_int(&arg);
            if (0..=1).contains(&status) {
                c.illusion_block = status != 0;
                c.message(
                    GREEN,
                    &format!(
                        "Your Illusion Block has been {}.",
                        if status != 0 { "enabled" } else { "disabled" }
                    ),
                );
            } else {
                c.message(YELLOW, "You must enter 0 for disabled or 1 for enabled.");
            }
        } else if arg.eq_ignore_ascii_case("current") {
            let state = if c.illusion_block {
                "blocking"
            } else {
                "allowing"
            };
            c.message(GREEN, &format!("You're currently {state} illusions."));
        } else {
            c.message(
                YELLOW,
                &format!("Incorrect argument, use {command} help for a list of options."),
            );
        }
    }

    // ---- zone flags ---------------------------------------------------------------------

    /// The zone a #flagedit argument names (an id or a short name), with its long name. None for
    /// zone 0 and for a zone whose short name is unknown (or holds "unknown", as upstream tests it).
    fn flagedit_zone(&self, sep: &Sep) -> Option<(u32, String)> {
        let zone_id = if sep.is_number(2) {
            crate::strings::to_unsigned_int(&sep.a(2))
        } else {
            self.store.zone_id(&sep.a(2))
        };
        let short = self
            .store
            .zone_name(zone_id)
            .unwrap_or("UNKNOWN")
            .to_lowercase();
        if zone_id == 0 || short.contains("unknown") {
            return None;
        }
        let long = self.store.zone_long_name(zone_id).unwrap_or_default();
        Some((zone_id, long.to_string()))
    }

    /// command_flagedit (gm_commands/flagedit.cpp): the flag a zone asks for (lock, unlock, list) and
    /// the zone flags of the caller or its player target (give, take). An unknown zone is answered with
    /// nothing, as upstream. The #flags saylink of the usage text is plain text.
    async fn cmd_flagedit(&mut self, id: u16, sep: &Sep) {
        const LOCK_USAGE: &str = "Usage: #flagedit lock [Zone ID|Zone Short Name] [Flag Name] - Set the specified flag name on the zone, locking the zone";
        let sub = sep.a(1).to_ascii_lowercase();
        if sep.argnum == 0 || !["give", "list", "lock", "take", "unlock"].contains(&sub.as_str()) {
            for line in [
                LOCK_USAGE,
                "Usage: #flagedit unlock [Zone ID|Zone Short Name] - Removes the flag requirement from the specified zone",
                "Usage: #flagedit list - List all zones which require a flag, and their flag's name",
                "Usage: #flagedit give [Zone ID|Zone Short Name] - Give your target the zone flag for the specified zone.",
                "Usage: #flagedit take [Zone ID|Zone Short Name] - Take the zone flag for the specified zone away from your target",
                "Note: Use #flags to view the flags a player has.",
            ] {
                self.gm_msg(id, line);
            }
            return;
        }
        if sub == "list" {
            let sql = format!(
                "SELECT long_name, zoneidnumber, version, flag_needed FROM {} WHERE flag_needed != '' ORDER BY long_name ASC",
                self.db.t("zone")
            );
            let Some(rows) = self.db.raw_ok(&sql).await else {
                return;
            };
            let mut text = String::from("<table><tr><td>Zone</td><td>Flag Required</td></tr>");
            for r in &rows {
                let cell = |i: usize| crate::db::cell(r, i).unwrap_or_default();
                let version = cell(2);
                text += &format!(
                    "<tr><td>{} ({}){}</td><td>{}</td></tr>",
                    cell(0),
                    cell(1),
                    if to_int(&version) != 0 {
                        format!("[Version {version}]")
                    } else {
                        String::new()
                    },
                    cell(3)
                );
            }
            text += "</table>";
            self.send_popup(id, "Zone Flags", &text);
            return;
        }
        let Some((zone_id, long)) = self.flagedit_zone(sep) else {
            return;
        };
        let version = self.zone.as_ref().map_or(0, |z| z.instance_version);
        match sub.as_str() {
            "give" | "take" => {
                let give = sub == "give";
                let t = self.client_target(id);
                // Client::SetZoneFlag / ClearZoneFlag
                self.quest_do(crate::quest::HostAction::ZoneFlag {
                    client: u32::from(t),
                    zone: zone_id,
                    set: give,
                })
                .await;
                let d = self.target_desc(id, Tgt::Client(t), true);
                let has = if t == id { "have" } else { "has" };
                self.gm_msg(
                    id,
                    &if give {
                        format!("{d} now {has} the flag for {long} ({zone_id}).")
                    } else {
                        format!("{d} no longer {has} the flag for {long} ({zone_id}).")
                    },
                );
            }
            "lock" | "unlock" => {
                let lock = sub == "lock";
                if lock && sep.argnum < 3 {
                    self.gm_msg(id, LOCK_USAGE);
                    return;
                }
                // the answer shows the escaped name, as upstream
                let flag = if lock {
                    eq_db_repos::escape(&sep.plus(3))
                } else {
                    String::new()
                };
                let sql = format!(
                    "UPDATE {} SET flag_needed = '{flag}' WHERE zoneidnumber = {zone_id} AND version = {version}",
                    self.db.t("zone")
                );
                if self.db.raw_ok(&sql).await.is_none() {
                    self.gm_msg(
                        id,
                        &format!("Error updating zone flag for {long} ({zone_id})."),
                    );
                    return;
                }
                self.gm_msg(
                    id,
                    &if lock {
                        format!("{long} ({zone_id}) now requires a flag, named {flag}.")
                    } else {
                        format!("{long} ({zone_id}) no longer requires a flag.")
                    },
                );
            }
            _ => {}
        }
    }

    // ---- positions ----------------------------------------------------------------------

    /// command_nudge (gm_commands/nudge.cpp): moves the target by `x=`, `y=`, `z=` and `h=` offsets
    /// (`Mob::GMMove`). Only a client or an NPC counts as a target here; the saylink of the usage note
    /// is plain text.
    fn cmd_nudge(&mut self, id: u16, sep: &Sep) {
        if sep.argnum == 0 {
            self.gm_msg(id, "Usage: #nudge [x=float] [y=float] [z=float] [h=float]");
            self.gm_msg(
                id,
                "Note: Partial or mixed arguments allowed, example #nudge x=5.0.",
            );
            return;
        }
        let Some(t) = self.gm_target(id) else {
            self.gm_msg(id, "You must have a target to use this command.");
            return;
        };
        let (moving, at) = match t {
            Tgt::Client(i) => self
                .entity
                .clients
                .get(&i)
                .map_or((false, [0.0; 4]), |c| (c.moving, c.position)),
            Tgt::Npc(i) => self
                .entity
                .npcs
                .get(&i)
                .map_or((false, [0.0; 4]), |n| (n.moving, n.position)),
        };
        if moving {
            self.gm_msg(id, "This command requires a stationary target.");
            return;
        }
        let mut off = [0.0f32; 4];
        for index in 1..=4 {
            // Seperator(arg, '='): the name and its value
            let arg = sep.a(index);
            let mut parts = arg.split('=').filter(|p| !p.is_empty());
            let (Some(name), Some(value)) = (parts.next(), parts.next()) else {
                continue;
            };
            let slot = match name.as_bytes()[0] {
                b'x' => 0,
                b'y' => 1,
                b'z' => 2,
                b'h' => 3,
                _ => continue,
            };
            off[slot] = crate::gmcmd::to_float(value);
        }
        let to = [
            at[0] + off[0],
            at[1] + off[1],
            at[2] + off[2],
            at[3] + off[3],
        ];
        match t {
            Tgt::Npc(i) => self.gm_move_npc(i, to),
            Tgt::Client(i) => {
                // Mob::GMMove: the place, and a position update without movement to every client
                use crate::client::{float_to_eq12, float_to_eq19};
                if let Some(c) = self.cl(i) {
                    c.position = to;
                }
                let mut u: crate::structs::emu::PlayerPositionUpdateServer_Struct =
                    crate::pod::zeroed();
                u.spawn_id = i;
                u.set_x_pos(float_to_eq19(to[0]));
                u.set_y_pos(float_to_eq19(to[1]));
                u.set_z_pos(float_to_eq19(to[2]));
                u.set_heading(float_to_eq12(to[3]));
                self.entity
                    .queue_clients(None, false, OP_ClientUpdate, crate::pod::bytes(&u));
            }
        }
        let d = self.target_desc(id, t, false);
        self.gm_msg(
            id,
            &format!(
                "Nudging {d} to {:.2}, {:.2}, {:.2}, {:.2} with offsets of {:.2}, {:.2}, {:.2}, {:.2}.",
                to[0], to[1], to[2], to[3], off[0], off[1], off[2], off[3]
            ),
        );
    }

    // ---- corpses ------------------------------------------------------------------------

    /// Mob::GetFixedZ(destination, 5) of a corpse: the ground under `dest` plus the corpse's Z offset
    /// (`dest`'s own Z without a map, or when the corpse lies in water).
    fn corpse_fixed_z(&self, corpse: u16, dest: [f32; 4]) -> f32 {
        let (Some(c), Some(z)) = (self.entity.corpses.get(&corpse), self.zone.as_ref()) else {
            return dest[2];
        };
        let Some(map) = z.spawns.map.as_ref() else {
            return dest[2];
        };
        let at = eq_map::Vec3::new(c.position[0], c.position[1], c.position[2]);
        if z.spawns.water.as_ref().is_some_and(|w| w.in_liquid(&at)) {
            return dest[2];
        }
        // Mob::GetZOffset
        let s = &c.spawn.spawn;
        let (size, race, gender) = (s.size, s.race, s.gender);
        let size = if size > 0.0 {
            size
        } else {
            crate::npc::race_gender_default_height(race as i32, i32::from(gender))
        };
        let offset =
            (0.2 * f64::from(size) * f64::from(crate::npc::z_offset_factor(race as u16))) as f32;
        let mut d = eq_map::Vec3::new(dest[0], dest[1], dest[2] + (-offset / 2.0) + 5.0);
        let mut new_z = map.find_best_z(&mut d, None);
        if new_z != eq_map::BEST_Z_INVALID {
            new_z += offset;
            if new_z < -2000.0 {
                new_z = c.position[2];
            }
        }
        new_z
    }

    /// command_corpsefix (gm_commands/corpsefix.cpp), EntityList::CorpseFix: every NPC corpse within
    /// 100 units is put on the ground found under the caller (upstream looks the Z up at the caller's
    /// place, not the corpse's) and turned to the caller's heading.
    fn cmd_corpsefix(&mut self, id: u16) {
        let Some(me) = self.entity.clients.get(&id).map(|c| c.position) else {
            return;
        };
        let mut near: Vec<u16> = self
            .entity
            .corpses
            .iter()
            .filter(|(_, c)| {
                let (dx, dy) = (c.position[0] - me[0], c.position[1] - me[1]);
                !c.is_player() && (dx * dx + dy * dy).sqrt() < 100.0
            })
            .map(|(i, _)| *i)
            .collect();
        near.sort_unstable();
        for &corpse in &near {
            let z = self.corpse_fixed_z(corpse, me);
            let Some(c) = self.entity.corpses.get_mut(&corpse) else {
                continue;
            };
            let name = crate::chat::clean_mob_name(&crate::pod::cstr(&c.spawn.spawn.name));
            let (x, y) = (c.position[0], c.position[1]);
            c.position[3] = me[3];
            self.gm_msg(
                id,
                &format!("Attempting to fix {}.", eq_db_repos::latin1_decode(&name)),
            );
            self.gm_move_corpse(corpse, [x, y, z]);
        }
        if near.is_empty() {
            self.gm_msg(id, "There were no nearby NPC corpses to fix.");
            return;
        }
        self.gm_msg(
            id,
            &format!(
                "Fixed {} nearby NPC corpse{}.",
                near.len(),
                if near.len() != 1 { "s" } else { "" }
            ),
        );
    }

    /// command_summonburiedplayercorpse (gm_commands/summonburiedplayercorpse.cpp): the oldest buried
    /// corpse of the caller (or of a GM's player target) comes to the character.
    async fn cmd_summonburiedplayercorpse(&mut self, id: u16) {
        let t = self.gm_client_target(id);
        let Some((char_id, pos)) = self
            .entity
            .clients
            .get(&t)
            .map(|c| (c.character_id, c.position))
        else {
            return;
        };
        if !self.quest_summon_buried_corpse(char_id, pos).await {
            let d = self.target_desc(id, Tgt::Client(t), true);
            self.gm_msg(
                id,
                &format!(
                    "{d} {} not have any buried corpses.",
                    if t == id { "do" } else { "does" }
                ),
            );
        }
    }

    // ---- instances ----------------------------------------------------------------------

    /// command_zone_instance (gm_commands/zone_instance.cpp): the caller joins the instance and zones
    /// to it, to the given place or the safe point.
    async fn cmd_zone_instance(&mut self, id: u16, sep: &Sep) {
        if sep.argnum == 0 || !sep.is_number(1) {
            self.gm_msg(id, "Usage: #zoneinstance [Instance ID] [X] [Y] [Z]");
            return;
        }
        let instance_id = crate::strings::to_unsigned_int(&sep.a(1));
        if instance_id == 0 {
            self.gm_msg(id, "You must enter a valid Instance ID.");
            return;
        }
        // the database functions take a uint16
        let instance = instance_id as u16;
        if !self.db.check_instance_exists(instance).await {
            self.gm_msg(id, &format!("Instance ID {instance_id} does not exist."));
            return;
        }
        let zone_id = self.db.get_instance_zone_id(instance).await;
        if zone_id == 0 {
            self.gm_msg(
                id,
                &format!("Instance ID {instance_id} not found or zone is set to null."),
            );
            return;
        }
        let char_id = self.entity.clients.get(&id).map_or(0, |c| c.character_id);
        if !self.db.check_instance_by_char_id(instance, char_id).await {
            self.db.add_client_to_instance(instance, char_id).await;
        }
        if !self
            .db
            .verify_instance_alive(instance, char_id, &self.rules)
            .await
        {
            self.gm_msg(id, &format!("Instance ID {instance_id} expired."));
            return;
        }
        let coordinate = |i: usize| {
            if sep.is_number(i) {
                crate::gmcmd::to_float(&sep.a(i))
            } else {
                0.0
            }
        };
        let to = [coordinate(2), coordinate(3), coordinate(4), 0.0];
        let mode = if sep.is_number(2) {
            ZoneMode::ZoneSolicited
        } else {
            ZoneMode::ZoneToSafeCoords
        };
        self.zone_pc(id, zone_id, instance_id, to, 0, mode);
    }

    /// command_gmzone (gm_commands/gmzone.cpp): zones the caller to a private instance of a zone,
    /// made on first use and remembered in a data bucket. Upstream means the instance identifier to
    /// default to "gmzone" but tests a pointer that is never null, so a missing identifier is the
    /// empty text; that is kept. An unknown zone gets both of its answers, as upstream.
    async fn cmd_gmzone(&mut self, id: u16, sep: &Sep) {
        if sep.argnum == 0 {
            self.gm_msg(
                id,
                "Usage: #gmzone [Zone ID|Zone Short Name] [Version] [Instance Identifier]",
            );
            return;
        }
        let short = if sep.is_number(1) {
            self.store
                .zone_name(crate::strings::to_unsigned_int(&sep.a(1)))
                .unwrap_or("UNKNOWN")
                .to_lowercase()
        } else {
            sep.a(1).to_lowercase()
        };
        if short.contains("unknown") {
            self.gm_msg(id, &format!("Zone {short} could not be found."));
        }
        let zone_id = self.store.zone_id(&short);
        if zone_id == 0 {
            self.gm_msg(id, &format!("Zone ID {zone_id} could not be found."));
            return;
        }
        let long = self
            .store
            .zone_long_name(zone_id)
            .unwrap_or_default()
            .to_string();
        let version = if sep.is_number(2) {
            crate::strings::to_unsigned_int(&sep.a(2))
        } else {
            0
        };
        let key = format!("{short}-{}-{version}-instance", sep.a(3));
        let scope = eq_quest_lua::BucketScope::default();
        let existing = crate::data_bucket::bucket_get(&self.db, &scope, &key).await;
        let mut instance_id = 0u16;
        if !existing.is_empty() {
            instance_id = to_int(&existing) as u16;
            self.gm_msg(
                id,
                &format!(
                    "You already have an Instance ID of {instance_id} for Version {version} of {long} ({short})."
                ),
            );
        }
        if instance_id == 0 {
            let Some(unused) = self.db.get_unused_instance_id(&self.rules).await else {
                self.gm_msg(id, "Failed to find an unused Instance ID.");
                return;
            };
            instance_id = unused;
            if !self
                .db
                .create_instance(instance_id, zone_id, version, 100_000_000)
                .await
            {
                self.gm_msg(id, "Failed to create an Instance.");
                return;
            }
            self.gm_msg(
                id,
                &format!(
                    "New GM Instance ID {instance_id} for Version {version} of {long} ({short}) was created."
                ),
            );
            crate::data_bucket::bucket_set(&self.db, &scope, &key, &instance_id.to_string(), "")
                .await;
        }
        if instance_id == 0 {
            return;
        }
        let safe = self
            .store
            .zone_with_fallback(&self.rules, zone_id, version as i32)
            .map(|z| [z.safe_x, z.safe_y, z.safe_z, z.safe_heading]);
        let Some(safe) = safe else {
            self.gm_msg(
                id,
                &format!(
                    "Failed to find the safe coordinates for Version {version} of {long} ({short})."
                ),
            );
            return;
        };
        self.gm_msg(
            id,
            &format!(
                "Zoning to GM Instance ID {instance_id} for Version {version} of {long} ({short})."
            ),
        );
        // Client::AssignToInstance
        let char_id = self.entity.clients.get(&id).map_or(0, |c| c.character_id);
        self.db.add_client_to_instance(instance_id, char_id).await;
        self.zone_pc(
            id,
            zone_id,
            u32::from(instance_id),
            safe,
            1,
            ZoneMode::ZoneSolicited,
        );
    }

    // ---- casting ------------------------------------------------------------------------

    /// Mob::InterruptSpell(message, color) of a client with no spell named: the cast under way ends
    /// with `message` for the caster and its "other" form for those near (the colour is not used
    /// upstream either). A bard whose song is pulsing only loses the song, without a packet.
    fn client_interrupt_spell(&mut self, id: u16, message: u16) {
        let Some(c) = self.cl(id) else { return };
        // ZeroCastingVars, and ZeroBardPulseVars for the pulsing song
        let cast = c.casting.active.take();
        let song = c.casting.song.take();
        if let Some(rank) = cast.as_ref().map(|a| a.aa_rank).filter(|r| *r != 0) {
            self.aa_cast_failed(id, rank);
        }
        if song.is_some() {
            return;
        }
        let Some(cast) = cast else { return };
        let message = match message {
            0 if crate::bard::is_bard_song(&cast.spell) => SONG_ENDS_ABRUPTLY,
            0 => INTERRUPT_SPELL,
            m => u32::from(m),
        };
        let Some(c) = self.cl(id) else { return };
        let mut packet = u32::from(id).to_le_bytes().to_vec();
        if message != SONG_ENDS {
            // InterruptCast_Struct {spawnid, messageid}, then Client::SendSpellBarEnable
            let mut own = packet.clone();
            own.extend(message.to_le_bytes());
            c.queue(OP_InterruptCast, own);
            self.send_spell_mana(id, cast.spell.id, -1, false);
        }
        let other: u32 = match message {
            SONG_ENDS => 12688,
            SONG_ENDS_ABRUPTLY => 12689,
            MISS_NOTE => 1219,
            SPELL_FIZZLE => 1218,
            _ => 12478,
        };
        let name = self
            .entity
            .clients
            .get(&id)
            .map_or_else(Vec::new, |c| c.name.clone());
        packet.extend(other.to_le_bytes());
        packet.extend_from_slice(&name);
        packet.push(0);
        self.entity.queue_close_clients(
            id,
            true,
            self.rules.i("Range:SongMessages") as f32,
            OP_InterruptCast,
            &packet,
        );
    }

    /// command_interrupt (gm_commands/interrupt.cpp): the caller's cast is interrupted, with the
    /// message id (and a colour upstream reads and never uses) the arguments give.
    fn cmd_interrupt(&mut self, id: u16, sep: &Sep) {
        let mut message: u16 = 0x01b7;
        if sep.argnum >= 1 && sep.is_number(1) {
            message = crate::strings::to_unsigned_int(&sep.a(1)) as u16;
        }
        self.client_interrupt_spell(id, message);
    }

    // ---- groups -------------------------------------------------------------------------

    /// ZoneDatabase::RefreshGroupFromDB: the client is sent its group again as the database has it
    /// (the leader and the leader's abilities, the other members), then the roles, the marks and
    /// the role targets. Upstream copies a sixth name past the five the packet holds; here the list
    /// stops at five.
    async fn refresh_group_from_db(&mut self, id: u16, gid: u32) {
        use eq_rof2::structs::emu::{GroupLeadershipAA_Struct, GroupUpdate2_Struct};

        use crate::group_roles::Role;
        let Some(name) = self.entity.clients.get(&id).map(|c| c.name.clone()) else {
            return;
        };
        let mut gu: GroupUpdate2_Struct = crate::pod::zeroed();
        gu.action = crate::groups::GROUP_ACT_UPDATE;
        crate::pod::strcpy(&mut gu.yourname, &name);
        // GetGroupLeadershipInfo
        match crate::groups::db_get_leader_row(&self.db, gid).await {
            Some(row) => {
                crate::pod::strcpy(&mut gu.leadersname, row.leadername.as_bytes());
                gu.leader_aas = GroupLeadershipAA_Struct {
                    ranks: crate::leadership::decode_group_aas(&row.leadershipaa),
                };
            }
            None => crate::pod::strcpy(&mut gu.leadersname, b"UNKNOWN"),
        }
        gu.NPCMarkerID = self.group_roles(gid).map_or(0, |r| u32::from(r.marker_id));
        let rows = self
            .db
            .raw(&format!(
                "SELECT name FROM {} WHERE group_id = {gid}",
                self.db.t("group_id")
            ))
            .await;
        let me = eq_db_repos::latin1_decode(&name);
        let others = rows
            .iter()
            .filter_map(|r| crate::db::cell(r, 0))
            .filter(|n| *n != me);
        for (slot, member) in gu.membername.iter_mut().zip(others) {
            crate::pod::strcpy(slot, member.as_bytes());
        }
        if let Some(c) = self.cl(id) {
            c.queue(OP_GroupUpdate, crate::pod::to_vec(&gu));
        }
        self.notify_role(gid, id, Role::Tank, 1);
        self.notify_role(gid, id, Role::Puller, 1);
        self.notify_role(gid, id, Role::Assist, 1);
        self.notify_mark_npc(gid, id);
        self.notify_assist_target(gid, id);
        self.notify_role_target(gid, id, Role::Tank);
        self.notify_role_target(gid, id, Role::Puller);
        self.group_send_marked_to_member(gid, id, false);
    }

    /// command_refreshgroup (gm_commands/refreshgroup.cpp): sends the caller or its player target
    /// its group again, from the database.
    async fn cmd_refreshgroup(&mut self, id: u16) {
        let t = self.client_target(id);
        let Some(gid) = self.group_id_of_client(t) else {
            let d = self.target_desc(id, Tgt::Client(t), true);
            self.gm_msg(
                id,
                &format!("{d} {} not in a group.", if t == id { "are" } else { "is" }),
            );
            return;
        };
        self.refresh_group_from_db(t, gid).await;
        let d = self.target_desc(id, Tgt::Client(t), false);
        self.gm_msg(id, &format!("Group has been refreshed for {d}."));
        if t != id {
            let me = self
                .entity
                .clients
                .get(&id)
                .map_or_else(String::new, |c| eq_db_repos::latin1_decode(&c.name));
            self.gm_msg(t, &format!("Your group has been refreshed by {me}."));
        }
    }
}

/// INTERRUPT_SPELL, SONG_ENDS_ABRUPTLY, SONG_ENDS, MISS_NOTE and SPELL_FIZZLE (string_ids.h)
const INTERRUPT_SPELL: u32 = 439;
const SONG_ENDS_ABRUPTLY: u32 = 12686;
const SONG_ENDS: u32 = 12687;
const MISS_NOTE: u32 = 180;
const SPELL_FIZZLE: u32 = 173;

/// `BotCommandHelpParams`, the parts a GM command fills in
struct HelpParams {
    description: Vec<String>,
    notes: Vec<String>,
    example_format: Vec<String>,
    examples_one: Vec<String>,
    examples_two: Vec<String>,
}

/// Chat::Green
const GREEN: u32 = 2;

/// `animation_names_map` (zone/dialogue_window.h): the display names of the animations, by number. The
/// map keeps the first of two entries with one number (4 is "2H Blunt").
const ANIMATION_NAMES: &[(i32, &str)] = &[
    (1, "Kick"),
    (2, "1H Piercing"),
    (3, "2H Slashing"),
    (4, "2H Blunt"),
    (5, "Throw"),
    (6, "Off Hand"),
    (7, "Bash"),
    (8, "Main Hand"),
    (9, "Bow"),
    (10, "Swim"),
    (11, "Round Kick"),
    (12, "Get Hit"),
    (13, "Get Hit"),
    (14, "Falling"),
    (15, "Drowning"),
    (16, "Death"),
    (17, "Stand By"),
    (18, "Stand By"),
    (19, "Lunge"),
    (20, "Jump"),
    (21, "Falling"),
    (22, "Crouched Walk"),
    (23, "Ladder Climb"),
    (24, "Crouch"),
    (25, "Swim"),
    (26, "Idle"),
    (27, "Cheer"),
    (28, "Disgusted"),
    (29, "Wave"),
    (30, "Rude"),
    (31, "Yawn"),
    (33, "Move To Side"),
    (35, "Ice Slide"),
    (36, "Kneel"),
    (37, "Swim"),
    (38, "Sit"),
    (42, "Cast"),
    (43, "Cast"),
    (44, "Cast"),
    (45, "Flying Kick"),
    (46, "Tiger Claw"),
    (47, "Eagle Strike"),
    (48, "Nod Yes"),
    (49, "Shake No"),
    (50, "Plead"),
    (51, "Clap"),
    (52, "Blush"),
    (54, "Chuckle"),
    (57, "Head Tilt"),
    (58, "Dance"),
    (59, "Disagree"),
    (60, "Glare"),
    (61, "Peer"),
    (62, "Kneel"),
    (63, "Laugh"),
    (64, "Point"),
    (65, "Shrug"),
    (66, "Hand Raise"),
    (67, "Salute"),
    (68, "Shiver"),
    (69, "Tap Foot"),
    (70, "Bow To"),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::client::{Client, ClientState, ConnState};
    use crate::item_data::{DbItems, ItemData};
    use crate::item_instance::ItemInstance;
    use crate::npc::Npc;
    use crate::npc_types::NpcType;
    use crate::servertalk::LinkEvent;

    type Wire = tokio::sync::mpsc::UnboundedReceiver<Vec<u8>>;

    /// A server in a zone with a status 255 GM client ("Admin") and a player ("Other").
    fn gm() -> (Server, u16, u16) {
        crate::timer::set_for_test(0);
        let (mut s, _) = crate::itest::server(
            0,
            crate::itest::dead_db(),
            vec![crate::itest::test_zone_row()],
        );
        s.zone = Some(crate::zone::Zone::new(
            &s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0,
        ));
        let mk = |s: &mut Server, name: &[u8], admin: i16| {
            let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
            c.client_state = ClientState::Connected;
            c.conn_state = ConnState::ClientConnectFinished;
            c.name = name.to_vec();
            c.admin = admin;
            c.class_ = 1;
            c.level = 30;
            c.items.loaded = true;
            s.entity.add_client(c)
        };
        let a = mk(&mut s, b"Admin", 255);
        let b = mk(&mut s, b"Other", 0);
        (s, a, b)
    }

    /// The text of the OP_SpecialMesg lines the client got (the other packets are dropped).
    fn said(s: &mut Server, id: u16) -> Vec<String> {
        let c = s.entity.clients.get_mut(&id).unwrap();
        c.outbox
            .drain(..)
            .filter(|(op, _)| *op == OP_SpecialMesg)
            .map(|(_, d)| {
                let text = &d[d.len().min(24)..];
                String::from_utf8_lossy(text.split(|&b| b == 0).next().unwrap_or_default())
                    .into_owned()
            })
            .collect()
    }

    async fn run(s: &mut Server, id: u16, line: &str) -> Vec<String> {
        s.command_dispatch(id, line.as_bytes(), false).await;
        said(s, id)
    }

    fn target(s: &mut Server, id: u16, t: u16) {
        s.entity.clients.get_mut(&id).unwrap().combat.target = Some(t);
    }

    fn count(s: &Server, id: u16, op: eq_rof2::EmuOp) -> usize {
        s.entity.clients[&id]
            .outbox
            .iter()
            .filter(|(o, _)| *o == op)
            .count()
    }

    /// The world link of the server: what the zone sends comes out of the receiver.
    fn world(s: &mut Server) -> Wire {
        let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
        s.world.on_event(&LinkEvent::Connected(tx));
        rx
    }

    fn sent(rx: &mut Wire) -> Vec<(u16, Vec<u8>)> {
        let mut out = vec![];
        while let Ok(f) = rx.try_recv() {
            if let Some((op, d)) = eq_servertalk::parse_message(&f[5..]) {
                out.push((op, d.to_vec()));
            }
        }
        out
    }

    fn npc(s: &mut Server, name: &str) -> u16 {
        let t = std::sync::Arc::new(NpcType {
            name: name.into(),
            level: 5,
            max_hp: 50,
            current_hp: 50,
            ..Default::default()
        });
        s.add_npc(Npc::new(t, 0, [1.0, 0.0, 0.0, 0.0], None))
    }

    /// A discipline of the warrior (class 1) at `level`.
    fn discipline(s: &mut Server, id: u16, name: &str, level: u8) {
        use eq_db_repos::tables::spells_new::SpellsNew;
        let mut sp = crate::spell_data::SpellData::from_row(SpellsNew::default(), id);
        sp.name = name.into();
        sp.formula.valid = true;
        sp.formula.classes = [255; 16];
        sp.formula.classes[0] = level;
        sp.formula.effect_id = [254; 12];
        sp.formula.endurance_cost = 50;
        s.spells.insert_for_test(sp);
        s.spells.records = s.spells.records.max(u32::from(id) + 1);
    }

    #[tokio::test]
    async fn acceptrules_and_serverrules() {
        let (mut s, a, _) = gm();
        // no account row can be read: the flag counts as not set
        assert_eq!(
            run(&mut s, a, "#acceptrules").await,
            ["It is recorded you have agreed to the rules."]
        );
        // no rules at all: nothing is said
        assert_eq!(run(&mut s, a, "#serverrules").await, Vec::<String>::new());
        // the `Rules` variable, then the rule that goes before it
        s.vars.insert("rules".into(), "Be kind".into());
        assert_eq!(run(&mut s, a, "#serverrules").await, ["1. Be kind"]);
        s.rules.set("World:Rules", "No cheating|No begging|");
        assert_eq!(
            run(&mut s, a, "#serverrules").await,
            ["1. No cheating", "2. No begging", "3. "]
        );
    }

    #[tokio::test]
    async fn acceptrules_lets_the_character_stand() {
        let (mut s, a, b) = gm();
        s.command_dispatch(a, b"#acceptrules", false).await;
        // SendAppearancePacket(Animation, Standing) to the whole zone
        for id in [a, b] {
            let p = s.entity.clients[&id]
                .outbox
                .iter()
                .find(|(o, _)| *o == OP_SpawnAppearance)
                .map(|(_, d)| d.clone())
                .expect("an appearance packet");
            assert_eq!(p[..2], a.to_le_bytes());
            assert_eq!(p[2..4], 14u16.to_le_bytes());
            assert_eq!(p[4..8], 100u32.to_le_bytes());
        }
    }

    #[tokio::test]
    async fn disciplines_are_trained_and_untrained() {
        let (mut s, a, b) = gm();
        discipline(&mut s, 10, "Test Disc", 5);
        discipline(&mut s, 11, "High Disc", 60);
        assert_eq!(
            run(&mut s, a, "#traindisc").await,
            ["Usage: #traindisc [Max Level] [Min Level]"]
        );
        assert_eq!(
            run(&mut s, a, "#traindisc 0").await,
            ["Level must be greater than or equal to 1."]
        );
        assert_eq!(
            run(&mut s, a, "#traindisc 5 6").await,
            ["Minimum Level must be less than or equal to Maximum Level."]
        );
        // level 4 and below: nothing to learn, nothing said
        assert_eq!(run(&mut s, a, "#traindisc 4").await, Vec::<String>::new());
        s.command_dispatch(a, b"#traindisc 10", false).await;
        assert_eq!(count(&s, a, OP_DisciplineUpdate), 1);
        assert_eq!(said(&mut s, a), ["You have learned a new discipline!"]);
        let d = s.entity.clients[&a].pp.disciplines.values;
        assert_eq!((d[0], d[1]), (10, 0));
        // the GM flag makes the player target the one who learns
        s.cl(a).unwrap().pp.gm = 1;
        target(&mut s, a, b);
        assert_eq!(
            run(&mut s, a, "#traindisc 60").await,
            [format!("2 New disciplines learned for Other ({b}).")]
        );
        assert_eq!(said(&mut s, b), ["You have learned 2 new disciplines!"]);
        assert_eq!(
            run(&mut s, a, "#traindisc 60").await,
            [format!("No new disciplines learned for Other ({b}).")]
        );
        // untraindisc: usage, an unknown spell, a learned and a missing discipline
        assert_eq!(
            run(&mut s, a, "#untraindisc").await,
            [
                "Usage: #untraindisc [Spell ID] - Untrain your or your target's discipline by Spell ID"
            ]
        );
        assert_eq!(
            run(&mut s, a, "#untraindisc 9999").await,
            ["Spell ID 9999 could not be found."]
        );
        assert_eq!(
            run(&mut s, a, "#untraindisc 11").await,
            [format!("Untraining High Disc (11) for Other ({b}).")]
        );
        assert_eq!(
            run(&mut s, a, "#untraindisc 11").await,
            [format!("Other ({b}) does not have High Disc (11) trained.")]
        );
        let d = s.entity.clients[&b].pp.disciplines.values;
        assert_eq!((d[0], d[1]), (10, 0));
        s.cl(a).unwrap().combat.target = None;
        assert_eq!(
            run(&mut s, a, "#untraindisc 11").await,
            ["yourself do not have High Disc (11) trained."]
        );
        // untraindiscs: the list is sent once per forgotten discipline
        s.cl(a).unwrap().outbox.clear();
        s.command_dispatch(a, b"#untraindiscs", false).await;
        assert_eq!(count(&s, a, OP_DisciplineUpdate), 1);
        assert_eq!(said(&mut s, a), ["All disciplines removed."]);
        let d = s.entity.clients[&a].pp.disciplines.values;
        assert_eq!(d[0], 0);
    }

    #[tokio::test]
    async fn discipline_timers_are_reset() {
        let (mut s, a, b) = gm();
        assert_eq!(
            run(&mut s, a, "#resetdisc_timer").await,
            [
                "Usage: #resetdisc_timer all - Reset all Discipline timers",
                "Usage: #resetdisc_timer [Timer ID] - Reset Discipline timer by ID"
            ]
        );
        let now = crate::unix_now() as u32;
        target(&mut s, a, b);
        s.cl(b).unwrap().ptimers.start(14 + 3, 600, now);
        s.cl(b).unwrap().ptimers.start(14 + 4, 600, now);
        assert_eq!(
            run(&mut s, a, "#resetdisc_timer 3").await,
            [format!("Reset Discipline timer 3 for Other ({b}).")]
        );
        let c = &s.entity.clients[&b];
        assert!(!c.ptimers.enabled(17) && c.ptimers.enabled(18));
        // DisciplineTimer_Struct {TimerID 3, Duration 0}
        let p = &c
            .outbox
            .iter()
            .find(|(o, _)| *o == OP_DisciplineTimer)
            .unwrap()
            .1;
        assert_eq!(p[..], [3, 0, 0, 0, 0, 0, 0, 0]);
        s.cl(b).unwrap().outbox.clear();
        assert_eq!(
            run(&mut s, a, "#resetdisc_timer ALL").await,
            [format!("Reset all Discipline timers for Other ({b}).")]
        );
        assert!(!s.entity.clients[&b].ptimers.enabled(18));
        // the timer types 14 to 24, all of them known to the client
        assert_eq!(count(&s, b, OP_DisciplineTimer), 11);
        // a timer the client does not have: only the persistent timer is looked at
        s.cl(b).unwrap().outbox.clear();
        run(&mut s, a, "#resetdisc_timer 20").await;
        assert_eq!(count(&s, b, OP_DisciplineTimer), 0);
    }

    #[tokio::test]
    async fn resetaa_and_its_timers() {
        let (mut s, a, b) = gm();
        let usage = [
            "Usage: #resetaa aa - Resets and refunds a player's AAs",
            "Usage: #resetaa leadership - Resets a player's Leadership AAs",
        ];
        assert_eq!(run(&mut s, a, "#resetaa").await, usage);
        assert_eq!(run(&mut s, a, "#resetaa all").await, usage);
        target(&mut s, a, b);
        {
            let c = s.cl(b).unwrap();
            c.pp.leader_abilities.ranks[2] = 3;
            c.pp.group_leadership_points = 4;
            c.pp.raid_leadership_exp = 500;
        }
        assert_eq!(
            run(&mut s, a, "#resetaa leadership").await,
            [format!(
                "Successfully reset all Leadership AAs for Other ({b})."
            )]
        );
        let c = &s.entity.clients[&b];
        let (ranks, points, exp) = (
            c.pp.leader_abilities.ranks,
            c.pp.group_leadership_points,
            c.pp.raid_leadership_exp,
        );
        assert_eq!((ranks[2], points, exp), (0, 0, 0));
        assert_eq!(count(&s, b, OP_ClearLeadershipAbilities), 1);
        // aa: the table is cleared and sent again, with no status check on the target
        s.cl(b).unwrap().outbox.clear();
        assert_eq!(
            run(&mut s, a, "#resetaa AA").await,
            [format!("Successfully reset all AAs for Other ({b}).")]
        );
        assert_eq!(count(&s, b, OP_ClearAA), 1);
        assert_eq!(said(&mut s, b), Vec::<String>::new());
        // the timers
        assert_eq!(
            run(&mut s, a, "#resetaa_timer").await,
            [
                "Usage: #resetaa_timer all - Reset all Alternate Advancement timers",
                "Usage: #resetaa_timer [Timer ID] - Reset Alternate Advancement timer by ID"
            ]
        );
        let now = crate::unix_now() as u32;
        let aa = crate::ptimer::AA_START + 7;
        s.cl(b).unwrap().ptimers.start(aa, 900, now);
        // by id: upstream resets the timer of the AA being cast, and none is
        assert_eq!(
            run(&mut s, a, "#resetaa_timer 7").await,
            [format!(
                "Reset Alternate Advancement timer 7 for Other ({b})."
            )]
        );
        assert!(s.entity.clients[&b].ptimers.enabled(aa));
        s.cl(b).unwrap().outbox.clear();
        assert_eq!(
            run(&mut s, a, "#resetaa_timer all").await,
            [format!(
                "Reset all Alternate Advancement timers for Other ({b})."
            )]
        );
        assert!(!s.entity.clients[&b].ptimers.enabled(aa));
        assert_eq!(count(&s, b, OP_AAAction), 1);
    }

    #[tokio::test]
    async fn grantaa_needs_a_player_target() {
        let (mut s, a, b) = gm();
        assert_eq!(
            run(&mut s, a, "#grantaa").await,
            ["You must target a player to use this command."]
        );
        let n = npc(&mut s, "a_rat");
        target(&mut s, a, n);
        assert_eq!(
            run(&mut s, a, "#grantaa").await,
            ["You must target a player to use this command."]
        );
        target(&mut s, a, b);
        assert_eq!(
            run(&mut s, a, "#grantaa").await,
            [format!(
                "Successfully granted all Alternate Advancements for Other ({b})."
            )]
        );
        assert_eq!(count(&s, b, OP_ClearAA), 1);
        s.cl(b).unwrap().outbox.clear();
        // the text of upstream has no space before "except"
        assert_eq!(
            run(&mut s, a, "#grantaa 50 1").await,
            [format!(
                "Successfully granted all Alternate Advancements for Other ({b}) up to level 50except for grant only AAs."
            )]
        );
        target(&mut s, a, a);
        assert_eq!(
            run(&mut s, a, "#grantaa 20").await,
            ["Successfully granted all Alternate Advancements for yourself up to level 20."]
        );
    }

    #[tokio::test]
    async fn exptoggle_answers_and_keeps_the_flag_without_a_saved_row() {
        let (mut s, a, b) = gm();
        let usage = ["Usage: #exptoggle [Toggle] - Toggle your or your target's experience gain."];
        assert_eq!(run(&mut s, a, "#exptoggle").await, usage);
        assert_eq!(run(&mut s, a, "#exptoggle on off").await, usage);
        assert_eq!(
            run(&mut s, a, "#exptoggle off").await,
            ["Experience gain for yourself is now disabled."]
        );
        // SetEXPEnabled: no row was updated (no database), the flag in memory stays
        assert!(s.entity.clients[&a].exp_enabled);
        // a player target counts only for a GM
        target(&mut s, a, b);
        assert_eq!(
            run(&mut s, a, "#exptoggle on").await,
            ["Experience gain for yourself is now enabled."]
        );
        s.cl(a).unwrap().pp.gm = 1;
        assert_eq!(
            run(&mut s, a, "#exptoggle 1").await,
            [format!("Experience gain for Other ({b}) is now enabled.")]
        );
    }

    /// The item source of the dye tests: a chest piece with its own color, and the dye.
    fn dye_items(s: &mut Server) {
        let mut src = DbItems::default();
        let mut vest: ItemData = eq_rof2::pod::zeroed();
        vest.ID = 1001;
        vest.Material = 7;
        vest.Color = 0x0011_2233;
        src.insert(vest);
        let mut vial: ItemData = eq_rof2::pod::zeroed();
        vial.ID = PRISMATIC_DYE;
        vial.Stackable = 1;
        vial.StackSize = 20;
        src.insert(vial);
        s.items.source = Box::new(src);
    }

    fn give(s: &mut Server, id: u16, slot: i16, item: u32, charges: i16) {
        let inst =
            ItemInstance::create_base(s.get_item(item).unwrap(), charges, &mut s.items.serials);
        s.cl(id).unwrap().items.inv.put_item(slot, inst);
    }

    #[tokio::test]
    async fn dye_and_undye() {
        use crate::inventory_profile::invslot;
        let (mut s, a, b) = gm();
        dye_items(&mut s);
        let syntax = "Command Syntax: #dye help | #dye [slot] [red] [green] [blue] [use_tint]";
        assert_eq!(run(&mut s, a, "#dye").await, [syntax]);
        assert_eq!(
            run(&mut s, a, "#dye help").await,
            [
                syntax,
                "Red, Green, and Blue go from 0 to 255.",
                "Slots are as follows: (0) Helmet, (1) Chest, (2) Arms, (3) Wrist, (4) Hands, (5) Legs, (6) Feet"
            ]
        );
        give(&mut s, a, invslot::slotChest, 1001, 1);
        // the chest: the item and the profile take the color, everybody sees it
        assert_eq!(
            run(&mut s, a, "#dye 1 16 32 48").await,
            Vec::<String>::new()
        );
        let c = &s.entity.clients[&a];
        assert_eq!(
            c.items.inv.get(invslot::slotChest).unwrap().color,
            0x0010_2030
        );
        let tint = c.pp.item_tint.Slot[1].Color;
        assert_eq!(tint, 0xFF10_2030);
        assert_eq!(count(&s, b, OP_WearChange), 1);
        // use_tint 0, and a slot with nothing worn keeps its tint flag
        run(&mut s, a, "#dye 1 1 2 3 0").await;
        run(&mut s, a, "#dye 0 4 5 6").await;
        let c = &s.entity.clients[&a];
        let (chest, head) = (c.pp.item_tint.Slot[1].Color, c.pp.item_tint.Slot[0].Color);
        assert_eq!((chest, head), (0x0001_0203, 0x0004_0506));
        // a slot that is no material slot does nothing (upstream writes past the profile's tints)
        s.cl(b).unwrap().outbox.clear();
        run(&mut s, a, "#dye 9 1 1 1").await;
        assert_eq!(count(&s, b, OP_WearChange), 0);
        // with the rule a dye is needed, and used up
        s.rules.set("Command:DyeCommandRequiresDyes", "true");
        let out = run(&mut s, a, "#dye 1 9 9 9").await;
        assert_eq!(out.len(), 1);
        assert!(
            out[0].starts_with("This command requires a ") && out[0].ends_with(" to use."),
            "{out:?}"
        );
        give(&mut s, a, invslot::GENERAL_BEGIN, PRISMATIC_DYE, 2);
        assert_eq!(run(&mut s, a, "#dye 1 9 9 9").await, Vec::<String>::new());
        assert_eq!(s.count_item(a, PRISMATIC_DYE), 1);
        let chest = s.entity.clients[&a].pp.item_tint.Slot[1].Color;
        assert_eq!(chest & 0x00FF_FFFF, 0x0009_0909);
        // undye: the item's own color is back, the nine tints are gone and sent
        s.cl(b).unwrap().outbox.clear();
        assert_eq!(
            run(&mut s, a, "#undye").await,
            ["Undyed armor for yourself."]
        );
        let c = &s.entity.clients[&a];
        assert_eq!(
            c.items.inv.get(invslot::slotChest).unwrap().color,
            0x0011_2233
        );
        let tints: Vec<u32> = (0..9).map(|i| c.pp.item_tint.Slot[i].Color).collect();
        assert_eq!(tints, [0; 9]);
        assert_eq!(count(&s, b, OP_WearChange), 9);
    }

    #[tokio::test]
    async fn makepet_petname_and_petitems() {
        let (mut s, a, b) = gm();
        assert_eq!(
            run(&mut s, a, "#makepet").await,
            ["Usage: #makepet [Pet Name]"]
        );
        // no pets table to read
        assert_eq!(
            run(&mut s, a, "#makepet SumEarthR2").await,
            ["Unable to find data for pet SumEarthR2"]
        );
        let not_mine = "You must target your pet to use this command.";
        assert_eq!(run(&mut s, a, "#petname Bob").await, [not_mine]);
        let no_pet = "You must have a pet or target a bot's pet to use this command.";
        assert_eq!(run(&mut s, a, "#petitems").await, [no_pet]);
        // somebody else's pet
        let theirs = npc(&mut s, "Gobaner");
        s.entity.npcs.get_mut(&theirs).unwrap().pet =
            Some(crate::pets::PetState::new(b, b"Other".to_vec(), 2, 0, 0));
        target(&mut s, a, theirs);
        assert_eq!(run(&mut s, a, "#petname Bob").await, [not_mine]);
        assert_eq!(
            run(&mut s, a, "#petitems").await,
            ["You do not own the targeted pet."]
        );
        // a plain NPC
        let rat = npc(&mut s, "a_rat");
        target(&mut s, a, rat);
        assert_eq!(run(&mut s, a, "#petname Bob").await, [not_mine]);
        assert_eq!(run(&mut s, a, "#petitems").await, [no_pet]);
        // the caller's own pet, found without a target
        let mine = npc(&mut s, "Kebartik");
        s.entity.npcs.get_mut(&mine).unwrap().pet =
            Some(crate::pets::PetState::new(a, b"Admin".to_vec(), 2, 0, 0));
        s.cl(a).unwrap().combat.target = None;
        assert_eq!(run(&mut s, a, "#petitems").await, ["Your pet has 0 items."]);
        let mut src = DbItems::default();
        let mut sword: ItemData = eq_rof2::pod::zeroed();
        sword.ID = 1001;
        src.insert(sword);
        s.items.source = Box::new(src);
        {
            let n = s.entity.npcs.get_mut(&mine).unwrap();
            let mut arrows = crate::loot::LootItem::new(1001);
            arrows.charges = 20;
            n.loot_items.push(arrows);
            // an item that is not in the database is skipped but counted
            n.loot_items.push(crate::loot::LootItem::new(4242));
        }
        let out = run(&mut s, a, "#petitems").await;
        assert_eq!(out.len(), 2, "{out:?}");
        assert!(
            out[0].starts_with("Item 1 | ") && out[0].ends_with(" (1001) Amount: 20"),
            "{out:?}"
        );
        assert_eq!(out[1], "Your pet has 2 items.");
        // petname: the new name, made unique, goes to everybody
        target(&mut s, a, mine);
        s.cl(b).unwrap().outbox.clear();
        assert_eq!(
            run(&mut s, a, "#petname Fluffy").await,
            ["Renamed your pet from Kebartik to Fluffy."]
        );
        assert_eq!(s.entity.npcs[&mine].name, b"Fluffy000");
        assert_eq!(count(&s, b, OP_MobRename), 1);
    }

    #[tokio::test]
    async fn clearxtargets_empties_the_window_and_waits() {
        let (mut s, a, _) = gm();
        assert_eq!(
            run(&mut s, a, "#clearxtargets help").await,
            [
                "Usage: #clearxtargets",
                "Note: Use this if your Extended Target window is bugged or has lingering targets that are invalid.",
                "Note: This can only be used every 10 Seconds."
            ]
        );
        let rat = npc(&mut s, "a_rat");
        {
            let c = s.cl(a).unwrap();
            c.xt.slots[0].id = rat;
            c.xt.slots[0].name = b"a rat".to_vec();
            // a mob that left the zone
            c.xt.slots[1].id = 999;
            c.xt.slots[1].name = b"a ghost".to_vec();
        }
        s.command_dispatch(a, b"#clearxtargets", false).await;
        let c = &s.entity.clients[&a];
        assert!(c.xt.slots.iter().all(|x| x.id == 0));
        assert!(c.xt.slots[1].name.is_empty());
        // each cleared slot is sent on its own: max, count 1, slot, state 0, id 0, ""
        let singles: Vec<&Vec<u8>> = c
            .outbox
            .iter()
            .filter(|(o, d)| *o == OP_XTargetResponse && d.len() == 18)
            .map(|(_, d)| d)
            .collect();
        assert_eq!(singles.len(), 2);
        assert_eq!(singles[1][8..12], 1u32.to_le_bytes());
        assert_eq!(singles[1][12..17], [0; 5]);
        assert_eq!(
            said(&mut s, a),
            ["Extended Target window has been cleared."]
        );
        // the reuse timer of Character:ClearXTargetDelay
        let out = run(&mut s, a, "#clearxtargets").await;
        assert_eq!(out.len(), 1);
        assert!(
            out[0].starts_with("You must wait ")
                && out[0].ends_with(" before using this command again."),
            "{out:?}"
        );
        s.rules.set("Character:ClearXTargetDelay", "0");
        assert_eq!(
            run(&mut s, a, "#clearxtargets").await,
            ["Extended Target window has been cleared."]
        );
        assert_eq!(
            run(&mut s, a, "#clearxtargets help").await.len(),
            2,
            "no reuse note without a delay"
        );
    }

    #[tokio::test]
    async fn kick_here_and_through_the_world() {
        let (mut s, a, b) = gm();
        assert_eq!(
            run(&mut s, a, "#kick").await,
            ["Usage: #kick [Character Name]"]
        );
        assert_eq!(
            run(&mut s, a, "#kick Nobody").await,
            ["The world server is currently disconnected."]
        );
        let mut rx = world(&mut s);
        // not in this zone: ServerKickPlayer_Struct {adminname[64], adminrank, name[64], account_id}
        assert_eq!(run(&mut s, a, "#kick Nobody").await, Vec::<String>::new());
        let out = sent(&mut rx);
        assert_eq!(out.len(), 1);
        let (op, d) = &out[0];
        assert_eq!((*op, d.len()), (crate::servertalk::OP_KICK_PLAYER, 134));
        assert_eq!(&d[..6], b"Admin\0");
        assert_eq!(d[64..66], 255i16.to_le_bytes());
        assert_eq!(&d[66..73], b"Nobody\0");
        // a higher status is not kicked, and nothing is said
        s.cl(a).unwrap().admin = 200;
        s.cl(b).unwrap().admin = 250;
        assert_eq!(run(&mut s, a, "#kick other").await, Vec::<String>::new());
        assert_eq!(s.entity.clients[&b].client_state, ClientState::Connected);
        s.cl(b).unwrap().admin = 200;
        assert_eq!(
            run(&mut s, a, "#kick other").await,
            ["other has been kicked from the server."]
        );
        assert_eq!(s.entity.clients[&b].client_state, ClientState::Kicked);
        assert_eq!(count(&s, b, OP_GMKick), 1);
        assert!(sent(&mut rx).is_empty());
    }

    #[tokio::test]
    async fn emote_and_chat() {
        let (mut s, a, b) = gm();
        let usage = [
            "Usage: #emote [Name] [Type] [Message]",
            "Usage: #emote world [Type] [Message]",
            "Usage: #emote zone [Type] [Message]",
        ];
        assert_eq!(run(&mut s, a, "#emote zone 15").await, usage);
        assert_eq!(run(&mut s, a, "#emote zone red hello").await, usage);
        assert_eq!(
            run(&mut s, a, "#emote zone 15 hello").await,
            ["Error: World server disconnected!"]
        );
        assert_eq!(
            run(&mut s, a, "#chat 5").await,
            ["Usage: #chat [Channel ID] [Message]"]
        );
        assert_eq!(
            run(&mut s, a, "#chat 5 hello all").await,
            ["World server is disconnected."]
        );
        let mut rx = world(&mut s);
        // zone: every client here, one message per ^ part
        assert_eq!(
            run(&mut s, a, "#emote ZONE 15 The ground shakes^Run!").await,
            ["The ground shakes", "Run!"]
        );
        assert_eq!(said(&mut s, b), ["The ground shakes", "Run!"]);
        assert!(sent(&mut rx).is_empty());
        // world and a player: ServerEmoteMessage_Struct {to[64], guilddbid, minstatus, type, message}
        run(&mut s, a, "#emote world 13 Server going down").await;
        run(&mut s, a, "#emote Other 13 Psst").await;
        let out = sent(&mut rx);
        assert_eq!(out.len(), 2);
        assert!(
            out.iter()
                .all(|(op, _)| *op == crate::servertalk::OP_EMOTE_MESSAGE)
        );
        assert_eq!(out[0].1[0], 0);
        assert!(out[0].1.ends_with(b"Server going down\0"));
        assert_eq!(&out[1].1[..6], b"Other\0");
        assert!(out[1].1.ends_with(b"Psst\0"));
        // chat: from the server, on the channel
        assert_eq!(
            run(&mut s, a, "#chat 5 hello all").await,
            Vec::<String>::new()
        );
        let out = sent(&mut rx);
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].0, crate::servertalk::OP_CHANNEL_MESSAGE);
        let d = &out[0].1;
        assert!(d.windows(8).any(|w| w == b"ZServer\0"));
        assert!(d.windows(10).any(|w| w == b"hello all\0"));
    }

    #[tokio::test]
    async fn faction_commands() {
        let (mut s, a, b) = gm();
        assert_eq!(
            run(&mut s, a, "#factionassociation 5").await,
            [
                "Usage: #factionassociation <factionid> <amount>",
                "  Defaults to self, unless target is also a client."
            ]
        );
        // an unknown faction has no association row: nothing moves and nothing is said
        assert_eq!(
            run(&mut s, a, "#factionassociation 5 10").await,
            Vec::<String>::new()
        );
        assert_eq!(
            run(&mut s, a, "#faction").await,
            [
                "Usage: #faction review [Search Criteria | All] - Review Targeted Player's Faction Hits",
                "Usage: #faction reset [Faction ID] - Reset Targeted Player's Faction to Base Faction Value",
                "Usage: #faction view - Displays Target NPC's Primary Faction",
            ]
        );
        assert_eq!(
            run(&mut s, a, "#faction review all").await,
            ["Player Target Required for faction review"]
        );
        assert_eq!(
            run(&mut s, a, "#faction reset").await,
            [
                "Usage: #faction reset [Faction ID] - Reset Targeted Player's Faction to Base Faction Value"
            ]
        );
        assert_eq!(
            run(&mut s, a, "#faction reset 5").await,
            ["You must target a PC for this command."]
        );
        target(&mut s, a, b);
        // the query fails without a database
        assert_eq!(
            run(&mut s, a, "#faction Review all").await,
            ["No faction hits found. All are at base level."]
        );
        std::sync::Arc::make_mut(&mut s.combat_data)
            .faction_names
            .extend([
                (5, "Guards of Qeynos".to_string()),
                (0, "Nobody".to_string()),
            ]);
        assert_eq!(
            run(&mut s, a, "#faction reset 5").await,
            ["Faction Reset Failed | Guards of Qeynos (5) was unable to be reset for Other."]
        );
        // both in combat or feigned: refused
        s.entity.clients.get_mut(&a).unwrap().combat.feigned = true;
        s.entity.clients.get_mut(&b).unwrap().vitals.aggro_count = 1;
        assert_eq!(
            run(&mut s, a, "#faction reset 5").await,
            ["You cannot reset factions while you or your target is in combat or feigned."]
        );
        // view wants an NPC target
        assert_eq!(run(&mut s, a, "#faction view").await, Vec::<String>::new());
        let n = npc(&mut s, "a_rat");
        target(&mut s, a, n);
        assert_eq!(
            run(&mut s, a, "#faction view").await,
            [format!("a rat ({n}) has a Primary Faction of Nobody (0).")]
        );
    }

    #[tokio::test]
    async fn doanim_by_number_and_name() {
        let (mut s, a, b) = gm();
        assert_eq!(
            run(&mut s, a, "#doanim").await,
            ["Usage: #doanim [Name|Number] [Speed]"]
        );
        assert_eq!(
            run(&mut s, a, "#doanim 32").await,
            ["Animation ID 32 does not exist or is invalid."]
        );
        assert_eq!(
            run(&mut s, a, "#doanim somersault").await,
            ["No Animation could be found matching 'somersault'."]
        );
        // by number, on the caller: OP_Animation {spawnid, speed, action} with the default speed
        // (the 100 ms animation timer of the mob has to be up)
        crate::timer::set_for_test(1000);
        assert_eq!(
            run(&mut s, a, "#doanim 4").await,
            ["You are now performing the 2H Blunt (4) animation."]
        );
        let p = |s: &Server, id: u16| {
            s.entity.clients[&id]
                .outbox
                .iter()
                .rev()
                .find(|(o, _)| *o == OP_Animation)
                .map(|(_, d)| d.clone())
                .expect("an animation packet")
        };
        let d = p(&s, b);
        assert_eq!(d[..2], a.to_le_bytes());
        assert_eq!(d[2..], [10, 4]);
        // by dialogue name, on the target, with a speed
        crate::timer::set_for_test(2000);
        target(&mut s, a, b);
        s.command_dispatch(a, b"#doanim Kneel 3", false).await;
        let d = p(&s, a);
        assert_eq!(d[..2], b.to_le_bytes());
        assert_eq!(d[2..], [3, 36]);
        assert_eq!(
            said(&mut s, a),
            [format!(
                "Other ({b}) is now performing the Kneel (36) animation at speed 3."
            )]
        );
        // by a part of the display name: the first match by number
        assert_eq!(
            run(&mut s, a, "#doanim hit").await,
            [format!(
                "Other ({b}) is now performing the Get Hit (12) animation."
            )]
        );
    }

    #[tokio::test]
    async fn flagedit_gives_takes_and_locks() {
        let (mut s, a, b) = gm();
        let usage = run(&mut s, a, "#flagedit").await;
        assert_eq!(usage.len(), 6);
        assert_eq!(
            usage[0],
            "Usage: #flagedit lock [Zone ID|Zone Short Name] [Flag Name] - Set the specified flag name on the zone, locking the zone"
        );
        assert_eq!(usage[5], "Note: Use #flags to view the flags a player has.");
        assert_eq!(run(&mut s, a, "#flagedit grant 2").await, usage);
        // an unknown zone: nothing happens and nothing is said
        assert_eq!(
            run(&mut s, a, "#flagedit give nowhere").await,
            Vec::<String>::new()
        );
        assert_eq!(
            run(&mut s, a, "#flagedit give 999").await,
            Vec::<String>::new()
        );
        assert_eq!(
            run(&mut s, a, "#flagedit give qeynos2").await,
            ["You now have the flag for North Qeynos (2)."]
        );
        assert!(s.entity.clients[&a].zone_flags.contains(&2));
        target(&mut s, a, b);
        assert_eq!(
            run(&mut s, a, "#flagedit GIVE 2").await,
            [format!(
                "Other ({b}) now has the flag for North Qeynos (2)."
            )]
        );
        assert!(s.entity.clients[&b].zone_flags.contains(&2));
        assert_eq!(
            run(&mut s, a, "#flagedit take 2").await,
            [format!(
                "Other ({b}) no longer has the flag for North Qeynos (2)."
            )]
        );
        assert!(!s.entity.clients[&b].zone_flags.contains(&2));
        assert!(s.entity.clients[&a].zone_flags.contains(&2));
        // the zone row cannot be written without a database
        assert_eq!(run(&mut s, a, "#flagedit lock 2").await, [usage[0].clone()]);
        assert_eq!(
            run(&mut s, a, "#flagedit lock 2 Key of Qeynos").await,
            ["Error updating zone flag for North Qeynos (2)."]
        );
        assert_eq!(
            run(&mut s, a, "#flagedit unlock qeynos2").await,
            ["Error updating zone flag for North Qeynos (2)."]
        );
        // the list query fails: no window
        s.command_dispatch(a, b"#flagedit list", false).await;
        assert_eq!(count(&s, a, OP_OnLevelMessage), 0);
    }

    #[tokio::test]
    async fn nudge_moves_a_stationary_target() {
        let (mut s, a, b) = gm();
        assert_eq!(
            run(&mut s, a, "#nudge").await,
            [
                "Usage: #nudge [x=float] [y=float] [z=float] [h=float]",
                "Note: Partial or mixed arguments allowed, example #nudge x=5.0."
            ]
        );
        assert_eq!(
            run(&mut s, a, "#nudge x=5").await,
            ["You must have a target to use this command."]
        );
        let n = npc(&mut s, "a_rat");
        target(&mut s, a, n);
        s.entity.npcs.get_mut(&n).unwrap().moving = true;
        assert_eq!(
            run(&mut s, a, "#nudge x=5").await,
            ["This command requires a stationary target."]
        );
        s.entity.npcs.get_mut(&n).unwrap().moving = false;
        // the NPC stands at 1, 0, 0; an argument without a value and an unknown name are skipped
        assert_eq!(
            run(&mut s, a, "#nudge x=5 h=64.5 z= q=3").await,
            [format!(
                "Nudging a rat ({n}) to 6.00, 0.00, 0.00, 64.50 with offsets of 5.00, 0.00, 0.00, 64.50."
            )]
        );
        assert_eq!(s.entity.npcs[&n].position, [6.0, 0.0, 0.0, 64.5]);
        assert_eq!(s.entity.npcs[&n].guard_point, [6.0, 0.0, 0.0, 64.5]);
        // a player: the place changes and everyone gets the position update
        target(&mut s, a, b);
        s.entity.clients.get_mut(&b).unwrap().position = [10.0, 20.0, 30.0, 0.0];
        let before = count(&s, b, OP_ClientUpdate);
        assert_eq!(
            run(&mut s, a, "#nudge y=-2.5 z=1").await,
            [format!(
                "Nudging Other ({b}) to 10.00, 17.50, 31.00, 0.00 with offsets of 0.00, -2.50, 1.00, 0.00."
            )]
        );
        assert_eq!(s.entity.clients[&b].position, [10.0, 17.5, 31.0, 0.0]);
        assert_eq!(count(&s, b, OP_ClientUpdate), before + 1);
    }

    #[tokio::test]
    async fn corpsefix_grounds_the_npc_corpses_nearby() {
        use crate::death::Corpse;
        let (mut s, a, _) = gm();
        assert_eq!(
            run(&mut s, a, "#corpsefix").await,
            ["There were no nearby NPC corpses to fix."]
        );
        s.entity.clients.get_mut(&a).unwrap().position = [0.0, 0.0, 3.0, 128.0];
        let mut corpse = |id: u16, name: &[u8], at: [f32; 4], player: bool| {
            let mut spawn: crate::structs::emu::NewSpawn_Struct = crate::pod::zeroed();
            crate::pod::strcpy(&mut spawn.spawn.name, name);
            s.entity.corpses.insert(
                id,
                Corpse {
                    position: at,
                    spawn,
                    decay: crate::timer::Timer::new(1000),
                    loot: crate::corpse::CorpseLoot::empty(1, 1000),
                    player: player
                        .then(|| crate::player_corpse::PlayerCorpseData::for_test(7, b"Other")),
                },
            );
        };
        corpse(900, b"a_rat`s_corpse900", [60.0, 60.0, 50.0, 0.0], false);
        corpse(901, b"a_bat`s_corpse901", [90.0, 90.0, 50.0, 0.0], false);
        corpse(902, b"Other's corpse902", [5.0, 5.0, 50.0, 0.0], true);
        // 60, 60 is 84.9 away and 90, 90 is 127.3 away; the player's corpse is left alone. Without
        // a map the fixed Z is the caller's own.
        assert_eq!(
            run(&mut s, a, "#corpsefix").await,
            [
                "Attempting to fix a rat`s corpse.",
                "Fixed 1 nearby NPC corpse."
            ]
        );
        assert_eq!(s.entity.corpses[&900].position, [60.0, 60.0, 3.0, 128.0]);
        assert_eq!(s.entity.corpses[&901].position, [90.0, 90.0, 50.0, 0.0]);
        assert_eq!(s.entity.corpses[&902].position, [5.0, 5.0, 50.0, 0.0]);
    }

    #[tokio::test]
    async fn summonburiedplayercorpse_without_a_buried_corpse() {
        let (mut s, a, b) = gm();
        assert_eq!(
            run(&mut s, a, "#summonburiedplayercorpse").await,
            ["You do not have any buried corpses."]
        );
        // a player target only counts for a GM
        target(&mut s, a, b);
        assert_eq!(
            run(&mut s, a, "#summonburiedplayercorpse").await,
            ["You do not have any buried corpses."]
        );
        s.entity.clients.get_mut(&a).unwrap().pp.gm = 1;
        assert_eq!(
            run(&mut s, a, "#summonburiedplayercorpse").await,
            [format!("Other ({b}) does not have any buried corpses.")]
        );
        assert!(s.entity.corpses.is_empty());
    }

    #[tokio::test]
    async fn zoneinstance_and_gmzone_check_their_arguments() {
        let (mut s, a, _) = gm();
        assert_eq!(
            run(&mut s, a, "#zoneinstance").await,
            ["Usage: #zoneinstance [Instance ID] [X] [Y] [Z]"]
        );
        assert_eq!(
            run(&mut s, a, "#zoneinstance qeynos2").await,
            ["Usage: #zoneinstance [Instance ID] [X] [Y] [Z]"]
        );
        assert_eq!(
            run(&mut s, a, "#zoneinstance 0").await,
            ["You must enter a valid Instance ID."]
        );
        // no instance row can be read
        assert_eq!(
            run(&mut s, a, "#zoneinstance 5 1 2 3").await,
            ["Instance ID 5 does not exist."]
        );
        assert_eq!(
            run(&mut s, a, "#gmzone").await,
            ["Usage: #gmzone [Zone ID|Zone Short Name] [Version] [Instance Identifier]"]
        );
        assert_eq!(
            run(&mut s, a, "#gmzone nowhere").await,
            ["Zone ID 0 could not be found."]
        );
        // an unknown zone id gets both answers
        assert_eq!(
            run(&mut s, a, "#gmzone 999").await,
            [
                "Zone unknown could not be found.",
                "Zone ID 0 could not be found."
            ]
        );
        // a known zone: the bucket is empty and no instance id can be reserved without a database
        s.command_dispatch(a, b"#gmzone QEYNOS2 1 test", false)
            .await;
        assert_eq!(count(&s, a, OP_RequestClientZoneChange), 0);
        assert_eq!(said(&mut s, a), ["Failed to find an unused Instance ID."]);
    }

    #[tokio::test]
    async fn interrupt_ends_the_cast_with_the_message_asked_for() {
        use crate::spells::Cast;
        let (mut s, a, b) = gm();
        discipline(&mut s, 300, "Minor Healing", 1);
        let spell = s.spells.get(300).cloned().unwrap();
        let packets = |s: &mut Server, id: u16| -> Vec<Vec<u8>> {
            let c = s.entity.clients.get_mut(&id).unwrap();
            c.outbox
                .drain(..)
                .filter(|(o, _)| *o == OP_InterruptCast)
                .map(|(_, d)| d)
                .collect()
        };
        // nothing is being cast: nothing happens
        s.command_dispatch(a, b"#interrupt", false).await;
        assert!(packets(&mut s, a).is_empty());
        assert!(packets(&mut s, b).is_empty());
        // "Your spell is interrupted." for the caster, "Admin's casting is interrupted!" nearby
        let cast = |s: &mut Server| {
            s.entity.clients.get_mut(&a).unwrap().casting.active =
                Some(Cast::npc(spell.clone(), a, 3000, 0, 0));
        };
        cast(&mut s);
        s.command_dispatch(a, b"#interrupt", false).await;
        assert!(s.entity.clients[&a].casting.active.is_none());
        assert_eq!(count(&s, a, OP_ManaChange), 1);
        let own = [u32::from(a).to_le_bytes(), 439u32.to_le_bytes()].concat();
        assert_eq!(packets(&mut s, a), [own]);
        let mut near = [u32::from(a).to_le_bytes(), 12478u32.to_le_bytes()].concat();
        near.extend(b"Admin\0");
        assert_eq!(packets(&mut s, b), [near]);
        // a message id: a fizzle and its "other" form
        cast(&mut s);
        s.command_dispatch(a, b"#interrupt 173 15", false).await;
        assert_eq!(packets(&mut s, a)[0][4..], 173u32.to_le_bytes());
        assert_eq!(packets(&mut s, b)[0][4..8], 1218u32.to_le_bytes());
        // "Your song ends." is not sent to the caster
        cast(&mut s);
        s.command_dispatch(a, b"#interrupt 12687", false).await;
        assert!(packets(&mut s, a).is_empty());
        assert_eq!(packets(&mut s, b)[0][4..8], 12688u32.to_le_bytes());
        // a pulsing song: the casting state goes without a packet
        cast(&mut s);
        s.entity.clients.get_mut(&a).unwrap().casting.song = Some(crate::bard::Song {
            spell: spell.clone(),
            slot: 0,
            target: a,
            timer: crate::timer::Timer::new(6000),
        });
        s.command_dispatch(a, b"#interrupt", false).await;
        let c = &s.entity.clients[&a];
        assert!(c.casting.active.is_none() && c.casting.song.is_none());
        assert!(packets(&mut s, a).is_empty());
        assert!(packets(&mut s, b).is_empty());
    }

    #[tokio::test]
    async fn refreshgroup_sends_the_group_again() {
        let (mut s, a, b) = gm();
        assert_eq!(
            run(&mut s, a, "#refreshgroup").await,
            ["You are not in a group."]
        );
        target(&mut s, a, b);
        assert_eq!(
            run(&mut s, a, "#refreshgroup").await,
            [format!("Other ({b}) is not in a group.")]
        );
        let mut g = crate::groups::Group::new(1, "Other".into());
        g.add_member("Other".into(), 2, false);
        g.roles.main_tank = "Other".into();
        s.groups.groups.insert(1, g);
        said(&mut s, b);
        assert_eq!(
            run(&mut s, a, "#refreshgroup").await,
            [format!("Group has been refreshed for Other ({b}).")]
        );
        // GroupUpdate2_Struct: action 7 (update), the member's own name, and with no group_leaders
        // row to read the leader is UNKNOWN; then the main tank role
        let c = &s.entity.clients[&b];
        let update = c
            .outbox
            .iter()
            .find(|(o, _)| *o == OP_GroupUpdate)
            .map(|(_, d)| d.clone())
            .expect("a group update");
        assert_eq!(update.len(), 772);
        assert_eq!(update[..4], 7u32.to_le_bytes());
        assert_eq!(&update[4..10], b"Other\0");
        assert_eq!(&update[388..396], b"UNKNOWN\0");
        assert_eq!(count(&s, b, OP_GroupRoles), 1);
        assert_eq!(said(&mut s, b), ["Your group has been refreshed by Admin."]);
    }

    #[tokio::test]
    async fn illusion_block_is_toggled_and_explained() {
        let (mut s, a, _) = gm();
        assert_eq!(
            run(&mut s, a, "#illusionblock 1").await,
            ["Your Illusion Block has been enabled."]
        );
        assert!(s.entity.clients[&a].illusion_block);
        assert_eq!(
            run(&mut s, a, "#illusionblock current").await,
            ["You're currently blocking illusions."]
        );
        assert_eq!(
            run(&mut s, a, "#illusionblock 0").await,
            ["Your Illusion Block has been disabled."]
        );
        assert!(!s.entity.clients[&a].illusion_block);
        assert_eq!(
            run(&mut s, a, "#illusionblock CURRENT").await,
            ["You're currently allowing illusions."]
        );
        assert_eq!(
            run(&mut s, a, "#illusionblock 2").await,
            ["You must enter 0 for disabled or 1 for enabled."]
        );
        assert_eq!(
            run(&mut s, a, "#illusionblock on").await,
            ["Incorrect argument, use #illusionblock help for a list of options."]
        );
        // the help window
        for line in ["#illusionblock", "#illusionblock help"] {
            s.command_dispatch(a, line.as_bytes(), false).await;
            let c = s.entity.clients.get_mut(&a).unwrap();
            let popups: Vec<Vec<u8>> = c
                .outbox
                .drain(..)
                .filter(|(o, _)| *o == OP_OnLevelMessage)
                .map(|(_, d)| d)
                .collect();
            assert_eq!(popups.len(), 1, "{line}");
            let text = String::from_utf8_lossy(&popups[0]).into_owned();
            assert!(text.starts_with("#illusionblock\0"));
            let row = |color: &str, t: &str| format!("<tr><td><c \"{color}\">{t}</c></td></tr>");
            let want = [
                "<table><table>".to_string(),
                row("#F75D59", "[Description]"),
                // split at the last space before the 53rd character
                row(
                    "#C0C0C0",
                    "Toggles whether or not you will block the illusion",
                ),
                row("#C0C0C0", "effects of spells cast by players or bots."),
                "<br><br>".to_string(),
                row("#F75D59", "[Notes]"),
                row(
                    "#F88017",
                    "- This will still allow other portions of a spell to",
                ),
                row("#F88017", "land on you."),
                row(
                    "#F88017",
                    "- Spells cast by NPCs will ignore this setting and",
                ),
                row("#F88017", "land as normal."),
                row("#808080", &"-".repeat(68)),
                row("#F75D59", "[Examples]"),
                row("#EDDA74", "#illusionblock [value]"),
                "<br><br>".to_string(),
                row("#357EC7", "To enable illusion block:"),
                row("#EDDA74", "#illusionblock 1"),
                row("#357EC7", "To disable illusion block:"),
                row("#EDDA74", "#illusionblock 0"),
                "</table></table>".to_string(),
            ]
            .concat();
            assert!(text.contains(&want), "{text}");
        }
    }
}
