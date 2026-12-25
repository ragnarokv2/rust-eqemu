//! `Beacon` (zone/beacon.cpp) and the `IsAEDurationSpell` branch of `Mob::SpellFinished`: an area
//! spell with an `AEDuration` of 2500 ms or more (the rains, storms and the like) is not cast once
//! but aimed at a beacon, which casts it again every 2.5 seconds for `AEDuration` (a wave each).
//!
//! The beacon keeps the number of targets the spell may still hit across its waves (4, or the
//! spell's `aemaxtargets`), so a rain hits that many mobs in all; `Spells:OldRainTargets` drops the
//! count and every wave takes the usual cap again.
//!
//! shortcut: a beacon is a record of the zone, not an entity (nothing targets or sees it); a ring
//! spell (`ST_Ring`) is centered on the caster's target (the zone keeps no target ring location),
//! `Spells:FixBeaconHeading` keeps the caster's heading in the beacon (else north), though nothing reads it.
//! A wave measures `CalcSpellPowerDistanceMod` from the beacon.

use std::sync::Arc;

use crate::Server;
use crate::spell_data::SpellData;
use crate::spell_targets::st;
use crate::timer::Timer;

/// `IsAEDurationSpell`
pub(crate) fn is_ae_duration_spell(s: &SpellData) -> bool {
    s.extra.ints.ae_duration >= 2500
        && matches!(
            s.formula.target_type,
            st::AE_TARGET | st::UNDEAD_AE | st::AE_CASTER | st::RING
        )
}

/// One `Beacon` that casts a spell (`AELocationSpell` was called on it).
pub(crate) struct Beacon {
    pub pos: [f32; 4],
    pub caster: u16,
    pub spell: Arc<SpellData>,
    pub resist_adjust: i32,
    /// waves left (`spell_iterations`)
    pub iterations: i32,
    /// targets the spell may still hit over the waves
    pub max_targets: i32,
    pub spell_timer: Timer,
    /// the beacon is gone after `AEDuration` (`remove_timer`)
    pub remove_timer: Timer,
}

impl Beacon {
    /// `new Beacon(pos, aoe_duration)` followed by `AELocationSpell`.
    pub(crate) fn new(
        pos: [f32; 4],
        caster: u16,
        spell: Arc<SpellData>,
        resist_adjust: i32,
    ) -> Self {
        let duration = spell.extra.ints.ae_duration.max(0) as u32;
        let mut spell_timer = Timer::new(2500);
        spell_timer.trigger();
        Self {
            pos,
            caster,
            iterations: (spell.extra.ints.ae_duration / 2500).max(1),
            max_targets: if spell.ae_max_targets != 0 {
                spell.ae_max_targets
            } else {
                4
            },
            resist_adjust,
            remove_timer: Timer::new(duration.max(1)),
            spell_timer,
            spell,
        }
    }
}

impl Server {
    /// `Beacon::Process`: `(!caster->IsNPC() && !caster->IsAIControlled()) && target_type != ST_AECaster` (a player
    /// whose movement the zone has taken over, as in fear, is AI controlled and no more hit by its own rain than an NPC)
    pub(crate) fn beacon_affects_caster(&self, caster: u16, spell: &SpellData) -> bool {
        !self.entity.npcs.contains_key(&caster)
            && !self.client_ai_controlled(caster)
            && spell.formula.target_type != st::AE_CASTER
    }

    /// IsAEDurationSpell (spells.cpp:2467): the beacon sits at the ring location of a ring spell, at the caster for a
    /// point blank one, else at the target (at the caster without one).
    pub(crate) fn aim_beacon(
        &mut self,
        caster: u16,
        spell: &Arc<SpellData>,
        target: Option<u16>,
        adjust: i32,
    ) {
        let st = spell.formula.target_type;
        let ring = (st == st::RING).then(|| self.target_ring_pos(caster));
        let at = target.filter(|_| st != st::AE_CASTER);
        if let Some(pos) = ring.or_else(|| {
            at.and_then(|t| self.mob_pos(t))
                .or_else(|| self.mob_pos(caster))
        }) {
            self.add_beacon(pos, caster, spell, adjust);
        }
    }

    /// Aim an AE duration spell at a beacon at `pos` (the cast's own landing is skipped).
    pub(crate) fn add_beacon(
        &mut self,
        mut pos: [f32; 4],
        caster: u16,
        spell: &Arc<SpellData>,
        adjust: i32,
    ) {
        // live has a bug where the heading is always north
        if !self.rules.b("Spells:FixBeaconHeading") {
            pos[3] = 0.0;
        }
        self.beacons
            .push(Beacon::new(pos, caster, spell.clone(), adjust));
    }

    /// `Beacon::Process` of every beacon: a wave when the 2.5 s timer fires, and the beacon is
    /// removed when its life is over.
    pub(crate) async fn process_beacons(&mut self) {
        if self.beacons.is_empty() {
            return;
        }
        let mut beacons = std::mem::take(&mut self.beacons);
        let old_rain = self.rules.b("Spells:OldRainTargets");
        for b in &mut beacons {
            if b.spell_timer.enabled() && b.spell_timer.check() {
                let alive = self.spell_mob(b.caster);
                let waves = b.iterations;
                b.iterations -= 1;
                if let Some(mob) = alive.filter(|_| waves != 0 && b.max_targets != 0) {
                    // NPCs are never hit by their own AE, nor a player by a point blank one
                    let affect_caster = self.beacon_affects_caster(b.caster, &b.spell);
                    // a rain carries its count over the waves unless the old behaviour is on
                    let cap = (!old_rain).then_some(b.max_targets);
                    let spell = b.spell.clone();
                    let targets =
                        self.beacon_wave_targets(b.caster, &spell, b.pos, affect_caster, cap);
                    for &t in &targets {
                        Box::pin(self.land_spell_with(
                            b.caster,
                            t,
                            &mob,
                            &spell,
                            Some(b.resist_adjust),
                        ))
                        .await;
                    }
                    if cap.is_some() {
                        b.max_targets -= targets.len() as i32;
                    }
                } else {
                    // done casting, or the caster is gone
                    b.iterations = 0;
                    b.spell_timer.disable();
                }
            }
        }
        // a beacon lives until its remove timer fires
        beacons.retain_mut(|b| !b.remove_timer.check());
        beacons.append(&mut self.beacons);
        self.beacons = beacons;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::spell_effects::tests::{spell, zone_fixture};

    fn rain(id: u16, duration: i32) -> Arc<SpellData> {
        let mut s = spell(id, 0, -10, 0, true);
        // SE 0 (current hit points) at -10 aimed at an area
        s.formula.target_type = st::AE_TARGET;
        s.aoe_range = 100.0;
        s.range = 200.0;
        s.extra.ints.ae_duration = duration;
        Arc::new(s)
    }

    /// A rain does not hit its caster when the caster is an NPC or a player the zone moves (AI controlled), nor does a point
    /// blank one.
    #[test]
    fn a_rain_spares_an_ai_controlled_caster() {
        let (mut s, caster, npc) = zone_fixture();
        let sp = rain(905, 7500);
        assert!(
            s.beacon_affects_caster(caster, &sp),
            "a free player is hit by its own rain"
        );
        assert!(!s.beacon_affects_caster(npc, &sp), "an NPC never");
        s.client_ai_start(caster);
        assert!(
            !s.beacon_affects_caster(caster, &sp),
            "a player under the zone's control is AI controlled"
        );
        let mut pb = (*rain(906, 7500)).clone();
        pb.formula.target_type = st::AE_CASTER;
        assert!(!s.beacon_affects_caster(npc, &pb));
    }

    #[test]
    fn only_a_long_area_spell_makes_a_beacon() {
        assert!(is_ae_duration_spell(&rain(1, 7500)));
        assert!(
            !is_ae_duration_spell(&rain(1, 5)),
            "single digit values do not count"
        );
        let mut s = (*rain(1, 7500)).clone();
        s.formula.target_type = st::GROUP;
        assert!(!is_ae_duration_spell(&s));
    }

    #[test]
    fn a_new_beacon_counts_its_waves_and_targets() {
        crate::timer::set_for_test(0);
        let b = Beacon::new([0.0; 4], 1, rain(1, 7500), 0);
        assert_eq!((b.iterations, b.max_targets), (3, 4));
        let b = Beacon::new([0.0; 4], 1, rain(1, 2500), 0);
        assert_eq!(b.iterations, 1);
        let mut s = (*rain(1, 7500)).clone();
        s.ae_max_targets = 9;
        assert_eq!(Beacon::new([0.0; 4], 1, Arc::new(s), 0).max_targets, 9);
    }

    /// A rain hits in waves, 2.5 seconds apart, and is gone when its time is over.
    #[tokio::test]
    async fn a_rain_hits_in_waves() {
        let (mut s, caster, npc) = zone_fixture();
        let sp = rain(900, 7500);
        s.spells.insert_for_test((*sp).clone());
        let hp = |s: &Server| s.entity.npcs[&npc].current_hp;
        let before = hp(&s);
        let pos = s.entity.npcs[&npc].position;
        s.add_beacon(pos, caster, &sp, 0);
        // the first wave is at once
        s.process_beacons().await;
        let after_one = hp(&s);
        assert!(
            after_one < before,
            "the first wave lands: {before} {after_one}"
        );
        // nothing before the next 2.5 s
        s.process_beacons().await;
        assert_eq!(hp(&s), after_one);
        crate::timer::set_for_test(2600);
        s.process_beacons().await;
        assert!(hp(&s) < after_one, "the second wave");
        // the beacon is gone when its time is over
        crate::timer::set_for_test(8000);
        s.process_beacons().await;
        assert!(s.beacons.is_empty());
    }

    /// A rain's target count is shared by its waves; `Spells:OldRainTargets` gives each wave its own.
    #[tokio::test]
    async fn the_target_count_runs_down_over_the_waves_unless_old_rain_targets() {
        use crate::npc::Npc;
        use crate::npc_types::NpcType;
        for old in [false, true] {
            let (mut s, caster, near) = zone_fixture();
            let far = s.add_npc(Npc::new(
                Arc::new(NpcType {
                    level: 10,
                    max_hp: 100,
                    current_hp: 100,
                    ..Default::default()
                }),
                0,
                [5.0; 4],
                None,
            ));
            s.rules
                .set("Spells:OldRainTargets", if old { "true" } else { "false" });
            let mut sp = (*rain(901, 7500)).clone();
            sp.ae_max_targets = 1;
            let sp = Arc::new(sp);
            s.spells.insert_for_test((*sp).clone());
            s.add_beacon([1.0; 4], caster, &sp, 0);
            s.process_beacons().await;
            crate::timer::set_for_test(2600);
            s.process_beacons().await;
            let lost = |s: &Server, id: u16| 100 - s.entity.npcs[&id].current_hp;
            // one target in all: the nearest takes the first wave and the count is spent; with the
            // old rain targets every wave takes the usual cap (the same nearest mob again)
            assert_eq!(lost(&s, near), if old { 20 } else { 10 }, "old {old}");
            assert_eq!(lost(&s, far), 0);
        }
    }

    /// `Mob::SpellFinished` called directly (an instant `#castspell`, a proc, a script) puts an AE duration spell on
    /// a beacon too (spells.cpp:2467). Before, it landed one wave at once and no other.
    #[tokio::test]
    async fn a_direct_finish_of_a_rain_aims_a_beacon() {
        let (mut s, caster, npc) = zone_fixture();
        s.spell_finished(caster, npc, &rain(905, 7500)).await;
        assert_eq!(s.beacons.len(), 1);
        s.beacons.clear();
        s.entity.npcs.get_mut(&npc).unwrap().mob.position = [500.0, 0.0, 0.0, 0.0];
        s.spell_finished(caster, npc, &rain(905, 7500)).await;
        assert!(s.beacons.is_empty(), "out of range");
    }
}
