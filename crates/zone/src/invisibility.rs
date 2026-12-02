//! Invisibility and see invisible: mob.cpp `Mob::IsInvisible`, `CalcInvisibleLevel`, `SetInvisible`,
//! `BreakCharmPetIfConditionsMet` and `GetSeeInvisibleLevelFromNPCStat`, bonuses.cpp (the levels a
//! buff gives), spell_effects.cpp `Mob::BreakInvisibleSpells` and DoBuffTic's invisibility part,
//! spells.cpp (the double invisibility check, a hostile spell breaks it), attack.cpp
//! `CommonBreakInvisibleFromCombat` - upstream 57a09d4.
//!
//! How invisible a mob is, and how well it sees the invisible, is read from its buffs when they are
//! recalculated (`Buffs::invisible`, `invisible_undead`, `invisible_animals`, `see_invis`). An NPC's
//! own sight is rolled from its type when it joins the zone. An NPC that cannot see a client does not
//! aggro on it and has no opinion of it (faction.rs).
//!
//! Not ported: see invisible from items and AAs; `nobuff_invisible` (the invisibility a script or
//! Fading Memories sets without a buff); improved hide (Shroud of Stealth); `Spells:InvisRequiresGroup`;
//! an NPC that is invisible to a client stays targetable.

use crate::Server;
use crate::buffs::Buff;
use crate::client::Client;
use crate::combat::Body;
use crate::mob::MobState;
use crate::npc::Npc;
use crate::spell_data::SpellData;

pub(crate) const SE_INVISIBILITY: i32 = 12;
pub(crate) const SE_SEE_INVIS: i32 = 13;
pub(crate) const SE_INVIS_VS_UNDEAD: i32 = 28;
pub(crate) const SE_INVIS_VS_ANIMALS: i32 = 29;
pub(crate) const SE_INVISIBILITY2: i32 = 314;
pub(crate) const SE_INVIS_VS_UNDEAD2: i32 = 315;
pub(crate) const SE_IMPROVED_INVIS_ANIMALS: i32 = 316;

/// MAX_INVISIBILTY_LEVEL
pub(crate) const MAX_INVISIBILITY_LEVEL: i64 = 254;
/// AppearanceType::Invisibility
const APPEARANCE_INVISIBILITY: u16 = 3;
const BODY_UNDEAD: u8 = 3;
const BODY_SUMMONED_UNDEAD: u8 = 8;
const BODY_ANIMAL: u8 = 21;
const SKILL_DIVINATION: usize = 31;

const CHAT_SPELLS: u32 = 264;
const CHAT_SPELL_FAILURE: u32 = 289;
/// "You feel yourself starting to appear."
const INVIS_BEGIN_BREAK: u32 = 275;
/// "%1 tries to cast an invisibility spell on you, but you are already invisible."
const ALREADY_INVIS: u32 = 423;

pub(crate) fn is_invisibility_effect(effect: i32) -> bool {
    matches!(
        effect,
        SE_INVISIBILITY
            | SE_INVIS_VS_UNDEAD
            | SE_INVIS_VS_ANIMALS
            | SE_INVISIBILITY2
            | SE_INVIS_VS_UNDEAD2
            | SE_IMPROVED_INVIS_ANIMALS
    )
}

/// Mob::GetSeeInvisibleLevelFromNPCStat: 1 is level 1 and 2-99 a chance of it; from 100 on the
/// hundreds are the levels over 1 and the rest a chance of that level (else the one below).
/// `roll` is `zone->random.Int(0, 99)`.
pub(crate) fn see_invisible_level(stat: u16, mut roll: impl FnMut() -> i32) -> u8 {
    let stat = i32::from(stat);
    if stat == 0 {
        return 0;
    }
    if stat == 1 {
        return 1;
    }
    if stat < 100 && roll() < stat {
        return 1;
    }
    let level = 1 + stat / 100;
    let chance = stat % 100;
    let max = MAX_INVISIBILITY_LEVEL as i32;
    if chance == 0 || roll() < chance {
        return level.min(max) as u8;
    }
    (level - 1).min(max) as u8
}

/// What Mob::IsInvisible reads about the mob that may be unseen.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Hiding {
    pub invisible: u8,
    pub invisible_undead: u8,
    pub invisible_animals: u8,
    pub hidden: bool,
    pub sneaking: bool,
    pub body: Body,
}

impl Hiding {
    fn of(m: &MobState, hidden: bool, sneaking: bool, body: Body) -> Self {
        Self {
            invisible: m.buffs.invisible,
            invisible_undead: m.buffs.invisible_undead,
            invisible_animals: m.buffs.invisible_animals,
            hidden,
            sneaking,
            body,
        }
    }

    /// Mob::HasAnInvisibilityEffect
    pub(crate) fn any(&self) -> bool {
        self.invisible != 0
            || self.invisible_undead != 0
            || self.invisible_animals != 0
            || self.hidden
    }
}

impl From<&Client> for Hiding {
    fn from(c: &Client) -> Self {
        Self::of(&c.mob, c.combat.hidden, c.combat.sneaking, c.into())
    }
}

impl From<&Npc> for Hiding {
    fn from(n: &Npc) -> Self {
        Self::of(&n.mob, false, false, n.into())
    }
}

/// What Mob::IsInvisible reads about the mob that looks.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Sight {
    pub see_invis: u8,
    pub see_invis_undead: u8,
    pub see_hide: bool,
    pub see_improved_hide: bool,
    pub bodytype: u8,
    pub body: Body,
}

impl From<&Npc> for Sight {
    fn from(n: &Npc) -> Self {
        Self {
            see_invis: n.see_invis.max(n.buffs.see_invis),
            see_invis_undead: n.see_invis_undead,
            see_hide: n.see_hide,
            see_improved_hide: n.see_improved_hide,
            bodytype: n.bodytype,
            body: n.into(),
        }
    }
}

impl From<&Client> for Sight {
    fn from(c: &Client) -> Self {
        Self {
            see_invis: c.buffs.see_invis.max(c.vitals.worn.see_invis),
            see_invis_undead: 0,
            see_hide: false,
            see_improved_hide: false,
            bodytype: 1,
            body: c.into(),
        }
    }
}

/// Mob::IsInvisible(other): whether `who` is unseen by `other`.
pub(crate) fn invisible_to(who: &Hiding, other: &Sight) -> bool {
    if who.invisible != 0 && who.invisible > other.see_invis {
        return true;
    }
    if matches!(other.bodytype, BODY_UNDEAD | BODY_SUMMONED_UNDEAD)
        && who.invisible_undead != 0
        && who.invisible_undead > other.see_invis_undead
    {
        return true;
    }
    if other.bodytype == BODY_ANIMAL
        && who.invisible_animals != 0
        && who.invisible_animals > other.see_invis
    {
        return true;
    }
    if who.hidden && !other.see_hide && !other.see_improved_hide {
        return true;
    }
    // a sneaking mob is not seen from behind
    who.sneaking && crate::combat::behind(who.body, other.body)
}

impl Server {
    /// The sight of a new NPC, from its type (the Mob constructor).
    pub(crate) fn roll_npc_sight(&mut self, npc: &mut Npc) {
        let t = npc.npc_type.clone();
        let mut level = |stat: u16| see_invisible_level(stat, || self.roll_int(0, 99));
        npc.see_invis = level(t.see_invis);
        npc.see_invis_undead = level(t.see_invis_undead);
        npc.see_hide = level(t.see_hide) != 0;
        npc.see_improved_hide = level(t.see_improved_hide) != 0;
    }

    /// `who->IsInvisible(other)` for any two mobs.
    pub(crate) fn is_invisible_to(&self, who: u16, other: u16) -> bool {
        let hiding = if let Some(c) = self.entity.clients.get(&who) {
            Hiding::from(c)
        } else if let Some(n) = self.entity.npcs.get(&who) {
            Hiding::from(n)
        } else {
            return false;
        };
        let sight = if let Some(c) = self.entity.clients.get(&other) {
            Sight::from(c)
        } else if let Some(n) = self.entity.npcs.get(&other) {
            Sight::from(n)
        } else {
            return false;
        };
        invisible_to(&hiding, &sight)
    }

    /// Mob::CalcInvisibleLevel after the buffs of `id` were read again: `was` is how invisible it
    /// was. A change is shown to everybody (SetInvisible), and whoever is unseen loses a charmed pet.
    pub(crate) fn invisibility_recalculated(&mut self, id: u16, was: u8) {
        let Some(m) = self.entity.mob_ref(id) else {
            return;
        };
        let now = m.buffs.invisible;
        let unseen = now != 0 || m.buffs.invisible_undead != 0 || m.buffs.invisible_animals != 0;
        if was != now {
            self.send_appearance(id, APPEARANCE_INVISIBILITY, u32::from(now), true);
        }
        if unseen {
            self.break_charm_pet_of_the_unseen(id);
        }
    }

    /// Mob::BreakCharmPetIfConditionsMet: a charmed pet does not stay with an owner it cannot see
    /// (or, with `Pets:LivelikeBreakCharmOnInvis`, with any owner that hides).
    pub(crate) fn break_charm_pet_of_the_unseen(&mut self, owner: u16) {
        let Some(pet) = self.pet_of(owner).filter(|&p| self.is_charmed(p)) else {
            return;
        };
        if self.rules.b("Pets:LivelikeBreakCharmOnInvis") || self.is_invisible_to(owner, pet) {
            self.fade_buffs_with_effect(pet, crate::charm::SE_CHARM);
        }
    }

    /// Mob::BreakInvisibleSpells
    pub(crate) fn break_invisible_spells(&mut self, id: u16) {
        let Some(b) = self.entity.mob_ref(id).map(|m| &m.buffs) else {
            return;
        };
        let (all, undead, animals) = (b.invisible, b.invisible_undead, b.invisible_animals);
        if all != 0 {
            self.fade_buffs_with_effect(id, SE_INVISIBILITY);
            self.fade_buffs_with_effect(id, SE_INVISIBILITY2);
        }
        if undead != 0 {
            self.fade_buffs_with_effect(id, SE_INVIS_VS_UNDEAD);
            self.fade_buffs_with_effect(id, SE_INVIS_VS_UNDEAD2);
        }
        if animals != 0 {
            self.fade_buffs_with_effect(id, SE_IMPROVED_INVIS_ANIMALS);
            self.fade_buffs_with_effect(id, SE_INVIS_VS_ANIMALS);
        }
    }

    /// Mob::CommonBreakInvisibleFromCombat: who attacks is seen. (NegateIfCombat is not ported.)
    pub(crate) fn common_break_invisible_from_combat(&mut self, id: u16) {
        self.common_break_invisible(id);
    }

    /// SpellOnTarget without `Spells:AllowDoubleInvis`: a second invisibility of the same kind does
    /// not land (a bard's song does). True when the spell is refused.
    pub(crate) fn already_invisible(
        &mut self,
        caster: u16,
        target: u16,
        spell: &SpellData,
    ) -> bool {
        if self.rules.b("Spells:AllowDoubleInvis") || crate::bard::is_bard_song(spell) {
            return false;
        }
        let Some(b) = self.entity.mob_ref(target).map(|m| &m.buffs) else {
            return false;
        };
        let has = |effect| spell.formula.effect_id.contains(&effect);
        let refused = (has(SE_INVISIBILITY) && b.invisible != 0)
            || (has(SE_INVIS_VS_UNDEAD) && b.invisible_undead != 0)
            || (has(SE_INVIS_VS_ANIMALS) && b.invisible_animals != 0);
        if refused {
            let name = self.clean_name(caster);
            if let Some(c) = self.entity.clients.get_mut(&target) {
                c.message_string_args(CHAT_SPELL_FAILURE, ALREADY_INVIS, &[&name]);
            }
        }
        refused
    }

    /// DoBuffTic's invisibility: the plain kinds may start to give way early (less so the better
    /// the caster's divination), and every kind warns in its last tics. Not for a bard's song.
    pub(crate) fn invisibility_tick(
        &mut self,
        id: u16,
        buff: &Buff,
        spell: &SpellData,
        effect: i32,
        caster: Option<&eq_formulas::Mob>,
        target: &eq_formulas::Mob,
    ) {
        if !is_invisibility_effect(effect) || crate::bard::is_bard_song(spell) {
            return;
        }
        let mut tics = buff.row.ticsremaining;
        if tics > 3
            && matches!(
                effect,
                SE_INVISIBILITY | SE_INVIS_VS_ANIMALS | SE_INVIS_VS_UNDEAD
            )
        {
            let m = caster.unwrap_or(target);
            let skill = f64::from(m.get_skill(SKILL_DIVINATION)) + f64::from(m.level) * 3.0;
            let break_chance = 2.0 - 2.0 * (skill / 650.0);
            let roll = self
                .zone
                .as_mut()
                .map_or(100.0, |z| z.spawns.random.real(0.0, 100.0));
            if roll < break_chance {
                // BuffModifyDurationBySpellID(spell, 3)
                tics = 3;
                self.set_buff_duration(id, spell.id, 3);
            }
        }
        if tics <= 3
            && tics > 1
            && let Some(c) = self.entity.clients.get_mut(&id)
        {
            c.message_string(CHAT_SPELLS, INVIS_BEGIN_BREAK);
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use eq_db_repos::tables::spells_new::SpellsNew;
    use eq_rof2::ops::{OP_FormattedMessage, OP_SimpleMessage, OP_SpawnAppearance};

    use super::*;
    use crate::client::{ClientState, ConnState};
    use crate::npc_types::NpcType;

    const INVIS: u16 = 330;
    const IVU: u16 = 331;
    const SEE: u16 = 332;
    const NUKE: u16 = 333;
    const CHARM: u16 = 334;

    /// A buff of 20 tics with one effect of `level`.
    fn spell(id: u16, effect: i32, level: i32) -> SpellData {
        let mut spell = SpellData::from_row(SpellsNew::default(), id);
        spell.formula.effect_id = [254; 12];
        spell.formula.effect_id[0] = effect;
        spell.formula.formula[0] = 100;
        spell.formula.base_value[0] = level;
        spell.formula.buff_duration_formula = 3;
        spell.formula.buff_duration = 20;
        spell.formula.detrimental = false;
        spell.formula.target_type = 5;
        spell.formula.resist_type = 0;
        spell
    }

    /// An NPC of level 30 that scowls at every client.
    fn hostile(s: &mut Server, bodytype: u8, see_invis: u16, at: [f32; 4]) -> u16 {
        s.add_npc(Npc::new(
            Arc::new(NpcType {
                class_: 1,
                level: 30,
                max_hp: 1000,
                current_hp: 1000,
                aggroradius: 70,
                bodytype,
                see_invis,
                combat: crate::combat_data::NpcCombatData {
                    faction: -4,
                    ..Default::default()
                },
                ..Default::default()
            }),
            0,
            at,
            None,
        ))
    }

    fn client(s: &mut Server, name: &[u8]) -> u16 {
        let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
        c.class_ = 14;
        c.level = 30;
        c.name = name.to_vec();
        c.client_state = ClientState::Connected;
        c.conn_state = ConnState::ClientConnectFinished;
        c.current_hp = 100;
        c.mana = 500;
        s.entity.add_client(c)
    }

    /// A zone and an enchanter at the origin.
    fn world() -> (Server, u16) {
        crate::timer::set_for_test(0);
        let (mut s, _) = crate::itest::server(
            0,
            crate::itest::dead_db(),
            vec![crate::itest::test_zone_row()],
        );
        s.zone = Some(crate::zone::Zone::new(
            &s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0,
        ));
        s.zone.as_mut().unwrap().can_combat = true;
        s.zone.as_mut().unwrap().newzone_data.npc_aggro_max_dist = 600;
        let id = client(&mut s, b"Ench");
        (s, id)
    }

    async fn cast(s: &mut Server, caster: u16, target: u16, spell: &SpellData) {
        s.spells.insert_for_test(spell.clone());
        let mob = s.spell_mob(caster).unwrap();
        s.land_spell(caster, target, &mob, spell).await;
    }

    /// The eqstr ids the client was sent since the last look.
    fn lines(s: &mut Server, id: u16) -> Vec<u32> {
        let c = s.entity.clients.get_mut(&id).unwrap();
        let out = c
            .outbox
            .iter()
            .filter_map(|(op, b)| {
                let at = if *op == OP_SimpleMessage {
                    0
                } else if *op == OP_FormattedMessage {
                    4
                } else {
                    return None;
                };
                Some(u32::from_le_bytes(b[at..at + 4].try_into().unwrap()))
            })
            .collect();
        c.outbox.clear();
        out
    }

    /// The invisibility appearances (who, level) the client was sent.
    fn appearances(s: &Server, id: u16) -> Vec<(u16, u32)> {
        s.entity.clients[&id]
            .outbox
            .iter()
            .filter(|(op, _)| *op == OP_SpawnAppearance)
            .map(|(_, b)| {
                (
                    u16::from_le_bytes([b[0], b[1]]),
                    u16::from_le_bytes([b[2], b[3]]),
                    u32::from_le_bytes(b[4..8].try_into().unwrap()),
                )
            })
            .filter(|&(_, kind, _)| kind == APPEARANCE_INVISIBILITY)
            .map(|(who, _, level)| (who, level))
            .collect()
    }

    fn has_buff(s: &Server, id: u16, spell: u16) -> bool {
        s.entity
            .mob_ref(id)
            .unwrap()
            .buffs
            .slots
            .iter()
            .flatten()
            .any(|b| b.row.spell_id == spell)
    }

    /// Whether the NPC picks the client up on its next look around (it forgets again).
    fn notices(s: &mut Server, npc: u16, who: u16) -> bool {
        // the scan of a client has its own timer
        s.scan_npc_aggro();
        crate::timer::set_for_test(crate::timer::current_time() + 60_000);
        s.scan_npc_aggro();
        let hated = s.entity.npcs[&npc].combat.hate.contains(who);
        for n in s.entity.npcs.values_mut() {
            n.combat.hate.clear();
            n.combat.target = None;
        }
        hated
    }

    #[test]
    fn the_sight_of_an_npc_type() {
        let fixed = |stat| see_invisible_level(stat, || panic!("no roll for {stat}"));
        assert_eq!(fixed(0), 0);
        assert_eq!(fixed(1), 1);
        assert_eq!(fixed(100), 2);
        assert_eq!(fixed(300), 4);
        assert_eq!(fixed(25500), 254);
        // 2-99: a chance of level 1, tried twice
        assert_eq!(see_invisible_level(50, || 49), 1);
        assert_eq!(see_invisible_level(50, || 50), 0);
        let mut rolls = [50, 49].into_iter();
        assert_eq!(see_invisible_level(50, || rolls.next().unwrap()), 1);
        // 150: level 2 half of the time, else level 1
        assert_eq!(see_invisible_level(150, || 49), 2);
        assert_eq!(see_invisible_level(150, || 50), 1);
    }

    #[test]
    fn who_is_unseen_by_whom() {
        let body = |heading: f32, x: f32| {
            Body::from(&{
                let mut n = Npc::new(
                    Arc::new(NpcType::default()),
                    0,
                    [x, 0.0, 0.0, heading],
                    None,
                );
                n.size = 6.0;
                n
            })
        };
        let hiding = Hiding {
            invisible: 0,
            invisible_undead: 0,
            invisible_animals: 0,
            hidden: false,
            sneaking: false,
            body: body(0.0, 0.0),
        };
        let sight = Sight {
            see_invis: 0,
            see_invis_undead: 0,
            see_hide: false,
            see_improved_hide: false,
            bodytype: 1,
            body: body(0.0, 10.0),
        };
        assert!(!invisible_to(&hiding, &sight));
        // plain invisibility against the level of sight
        let plain = Hiding {
            invisible: 1,
            ..hiding
        };
        assert!(invisible_to(&plain, &sight));
        assert!(!invisible_to(
            &plain,
            &Sight {
                see_invis: 1,
                ..sight
            }
        ));
        assert!(invisible_to(
            &Hiding {
                invisible: 2,
                ..hiding
            },
            &Sight {
                see_invis: 1,
                ..sight
            }
        ));
        // against the undead: the undead only, and their own kind of sight
        let ivu = Hiding {
            invisible_undead: 1,
            ..hiding
        };
        assert!(!invisible_to(&ivu, &sight));
        for undead in [BODY_UNDEAD, BODY_SUMMONED_UNDEAD] {
            let looks = Sight {
                bodytype: undead,
                ..sight
            };
            assert!(invisible_to(&ivu, &looks));
            assert!(invisible_to(
                &ivu,
                &Sight {
                    see_invis: 5,
                    ..looks
                }
            ));
            assert!(!invisible_to(
                &ivu,
                &Sight {
                    see_invis_undead: 1,
                    ..looks
                }
            ));
        }
        // against animals: animals only, with the plain sight
        let iva = Hiding {
            invisible_animals: 1,
            ..hiding
        };
        let animal = Sight {
            bodytype: BODY_ANIMAL,
            ..sight
        };
        assert!(!invisible_to(&iva, &sight));
        assert!(invisible_to(&iva, &animal));
        assert!(!invisible_to(
            &iva,
            &Sight {
                see_invis: 1,
                ..animal
            }
        ));
        // hiding
        let hidden = Hiding {
            hidden: true,
            ..hiding
        };
        assert!(invisible_to(&hidden, &sight));
        assert!(!invisible_to(
            &hidden,
            &Sight {
                see_hide: true,
                ..sight
            }
        ));
        assert!(!invisible_to(
            &hidden,
            &Sight {
                see_improved_hide: true,
                ..sight
            }
        ));
        // sneaking: unseen from behind only (the looker at x 10 faces away from, then towards x 0)
        let sneaking = Hiding {
            sneaking: true,
            ..hiding
        };
        let behind = crate::combat::behind(sneaking.body, sight.body);
        assert_eq!(invisible_to(&sneaking, &sight), behind);
        let turned = Sight {
            body: body(256.0, 10.0),
            ..sight
        };
        assert_eq!(invisible_to(&sneaking, &turned), !behind);
    }

    #[tokio::test]
    async fn an_npc_gets_its_sight_when_it_joins_the_zone() {
        let (mut s, _) = world();
        let plain = hostile(&mut s, 1, 0, [0.0; 4]);
        let sees = hostile(&mut s, 1, 1, [0.0; 4]);
        let sees_more = hostile(&mut s, 1, 300, [0.0; 4]);
        let sight = |id| s.entity.npcs[&id].see_invis;
        assert_eq!((sight(plain), sight(sees), sight(sees_more)), (0, 1, 4));
    }

    #[tokio::test]
    async fn an_invisible_client_is_not_noticed() {
        let (mut s, id) = world();
        let other = client(&mut s, b"Other");
        let blind = hostile(&mut s, 1, 0, [5.0, 5.0, 0.0, 0.0]);
        let sees = hostile(&mut s, 1, 1, [5.0, -5.0, 0.0, 0.0]);
        assert!(notices(&mut s, blind, id) && notices(&mut s, sees, id));
        cast(&mut s, id, id, &spell(INVIS, SE_INVISIBILITY, 1)).await;
        assert_eq!(s.entity.clients[&id].buffs.invisible, 1);
        // everybody is shown, the client itself too
        assert_eq!(appearances(&s, id), vec![(id, 1)]);
        assert_eq!(appearances(&s, other), vec![(id, 1)]);
        assert_eq!(
            s.entity.clients[&id].fill_spawn_struct(false).spawn.invis,
            1
        );
        assert!(!notices(&mut s, blind, id));
        assert!(notices(&mut s, sees, id));
        assert!(s.is_invisible_to(id, blind) && !s.is_invisible_to(id, sees));
        // a better invisibility is too much for plain sight
        s.fade_buffs_with_effect(id, SE_INVISIBILITY);
        assert_eq!(s.entity.clients[&id].buffs.invisible, 0);
        assert_eq!(appearances(&s, other), vec![(id, 1), (id, 0)]);
        assert!(notices(&mut s, blind, id));
        cast(&mut s, id, id, &spell(INVIS, SE_INVISIBILITY2, 2)).await;
        assert_eq!(s.entity.clients[&id].buffs.invisible, 2);
        assert!(!notices(&mut s, sees, id));
        let sharp = hostile(&mut s, 1, 100, [-5.0, 5.0, 0.0, 0.0]);
        assert!(notices(&mut s, sharp, id));
    }

    #[tokio::test]
    async fn invisibility_to_the_undead_is_for_the_undead() {
        let (mut s, id) = world();
        let living = hostile(&mut s, 1, 0, [5.0, 5.0, 0.0, 0.0]);
        let undead = hostile(&mut s, BODY_UNDEAD, 1, [5.0, -5.0, 0.0, 0.0]);
        cast(&mut s, id, id, &spell(IVU, SE_INVIS_VS_UNDEAD, 1)).await;
        let b = &s.entity.clients[&id].buffs;
        assert_eq!((b.invisible, b.invisible_undead), (0, 1));
        assert!(appearances(&s, id).is_empty(), "nothing to show");
        assert!(notices(&mut s, living, id));
        assert!(!notices(&mut s, undead, id), "plain sight does not help it");
        s.entity.npcs.get_mut(&undead).unwrap().see_invis_undead = 1;
        assert!(notices(&mut s, undead, id));
    }

    #[tokio::test]
    async fn a_see_invisible_buff_gives_sight() {
        let (mut s, id) = world();
        let npc = hostile(&mut s, 1, 0, [5.0, 5.0, 0.0, 0.0]);
        cast(&mut s, id, id, &spell(INVIS, SE_INVISIBILITY, 1)).await;
        assert!(!notices(&mut s, npc, id));
        cast(&mut s, id, npc, &spell(SEE, SE_SEE_INVIS, 1)).await;
        assert_eq!(s.entity.npcs[&npc].buffs.see_invis, 1);
        assert!(notices(&mut s, npc, id));
    }

    #[tokio::test]
    async fn attacks_casts_and_hostile_spells_end_it() {
        let (mut s, id) = world();
        let npc = hostile(&mut s, 1, 0, [3.0, 0.0, 0.0, 0.0]);
        let invis = spell(INVIS, SE_INVISIBILITY, 1);
        let ivu = spell(IVU, SE_INVIS_VS_UNDEAD, 1);
        // a swing
        cast(&mut s, id, id, &invis).await;
        cast(&mut s, id, id, &ivu).await;
        s.melee_swing(id, npc, eq_formulas::combat::SLOT_PRIMARY)
            .await;
        assert!(!has_buff(&s, id, INVIS) && !has_buff(&s, id, IVU));
        let b = &s.entity.clients[&id].buffs;
        assert_eq!((b.invisible, b.invisible_undead), (0, 0));
        assert_eq!(appearances(&s, id), vec![(id, 1), (id, 0)]);
        // a cast of its own
        cast(&mut s, id, id, &invis).await;
        let mut r: eq_rof2::structs::emu::CastSpell_Struct = eq_rof2::pod::zeroed();
        r.spell_id = u32::from(SEE);
        r.inventoryslot = 0xFFFF;
        r.target_id = u32::from(id);
        s.spells.insert_for_test(spell(SEE, SE_SEE_INVIS, 1));
        s.handle_cast_spell(id, &eq_rof2::pod::to_vec(&r)).await;
        assert!(!has_buff(&s, id, INVIS));
        // a hostile spell that lands on it
        cast(&mut s, id, id, &invis).await;
        let mut nuke = spell(NUKE, 0, -1);
        nuke.formula.detrimental = true;
        nuke.formula.buff_duration = 0;
        nuke.formula.buff_duration_formula = 0;
        cast(&mut s, npc, id, &nuke).await;
        assert!(!has_buff(&s, id, INVIS));
        // a helpful one leaves it
        cast(&mut s, id, id, &invis).await;
        cast(&mut s, id, id, &spell(SEE, SE_SEE_INVIS, 1)).await;
        assert!(has_buff(&s, id, INVIS));
    }

    #[tokio::test]
    async fn it_warns_before_it_ends_and_may_end_early() {
        let (mut s, id) = world();
        cast(&mut s, id, id, &spell(INVIS, SE_INVISIBILITY, 1)).await;
        let tics = |s: &Server| {
            s.entity.clients[&id]
                .buffs
                .slots
                .iter()
                .flatten()
                .find(|b| b.row.spell_id == INVIS)
                .map(|b| b.row.ticsremaining)
        };
        assert!(tics(&s).unwrap() > 3);
        lines(&mut s, id);
        // a roll under the chance: three tics are left, and the warning comes at once
        s.zone.as_mut().unwrap().spawns.random = Box::new(crate::random::Scripted::new(&[]));
        crate::timer::set_for_test(6001);
        s.process_spell_ticks().await;
        assert!(tics(&s).unwrap() <= 3);
        assert_eq!(lines(&mut s, id), vec![INVIS_BEGIN_BREAK]);
        // a bard's song neither gives way nor warns
        s.fade_buffs_with_effect(id, SE_INVISIBILITY);
        let mut song = spell(INVIS, SE_INVISIBILITY, 1);
        song.formula.classes[7] = 10;
        assert!(crate::bard::is_bard_song(&song));
        cast(&mut s, id, id, &song).await;
        lines(&mut s, id);
        if let Some(before) = tics(&s) {
            crate::timer::set_for_test(12_002);
            s.process_spell_ticks().await;
            assert!(tics(&s).is_none_or(|t| t >= before - 1));
            assert!(lines(&mut s, id).is_empty());
        }
    }

    #[tokio::test]
    async fn a_second_invisibility_is_refused_when_the_rule_says_so() {
        let (mut s, id) = world();
        let other = client(&mut s, b"Other");
        let invis = spell(INVIS, SE_INVISIBILITY, 1);
        cast(&mut s, id, id, &invis).await;
        lines(&mut s, id);
        // allowed by default
        cast(&mut s, other, id, &invis).await;
        assert!(!lines(&mut s, id).contains(&ALREADY_INVIS));
        s.rules.set("Spells:AllowDoubleInvis", "false");
        cast(&mut s, other, id, &invis).await;
        assert_eq!(lines(&mut s, id), vec![ALREADY_INVIS]);
        // another kind is not a second one
        cast(&mut s, other, id, &spell(IVU, SE_INVIS_VS_UNDEAD, 1)).await;
        assert!(has_buff(&s, id, IVU));
    }

    #[tokio::test]
    async fn a_charmed_pet_leaves_an_unseen_owner() {
        let (mut s, id) = world();
        let pet = hostile(&mut s, 1, 0, [5.0, 5.0, 0.0, 0.0]);
        let mut charm = spell(CHARM, crate::charm::SE_CHARM, 1);
        charm.formula.detrimental = true;
        cast(&mut s, id, pet, &charm).await;
        assert_eq!(s.pet_of(id), Some(pet));
        cast(&mut s, id, id, &spell(INVIS, SE_INVISIBILITY, 1)).await;
        assert_eq!(s.pet_of(id), None);
        assert!(!s.is_charmed(pet));
    }

    #[tokio::test]
    async fn a_consider_tells_when_the_other_sees_through_it() {
        let (mut s, id) = world();
        let blind = hostile(&mut s, 1, 0, [5.0, 5.0, 0.0, 0.0]);
        let sees = hostile(&mut s, 1, 1, [5.0, -5.0, 0.0, 0.0]);
        let consider = |s: &mut Server, target: u16| {
            let mut r: eq_rof2::structs::emu::Consider_Struct = eq_rof2::pod::zeroed();
            r.playerid = u32::from(id);
            r.targetid = u32::from(target);
            s.handle_consider(id, &eq_rof2::pod::to_vec(&r));
            lines(s, id)
        };
        assert!(
            !consider(&mut s, sees).contains(&5746),
            "nothing to see through"
        );
        cast(&mut s, id, id, &spell(INVIS, SE_INVISIBILITY, 1)).await;
        lines(&mut s, id);
        assert!(!consider(&mut s, blind).contains(&5746));
        assert!(consider(&mut s, sees).contains(&5746));
    }
}
