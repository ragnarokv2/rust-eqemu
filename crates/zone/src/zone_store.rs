//! ZoneStore (common/zone_store.cpp): every row of the zone table, loaded once at startup.

use eq_db_repos::tables::zone::Zone as ZoneRow;

use crate::db::{Db, ok};
use crate::log;
use crate::rules::Rules;

#[derive(Default, Clone)]
pub struct ZoneStore {
    pub zones: Vec<ZoneRow>,
    /// Z6: a fork's instance version remap (`None` = upstream)
    pub hooks: Option<std::sync::Arc<dyn crate::hooks::ZoneHooks>>,
}

impl ZoneStore {
    /// LoadZones: ZoneRepository::All.
    pub async fn load(db: &Db) -> ZoneStore {
        let r = async {
            let mut c = db.conn().await?;
            db.repo::<ZoneRow>().all(&mut c).await
        }
        .await;
        let zones = ok(r, "ZoneStore::LoadZones");
        log!(Info, "Loaded [{}] zones", zones.len());
        ZoneStore { zones, hooks: None }
    }

    /// GetZoneID: short names are compared lower case; 0 when not found.
    pub fn zone_id(&self, name: &str) -> u32 {
        let n = name.to_lowercase();
        match self.zones.iter().find(|z| z.short_name == n) {
            Some(z) => z.zoneidnumber as u32,
            None => {
                log!(Info, "Failed to get zone_name [{n}]");
                0
            }
        }
    }

    /// GetZoneName(zone_id, false): the first row with that zone id.
    pub fn zone_name(&self, zone_id: u32) -> Option<&str> {
        self.zones
            .iter()
            .find(|z| z.zoneidnumber as u32 == zone_id)
            .map(|z| z.short_name.as_str())
    }

    pub fn zone_long_name(&self, zone_id: u32) -> Option<&str> {
        self.zones
            .iter()
            .find(|z| z.zoneidnumber as u32 == zone_id)
            .map(|z| z.long_name.as_str())
    }

    /// The instance version GetZone and GetZoneWithFallback look up (hook Z6)
    fn remap(&self, rules: &Rules, zone_id: u32, version: i32) -> i32 {
        self.hooks
            .as_ref()
            .map_or(version, |h| h.zone_version(rules, zone_id, version))
    }

    /// GetZone(zone_id, version): exact version only.
    pub fn zone(&self, rules: &Rules, zone_id: u32, version: i32) -> Option<&ZoneRow> {
        let version = self.remap(rules, zone_id, version);
        let z = self
            .zones
            .iter()
            .find(|z| z.zoneidnumber as u32 == zone_id && z.version as i32 == version);
        if z.is_none() {
            log!(
                Info,
                "Failed to get zone by zone_id [{zone_id}] version [{version}]"
            );
        }
        z
    }

    /// GetZoneWithFallback: the version, else version 0.
    pub fn zone_with_fallback(
        &self,
        rules: &Rules,
        zone_id: u32,
        version: i32,
    ) -> Option<&ZoneRow> {
        let version = self.remap(rules, zone_id, version);
        let z = self
            .zones
            .iter()
            .find(|z| z.zoneidnumber as u32 == zone_id && z.version as i32 == version)
            .or_else(|| {
                self.zones
                    .iter()
                    .find(|z| z.zoneidnumber as u32 == zone_id && z.version == 0)
            });
        if z.is_none() {
            log!(
                Info,
                "Failed to get zone by zone_id [{zone_id}] version [{version}]"
            );
        }
        z
    }

    /// GetZoneSafeCoordinates
    pub fn safe_coordinates(&self, rules: &Rules, zone_id: u32, version: i32) -> [f32; 4] {
        self.zone_with_fallback(rules, zone_id, version)
            .map_or([0.0; 4], |z| [z.safe_x, z.safe_y, z.safe_z, z.safe_heading])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(id: i32, version: u8, name: &str) -> ZoneRow {
        ZoneRow {
            zoneidnumber: id,
            version,
            short_name: name.into(),
            safe_x: version as f32,
            ..Default::default()
        }
    }

    #[test]
    fn lookups_and_version_fallback() {
        let s = ZoneStore {
            zones: vec![
                row(1, 0, "qeynos"),
                row(1, 2, "qeynos"),
                row(2, 0, "qeynos2"),
            ],
            hooks: None,
        };
        let r = Rules::default();
        assert_eq!(s.zone_id("QEYNOS2"), 2);
        assert_eq!(s.zone_id("nowhere"), 0);
        assert_eq!(s.zone_name(1), Some("qeynos"));
        assert_eq!(s.zone_with_fallback(&r, 1, 2).map(|z| z.version), Some(2));
        assert_eq!(s.zone_with_fallback(&r, 1, 5).map(|z| z.version), Some(0));
        assert!(s.zone(&r, 1, 5).is_none());
        assert_eq!(s.safe_coordinates(&r, 1, 2)[0], 2.0);
        assert_eq!(s.safe_coordinates(&r, 9, 0), [0.0; 4]);
    }

    #[test]
    fn version_hook_remaps_the_lookup() {
        struct Template;
        impl crate::hooks::ZoneHooks for Template {
            fn zone_version(&self, _: &Rules, _: u32, v: i32) -> i32 {
                if v == 255 { 2 } else { v }
            }
        }
        let s = ZoneStore {
            zones: vec![row(1, 0, "qeynos"), row(1, 2, "qeynos")],
            hooks: Some(std::sync::Arc::new(Template)),
        };
        let r = Rules::default();
        assert_eq!(s.zone(&r, 1, 255).map(|z| z.version), Some(2));
        assert_eq!(s.zone_with_fallback(&r, 1, 0).map(|z| z.version), Some(0));
    }
}
