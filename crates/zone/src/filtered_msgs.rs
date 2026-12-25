//! The client message filters (`eqFilterType`, set by the client's `OP_SetServerFilter`) as the server
//! applies them: `Client::FilteredMessageCheck`, `FilteredMessageString`, `EntityList::FilteredMessageCloseString`,
//! the filter of `Client::QueuePacket` (a hidden type drops the packet), and the filtered text the
//! combat code sends with them: the damage packets of `Mob::CommonDamage` (who gets one, and under which
//! filter), "X hit Y for N points of non-melee damage", the damage over time lines, and the heal lines
//! of `Mob::HealDamage`.
//!
//! Kept C++ behavior: a group-only filter drops a message only for a client without a group (and, in a raid,
//! only when the sender is not a client); a member of another group still gets it.
//! Not ported: the damage shield lines (`FromDamageShield`), bots.

use crate::Server;
use crate::combat::{Body, dist_squared};
use crate::live_opcodes::{HIDE, SHOW_GROUP_ONLY, SHOW_SELF_ONLY};

/// `eqFilterType`
pub const F_NONE: usize = 0;
pub const F_SOCIALS: usize = 2;
pub const F_PC_SPELLS: usize = 8;
pub const F_NPC_SPELLS: usize = 9;
pub const F_SPELL_CRITS: usize = 11;
pub const F_MELEE_CRITS: usize = 12;
pub const F_SPELL_DAMAGE: usize = 13;
pub const F_MY_MISSES: usize = 14;
pub const F_OTHERS_MISS: usize = 15;
pub const F_OTHERS_HIT: usize = 16;
pub const F_DAMAGE_SHIELDS: usize = 18;
pub const F_DOT: usize = 19;
pub const F_PET_HITS: usize = 20;
pub const F_PET_MISSES: usize = 21;
pub const F_HEAL_OVER_TIME: usize = 24;
pub const F_STUNS: usize = 27;
pub const F_STRIKETHROUGH: usize = 26;

/// `Chat::NonMelee`, `Chat::DotDamage`
pub const CHAT_NON_MELEE: u32 = 283;
pub const CHAT_DOT_DAMAGE: u32 = 325;

/// string ids (zone/string_ids.h)
pub const YOU_HEALED: u32 = 419;
pub const YOU_HEAL: u32 = 9068;
pub const YOUR_HIT_DOT: u32 = 9072;
pub const HIT_NON_MELEE: u32 = 9073;
pub const YOU_TAKE_DOT: u32 = 12954;
pub const HOT_HEAL_SELF: u32 = 12976;
pub const HOT_HEAL_OTHER: u32 = 12997;
pub const HOT_HEALED_OTHER: u32 = 12998;
pub const OTHER_HIT_DOT: u32 = 13327;

impl Server {
    /// The clients within `range` (`<=`) of a point.
    fn clients_near(&self, from: Body, range: f32) -> Vec<u16> {
        self.entity
            .clients
            .values()
            .filter(|c| dist_squared((*c).into(), from) <= range * range)
            .map(|c| c.id)
            .collect()
    }

    /// The lines `Mob::DoAttack` and `Mob::TryCriticalHit` send for a swing: "You strike through
    /// your opponent's defenses!", the critical hit, slay undead, deadly strike, crippling blow
    /// (with the defender's "staggers") and finishing blow lines (`Range:CriticalDamage`, the melee
    /// crit filter).
    pub(crate) fn melee_hit_messages(
        &mut self,
        source: u16,
        target: u16,
        hit: &eq_formulas::combat::DamageHitInfo,
        staggered: bool,
    ) {
        use eq_formulas::combat::*;
        const STRIKETHROUGH_STRING: u32 = 9078;
        const STAGGERS: u32 = 1022;
        const CHAT_STRIKETHROUGH: u32 = 339;
        const CHAT_MELEE_CRIT: u32 = 301;
        if hit.strike_through {
            self.filtered_message_string(
                source,
                Some(source),
                CHAT_STRIKETHROUGH,
                F_STRIKETHROUGH,
                STRIKETHROUGH_STRING,
                &[],
            );
        }
        let id = hit.critical_type;
        if id == 0 || hit.damage_done <= 0 {
            return;
        }
        let name = self.clean_name(source);
        // slay undead tells the damage before the flat minimum is added, the others after; none counts the heroic
        // damage that comes after the critical
        let shown = if matches!(id, MALE_SLAY_UNDEAD_MSG | FEMALE_SLAY_UNDEAD_MSG) {
            hit.damage_done - hit.min_damage
        } else {
            hit.damage_done
        } - hit.heroic_extra;
        let amount = shown.to_string();
        let range = self.rules.i("Range:CriticalDamage") as f32;
        let args: &[&[u8]] = if id == FINISHING_BLOW_MSG {
            &[&name]
        } else {
            &[&name, amount.as_bytes()]
        };
        self.filtered_message_close_string(
            source,
            false,
            range,
            CHAT_MELEE_CRIT,
            F_MELEE_CRITS,
            id as u32,
            None,
            args,
        );
        if id == CRIPPLING_STRIKE_MSG
            && staggered
            && let Some(from) = self.combat_body(target)
        {
            // GetName(): the raw name, with its numbers
            let name: Vec<u8> = self
                .entity
                .clients
                .get(&source)
                .map(|c| c.name.to_vec())
                .or_else(|| self.entity.npcs.get(&source).map(|n| n.name.to_vec()))
                .unwrap_or_default()
                .into_iter()
                .take_while(|&b| b != 0)
                .collect();
            let range = self.rules.i("Range:Emote") as f32;
            for c in self.entity.clients.values_mut() {
                if c.id != target && dist_squared((&*c).into(), from) <= range * range {
                    c.message_string_args(crate::worldserver::chat::EMOTE, STAGGERS, &[&name]);
                }
            }
        }
    }

    /// `Client::FilteredMessageCheck(sender, filter)`: should client `to` see it?
    pub(crate) fn filtered_message_check(
        &self,
        to: u16,
        sender: Option<u16>,
        filter: usize,
    ) -> bool {
        let Some(c) = self.entity.clients.get(&to) else {
            return false;
        };
        let mode = if filter == F_NONE {
            return true;
        } else {
            c.filters[filter]
        };
        if mode == HIDE {
            return false;
        }
        if sender != Some(to) && mode == SHOW_SELF_ONLY {
            return false;
        }
        if let Some(s) = sender
            && mode == SHOW_GROUP_ONLY
        {
            let me = String::from_utf8_lossy(&c.name).to_string();
            if self.groups.get_group_by_client_name(&me).is_some() {
                // a member of the sender's group sees it; so does anyone else (the C++ never says no here)
                return true;
            }
            let sender_is_client = self.entity.clients.contains_key(&s);
            if sender_is_client && self.raids.by_member(&me).is_some() {
                return true;
            }
            return false;
        }
        true
    }

    /// `Client::FilteredMessageString(sender, type, filter, string_id, args...)`
    pub(crate) fn filtered_message_string(
        &mut self,
        to: u16,
        sender: Option<u16>,
        typ: u32,
        filter: usize,
        string_id: u32,
        args: &[&[u8]],
    ) {
        if !self.filtered_message_check(to, sender, filter) {
            return;
        }
        if let Some(c) = self.entity.clients.get_mut(&to) {
            c.message_string_args(typ, string_id, args);
        }
    }

    /// `Client::FilteredMessage(sender, type, filter, text)`
    pub(crate) fn filtered_message(
        &mut self,
        to: u16,
        sender: Option<u16>,
        typ: u32,
        filter: usize,
        text: &str,
    ) {
        if !self.filtered_message_check(to, sender, filter) {
            return;
        }
        if let Some(c) = self.entity.clients.get_mut(&to) {
            c.message(typ, text);
        }
    }

    /// `EntityList::FilteredMessageCloseString(sender, skipsender, range, type, filter, string_id, skip, args...)`
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn filtered_message_close_string(
        &mut self,
        sender: u16,
        skip_sender: bool,
        range: f32,
        typ: u32,
        filter: usize,
        string_id: u32,
        skip: Option<u16>,
        args: &[&[u8]],
    ) {
        let Some(from) = self.combat_body(sender) else {
            return;
        };
        for c in self.clients_near(from, range) {
            if Some(c) != skip && !(skip_sender && c == sender) {
                self.filtered_message_string(c, Some(sender), typ, filter, string_id, args);
            }
        }
    }

    /// `EntityList::FilteredMessageClose(sender, skipsender, range, type, filter, text)`
    pub(crate) fn filtered_message_close(
        &mut self,
        sender: u16,
        skip_sender: bool,
        range: f32,
        typ: u32,
        filter: usize,
        text: &str,
    ) {
        let Some(from) = self.combat_body(sender) else {
            return;
        };
        for c in self.clients_near(from, range) {
            if !(skip_sender && c == sender) {
                self.filtered_message(c, Some(sender), typ, filter, text);
            }
        }
    }

    /// `Client::QueuePacket(app, ack, CONNECTED, filter)`: a type the client hides is dropped (the
    /// other modes are not looked at for a packet).
    fn queue_filtered(&mut self, to: u16, op: eq_rof2::EmuOp, packet: &[u8], filter: usize) {
        if let Some(c) = self.entity.clients.get_mut(&to)
            && (filter == F_NONE || c.filters[filter] != HIDE)
        {
            c.queue_connected(op, packet.to_vec());
        }
    }

    /// `EntityList::QueueCloseClients(sender, app, ignore_sender, dist, skipped, ack, filter)`
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn queue_close_filtered(
        &mut self,
        sender: u16,
        op: eq_rof2::EmuOp,
        packet: &[u8],
        ignore_sender: bool,
        range: f32,
        skipped: Option<u16>,
        filter: usize,
    ) {
        let Some(from) = self.combat_body(sender) else {
            return;
        };
        for c in self.clients_near(from, range) {
            if !(ignore_sender && c == sender)
                && Some(c) != skipped
                && self.close_filter_passes(c, sender, filter)
            {
                self.queue_filtered(c, op, packet, filter);
            }
        }
    }

    /// What IsGroupMember(Mob*) can find: a client, a bot or a merc (an NPC may share a member's name)
    fn can_be_grouped(&self, id: u16) -> bool {
        let npc = self.entity.npcs.get(&id);
        self.entity.clients.contains_key(&id)
            || npc.is_some_and(|n| n.bot.is_some() || n.merc.is_some())
    }

    /// The filter modes of `QueueCloseClients` (entity.cpp): unlike `FilteredMessage*`, a group-only filter
    /// passes only the client itself and a member of its group.
    fn close_filter_passes(&self, to: u16, sender: u16, filter: usize) -> bool {
        let Some(c) = self.entity.clients.get(&to).filter(|c| c.connected()) else {
            return false;
        };
        match c.filters.get(filter) {
            _ if filter == F_NONE => true,
            Some(&SHOW_GROUP_ONLY) => {
                to == sender
                    || self.can_be_grouped(sender)
                        && self
                            .groups
                            .get_group_by_client_name(&String::from_utf8_lossy(&c.name))
                            .is_some_and(|g| {
                                g.has_member(&String::from_utf8_lossy(&self.clean_name(sender)))
                            })
            }
            Some(&SHOW_SELF_ONLY) => to == sender,
            mode => mode != Some(&HIDE),
        }
    }

    /// The `OP_Damage` of `Mob::CommonDamage` (not a buff tic): the pet's owner and the attacker are
    /// told under the filters for their own hits, the target without one, everybody near under the
    /// "others" filters. `damage` is the hit's damage (0 a miss, -5 invulnerable); `spell` the valid
    /// spell id of a spell hit. A direct damage spell that a client casts also says
    /// "X hit Y for N points of non-melee damage" (filter spell damage).
    pub(crate) fn send_damage_packet(
        &mut self,
        attacker: Option<u16>,
        target: u16,
        packet: &[u8],
        damage: i64,
        spell: Option<u16>,
        skill: usize,
    ) {
        let spell_range = self.rules.i("Range:SpellMessages") as f32;
        let hit_range = self.rules.i("Range:DamageMessages") as f32;
        let range = if spell.is_some() {
            spell_range
        } else {
            hit_range
        };
        let owner = attacker.and_then(|a| self.pet_owner_of(a));
        let invulnerable = damage == -5;
        // FromDamageShield: the packets are `Mob::DamageShield`'s to send, so a spell of that school has none,
        // but for a client's own miss or invulnerable one. A hit is told as a shield's, to the attacker or its owner.
        if spell.is_some_and(|s| self.is_shield_school(s)) {
            let Some(a) = attacker else { return };
            if damage > 0 {
                let (to, kind) = match owner {
                    Some(o) => (o, CHAT_NON_MELEE),
                    None => (a, crate::spell_mods::DAMAGE_SHIELD_COLOR),
                };
                let (name, amount) = (self.clean_name(target), damage.to_string());
                if let Some(c) = self.entity.clients.get_mut(&to) {
                    c.message_string_args(
                        kind,
                        crate::spell_mods::OTHER_HIT_NONMELEE,
                        &[&name, amount.as_bytes()],
                    );
                }
            } else if owner.is_none() {
                let filter = if invulnerable { F_NONE } else { F_MY_MISSES };
                self.queue_filtered(a, eq_rof2::ops::OP_Damage, packet, filter);
            }
            return;
        }
        let mut skip = attacker;
        if let (Some(a), Some(o)) = (attacker, owner) {
            // a pet: its owner sees the pet's hits, under the pet filters
            if self.entity.clients.contains_key(&o) {
                let filter = if damage > 0 {
                    if spell.is_some() {
                        F_SPELL_DAMAGE
                    } else {
                        F_PET_HITS
                    }
                } else if invulnerable {
                    F_NONE
                } else {
                    F_PET_MISSES
                };
                self.queue_close_filtered(
                    a,
                    eq_rof2::ops::OP_Damage,
                    packet,
                    false,
                    range,
                    None,
                    filter,
                );
            }
            skip = Some(o);
        } else if let Some(a) = attacker.filter(|a| self.entity.clients.contains_key(a)) {
            if spell.is_some() && damage > 0 {
                // the spell damage text, to everybody near the caster (the packet is sent below)
                let (an, tn) = (self.clean_name(a), self.clean_name(target));
                let dmg = damage.to_string();
                self.filtered_message_close_string(
                    a,
                    false,
                    spell_range,
                    CHAT_NON_MELEE,
                    F_SPELL_DAMAGE,
                    HIT_NON_MELEE,
                    None,
                    &[&an, &tn, dmg.as_bytes()],
                );
            } else {
                let filter = if damage > 0 || invulnerable {
                    F_NONE
                } else {
                    F_MY_MISSES
                };
                self.queue_filtered(a, eq_rof2::ops::OP_Damage, packet, filter);
            }
        }
        // everybody else near the target
        let filter = if damage > 0 {
            if spell.is_some() {
                F_SPELL_DAMAGE
            } else {
                F_OTHERS_HIT
            }
        } else if invulnerable {
            F_NONE
        } else {
            F_OTHERS_MISS
        };
        // an innate spell hit: the Tiger Claw skill or a damage discipline
        let disc_spell = spell.is_some()
            && (skill as i32 == crate::gmcmd_cmds::SKILL_TIGER_CLAW
                || spell.is_some_and(|s| self.is_damage_discipline(s)));
        if disc_spell {
            // an innate spell that is a discipline: told as a spell to everybody, the target too
            self.queue_close_filtered(
                target,
                eq_rof2::ops::OP_Damage,
                packet,
                false,
                range,
                None,
                filter,
            );
            return;
        }
        if self.entity.clients.contains_key(&target) {
            self.queue_filtered(target, eq_rof2::ops::OP_Damage, packet, F_NONE);
        }
        let owner_is_client = owner.is_some_and(|o| self.entity.clients.contains_key(&o));
        if !owner_is_client {
            // a spell is also sent to the attacker (nobody is skipped)
            let skipped = if spell.is_some() { None } else { skip };
            self.queue_close_filtered(
                target,
                eq_rof2::ops::OP_Damage,
                packet,
                true,
                range,
                skipped,
                filter,
            );
        }
    }

    /// `IsDamageSpell(spell) && IsDiscipline(spell)`
    fn is_damage_discipline(&self, spell: u16) -> bool {
        let Some(s) = self.spells.get(spell) else {
            return false;
        };
        let f = self.rules.f();
        f.is_damage_spell(s.id, &s.formula) && f.is_discipline(s.id, &s.formula)
    }

    /// The lines of `Mob::CommonDamage`'s buff tic branch: "You have taken N damage from X by spell" and
    /// its two other forms, under the damage over time filter.
    pub(crate) fn dot_damage_messages(
        &mut self,
        attacker: u16,
        target: u16,
        damage: i64,
        spell: u16,
    ) {
        if damage <= 0 || attacker == target {
            return;
        }
        let Some(name) = self.spells.get(spell).map(|s| s.name.clone()) else {
            return;
        };
        let (an, tn) = (self.clean_name(attacker), self.clean_name(target));
        let dmg = damage.to_string();
        if self.entity.clients.contains_key(&attacker) {
            self.filtered_message_string(
                attacker,
                Some(attacker),
                CHAT_DOT_DAMAGE,
                F_DOT,
                YOUR_HIT_DOT,
                &[&tn, dmg.as_bytes(), name.as_bytes()],
            );
        }
        if self.entity.clients.contains_key(&target) {
            self.filtered_message_string(
                target,
                Some(target),
                CHAT_DOT_DAMAGE,
                F_DOT,
                YOU_TAKE_DOT,
                &[dmg.as_bytes(), &an, name.as_bytes()],
            );
        }
        let range = self.rules.i("Range:SpellMessages") as f32;
        self.filtered_message_close_string(
            target,
            true,
            range,
            CHAT_DOT_DAMAGE,
            F_DOT,
            OTHER_HIT_DOT,
            Some(attacker),
            &[&tn, dmg.as_bytes(), &an, name.as_bytes()],
        );
    }

    /// The text of `Mob::HealDamage`: `acthealed` points really healed (`amount` capped by the missing
    /// hit points), when more than `Spells:HealAmountMessageFilterThreshold`. Heal over time lines
    /// (a buff spell) and the normal heal lines go through their filters; a heal without a caster
    /// tells a client target "You have been healed for N points of damage."
    pub(crate) fn heal_damage_messages(
        &mut self,
        target: u16,
        caster: Option<u16>,
        spell: u16,
        acthealed: i64,
    ) {
        if acthealed <= i64::from(self.rules.i("Spells:HealAmountMessageFilterThreshold")) {
            return;
        }
        let healed = acthealed.to_string();
        let target_client = self.entity.clients.contains_key(&target);
        let Some(caster) = caster else {
            if target_client {
                self.filtered_message(
                    target,
                    None,
                    CHAT_NON_MELEE,
                    F_NONE,
                    &format!("You have been healed for {acthealed} points of damage."),
                );
            }
            return;
        };
        let caster_client = self.entity.clients.contains_key(&caster);
        let (cn, tn) = (self.clean_name(caster), self.clean_name(target));
        let sname = self
            .spells
            .get(spell)
            .map(|s| s.name.clone())
            .unwrap_or_default();
        if self.is_buff_spell(spell) {
            // heal over time (RoF2 is past SoF: the HOT_* strings)
            if caster_client && caster == target {
                self.filtered_message_string(
                    caster,
                    Some(caster),
                    CHAT_NON_MELEE,
                    F_HEAL_OVER_TIME,
                    HOT_HEAL_SELF,
                    &[healed.as_bytes(), sname.as_bytes()],
                );
            } else if caster_client {
                self.filtered_message_string(
                    caster,
                    Some(caster),
                    CHAT_NON_MELEE,
                    F_HEAL_OVER_TIME,
                    HOT_HEAL_OTHER,
                    &[&tn, healed.as_bytes(), sname.as_bytes()],
                );
            }
            if target_client && caster != target {
                self.filtered_message_string(
                    target,
                    Some(caster),
                    CHAT_NON_MELEE,
                    F_HEAL_OVER_TIME,
                    HOT_HEALED_OTHER,
                    &[&cn, healed.as_bytes(), sname.as_bytes()],
                );
            }
        } else {
            if caster_client {
                self.filtered_message_string(
                    caster,
                    Some(caster),
                    CHAT_NON_MELEE,
                    F_SPELL_DAMAGE,
                    YOU_HEAL,
                    &[&tn, healed.as_bytes()],
                );
            }
            if target_client && caster != target {
                self.filtered_message_string(
                    target,
                    Some(caster),
                    CHAT_NON_MELEE,
                    F_SPELL_DAMAGE,
                    YOU_HEALED,
                    &[&cn, healed.as_bytes()],
                );
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::live_opcodes::SHOW;
    use eq_rof2::ops::{OP_Damage, OP_FormattedMessage, OP_SimpleMessage};

    fn client(s: &mut Server, name: &str) -> u16 {
        use crate::client::{Client, ClientState, ConnState};
        let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
        c.client_state = ClientState::Connected;
        c.conn_state = ConnState::ClientConnectFinished;
        c.name = name.as_bytes().to_vec();
        s.entity.add_client(c)
    }

    fn count(s: &mut Server, id: u16, op: eq_rof2::EmuOp) -> usize {
        let o = &mut s.entity.clients.get_mut(&id).unwrap().outbox;
        let n = o.iter().filter(|(p, _)| *p == op).count();
        o.clear();
        n
    }

    /// entity.cpp:1749: a client that is not Connected() is skipped, nothing is held for it.
    #[tokio::test]
    async fn a_close_line_is_not_held_for_an_unconnected_client() {
        let (mut s, _) = crate::itest::server(0, crate::itest::dead_db(), vec![]);
        let (a, b) = (client(&mut s, "Aaa"), client(&mut s, "Bbb"));
        s.entity.clients.get_mut(&b).unwrap().client_state = crate::client::ClientState::Connecting;
        s.queue_close_filtered(a, OP_Damage, &[0], true, 200.0, None, F_NONE);
        assert!(s.entity.clients[&b].pending.is_empty());
    }

    /// IsGroupMember(Mob*) (groups.cpp:854) includes a merc; a member also passes the group-only filter.
    #[tokio::test]
    async fn a_group_only_filter_passes_a_merc_of_the_group() {
        let (mut s, owner, merc, _) = crate::merc_process::tests::world(1, vec![]);
        s.entity.clients.get_mut(&owner).unwrap().filters[F_PC_SPELLS] = SHOW_GROUP_ONLY;
        count(&mut s, owner, OP_Damage);
        s.queue_close_filtered(merc, OP_Damage, &[0], true, 200.0, None, F_PC_SPELLS);
        assert_eq!(count(&mut s, owner, OP_Damage), 1);
    }

    #[tokio::test]
    async fn a_group_only_filter_passes_a_client_of_the_group() {
        let (mut s, _) = crate::itest::server(0, crate::itest::dead_db(), vec![]);
        let (a, b) = (client(&mut s, "Aaa"), client(&mut s, "Bbb"));
        let mut g = crate::groups::Group::new(9, "Aaa".into());
        g.add_member("Aaa".into(), 1, false);
        g.add_member("Bbb".into(), 2, false);
        s.groups.groups.insert(9, g);
        s.entity.clients.get_mut(&b).unwrap().filters[F_PC_SPELLS] = SHOW_GROUP_ONLY;
        s.queue_close_filtered(a, OP_Damage, &[0], true, 200.0, None, F_PC_SPELLS);
        assert_eq!(count(&mut s, b, OP_Damage), 1);
    }

    #[tokio::test]
    async fn an_npc_interrupt_line_is_under_the_npc_spells_filter() {
        let (mut s, _) = crate::itest::server(0, crate::itest::dead_db(), vec![]);
        let a = client(&mut s, "Aaa");
        let npc = s.add_npc(crate::npc::Npc::new(Default::default(), 0, [0.0; 4], None));
        for (mode, lines) in [(SHOW, 1), (HIDE, 0)] {
            s.entity.clients.get_mut(&a).unwrap().filters[F_NPC_SPELLS] = mode;
            count(&mut s, a, eq_rof2::ops::OP_InterruptCast);
            s.send_npc_interrupt_line(npc);
            assert_eq!(count(&mut s, a, eq_rof2::ops::OP_InterruptCast), lines);
        }
    }

    #[tokio::test(flavor = "current_thread")]
    async fn the_filter_modes_decide_who_sees_a_message() {
        let (mut s, _) = crate::itest::server(0, crate::itest::dead_db(), vec![]);
        let (a, b) = (client(&mut s, "Aaa"), client(&mut s, "Bbb"));
        let set = |s: &mut Server, id: u16, f: usize, m: u8| {
            s.entity.clients.get_mut(&id).unwrap().filters[f] = m
        };
        set(&mut s, b, F_DOT, SHOW);
        assert!(s.filtered_message_check(b, Some(a), F_DOT));
        set(&mut s, b, F_DOT, HIDE);
        assert!(!s.filtered_message_check(b, Some(a), F_DOT));
        // mine only: the sender must be the client
        set(&mut s, b, F_DOT, SHOW_SELF_ONLY);
        assert!(!s.filtered_message_check(b, Some(a), F_DOT));
        assert!(s.filtered_message_check(b, Some(b), F_DOT));
        // group only: no group and no raid, no message
        set(&mut s, b, F_DOT, SHOW_GROUP_ONLY);
        assert!(!s.filtered_message_check(b, Some(a), F_DOT));
        // the filter none always shows
        assert!(s.filtered_message_check(b, Some(a), F_NONE));
    }

    #[tokio::test(flavor = "current_thread")]
    async fn damage_packets_follow_the_others_and_my_misses_filters() {
        let (mut s, _) = crate::itest::server(0, crate::itest::dead_db(), vec![]);
        let (att, tgt, obs) = (
            client(&mut s, "Att"),
            client(&mut s, "Tgt"),
            client(&mut s, "Obs"),
        );
        for id in [att, tgt, obs] {
            s.entity.clients.get_mut(&id).unwrap().filters =
                [SHOW; crate::live_opcodes::FILTER_COUNT];
        }
        let p = [0u8; 30];
        s.send_damage_packet(Some(att), tgt, &p, 10, None, 0);
        assert_eq!(count(&mut s, att, OP_Damage), 1);
        assert_eq!(count(&mut s, tgt, OP_Damage), 1);
        assert_eq!(count(&mut s, obs, OP_Damage), 1);
        // the observer hides others' hits; a miss is another filter
        s.entity.clients.get_mut(&obs).unwrap().filters[F_OTHERS_HIT] = HIDE;
        s.send_damage_packet(Some(att), tgt, &p, 10, None, 0);
        assert_eq!(count(&mut s, obs, OP_Damage), 0);
        assert_eq!(count(&mut s, tgt, OP_Damage), 1);
        s.send_damage_packet(Some(att), tgt, &p, 0, None, 0);
        // a miss is under the others-miss filter, still shown
        assert_eq!(count(&mut s, obs, OP_Damage), 1);
    }

    /// A spell hit of the Tiger Claw skill is told as a spell to everybody, the target too (so the
    /// target's spell damage filter applies); another skill's spell hit reaches the target unfiltered.
    #[tokio::test(flavor = "current_thread")]
    async fn a_tiger_claw_spell_hit_goes_through_the_spell_damage_filter() {
        let (mut s, _) = crate::itest::server(0, crate::itest::dead_db(), vec![]);
        let (att, tgt) = (client(&mut s, "Att"), client(&mut s, "Tgt"));
        for id in [att, tgt] {
            s.entity.clients.get_mut(&id).unwrap().filters =
                [SHOW; crate::live_opcodes::FILTER_COUNT];
        }
        s.entity.clients.get_mut(&tgt).unwrap().filters[F_SPELL_DAMAGE] = HIDE;
        let p = [0u8; 30];
        s.send_damage_packet(Some(att), tgt, &p, 10, Some(500), 0);
        assert_eq!(count(&mut s, tgt, OP_Damage), 1);
        s.send_damage_packet(Some(att), tgt, &p, 10, Some(500), 52);
        assert_eq!(count(&mut s, tgt, OP_Damage), 0);
    }

    /// `Mob::CommonDamage` (attack.cpp:4037, 4600-4715): damage of the Abjuration skill is a damage shield's
    /// (`FromDamageShield`), so no OP_Damage but the attacker's own invulnerable one, and a hit is one message to
    /// the attacker. Before, the packet and the non-melee line went out as for any other spell.
    #[tokio::test(flavor = "current_thread")]
    async fn an_abjuration_spell_hit_is_told_as_a_damage_shields() {
        let (mut s, _) = crate::itest::server(0, crate::itest::dead_db(), vec![]);
        let (att, tgt, obs) = (
            client(&mut s, "Att"),
            client(&mut s, "Tgt"),
            client(&mut s, "Obs"),
        );
        let mut sp = crate::spell_effects::tests::spell(500, 0, -10, 0, true);
        sp.formula.skill = 4;
        s.spells.insert_for_test(sp);
        let p = [0u8; 30];
        for (damage, packets, lines) in [(10, 0, 1), (-5, 1, 0)] {
            s.send_damage_packet(Some(att), tgt, &p, damage, Some(500), 0);
            assert_eq!(count(&mut s, att, OP_Damage), packets);
            assert_eq!(count(&mut s, tgt, OP_Damage), 0);
            assert_eq!(count(&mut s, obs, OP_Damage), 0);
            s.send_damage_packet(Some(att), tgt, &p, damage, Some(500), 0);
            assert_eq!(count(&mut s, att, OP_FormattedMessage), lines);
            assert_eq!(count(&mut s, obs, OP_FormattedMessage), 0);
        }
    }

    #[tokio::test(flavor = "current_thread")]
    async fn heals_over_the_threshold_say_who_healed_whom() {
        let (mut s, _) = crate::itest::server(0, crate::itest::dead_db(), vec![]);
        let (c, t) = (client(&mut s, "Healer"), client(&mut s, "Hurt"));
        for id in [c, t] {
            s.entity.clients.get_mut(&id).unwrap().filters =
                [SHOW; crate::live_opcodes::FILTER_COUNT];
        }
        // a spell that is not a buff: the plain lines
        s.heal_damage_messages(t, Some(c), 1, 500);
        assert_eq!(count(&mut s, c, OP_FormattedMessage), 1);
        assert_eq!(count(&mut s, t, OP_FormattedMessage), 1);
        // under the threshold nothing is said
        s.heal_damage_messages(t, Some(c), 1, 50);
        assert_eq!(count(&mut s, c, OP_FormattedMessage), 0);
        // the spell damage filter hides the caster's line
        s.entity.clients.get_mut(&c).unwrap().filters[F_SPELL_DAMAGE] = HIDE;
        s.heal_damage_messages(t, Some(c), 1, 500);
        assert_eq!(count(&mut s, c, OP_FormattedMessage), 0);
        assert_eq!(count(&mut s, t, OP_FormattedMessage), 1);
        let _ = OP_SimpleMessage;
    }
}
