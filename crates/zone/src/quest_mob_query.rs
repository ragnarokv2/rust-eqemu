//! `MobQuery` (the script calls that read the live zone for one mob): `Mob:CombatRange`, `FindType`,
//! `GetHateDamageTop`.

use eq_quest_lua::MobQuery;

use crate::Server;
use crate::combat::Body;

/// The formulas draw no random number for the buff values `FindType` compares.
struct NoRandom;
impl eq_formulas::EqRandom for NoRandom {
    fn int_range(&mut self, low: i32, _high: i32) -> i32 {
        low
    }
    fn real_range(&mut self, low: f64, _high: f64) -> f64 {
        low
    }
}

impl Server {
    fn body_of(&self, id: u16) -> Option<Body> {
        if let Some(c) = self.entity.clients.get(&id) {
            Some(c.into())
        } else {
            self.entity.npcs.get(&id).map(Into::into)
        }
    }

    pub(crate) fn quest_mob_query(&self, id: u16, q: MobQuery) -> i64 {
        match q {
            MobQuery::CombatRange(other) => {
                // `CombatRange`'s answer (a fleeing target's box is in `reach_limit`); its NPCChaseDistance branch
                // only sets the pseudo root, which the NPC's own AI range test does (ai.rs)
                let (Some(a), Some(b)) = (
                    self.body_of(id),
                    u16::try_from(other).ok().and_then(|o| self.body_of(o)),
                ) else {
                    return 0;
                };
                i64::from(crate::combat::in_range(
                    a,
                    b,
                    self.rules.r("Combat:HitBoxMod"),
                    true,
                ))
            }
            MobQuery::FindType {
                kind,
                offensive,
                threshold,
            } => {
                let Some(m) = self.spell_mob(id) else {
                    return 0;
                };
                let Some(buffs) = self.entity.mob_ref(id).map(|m| &m.buffs) else {
                    return 0;
                };
                let f = self.rules.f();
                let found = buffs.slots.iter().flatten().any(|b| {
                    let Some(entry) = self.spells.get(b.row.spell_id) else {
                        return false;
                    };
                    (0..entry.formula.effect_id.len())
                        .filter(|&j| entry.formula.effect_id[j] == i32::from(kind))
                        .any(|j| {
                            !offensive
                                || crate::buffs::value(f, &m, &entry.formula, j, b, &mut NoRandom)
                                    < i64::from(threshold)
                        })
                });
                i64::from(found)
            }
            MobQuery::HateTop(filter) => {
                i64::from(self.mob_with_most_hate(id, filter, true).unwrap_or(0))
            }
            MobQuery::HateDamageTop => self
                .entity
                .npcs
                .get(&id)
                .and_then(|n| self.hate_damage_top(&n.combat.hate))
                .map_or(0, i64::from),
            // answered with the `&mut Server` (quest_mob_query_mut.rs)
            _ => 0,
        }
    }
}

/// `EQ::skills::SkillEagleStrike`: the skill of `EntityList::DamageArea`
const SKILL_EAGLE_STRIKE: i32 = 23;

impl Server {
    /// `Mob::Damage(from, damage, spell_id, skill)` of a script (`SPELL_UNKNOWN` 0xFFFF and 0 are no spell).
    pub(crate) async fn quest_damage(
        &mut self,
        from: u16,
        to: u16,
        damage: i64,
        spell_id: i32,
        skill: i32,
    ) {
        self.quest_damage_dot(from, to, damage, spell_id, skill, false)
            .await;
    }

    /// `Mob::Damage` of a script, `buff_tic` as the `iBuffTic` of the C++ (a damage over time tick)
    pub(crate) async fn quest_damage_dot(
        &mut self,
        from: u16,
        to: u16,
        damage: i64,
        spell_id: i32,
        skill: i32,
        buff_tic: bool,
    ) {
        let hit = eq_formulas::combat::DamageHitInfo {
            damage_done: damage,
            skill: usize::try_from(skill).unwrap_or(0),
            ..Default::default()
        };
        let spell = u16::try_from(spell_id)
            .ok()
            .filter(|&s| s != 0 && s != 0xFFFF)
            .map(|s| (s, false));
        // Mob::CommonDamage: the attacker (a client unless feigning or dead, any NPC) joins the hate list of an NPC
        // it hurts before the hit lands, so a kill by this call is credited to it (corpse, exp, faction)
        let live = self
            .entity
            .clients
            .get(&from)
            .is_some_and(|c| !c.combat.dead && !c.combat.feigned)
            || self.entity.npcs.contains_key(&from);
        // AddToHateList: AddRampage comes before the refusals (the target's immunities, an attacker with BeingAggroImmunity)
        let refused = self.hate_refused(to, from);
        if from != to
            && damage > 0
            && live
            && let Some(n) = self.entity.npcs.get_mut(&to)
        {
            let rampage = n.rampage_ability();
            let dmg = damage.min(n.current_hp);
            if refused {
                if rampage && !n.combat.rampage.contains(&from) {
                    n.combat.rampage.push(from);
                }
            } else {
                n.combat.add_hate(from, damage, dmg, rampage);
            }
        }
        Box::pin(self.apply_damage(from, to, &hit, spell, buff_tic)).await;
        // Mob::CommonDamage: a valid spell that is not a tic may break the target's root (attack.cpp:4466-4469)
        if let Some((sp, _)) = spell
            && !buff_tic
            && from != to
        {
            let slot = self.damage_opts.map_or(-1, |o| o.1);
            self.break_root_from_damage(from, to, sp, Some(slot));
        }
    }

    /// `EntityList::DamageArea`: every client / NPC other than the sender, within `distance` (0 = all of the zone;
    /// no height test), takes the damage (a percent of its own maximum for `percent`).
    pub(crate) async fn quest_damage_area(
        &mut self,
        sender: u16,
        damage: i64,
        distance: u32,
        filter: u8,
        percent: bool,
    ) {
        if damage <= 0 {
            return;
        }
        let Some(me) = self.entity.mob_ref(sender).map(|m| m.position) else {
            return;
        };
        let near = |p: [f32; 4]| {
            let d = f64::from(distance);
            distance == 0 || f64::from((p[0] - me[0]).powi(2) + (p[1] - me[1]).powi(2)) <= d * d
        };
        let mut targets: Vec<u16> = Vec::new();
        if filter == 0 || filter == 1 {
            targets.extend(
                self.entity
                    .clients
                    .iter()
                    .filter(|(i, c)| **i != sender && near(c.position))
                    .map(|(&i, _)| i),
            );
        }
        if filter != 1 {
            // `Bot::IsNPC` is false upstream: the NPC filter (2) leaves bots out, the bot filter (3) takes only them
            targets.extend(
                self.entity
                    .npcs
                    .iter()
                    .filter(|(i, n)| {
                        **i != sender
                            && near(n.position)
                            && match filter {
                                2 => n.bot.is_none(),
                                3 => n.bot.is_some(),
                                _ => true,
                            }
                    })
                    .map(|(&i, _)| i),
            );
        }
        for t in targets {
            let amount = if percent {
                // (max / 100) * clamp(damage, 1, 100)
                self.mob_hp(t)
                    .map_or(0, |(_, max)| (max / 100) * damage.clamp(1, 100))
            } else {
                damage
            };
            Box::pin(self.quest_damage(sender, t, amount, 0xFFFF, SKILL_EAGLE_STRIKE)).await;
        }
    }

    /// `OP_AddNimbusEffect` / `OP_RemoveNimbusEffect` to every client in range (the sender too).
    pub(crate) fn send_nimbus(&mut self, id: u16, effect: u32, add: bool) {
        let mut b = u32::from(id).to_le_bytes().to_vec();
        b.extend_from_slice(&effect.to_le_bytes());
        let op = if add {
            eq_rof2::ops::OP_AddNimbusEffect
        } else {
            eq_rof2::ops::OP_RemoveNimbusEffect
        };
        self.entity.queue_clients(Some(id), false, op, &b);
    }

    /// Mob::SendSpellEffect(effect, duration, finish_delay, zone_wide, unk020, perm_effect, c): the particle
    /// effect to one client, the zone, or the close clients; a permanent one is kept as a nimbus
    /// (SetNimbusEffect unless IsNimbusEffectActive) for who zones in later.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn send_spell_effect(
        &mut self,
        id: u16,
        effect: u32,
        duration: u32,
        finish_delay: u32,
        zone_wide: bool,
        unk020: u32,
        perm_effect: bool,
        client: u16,
    ) {
        // SpellEffect_Struct: effect, caster, target, duration, finish delay, unk020, 1, 1, 0
        let mut b = Vec::with_capacity(28);
        for v in [effect, id.into(), id.into(), duration, finish_delay, unk020] {
            b.extend(v.to_le_bytes());
        }
        b.extend([1, 1, 0, 0]);
        let op = eq_rof2::ops::OP_SpellEffect;
        if client != 0 {
            if let Some(c) = self.cl(client) {
                c.queue_connected(op, b);
            }
        } else if zone_wide {
            self.entity.queue_clients(Some(id), false, op, &b);
        } else {
            self.entity.queue_close_clients(id, false, 200.0, op, &b);
        }
        if perm_effect
            && let Some(m) = self.entity.mob_mut(id)
            && !m.combat.is_nimbus_effect_active(effect)
        {
            m.combat.set_nimbus_effect(effect);
        }
    }

    /// SpellFinished / Client::CompleteConnect (each buff): a spell's nimbus is shown and kept unless the
    /// mob already wears it.
    pub(crate) fn send_spell_nimbus(&mut self, id: u16, spell: u16) {
        let Some(e) = self
            .spells
            .get(spell)
            .map(|s| s.extra.ints.nimbus_effect)
            .filter(|&e| e > 0)
        else {
            return;
        };
        if self
            .entity
            .mob_ref(id)
            .is_some_and(|m| !m.combat.is_nimbus_effect_active(e as u32))
        {
            self.send_spell_effect(id, e as u32, 500, 0, true, 3000, true, 0);
        }
    }
}

impl Server {
    /// `EntRef` of a client or NPC by entity id
    pub(crate) fn mob_entref(&self, id: u16) -> Option<eq_quest_lua::EntRef> {
        if self.entity.clients.contains_key(&id) {
            Some(eq_quest_lua::EntRef::client(u32::from(id)))
        } else {
            self.entity
                .npcs
                .contains_key(&id)
                .then(|| eq_quest_lua::EntRef::npc(u32::from(id)))
        }
    }

    /// EVENT_DAMAGE_GIVEN (on the attacker) and EVENT_DAMAGE_TAKEN (on the target) of `Mob::CommonDamage`,
    /// raised for the final damage. `Some(damage)` when a script of the target answered with an override
    /// (above 0: that damage; below 0: none). Skipped at once when no script mentions the events.
    pub(crate) fn quest_damage_events(
        &mut self,
        source: u16,
        target: u16,
        damage: i64,
        spell: Option<(u16, bool)>,
        skill: usize,
    ) -> Option<i64> {
        let q = self.quests.as_ref()?;
        let (given, taken) = (
            q.event_mentioned("damage_given"),
            q.event_mentioned("damage_taken"),
        );
        if !given && !taken {
            return None;
        }
        use crate::quest::Event;
        let (spell_id, tic) = spell.map_or((0xFFFF, 0), |(s, _)| (u32::from(s), 0));
        // what CommonDamage was called with: a script's own flags, else a swing is avoidable and a spell is not
        let (avoidable, buffslot) = self.damage_opts.unwrap_or((spell.is_none(), -1));
        let avoidable = u8::from(avoidable);
        // entity_id damage spell skill damage_shield avoidable buffslot buff_tic special
        let data = |who: u16| {
            format!("{who} {damage} {spell_id} {skill} 0 {avoidable} {buffslot} {tic} 0")
        };
        let (src, tgt) = (self.mob_entref(source), self.mob_entref(target));
        if given && let (Some(a), Some(t)) = (src, tgt) {
            let d = data(target);
            if a.kind == eq_quest_lua::EntKind::Client {
                self.quest_event_player_ex(Event::DamageGiven, source, &d, 0, None, Some(t));
            } else {
                self.quest_event_npc(Event::DamageGiven, source, Some(t), &d, 0, &[]);
            }
        }
        if taken && let Some(t) = tgt {
            let d = data(source);
            let r = if t.kind == eq_quest_lua::EntKind::Client {
                self.quest_event_player_ex(Event::DamageTaken, target, &d, 0, None, src)
            } else {
                self.quest_event_npc(Event::DamageTaken, target, src, &d, 0, &[])
            };
            return match r {
                0 => None,
                r if r > 0 => Some(i64::from(r)),
                _ => Some(0),
            };
        }
        None
    }
}

#[cfg(test)]
mod event_tests {
    use std::sync::Arc;

    use eq_formulas::combat::DamageHitInfo;

    use crate::client::{Client, ClientState, ConnState};
    use crate::npc::Npc;
    use crate::npc_types::NpcType;

    /// EVENT_DAMAGE_GIVEN / EVENT_DAMAGE_TAKEN (a script's answer replaces the damage), EVENT_TARGET_CHANGE
    /// and EVENT_NPC_SLAY, all through a real script and the real hit path.
    #[tokio::test]
    async fn scripts_see_damage_target_changes_and_slays() {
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
        c.name = b"Hero".to_vec();
        c.current_hp = 100;
        c.max_hp = 100;
        let cid = s.entity.add_client(c);
        let mut n = Npc::new(Arc::new(NpcType::default()), 0, [0.0; 4], None);
        n.max_hp = 1000;
        n.current_hp = 1000;
        let nid = s.add_npc(n);
        let dir = std::env::temp_dir().join(format!("zz_events_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("global")).unwrap();
        std::fs::write(
            dir.join("global/player.lua"),
            "function event_damage_taken(e)\n\
               e.self:SetEntityVariable('taken', e.damage .. ':' .. e.entity_id .. ':' .. e.skill_id .. ':' .. e.spell_id)\n\
               return 3\n\
             end\n\
             function event_target_change(e) e.self:SetEntityVariable('target', tostring(e.other.valid)) end\n",
        )
        .unwrap();
        std::fs::write(
            dir.join("global/global_npc.lua"),
            "function event_damage_given(e) e.self:SetEntityVariable('gave', e.damage .. ':' .. e.entity_id) end\n\
             function event_slay(e) e.self:SetEntityVariable('slew', tostring(e.other.valid)) end\n",
        )
        .unwrap();
        s.quests = Some(crate::quest::Quests::start(
            vec![dir.clone()],
            vec![],
            "qeynos2",
            0,
            s.spells.valid(),
            std::collections::HashMap::new(),
            (2, 0, "North Qeynos".into()),
            None,
        ));
        let var = |s: &crate::Server, id: u16, k: &str| {
            s.quest_prox.npc_vars.get(&(id, k.to_string())).cloned()
        };
        // the NPC hits the client for 10, the script of the client answers 3
        let hit = DamageHitInfo {
            damage_done: 10,
            skill: 8,
            ..Default::default()
        };
        s.apply_damage(nid, cid, &hit, None, false).await;
        s.quest_flush().await;
        assert_eq!(
            var(&s, cid, "taken").as_deref(),
            Some(format!("10:{nid}:8:65535")).as_deref()
        );
        assert_eq!(var(&s, nid, "gave"), Some(format!("10:{cid}")));
        assert_eq!(
            s.entity.clients[&cid].combat_hp(),
            97,
            "the override replaced the 10"
        );
        // a target change reaches the script of the client, the same target again does not
        s.handle_melee_target(
            cid,
            eq_rof2::ops::OP_TargetMouse,
            &u32::from(nid).to_le_bytes(),
        );
        s.quest_flush().await;
        assert_eq!(var(&s, cid, "target").as_deref(), Some("true"));
        s.entity
            .clients
            .get_mut(&cid)
            .unwrap()
            .pending_events
            .clear();
        s.quest_prox.npc_vars.remove(&(cid, "target".to_string()));
        s.handle_melee_target(
            cid,
            eq_rof2::ops::OP_TargetMouse,
            &u32::from(nid).to_le_bytes(),
        );
        s.quest_flush().await;
        assert_eq!(var(&s, cid, "target"), None);
        // an NPC that kills a player is told
        s.entity.clients.get_mut(&cid).unwrap().current_hp = -9;
        let big = DamageHitInfo {
            damage_done: 5000,
            ..Default::default()
        };
        s.apply_damage(nid, cid, &big, None, false).await;
        s.quest_flush().await;
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(var(&s, nid, "slew").as_deref(), Some("true"));
    }

    /// `NPC::Death` -> `RemoveFromTargets` -> `Mob::RemoveFromHateList` -> `SetTarget(nullptr)`: a client that had the dying NPC
    /// targeted loses the target and its script gets EVENT_TARGET_CHANGE with nobody (`e.other.valid` false).
    #[tokio::test]
    async fn a_target_that_dies_is_a_target_change_with_nobody() {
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
        c.name = b"Hero".to_vec();
        c.current_hp = 100;
        c.max_hp = 100;
        let cid = s.entity.add_client(c);
        let mut n = Npc::new(Arc::new(NpcType::default()), 0, [0.0; 4], None);
        n.max_hp = 1000;
        n.current_hp = 1000;
        let nid = s.add_npc(n);
        let dir = std::env::temp_dir().join(format!("zz_events_dies_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("global")).unwrap();
        std::fs::write(
            dir.join("global/player.lua"),
            "function event_target_change(e) e.self:SetEntityVariable('target', tostring(e.other.valid)) end\n",
        )
        .unwrap();
        s.quests = Some(crate::quest::Quests::start(
            vec![dir.clone()],
            vec![],
            "qeynos2",
            0,
            s.spells.valid(),
            std::collections::HashMap::new(),
            (2, 0, "North Qeynos".into()),
            None,
        ));
        s.handle_melee_target(
            cid,
            eq_rof2::ops::OP_TargetMouse,
            &u32::from(nid).to_le_bytes(),
        );
        s.quest_flush().await;
        let var =
            |s: &crate::Server, k: &str| s.quest_prox.npc_vars.get(&(cid, k.to_string())).cloned();
        assert_eq!(var(&s, "target").as_deref(), Some("true"));
        let kill = DamageHitInfo {
            damage_done: 5000,
            ..Default::default()
        };
        s.apply_damage(cid, nid, &kill, None, false).await;
        s.quest_flush().await;
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(s.entity.clients[&cid].combat.target, None);
        assert_eq!(var(&s, "target").as_deref(), Some("false"));
    }

    /// `NPC::Death` takes the dying NPC out of its attackers' targets (attack.cpp:2551, EVENT_TARGET_CHANGE of the client)
    /// before the slay events (attack.cpp:2948): an NPC kills another and the client that had it targeted hears of the lost
    /// target first, of the slay second.
    #[tokio::test]
    async fn the_target_change_of_a_dying_npc_comes_before_its_slay_event() {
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
        c.name = b"Hero".to_vec();
        c.current_hp = 100;
        c.max_hp = 100;
        let cid = s.entity.add_client(c);
        let mk = |s: &mut crate::Server| {
            let mut n = Npc::new(Arc::new(NpcType::default()), 0, [0.0; 4], None);
            n.max_hp = 1000;
            n.current_hp = 1000;
            s.add_npc(n)
        };
        let (victim, slayer) = (mk(&mut s), mk(&mut s));
        let dir = std::env::temp_dir().join(format!("zz_events_order_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("global")).unwrap();
        // both handlers add a letter to one entity variable of the client
        let add = "local c = eq.get_entity_list():GetClientByName('Hero'); \
                   c:SetEntityVariable('log', c:GetEntityVariable('log') .. '";
        std::fs::write(
            dir.join("global/player.lua"),
            format!("function event_target_change(e) {add}t') end\n"),
        )
        .unwrap();
        std::fs::write(
            dir.join("global/global_npc.lua"),
            format!("function event_slay(e) {add}s') end\n"),
        )
        .unwrap();
        s.quests = Some(crate::quest::Quests::start(
            vec![dir.clone()],
            vec![],
            "qeynos2",
            0,
            s.spells.valid(),
            std::collections::HashMap::new(),
            (2, 0, "North Qeynos".into()),
            None,
        ));
        s.entity.clients.get_mut(&cid).unwrap().combat.target = Some(victim);
        let kill = DamageHitInfo {
            damage_done: 5000,
            ..Default::default()
        };
        s.apply_damage(slayer, victim, &kill, None, false).await;
        s.quest_flush().await;
        let log = s
            .quest_prox
            .npc_vars
            .get(&(cid, "log".to_string()))
            .cloned();
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(log.as_deref(), Some("ts"));
    }

    /// `RemoveFromTargets` -> `Mob::RemoveFromHateList` -> `SetTarget(top hate)` on every mob (not only the clients): an NPC that
    /// had the dying NPC targeted takes the one it hates most as its target (nobody when it has none) and its script gets
    /// EVENT_TARGET_CHANGE with it as `other`.
    #[tokio::test]
    async fn an_npc_that_had_the_dying_npc_targeted_is_told_its_next_target() {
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
        c.name = b"Hero".to_vec();
        c.current_hp = 100;
        c.max_hp = 100;
        let cid = s.entity.add_client(c);
        let mk = |s: &mut crate::Server| {
            let mut n = Npc::new(Arc::new(NpcType::default()), 0, [0.0; 4], None);
            n.max_hp = 1000;
            n.current_hp = 1000;
            s.add_npc(n)
        };
        let victim = mk(&mut s);
        let (with_hate, without) = (mk(&mut s), mk(&mut s));
        for (npc, others) in [(with_hate, true), (without, false)] {
            let n = s.entity.npcs.get_mut(&npc).unwrap();
            n.combat.hate.add(victim, 1, 1);
            if others {
                n.combat.hate.add(cid, 5, 5);
            }
            n.combat.target = Some(victim);
        }
        let dir = std::env::temp_dir().join(format!("zz_events_npc_tc_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("global")).unwrap();
        std::fs::write(
            dir.join("global/global_npc.lua"),
            "function event_target_change(e) local c = eq.get_entity_list():GetClientByName('Hero'); \
             c:SetEntityVariable('log', c:GetEntityVariable('log') .. tostring(e.other.valid)) end\n",
        )
        .unwrap();
        s.quests = Some(crate::quest::Quests::start(
            vec![dir.clone()],
            vec![],
            "qeynos2",
            0,
            s.spells.valid(),
            std::collections::HashMap::new(),
            (2, 0, "North Qeynos".into()),
            None,
        ));
        let kill = DamageHitInfo {
            damage_done: 5000,
            ..Default::default()
        };
        s.apply_damage(cid, victim, &kill, None, false).await;
        s.quest_flush().await;
        let log = s
            .quest_prox
            .npc_vars
            .get(&(cid, "log".to_string()))
            .cloned();
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(s.entity.npcs[&with_hate].combat.target, Some(cid));
        assert_eq!(s.entity.npcs[&without].combat.target, None);
        // the NPC of the lower id first: the one with the client on its hate list has somebody, the other nobody
        assert_eq!(log.as_deref(), Some("truefalse"));
    }

    /// A server with a client "Hero", Hero's pet, an NPC that will kill it and a global NPC script
    fn pet_death_fixture(
        script: &str,
        tag: &str,
    ) -> (crate::Server, u16, u16, u16, std::path::PathBuf) {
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
        c.name = b"Hero".to_vec();
        c.current_hp = 100;
        c.max_hp = 100;
        let cid = s.entity.add_client(c);
        let mk = || {
            let mut n = Npc::new(Arc::new(NpcType::default()), 0, [0.0; 4], None);
            n.max_hp = 1000;
            n.current_hp = 1000;
            n
        };
        let mut pet = mk();
        pet.pet = Some(crate::pets::PetState::new(
            cid,
            vec![],
            crate::pets::pet_type::NORMAL,
            5,
            0,
        ));
        let (pet, killer) = (s.add_npc(pet), s.add_npc(mk()));
        let dir = std::env::temp_dir().join(format!("zz_events_pet_{tag}_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("global")).unwrap();
        std::fs::write(dir.join("global/global_npc.lua"), script).unwrap();
        s.quests = Some(crate::quest::Quests::start(
            vec![dir.clone()],
            vec![],
            "qeynos2",
            0,
            s.spells.valid(),
            std::collections::HashMap::new(),
            (2, 0, "North Qeynos".into()),
            None,
        ));
        (s, cid, pet, killer, dir)
    }

    /// `NPC::Death` runs for the pet of a client too: its EVENT_DEATH, the killer NPC's EVENT_NPC_SLAY and its own
    /// EVENT_DEATH_COMPLETE (attack.cpp:2450-3290); it leaves no corpse and its owner's buttons fall back. Before, a client's
    /// pet died through a shortcut that raised none of them.
    #[tokio::test]
    async fn a_pet_of_a_client_that_dies_raises_the_npc_events() {
        let add = "local c = eq.get_entity_list():GetClientByName('Hero'); \
                   c:SetEntityVariable('log', c:GetEntityVariable('log') .. '";
        let script = format!(
            "function event_death(e) {add}x') end\n\
             function event_slay(e) {add}s') end\n\
             function event_death_complete(e) {add}d') end\n"
        );
        let (mut s, cid, pet, killer, dir) = pet_death_fixture(&script, "log");
        let kill = DamageHitInfo {
            damage_done: 5000,
            ..Default::default()
        };
        s.apply_damage(killer, pet, &kill, None, false).await;
        s.quest_flush().await;
        let log = s
            .quest_prox
            .npc_vars
            .get(&(cid, "log".to_string()))
            .cloned();
        let _ = std::fs::remove_dir_all(&dir);
        assert!(!s.entity.npcs.contains_key(&pet));
        assert!(
            !s.entity.corpses.contains_key(&pet),
            "a pet leaves no corpse"
        );
        // EVENT_DEATH of the pet, EVENT_NPC_SLAY (Lua's `event_slay`) of its killer, EVENT_DEATH_COMPLETE of the pet
        assert_eq!(log.as_deref(), Some("xsd"));
    }

    /// A script that answers EVENT_DEATH of a pet with a non-zero value keeps it alive at 0 hit points (NPC::Death returns).
    #[tokio::test]
    async fn a_script_can_keep_the_pet_of_a_client_alive() {
        let (mut s, _cid, pet, killer, dir) = pet_death_fixture(
            "function event_death(e) if e.self:GetHP() <= 0 then return 1 end return 0 end\n",
            "veto",
        );
        let kill = DamageHitInfo {
            damage_done: 5000,
            ..Default::default()
        };
        s.apply_damage(killer, pet, &kill, None, false).await;
        s.quest_flush().await;
        let _ = std::fs::remove_dir_all(&dir);
        assert!(s.entity.npcs.contains_key(&pet), "the pet is still there");
    }

    /// A player's death raises EVENT_DEATH (the killer, damage and skill; a non-zero answer keeps the
    /// player alive at 0 hp) and EVENT_DEATH_COMPLETE (Client::Death). Before, neither was raised.
    #[tokio::test]
    async fn a_player_death_raises_death_and_death_complete() {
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
        c.name = b"Hero".to_vec();
        c.max_hp = 100;
        c.current_hp = -5;
        c.admin = 255;
        c.pp.gm = 1;
        let cid = s.entity.add_client(c);
        let nid = s.add_npc(Npc::new(Arc::new(NpcType::default()), 0, [0.0; 4], None));
        let dir = std::env::temp_dir().join(format!("zz_pdeath_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("global")).unwrap();
        std::fs::write(
            dir.join("global/player.lua"),
            "function event_death(e)\n\
               e.self:SetEntityVariable('death', e.killer_id .. ':' .. e.damage .. ':' .. e.skill .. ':' .. tostring(e.other.valid))\n\
               if e.damage == 5 then return 1 end\n\
             end\n\
             function event_death_complete(e) e.self:SetEntityVariable('complete', e.killer_id .. ':' .. e.damage) end\n",
        )
        .unwrap();
        s.quests = Some(crate::quest::Quests::start(
            vec![dir.clone()],
            vec![],
            "qeynos2",
            0,
            s.spells.valid(),
            std::collections::HashMap::new(),
            (2, 0, "North Qeynos".into()),
            None,
        ));
        let var = |s: &crate::Server, id: u16, k: &str| {
            s.quest_prox.npc_vars.get(&(id, k.to_string())).cloned()
        };
        // the script spares a death by 5 damage: alive at 0 hp, no death complete
        let hit = |d| DamageHitInfo {
            damage_done: d,
            skill: 8,
            ..Default::default()
        };
        let id = s.client_melee_death(cid, nid, &hit(5), None, None).await;
        s.quest_flush().await;
        assert_eq!(id, cid);
        assert_eq!(var(&s, cid, "death"), Some(format!("{nid}:5:8:true")));
        assert_eq!(var(&s, cid, "complete"), None);
        assert!(!s.entity.clients[&cid].combat.dead);
        assert_eq!(s.entity.clients[&cid].combat_hp(), 0);
        // a death by 7 goes through
        let id = s.client_melee_death(cid, nid, &hit(7), None, None).await;
        s.quest_flush().await;
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(var(&s, id, "complete"), Some(format!("{nid}:7")));
        assert!(s.entity.clients[&id].combat.dead);
    }

    /// `Mob::Kill` on a client is `Client::Death(this, 0, SPELL_UNKNOWN, SkillHandtoHand)`: the arena death
    /// touch of the Omens of War trial scripts. No experience is lost (the killer is a client), the corpse
    /// is a PVP one unless the victim was dueling, and once the corpse has the old id the killer of
    /// EVENT_DEATH_COMPLETE is id 0. Before, `client:Kill()` did nothing.
    #[tokio::test]
    async fn a_script_kill_of_a_client_is_a_death() {
        let (mut s, _) = crate::itest::server(
            0,
            crate::itest::dead_db(),
            vec![crate::itest::test_zone_row()],
        );
        s.zone = Some(crate::zone::Zone::new(
            &s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0,
        ));
        s.rules.set("Character:LeaveNakedCorpses", "true");
        let dir = std::env::temp_dir().join(format!("zz_skill_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("global")).unwrap();
        std::fs::write(
            dir.join("global/player.lua"),
            "function event_say(e) e.self:Kill() end\n\
             function event_death(e)\n\
               e.self:SetEntityVariable('death', e.killer_id .. ':' .. e.damage .. ':' .. tostring(e.spell.valid) .. ':' .. e.skill)\n\
             end\n\
             function event_death_complete(e) e.self:SetEntityVariable('complete', e.killer_id .. ':' .. e.skill) end\n",
        )
        .unwrap();
        s.quests = Some(crate::quest::Quests::start(
            vec![dir.clone()],
            vec![],
            "qeynos2",
            0,
            s.spells.valid(),
            std::collections::HashMap::new(),
            (2, 0, "North Qeynos".into()),
            None,
        ));
        // (name, GM, loaded, dueling); all invulnerable, which `Client::Death` does not ask
        let mut ids = vec![];
        for (name, gm, loaded, dueling) in [
            ("Hero", 0, true, false),
            ("Admin", 1, true, false),
            ("Duelist", 0, true, true),
            ("Loading", 0, false, false),
        ] {
            let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
            c.client_state = ClientState::Connected;
            c.conn_state = if loaded {
                ConnState::ClientConnectFinished
            } else {
                ConnState::ReceivedZoneEntry
            };
            c.name = name.as_bytes().to_vec();
            c.level = 60;
            c.pp.exp = 100_000_000;
            c.max_hp = 100;
            c.current_hp = 100;
            c.pp.gm = gm;
            c.gminvul = true;
            c.dueling = dueling;
            ids.push(s.entity.add_client(c));
        }
        let var = |s: &crate::Server, id: u16, k: &str| {
            s.quest_prox.npc_vars.get(&(id, k.to_string())).cloned()
        };
        let kill = async |s: &mut crate::Server, id: u16| {
            s.quest_event_player(crate::quest::Event::Say, id, "die");
            s.quest_flush().await;
        };
        let new_id = |s: &crate::Server, name: &[u8]| s.entity.by_name(name).unwrap();

        let hero = ids[0];
        kill(&mut s, hero).await;
        let id = new_id(&s, b"Hero");
        assert_ne!(id, hero);
        let c = &s.entity.clients[&id];
        assert!(c.combat.dead);
        assert_eq!({ c.pp.exp }, 100_000_000);
        assert_eq!(var(&s, id, "death"), Some(format!("{hero}:0:false:28")));
        assert_eq!(var(&s, id, "complete"), Some("0:28".into()));
        assert_eq!(
            s.entity.corpses[&hero].player.as_ref().unwrap().killed_by,
            crate::player_corpse::killed_by::PVP
        );
        // a second kill of the dead client does nothing
        s.quest_prox.npc_vars.clear();
        kill(&mut s, id).await;
        assert_eq!(var(&s, id, "death"), None);
        assert_eq!(new_id(&s, b"Hero"), id);

        // a GM dies too, and leaves no corpse
        let gm = ids[1];
        kill(&mut s, gm).await;
        assert_eq!(new_id(&s, b"Admin"), gm);
        assert!(s.entity.clients[&gm].combat.dead);
        assert_eq!(var(&s, gm, "complete"), Some(format!("{gm}:28")));

        let duelist = ids[2];
        kill(&mut s, duelist).await;
        assert!(!s.entity.clients[&new_id(&s, b"Duelist")].dueling);
        assert_eq!(
            s.entity.corpses[&duelist]
                .player
                .as_ref()
                .unwrap()
                .killed_by,
            crate::player_corpse::killed_by::NPC
        );

        // not `ClientFinishedLoading`
        let loading = ids[3];
        kill(&mut s, loading).await;
        assert!(!s.entity.clients[&loading].combat.dead);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// `Mob::GetOwnerID` is `ownerid`, which every pet and charmed mob has; a swarm pet has none, and
    /// `Mob::GetOwner` finds its owner in its swarm info. An owner who is gone is no owner. Before, only a
    /// merc had an owner, and an NPC pet's `GetUltimateOwner` was itself.
    #[tokio::test]
    async fn a_script_sees_the_owner_of_every_kind_of_pet() {
        let (mut s, _) = crate::itest::server(
            0,
            crate::itest::dead_db(),
            vec![crate::itest::test_zone_row()],
        );
        s.zone = Some(crate::zone::Zone::new(
            &s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0,
        ));
        let dir = std::env::temp_dir().join(format!("zz_owner_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("global")).unwrap();
        std::fs::write(
            dir.join("global/player.lua"),
            "local function see(m)\n\
               m:SetEntityVariable('o', m:GetOwnerID() .. ':' .. m:GetOwner():GetID() .. ':' .. tostring(m:HasOwner()) .. ':' .. m:GetUltimateOwner():GetID())\n\
             end\n\
             function event_say(e)\n\
               see(e.self)\n\
               for n in eq.get_entity_list():GetNPCList().entries do see(n) end\n\
             end\n",
        )
        .unwrap();
        s.quests = Some(crate::quest::Quests::start(
            vec![dir.clone()],
            vec![],
            "qeynos2",
            0,
            s.spells.valid(),
            std::collections::HashMap::new(),
            (2, 0, "North Qeynos".into()),
            None,
        ));
        let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
        c.client_state = ClientState::Connected;
        c.conn_state = ConnState::ClientConnectFinished;
        c.name = b"Hero".to_vec();
        c.current_hp = 100;
        c.max_hp = 100;
        let player = s.entity.add_client(c);
        let npc = || crate::npc::Npc::new(Default::default(), 0, [0.0; 4], None);
        let boss = s.add_npc(npc());
        let mut pet = |owner: u16, ty: u8| {
            let mut n = npc();
            n.pet = Some(crate::pets::PetState::new(owner, vec![], ty, 0, 0));
            s.add_npc(n)
        };
        let boss_pet = pet(boss, crate::pets::pet_type::NORMAL);
        let player_pet = pet(player, crate::pets::pet_type::NORMAL);
        let charmed = pet(player, crate::pets::pet_type::CHARMED);
        let mut n = npc();
        n.swarm = Some(crate::pet_kinds::SwarmInfo {
            owner_bonus: Default::default(),
            owner: player,
            duration: crate::timer::Timer::new(60_000),
            target: 0,
        });
        let swarm = s.add_npc(n);
        let see = async |s: &mut crate::Server, id: u16| {
            s.quest_prox.npc_vars.clear();
            s.quest_event_player(crate::quest::Event::Say, player, "owners");
            s.quest_flush().await;
            s.quest_prox.npc_vars[&(id, "o".to_string())].clone()
        };
        let owned = |o: u16| format!("{o}:{o}:true:{o}");

        assert_eq!(see(&mut s, boss).await, format!("0:0:false:{boss}"));
        assert_eq!(see(&mut s, player).await, format!("0:0:false:{player}"));
        assert_eq!(see(&mut s, boss_pet).await, owned(boss));
        assert_eq!(see(&mut s, player_pet).await, owned(player));
        assert_eq!(see(&mut s, charmed).await, owned(player));
        assert_eq!(
            see(&mut s, swarm).await,
            format!("0:{player}:false:{player}")
        );
        // a client an NPC charmed
        s.entity.clients.get_mut(&player).unwrap().charmed_by = Some(boss);
        assert_eq!(see(&mut s, player).await, owned(boss));
        s.entity.npcs.remove(&boss);
        assert_eq!(see(&mut s, boss_pet).await, format!("0:0:false:{boss_pet}"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// `Mob::RemoveFromHateList` (mob.cpp:4949-4963): the NPC's next target is `GetMobWithMostHateOnList`, which skips a mezzed
    /// entry for any ordinary one, not the plain hate top; and an NPC whose list empties runs `AI_Event_NoLongerEngaged`
    /// (EVENT_COMBAT 0) before the `SetTarget` that raises EVENT_TARGET_CHANGE.
    #[tokio::test]
    async fn an_npc_that_loses_its_target_takes_the_smart_hate_top_and_leaves_combat_first() {
        let (mut s, _) = crate::itest::server(
            0,
            crate::itest::dead_db(),
            vec![crate::itest::test_zone_row()],
        );
        s.zone = Some(crate::zone::Zone::new(
            &s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0,
        ));
        let mut ids = vec![];
        for name in ["Hero", "Zed"] {
            let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
            c.client_state = ClientState::Connected;
            c.conn_state = ConnState::ClientConnectFinished;
            c.name = name.as_bytes().to_vec();
            c.current_hp = 100;
            c.max_hp = 100;
            ids.push(s.entity.add_client(c));
        }
        let (cid, zed) = (ids[0], ids[1]);
        // Hero hates most but is mezzed: any ordinary entry beats it
        s.cl(cid).unwrap().buffs.mezzed = true;
        let mk = |s: &mut crate::Server| {
            let mut n = Npc::new(Arc::new(NpcType::default()), 0, [0.0; 4], None);
            n.max_hp = 1000;
            n.current_hp = 1000;
            s.add_npc(n)
        };
        let victim = mk(&mut s);
        let (crowded, lonely) = (mk(&mut s), mk(&mut s));
        for npc in [crowded, lonely] {
            let n = s.entity.npcs.get_mut(&npc).unwrap();
            n.combat.hate.add(victim, 1, 1);
            n.combat.target = Some(victim);
            n.ai.engaged = true;
            n.ai.combat_event = true;
            n.ai.assist_cap = 3;
        }
        // an NPC that targets the victim without hate (a script's SetTarget): only its target is cleared
        let idle = mk(&mut s);
        let n = s.entity.npcs.get_mut(&idle).unwrap();
        n.combat.target = Some(victim);
        n.ai.engaged = true;
        n.ai.assist_cap = 3;
        n.ai_walking_timer.start(777);
        n.mv.nav[0] = 5.0;
        let n = s.entity.npcs.get_mut(&crowded).unwrap();
        n.combat.hate.add(cid, 300, 0);
        n.combat.hate.add(zed, 10, 0);
        let dir = std::env::temp_dir().join(format!("zz_events_npc_smart_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("global")).unwrap();
        std::fs::write(
            dir.join("global/global_npc.lua"),
            "local function log(e, s) local c = eq.get_entity_list():GetClientByName('Hero'); \
               local k = 'log' .. e.self:GetID(); c:SetEntityVariable(k, c:GetEntityVariable(k) .. s) end\n\
             function event_combat(e) log(e, 'c' .. tostring(e.joined)) end\n\
             function event_target_change(e) log(e, 't' .. (e.other.valid and e.other:GetName() or 'nil')) end\n",
        )
        .unwrap();
        s.quests = Some(crate::quest::Quests::start(
            vec![dir.clone()],
            vec![],
            "qeynos2",
            0,
            s.spells.valid(),
            std::collections::HashMap::new(),
            (2, 0, "North Qeynos".into()),
            None,
        ));
        let kill = DamageHitInfo {
            damage_done: 5000,
            ..Default::default()
        };
        s.apply_damage(cid, victim, &kill, None, false).await;
        s.quest_flush().await;
        let var = |s: &crate::Server, id: u16| {
            s.quest_prox
                .npc_vars
                .get(&(cid, format!("log{id}")))
                .cloned()
        };
        let (a, b) = (var(&s, crowded), var(&s, lonely));
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(s.entity.npcs[&crowded].combat.target, Some(zed));
        assert_eq!(a.as_deref(), Some("tZed"));
        // EVENT_COMBAT 0 first, then the empty target
        assert_eq!(b.as_deref(), Some("cfalsetnil"));
        // `ResetAssistCap()` (mob.cpp:4955-4957) of the NPC whose list emptied, not of the other
        assert_eq!(s.entity.npcs[&lonely].ai.assist_cap, 0);
        assert_eq!(s.entity.npcs[&crowded].ai.assist_cap, 3);
        let n = &s.entity.npcs[&idle];
        assert_eq!(n.combat.target, None);
        assert_eq!(n.ai_walking_timer.duration(), 777, "no leaving combat");
        assert_eq!(n.mv.nav[0], 5.0, "its navigation goes on");
        assert_eq!(n.ai.assist_cap, 3);
    }
}
