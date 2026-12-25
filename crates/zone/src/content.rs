//! WorldContentService (common/content/world_content_service.cpp) and ContentFilterCriteria
//! (common/repositories/criteria/content_filter_criteria.h): the expansion and content flags that
//! filter content rows, and the static global instances used for zone routing.

use eq_db_repos::tables::content_flags::ContentFlags;
use eq_db_repos::tables::instance_list::InstanceList;
use eq_db_repos::tables::zone::Zone as ZoneRow;

use crate::db::{Db, ok};
use crate::log;
use crate::rules::Rules;

pub const EXPANSION_ALL: i32 = -1;
pub const EXPANSION_FILTER_MAX: i32 = 99;
/// Expansion::ExpansionNumber::MaxId (Classic = 0 .. TormentOfVelious = 26)
const EXPANSION_MAX_ID: i32 = 27;

#[derive(Clone)]
pub struct WorldContent {
    pub current_expansion: i32,
    pub content_flags: Vec<ContentFlags>,
    pub static_instances: Vec<InstanceList>,
}

impl Default for WorldContent {
    /// The constructor: SetCurrentExpansion(EXPANSION_ALL).
    fn default() -> Self {
        WorldContent {
            current_expansion: EXPANSION_ALL,
            content_flags: vec![],
            static_instances: vec![],
        }
    }
}

impl WorldContent {
    /// SetExpansionContext (after its RuleManager reload of "default").
    pub fn set_expansion_context(&mut self, rules: &Rules) {
        let e = rules.i("Expansion:CurrentExpansion");
        if (0..=EXPANSION_MAX_ID).contains(&e) {
            self.current_expansion = e;
        }
        log!(Info, "Current expansion is [{}]", self.current_expansion);
    }

    /// ReloadContentFlags (+ LoadStaticGlobalZoneInstances; the caller reloads the ZoneStore).
    /// False: the read failed, and the running flags stay.
    pub async fn reload_content_flags(&mut self, db: &Db) -> bool {
        let r = async {
            let mut c = db.conn().await?;
            let f = db.repo::<ContentFlags>().all(&mut c).await?;
            let i = db
                .repo::<InstanceList>()
                .get_where(&mut c, "never_expires = 1 AND is_global = 1")
                .await?;
            Ok((f, i))
        }
        .await;
        // a failed read keeps the flags that are running
        let Some((flags, inst)) = ok(r.map(Some), "ReloadContentFlags") else {
            return false;
        };
        for f in &flags {
            log!(
                Info,
                "Loaded content flag [{}] [{}]",
                f.flag_name,
                if f.enabled != 0 {
                    "enabled"
                } else {
                    "disabled"
                }
            );
        }
        self.content_flags = flags;
        log!(Info, "Loaded [{}] zone_instances", inst.len());
        self.static_instances = inst;
        true
    }

    /// WorldContentService::SetContentFlag: the flag's row is updated (or inserted), then the flags reload
    pub async fn set_content_flag(&mut self, db: &Db, name: &str, enabled: bool) {
        let r = async {
            let mut c = db.conn().await?;
            let repo = db.repo::<ContentFlags>();
            let rows = repo
                .get_where(
                    &mut c,
                    &format!("flag_name = '{}'", eq_db_repos::escape(name)),
                )
                .await?;
            let mut f = rows.first().cloned().unwrap_or_default();
            f.enabled = i8::from(enabled);
            f.flag_name = name.to_string();
            if rows.is_empty() {
                repo.insert_one(&mut c, f).await?;
            } else {
                repo.update_one(&mut c, &f).await?;
            }
            Ok(())
        }
        .await;
        ok(r, "SetContentFlag");
        self.reload_content_flags(db).await;
    }

    /// WorldContentService::IsContentFlagEnabled: the flag is present and `enabled == 1`
    pub fn is_content_flag_enabled(&self, name: &str) -> bool {
        self.content_flags
            .iter()
            .any(|f| f.flag_name == name && f.enabled == 1)
    }

    /// WorldContentService::IsContentFlagDisabled: the flag is present and `enabled == 0`
    pub fn is_content_flag_disabled(&self, name: &str) -> bool {
        self.content_flags
            .iter()
            .any(|f| f.flag_name == name && f.enabled == 0)
    }

    pub fn flags_enabled(&self) -> Vec<&str> {
        self.content_flags
            .iter()
            .filter(|f| f.enabled != 0)
            .map(|f| f.flag_name.as_str())
            .collect()
    }

    pub fn flags_disabled(&self) -> Vec<&str> {
        self.content_flags
            .iter()
            .filter(|f| f.enabled == 0)
            .map(|f| f.flag_name.as_str())
            .collect()
    }

    /// ContentFilterCriteria::apply(""): the SQL appended to content queries. Flag names are
    /// pasted as the C++ does (they come from the content_flags table).
    pub fn filter_criteria(&self) -> String {
        self.filter_criteria_for("")
    }

    /// ContentFilterCriteria::apply(table_prefix): the columns as `<prefix>.column`.
    pub fn filter_criteria_for(&self, table_prefix: &str) -> String {
        let p = if table_prefix.is_empty() {
            String::new()
        } else {
            format!("{table_prefix}.")
        };
        let mut e = self.current_expansion;
        if e == EXPANSION_ALL {
            e = EXPANSION_FILTER_MAX;
        }
        let mut c = format!(" AND ({p}min_expansion <= {e} OR {p}min_expansion = -1)");
        c += &format!(" AND ({p}max_expansion >= {e} OR {p}max_expansion = -1)");
        let en = self.flags_enabled();
        let dis = self.flags_disabled();
        let fe = if en.is_empty() {
            String::new()
        } else {
            format!(
                " OR CONCAT(',', {p}content_flags, ',') REGEXP ',({}),' ",
                en.join("|")
            )
        };
        let fd = if dis.is_empty() {
            String::new()
        } else {
            format!(
                " OR CONCAT(',', {p}content_flags_disabled, ',') REGEXP ',({}),' ",
                dis.join("|")
            )
        };
        c += &format!(" AND (({p}content_flags IS NULL OR {p}content_flags = ''){fe}) ");
        c += &format!(
            " AND (({p}content_flags_disabled IS NULL OR {p}content_flags_disabled = ''){fd}) "
        );
        c
    }

    fn expansion_ok(&self, min: i8, max: i8) -> bool {
        let (cur, min, max) = (self.current_expansion, min as i32, max as i32);
        if min > EXPANSION_ALL && cur < min && cur != -1 {
            return false;
        }
        !(max > EXPANSION_ALL && cur > max && cur != -1)
    }

    /// DoesPassContentFiltering for a zone row.
    pub fn does_zone_pass(&self, z: &ZoneRow) -> bool {
        self.does_pass(
            z.min_expansion,
            z.max_expansion,
            &z.content_flags,
            &z.content_flags_disabled,
        )
    }

    /// WorldContentService::DoesPassContentFiltering(ContentFlags)
    pub fn does_pass(&self, min: i8, max: i8, flags: &str, flags_disabled: &str) -> bool {
        if !self.expansion_ok(min, max) {
            return false;
        }
        let en = self.flags_enabled();
        let dis = self.flags_disabled();
        split(flags).iter().all(|f| en.contains(f))
            && split(flags_disabled).iter().all(|f| dis.contains(f))
    }

    /// HandleZoneRoutingMiddleware (FindZone): the static global instance of the content-passing
    /// version of the zone, else the instance id unchanged.
    pub fn route_instance(&self, zones: &[ZoneRow], zone_id: u32, instance_id: u32) -> u32 {
        for z in zones {
            for i in &self.static_instances {
                if z.zoneidnumber as u32 == zone_id
                    && self.does_zone_pass(z)
                    && i.zone == zone_id
                    && i.version as i32 == z.version as i32
                {
                    if instance_id > 0 && i.id as u32 != instance_id {
                        continue;
                    }
                    log!(
                        Info,
                        "Routed player to public static instance [{}] of zone [{}] ({}) version [{}]",
                        i.id,
                        z.short_name,
                        z.zoneidnumber,
                        z.version
                    );
                    return i.id as u32;
                }
            }
        }
        instance_id
    }
}

/// Strings::Split(s, ',') without empty pieces.
fn split(s: &str) -> Vec<&str> {
    s.split(',').filter(|x| !x.is_empty()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn filter_criteria_text_matches_the_cpp() {
        let mut w = WorldContent {
            current_expansion: EXPANSION_ALL,
            ..Default::default()
        };
        assert_eq!(
            w.filter_criteria(),
            " AND (min_expansion <= 99 OR min_expansion = -1) AND (max_expansion >= 99 OR max_expansion = -1) AND ((content_flags IS NULL OR content_flags = ''))  AND ((content_flags_disabled IS NULL OR content_flags_disabled = '')) "
        );
        w.current_expansion = 3;
        w.content_flags = vec![
            ContentFlags {
                flag_name: "a".into(),
                enabled: 1,
                ..Default::default()
            },
            ContentFlags {
                flag_name: "b".into(),
                enabled: 1,
                ..Default::default()
            },
            ContentFlags {
                flag_name: "c".into(),
                enabled: 0,
                ..Default::default()
            },
        ];
        assert_eq!(
            w.filter_criteria(),
            " AND (min_expansion <= 3 OR min_expansion = -1) AND (max_expansion >= 3 OR max_expansion = -1) AND ((content_flags IS NULL OR content_flags = '') OR CONCAT(',', content_flags, ',') REGEXP ',(a|b),' )  AND ((content_flags_disabled IS NULL OR content_flags_disabled = '') OR CONCAT(',', content_flags_disabled, ',') REGEXP ',(c),' ) "
        );
        let z = ZoneRow {
            min_expansion: 4,
            ..Default::default()
        };
        assert!(!w.does_zone_pass(&z));
        let z = ZoneRow {
            min_expansion: -1,
            content_flags: "a,b".into(),
            ..Default::default()
        };
        assert!(w.does_zone_pass(&z));
        // IsContentFlagEnabled wants `enabled == 1`, the enabled list takes any non-zero value
        w.content_flags[1].enabled = 2;
        assert!(w.is_content_flag_enabled("a") && !w.is_content_flag_enabled("b"));
        assert!(w.flags_enabled().contains(&"b"));
        assert!(w.is_content_flag_disabled("c") && !w.is_content_flag_disabled("a"));
    }
}

#[cfg(test)]
mod set_flag_tests {
    /// WorldContentService::SetContentFlag: a new flag is inserted, an existing one updated, and the
    /// zone's flags follow. Before, eq.set_content_flag did not exist.
    #[tokio::test]
    async fn set_content_flag_inserts_updates_and_reloads() {
        use crate::itest::*;
        let tables = [("content_flags", ""), ("instance_list", "")];
        with_scratch(&tables, |db| async move {
            let mut c = super::WorldContent::default();
            c.set_content_flag(&db, "zz_flag", true).await;
            assert!(c.is_content_flag_enabled("zz_flag"));
            c.set_content_flag(&db, "zz_flag", false).await;
            assert!(!c.is_content_flag_enabled("zz_flag"));
            assert_eq!(c.content_flags.len(), 1);
        })
        .await;
    }
}
