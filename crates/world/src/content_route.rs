//! `WorldContentService::FindZone` (common/content/world_content_service.cpp): the static global
//! instance (`instance_list` rows with `is_global = 1` and `never_expires = 1`) of the version of a
//! zone that passes the server's expansion and content flags. `Client::EnterWorld` asks it and logs
//! a remap; upstream then overwrites the local instance id with the character's own, so the answer
//! changes nothing (kept). The zone crate has the same lookup (`content.rs`) for zoning.

use crate::world::World;
use eq_db_repos::tables::instance_list::InstanceList;
use eq_db_repos::tables::zone::Zone;

fn split(s: &str) -> Vec<&str> {
    s.split(',').filter(|x| !x.is_empty()).collect()
}

/// `DoesPassContentFiltering` for a zone row: `expansion` is `Expansion:CurrentExpansion`,
/// `flags` the `content_flags` table as (name, enabled).
pub fn zone_passes(z: &Zone, expansion: i32, flags: &[(String, bool)]) -> bool {
    let (min, max) = (i32::from(z.min_expansion), i32::from(z.max_expansion));
    if min > -1 && expansion < min && expansion != -1 {
        return false;
    }
    if max > -1 && expansion > max && expansion != -1 {
        return false;
    }
    let has = |name: &str, on: bool| flags.iter().any(|f| f.0 == name && f.1 == on);
    split(&z.content_flags).iter().all(|f| has(f, true))
        && split(&z.content_flags_disabled)
            .iter()
            .all(|f| has(f, false))
}

/// `FindZone` over the given rows: the first static instance of a passing version of `zone_id`
/// (and of `instance_id` when it is not 0), with the zone row that matched.
pub fn find_zone<'a>(
    zones: &'a [Zone],
    instances: &'a [InstanceList],
    zone_id: u32,
    instance_id: u32,
    expansion: i32,
    flags: &[(String, bool)],
) -> Option<(&'a InstanceList, &'a Zone)> {
    for z in zones {
        for i in instances {
            if z.zoneidnumber as u32 == zone_id
                && zone_passes(z, expansion, flags)
                && i.zone == zone_id
                && i.version == z.version
            {
                if instance_id > 0 && i.id as u32 != instance_id {
                    continue;
                }
                return Some((i, z));
            }
        }
    }
    None
}

impl World {
    /// The part of `Client::EnterWorld` that calls `FindZone`: logs the remap.
    pub async fn log_static_instance_remap(&self, char_name: &str, zone_id: u32, instance_id: u32) {
        let Some(mut c) = self.db.conn().await else {
            return;
        };
        let zones = self
            .db
            .repo::<Zone>()
            .get_where(&mut c, &format!("`zoneidnumber` = {zone_id}"))
            .await
            .unwrap_or_default();
        let instances = self
            .db
            .repo::<InstanceList>()
            .get_where(&mut c, "never_expires = 1 AND is_global = 1")
            .await
            .unwrap_or_default();
        let exp = self.rules.i("Expansion:CurrentExpansion");
        if let Some((i, z)) = find_zone(
            &zones,
            &instances,
            zone_id,
            instance_id,
            exp,
            &self.content_flags,
        ) {
            eq_log::info!(
                "[content] Routed player to public static instance [{}] of zone [{}] ({}) version [{}] long_name [{}] notes [{}]",
                i.id,
                z.short_name,
                z.zoneidnumber,
                z.version,
                z.long_name,
                i.notes
            );
            if i.id as u32 != instance_id {
                eq_log::info!(
                    "[client] Zone [{}] has been remapped to instance_id [{}] from instance_id [{instance_id}] for client [{char_name}]",
                    z.short_name,
                    i.id
                );
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn zone(version: u8, min: i8, max: i8, on: &str, off: &str) -> Zone {
        Zone {
            zoneidnumber: 27,
            version,
            min_expansion: min,
            max_expansion: max,
            content_flags: on.into(),
            content_flags_disabled: off.into(),
            ..Default::default()
        }
    }

    fn inst(id: i32, version: u8) -> InstanceList {
        InstanceList {
            id,
            zone: 27,
            version,
            is_global: 1,
            never_expires: 1,
            ..Default::default()
        }
    }

    #[test]
    fn routes_by_expansion_and_instance() {
        let zones = [zone(0, 0, 8, "", ""), zone(1, 9, 99, "", "")];
        let ins = [inst(5, 0), inst(6, 1)];
        let f = |exp, want| find_zone(&zones, &ins, 27, want, exp, &[]).map(|r| r.0.id);
        assert_eq!(f(3, 0), Some(5));
        assert_eq!(f(12, 0), Some(6));
        // the wanted instance must be the routed one
        assert_eq!(f(3, 6), None);
        assert_eq!(f(3, 5), Some(5));
        // all expansions (-1) passes the first version in table order
        assert_eq!(f(-1, 0), Some(5));
        assert!(find_zone(&zones, &ins, 28, 0, 3, &[]).is_none());
    }

    #[test]
    fn content_flags_gate_a_zone() {
        let z = zone(0, -1, -1, "holiday", "");
        assert!(!zone_passes(&z, 5, &[]));
        assert!(zone_passes(&z, 5, &[("holiday".into(), true)]));
        let z = zone(0, -1, -1, "", "event");
        assert!(!zone_passes(&z, 5, &[]));
        assert!(zone_passes(&z, 5, &[("event".into(), false)]));
    }
}
