//! Bard songs (zone/spells.cpp: CastSpell's bard branch, ApplyBardPulse, ZeroBardPulseVars, InterruptSpell's song
//! parts; client_process.cpp's bardsong_timer; client_mods.cpp: Mob::GetInstrumentMod).
//!
//! A bard sings from a spell gem like any spell, but can move while singing, never loses concentration, and a
//! pulsing song (`IsPulsingBardSong`) is cast again every 6 seconds until another song replaces it, the
//! target is gone, or the bard is interrupted (twisting: casting the next song ends the pulse of the last, whose
//! buff stays until it fades). The instrument modifier of the worn instrument (or the bard focus items) scales
//! the effect values (`Action_Struct::instrument_mod`, the buff's `instrument_mod`).
//!
//! A pulse is held under divine aura and by a no-mana charm song whose charm holds; fear ends the song
//! (`ApplyBardPulse`).

use std::sync::Arc;

use crate::Server;
use crate::spell_data::SpellData;
use crate::timer::Timer;

/// Class::Bard
pub const BARD: u8 = 8;
/// NO_INSTRUMENT_SKILL
const NO_INSTRUMENT_SKILL: u32 = 269;

/// What `CheckSongSkillIncrease` does for a song of `skill` (41 singing, 70 percussion, 49 stringed, 54
/// wind, 12 brass): `instrument_mod` is the worn instrument mod of that kind, `raw` the bard's skill in it.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum SongSkill {
    Train(usize),
    NoInstrumentSkill,
    Nothing,
}

pub(crate) fn song_skill_plan(skill: i32, instrument_mod: i32, raw: u16) -> SongSkill {
    match skill {
        41 => SongSkill::Train(41),
        70 | 49 | 54 | 12 if instrument_mod > 0 => {
            if raw > 0 {
                SongSkill::Train(skill as usize)
            } else {
                SongSkill::NoInstrumentSkill
            }
        }
        70 | 49 | 54 | 12 => SongSkill::Train(41),
        _ => SongSkill::Nothing,
    }
}

/// SONG_ENDS_ABRUPTLY
const SONG_ENDS_ABRUPTLY: u32 = 12686;
/// MISS_NOTE
pub const MISS_NOTE: u32 = 180;

/// The pulsing song of a bard (bardsong, bardsong_slot, bardsong_target_id, bardsong_timer)
pub struct Song {
    pub spell: Arc<SpellData>,
    pub slot: u32,
    pub target: u16,
    pub timer: Timer,
}

/// IsBardSong: a spell a bard has (class 8 level below 255) whose own `is_discipline` column is 0 (not `IsDiscipline`,
/// which is any mana-free spell with an endurance cost, common/spdat.cpp:862)
pub fn is_bard_song(s: &SpellData) -> bool {
    s.formula.classes[usize::from(BARD) - 1] < 255 && s.extra.ints.is_discipline == 0
}

/// IsPulsingBardSong
pub fn is_pulsing_song(s: &SpellData) -> bool {
    let f = &s.formula;
    is_bard_song(s)
        && !(f.buff_duration == 0xFFFF
            || f.recast_time > 0
            || f.mana > 0
            || f.effect_id.iter().any(|&e| e == 106 || e == 108))
}

impl Server {
    /// `Mob::GetInstrumentMod`: tenths, 10 = no bonus. The best of the worn instrument and the buffs' mod per
    /// instrument (the skill is needed except for singing), plus the AA mod for a bard song, Amplification for
    /// singing, the base effects focus and the song cap. Amplification itself and a non bard get only the
    /// base effects focus.
    pub(crate) fn instrument_mod(&mut self, caster: u16, s: &SpellData) -> u32 {
        const SPELL_AMPLIFICATION: u16 = 2603;
        let Some(class) = self.entity.clients.get(&caster).map(|c| c.class_) else {
            return 10;
        };
        // the other classes (and Amplification, disciplines) get the base effects focus only, and only
        // when they have one (`HasBaseEffectFocus`: the focus search is deep, the cast path is not)
        if class != BARD
            || self.rules.f().is_discipline(s.id, &s.formula)
            || s.id == SPELL_AMPLIFICATION
        {
            if !self.has_focus_kind(caster, crate::spell_mods::FocusKind::BaseEffects) {
                return 10;
            }
            return (10
                + self.focus_effect(caster, crate::spell_mods::FocusKind::BaseEffects, s) / 10)
                .max(0) as u32;
        }
        // an AA's song gets no instrument (GetInstrumentMod's casting_spell_aa_id)
        let c = self.entity.clients.get(&caster);
        if c.is_some_and(|c| c.casting.finishing_aa != 0) {
            return 10;
        }
        self.bard_instrument_mod(caster, s)
    }

    /// The bard half of `instrument_mod`, apart so that the cast path does not carry its `Mob` copies in its stack
    /// frame (debug frames: the 512 KB stack test of `#castspell`).
    #[inline(never)]
    fn bard_instrument_mod(&mut self, caster: u16, s: &SpellData) -> u32 {
        let Some(m) = self.spell_mob(caster) else {
            return 10;
        };
        let base_focus = |srv: &mut Self| -> u32 {
            (10 + srv.focus_effect(caster, crate::spell_mods::FocusKind::BaseEffects, s) / 10)
                .max(0) as u32
        };
        let rules = &self.rules;
        let cap = if rules.b("Character:UseSpellFileSongCap") {
            let c = s.song_cap / 10;
            if c != 0 { c + 10 } else { 0 }
        } else {
            rules.i("Character:BaseInstrumentSoftCap")
        };
        let (a, sp, it) = (&m.aabonuses, &m.spellbonuses, &m.itembonuses);
        // (item, spell, aa) of the instrument; singing needs no skill
        let (item, spell, aa, needs_skill) = match s.formula.skill {
            12 => (it.brass_mod, sp.brass_mod, a.brass_mod, true),
            41 => (it.singing_mod, sp.singing_mod, a.singing_mod, false),
            49 => (it.stringed_mod, sp.stringed_mod, a.stringed_mod, true),
            54 => (it.wind_mod, sp.wind_mod, a.wind_mod, true),
            70 => (it.percussion_mod, sp.percussion_mod, a.percussion_mod, true),
            _ => return 10,
        };
        let skill = i32::from(m.skill[s.formula.skill as usize]);
        let mut e = if (item == 0 && spell == 0) || (needs_skill && skill == 0) {
            10
        } else {
            item.max(spell)
        };
        if is_bard_song(s) {
            e += aa;
            if s.formula.skill == 41 {
                e += a.amplification + sp.amplification + it.amplification;
            }
        }
        if self.has_focus_kind(caster, crate::spell_mods::FocusKind::BaseEffects) {
            e += base_focus(self) as i32 - 10;
        }
        if e < 10 {
            e = 10;
        }
        if cap != 0 {
            let cap = cap + a.song_mod_cap + sp.song_mod_cap + it.song_mod_cap;
            // a negative modifier leaves the cap at 10
            let cap = if cap <= 0 { 10 } else { cap };
            if e > cap {
                e = cap;
            }
        }
        e as u32
    }

    /// `Client::CheckSongSkillIncrease`: the instrument of the song trains when the bard wears an
    /// instrument that raises it and is trained in it, else Singing does; an instrument it cannot play
    /// says so.
    fn song_skill_increase(&mut self, id: u16, spell: &SpellData) {
        let Some(m) = self.spell_mob(id) else { return };
        let mods = (
            m.itembonuses.percussion_mod,
            m.itembonuses.stringed_mod,
            m.itembonuses.wind_mod,
            m.itembonuses.brass_mod,
        );
        let skills = self.entity.clients.get(&id).map(|c| c.pp.skills);
        let raw = skills.map_or(0, |sk| sk[spell.formula.skill as usize % sk.len()]);
        let instrument_mod = match spell.formula.skill {
            70 => mods.0,
            49 => mods.1,
            54 => mods.2,
            12 => mods.3,
            _ => 0,
        };
        match song_skill_plan(spell.formula.skill, instrument_mod, raw as u16) {
            SongSkill::Train(skill) => {
                self.check_increase_skill(id, skill, None, -15);
            }
            SongSkill::NoInstrumentSkill => {
                if let Some(c) = self.entity.clients.get_mut(&id) {
                    c.message_string(crate::worldserver::chat::RED, NO_INSTRUMENT_SKILL);
                }
            }
            SongSkill::Nothing => {}
        }
    }

    /// CastSpell's bard branch: remember a pulsing song, ending the one before it.
    pub(crate) fn start_song(&mut self, id: u16, spell: &Arc<SpellData>, slot: u32, target: u16) {
        let Some(c) = self.entity.clients.get_mut(&id) else {
            return;
        };
        if c.class_ != BARD || !is_bard_song(spell) {
            return;
        }
        // CastedSpellFinished calls CheckSongSkillIncrease twice for a song that is not an item click
        // (kept C++ quirk)
        self.song_skill_increase(id, spell);
        self.song_skill_increase(id, spell);
        let Some(c) = self.entity.clients.get_mut(&id) else {
            return;
        };
        // a new song kills the old one (the client is not told)
        c.casting.song = None;
        if is_pulsing_song(spell) {
            c.casting.song = Some(Song {
                spell: spell.clone(),
                slot,
                target,
                timer: Timer::new(6000),
            });
        }
    }

    /// The pulses: every 6 s the song is cast again on its target. A song whose target left, or that fails to
    /// land, ends ("Your song ends abruptly.").
    pub(crate) async fn process_bard_songs(&mut self) {
        let ids: Vec<u16> = self
            .entity
            .clients
            .iter()
            .filter(|(_, c)| c.casting.song.is_some())
            .map(|(&id, _)| id)
            .collect();
        for id in ids {
            let due = self
                .entity
                .clients
                .get_mut(&id)
                .and_then(|c| c.casting.song.as_mut())
                .is_some_and(|s| s.timer.check());
            if !due {
                continue;
            }
            let (spell, target) = {
                let s = self.entity.clients[&id].casting.song.as_ref().unwrap();
                (s.spell.clone(), s.target)
            };
            let alive = self.spell_mob(id).is_some() && self.spell_mob(target).is_some();
            // boxed (the caster's stats, the landing): the pass itself stays a small future
            let mob = self.spell_mob(id).map(Box::new);
            let Some(mob) = mob.filter(|_| alive) else {
                self.end_song(id, true);
                continue;
            };
            // Mob::ApplyBardPulse: a no-mana charm song holding its charm, or the bard under divine aura,
            // keeps pulsing without landing; a feared bard's song ends
            let charm_held = spell.formula.mana == 0
                && spell.formula.effect_id.contains(&22)
                && self
                    .entity
                    .npcs
                    .get(&target)
                    .and_then(|n| n.pet.as_ref())
                    .is_some_and(|p| p.pet_type == crate::pets::pet_type::CHARMED && p.owner == id);
            let (aura, feared) = self.entity.clients.get(&id).map_or((false, false), |c| {
                (
                    c.buffs.divine_aura && !spell.cast_not_standing,
                    c.buffs.feared,
                )
            });
            if !charm_held && !aura {
                if feared {
                    self.end_song(id, true);
                    continue;
                }
                // SpellFinished (ApplyBardPulse calls it with from_casted_spell false): the zone's restrictions,
                // then the aim, the sight and the range of the target; a failure ends the song ("Your song ends
                // abruptly") after the reason is told. Before, every pulse landed wherever the target was.
                if self.zone_restrictions_fail(id, &spell) {
                    self.end_song(id, true);
                    continue;
                }
                if let Err(why) = self.cast_center_why(id, target, &spell, &mob, false) {
                    self.tell_cast_refused(id, why);
                    self.end_song(id, true);
                    continue;
                }
                // SpellFinished (spells.cpp:2649, 2752): a Mass Group Buff widens a group song to everyone in range, doubles the
                // endurance and is used up
                let mgb = spell.can_mgb && self.entity.clients[&id].combat.mgb;
                let group =
                    crate::spell_targets::cast_action(spell.formula.target_type, spell.range)
                        == crate::spell_targets::CastAction::Group;
                let targets = if mgb && group {
                    self.mass_group_buff_targets(id, &spell)
                } else {
                    self.spell_target_list(id, target, &spell)
                };
                self.note_distance_mods(id, target, &spell, &targets);
                let mut landed = Vec::with_capacity(targets.len());
                for &t in &targets {
                    landed.push(Box::pin(self.land_spell(id, t, &mob, &spell)).await);
                }
                // SpellFinished gives up on a single target buff that did not take hold (spells.cpp:2590): the song ends
                // abruptly, before it takes its endurance or skill
                if self.single_buff_refused(&spell, &landed) {
                    self.end_song(id, true);
                    continue;
                }
                // SpellFinished's endurance cost, paid at every pulse (twice for an MGB, which is used up)
                let cost = i64::from(spell.formula.endurance_cost) * if mgb { 2 } else { 1 };
                if mgb && let Some(c) = self.entity.clients.get_mut(&id) {
                    c.combat.mgb = false;
                }
                if cost != 0
                    && let Some(c) = self.entity.clients.get_mut(&id)
                {
                    c.pay_spell_endurance(cost);
                    crate::client_packet::heap(|| self.try_trigger_on_cast_requirement(id)).await;
                }
            }
            self.song_skill_increase(id, &spell);
        }
    }

    /// (Mob::ZeroBardPulseVars)
    /// ZeroBardPulseVars, and when `abrupt` the whole `InterruptSpell(SONG_ENDS_ABRUPTLY)`: the singer's packet,
    /// the line for those around and the spell bar freed again. Before, only the singer's packet went out.
    pub(crate) fn end_song(&mut self, id: u16, abrupt: bool) {
        let Some(song) = self
            .entity
            .clients
            .get_mut(&id)
            .and_then(|c| c.casting.song.take())
        else {
            return;
        };
        if abrupt {
            self.send_cast_interrupt(id, song.spell.id, song.slot, SONG_ENDS_ABRUPTLY);
        }
    }

    /// DoCastingChecksOnCaster: Divine Aura alone is refused with InterruptSpell, which ends a pulsing song without
    /// a word (spells.cpp:565); stun, mez, fear and silence are refused first and leave it.
    pub(crate) fn divine_aura_ends_song(&mut self, id: u16) {
        if self.entity.clients.get_mut(&id).is_some_and(|c| {
            c.buffs.divine_aura
                && !(c.combat.stun.active() || c.buffs.mezzed || c.buffs.feared || c.buffs.silenced)
        }) {
            self.end_song(id, false);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use eq_db_repos::tables::spells_new::SpellsNew;

    fn song(id: u16, skill: i32) -> SpellData {
        let mut s = SpellData::from_row(SpellsNew::default(), id);
        s.formula.classes = [255; 16];
        s.formula.classes[7] = 10;
        s.formula.skill = skill;
        s.formula.buff_duration = 3;
        s
    }

    #[test]
    fn song_skill_ups_follow_the_instrument() {
        assert_eq!(song_skill_plan(41, 0, 0), SongSkill::Train(41));
        // a trained instrument with a raising item trains itself, an untrained one is told, none sings
        assert_eq!(song_skill_plan(70, 12, 40), SongSkill::Train(70));
        assert_eq!(song_skill_plan(70, 12, 0), SongSkill::NoInstrumentSkill);
        assert_eq!(song_skill_plan(54, 0, 100), SongSkill::Train(41));
        assert_eq!(song_skill_plan(14, 5, 5), SongSkill::Nothing);
        // Before, a stringed song (skill 49) was matched as 69 and never trained anything
        assert_eq!(song_skill_plan(49, 12, 40), SongSkill::Train(49));
        assert_eq!(song_skill_plan(49, 0, 40), SongSkill::Train(41));
    }

    #[test]
    fn songs_pulse_unless_they_cost_mana_or_recast_or_summon() {
        let mut s = song(1, 41);
        assert!(is_bard_song(&s) && is_pulsing_song(&s));
        s.formula.mana = 10;
        assert!(!is_pulsing_song(&s));
        s.formula.mana = 0;
        s.formula.recast_time = 1000;
        assert!(!is_pulsing_song(&s));
        s.formula.recast_time = 0;
        s.formula.buff_duration = 0xFFFF;
        assert!(!is_pulsing_song(&s));
        // a spell no bard has is no song
        let mut other = song(2, 41);
        other.formula.classes[7] = 255;
        assert!(!is_bard_song(&other));
    }

    use crate::client::{Client, ClientState, ConnState};
    use crate::item_instance::{ItemInstance, Serials};
    use eq_formulas::spells::se;
    use eq_rof2::{pod, structs::emu::SpellBuffPacket_Struct};

    fn bard_fixture() -> (Server, u16) {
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
        c.class_ = BARD;
        c.level = 30;
        c.pp.race = 1;
        c.race = 1;
        c.max_hp = 100;
        c.set_combat_hp(50);
        let id = s.entity.add_client(c);
        (s, id)
    }

    fn heal_song(id: u16, hp: i32) -> SpellData {
        let mut s = song(id, 41);
        s.formula.effect_id = [254; 12];
        s.formula.effect_id[0] = se::CURRENT_HP;
        s.formula.formula[0] = 100;
        s.formula.base_value[0] = hp;
        s.formula.target_type = 6;
        s.formula.good_effect = 1;
        s.formula.buff_duration_formula = 0;
        s.formula.buff_duration = 0;
        s.range = 100.0;
        s
    }

    #[tokio::test]
    async fn a_song_pulses_every_six_seconds_until_another_song_replaces_it() {
        let (mut s, id) = bard_fixture();
        let a = Arc::new(heal_song(801, 10));
        let b = Arc::new(heal_song(802, 1));
        s.start_song(id, &a, 0, id);
        assert_eq!(
            s.entity.clients[&id]
                .casting
                .song
                .as_ref()
                .unwrap()
                .spell
                .id,
            801
        );
        s.process_bard_songs().await;
        assert_eq!(
            s.entity.clients[&id].combat_hp(),
            50,
            "not before six seconds"
        );
        crate::timer::set_for_test(16_001);
        s.process_bard_songs().await;
        assert_eq!(s.entity.clients[&id].combat_hp(), 60);
        crate::timer::set_for_test(22_002);
        s.process_bard_songs().await;
        assert_eq!(s.entity.clients[&id].combat_hp(), 70);
        // twisting: the next song ends this one's pulse
        s.start_song(id, &b, 1, id);
        assert_eq!(
            s.entity.clients[&id]
                .casting
                .song
                .as_ref()
                .unwrap()
                .spell
                .id,
            802
        );
        crate::timer::set_for_test(28_003);
        s.process_bard_songs().await;
        assert_eq!(s.entity.clients[&id].combat_hp(), 71);
        // a spell that is not a song starts nothing
        let mut plain = heal_song(803, 1);
        plain.formula.classes = [255; 16];
        s.end_song(id, false);
        s.start_song(id, &Arc::new(plain), 2, id);
        assert!(s.entity.clients[&id].casting.song.is_none());
    }

    /// `IsBardSong` reads the spell's own `is_discipline` column, not `IsDiscipline` (a spell with no mana and an endurance
    /// cost): a bard song that costs endurance still pulses, and pays the cost at every pulse (`ApplyBardPulse` calls
    /// `SpellFinished`, spells.cpp:2923). A negative cost gives endurance back.
    #[tokio::test]
    async fn a_song_with_an_endurance_cost_pulses_and_pays_it_each_time() {
        let (mut s, id) = bard_fixture();
        let mut sp = heal_song(804, 10);
        sp.formula.endurance_cost = 7;
        assert!(is_bard_song(&sp) && is_pulsing_song(&sp));
        sp.extra.ints.is_discipline = 1;
        assert!(!is_bard_song(&sp), "a discipline column of 1 is no song");
        sp.extra.ints.is_discipline = 0;
        {
            let c = s.entity.clients.get_mut(&id).unwrap();
            c.max_end = 100;
            c.endurance = 50;
        }
        s.start_song(id, &Arc::new(sp.clone()), 0, id);
        assert!(s.entity.clients[&id].casting.song.is_some(), "it pulses");
        crate::timer::set_for_test(16_001);
        s.process_bard_songs().await;
        assert_eq!(s.entity.clients[&id].endurance, 43);
        assert_eq!(s.entity.clients[&id].combat_hp(), 60);
        crate::timer::set_for_test(22_002);
        s.process_bard_songs().await;
        assert_eq!(s.entity.clients[&id].endurance, 36);
        // a negative cost gives it back, up to the maximum
        sp.id = 805;
        sp.formula.endurance_cost = -40;
        s.start_song(id, &Arc::new(sp), 1, id);
        crate::timer::set_for_test(28_003);
        s.process_bard_songs().await;
        assert_eq!(s.entity.clients[&id].endurance, 76);
        crate::timer::set_for_test(34_004);
        s.process_bard_songs().await;
        assert_eq!(s.entity.clients[&id].endurance, 100);
    }

    /// Mob::ApplyBardPulse: under divine aura the song keeps pulsing but does not land; feared, the song
    /// ends. Before, every pulse landed.
    #[tokio::test]
    async fn divine_aura_holds_a_pulse_and_fear_ends_the_song() {
        let (mut s, id) = bard_fixture();
        let a = Arc::new(heal_song(801, 10));
        s.start_song(id, &a, 0, id);
        s.entity.clients.get_mut(&id).unwrap().buffs.divine_aura = true;
        crate::timer::set_for_test(16_001);
        s.process_bard_songs().await;
        assert_eq!(s.entity.clients[&id].combat_hp(), 50, "held");
        assert!(s.entity.clients[&id].casting.song.is_some());
        s.entity.clients.get_mut(&id).unwrap().buffs.divine_aura = false;
        crate::timer::set_for_test(22_002);
        s.process_bard_songs().await;
        assert_eq!(s.entity.clients[&id].combat_hp(), 60);
        s.entity.clients.get_mut(&id).unwrap().buffs.feared = true;
        crate::timer::set_for_test(28_003);
        s.process_bard_songs().await;
        assert_eq!(s.entity.clients[&id].combat_hp(), 60);
        assert!(s.entity.clients[&id].casting.song.is_none(), "ended");
    }

    /// Mob::ApplyBardPulse calls SpellFinished: a pulse of a single target song on a target that has gone out
    /// of range says TARGET_OUT_OF_RANGE and ends the song ("Your song ends abruptly", to the singer and to
    /// those around, and the spell bar is freed). Before, the pulse landed on the far target and the song went
    /// on; and an abrupt end told only the singer, and left the spell bar alone.
    #[tokio::test]
    async fn a_pulse_on_a_target_out_of_range_ends_the_song() {
        let (mut s, id) = bard_fixture();
        s.zone.as_mut().unwrap().can_combat = true;
        let far = s.add_npc(crate::npc::Npc::new(
            Arc::new(crate::npc_types::NpcType {
                class_: 1,
                level: 10,
                max_hp: 100,
                current_hp: 100,
                ..Default::default()
            }),
            0,
            [900.0, 0.0, 0.0, 0.0],
            None,
        ));
        let mut watcher = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
        watcher.client_state = ClientState::Connected;
        watcher.conn_state = ConnState::ClientConnectFinished;
        let watcher = s.entity.add_client(watcher);
        let mut nuke = heal_song(804, -5);
        nuke.formula.target_type = 5;
        nuke.formula.detrimental = true;
        nuke.npc_no_los = true;
        s.start_song(id, &Arc::new(nuke), 0, far);
        assert!(s.entity.clients[&id].casting.song.is_some());
        s.entity.clients.get_mut(&id).unwrap().outbox.clear();
        crate::timer::set_for_test(16_001);
        s.process_bard_songs().await;
        assert!(s.entity.clients[&id].casting.song.is_none(), "ended");
        assert_eq!(s.entity.npcs[&far].current_hp, 100, "nothing landed");
        let sent = |op| s.entity.clients[&id].outbox.iter().any(|(o, _)| *o == op);
        assert!(sent(eq_rof2::ops::OP_SimpleMessage), "out of range is said");
        assert!(sent(eq_rof2::ops::OP_InterruptCast), "the song ends");
        assert!(
            sent(eq_rof2::ops::OP_ManaChange),
            "the spell bar is free again"
        );
        assert!(
            s.entity.clients[&watcher]
                .outbox
                .iter()
                .any(|(o, d)| *o == eq_rof2::ops::OP_InterruptCast
                    && d.get(4..8) == Some(&12689u32.to_le_bytes()[..])),
            "those around hear SONG_ENDS_ABRUPTLY_OTHER"
        );
    }

    /// Mob::Stun interrupts `bardsong` (spells.cpp:5775): a stunned bard's pulsing song ends.
    #[tokio::test]
    async fn a_stun_ends_a_pulsing_song() {
        let (mut s, id) = bard_fixture();
        let song = heal_song(801, 10);
        s.spells.insert_for_test(song.clone());
        s.start_song(id, &Arc::new(song), 0, id);
        s.entity.clients.get_mut(&id).unwrap().outbox.clear();
        // the stun's roll against persistent casting: 0 <= 0 would keep the song
        s.zone.as_mut().unwrap().spawns.random = Box::new(crate::random::Scripted::new(&[99.0]));
        s.spell_stun(id, 1000, 0, false);
        let c = &s.entity.clients[&id];
        assert!(c.casting.song.is_none(), "ended");
        assert!(
            c.outbox
                .iter()
                .any(|(o, d)| *o == eq_rof2::ops::OP_InterruptCast
                    && d.get(4..8) == Some(&12686u32.to_le_bytes()[..]))
        );
    }

    /// Divine Aura refuses a cast with InterruptSpell, which ends the song without a word (spells.cpp:565);
    /// a silenced bard is refused before that and keeps the song.
    #[tokio::test]
    async fn a_cast_refused_by_divine_aura_ends_the_song_and_one_by_silence_does_not() {
        for (silenced, ends) in [(true, false), (false, true)] {
            let (mut s, id) = bard_fixture();
            let song = heal_song(801, 10);
            s.spells.insert_for_test(song.clone());
            s.spells.insert_for_test(heal_song(802, 1));
            s.start_song(id, &Arc::new(song), 0, id);
            let c = s.entity.clients.get_mut(&id).unwrap();
            c.pp.mem_spells[0] = 802;
            c.buffs.divine_aura = true;
            c.buffs.silenced = silenced;
            c.outbox.clear();
            let packet: Vec<u8> = [0u32, 802, 0, 0, 0]
                .iter()
                .flat_map(|v| v.to_le_bytes())
                .chain([0; 16])
                .collect();
            s.cast_spell_request(id, &packet).await;
            let c = &s.entity.clients[&id];
            assert_eq!(c.casting.song.is_none(), ends, "silenced {silenced}");
            assert!(
                c.outbox
                    .iter()
                    .all(|(o, _)| *o != eq_rof2::ops::OP_InterruptCast)
            );
        }
    }

    /// Mob::Mesmerize interrupts `bardsong`, with no persistent casting roll (spells.cpp:5833).
    #[tokio::test]
    async fn a_mez_ends_a_pulsing_song() {
        let (mut s, id) = bard_fixture();
        let song = heal_song(801, 10);
        let mut mez = crate::spell_effects::tests::spell(805, 31, 1, 3, false);
        mez.formula.max_value[0] = 100;
        s.spells.insert_for_test(song.clone());
        s.spells.insert_for_test(mez);
        s.start_song(id, &Arc::new(song), 0, id);
        assert!(s.spell_on_target(id, id, 805).await);
        assert!(s.entity.clients[&id].casting.song.is_none(), "ended");
    }

    /// Mob::Mesmerize (spells.cpp:5833) interrupts `bardsong` for a script's call too.
    #[tokio::test]
    async fn a_scripts_mesmerize_ends_a_pulsing_song() {
        let (mut s, id) = bard_fixture();
        let song = heal_song(801, 10);
        s.spells.insert_for_test(song.clone());
        s.start_song(id, &Arc::new(song), 0, id);
        s.quest_act(id, eq_quest_lua::ActOp::Mesmerize).await;
        assert!(s.entity.clients[&id].casting.song.is_none());
    }

    /// aa.cpp:1338 goes through DoCastingChecksOnCaster: Divine Aura ends the song, silence keeps it.
    #[tokio::test]
    async fn an_aa_refused_by_divine_aura_ends_the_song_and_one_by_silence_does_not() {
        for (silenced, ends) in [(true, false), (false, true)] {
            let (mut s, id) = bard_fixture();
            let song = heal_song(801, 10);
            s.spells.insert_for_test(song.clone());
            s.start_song(id, &Arc::new(song), 0, id);
            let c = s.entity.clients.get_mut(&id).unwrap();
            c.buffs.divine_aura = true;
            c.buffs.silenced = silenced;
            assert!(s.aa_caster_checks_fail(id, &Arc::new(heal_song(802, 1))));
            let c = &s.entity.clients[&id];
            assert_eq!(c.casting.song.is_none(), ends, "silenced {silenced}");
        }
    }

    /// Mob::Stun returns early on a longer stun (spells.cpp:5771): no interrupt, no new time. Client::Stun
    /// still sends OP_Stun with the short one.
    #[tokio::test]
    async fn a_shorter_stun_leaves_the_longer_one_and_the_song() {
        let (mut s, id) = bard_fixture();
        let song = heal_song(801, 10);
        s.spells.insert_for_test(song.clone());
        s.start_song(id, &Arc::new(song), 0, id);
        s.zone.as_mut().unwrap().spawns.random = Box::new(crate::random::Scripted::new(&[99.0]));
        let c = s.entity.clients.get_mut(&id).unwrap();
        c.combat.stun.start(5000);
        c.outbox.clear();
        s.spell_stun(id, 1000, 0, false);
        s.stun_mob(id, 500);
        let c = &s.entity.clients[&id];
        assert!(c.casting.song.is_some(), "not interrupted");
        assert_eq!(c.combat.stun.remaining(), 5000);
        let sent: Vec<&[u8]> = c
            .outbox
            .iter()
            .filter(|(o, _)| *o == eq_rof2::ops::OP_Stun)
            .map(|(_, d)| &d[..4])
            .collect();
        assert_eq!(sent, [1000u32.to_le_bytes(), 500u32.to_le_bytes()]);
    }

    /// Sitting down, crouching or lying down with no cast in the air ends the pulses of a song
    /// (`InterruptSpell` in song mode: `ZeroBardPulseVars`, no packet); standing up does not.
    #[tokio::test]
    async fn sitting_down_ends_the_pulses_of_a_song() {
        let (mut s, id) = bard_fixture();
        let a = Arc::new(heal_song(801, 10));
        let animation = |parameter: u32| {
            let mut b = id.to_le_bytes().to_vec();
            b.extend(14u16.to_le_bytes());
            b.extend(parameter.to_le_bytes());
            b
        };
        s.start_song(id, &a, 0, id);
        s.handle_spawn_appearance(id, &animation(100));
        assert!(s.entity.clients[&id].casting.song.is_some());
        for parameter in [110, 111, 115] {
            s.start_song(id, &a, 0, id);
            s.entity.clients.get_mut(&id).unwrap().outbox.clear();
            s.handle_spawn_appearance(id, &animation(parameter));
            let c = &s.entity.clients[&id];
            assert!(c.casting.song.is_none(), "animation {parameter}");
            assert!(
                !c.outbox
                    .iter()
                    .any(|(op, _)| *op == eq_rof2::ops::OP_InterruptCast),
                "the song ends without a word"
            );
        }
    }

    /// A buff song (Warsong: short_buff_box 1, 3 ticks) lands in the song window: a buff slot
    /// from 42 up, announced to the client with that slot, and refreshed by the next pulse.
    #[tokio::test]
    async fn a_buff_song_lands_in_the_song_window() {
        let (mut s, id) = bard_fixture();
        let mut warsong = song(734, 41);
        warsong.formula.effect_id = [254; 12];
        warsong.formula.effect_id[0] = se::CHA;
        warsong.formula.formula[0] = 100;
        warsong.formula.base_value[0] = 5;
        warsong.formula.target_type = 6;
        warsong.formula.buff_duration_formula = 5;
        warsong.formula.buff_duration = 3;
        warsong.formula.valid = true;
        warsong.formula.detrimental = false;
        warsong.formula.good_effect = 1;
        warsong.short_buff = true;
        warsong.range = 100.0;
        let warsong = Arc::new(warsong);
        s.entity.clients.get_mut(&id).unwrap().outbox.clear();
        s.start_song(id, &warsong, 0, id);
        crate::timer::set_for_test(16_001);
        s.process_bard_songs().await;
        let m = s.entity.mob_ref(id).unwrap();
        let slot = m
            .buffs
            .slots
            .iter()
            .position(|b| b.as_ref().is_some_and(|b| b.row.spell_id == 734));
        assert!(
            slot.is_some_and(|i| i >= 42),
            "the song is in a song slot: {slot:?}"
        );
        let sent: Vec<_> = s.entity.clients[&id]
            .outbox
            .iter()
            .filter(|(op, _)| *op == eq_rof2::ops::OP_BuffCreate)
            .collect();
        assert!(!sent.is_empty(), "the client is told about the song buff");
        assert!(
            !s.entity.clients[&id]
                .outbox
                .iter()
                .any(|(op, _)| *op == eq_rof2::ops::OP_Buff),
            "no OP_Buff duration packet for a RoF2 client (spell_effects.cpp:3869)"
        );
        // the next pulse refreshes the buff in its slot without a fade (the from_bard_song_pulse case of AddBuff); the
        // zone already did, this keeps it so
        s.entity.clients.get_mut(&id).unwrap().outbox.clear();
        crate::timer::set_for_test(22_002);
        s.process_bard_songs().await;
        let fades = s.entity.clients[&id]
            .outbox
            .iter()
            .filter(|(op, d)| {
                *op == eq_rof2::ops::OP_Buff
                    && pod::read::<SpellBuffPacket_Struct>(d).is_ok_and(|p| p.bufffade == 1)
            })
            .count();
        assert_eq!(fades, 0, "a pulse does not fade the song it refreshes");
        assert!(
            s.entity.clients[&id]
                .outbox
                .iter()
                .any(|(op, _)| *op == eq_rof2::ops::OP_BuffCreate),
            "the whole buff list goes out, it puts the icon in the song window"
        );
    }

    /// `SpellFinished` on a pulse takes the endurance and then `TryTriggerOnCastRequirement` (spells.cpp:2773-2780): a buff
    /// that waits for the requirement (SE 442, a restriction 0 passes) casts its spell on the singer and fades.
    #[tokio::test]
    async fn a_pulse_tries_the_buffs_that_wait_for_a_cast_requirement() {
        use crate::buffs::Buff;
        use eq_db_repos::tables::character_buffs::CharacterBuffs;
        let (mut s, id) = bard_fixture();
        let mut waits = song(950, 41);
        waits.formula.effect_id = [254; 12];
        waits.formula.effect_id[0] = 442;
        waits.formula.base_value[0] = 951;
        waits.formula.buff_duration = 50;
        s.spells.insert_for_test(waits.clone());
        let row = Buff {
            row: CharacterBuffs {
                spell_id: 950,
                caster_level: 10,
                ticsremaining: 50,
                ..Default::default()
            },
            caster: 0,
        };
        s.add_spell_buff(id, &waits, row);
        let has = |s: &Server| {
            s.entity
                .mob_ref(id)
                .unwrap()
                .buffs
                .slots
                .iter()
                .flatten()
                .any(|b| b.row.spell_id == 950)
        };
        assert!(has(&s));
        let mut sp = heal_song(804, 10);
        sp.formula.endurance_cost = 7;
        s.entity.clients.get_mut(&id).unwrap().max_end = 100;
        s.entity.clients.get_mut(&id).unwrap().endurance = 50;
        s.start_song(id, &Arc::new(sp), 0, id);
        crate::timer::set_for_test(16_001);
        s.process_bard_songs().await;
        assert!(!has(&s), "the pulse tried it");
    }

    /// A Mass Group Buff makes a group song reach everyone in range, costs twice the endurance and is used up
    /// (spells.cpp:2649, 2752, 2773-2780). Before, a pulse ignored it.
    #[tokio::test]
    async fn a_pulse_follows_a_mass_group_buff() {
        let (mut s, id) = bard_fixture();
        let mut other = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
        other.client_state = ClientState::Connected;
        other.conn_state = ConnState::ClientConnectFinished;
        other.class_ = BARD;
        other.level = 30;
        other.pp.race = 1;
        other.race = 1;
        other.max_hp = 100;
        other.set_combat_hp(50);
        let other = s.entity.add_client(other);
        let mut sp = heal_song(806, 10);
        sp.formula.target_type = crate::spell_targets::st::GROUP;
        sp.formula.endurance_cost = 7;
        sp.formula.detrimental = false;
        sp.can_mgb = true;
        let sp = Arc::new(sp);
        {
            let c = s.entity.clients.get_mut(&id).unwrap();
            c.max_end = 100;
            c.endurance = 50;
            c.combat.mgb = true;
        }
        s.start_song(id, &sp, 0, id);
        crate::timer::set_for_test(16_001);
        s.process_bard_songs().await;
        assert_eq!(
            s.entity.clients[&other].combat_hp(),
            60,
            "everyone in range"
        );
        assert_eq!(s.entity.clients[&id].endurance, 36, "twice the endurance");
        assert!(!s.entity.clients[&id].combat.mgb, "used up");
        crate::timer::set_for_test(22_002);
        s.process_bard_songs().await;
        assert_eq!(
            s.entity.clients[&other].combat_hp(),
            60,
            "the next pulse is a plain one"
        );
        assert_eq!(s.entity.clients[&id].endurance, 29);
    }

    /// `SpellFinished` returns false for a single target buff that did not take hold (spells.cpp:2590), the pulse fails and the
    /// song ends abruptly, with no endurance taken (client_process.cpp:235-236). Before, it paid and went on pulsing.
    #[tokio::test]
    async fn a_pulse_of_a_refused_buff_ends_the_song_and_pays_nothing() {
        let (mut s, id) = bard_fixture();
        let mut buff = song(960, 41);
        buff.formula.effect_id = [254; 12];
        buff.formula.effect_id[0] = se::CHA;
        buff.formula.formula[0] = 100;
        buff.formula.base_value[0] = 5;
        buff.formula.target_type = 6;
        buff.formula.buff_duration_formula = 5;
        buff.formula.buff_duration = 3;
        buff.formula.valid = true;
        buff.formula.good_effect = 1;
        buff.formula.detrimental = false;
        buff.formula.endurance_cost = 7;
        buff.short_buff = true;
        buff.range = 100.0;
        // a stronger buff of the same effect is up: the song does not stack with it and is refused
        let mut strong = buff.clone();
        strong.id = 959;
        strong.formula.base_value[0] = 50;
        strong.formula.endurance_cost = 0;
        strong.short_buff = false;
        s.spells.insert_for_test(strong.clone());
        let row = crate::buffs::Buff {
            row: eq_db_repos::tables::character_buffs::CharacterBuffs {
                spell_id: 959,
                caster_level: 30,
                ticsremaining: 50,
                ..Default::default()
            },
            caster: 0,
        };
        assert!(s.add_spell_buff(id, &strong, row).is_some());
        s.entity.clients.get_mut(&id).unwrap().max_end = 100;
        s.entity.clients.get_mut(&id).unwrap().endurance = 50;
        s.spells.insert_for_test(buff.clone());
        let buff = Arc::new(buff);
        s.start_song(id, &buff, 0, id);
        crate::timer::set_for_test(16_001);
        s.process_bard_songs().await;
        let held = s
            .entity
            .mob_ref(id)
            .unwrap()
            .buffs
            .slots
            .iter()
            .flatten()
            .any(|b| b.row.spell_id == 960);
        assert!(!held, "the buff did not take hold");
        assert!(
            s.entity.clients[&id].casting.song.is_none(),
            "the song ended"
        );
        assert_eq!(s.entity.clients[&id].endurance, 50, "nothing paid");
    }

    /// `SpellFinished` takes `SpellOnTarget`'s answer, not the buff list's: a pulse whose landing is refused ends the song while
    /// the buff the pulse before it put up is still there (spells.cpp:2590).
    #[tokio::test]
    async fn a_refused_relanding_ends_the_song_while_the_last_pulses_buff_is_up() {
        let (mut s, id) = bard_fixture();
        let mut buff = song(961, 41);
        buff.formula.effect_id = [254; 12];
        buff.formula.effect_id[0] = se::CHA;
        buff.formula.formula[0] = 100;
        buff.formula.base_value[0] = 5;
        buff.formula.target_type = 6;
        buff.formula.buff_duration_formula = 5;
        buff.formula.buff_duration = 3;
        buff.formula.valid = true;
        buff.formula.good_effect = 1;
        buff.formula.detrimental = false;
        buff.short_buff = true;
        buff.range = 100.0;
        s.spells.insert_for_test(buff.clone());
        s.start_song(id, &Arc::new(buff), 0, id);
        let held = |s: &Server| {
            s.entity
                .mob_ref(id)
                .unwrap()
                .buffs
                .slots
                .iter()
                .flatten()
                .any(|b| b.row.spell_id == 961)
        };
        crate::timer::set_for_test(16_001);
        s.process_bard_songs().await;
        assert!(held(&s) && s.entity.clients[&id].casting.song.is_some());
        // the singer is invulnerable now (a GM's): the next landing is refused, the last one's buff is still up
        s.entity.clients.get_mut(&id).unwrap().gminvul = true;
        crate::timer::set_for_test(22_002);
        s.process_bard_songs().await;
        assert!(held(&s), "the old buff is still up");
        assert!(
            s.entity.clients[&id].casting.song.is_none(),
            "the song ended"
        );
    }

    /// Only a song (or an item click) stops the pulsing song when its cast begins (spells.cpp:232); a gem cast of
    /// any other spell leaves it. Interrupting that cast ends the song and interrupts the cast (InterruptSpell
    /// without a spell id takes the cast's, spells.cpp:1233-1238). Before, nothing was sent and the spell bar
    /// stayed locked.
    #[tokio::test]
    async fn a_cast_that_is_no_song_leaves_the_song_until_it_is_interrupted() {
        let (mut s, id) = bard_fixture();
        let song = heal_song(801, 10);
        let mut other = heal_song(802, 1);
        other.extra.ints.is_discipline = 1; // no song, though a bard casts it
        other.formula.cast_time = 3000;
        assert!(!is_bard_song(&other));
        s.spells.insert_for_test(song.clone());
        s.spells.insert_for_test(other);
        s.start_song(id, &Arc::new(song), 0, id);
        s.entity.clients.get_mut(&id).unwrap().pp.mem_spells[0] = 802;
        // a GM never fizzles: the cast is certain to start
        s.entity.clients.get_mut(&id).unwrap().pp.gm = 1;
        let packet: Vec<u8> = [0u32, 802, 0, 0, 0]
            .iter()
            .flat_map(|v| v.to_le_bytes())
            .chain([0; 16])
            .collect();
        s.cast_spell_request(id, &packet).await;
        let c = s.entity.clients.get_mut(&id).unwrap();
        assert!(c.casting.active.is_some(), "casting");
        assert!(c.casting.song.is_some(), "still singing");
        c.outbox.clear();
        s.interrupt_active_spell(id);
        let c = &s.entity.clients[&id];
        assert!(c.casting.active.is_none() && c.casting.song.is_none());
        let interrupt = c
            .outbox
            .iter()
            .find(|p| p.0 == eq_rof2::ops::OP_InterruptCast)
            .expect("the cast is interrupted");
        assert_eq!(interrupt.1[4..8], 439u32.to_le_bytes(), "INTERRUPT_SPELL");
        assert!(
            c.outbox.iter().any(|p| p.0 == eq_rof2::ops::OP_ManaChange),
            "the spell bar is freed"
        );
    }

    /// A fizzle is no interrupt: only a song that fails ends the pulsing song (spells.cpp:232). Before, any
    /// fizzle ended it.
    #[tokio::test]
    async fn only_a_fizzled_song_ends_the_song() {
        let (mut s, id) = bard_fixture();
        let song = heal_song(801, 10);
        let mut other = heal_song(802, 1);
        other.extra.ints.is_discipline = 1;
        s.spells.insert_for_test(song.clone());
        s.spells.insert_for_test(other);
        s.start_song(id, &Arc::new(song), 0, id);
        s.send_cast_fizzle(id, 802, 0, 173);
        assert!(
            s.entity.clients[&id].casting.song.is_some(),
            "still singing"
        );
        s.send_cast_fizzle(id, 801, 0, MISS_NOTE);
        assert!(
            s.entity.clients[&id].casting.song.is_none(),
            "a missed note"
        );
    }

    #[tokio::test]
    async fn a_song_ends_abruptly_when_its_target_is_gone() {
        let (mut s, id) = bard_fixture();
        let mut other = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
        other.client_state = ClientState::Connected;
        other.conn_state = ConnState::ClientConnectFinished;
        let other = s.entity.add_client(other);
        let a = Arc::new(heal_song(801, 10));
        s.start_song(id, &a, 0, other);
        s.remove_entity(other, Some(1));
        assert!(
            s.entity.clients[&id].casting.song.is_none(),
            "scrubbed with its target"
        );
        crate::timer::set_for_test(16_001);
        s.process_bard_songs().await;
        assert_eq!(s.entity.clients[&id].combat_hp(), 50);
    }

    fn buff_of(spell: u16, instrument_mod: i32, caster: u16) -> crate::buffs::Buff {
        crate::buffs::Buff {
            row: eq_db_repos::tables::character_buffs::CharacterBuffs {
                spell_id: spell,
                caster_level: 30,
                ticsremaining: 50,
                instrument_mod,
                ..Default::default()
            },
            caster,
        }
    }

    /// STR +20, 30 haste and 10 HP regen.
    fn stat_song(id: u16, skill: i32) -> SpellData {
        let mut s = song(id, skill);
        s.formula.effect_id = [254; 12];
        for (i, (e, base)) in [(4, 20), (11, 130), (se::CURRENT_HP, 10)]
            .into_iter()
            .enumerate()
        {
            s.formula.effect_id[i] = e;
            s.formula.formula[i] = 100;
            s.formula.base_value[i] = base;
        }
        s.formula.valid = true;
        s.formula.good_effect = 1;
        s
    }

    /// `(str, haste, regen)` of `id` with the buff up.
    fn stats_with(
        s: &mut Server,
        id: u16,
        spell: &SpellData,
        buff: crate::buffs::Buff,
    ) -> (i32, i32, i64) {
        s.spells.insert_for_test(spell.clone());
        assert!(s.add_spell_buff(id, spell, buff).is_some());
        s.recalculate_buffs(id);
        let b = &s.entity.mob_ref(id).unwrap().buffs.stats;
        (b.str, b.haste, b.hp_regen)
    }

    /// `ApplySpellsBonuses` reads a buff through `CalcSpellEffectValue` with the buff's `instrument_mod`: stats and
    /// regeneration grow, haste does not (`IsInstrumentModifierAppliedToSpellEffect`), a row without a mod (0) is a
    /// plain one, and the same song sung again without the instrument takes its place at the plain values. Before,
    /// the instrument did nothing to a song's buff.
    #[test]
    fn an_instrument_raises_what_a_songs_buff_gives() {
        // a drum song and a singing one
        for skill in [70, 41] {
            let (mut s, id) = bard_fixture();
            let spell = stat_song(820, skill);
            assert_eq!(
                stats_with(&mut s, id, &spell, buff_of(820, 20, id)),
                (40, 30, 20)
            );
            assert_eq!(
                stats_with(&mut s, id, &spell, buff_of(820, 10, id)),
                (20, 30, 10)
            );
            assert_eq!(
                stats_with(&mut s, id, &spell, buff_of(820, 0, id)),
                (20, 30, 10)
            );
        }
        // no instrument skill, a bard's own: nothing
        let (mut s, id) = bard_fixture();
        let spell = stat_song(821, 5);
        assert_eq!(
            stats_with(&mut s, id, &spell, buff_of(821, 20, id)),
            (20, 30, 10)
        );
        // a non-bard's mod above 10 is its base effects focus (SPA 413): every effect, the raw haste value too
        s.entity.clients.get_mut(&id).unwrap().class_ = 1;
        assert_eq!(
            stats_with(&mut s, id, &spell, buff_of(821, 20, id)),
            (40, 160, 20)
        );
    }

    /// A debuff song on an NPC, and the rune a song starts with.
    #[test]
    fn an_instrument_deepens_a_debuff_song_and_a_songs_rune() {
        let (mut s, id) = bard_fixture();
        let npc = s.add_npc(crate::npc::Npc::new(
            Arc::new(crate::npc_types::NpcType {
                class_: 1,
                level: 10,
                max_hp: 100,
                current_hp: 100,
                ..Default::default()
            }),
            0,
            [0.0; 4],
            None,
        ));
        let mut debuff = stat_song(822, 70);
        debuff.formula.base_value[0] = -20;
        debuff.formula.good_effect = 0;
        assert_eq!(
            stats_with(&mut s, npc, &debuff, buff_of(822, 20, id)).0,
            -40
        );

        let mut rune = stat_song(823, 70);
        rune.formula.effect_id[0] = 55; // SE_Rune
        rune.formula.base_value[0] = 100;
        let mob = s.spell_mob(id).unwrap();
        let mut buff = buff_of(823, 20, id);
        s.init_buff_runes(&mut buff, &rune, &mob, id, &mob);
        assert_eq!(buff.row.melee_rune, 200);
    }

    #[test]
    fn instruments_raise_the_song_mod_up_to_the_cap() {
        let (mut s, id) = bard_fixture();
        let mut d: eq_rof2::structs::emu::ItemData = eq_rof2::pod::zeroed();
        d.ID = 7001;
        d.Slots = 0x7f_ffff;
        d.Races = 0xffff;
        d.Classes = 0xffff;
        d.BardType = 26; // percussion
        d.BardValue = 30;
        let inst = ItemInstance::new(Arc::new(d), 0, &mut Serials::default());
        let c = s.entity.clients.get_mut(&id).unwrap();
        c.items.inv.put_item(14, inst);
        c.calc_bonuses(&s.combat_data, &s.rules);
        let mut skills = c.pp.skills;
        skills[70] = 100;
        c.pp.skills = skills;
        let mut drum = song(810, 70);
        drum.song_cap = 100; // cap 20
        assert_eq!(s.instrument_mod(id, &drum), 20);
        drum.song_cap = 0; // no cap from the spell file
        assert_eq!(s.instrument_mod(id, &drum), 30);
        // an AA's song gets no instrument
        s.entity.clients.get_mut(&id).unwrap().casting.finishing_aa = 7;
        assert_eq!(s.instrument_mod(id, &drum), 10);
        s.entity.clients.get_mut(&id).unwrap().casting.finishing_aa = 0;
        // singing does not need the skill, a song of another instrument gets nothing
        let singing = song(811, 41);
        assert_eq!(s.instrument_mod(id, &singing), 10);
        // without the skill the instrument gives nothing
        let c = s.entity.clients.get_mut(&id).unwrap();
        let mut skills = c.pp.skills;
        skills[70] = 0;
        c.pp.skills = skills;
        assert_eq!(s.instrument_mod(id, &drum), 10);
    }

    #[test]
    fn song_flow_fits_a_1mb_stack() {
        crate::itest::small_stack(1 << 20, a_buff_song_lands_in_the_song_window);
    }
}
