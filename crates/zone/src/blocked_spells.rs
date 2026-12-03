//! The blocked spells of a zone (`blocked_spells`: no gate, no teleport, no levitate areas) and the zone
//! restrictions of a cast: `Zone::LoadZoneBlockedSpells`, `Zone::IsSpellBlocked`,
//! `Zone::GetSpellBlockedMessage`, `ZoneDatabase::LoadBlockedSpells` and `Mob::DoCastingChecksZoneRestrictions`
//! (blocked spells, levitation, detrimental spells in a no-combat zone, day and night only spells,
//! outdoor only spells; only a client is checked, an NPC bypasses all of them).
//!
//! Kept C++ behaviour: `LoadZoneBlockedSpells` loads only while nothing is loaded (a reload of a zone
//! that has rows does nothing); `EQTime::IsDayTime` is `hour >= 5 || hour < 19`, true at every hour, so a
//! night-only spell is refused in the day and a day-only spell is never refused; a blocked row with
//! another type than 1 (zone wide) or 2 (region) never blocks and has no message.
use crate::{Server, log};
use eq_db_repos::tables::blocked_spells::BlockedSpells as BlockedRow;
use eq_map::Vec3;
use eq_map::position::is_within_axis_aligned_box;

/// ZoneBlockedSpellTypes
const ZONE_WIDE: i8 = 1;
const REGION: i8 = 2;
/// SpellTimeRestrictions (Day is 1)
const NIGHT: i32 = 2;
/// SE_Levitate
const SE_LEVITATE: i32 = 57;
/// Chat::Red
const RED: u32 = 13;
/// string ids: CAST_NIGHTTIME (CAST_DAYTIME 208 is never needed), CAST_OUTDOORS
const CAST_NIGHTTIME: u32 = 209;
const CAST_OUTDOORS: u32 = 234;

/// ZoneSpellsBlocked
#[derive(Clone, Debug, PartialEq)]
pub struct BlockedSpell {
    pub spellid: u32,
    pub kind: i8,
    pub location: [f32; 3],
    pub difference: [f32; 3],
    pub message: String,
}

impl BlockedSpell {
    fn from_row(e: &BlockedRow) -> BlockedSpell {
        BlockedSpell {
            spellid: e.spellid,
            kind: e.r#type,
            location: [e.x, e.y, e.z],
            difference: [e.x_diff, e.y_diff, e.z_diff],
            // strn0cpy into message[256]
            message: e.message.chars().take(255).collect(),
        }
    }

    /// The block of one row for a spell at a place (the shared switch of IsSpellBlocked and
    /// GetSpellBlockedMessage; 0 matches every spell).
    fn applies(&self, spell_id: u32, at: [f32; 3]) -> bool {
        if self.spellid != 0 && self.spellid != spell_id {
            return false;
        }
        match self.kind {
            ZONE_WIDE => true,
            REGION => {
                let v = |a: [f32; 3]| Vec3::new(a[0], a[1], a[2]);
                let (l, d) = (self.location, self.difference);
                let lo = [l[0] - d[0], l[1] - d[1], l[2] - d[2]];
                let hi = [l[0] + d[0], l[1] + d[1], l[2] + d[2]];
                is_within_axis_aligned_box(&v(at), &v(lo), &v(hi))
            }
            _ => false,
        }
    }
}

/// `Zone::IsSpellBlocked`
pub fn is_spell_blocked(rows: &[BlockedSpell], spell_id: u32, at: [f32; 3]) -> bool {
    if rows.is_empty() {
        return false;
    }
    let exception = rows.iter().any(|b| b.spellid == spell_id);
    let block_all = rows.iter().any(|b| b.spellid == 0);
    // all spells blocked and this one an exception: not blocked
    if block_all && exception {
        return false;
    }
    rows.iter().any(|b| b.applies(spell_id, at))
}

/// `Zone::GetSpellBlockedMessage` (None: the C++ text "Error: Message String Not Found")
pub fn spell_blocked_message(rows: &[BlockedSpell], spell_id: u32, at: [f32; 3]) -> Option<&str> {
    rows.iter()
        .find(|b| b.applies(spell_id, at))
        .map(|b| b.message.as_str())
}

impl Server {
    /// Zone::LoadZoneBlockedSpells (boxed: see `Server::swap_world_container`).
    #[inline(never)]
    pub fn load_zone_blocked_spells(
        &mut self,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = ()> + Send + '_>> {
        Box::pin(self.load_zone_blocked_spells_body())
    }

    /// Zone::LoadZoneBlockedSpells (ZoneDatabase::GetBlockedSpellsCount + LoadBlockedSpells): only while none
    /// are loaded.
    pub async fn load_zone_blocked_spells_body(&mut self) {
        let Some(z) = self.zone.as_ref() else { return };
        if !z.blocked_spells.is_empty() {
            return;
        }
        let zone_id = z.zone_id;
        let w = format!(
            "zoneid = {zone_id} {} ORDER BY id ASC",
            self.content.filter_criteria()
        );
        let db = self.db.clone();
        let rows: Vec<BlockedRow> = crate::db::ok(
            async {
                let mut c = db.conn().await?;
                db.repo::<BlockedRow>().get_where(&mut c, &w).await
            }
            .await,
            "LoadBlockedSpells",
        );
        let name = self
            .store
            .zone_name(zone_id)
            .unwrap_or_default()
            .to_string();
        if let Some(z) = self.zone.as_mut() {
            z.blocked_spells = rows.iter().map(BlockedSpell::from_row).collect();
            log!(
                Info,
                "Loaded [{}] blocked spells(s) for {name} ({zone_id}).",
                z.blocked_spells.len()
            );
        }
    }

    /// `Mob::DoCastingChecksZoneRestrictions` for a client's cast: `true` when the cast is stopped (the
    /// client is told why). A GM is told which restriction it bypassed and goes on. (Kept small: the cast
    /// flow runs on stacks of 1 MB in the tests; the reporting is its own function.)
    pub(crate) fn zone_restrictions_fail(
        &mut self,
        id: u16,
        entry: &crate::spell_data::SpellData,
    ) -> bool {
        match self.zone_restriction_hit(id, entry) {
            None => false,
            Some(hit) => self.zone_restriction_report(id, entry, hit),
        }
    }

    /// The first restriction of the list that applies to a client's cast (a GM's too; an NPC is not checked).
    #[inline(never)]
    fn zone_restriction_hit(&self, id: u16, entry: &crate::spell_data::SpellData) -> Option<Hit> {
        let c = self.entity.clients.get(&id)?;
        let z = self.zone.as_ref()?;
        let at = [c.position[0], c.position[1], c.position[2]];
        if is_spell_blocked(&z.blocked_spells, u32::from(entry.id), at) {
            return Some(Hit::Blocked);
        }
        if !z.can_levitate
            && self.rules.f().is_valid_spell(entry.id, &entry.formula)
            && entry.formula.effect_id.contains(&SE_LEVITATE)
        {
            return Some(Hit::Levitate);
        }
        if !entry.is_beneficial() && !z.can_combat {
            return Some(Hit::Combat);
        }
        let tod = || {
            z.zone_time
                .get_current_eq_time_of_day(crate::unix_now())
                .map_or(0, |t| u32::from(t.hour))
        };
        // a day only spell (time_of_day 1) is never refused: EQTime::IsDayTime is `hour >= 5 || hour < 19`,
        // true at every hour (kept)
        if entry.extra.ints.time_of_day == NIGHT && (5..19).contains(&tod()) {
            return Some(Hit::Night);
        }
        if entry.extra.ints.zone_type == 1 && !z.can_castoutdoor {
            return Some(Hit::Outdoor);
        }
        None
    }

    /// Tells the client which restriction stopped the cast (or, for a GM, which one it bypassed);
    /// `true` when the cast is stopped.
    #[inline(never)]
    fn zone_restriction_report(
        &mut self,
        id: u16,
        entry: &crate::spell_data::SpellData,
        hit: Hit,
    ) -> bool {
        let spell_id = u32::from(entry.id);
        let (what, text, string_id) = match hit {
            Hit::Blocked => {
                let at = self
                    .entity
                    .clients
                    .get(&id)
                    .map_or([0.0; 3], |c| [c.position[0], c.position[1], c.position[2]]);
                let rows = self
                    .zone
                    .as_ref()
                    .map(|z| z.blocked_spells.as_slice())
                    .unwrap_or_default();
                let msg = spell_blocked_message(rows, spell_id, at)
                    .unwrap_or("Error: Message String Not Found")
                    .to_string();
                ("zone blocked spells", Some(msg), 0)
            }
            Hit::Levitate => (
                "zone levitation restrictions",
                Some("You have entered an area where levitation effects do not function.".into()),
                0,
            ),
            Hit::Combat => (
                "no combat zone restrictions",
                Some("You cannot cast detrimental spells here.".into()),
                0,
            ),
            Hit::Night => ("spell nighttime restrictions", None, CAST_NIGHTTIME),
            Hit::Outdoor => ("zone outdoor restrictions", None, CAST_OUTDOORS),
        };
        let Some(c) = self.entity.clients.get_mut(&id) else {
            return false;
        };
        if c.pp.gm != 0 {
            c.message(
                0,
                &format!(
                    "Your GM flag allows you to bypass {what} and cast {} (#castspell {spell_id}).",
                    entry.name
                ),
            );
            return false;
        }
        match text {
            Some(t) => c.message(RED, &t),
            None => c.message_string(RED, string_id),
        }
        true
    }
}

/// The restriction of `DoCastingChecksZoneRestrictions` that applies.
enum Hit {
    Blocked,
    Levitate,
    Combat,
    Night,
    Outdoor,
}
