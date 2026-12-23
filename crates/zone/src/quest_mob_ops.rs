//! What scripts change about one mob (`HostAction::MobOp`) and `EntityList:MessageClose`:
//! Mob::SetSpecialAbility / SetSpecialAbilityParam / ModSkillDmgTaken / TempName / SetBodyType /
//! ChangeSize, NPC::SaveGuardSpot.
//!
//! Not ported: the item/spell bonuses of GetSkillDmgTaken (only the script's modifier is applied). The respawn of
//! the spawn packet when a body type change needs one (types 11 and 65+) is `set_body_type`.

use eq_formulas::mob::special as sp;
use eq_quest_lua::MobOp;

use crate::Server;
use crate::npc::{make_name_unique, remove_numbers};

/// The `special_abilities` column of a type: "id,value[,param ...]^..." (the inverse of
/// `combat_data::abilities`)
pub(crate) fn encode_abilities(
    special: &[i32; sp::MAX],
    param: &[[i32; sp::MAX_PARAMETERS]; sp::MAX],
) -> String {
    let mut out: Vec<String> = Vec::new();
    for id in 0..sp::MAX {
        let last = param[id].iter().rposition(|&p| p != 0);
        if special[id] == 0 && last.is_none() {
            continue;
        }
        let mut e = format!("{id},{}", special[id]);
        if let Some(l) = last {
            for p in &param[id][..=l] {
                e.push_str(&format!(",{p}"));
            }
        }
        out.push(e);
    }
    out.join("^")
}

/// `SkillDmgTaken_Mod` has `HIGHEST_SKILL + 2` slots; the last is "all skills"
const SLOTS: usize = eq_formulas::mob::ALL_SKILLS + 1;

/// `NPC::FacesTarget`: an NPC turns to face somebody unless its base race is in
/// `NPC:ExcludedFaceTargetRaces` (a comma separated list of race ids).
pub(crate) fn faces_target(excluded_races: &str, race: u16) -> bool {
    excluded_races.is_empty() || !excluded_races.split(',').any(|r| r == race.to_string())
}

/// A script's filter id, `None` past the clients' list (the C++ reads past it).
fn filter_index(filter: i32) -> Option<usize> {
    usize::try_from(filter)
        .ok()
        .filter(|&f| f < crate::live_opcodes::FILTER_COUNT)
}

impl Server {
    /// `NPC::DoQuestPause(m)` (run before the say event of the script): a walking NPC that does not hate
    /// `m` stops for `NPC:SayPauseTimeInSec` seconds and faces `m`; a standing one that is not sitting or
    /// dead faces `m`; nobody faces a sneaking client or an excluded race.
    pub(crate) fn npc_do_quest_pause(&mut self, npc: u16, m: u16) {
        let Some(n) = self.entity.npcs.get(&npc) else {
            return;
        };
        let (moving, hates, appearance, race) = (
            n.moving,
            n.combat.hate.contains(m),
            n.appearance,
            n.npc_type.race,
        );
        let sneaking = self
            .entity
            .clients
            .get(&m)
            .is_some_and(|c| c.combat.sneaking);
        let faces = faces_target(self.rules.s("NPC:ExcludedFaceTargetRaces"), race);
        if moving && !hates {
            let secs = self.rules.i("NPC:SayPauseTimeInSec");
            self.quest_mob_op(npc, MobOp::PauseWandering(secs as _));
            if faces && !sneaking {
                self.quest_mob_op(npc, MobOp::FaceTarget(Some(m as _)));
            }
        } else if !moving && faces && !sneaking && appearance != 1 && appearance != 3 {
            self.quest_mob_op(npc, MobOp::FaceTarget(Some(m as _)));
        }
    }

    /// `NPC::AddSpellToNPCList`: an invalid spell is ignored, the entry goes to the end of the list
    /// (upstream does not sort it), and a list that was empty starts its cast timer at `RandomTimer(0, 300)`: with a
    /// minimum of 0 that draws nothing and is 14000 ms (mob.cpp:4979-4986).
    fn quest_add_ai_spell(&mut self, id: u16, spell: crate::npc_spells::AiSpell) {
        use crate::npc_spells::{AiVars, NpcAi};
        if self.spells.get(spell.spell_id).is_none() {
            return;
        }
        // `RandomTimer(0, 300)`: no draw, the 14 s default
        let start = 14_000;
        let rule = |name: &str| self.rules.i(name).max(0) as u32;
        let vars = AiVars {
            fail_recast: rule("Spells:AI_SpellCastFinishedFailRecast"),
            engaged_no_sp_recast_min: rule("Spells:AI_EngagedNoSpellMinRecast"),
            engaged_no_sp_recast_max: rule("Spells:AI_EngagedNoSpellMaxRecast"),
            engaged_beneficial_self_chance: rule("Spells:AI_EngagedBeneficialSelfChance"),
            engaged_beneficial_other_chance: rule("Spells:AI_EngagedBeneficialOtherChance"),
            engaged_detrimental_chance: rule("Spells:AI_EngagedDetrimentalChance"),
            pursue_no_sp_recast_min: rule("Spells:AI_PursueNoSpellMinRecast"),
            pursue_no_sp_recast_max: rule("Spells:AI_PursueNoSpellMaxRecast"),
            pursue_detrimental_chance: rule("Spells:AI_PursueDetrimentalChance"),
            idle_no_sp_recast_min: rule("Spells:AI_IdleNoSpellMinRecast"),
            idle_no_sp_recast_max: rule("Spells:AI_IdleNoSpellMaxRecast"),
            idle_beneficial_chance: rule("Spells:AI_IdleBeneficialChance"),
        };
        let Some(n) = self.entity.npcs.get_mut(&id) else {
            return;
        };
        let ai = n.spell_ai.get_or_insert_with(|| {
            Box::new(NpcAi {
                spells: vec![],
                autocast: crate::timer::Timer::new(vars.fail_recast.max(1)),
                vars,
                mana_tic: crate::timer::Timer::new(6000),
            })
        });
        ai.spells.push(spell);
        if ai.spells.len() == 1 {
            ai.autocast.start(start);
        }
    }

    /// `NPC::ResumeWandering`: a grid paused by a quest (negative) goes on at once, with the waypoint a
    /// MoveTo put aside; a plain pause timer is triggered. On its waypoint already, it goes on to the next.
    fn resume_wandering(&mut self, id: u16) {
        let Some(n) = self.entity.npcs.get_mut(&id) else {
            return;
        };
        if n.wp.grid < 0 {
            n.ai_walking_timer.disable();
            n.wp.grid = n.wp.grid.saturating_neg();
            if n.wp.cur_wp == crate::movement::WP_QUEST_CONTROL_GRID {
                n.wp.cur_wp = n.wp.save_wp;
                crate::movement::update_waypoint(n, n.wp.cur_wp);
            }
        } else if n.wp.grid != 0 && n.ai_walking_timer.enabled() {
            n.ai_walking_timer.trigger();
        } else {
            return;
        }
        if n.wp.current[..2] == n.position[..2]
            && let Some(z) = self.zone.as_mut()
        {
            let sp = &mut z.spawns;
            crate::movement::calculate_new_waypoint(n, sp.map.as_ref(), sp.random.as_mut());
            n.wp.departed = Some(n.wp.cur_wp);
            if n.appearance != crate::npc::EA_STANDING {
                n.appearance = crate::npc::EA_STANDING;
                self.npc_appearance_packet(id, crate::npc::EA_STANDING, false);
            }
        }
    }

    pub(crate) fn quest_mob_op(&mut self, id: u16, op: MobOp) {
        match op {
            MobOp::SetSpecialAbility { ability, level } => {
                let Some(n) = self.entity.npcs.get_mut(&id) else {
                    return;
                };
                if !(0..sp::MAX as i32).contains(&ability) {
                    return;
                }
                n.ai.special[ability as usize] = level;
                n.sync_special_abilities();
            }
            MobOp::SetSpecialAbilityParam {
                ability,
                param,
                value,
            } => {
                let Some(n) = self.entity.npcs.get_mut(&id) else {
                    return;
                };
                if !(0..sp::MAX as i32).contains(&ability)
                    || !(0..sp::MAX_PARAMETERS as i32).contains(&param)
                {
                    return;
                }
                // Mob::SetSpecialAbilityParam
                n.ai.special_param[ability as usize][param as usize] = value;
                n.sync_special_abilities();
            }
            // Mob::ModSkillDmgTaken: -1 (ALL_SKILLS) is the last slot
            MobOp::ModSkillDmgTaken { skill, value } => {
                let slot = if skill == -1 {
                    SLOTS - 1
                } else if (0..SLOTS as i32 - 1).contains(&skill) {
                    skill as usize
                } else {
                    return;
                };
                let combat = if let Some(n) = self.entity.npcs.get_mut(&id) {
                    &mut n.combat
                } else if let Some(c) = self.entity.clients.get_mut(&id) {
                    &mut c.combat
                } else {
                    return;
                };
                if combat.skill_dmg_taken.len() < SLOTS {
                    combat.skill_dmg_taken.resize(SLOTS, 0);
                }
                combat.skill_dmg_taken[slot] = value as i16;
            }
            MobOp::TempName(new) => self.quest_temp_name(id, new),
            MobOp::CloneAppearance { other, clone_name } => {
                self.clone_appearance(id, other as u16, clone_name)
            }
            MobOp::AssignWaypoints(grid) => {
                // NPC::AssignWaypoints(grid_id)
                let Some(z) = self.zone.as_mut() else { return };
                let sp = &mut z.spawns;
                if let Some(n) = self.entity.npcs.get_mut(&id) {
                    n.wp.grid = grid;
                    crate::movement::assign_waypoints(
                        n,
                        grid,
                        0,
                        &sp.grids,
                        &sp.grid_entries,
                        sp.map.as_ref(),
                        sp.random.as_mut(),
                    );
                }
            }
            MobOp::Follow { target, distance } => {
                if let Some(n) = self.entity.npcs.get_mut(&id) {
                    n.follow_id = target as u16;
                    n.follow_distance = distance.wrapping_mul(distance);
                }
            }
            MobOp::StopFollow => {
                if let Some(n) = self.entity.npcs.get_mut(&id) {
                    n.follow_id = 0;
                }
            }
            MobOp::SetGrid(grid) => {
                if let Some(n) = self.entity.npcs.get_mut(&id) {
                    n.wp.grid = grid;
                }
            }
            MobOp::PauseWandering(seconds) => {
                // NPC::PauseWandering: off the grid for a while, or until resumed
                if let Some(n) = self.entity.npcs.get_mut(&id)
                    && n.wp.grid != 0
                {
                    n.moving = false;
                    n.wp.distracted_from_grid = true;
                    crate::movement::stop_navigation(n);
                    if seconds < 1 {
                        n.wp.grid = n.wp.grid.wrapping_neg();
                    } else {
                        n.ai_walking_timer
                            .start((seconds as u32).wrapping_mul(1000));
                    }
                }
            }
            MobOp::SetFollowId(f) => {
                if let Some(n) = self.entity.npcs.get_mut(&id) {
                    n.follow_id = f.min(u32::from(u16::MAX)) as u16;
                }
            }
            MobOp::StopNavigation => {
                if let Some(n) = self.entity.npcs.get_mut(&id) {
                    crate::movement::stop_navigation(n);
                }
            }
            MobOp::SetEndurance(e) => {
                if let Some(c) = self.entity.clients.get_mut(&id) {
                    c.mob.endurance = e.clamp(0, c.mob.max_end);
                }
            }
            MobOp::SetBaseGender(g) => {
                if let Some(c) = self.entity.clients.get_mut(&id) {
                    c.pp.gender = u32::from(g);
                }
            }
            MobOp::SetGender(gender) => {
                if let Some(race) = self.mob_ref(id).map(|m| m.race) {
                    self.send_illusion(
                        id,
                        &crate::illusion::Appearance {
                            gender_id: gender,
                            race_id: race,
                            ..Default::default()
                        },
                    );
                }
            }
            MobOp::PlayMp3(file) => {
                if let Some(c) = self.entity.clients.get_mut(&id) {
                    let mut b = file.into_bytes();
                    b.push(0);
                    c.queue(eq_rof2::ops::OP_PlayMP3, b);
                }
            }
            MobOp::ColoredText { color, msg } => {
                // arbitrary size limit, as the C++
                if let Some(c) = self
                    .entity
                    .clients
                    .get_mut(&id)
                    .filter(|_| msg.len() <= 512)
                {
                    let mut b = color.to_le_bytes().to_vec();
                    b.extend(eq_db_repos::latin1_encode(&msg));
                    b.push(0);
                    c.queue(eq_rof2::ops::OP_ColoredText, b);
                }
            }
            MobOp::Disconnect => {
                if let Some(c) = self.entity.clients.get_mut(&id) {
                    c.kick("Disconnect");
                }
            }
            MobOp::ChangeTexture(texture) => {
                if let Some(n) = self.entity.npcs.get_mut(&id) {
                    n.texture = texture;
                }
            }
            MobOp::SetCurrentWP(wp) => {
                if let Some(n) = self.entity.npcs.get_mut(&id) {
                    n.wp.cur_wp = wp;
                }
            }
            MobOp::ResumeWandering => {
                self.resume_wandering(id);
            }
            MobOp::NavigateTo { x, y, z, run } => {
                let Some(zone) = self.zone.as_mut() else {
                    return;
                };
                let sp = &mut zone.spawns;
                let mut updates = vec![];
                let mut ctx = crate::movement::Ctx {
                    map: sp.map.as_ref(),
                    water: sp.water.as_ref(),
                    pathing: sp.pathing.as_mut(),
                    rules: &self.rules,
                    frame_time: sp.frame_time,
                    now: crate::timer::current_time64(),
                    out: &mut updates,
                };
                if let Some(n) = self.entity.npcs.get_mut(&id) {
                    let run = run.unwrap_or(n.is_running);
                    let m = if run {
                        crate::movement::Mode::Running
                    } else {
                        crate::movement::Mode::Walking
                    };
                    crate::movement::navigate_to(&mut ctx, n, x, y, z, m);
                }
                self.deliver_updates(updates);
            }
            MobOp::BuffFadeBySpell(spell) => self.buff_fade_by_spell_id(id, spell),
            MobOp::ChangeRace(race) => {
                if let Some(m) = self.mob_mut(id) {
                    m.race = race;
                }
            }
            MobOp::ChangeGender(gender) => {
                if let Some(m) = self.mob_mut(id) {
                    m.gender = gender;
                }
            }
            // Mob::BuffFadeAll
            MobOp::BuffFadeAll => {
                let slots: Vec<usize> = self
                    .entity
                    .mob_ref(id)
                    .map(|m| {
                        m.buffs
                            .slots
                            .iter()
                            .enumerate()
                            .filter_map(|(i, b)| b.as_ref().map(|_| i))
                            .collect()
                    })
                    .unwrap_or_default();
                for slot in slots {
                    self.fade_spell_buff(id, slot);
                }
            }
            MobOp::SetRoambox {
                distance,
                max_x,
                min_x,
                max_y,
                min_y,
                delay,
                min_delay,
            } => {
                if let Some(n) = self.entity.npcs.get_mut(&id) {
                    let r = &mut n.roambox;
                    r.distance = distance;
                    r.max_x = max_x;
                    r.min_x = min_x;
                    r.max_y = max_y;
                    r.min_y = min_y;
                    // "this will trigger a recalc"
                    r.dest_x = max_x + 1.0;
                    r.delay = delay;
                    r.min_delay = min_delay;
                }
            }
            MobOp::ProcessSpecialAbilities(text) => {
                // Mob::ProcessSpecialAbilities: the old ones go, the string is read anew
                if let Some(n) = self.entity.npcs.get_mut(&id) {
                    let (special, param) = crate::combat_data::abilities(&text);
                    n.ai.special = special;
                    n.ai.special_param = param;
                    n.sync_special_abilities();
                }
            }
            // Mob::SetTargetable: on a change, SendTargetable to all
            MobOp::SetTargetable(on) => {
                let changed = if let Some(n) = self.entity.npcs.get_mut(&id) {
                    std::mem::replace(&mut n.targetable, on) != on
                } else if let Some(c) = self.entity.clients.get_mut(&id) {
                    std::mem::replace(&mut c.targetable, on) != on
                } else {
                    false
                };
                if changed {
                    let mut b = u32::from(id).to_le_bytes().to_vec();
                    b.extend(u32::from(on).to_le_bytes());
                    self.entity
                        .queue_clients(Some(id), false, eq_rof2::ops::OP_Untargetable, &b);
                }
            }
            MobOp::SetHeading(h) => {
                if let Some(m) = self.entity.mob_mut(id) {
                    m.position[3] = h;
                }
            }
            MobOp::SetNpcFaction(f) => self.quest_set_npc_faction(id, f),
            MobOp::TryMoveAlong { distance, angle } => {
                self.quest_try_move_along(id, distance, angle)
            }
            MobOp::Set { key, args } => self.quest_mob_set(id, key, args),
            // applied by the async dispatch in quest_api.rs
            MobOp::MeleeSkillAttack { .. }
            | MobOp::ProjectileAnimation { .. }
            | MobOp::RangedAttackDmg { .. }
            | MobOp::SpellEffect { .. } => {}
            MobOp::SetGmStatus(_)
            | MobOp::UpdateAdmin(_)
            | MobOp::QuestReadBook { .. }
            | MobOp::ReadBookByName { .. }
            | MobOp::ResetTrade
            | MobOp::ResetAaRank(_)
            | MobOp::GmCommand { .. }
            | MobOp::ShowZoneShardMenu
            | MobOp::UseAugmentContainer(_)
            | MobOp::SetExp { .. }
            | MobOp::SetBindPoint2 { .. } => {}
            MobOp::TranslocateConfirm { caster, spell_id } => {
                self.send_translocate_confirm(id, caster as u16, spell_id);
            }
            MobOp::DialogueWindow(markdown) => self.dialogue_window(id, &markdown),
            MobOp::MoveTo { pos, save_guard } => self.npc_move_to(id, pos, save_guard),
            MobOp::SharedTaskLockEnd { end: false, flag } => self.lock_shared_task(id, flag),
            MobOp::SharedTaskLockEnd { end: true, flag } => {
                let t = self
                    .entity
                    .clients
                    .get(&id)
                    .map_or(crate::tasks::TASKSLOTEMPTY, |c| {
                        c.tasks.active_shared_task.task_id
                    });
                if t != crate::tasks::TASKSLOTEMPTY {
                    self.end_shared_task(id, t, flag);
                }
            }
            MobOp::ShowZoneGlobalLoot => self.show_zone_global_loot(id),
            MobOp::Fling {
                value,
                pos,
                ignore_los,
                clip_through_walls,
                calculate_speed,
            } => {
                if self.entity.npcs.get(&id).is_some_and(|n| n.bot.is_some()) {
                    self.bot_fling(
                        id,
                        value,
                        pos,
                        ignore_los,
                        clip_through_walls,
                        calculate_speed,
                    );
                } else {
                    self.quest_fling(
                        id,
                        value,
                        pos,
                        ignore_los,
                        clip_through_walls,
                        calculate_speed,
                    );
                }
            }
            MobOp::BotEscape => self.bot_escape(id),
            MobOp::BotSpellAnim { target, spell } => self.bot_send_spell_anim(id, target, spell),
            // awaited in `quest_do` (`Bot::BotOrderCampAll` camps every bot at once)
            MobOp::BotCampAll { .. } | MobOp::AddExpCon { .. } => {}
            MobOp::BotCamp { save } => {
                // `Bot::Camp` saves (a database write): the bot's next Process does it
                if let Some(b) = self
                    .entity
                    .npcs
                    .get_mut(&id)
                    .and_then(|n| n.bot.as_deref_mut())
                {
                    b.process.camp = Some(save);
                }
            }
            MobOp::BotSit { sit } => self.bot_set_sitting(id, sit),
            MobOp::BotOwnerMessage(text) => self.bot_owner_message(id, &text),
            MobOp::BotRaidGroupSay(text) => self.bot_raid_group_say(id, &text),
            MobOp::BotSetExpansionBitmask(mask) => self.bot_set_expansion_bitmask(id, mask),
            // awaited in `quest_do` (the item rows are saved and deleted)
            MobOp::BotAddItem { .. } | MobOp::BotRemoveItem(_) => {}
            // awaited in `quest_do` (an item is loaded first)
            MobOp::BotTimer { .. } | MobOp::BotApplySpell { .. } | MobOp::BotReload { .. } => {}
            MobOp::UpdateGroupAas { points, kind } => {
                // Client::UpdateGroupAAs
                if let Some(c) = self.entity.clients.get_mut(&id) {
                    match kind {
                        0 => {
                            c.pp.group_leadership_points =
                                c.pp.group_leadership_points.wrapping_add_signed(points)
                        }
                        1 => {
                            c.pp.raid_leadership_points =
                                c.pp.raid_leadership_points.wrapping_add_signed(points)
                        }
                        _ => {}
                    }
                    crate::leadership::send_leadership_exp_update(c);
                }
            }
            MobOp::FaceTarget(to) => {
                // Mob::FaceTarget: an NPC turns by the movement manager (a client's heading is its
                // own, so a client turning is not ported)
                let target = to
                    .map(|t| t as u16)
                    .or_else(|| self.entity.npcs.get(&id).and_then(|n| n.combat.target));
                let Some(at) = target
                    .and_then(|t| self.entity.mob_ref(t))
                    .map(|m| m.position)
                else {
                    return;
                };
                if let Some(n) = self.entity.npcs.get_mut(&id)
                    && !n.is_boat
                {
                    let h = eq_map::position::calculate_heading_angle_between_positions(
                        n.position[0],
                        n.position[1],
                        at[0],
                        at[1],
                    );
                    if n.position[3] != h {
                        let mode = if n.is_engaged() || n.is_running {
                            crate::movement::Mode::Running
                        } else {
                            crate::movement::Mode::Walking
                        };
                        crate::movement::rotate_to(n, h, mode);
                    }
                }
            }
            MobOp::AddAiSpell {
                priority,
                spell_id,
                kind,
                mana_cost,
                recast_delay,
                resist_adjust,
                min_hp,
                max_hp,
            } => self.quest_add_ai_spell(
                id,
                crate::npc_spells::AiSpell {
                    spell_id,
                    kind,
                    mana_cost: i32::from(mana_cost),
                    recast_delay,
                    priority,
                    resist_adjust: i32::from(resist_adjust),
                    min_hp: i32::from(min_hp),
                    max_hp: i32::from(max_hp),
                    time_cancast: 0,
                },
            ),
            // NPC::RemoveSpellFromNPCList: every entry of the spell goes
            MobOp::RemoveAiSpell(spell_id) => {
                if let Some(ai) = self
                    .entity
                    .npcs
                    .get_mut(&id)
                    .and_then(|n| n.spell_ai.as_mut())
                {
                    ai.spells.retain(|s| s.spell_id != spell_id);
                }
            }
            // Mob::CopyHateList: each entry, with its hate and damage, goes to the other NPC
            MobOp::CopyHateList(to) => {
                let to = to as u16;
                let entries: Vec<(u16, i64, i64)> = self
                    .entity
                    .npcs
                    .get(&id)
                    .map(|n| n.combat.hate.entries().collect())
                    .unwrap_or_default();
                if let Some(t) = self.entity.npcs.get_mut(&to) {
                    // the list yields (id, damage, hate)
                    for (who, damage, hate) in entries {
                        t.combat.add_hate(who, hate, damage, false);
                    }
                }
            }
            // Mob::SetInvisible
            MobOp::SetInvisible(state) => {
                if state == 0 {
                    if let Some(m) = self.entity.mob_mut(id) {
                        (m.nobuff_invisible, m.invisible) = (0, 0);
                        (m.invisible_undead, m.invisible_animals) = (0, 0);
                    }
                    // AppearanceType::Invisibility
                    self.send_appearance(id, 3, 0, true);
                } else {
                    if let Some(m) = self.entity.mob_mut(id) {
                        m.nobuff_invisible = state;
                    }
                    self.calc_invisible_levels(id);
                    let now = self.entity.mob_ref(id).map_or(0, |m| m.invisible);
                    self.send_appearance(id, 3, u32::from(now), true);
                }
            }
            MobOp::BuffFadeByEffect { effect, skip } => self.buff_fade_by_effect(id, effect, skip),
            MobOp::SetGm(on) => {
                // Client::SetGM (the save is left to the next autosave)
                if let Some(c) = self.entity.clients.get_mut(&id) {
                    c.pp.gm = u8::from(on);
                    c.items.inv.set_gm_inventory(on);
                    c.message(
                        crate::inventory::chat_color::WHITE,
                        &format!(
                            "You are {} flagged as a GM.",
                            if on { "now" } else { "no longer" }
                        ),
                    );
                    // AppearanceType::GM = 20
                    self.send_appearance(id, 20, u32::from(on), true);
                    self.client_update_who(id, 0);
                }
            }
            MobOp::SetWaypointPause => {
                if let Some(z) = self.zone.as_mut()
                    && let Some(n) = self.entity.npcs.get_mut(&id)
                {
                    crate::movement::set_waypoint_pause(n, z.spawns.random.as_mut());
                }
            }
            MobOp::SetNpcAggro(on) => {
                if let Some(n) = self.entity.npcs.get_mut(&id) {
                    n.npc_aggro = on;
                }
            }
            MobOp::AppearanceEffect { parms, to } => {
                let to = to.map(|c| c as u16);
                self.send_appearance_effects(id, parms, [0; 5], [0; 5], to);
            }
            MobOp::FilteredMessageClose {
                skip_sender,
                dist,
                typ,
                filter,
                text,
            } => {
                if let Some(f) = filter_index(filter) {
                    self.filtered_message_close(id, skip_sender, dist, typ, f, &text);
                }
            }
            // Client::FilteredMessage; a filter past the client's list is not shown (the C++ reads past it)
            MobOp::FilteredMessage {
                sender,
                typ,
                filter,
                text,
            } => {
                if let Some(f) = filter_index(filter) {
                    let sender = (sender != 0).then_some(sender as u16);
                    self.filtered_message(id, sender, typ, f, &text);
                }
            }
            // Client::SendWebLink: the site, its NUL and one more (sizeof(Weblink_Struct) + len)
            MobOp::WebLink(site) => {
                if let Some(c) = self.entity.clients.get_mut(&id) {
                    let mut d = site.into_bytes();
                    d.extend([0, 0]);
                    c.queue(eq_rof2::ops::OP_Weblink, d);
                }
            }
            MobOp::FlyMode(mode) => {
                // AppearanceType::FlyMode (an int: a negative mode goes out as its two's complement)
                self.send_appearance(id, 19, mode as i32 as u32, true);
                if let Some(n) = self.entity.npcs.get_mut(&id) {
                    n.flymode = mode;
                } else if let Some(c) = self.entity.clients.get_mut(&id) {
                    c.flymode = mode as u8;
                }
            }
            // Mob::SetFlyMode
            MobOp::SetFlyMode(mode) => {
                if let Some(n) = self.entity.npcs.get_mut(&id) {
                    n.flymode = mode;
                    // AppearanceType::FlyMode
                    self.send_appearance(id, 19, mode as u32, true);
                }
            }
            MobOp::SetHate {
                target,
                hate,
                damage,
            } => {
                if let Some(n) = self.entity.npcs.get_mut(&id) {
                    n.combat.hate.set_amounts(target as u16, hate, damage);
                }
            }
            MobOp::HealDamage { amount, caster: _ } => {
                // Mob::HealDamage: what fits under the maximum (the heal messages are not sent)
                if let Some((cur, max)) = self.mob_hp(id) {
                    self.heal_exact(
                        id,
                        i64::try_from(amount)
                            .unwrap_or(i64::MAX)
                            .min((max - cur).max(0)),
                    );
                }
            }
            MobOp::MarkCompass { pos, count } => {
                // Client::MarkSingleCompassLoc: remembered, then the whole compass goes out again
                let Some(char_id) = self.entity.clients.get_mut(&id).map(|c| {
                    c.quest_compass = (count != 0).then_some(pos);
                    c.character_id
                }) else {
                    return;
                };
                let quest = self.entity.clients[&id].quest_compass;
                let p = self.dz_compass_packet(char_id, quest);
                if let Some(c) = self.entity.clients.get_mut(&id) {
                    c.queue(eq_rof2::ops::OP_DzCompass, p);
                }
            }
            MobOp::AreaRegen { which, value } => {
                // Client::EnableAreaHPRegen, Client::EnableAreaManaRegen, Client::EnableAreaEndRegen,
                // Client::EnableAreaRegens, Client::DisableAreaHPRegen, Client::DisableAreaManaRegen,
                // Client::DisableAreaEndRegen, Client::DisableAreaRegens: the appearance types 35 (HP), 36 (mana),
                // 37 (endurance) carry the value per mille, and the client keeps the multiplier for its server
                // side regen
                let v = value.map_or(1000, |v| v as u32);
                for (i, typ) in [35u16, 36, 37].into_iter().enumerate() {
                    if which == 3 || usize::from(which) == i {
                        // the multiplier the server's own regen uses (Calc*Regen)
                        if let Some(c) = self.entity.clients.get_mut(&id) {
                            c.vitals.area_regen[i] = value.map_or(1.0, |v| v as f32 * 0.001);
                        }
                        let mut sa: crate::structs::emu::SpawnAppearance_Struct =
                            crate::pod::zeroed();
                        (sa.spawn_id, sa.r#type, sa.parameter) = (id, typ, v);
                        if let Some(c) = self.entity.clients.get_mut(&id) {
                            c.queue(eq_rof2::ops::OP_SpawnAppearance, crate::pod::to_vec(&sa));
                        }
                    }
                }
            }
            MobOp::BuffFade(kind) => {
                use eq_quest_lua::BuffFadeKind as K;
                let slots: Vec<(usize, u16, u16)> = self
                    .entity
                    .mob_ref(id)
                    .map(|m| {
                        m.buffs
                            .slots
                            .iter()
                            .enumerate()
                            .filter_map(|(i, b)| b.as_ref().map(|b| (i, b.row.spell_id, b.caster)))
                            .collect()
                    })
                    .unwrap_or_default();
                for (slot, spell, caster) in slots {
                    let Some(entry) = self.spells.get(spell) else {
                        continue;
                    };
                    let beneficial = entry.is_beneficial();
                    // IsBardSong: a class level below 255 for the bard and no discipline
                    let song = entry.formula.classes[7] < u8::MAX
                        && !self.rules.f().is_discipline(spell, &entry.formula);
                    let hit = match kind {
                        K::Slot(s) | K::SlotNoRecalc(s) => s as usize == slot,
                        // Mob::BuffFadeBeneficial
                        K::Beneficial => beneficial,
                        // Mob::BuffFadeDetrimental
                        K::Detrimental => !beneficial,
                        // Mob::BuffFadeDetrimentalByCaster
                        K::DetrimentalByCaster(c) => !beneficial && u32::from(caster) == c,
                        // Mob::BuffFadeSongs
                        K::Songs => song,
                    };
                    if hit {
                        self.fade_spell_buff_recalc(id, slot, !matches!(kind, K::SlotNoRecalc(_)));
                    }
                }
            }
            // Client::MessageString(type, string_id, distance): to the client, or to the clients near it
            MobOp::MessageString {
                typ,
                string_id,
                distance,
            } => {
                if self.entity.clients.contains_key(&id) {
                    if distance > 0 {
                        let mut b = string_id.to_le_bytes().to_vec();
                        b.extend(typ.to_le_bytes());
                        b.extend(0u32.to_le_bytes());
                        self.entity.queue_close_clients(
                            id,
                            false,
                            distance as f32,
                            eq_rof2::ops::OP_SimpleMessage,
                            &b,
                        );
                    } else if let Some(c) = self.entity.clients.get_mut(&id) {
                        c.message_string(typ, string_id);
                    }
                }
            }
            MobOp::SetDisableMelee(on) => {
                if let Some(m) = self.entity.mob_mut(id) {
                    m.combat.melee_disabled = on;
                }
            }
            // Mob::AddNimbusEffect / Mob::RemoveNimbusEffect: the first free nimbus slot, then OP_AddNimbusEffect to the clients
            // Mob::SetNimbusEffect (add)
            MobOp::Nimbus { effect, add } => {
                if let Some(m) = self.entity.mob_mut(id) {
                    if add {
                        m.combat.set_nimbus_effect(effect as u32);
                    } else {
                        m.combat.clear_nimbus_effect(effect as u32);
                    }
                }
                self.send_nimbus(id, effect as u32, add);
            }
            // Mob::RemoveAllNimbusEffects
            MobOp::RemoveAllNimbus => {
                let all = self
                    .entity
                    .mob_mut(id)
                    .map(|m| std::mem::take(&mut m.combat.nimbus));
                for e in all.into_iter().flatten() {
                    self.send_nimbus(id, e, false);
                }
            }
            MobOp::SetInvul(on) => {
                if let Some(n) = self.entity.npcs.get_mut(&id) {
                    n.invulnerable = on;
                } else if let Some(c) = self.entity.clients.get_mut(&id) {
                    // a client's `Mob::invulnerable` is the flag the GM command sets (`gminvul`)
                    c.gminvul = on;
                }
            }
            MobOp::SetBaseRace(race) => {
                if let Some(c) = self.entity.clients.get_mut(&id) {
                    c.pp.race = u32::from(race);
                }
            }
            MobOp::SetDeity(deity) => {
                if let Some(c) = self.entity.clients.get_mut(&id) {
                    c.pp.deity = deity;
                    c.mob.deity = deity;
                }
            }
            // the async ones are run by `apply_action` before this
            MobOp::AddDzLockout { .. }
            | MobOp::Kill
            | MobOp::Damage { .. }
            | MobOp::DamageArea { .. }
            | MobOp::ClientSave
            | MobOp::NukeItem { .. }
            | MobOp::AltCurrencyAdd { .. }
            | MobOp::AltCurrencySet { .. } => {}
            MobOp::MerchantOpen(open) => {
                if let Some(n) = self.entity.npcs.get_mut(&id) {
                    n.merchant_open = open;
                }
            }
            MobOp::SetTarget(target) => {
                let t = u16::try_from(target).ok().filter(|&t| t != 0);
                if let Some(n) = self.entity.npcs.get_mut(&id) {
                    // (`NPC::SetTarget`: nothing for the target it has already, npc.cpp:533-538)
                    if n.combat.target != t {
                        n.combat.target = t;
                        n.try_depop_target_locked();
                    }
                } else if let Some(c) = self.entity.clients.get_mut(&id) {
                    c.combat.target = t;
                }
            }
            MobOp::StopWandering => {
                // NPC::StopWandering: off the grid, standing
                if let Some(n) = self.entity.npcs.get_mut(&id) {
                    n.wp.roamer = false;
                    n.wp.grid = 0;
                    crate::movement::stop_navigation(n);
                }
            }
            MobOp::SaveGuardSpot { pos, clear } => {
                let Some(n) = self.entity.npcs.get_mut(&id) else {
                    return;
                };
                n.guard_point = match (pos, clear) {
                    (Some(p), _) => p,
                    (None, true) => [0.0; 4],
                    (None, false) => n.position,
                };
                if !clear && n.guard_point[3] == 0.0 {
                    // "hack to make IsGuarding simpler"
                    n.guard_point[3] = 0.0001;
                }
            }
            MobOp::SetBodyType {
                bodytype,
                overwrite_orig,
            } => self.set_body_type(id, bodytype, overwrite_orig),
            MobOp::SetRace(race) => {
                self.send_illusion(
                    id,
                    &crate::illusion::Appearance {
                        race_id: race,
                        ..Default::default()
                    },
                );
            }
            MobOp::SetTexture(texture) => {
                let race = self
                    .entity
                    .npcs
                    .get(&id)
                    .map(|n| n.race)
                    .or_else(|| self.entity.clients.get(&id).map(|c| c.race));
                if let Some(race) = race {
                    self.send_illusion(
                        id,
                        &crate::illusion::Appearance {
                            race_id: race,
                            texture,
                            ..Default::default()
                        },
                    );
                }
            }
            MobOp::ChangeSize { size, unrestricted } => {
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
                // AppearanceType::Size
                self.send_appearance(id, 29, s as u32, true);
            }
        }
    }

    /// What a script changes about a door (`Lua_Door`), found by its `GetDoorID`
    pub(crate) fn quest_door_op(&mut self, door_id: u32, op: eq_quest_lua::DoorOp) {
        use eq_quest_lua::DoorOp;
        let Some(d) = self
            .entity
            .doors
            .values_mut()
            .find(|d| u32::from(d.door_id) == door_id)
        else {
            return;
        };
        let mut respawn = false;
        let packet = match op {
            // saved by the async dispatch in quest_api.rs
            DoorOp::CreateDatabaseEntry => None,
            DoorOp::SetLockPick(v) => {
                d.row.lockpick = v as i16;
                None
            }
            DoorOp::SetKeyItem(v) => {
                d.row.keyitem = v as i32;
                None
            }
            DoorOp::SetOpenType(v) => {
                d.row.opentype = v as i16;
                None
            }
            DoorOp::SetPos { x, y, z } => {
                d.row.pos_x = x.unwrap_or(d.row.pos_x);
                d.row.pos_y = y.unwrap_or(d.row.pos_y);
                d.row.pos_z = z.unwrap_or(d.row.pos_z);
                respawn = true;
                None
            }
            DoorOp::SetHeading(v) => {
                d.row.heading = v;
                respawn = true;
                None
            }
            DoorOp::SetSize(v) => {
                d.row.size = v as u16;
                respawn = true;
                None
            }
            DoorOp::SetIncline(v) => {
                d.row.incline = v;
                respawn = true;
                None
            }
            DoorOp::SetName(v) => {
                d.row.name = v;
                respawn = true;
                None
            }
            DoorOp::SetInvertState(v) => {
                d.row.invert_state = v;
                respawn = true;
                None
            }
            DoorOp::SetNoKeyring(v) => {
                d.row.nokeyring = v;
                None
            }
            DoorOp::SetDisableTimer(v) => {
                d.row.disable_timer = i8::from(v);
                None
            }
            DoorOp::ForceOpen { alt, .. } => Some(d.force_open(alt)),
            DoorOp::ForceClose { alt, .. } => Some(d.force_close(alt)),
        };
        if let Some(p) = packet {
            self.entity
                .queue_clients(None, false, eq_rof2::ops::OP_MoveDoor, &p);
        }
        if respawn {
            // EntityList::DespawnAllDoors, then RespawnAllDoors
            self.entity
                .queue_clients(None, false, eq_rof2::ops::OP_RemoveAllDoors, &[]);
            if let Some(p) = self.make_door_spawn_packet() {
                self.entity
                    .queue_clients(None, false, eq_rof2::ops::OP_SpawnDoor, &p);
            }
        }
    }

    /// QuestManager::UpdateSpawnTimer: the respawn row, and the running timer of a point whose NPC is
    /// down (the other zones are not told: this world server has no ServerOP_UpdateSpawn)
    pub(crate) async fn quest_update_spawn_timer(&mut self, spawn2_id: u32, ms: u32) {
        self.update_respawn_time(spawn2_id, ms / 1000).await;
        if let Some(z) = self.zone.as_mut()
            && let Some(s) = z
                .spawns
                .spawn2_list
                .iter_mut()
                .find(|s| s.spawn2_id == spawn2_id)
            && s.npc.is_none()
        {
            s.timer.start(ms);
        }
    }

    /// `Mob::CloneAppearance(other, clone_name)`: the other's look as an illusion, then each of its nine slots
    /// worn here (its material and color), and with clone_name its clean name as a temporary one. An NPC clone
    /// takes the other NPC's primary and secondary skills, or a client's secondary weapon's skill for both
    /// (`ConvertItemTypeToSkillID(GetEquipmentType(weaponSecondary))`, as upstream does for the primary too).
    fn clone_appearance(&mut self, id: u16, other: u16, clone_name: bool) {
        let (Some(cur), Some(b)) = (self.illusion_cur(other), self.entity.mob_ref(other)) else {
            return;
        };
        let a = crate::illusion::Appearance {
            beard: cur.beard,
            beard_color: cur.beard_color,
            drakkin_details: cur.details,
            drakkin_heritage: cur.heritage,
            drakkin_tattoo: cur.tattoo,
            eye_color_one: cur.eye1,
            eye_color_two: cur.eye2,
            face: cur.face,
            gender_id: b.gender,
            hair: cur.hair,
            hair_color: cur.hair_color,
            helmet_texture: cur.helm,
            race_id: b.race,
            size: b.size,
            texture: cur.texture,
            ..Default::default()
        };
        self.send_illusion(id, &a);
        for slot in 0..9u8 {
            let at = [f64::from(slot), 0.0];
            // the armour slots of anyone but a client: the textures and GetArmorTint, not what is worn (mob.cpp:8298)
            let armor = slot <= 6 && !self.entity.clients.contains_key(&other);
            let (material, color) = if armor {
                let m = if slot == 0 {
                    a.helmet_texture
                } else {
                    a.texture
                };
                let tint = self.quest_mob_get(other, "GetArmorTint", at);
                (f64::from(m), tint.unwrap_or(0.0))
            } else {
                let m = self.quest_mob_get(other, "GetEquipmentMaterial", at);
                let c = self.quest_mob_get(other, "GetEquipmentColor", at);
                (m.unwrap_or(0.0), c.unwrap_or(0.0))
            };
            self.quest_mob_set(id, "WearChange", [f64::from(slot), material, color, 0.0]);
        }
        let skills = if let Some(o) = self.entity.npcs.get(&other) {
            Some((o.npc_type.combat.skill, o.npc_type.combat.secondary_skill))
        } else {
            // Mob::GetEquipmentType: the client's weapon's type, a two hand blunt without one
            self.entity.clients.get(&other).map(|c| {
                let t = crate::combat::weapon(c, crate::procs::SLOT_SECONDARY)
                    .map_or(4, |i| i.item.ItemType);
                let s = convert_item_type_to_skill_id(t);
                (s, s)
            })
        };
        if let (Some((p, sec)), Some(n)) = (skills, self.entity.npcs.get_mut(&id)) {
            let c = &mut std::sync::Arc::make_mut(&mut n.npc_type).combat;
            (c.skill, c.secondary_skill) = (p, sec);
        }
        if clone_name {
            let name = self.clean_name_s(other);
            self.quest_temp_name(id, Some(name));
        }
    }

    /// Mob::TempName: a new name (or the original one back) made unique, sent to every client. A client's
    /// original name is its `pp.name` (the saved identity is never touched).
    pub(crate) fn quest_temp_name(&mut self, id: u16, new: Option<String>) {
        let (old, orig) = if let Some(n) = self.entity.npcs.get(&id) {
            let orig = if n.orig_name.is_empty() {
                n.name.clone()
            } else {
                n.orig_name.clone()
            };
            (n.name.clone(), orig)
        } else if let Some(c) = self.entity.clients.get(&id) {
            (c.name.clone(), crate::pod::cstr(&c.pp.name))
        } else {
            return;
        };
        let base = match &new {
            Some(s) => s.as_bytes().to_vec(),
            None => crate::quest::clean_mob_name(&String::from_utf8_lossy(&orig)).into_bytes(),
        };
        let base: Vec<u8> = base.into_iter().take(63).collect();
        let name = {
            let plain = remove_numbers(&base);
            let others = self
                .entity
                .npcs
                .values()
                .map(|n| n.name.as_slice())
                .chain(self.entity.clients.values().map(|c| c.name.as_slice()));
            make_name_unique(&plain, others)
        };
        let mut data = vec![0u8; 200];
        data[..old.len().min(63)].copy_from_slice(&old[..old.len().min(63)]);
        data[64..64 + old.len().min(63)].copy_from_slice(&old[..old.len().min(63)]);
        data[128..128 + name.len().min(63)].copy_from_slice(&name[..name.len().min(63)]);
        data[196] = 1;
        self.entity
            .queue_clients(Some(id), false, eq_rof2::ops::OP_MobRename, &data);
        if let Some(n) = self.entity.npcs.get_mut(&id) {
            if n.orig_name.is_empty() {
                n.orig_name = old;
            }
            if new.is_none() {
                n.orig_name.clear();
            }
            n.name = name;
        } else if let Some(c) = self.entity.clients.get_mut(&id) {
            c.name = name;
        }
    }

    /// EntityList::MessageClose(sender, skip_sender, dist, type, message)
    pub(crate) fn quest_message_close(
        &mut self,
        sender: u16,
        skip_sender: bool,
        dist: f32,
        ty: u32,
        msg: &str,
    ) {
        let pos = if let Some(n) = self.entity.npcs.get(&sender) {
            n.position
        } else if let Some(c) = self.entity.clients.get(&sender) {
            c.position
        } else {
            return;
        };
        let d2 = dist * dist;
        for (&cid, c) in self.entity.clients.iter_mut() {
            let (dx, dy, dz) = (
                c.position[0] - pos[0],
                c.position[1] - pos[1],
                c.position[2] - pos[2],
            );
            if dx * dx + dy * dy + dz * dz <= d2 && !(skip_sender && cid == sender) {
                c.message(ty, msg);
            }
        }
    }

    /// Client::SetGMStatus: a changed status is saved to the account (ZoneDatabase::UpdateGMStatus),
    /// then read back.
    pub(crate) async fn quest_set_gm_status(&mut self, id: u16, status: i32) {
        let Some(c) = self.entity.clients.get(&id) else {
            return;
        };
        if i32::from(c.admin) == status {
            return;
        }
        let mut a = self.gap_b_account(c.account_id).await;
        if a.id != 0 {
            a.status = status;
            self.gap_b_update_account(&a).await;
        }
        self.quest_update_admin(id, true).await;
    }

    /// Client::UpdateAdmin: the status is read again from the account (Database::GetAccountStatus,
    /// which ends a suspension that ran out) and the who entry sent to world. Not ported: the
    /// PetitionList::UpdateGMQueue resend, as the port keeps no petition list in memory.
    pub(crate) async fn quest_update_admin(&mut self, id: u16, from_db: bool) {
        let Some(account_id) = self.entity.clients.get(&id).map(|c| c.account_id) else {
            return;
        };
        if from_db {
            let mut a = self.gap_b_account(account_id).await;
            if a.suspendeduntil > 0 && a.suspendeduntil < crate::instances::unix_now() as i64 {
                a.status = 0;
                a.suspendeduntil = 0;
                a.suspend_reason.clear();
                self.gap_b_update_account(&a).await;
            }
            let Some(c) = self.entity.clients.get_mut(&id) else {
                return;
            };
            let before = c.admin;
            c.admin = a.status as i16;
            if before == c.admin {
                return;
            }
        }
        self.client_update_who(id, 0);
    }

    /// Client::QuestReadBook: the text goes to a new book window (none for an empty text).
    pub(crate) fn quest_send_book(&mut self, id: u16, ty: u8, text: Vec<u8>) {
        if text.first().is_none_or(|&b| b == 0) {
            return;
        }
        // BookText_Struct {window 0xFF, type, invslot 0, target_id 0, can_cast 0, can_scribe 0, booktext}
        let mut p = vec![0xFF, ty, 0, 0, 0, 0, 0, 0, 0, 0];
        p.extend(text);
        p.push(0);
        if let Some(c) = self.entity.clients.get_mut(&id) {
            c.queue(eq_rof2::ops::OP_ReadBook, p);
        }
    }

    /// Client::ReadBookByName: the book of that name (ContentDb::GetBook), garbled when the
    /// character does not know its language well.
    pub(crate) async fn quest_read_book_by_name(&mut self, id: u16, name: &str, ty: u8) {
        use eq_db_repos::tables::books::Books;
        let db = self.db.clone();
        let w = format!("`name` = '{}' LIMIT 1", eq_db_repos::escape(name));
        let books: Vec<Books> = crate::db::ok(
            async {
                let mut c = db.conn().await?;
                db.repo::<Books>().get_where(&mut c, &w).await
            }
            .await,
            "GetBook",
        );
        let Some(book) = books.into_iter().next() else {
            return;
        };
        let mut text = eq_db_repos::latin1_encode(&book.txtfile);
        if text.is_empty() {
            return;
        }
        // Language::CommonTongue (0) to Unknown27, Language::MaxValue 100
        if (0..=27).contains(&book.language) {
            let known = self
                .entity
                .clients
                .get(&id)
                .map_or(100, |c| c.pp.languages[book.language as usize]);
            if known < 100 {
                self.garble_message(&mut text, 100 - known);
            }
        }
        self.quest_send_book(id, ty, text);
    }

    /// Client::ResetTrade: the trade coin goes back to the purse (AddMoneyToPP) and the trade
    /// slot items to the inventory. Unlike the C++ the trade coin is cleared too, so a trade that
    /// still completes cannot hand the same coin over again.
    pub(crate) async fn quest_reset_trade(&mut self, id: u16) {
        let Some(c) = self.entity.clients.get_mut(&id) else {
            return;
        };
        let [copper, silver, gold, platinum] = std::mem::take(&mut c.trade.coin);
        let coin = crate::loot::Coin {
            copper,
            silver,
            gold,
            platinum,
        };
        self.add_money_to_pp(id, coin).await;
        self.trade_return_items(id).await;
    }

    /// Client::SendGMCommand: command_dispatch as if the client typed it. The boxed future breaks
    /// the type cycle of a command that raises a quest event that sends a command.
    pub(crate) fn quest_gm_command(
        &mut self,
        id: u16,
        message: Vec<u8>,
        ignore_status: bool,
    ) -> crate::hooks::Fut<'_, ()> {
        Box::pin(async move {
            self.command_dispatch(id, &message, ignore_status).await;
        })
    }

    /// Client::Fling: levitation ends, then with the spot in sight (or ignore_los) the client is thrown
    /// there (OP_Fling, fling_struct).
    pub(crate) fn quest_fling(
        &mut self,
        id: u16,
        value: f32,
        pos: [f32; 3],
        ignore_los: bool,
        clip_through_walls: bool,
        calculate_speed: bool,
    ) {
        // SpellEffect::Levitate
        self.buff_fade_by_effect(id, 57, None);
        let to = eq_quest_lua::LosTarget::Loc { pos, size: 6.0 };
        if !ignore_los && !self.quest_check_los(id, to) {
            return;
        }
        let Some(c) = self.entity.clients.get_mut(&id) else {
            return;
        };
        let b = fling_packet(c.position, value, pos, clip_through_walls, calculate_speed);
        c.queue(eq_rof2::ops::OP_Fling, b);
    }

    /// Client::SetEXP(source, set_exp, set_aaxp, isrezzexp): the gain or loss message, the
    /// ability points the AA experience is worth, then the level, the cap and the bar
    /// (`death::finish_set_exp`). Not ported: QueryServ's AA rate.
    pub(crate) async fn client_set_exp_and_aa(
        &mut self,
        id: u16,
        source: u8,
        set_exp: u64,
        set_aaxp: u64,
        rez: bool,
    ) {
        const CHAT_EXPERIENCE: u32 = 334;
        const YELLOW: u32 = 15;
        const RED: u32 = 13;
        const REZ_REGAIN: u32 = 289;
        let show = self.rules.i("Character:ShowExpValues");
        let (data, rules) = (&self.combat_data, &self.rules);
        let Some(c) = self.entity.clients.get_mut(&id) else {
            return;
        };
        let m = crate::combat::client_mob(c, data, rules);
        let (set_exp, set_aaxp) = crate::death::mod_set_exp(
            rules,
            &m,
            source,
            (u64::from(c.pp.exp), set_exp),
            (u64::from(c.pp.expAA), set_aaxp),
            rez,
        );
        let (f, r) = (rules.f(), &rules.formula);
        let required = u64::from(f.required_aa_experience(&m, r));
        if required == 0 || f.exp_for_level(&m, r, u16::from(c.level)) == u32::MAX {
            c.message(RED, "Error in Client::SetEXP. EXP not set.");
            return;
        }
        let (old_level, old_exp) = (c.level, c.pp.exp);
        let (cur, cur_aa) = (u64::from(c.pp.exp), u64::from(c.pp.expAA));
        let span = f
            .exp_for_level(&m, r, u16::from(c.level) + 1)
            .wrapping_sub(f.exp_for_level(&m, r, u16::from(c.level)));
        let mut gain_message = false;
        if set_exp + set_aaxp > cur + cur_aa {
            let (gained, aa_gained) = (set_exp.wrapping_sub(cur), set_aaxp.wrapping_sub(cur_aa));
            if rez {
                let (amount, percent) = crate::quest::exp_amount_texts(
                    show,
                    gained,
                    aa_gained,
                    gained as f32 / span as f32 * 100.0,
                    aa_gained as f32 / rules.i("AA:ExpPerPoint") as f32 * 100.0,
                );
                if show > 0 {
                    let t = format!("You regain {amount} experience from resurrection. {percent}");
                    c.message(CHAT_EXPERIENCE, &t);
                } else {
                    c.message_string(CHAT_EXPERIENCE, REZ_REGAIN);
                }
            } else {
                // the group / raid / solo message goes out below (send_exp_message)
                c.combat.exp_gain = Some((gained, aa_gained));
                gain_message = true;
            }
            // ProcessEvolvingItem(exp_gained, npc)
            c.evolve_exp_gain = Some(gained);
        } else if set_exp + set_aaxp < cur + cur_aa {
            let lost = cur.wrapping_sub(set_exp);
            let pct = lost as f32 / span as f32 * 100.0;
            let t = match show {
                1 if lost > 0 => format!("You have lost {} experience.", lost as i32),
                2 if lost > 0 => format!("You have lost {} experience. ({pct:.3}%)", lost as i32),
                _ => "You have lost experience.".into(),
            };
            c.message(YELLOW, &t);
        }
        // exp.cpp:613-671: the gain message comes before the points, the level and the GM line
        if gain_message {
            self.send_exp_message(id);
        }
        let (data, rules) = (&self.combat_data, &self.rules);
        let Some(c) = self.entity.clients.get_mut(&id) else {
            return;
        };
        let mut aaxp = set_aaxp;
        if aaxp >= required {
            let last = c.pp.aapoints;
            let mut points = aaxp / required;
            // only up to the point cap, like a kill; the rest stays banked
            let cap = rules.i("AA:UnusedAAPointCap");
            if cap >= 0 {
                points = points.min((cap as u64).saturating_sub(u64::from(last)));
            }
            aaxp -= required * points;
            c.pp.aapoints = (points as u32).wrapping_add(last);
            if points > 0 {
                crate::death::aa_points_gained(c, rules, c.pp.aapoints.wrapping_sub(last));
            }
        }
        if u64::from(c.pp.expAA) != aaxp {
            let change = (aaxp as u32).wrapping_sub(c.pp.expAA);
            c.pending_events
                .push((crate::quest::Event::AaExpGain, change.to_string()));
        }
        c.pp.expAA = aaxp as u32;
        if c.level < 51 {
            c.epp.perAA = 0;
        }
        crate::death::finish_set_exp(c, data, rules, &m, set_exp);
        self.client_exp_changed(id, old_level, old_exp).await;
        self.process_evolve_exp(id, None).await;
        self.flush_client_events(id);
        self.client_save_character_data(id).await;
    }

    /// Client:GetInstrumentMod(spell_id): Mob::GetInstrumentMod, in tenths (10 = no bonus; an unknown
    /// spell reads 10).
    pub(crate) fn quest_instrument_mod(&mut self, id: u16, spell_id: u16) -> Option<f64> {
        // a client's, or a bot's (`Lua_Bot::GetInstrumentMod` is `Mob::GetInstrumentMod`)
        if !self.entity.clients.contains_key(&id)
            && !self.entity.npcs.get(&id).is_some_and(|n| n.bot.is_some())
        {
            return None;
        }
        let Some(s) = self.spells.get(spell_id).cloned() else {
            return Some(10.0);
        };
        Some(f64::from(self.instrument_mod(id, &s)))
    }

    /// Client::CalcEXP(consider_level, ignore_modifiers): the experience of a kill of the client's
    /// level (0xFF: no con scaling).
    pub(crate) fn quest_calc_exp(&self, id: u16, con: u8, ignore_mods: bool) -> Option<f64> {
        let c = self.entity.clients.get(&id)?;
        let zone = self.zone.as_ref()?;
        let base = eq_formulas::exp::ExpZone {
            zone_exp_multiplier: zone.newzone_data.zone_exp_multiplier,
            hotzone: zone.is_hotzone,
            exp_modifier: c.exp_mod.1,
            aa_exp_modifier: c.exp_mod.0,
            ..Default::default()
        };
        let z = zone.exp_zone(&base, c.level);
        let m = crate::combat::client_mob(c, &self.combat_data, &self.rules);
        let exp = self
            .rules
            .f()
            .calc_exp(&m, &self.rules.formula, &z, con, ignore_mods);
        Some(exp as f64)
    }
}

/// `Mob::ConvertItemTypeToSkillID`: the skill of a weapon type (a shield bashes; anything else is hand to hand)
fn convert_item_type_to_skill_id(item_type: u8) -> usize {
    match item_type {
        0 => 1,
        1 => 3,
        2 => 36,
        35 => 77,
        3 => 0,
        4 => 2,
        5 => 7,
        7 | 19 => 51,
        8 => 10,
        _ => 28,
    }
}

/// The `fling_struct` of `Client::Fling` and `Bot::Fling`: {collision, travel_time -1, unk3 1, disable_fall_damage 1,
/// pad[2], speed_z, new_y, new_x, new_z}; with `calculate_speed` the speed comes from the distance and the climb.
pub(crate) fn fling_packet(
    from: [f32; 4],
    value: f32,
    pos: [f32; 3],
    clip_through_walls: bool,
    calculate_speed: bool,
) -> Vec<u8> {
    let speed = if calculate_speed {
        let d = (pos[0] - from[0])
            .hypot(pos[1] - from[1])
            .hypot(pos[2] - from[2]);
        let mut speed = 1.0f32;
        let z_diff = pos[2] - from[2];
        if z_diff != 0.0 {
            speed += z_diff.abs() / 12.0;
        }
        (speed + d / 200.0 + 1.0).abs()
    } else {
        value
    };
    let mut b = (if clip_through_walls { 0u32 } else { u32::MAX })
        .to_le_bytes()
        .to_vec();
    b.extend((-1i32).to_le_bytes());
    b.extend([1, 1, 0, 0]);
    for v in [speed, pos[1], pos[0], pos[2]] {
        b.extend(v.to_le_bytes());
    }
    b
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;
    use crate::npc::Npc;
    use crate::npc_types::NpcType;

    fn server_with_npc() -> (Server, u16) {
        let (mut s, _) = crate::itest::server(0, crate::itest::dead_db(), vec![]);
        let t = NpcType {
            name: "Guard_Test".into(),
            special_abilities: "1,1^21,1".into(),
            ..Default::default()
        };
        let id = s.add_npc(Npc::new(Arc::new(t), 0, [1.0, 2.0, 3.0, 4.0], None));
        (s, id)
    }

    /// A script that reads right after a write sees it, and what the player receives comes in the script's order:
    /// upstream's calls act inside the call (`Mob::SetHP`, `ChangeSize`, `Say`), the engine used to apply them when
    /// the script returned (DIFF_QUEST.md).
    #[test]
    fn a_script_reads_what_it_just_wrote_and_chats_in_its_own_order() {
        use crate::client::{Client, ClientState, ConnState};
        use crate::quest::{EntRef, Event, Quests};
        let (mut s, npc) = server_with_npc();
        {
            let n = s.entity.npcs.get_mut(&npc).unwrap();
            n.max_hp = 100;
            n.current_hp = 50;
        }
        let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
        c.client_state = ClientState::Connected;
        c.conn_state = ConnState::ClientConnectFinished;
        c.name = b"Hearer".to_vec();
        c.position = [1.0, 2.0, 3.0, 0.0];
        let cid = s.entity.add_client(c);
        let dir = std::env::temp_dir().join(format!("zz_quest_now_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("testzone")).unwrap();
        std::fs::write(
            dir.join("testzone/Guard_Test.lua"),
            "function event_say(e)
               local before = e.self:GetHP()
               e.self:SetHP(5)
               e.self:Say('one ' .. before .. ' ' .. e.self:GetHP())
               e.self:ChangeSize(12)
               e.other:Message(15, 'two ' .. e.self:GetSize())
               e.self:SetEntityVariable('k', 'v')
               e.self:Say('three ' .. e.self:GetEntityVariable('k'))
             end",
        )
        .unwrap();
        s.quests = Some(Quests::start(
            vec![dir.clone()],
            vec![],
            "testzone",
            0,
            s.spells.valid(),
            std::collections::HashMap::new(),
            (2, 0, "Test".into()),
            None,
        ));
        s.quest_event_npc(
            Event::Say,
            npc,
            Some(EntRef::client(u32::from(cid))),
            "hail",
            0,
            &[],
        );
        let lines: Vec<String> = s.entity.clients[&cid]
            .outbox
            .iter()
            .map(|(_, b)| String::from_utf8_lossy(b).to_string())
            .collect();
        let at = |text: &str| lines.iter().position(|l| l.contains(text));
        assert!(
            at("one 50 5").is_some(),
            "SetHP is seen by GetHP in the same event: {lines:?}"
        );
        assert!(
            at("two 12").is_some(),
            "ChangeSize is seen by GetSize: {lines:?}"
        );
        assert!(at("three v").is_some(), "the entity variable: {lines:?}");
        assert!(
            at("one 50 5") < at("two 12") && at("two 12") < at("three v"),
            "the script's order"
        );
        assert_eq!(s.entity.npcs[&npc].current_hp, 5);
        s.quests = None;
        let _ = std::fs::remove_dir_all(dir);
    }

    /// What a script reads of a client's look: the race's size, textures 0xFF, humanoid body type.
    #[test]
    fn a_client_reads_as_a_sized_humanoid_with_no_textures() {
        use crate::client::{Client, ClientState, ConnState};
        let (mut s, _) = server_with_npc();
        let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
        c.client_state = ClientState::Connected;
        c.conn_state = ConnState::ClientConnectFinished;
        c.name = b"Looker".to_vec();
        c.mob.size = 6.0;
        let cid = s.entity.add_client(c);
        let i = &s.snap_all()[&u32::from(cid)];
        assert_eq!(
            (i.size, i.texture, i.helmtexture, i.bodytype),
            (6.0, 255, 255, 1)
        );
        assert_eq!(s.quest_mob_get(cid, "GetBaseSize", [0.0, 0.0]), Some(0.0));
    }

    /// `MOB_SET_ASYNC` holds the keys `quest_mob_set_async` handles itself (plus the ones that raise events).
    #[test]
    fn the_async_set_keys_are_the_arms_of_quest_mob_set_async() {
        let src = include_str!("quest_mob_get.rs");
        let start = src.find("pub async fn quest_mob_set_async").unwrap();
        let end = src[start..]
            .find("_ => self.quest_mob_set(id, key, a),")
            .unwrap()
            + start;
        let mut arms = vec![];
        for l in src[start..end].lines() {
            // an arm of the match: twelve spaces, then the quoted keys joined by `|`
            if l.starts_with("            \"") || l.starts_with("            | \"") {
                let head = l.trim().split("=>").next().unwrap();
                for k in head.split('|') {
                    let k = k.trim().trim_matches('"');
                    if !k.is_empty() && k.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
                        arms.push(k.to_string());
                    }
                }
            }
        }
        for k in &arms {
            assert!(
                crate::quest_api::MOB_SET_ASYNC.contains(&k.as_str()),
                "{k} is an arm of quest_mob_set_async but not in MOB_SET_ASYNC"
            );
        }
        assert!(arms.len() > 80, "the arms were parsed: {}", arms.len());
    }

    /// NPC:AddAISpell / RemoveAISpell (NPC::AddSpellToNPCList / RemoveSpellFromNPCList) and
    /// SetNPCAggro: an invalid spell is ignored, an entry goes to the end of the list, a removal takes
    /// every entry of the spell.
    #[test]
    fn a_script_edits_the_ai_spell_list_and_the_npc_aggro_flag() {
        use eq_db_repos::tables::spells_new::SpellsNew;
        let (mut s, id) = server_with_npc();
        for sid in [900, 901] {
            s.spells
                .insert_for_test(crate::spell_data::SpellData::from_row(
                    SpellsNew::default(),
                    sid,
                ));
        }
        let add = |spell_id: u16, priority: i16| MobOp::AddAiSpell {
            priority,
            spell_id,
            kind: 2,
            mana_cost: -1,
            recast_delay: 5000,
            resist_adjust: 7,
            min_hp: 10,
            max_hp: 90,
        };
        s.quest_mob_op(id, add(65000, 1));
        assert!(
            s.entity.npcs[&id].spell_ai.is_none(),
            "an invalid spell is ignored"
        );
        s.quest_mob_op(id, add(900, 1));
        assert_eq!(
            s.entity.npcs[&id]
                .spell_ai
                .as_ref()
                .unwrap()
                .autocast
                .remaining(),
            14_000,
            "RandomTimer(0, 300) is the 14 s default"
        );
        s.quest_mob_op(id, add(901, 9));
        s.quest_mob_op(id, add(900, 5));
        let list = |s: &Server| -> Vec<(u16, i16)> {
            s.entity.npcs[&id].spell_ai.as_ref().map_or(vec![], |a| {
                a.spells.iter().map(|x| (x.spell_id, x.priority)).collect()
            })
        };
        assert_eq!(
            list(&s),
            [(900, 1), (901, 9), (900, 5)],
            "not sorted, as upstream"
        );
        let e = &s.entity.npcs[&id].spell_ai.as_ref().unwrap().spells[0];
        assert_eq!(
            (
                e.kind,
                e.mana_cost,
                e.recast_delay,
                e.resist_adjust,
                e.min_hp,
                e.max_hp
            ),
            (2, -1, 5000, 7, 10, 90)
        );
        s.quest_mob_op(id, MobOp::RemoveAiSpell(900));
        assert_eq!(list(&s), [(901, 9)]);
        assert!(!s.entity.npcs[&id].npc_aggro);
        s.quest_mob_op(id, MobOp::SetNpcAggro(true));
        assert!(s.entity.npcs[&id].npc_aggro);
    }

    /// Mob:CopyHateList: the entries go to the other NPC with their hate and damage.
    #[test]
    fn copy_hate_list_gives_the_entries_to_another_npc() {
        let (mut s, a) = server_with_npc();
        let b = s.add_npc(Npc::new(
            Arc::new(NpcType {
                name: "Other".into(),
                ..Default::default()
            }),
            0,
            [2.0; 4],
            None,
        ));
        s.entity
            .npcs
            .get_mut(&a)
            .unwrap()
            .combat
            .hate
            .add(900, 50, 7);
        s.entity
            .npcs
            .get_mut(&a)
            .unwrap()
            .combat
            .hate
            .add(901, 5, 0);
        s.quest_mob_op(a, MobOp::CopyHateList(u32::from(b)));
        let got: Vec<_> = s.entity.npcs[&b].combat.hate.entries().collect();
        // (id, damage, hate): the hate 50 and the damage 7 of the first entry arrive as they were
        assert_eq!(got, [(900, 7, 50), (901, 0, 5)]);
    }

    /// Mob:HealDamage heals up to the maximum, SetDisableMelee flags the mob, the nimbus effects fill the three
    /// slots in order and go out one by one.
    #[test]
    fn a_script_heals_flags_melee_and_wears_nimbus_effects() {
        let (mut s, id) = server_with_npc();
        {
            let n = s.entity.npcs.get_mut(&id).unwrap();
            (n.max_hp, n.current_hp) = (100, 40);
        }
        s.quest_mob_op(
            id,
            MobOp::HealDamage {
                amount: 30,
                caster: 0,
            },
        );
        assert_eq!(s.entity.npcs[&id].current_hp, 70);
        s.quest_mob_op(
            id,
            MobOp::HealDamage {
                amount: 1000,
                caster: 0,
            },
        );
        assert_eq!(s.entity.npcs[&id].current_hp, 100);
        s.quest_mob_op(id, MobOp::SetDisableMelee(true));
        assert!(s.entity.npcs[&id].combat.melee_disabled);
        for e in [5, 6, 7, 8] {
            s.quest_mob_op(
                id,
                MobOp::Nimbus {
                    effect: e,
                    add: true,
                },
            );
        }
        assert_eq!(
            s.entity.npcs[&id].combat.nimbus,
            [5, 6, 8],
            "a fourth effect takes the third slot (Mob::SetNimbusEffect)"
        );
        s.quest_mob_op(
            id,
            MobOp::Nimbus {
                effect: 6,
                add: false,
            },
        );
        assert_eq!(s.entity.npcs[&id].combat.nimbus, [5, 0, 8]);
        s.quest_mob_op(id, MobOp::RemoveAllNimbus);
        assert_eq!(s.entity.npcs[&id].combat.nimbus, [0; 3]);
    }

    /// Mob:Damage and Mob:DamageArea*: the target loses the hit points; the area skips the sender, takes the
    /// clients / NPCs by filter and the distance, and a percentage is of each one's own maximum.
    #[tokio::test]
    async fn a_script_damages_one_mob_and_an_area() {
        let (mut s, a) = server_with_npc();
        let mk = |s: &mut Server, pos: [f32; 4]| {
            let id = s.add_npc(Npc::new(Arc::new(NpcType::default()), 0, pos, None));
            let n = s.entity.npcs.get_mut(&id).unwrap();
            (n.max_hp, n.current_hp) = (1000, 1000);
            id
        };
        let near = mk(&mut s, [3.0, 4.0, 0.0, 0.0]);
        let far = mk(&mut s, [300.0, 0.0, 0.0, 0.0]);
        let hp = |s: &Server, id| s.entity.npcs[&id].current_hp;
        s.entity.npcs.get_mut(&a).unwrap().position = [0.0; 4];
        s.quest_damage(a, near, 10, 0xFFFF, 1).await;
        assert_eq!(hp(&s, near), 990);
        // the attacker is on the hurt NPC's hate list with its damage (CommonDamage), so a kill is credited to it
        assert!(
            s.entity.npcs[&near]
                .combat
                .hate
                .entries()
                .any(|(id, dmg, _)| id == a && dmg == 10),
            "the script's attacker is on the hate list"
        );
        // Mob:Damage(.., avoidable, buffslot, buff_tic): the extra arguments are carried and cleared again
        s.quest_do(eq_quest_lua::HostAction::MobOp {
            id: u32::from(near),
            op: MobOp::Damage {
                from: u32::from(a),
                damage: 10,
                spell_id: 0,
                skill: 1,
                avoidable: false,
                buffslot: 2,
                buff_tic: true,
            },
        })
        .await;
        assert_eq!(hp(&s, near), 980);
        assert_eq!(s.damage_opts, None, "the call's flags do not outlive it");
        s.quest_damage_area(a, 10, 10, 2, false).await;
        assert_eq!((hp(&s, near), hp(&s, far)), (970, 1000), "within 10 only");
        s.quest_damage_area(a, 5, 0, 2, true).await;
        assert_eq!(
            (hp(&s, near), hp(&s, far)),
            (920, 950),
            "5% of 1000 (the sender is skipped)"
        );
        s.quest_damage_area(a, 7, 0, 1, false).await;
        assert_eq!((hp(&s, near), hp(&s, far)), (920, 950), "no clients here");
    }

    /// Mob:SetInvisible and Client:SetGM (the flag, the GM inventory and the message).
    #[test]
    fn a_script_sets_invisibility_and_the_gm_flag() {
        use crate::client::{Client, ClientState, ConnState};
        let (mut s, nid) = server_with_npc();
        s.quest_mob_op(nid, MobOp::SetInvisible(3));
        assert_eq!(s.entity.npcs[&nid].mob.invisible, 3);
        assert_eq!(s.entity.npcs[&nid].mob.nobuff_invisible, 3);
        s.quest_mob_op(nid, MobOp::SetInvisible(0));
        assert_eq!(s.entity.npcs[&nid].mob.invisible, 0);
        let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
        c.client_state = ClientState::Connected;
        c.conn_state = ConnState::ClientConnectFinished;
        let cid = s.entity.add_client(c);
        s.quest_mob_op(cid, MobOp::SetGm(true));
        assert_eq!(s.entity.clients[&cid].pp.gm, 1);
        s.quest_mob_op(cid, MobOp::SetGm(false));
        assert_eq!(s.entity.clients[&cid].pp.gm, 0);
    }

    /// Client:SetGMStatus does nothing for the status the client has, else saves it and reads the
    /// account back (here no account row, so status 0 like AccountRepository::FindOne's new entity).
    /// Before, the methods were missing.
    #[tokio::test]
    async fn set_gm_status_reads_the_account_back() {
        use crate::client::{Client, ClientState, ConnState};
        let (mut s, _) = server_with_npc();
        let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
        c.client_state = ClientState::Connected;
        c.conn_state = ConnState::ClientConnectFinished;
        c.admin = 100;
        let cid = s.entity.add_client(c);
        s.quest_set_gm_status(cid, 100).await;
        assert_eq!(s.entity.clients[&cid].admin, 100);
        s.quest_update_admin(cid, false).await;
        assert_eq!(s.entity.clients[&cid].admin, 100);
        s.quest_set_gm_status(cid, 150).await;
        assert_eq!(s.entity.clients[&cid].admin, 0);
    }

    /// Client:QuestReadBook opens a book window with the text; an empty text sends nothing.
    /// Before, the method was missing.
    #[test]
    fn quest_read_book_sends_the_text() {
        use crate::client::{Client, ClientState, ConnState};
        let (mut s, _) = server_with_npc();
        let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
        c.client_state = ClientState::Connected;
        c.conn_state = ConnState::ClientConnectFinished;
        let cid = s.entity.add_client(c);
        s.quest_send_book(cid, 1, Vec::new());
        s.quest_send_book(cid, 1, b"Hi".to_vec());
        let c = s.entity.clients.get_mut(&cid).unwrap();
        let books: Vec<_> = c
            .outbox
            .drain(..)
            .filter(|(op, _)| *op == eq_rof2::ops::OP_ReadBook)
            .collect();
        assert_eq!(books.len(), 1);
        assert_eq!(books[0].1, b"\xff\x01\0\0\0\0\0\0\0\0Hi\0");
    }

    /// Client:ResetTrade puts the trade coin back in the purse and empties the trade coin.
    /// Before, the method was missing.
    #[tokio::test]
    async fn reset_trade_returns_the_coin() {
        use crate::client::{Client, ClientState, ConnState};
        let (mut s, _) = server_with_npc();
        let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
        c.client_state = ClientState::Connected;
        c.conn_state = ConnState::ClientConnectFinished;
        c.pp.platinum = 5;
        c.trade.coin = [1, 2, 3, 4];
        let cid = s.entity.add_client(c);
        s.quest_reset_trade(cid).await;
        let c = &s.entity.clients[&cid];
        assert_eq!(
            (c.pp.copper, c.pp.silver, c.pp.gold, c.pp.platinum),
            (1, 2, 3, 9)
        );
        assert_eq!(c.trade.coin, [0; 4]);
    }

    /// Client:CalcEXP is the kill experience of the client's level: level 10 is 10*10*75*35/10 with
    /// the modifiers off. Before, the method was missing.
    #[test]
    fn calc_exp_is_the_formula() {
        use crate::client::{Client, ClientState, ConnState};
        let (mut s, _) = server_with_npc();
        let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
        c.client_state = ClientState::Connected;
        c.conn_state = ConnState::ClientConnectFinished;
        c.level = 10;
        let cid = s.entity.add_client(c);
        s.zone = Some(crate::zone::Zone::new(
            &s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0,
        ));
        assert_eq!(s.quest_calc_exp(cid, 0xFF, true), Some(26250.0));
    }

    /// Client:CanEnterZone: a zone the store does not have is refused, unless the status may zone
    /// anywhere. Before, the method was missing.
    #[test]
    fn can_enter_zone_from_a_script() {
        use crate::client::{Client, ClientState, ConnState};
        let (mut s, _) = server_with_npc();
        let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
        c.client_state = ClientState::Connected;
        c.conn_state = ConnState::ClientConnectFinished;
        let cid = s.entity.add_client(c);
        s.zone = Some(crate::zone::Zone::new(
            &s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0,
        ));
        assert_eq!(s.quest_mob_get(cid, "CanEnterZone", [0.0, -1.0]), Some(0.0));
        s.entity.clients.get_mut(&cid).unwrap().admin = 255;
        assert_eq!(s.quest_mob_get(cid, "CanEnterZone", [0.0, -1.0]), Some(1.0));
    }

    /// Client:UpdateGroupAAs adds group (0) or raid (1) leadership points and sends the update.
    /// Before, the method was missing.
    #[test]
    fn update_group_aas_adds_leadership_points() {
        use crate::client::{Client, ClientState, ConnState};
        let (mut s, _) = server_with_npc();
        let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
        c.client_state = ClientState::Connected;
        c.conn_state = ConnState::ClientConnectFinished;
        let cid = s.entity.add_client(c);
        s.quest_mob_op(cid, MobOp::UpdateGroupAas { points: 3, kind: 0 });
        s.quest_mob_op(cid, MobOp::UpdateGroupAas { points: 2, kind: 1 });
        s.quest_mob_op(
            cid,
            MobOp::UpdateGroupAas {
                points: -1,
                kind: 0,
            },
        );
        let c = &s.entity.clients[&cid];
        assert_eq!(
            (c.pp.group_leadership_points, c.pp.raid_leadership_points),
            (2, 2)
        );
        let updates = c
            .outbox
            .iter()
            .filter(|(op, _)| *op == eq_rof2::ops::OP_LeadershipExpUpdate)
            .count();
        assert_eq!(updates, 3);
    }

    /// Client:DialogueWindow opens the window for the client. Before, the method was missing.
    #[test]
    fn a_script_opens_a_dialogue_window() {
        use crate::client::{Client, ClientState, ConnState};
        let (mut s, _) = server_with_npc();
        let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
        c.client_state = ClientState::Connected;
        c.conn_state = ConnState::ClientConnectFinished;
        c.data_loaded = true;
        let cid = s.entity.add_client(c);
        s.quest_mob_op(cid, MobOp::DialogueWindow("{y}hi~".into()));
        assert!(
            s.entity.clients[&cid]
                .outbox
                .iter()
                .any(|(op, _)| *op == eq_rof2::ops::OP_OnLevelMessage)
        );
    }

    /// Client:Fling sends the throw; without a map every spot is in sight (CheckLosFN), so both calls throw.
    /// Before, the method was missing.
    #[test]
    fn a_script_flings_a_client() {
        use crate::client::{Client, ClientState, ConnState};
        let (mut s, _) = server_with_npc();
        let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
        c.client_state = ClientState::Connected;
        c.conn_state = ConnState::ClientConnectFinished;
        let cid = s.entity.add_client(c);
        let fling = |ignore_los| MobOp::Fling {
            value: 0.0,
            pos: [0.0, 0.0, 24.0],
            ignore_los,
            clip_through_walls: false,
            calculate_speed: true,
        };
        s.quest_mob_op(cid, fling(false));
        s.quest_mob_op(cid, fling(true));
        let sent: Vec<Vec<u8>> = s.entity.clients[&cid]
            .outbox
            .iter()
            .filter(|(op, _)| *op == eq_rof2::ops::OP_Fling)
            .map(|(_, d)| d.clone())
            .collect();
        assert_eq!(sent.len(), 2);
        let p = &sent[0];
        assert_eq!(p.len(), 28);
        assert_eq!(&p[0..4], &u32::MAX.to_le_bytes());
        // 1 + 24/12 + 24/200 + 1
        let speed = f32::from_le_bytes(p[12..16].try_into().unwrap());
        assert!((speed - 4.12).abs() < 1e-4, "{speed}");
        assert_eq!(f32::from_le_bytes(p[24..28].try_into().unwrap()), 24.0);
    }

    /// Zone:ShowZoneGlobalLoot shows the client the zone's global loot window. Before, the method was missing.
    #[test]
    fn a_script_shows_the_zone_global_loot() {
        use crate::client::{Client, ClientState, ConnState};
        let (mut s, _) = server_with_npc();
        let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
        c.client_state = ClientState::Connected;
        c.conn_state = ConnState::ClientConnectFinished;
        c.data_loaded = true;
        let cid = s.entity.add_client(c);
        s.zone = Some(crate::zone::Zone::new(
            &s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0,
        ));
        s.entity.clients.get_mut(&cid).unwrap().outbox.clear();
        s.quest_mob_op(cid, MobOp::ShowZoneGlobalLoot);
        assert!(!s.entity.clients[&cid].outbox.is_empty());
    }

    /// Client:LockSharedTask / EndSharedTask tell world about the active shared task, nothing
    /// without one. Before, the methods were missing.
    #[test]
    fn a_script_locks_and_ends_the_shared_task() {
        use crate::client::{Client, ClientState, ConnState};
        let (mut s, _) = server_with_npc();
        let (link, mut rx) = crate::servertalk::test_link();
        s.world = link;
        let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
        c.client_state = ClientState::Connected;
        c.conn_state = ConnState::ClientConnectFinished;
        c.character_id = 7;
        let cid = s.entity.add_client(c);
        s.quest_mob_op(
            cid,
            MobOp::SharedTaskLockEnd {
                end: true,
                flag: true,
            },
        );
        assert!(rx.try_recv().is_err(), "no shared task");
        s.entity
            .clients
            .get_mut(&cid)
            .unwrap()
            .tasks
            .active_shared_task
            .task_id = 300;
        s.quest_mob_op(
            cid,
            MobOp::SharedTaskLockEnd {
                end: false,
                flag: true,
            },
        );
        s.quest_mob_op(
            cid,
            MobOp::SharedTaskLockEnd {
                end: true,
                flag: true,
            },
        );
        // frames: the opcode at 9..11, the body after
        let a = rx.try_recv().unwrap();
        let b = rx.try_recv().unwrap();
        assert_eq!(
            (&a[9..11], a.len() - 11),
            (&0x0316u16.to_le_bytes()[..], 12)
        );
        assert_eq!(
            (&b[9..11], b.len() - 11),
            (&0x0317u16.to_le_bytes()[..], 16)
        );
        assert_eq!(&b[11..19], &[7, 0, 0, 0, 44, 1, 0, 0]);
    }

    /// Client:SetEXP sets the experience (the level follows) and turns AA experience into ability
    /// points; less experience is a loss message. Before, the method was missing.
    #[tokio::test]
    async fn a_script_sets_the_experience() {
        use crate::client::{Client, ClientState, ConnState};
        let (mut s, _) = server_with_npc();
        s.zone = Some(crate::zone::Zone::new(
            &s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0,
        ));
        let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
        c.client_state = ClientState::Connected;
        c.conn_state = ConnState::ClientConnectFinished;
        (c.level, c.class_, c.pp.race) = (1, 1, 1);
        let cid = s.entity.add_client(c);
        let (exp5, required) = {
            let c = &s.entity.clients[&cid];
            let m = crate::combat::client_mob(c, &s.combat_data, &s.rules);
            let (f, r) = (s.rules.f(), &s.rules.formula);
            (
                u64::from(f.exp_for_level(&m, r, 5)),
                u64::from(f.required_aa_experience(&m, r)),
            )
        };
        s.client_set_exp_and_aa(cid, 0, exp5 + 1, required * 2 + 7, false)
            .await;
        let c = &s.entity.clients[&cid];
        assert_eq!(c.level, 5);
        assert_eq!({ c.pp.exp } as u64, exp5 + 1);
        assert_eq!(({ c.pp.aapoints }, { c.pp.expAA }), (2, 7));
        s.entity.clients.get_mut(&cid).unwrap().outbox.clear();
        s.client_set_exp_and_aa(cid, 0, exp5 + 1, 0, false).await;
        let said = s.entity.clients[&cid]
            .outbox
            .iter()
            .any(|(_, d)| d.windows(25).any(|w| w == b"You have lost experience."));
        assert!(said);
        // under a point cap the AA experience buys up to the cap and the rest stays banked. Before, all of it
        // was converted, and the next kill clamped the points past the cap away
        s.rules.set("AA:UnusedAAPointCap", "3");
        s.client_set_exp_and_aa(cid, 0, exp5 + 1, required * 5 + 7, false)
            .await;
        let c = &s.entity.clients[&cid];
        assert_eq!(
            ({ c.pp.aapoints }, u64::from(c.pp.expAA)),
            (3, required * 4 + 7)
        );
    }

    /// Client:GetInstrumentMod: a non-bard without a base effects focus gets no bonus (10).
    /// Before, the method was missing.
    #[test]
    fn instrument_mod_of_a_script() {
        use crate::client::{Client, ClientState, ConnState};
        let (mut s, _) = server_with_npc();
        let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
        c.client_state = ClientState::Connected;
        c.conn_state = ConnState::ClientConnectFinished;
        c.class_ = 1;
        let cid = s.entity.add_client(c);
        s.spells
            .insert_for_test(crate::spell_data::SpellData::from_row(
                eq_db_repos::tables::spells_new::SpellsNew::default(),
                700,
            ));
        assert_eq!(s.quest_instrument_mod(cid, 700), Some(10.0));
        assert_eq!(s.quest_instrument_mod(cid, 9999), Some(10.0));
        assert_eq!(s.quest_instrument_mod(999, 700), None);
    }

    /// Client:MarkSingleCompassLoc / ClearCompassMark remember the spot and send the compass; the area regens
    /// send their appearance types with the value per mille (1000 when disabled).
    #[test]
    fn a_script_marks_the_compass_and_sets_the_area_regens() {
        use crate::client::{Client, ClientState, ConnState};
        use eq_rof2::ops::{OP_DzCompass, OP_SpawnAppearance};
        let (mut s, _) = server_with_npc();
        let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
        c.client_state = ClientState::Connected;
        c.conn_state = ConnState::ClientConnectFinished;
        let cid = s.entity.add_client(c);
        s.quest_mob_op(
            cid,
            MobOp::MarkCompass {
                pos: [1.0, 2.0, 3.0],
                count: 1,
            },
        );
        assert_eq!(s.entity.clients[&cid].quest_compass, Some([1.0, 2.0, 3.0]));
        let (_, p) = s.entity.clients[&cid]
            .outbox
            .iter()
            .rfind(|(op, _)| *op == OP_DzCompass)
            .unwrap()
            .clone();
        // count 1: 12 bytes of dynamic zone ids, then y, x, z
        assert_eq!(&p[4..8], 1u32.to_le_bytes());
        assert_eq!(&p[20..24], 2.0f32.to_le_bytes());
        s.quest_mob_op(
            cid,
            MobOp::MarkCompass {
                pos: [0.0; 3],
                count: 0,
            },
        );
        assert_eq!(s.entity.clients[&cid].quest_compass, None);
        let (_, p) = s.entity.clients[&cid]
            .outbox
            .iter()
            .rfind(|(op, _)| *op == OP_DzCompass)
            .unwrap()
            .clone();
        assert_eq!(&p[4..8], 0u32.to_le_bytes());
        s.entity.clients.get_mut(&cid).unwrap().outbox.clear();
        s.quest_mob_op(
            cid,
            MobOp::AreaRegen {
                which: 3,
                value: Some(2500),
            },
        );
        s.quest_mob_op(
            cid,
            MobOp::AreaRegen {
                which: 1,
                value: None,
            },
        );
        let sent: Vec<(u16, u32)> = s.entity.clients[&cid]
            .outbox
            .iter()
            .filter(|(op, _)| *op == OP_SpawnAppearance)
            .map(|(_, d)| {
                (
                    u16::from_le_bytes([d[2], d[3]]),
                    u32::from_le_bytes([d[4], d[5], d[6], d[7]]),
                )
            })
            .collect();
        assert_eq!(sent, [(35, 2500), (36, 2500), (37, 2500), (36, 1000)]);
        // the server's own HP regen follows the multiplier (Client::CalcHPRegen's AreaHPRegen). Before, only the
        // packets were sent and the server regen stayed at 1.0
        assert_eq!(s.entity.clients[&cid].vitals.area_regen, [2.5, 1.0, 2.5]);
        let hp = |s: &crate::Server| {
            s.entity.clients[&cid].calc_hp_regen(&s.combat_data, &s.rules, false)
        };
        s.entity.clients.get_mut(&cid).unwrap().level = 50;
        let boosted = hp(&s);
        s.quest_mob_op(
            cid,
            MobOp::AreaRegen {
                which: 3,
                value: None,
            },
        );
        assert_eq!(s.entity.clients[&cid].vitals.area_regen, [1.0; 3]);
        assert!(boosted > hp(&s), "{boosted} {}", hp(&s));
    }

    /// Mob:BuffFade*: by slot, the beneficial or the detrimental ones, the detrimental ones of one caster, the songs.
    #[test]
    fn a_script_fades_buffs_by_kind() {
        use crate::buffs::Buff;
        use crate::spell_data::SpellData;
        use eq_db_repos::tables::{character_buffs::CharacterBuffs, spells_new::SpellsNew};
        use eq_quest_lua::BuffFadeKind as K;
        let (mut s, nid) = server_with_npc();
        // (spell, good effect, bard song, caster)
        let spells = [
            (7001u16, true, false, 0u16),
            (7002, false, false, 5),
            (7003, false, false, 6),
            (7004, true, true, 0),
        ];
        for (spell, good, song, caster) in spells {
            let mut d = SpellData::from_row(SpellsNew::default(), spell);
            d.formula.effect_id = [254; 12];
            d.formula.good_effect = i8::from(good);
            d.formula.classes = [255; 16];
            if song {
                d.formula.classes[7] = 10;
            }
            s.spells.insert_for_test(d);
            let b = s.buffs_mut(nid).unwrap();
            let slot = b
                .slots
                .iter()
                .position(Option::is_none)
                .unwrap_or(b.slots.len());
            b.slots.resize_with(slot + 1, || None);
            b.slots[slot] = Some(Buff {
                row: CharacterBuffs {
                    spell_id: spell,
                    caster_level: 30,
                    ticsremaining: 50,
                    ..Default::default()
                },
                caster,
            });
        }
        let left = |s: &Server| -> Vec<u16> {
            s.entity.npcs[&nid]
                .buffs
                .slots
                .iter()
                .flatten()
                .map(|b| b.row.spell_id)
                .collect()
        };
        assert_eq!(left(&s), [7001, 7002, 7003, 7004]);
        s.quest_mob_op(nid, MobOp::BuffFade(K::DetrimentalByCaster(5)));
        assert_eq!(left(&s), [7001, 7003, 7004]);
        s.quest_mob_op(nid, MobOp::BuffFade(K::Songs));
        assert_eq!(left(&s), [7001, 7003]);
        s.quest_mob_op(nid, MobOp::BuffFade(K::Slot(0)));
        assert_eq!(left(&s), [7003]);
        s.quest_mob_op(nid, MobOp::BuffFade(K::Beneficial));
        assert_eq!(left(&s), [7003]);
        s.quest_mob_op(nid, MobOp::BuffFade(K::Detrimental));
        assert!(left(&s).is_empty());
    }

    #[test]
    fn special_abilities_round_trip_through_the_type_column() {
        let (mut s, id) = server_with_npc();
        s.quest_mob_op(
            id,
            MobOp::SetSpecialAbility {
                ability: 5,
                level: 1,
            },
        );
        s.quest_mob_op(
            id,
            MobOp::SetSpecialAbilityParam {
                ability: 5,
                param: 1,
                value: 20,
            },
        );
        s.quest_mob_op(
            id,
            MobOp::SetSpecialAbility {
                ability: 21,
                level: 0,
            },
        );
        // out of range: ignored
        s.quest_mob_op(
            id,
            MobOp::SetSpecialAbility {
                ability: 9999,
                level: 1,
            },
        );
        let n = &s.entity.npcs[&id];
        assert_eq!(n.ai.special[5], 1);
        assert_eq!(n.ai.special_param[5][1], 20);
        assert_eq!(n.npc_type.special_abilities, "1,1^5,1,0,20");
        // the column parses back to what the AI holds
        let (v, p) = crate::combat_data::abilities(&n.npc_type.special_abilities);
        assert_eq!((v[5], p[5][1], v[21]), (1, 20, 0));
    }

    #[test]
    fn skill_damage_taken_is_per_skill_plus_all_skills() {
        let (mut s, id) = server_with_npc();
        s.quest_mob_op(
            id,
            MobOp::ModSkillDmgTaken {
                skill: 1,
                value: 50,
            },
        );
        s.quest_mob_op(
            id,
            MobOp::ModSkillDmgTaken {
                skill: -1,
                value: -20,
            },
        );
        let c = &s.entity.npcs[&id].combat;
        assert_eq!(c.skill_dmg_taken_for(1), 30);
        assert_eq!(c.skill_dmg_taken_for(2), -20);
        s.quest_mob_op(
            id,
            MobOp::ModSkillDmgTaken {
                skill: -1,
                value: -300,
            },
        );
        assert_eq!(s.entity.npcs[&id].combat.skill_dmg_taken_for(2), -100);
        // a skill past the table is ignored
        s.quest_mob_op(
            id,
            MobOp::ModSkillDmgTaken {
                skill: 500,
                value: 9,
            },
        );
    }

    #[test]
    fn guard_spot_size_and_temp_name() {
        let (mut s, id) = server_with_npc();
        s.quest_mob_op(
            id,
            MobOp::SaveGuardSpot {
                pos: None,
                clear: false,
            },
        );
        assert_eq!(s.entity.npcs[&id].guard_point, [1.0, 2.0, 3.0, 4.0]);
        s.quest_mob_op(
            id,
            MobOp::SaveGuardSpot {
                pos: Some([5.0, 6.0, 7.0, 0.0]),
                clear: false,
            },
        );
        assert_eq!(s.entity.npcs[&id].guard_point, [5.0, 6.0, 7.0, 0.0001]);
        s.quest_mob_op(
            id,
            MobOp::SaveGuardSpot {
                pos: None,
                clear: true,
            },
        );
        assert_eq!(s.entity.npcs[&id].guard_point, [0.0; 4]);
        s.quest_mob_op(
            id,
            MobOp::ChangeSize {
                size: 400.0,
                unrestricted: false,
            },
        );
        assert_eq!(s.entity.npcs[&id].size, 255.0);
        let before = s.entity.npcs[&id].name.clone();
        s.quest_mob_op(id, MobOp::TempName(Some("Bob".into())));
        let renamed = s.entity.npcs[&id].name.clone();
        assert!(renamed.starts_with(b"Bob"), "{renamed:?}");
        s.quest_mob_op(id, MobOp::TempName(None));
        assert_ne!(s.entity.npcs[&id].name, renamed);
        assert!(before.len() >= 3);
    }

    /// Mob:CloneAppearance: the race and size of the other, and with clone_name its name.
    #[test]
    fn clone_appearance_copies_the_look_and_the_name() {
        let (mut s, id) = server_with_npc();
        let t = NpcType {
            name: "Orc_Pawn".into(),
            race: 54,
            size: 7.0,
            ..Default::default()
        };
        let orc = s.add_npc(Npc::new(Arc::new(t), 0, [0.0; 4], None));
        s.quest_mob_op(
            id,
            MobOp::CloneAppearance {
                other: u32::from(orc),
                clone_name: false,
            },
        );
        assert_eq!(
            (s.entity.npcs[&id].race, s.entity.npcs[&id].size),
            (54, 7.0)
        );
        assert!(s.entity.npcs[&id].name.starts_with(b"Guard"));
        s.quest_mob_op(
            id,
            MobOp::CloneAppearance {
                other: u32::from(orc),
                clone_name: true,
            },
        );
        let name = s.entity.npcs[&id].name.clone();
        assert!(name.starts_with(b"Orc"), "{name:?}");
    }

    /// `Mob::CloneAppearance` of an NPC (mob.cpp:8298): its armour slots are its texture and its own tint (not the worn
    /// item's colour), its weapons `GetEquipmentColor`, which falls back to the item's. Before, a script's
    /// `GetEquipmentColor` of an untinted NPC was 0.
    #[test]
    fn clone_appearance_takes_the_tint_for_armour_and_the_item_colour_for_weapons() {
        use crate::client::{Client, ClientState, ConnState};
        let (mut s, id) = server_with_npc();
        let t = NpcType {
            texture: 3,
            ..Default::default()
        };
        let mut other = Npc::new(Arc::new(t), 0, [0.0; 4], None);
        let item = crate::item_instance::test_item(5, |d| d.Color = 0xFF12_3456);
        (other.equipment[17], other.equipment[13]) = (Some(item.clone()), Some(item));
        let other = s.add_npc(other);
        assert_eq!(
            s.quest_mob_get(other, "GetEquipmentColor", [1.0, 0.0]),
            Some(f64::from(0xFF12_3456u32))
        );
        assert_eq!(
            s.quest_mob_get(other, "GetArmorTint", [1.0, 0.0]),
            Some(0.0)
        );
        let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
        c.client_state = ClientState::Connected;
        c.conn_state = ConnState::ClientConnectFinished;
        let cid = s.entity.add_client(c);
        s.quest_mob_op(
            id,
            MobOp::CloneAppearance {
                other: u32::from(other),
                clone_name: false,
            },
        );
        let worn: Vec<(u8, u32, u32)> = s.entity.clients[&cid]
            .outbox
            .iter()
            .filter(|(o, _)| *o == eq_rof2::ops::OP_WearChange)
            .map(|(_, b)| {
                let w: eq_rof2::structs::emu::WearChange_Struct = eq_rof2::pod::read(b).unwrap();
                (w.wear_slot_id, w.material, { w.color.Color })
            })
            .collect();
        assert!(worn.contains(&(1, 3, 0)), "{worn:?}");
        assert!(
            worn.iter().any(|w| (w.0, w.2) == (7, 0xFF12_3456)),
            "{worn:?}"
        );
    }

    /// CloneAppearance on an NPC: the other NPC's primary and secondary skills, or a client's secondary weapon type
    /// as a skill for both (no weapon: two hand blunt).
    #[test]
    fn clone_appearance_copies_the_npc_skills() {
        let (mut s, id) = server_with_npc();
        let mut t = NpcType::default();
        (t.combat.skill, t.combat.secondary_skill) = (36, 1);
        let other = s.add_npc(Npc::new(Arc::new(t), 0, [0.0; 4], None));
        let clone = |s: &mut Server, other: u16| {
            s.quest_mob_op(
                id,
                MobOp::CloneAppearance {
                    other: u32::from(other),
                    clone_name: false,
                },
            );
            let c = &s.entity.npcs[&id].npc_type.combat;
            (c.skill, c.secondary_skill)
        };
        assert_eq!(clone(&mut s, other), (36, 1));
        let c = s.entity.add_client(crate::client::Client::new(
            "127.0.0.1:0".parse().unwrap(),
            0,
            &s.rules,
        ));
        assert_eq!(clone(&mut s, c), (2, 2));
        assert_eq!(convert_item_type_to_skill_id(5), 7);
        assert_eq!(convert_item_type_to_skill_id(8), 10);
        assert_eq!(convert_item_type_to_skill_id(200), 28);
    }

    #[test]
    fn race_and_class_names_follow_upstream() {
        assert_eq!(crate::names::race_name(1), "Human");
        assert_eq!(crate::names::race_name(210), "Air Elemental");
        assert_eq!(crate::names::race_name(60000), "UNKNOWN RACE");
        assert_eq!(crate::names::class_name(1), "Warrior");
        assert_eq!(crate::names::class_name(200), "Unknown");
    }

    #[test]
    fn doors_are_changed_and_forced_open_and_shut() {
        use eq_quest_lua::DoorOp;
        let (mut s, _) = crate::itest::server(0, crate::itest::dead_db(), vec![]);
        let row = eq_db_repos::tables::doors::Doors {
            doorid: 5,
            lockpick: 100,
            close_timer_ms: 5000,
            ..Default::default()
        };
        s.add_door(crate::doors::Door::new(row));
        let door = |s: &Server| s.entity.doors.values().next().unwrap().open;
        s.quest_door_op(5, DoorOp::SetLockPick(0));
        s.quest_door_op(5, DoorOp::SetKeyItem(77));
        s.quest_door_op(5, DoorOp::SetOpenType(40));
        let r = &s.entity.doors.values().next().unwrap().row;
        assert_eq!((r.lockpick, r.keyitem, r.opentype), (0, 77, 40));
        s.quest_door_op(
            5,
            DoorOp::ForceOpen {
                sender: 0,
                alt: false,
            },
        );
        assert!(door(&s));
        // the plain form toggles: forcing it open again lets the timer go
        s.quest_door_op(
            5,
            DoorOp::ForceOpen {
                sender: 0,
                alt: false,
            },
        );
        assert!(!door(&s));
        s.quest_door_op(
            5,
            DoorOp::ForceOpen {
                sender: 0,
                alt: true,
            },
        );
        assert!(door(&s));
        s.quest_door_op(
            5,
            DoorOp::ForceClose {
                sender: 0,
                alt: true,
            },
        );
        assert!(door(&s), "the alt form only triggers the close timer");
        s.quest_door_op(
            5,
            DoorOp::ForceClose {
                sender: 0,
                alt: false,
            },
        );
        assert!(!door(&s));
        // an unknown door is ignored
        s.quest_door_op(9, DoorOp::SetLockPick(1));
    }

    /// Mob::QuestJournalledSay: every client within 200 of the NPC hears it, with the initiator as the target
    /// spawn (a farther one does not). Before, only the initiator got it, with target 0.
    #[tokio::test]
    async fn quest_say_goes_to_the_clients_near_with_the_npc_as_sender_and_stop_leaves_the_grid() {
        use eq_quest_lua::HostAction;
        let (mut s, nid) = server_with_npc();
        let npc_at = s.entity.npcs[&nid].position;
        let add = |s: &mut crate::Server, dx: f32| {
            let mut c = crate::client::Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
            c.client_state = crate::client::ClientState::Connected;
            c.conn_state = crate::client::ConnState::ClientConnectFinished;
            c.position = [npc_at[0] + dx, npc_at[1], npc_at[2], 0.0];
            s.entity.add_client(c)
        };
        let cid = add(&mut s, 1.0);
        let near = add(&mut s, 50.0);
        let far = add(&mut s, 500.0);
        s.quest_do(HostAction::QuestSay {
            npc: u32::from(nid),
            client: u32::from(cid),
            text: "hello there".into(),
            speak_mode: 1,
            journal_mode: 2,
            language: 0,
            msg_type: 10,
        })
        .await;
        let (_, d) = s.entity.clients[&cid]
            .outbox
            .iter()
            .find(|(op, _)| *op == eq_rof2::ops::OP_SpecialMesg)
            .cloned()
            .expect("a special message");
        assert_eq!(&d[..3], &[1, 2, 0]);
        assert_eq!(u32::from_le_bytes([d[3], d[4], d[5], d[6]]), 10);
        assert!(String::from_utf8_lossy(&d[11..]).starts_with("Guard Test"));
        assert!(d.windows(11).any(|w| w == b"hello there"));
        assert_eq!(
            u32::from_le_bytes([d[7], d[8], d[9], d[10]]),
            u32::from(cid)
        );
        let heard = |s: &crate::Server, id: u16| {
            s.entity.clients[&id]
                .outbox
                .iter()
                .any(|(op, _)| *op == eq_rof2::ops::OP_SpecialMesg)
        };
        assert!(heard(&s, near));
        assert!(!heard(&s, far));
        // eq.stop(): off the grid
        {
            let n = s.entity.npcs.get_mut(&nid).unwrap();
            n.wp.grid = 5;
            n.wp.roamer = true;
        }
        s.quest_mob_op(nid, MobOp::StopWandering);
        let n = &s.entity.npcs[&nid];
        assert_eq!((n.wp.grid, n.wp.roamer), (0, false));
    }

    #[tokio::test]
    async fn a_following_npc_walks_to_its_target_and_forgets_a_missing_one() {
        crate::timer::set_for_test(10_000);
        let (mut s, nid) = server_with_npc();
        // a mobile NPC: a run speed of 0 roots it for good, and a rooted NPC does not walk
        s.entity.npcs.get_mut(&nid).unwrap().perma_rooted = false;
        s.zone = Some(crate::zone::Zone::new(
            &s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0,
        ));
        let mut c = crate::client::Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
        c.client_state = crate::client::ClientState::Connected;
        c.conn_state = crate::client::ConnState::ClientConnectFinished;
        c.position = [200.0, 0.0, 3.0, 0.0];
        let cid = s.entity.add_client(c);
        s.quest_mob_op(
            nid,
            MobOp::Follow {
                target: u32::from(cid),
                distance: 10,
            },
        );
        {
            let n = &s.entity.npcs[&nid];
            assert_eq!((n.follow_id, n.follow_distance), (cid, 100));
        }
        for _ in 0..3 {
            s.entity
                .npcs
                .get_mut(&nid)
                .unwrap()
                .ai_movement_timer
                .trigger();
            s.npc_process_all().await;
        }
        let n = &s.entity.npcs[&nid];
        assert!(
            !n.mv.commands.is_empty(),
            "no movement was queued toward the target"
        );
        // the target leaves: the NPC drops the order
        s.entity.clients.remove(&cid);
        s.entity
            .npcs
            .get_mut(&nid)
            .unwrap()
            .ai_movement_timer
            .trigger();
        s.npc_process_all().await;
        assert_eq!(s.entity.npcs[&nid].follow_id, 0);
        s.quest_mob_op(nid, MobOp::StopFollow);
    }

    #[tokio::test]
    async fn zone_flags_and_aa_points_from_a_script() {
        use eq_quest_lua::HostAction;
        let (mut s, _) = server_with_npc();
        let mut c = crate::client::Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
        c.client_state = crate::client::ClientState::Connected;
        c.conn_state = crate::client::ConnState::ClientConnectFinished;
        let cid = s.entity.add_client(c);
        s.quest_do(HostAction::ZoneFlag {
            client: u32::from(cid),
            zone: 5,
            set: true,
        })
        .await;
        assert!(s.entity.clients[&cid].zone_flags.contains(&5));
        s.quest_do(HostAction::ZoneFlag {
            client: u32::from(cid),
            zone: 5,
            set: false,
        })
        .await;
        assert!(!s.entity.clients[&cid].zone_flags.contains(&5));
        s.quest_do(HostAction::AddAaPoints {
            client: u32::from(cid),
            points: 3,
        })
        .await;
        assert_eq!({ s.entity.clients[&cid].pp.aapoints }, 3);
    }

    #[test]
    fn grid_pause_roambox_and_buff_fade_ops() {
        let (mut s, nid) = server_with_npc();
        s.quest_mob_op(nid, MobOp::SetGrid(12));
        assert_eq!(s.entity.npcs[&nid].wp.grid, 12);
        // pause until resumed: the grid number goes negative
        s.quest_mob_op(nid, MobOp::PauseWandering(0));
        let n = &s.entity.npcs[&nid];
        assert_eq!((n.wp.grid, n.wp.distracted_from_grid), (-12, true));
        s.quest_mob_op(
            nid,
            MobOp::SetRoambox {
                distance: 40.0,
                max_x: 10.0,
                min_x: -10.0,
                max_y: 20.0,
                min_y: -20.0,
                delay: 3000,
                min_delay: 500,
            },
        );
        let r = &s.entity.npcs[&nid].roambox;
        assert_eq!(
            (r.distance, r.max_x, r.dest_x, r.delay, r.min_delay),
            (40.0, 10.0, 11.0, 3000, 500)
        );
        // no buffs: fading all is a no-op that does not panic
        s.quest_mob_op(nid, MobOp::BuffFadeAll);
        s.quest_mob_op(nid, MobOp::BuffFadeBySpell(200));
        s.quest_mob_op(nid, MobOp::ChangeRace(126));
        s.quest_mob_op(nid, MobOp::ChangeGender(1));
        let n = &s.entity.npcs[&nid];
        assert_eq!((n.race, n.gender), (126, 1));
        // NPC:ResumeWandering: a quest-paused grid comes back, a plain pause timer is triggered
        s.quest_mob_op(nid, MobOp::SetGrid(-12));
        s.quest_mob_op(nid, MobOp::ResumeWandering);
        assert_eq!(s.entity.npcs[&nid].wp.grid, 12);
        // the smallest grid number cannot be negated: it saturates
        s.quest_mob_op(nid, MobOp::SetGrid(i32::MIN));
        s.quest_mob_op(nid, MobOp::ResumeWandering);
        assert_eq!(s.entity.npcs[&nid].wp.grid, i32::MAX);
    }

    /// `NPC::ResumeWandering` (waypoints.cpp:135): after a MoveTo the saved waypoint comes back, and an NPC
    /// standing on its waypoint goes on to the next one with a depart event. Before, neither happened.
    #[test]
    fn resume_wandering_restores_the_waypoint_and_departs() {
        use crate::movement::{GRID_CIRCULAR, WP_QUEST_CONTROL_GRID, Wp};
        let (mut s, nid) = server_with_npc();
        s.zone = Some(crate::zone::Zone::new(
            &s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0,
        ));
        let n = s.entity.npcs.get_mut(&nid).unwrap();
        n.wp.list = (0..3)
            .map(|i| Wp {
                index: i,
                x: i as f32 * 50.0,
                ..Wp::default()
            })
            .collect();
        n.wp.max_wp = 3;
        n.wp.wandertype = GRID_CIRCULAR;
        n.wp.grid = -7;
        n.wp.cur_wp = WP_QUEST_CONTROL_GRID;
        n.wp.save_wp = 1;
        n.position = [0.0; 4];
        s.quest_mob_op(nid, MobOp::ResumeWandering);
        let n = &s.entity.npcs[&nid];
        assert_eq!((n.wp.grid, n.wp.cur_wp, n.wp.departed), (7, 1, None));
        // paused on the waypoint itself: on to the next at once
        let n = s.entity.npcs.get_mut(&nid).unwrap();
        n.position = [50.0, 0.0, 0.0, 0.0];
        n.ai_walking_timer.start(10_000);
        s.quest_mob_op(nid, MobOp::ResumeWandering);
        let n = &s.entity.npcs[&nid];
        assert_eq!((n.wp.cur_wp, n.wp.departed), (2, Some(2)));
    }

    #[test]
    fn follow_id_endurance_gender_and_client_text_ops() {
        let (mut s, nid) = server_with_npc();
        s.quest_mob_op(nid, MobOp::SetFollowId(70000));
        assert_eq!(s.entity.npcs[&nid].follow_id, u16::MAX, "clamped");
        s.quest_mob_op(nid, MobOp::SetFollowId(12));
        assert_eq!(s.entity.npcs[&nid].follow_id, 12);
        s.quest_mob_op(nid, MobOp::StopNavigation);
        let mut c = crate::client::Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
        c.client_state = crate::client::ClientState::Connected;
        c.conn_state = crate::client::ConnState::ClientConnectFinished;
        c.mob.max_end = 100;
        let cid = s.entity.add_client(c);
        s.quest_mob_op(cid, MobOp::SetEndurance(40));
        assert_eq!(s.entity.clients[&cid].mob.endurance, 40);
        s.quest_mob_op(cid, MobOp::SetEndurance(1000));
        assert_eq!(s.entity.clients[&cid].mob.endurance, 100, "capped");
        s.quest_mob_op(cid, MobOp::SetBaseGender(1));
        let gender = s.entity.clients[&cid].pp.gender;
        assert_eq!(gender, 1);
        let before = s.entity.clients[&cid].outbox.len();
        s.quest_mob_op(cid, MobOp::PlayMp3("a.mp3".into()));
        s.quest_mob_op(
            cid,
            MobOp::ColoredText {
                color: 15,
                msg: "hi".into(),
            },
        );
        s.quest_mob_op(
            cid,
            MobOp::ColoredText {
                color: 15,
                msg: "x".repeat(513),
            },
        );
        assert_eq!(
            s.entity.clients[&cid].outbox.len(),
            before + 2,
            "the long one is dropped"
        );
        s.quest_mob_op(cid, MobOp::Disconnect);
        assert_eq!(
            s.entity.clients[&cid].client_state,
            crate::client::ClientState::Kicked
        );
    }

    #[test]
    fn special_abilities_are_replaced_and_targetable_goes_to_the_clients() {
        let (mut s, nid) = server_with_npc();
        let mut c = crate::client::Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
        c.client_state = crate::client::ClientState::Connected;
        c.conn_state = crate::client::ConnState::ClientConnectFinished;
        let cid = s.entity.add_client(c);
        s.quest_mob_op(nid, MobOp::ProcessSpecialAbilities("6,1^37,1,10,20".into()));
        let n = &s.entity.npcs[&nid];
        assert_eq!(
            (n.ai.special[1], n.ai.special[21], n.ai.special[6]),
            (0, 0, 1)
        );
        assert_eq!(n.ai.special_param[37][..2], [10, 20]);
        s.quest_mob_op(nid, MobOp::SetTargetable(false));
        assert!(!s.entity.npcs[&nid].targetable);
        assert!(
            s.entity.clients[&cid]
                .outbox
                .iter()
                .any(|(op, _)| *op == eq_rof2::ops::OP_Untargetable)
        );
    }

    #[tokio::test]
    async fn a_script_repops_and_disables_a_spawn_point() {
        use eq_quest_lua::{HostAction, SpawnOp};
        let (mut s, _) = server_with_npc();
        s.zone = Some(crate::zone::Zone::new(
            &s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0,
        ));
        let mut rng = crate::random::Scripted::default();
        let sp = crate::spawn2::Spawn2::new(
            36831, 5, [0.0; 4], 600, 0, 0, 0, false, 0, 0, true, 0, &mut rng,
        );
        s.zone.as_mut().unwrap().spawns.spawn2_list.push(sp);
        s.quest_do(HostAction::SpawnOp {
            spawn2_id: 36831,
            op: SpawnOp::Enable(false),
        })
        .await;
        assert!(!s.zone.as_ref().unwrap().spawns.spawn2_list[0].enabled);
        s.quest_do(HostAction::SpawnOp {
            spawn2_id: 36831,
            op: SpawnOp::Repop(2000),
        })
        .await;
        let p = &s.zone.as_ref().unwrap().spawns.spawn2_list[0];
        assert!(p.npc.is_none() && p.timer.enabled());
        // an unknown point is ignored
        s.quest_do(HostAction::SpawnOp {
            spawn2_id: 1,
            op: SpawnOp::Depop,
        })
        .await;
    }

    #[tokio::test]
    async fn send_sound_is_the_fixed_packet_and_npc_stats_reach_the_snapshot() {
        let (mut s, nid) = server_with_npc();
        let mut c = crate::client::Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
        c.client_state = crate::client::ClientState::Connected;
        c.conn_state = crate::client::ConnState::ClientConnectFinished;
        let cid = s.entity.add_client(c);
        s.quest_do(eq_quest_lua::HostAction::SendSound {
            client: u32::from(cid),
        })
        .await;
        let (_, d) = s.entity.clients[&cid]
            .outbox
            .iter()
            .find(|(op, _)| *op == eq_rof2::ops::OP_Sound)
            .cloned()
            .expect("OP_Sound");
        assert_eq!(
            (d.len(), d[0], d[4], d[8], d[16], d[40], d[67]),
            (68, 0x22, 2, 0x24, 5, 0xFF, 0xFF)
        );
        let info = s.npc_info(&s.entity.npcs[&nid]);
        assert!(info.npc_stats.iter().any(|(k, _)| *k == "ac"));
        assert!(!info.casting);
    }

    /// The NPC loot calls of the quests (AddItem on a spawned NPC, AddLootTable, RemoveItem,
    /// ClearLootItems, AddLootCash, RemoveLootCash) change the loot the corpse will hold.
    #[tokio::test]
    async fn a_script_changes_the_loot_of_an_npc() {
        use crate::item_data::{DbItems, ItemData};
        use eq_db_repos::tables::{
            lootdrop::Lootdrop, lootdrop_entries::LootdropEntries, loottable::Loottable,
            loottable_entries::LoottableEntries,
        };
        use eq_quest_lua::HostAction as A;
        let (mut s, nid) = server_with_npc();
        s.zone = Some(crate::zone::Zone::new(
            &s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0,
        ));
        let mut src = DbItems::default();
        for id in [8001u32, 8002, 8003] {
            let mut d: ItemData = eq_rof2::pod::zeroed();
            d.ID = id;
            src.insert(d);
        }
        s.items.source = Box::new(src);
        let npc = u32::from(nid);
        // a spawned NPC has a type id (a GM spawn of type 0 gets no loot)
        std::sync::Arc::make_mut(&mut s.entity.npcs.get_mut(&nid).unwrap().npc_type).npc_id = 77;
        s.quest_do(A::NpcAddItem {
            npc,
            item_id: 8001,
            charges: 3,
            equip: true,
            augments: [0, 8002, 0, 0, 0, 0],
        })
        .await;
        // an unknown item and an unknown NPC are nothing
        s.quest_do(A::NpcAddItem {
            npc,
            item_id: 424242,
            charges: 1,
            equip: true,
            augments: [0; 6],
        })
        .await;
        s.quest_do(A::NpcAddItem {
            npc: 60000,
            item_id: 8001,
            charges: 1,
            equip: true,
            augments: [0; 6],
        })
        .await;
        let n = &s.entity.npcs[&nid];
        assert_eq!(n.loot_items.len(), 1);
        assert_eq!(
            (n.loot_items[0].item_id, n.loot_items[0].charges),
            (8001, 3)
        );
        assert_eq!(n.loot_items[0].augs[1], 8002);
        // two more of another, then one goes by id, and a quantity takes charges
        for _ in 0..2 {
            s.quest_do(A::NpcAddItem {
                npc,
                item_id: 8003,
                charges: 5,
                equip: false,
                augments: [0; 6],
            })
            .await;
        }
        s.quest_do(A::NpcRemoveItem {
            npc,
            item_id: 8003,
            quantity: 0,
            slot: 0,
        })
        .await;
        assert_eq!(s.entity.npcs[&nid].loot_items.len(), 2);
        let slot = s.entity.npcs[&nid].loot_items[1].equip_slot as u16;
        s.quest_do(A::NpcRemoveItem {
            npc,
            item_id: 8003,
            quantity: 2,
            slot,
        })
        .await;
        assert_eq!(s.entity.npcs[&nid].loot_items[1].charges, 3);
        s.quest_do(A::NpcRemoveItem {
            npc,
            item_id: 8003,
            quantity: 9,
            slot,
        })
        .await;
        assert_eq!(s.entity.npcs[&nid].loot_items.len(), 1);
        // a table rolled onto the NPC (a drop that always happens), the coin set and cleared
        s.zone.as_mut().unwrap().spawns.loot.merge(
            vec![Loottable {
                id: 5,
                ..Loottable::default()
            }],
            vec![LoottableEntries {
                loottable_id: 5,
                lootdrop_id: 10,
                multiplier: 1,
                droplimit: 0,
                mindrop: 0,
                probability: 100.0,
            }],
            vec![Lootdrop {
                id: 10,
                ..Lootdrop::default()
            }],
            vec![LootdropEntries {
                lootdrop_id: 10,
                item_id: 8002,
                chance: 100.0,
                multiplier: 1,
                ..LootdropEntries::default()
            }],
        );
        s.quest_do(A::NpcAddLootTable {
            npc,
            table: Some(5),
        })
        .await;
        assert!(
            s.entity.npcs.contains_key(&nid),
            "the NPC is back in the zone"
        );
        let ids: Vec<u32> = s.entity.npcs[&nid]
            .loot_items
            .iter()
            .map(|i| i.item_id)
            .collect();
        assert_eq!(ids, [8001, 8002]);
        s.quest_do(A::NpcLootCash {
            npc,
            copper: 1,
            silver: 2,
            gold: 3,
            platinum: 4,
        })
        .await;
        let c = s.entity.npcs[&nid].loot_coin;
        assert_eq!((c.copper, c.silver, c.gold, c.platinum), (1, 2, 3, 4));
        let info = s.npc_info(&s.entity.npcs[&nid]);
        assert_eq!(info.loot.len(), 2);
        s.quest_do(A::NpcLootCash {
            npc,
            copper: 0,
            silver: 0,
            gold: 0,
            platinum: 0,
        })
        .await;
        assert!(s.entity.npcs[&nid].loot_coin.is_empty());
        s.quest_do(A::NpcClearLoot { npc }).await;
        assert!(s.entity.npcs[&nid].loot_items.is_empty());
    }

    #[test]
    fn a_script_changes_race_and_texture() {
        let (mut s, nid) = server_with_npc();
        let mut c = crate::client::Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
        c.client_state = crate::client::ClientState::Connected;
        c.conn_state = crate::client::ConnState::ClientConnectFinished;
        let cid = s.entity.add_client(c);
        s.entity.clients.get_mut(&cid).unwrap().outbox.clear();
        s.quest_mob_op(nid, MobOp::SetRace(126));
        assert_eq!(s.entity.npcs[&nid].race, 126);
        assert!(
            s.entity.clients[&cid]
                .outbox
                .iter()
                .any(|(op, _)| *op == eq_rof2::ops::OP_Illusion),
            "the illusion goes to the clients"
        );
        s.quest_mob_op(nid, MobOp::SetTexture(2));
        assert_eq!(s.entity.npcs[&nid].race, 126, "the race stays");
        assert_eq!(s.entity.npcs[&nid].texture, 2);
    }

    /// A script can set any grid number: the smallest one cannot be negated (found by the zone fuzz of the
    /// quest engine), pausing the NPC leaves it at the same number as the C++ wraps.
    #[test]
    fn a_pause_on_the_smallest_grid_number_does_not_overflow() {
        let (mut s, nid) = server_with_npc();
        s.quest_mob_op(nid, MobOp::SetGrid(i32::MIN));
        s.quest_mob_op(nid, MobOp::PauseWandering(0));
        assert_eq!(s.entity.npcs[&nid].wp.grid, i32::MIN);
    }
}
