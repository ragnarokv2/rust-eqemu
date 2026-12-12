//! The vanilla path, one plugin and several plugins, on the real chains. No database: the zone
//! `Server` has a dead one (`rust-zone`'s `test-support`).

use std::sync::{Arc, Mutex};

use eq_plugin::npc::NpcHooks;
use eq_plugin::world::WorldHooks;
use eq_plugin::zone::{Fut, Server, ZoneHooks};
use eq_plugin::{ApiVersion, Error, Plugin, PluginSet, RuleDef, RuleKind};
use rust_zone::config::Config;
use rust_zone::db::Db;
use rust_zone::rules::Rules;

type Log = Arc<Mutex<Vec<&'static str>>>;

fn server() -> Server {
    let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
    Server::new(Config::default(), Db::none(), tx)
}

/// A zone hook that answers what it is told and logs its calls.
struct Rec {
    name: &'static str,
    log: Log,
    handles: bool,
    camp: Option<u32>,
    bonus: u32,
    leave: bool,
    version_add: i32,
}

fn rec(name: &'static str, log: &Log) -> Rec {
    Rec {
        name,
        log: log.clone(),
        handles: false,
        camp: None,
        bonus: 0,
        leave: true,
        version_add: 0,
    }
}

impl ZoneHooks for Rec {
    fn client_packet<'a>(
        &'a self,
        _z: &'a mut Server,
        _client: u16,
        _op: eq_plugin::zone::EmuOp,
        _d: &'a [u8],
    ) -> Fut<'a, bool> {
        Box::pin(async move {
            self.log.lock().unwrap().push(self.name);
            self.handles
        })
    }
    fn complete_connect<'a>(&'a self, _z: &'a mut Server, _client: u16) -> Fut<'a, ()> {
        Box::pin(async move { self.log.lock().unwrap().push(self.name) })
    }
    fn camp_delay_ms(&self, _z: &Server, _client: u16) -> Option<u32> {
        self.camp
    }
    fn exp_bonus_percent(&self, _z: &Server, _client: u16) -> u32 {
        self.bonus
    }
    fn leave_group_on_disconnect(&self) -> bool {
        self.leave
    }
    fn zone_version(&self, _r: &Rules, _zone: u32, version: i32) -> i32 {
        // chained: a plugin adds to what the one before it made, then doubles when it is `b`
        let v = version + self.version_add;
        if self.name == "b" { v * 2 } else { v }
    }
}

macro_rules! plugin {
    ($ty:ident, $name:literal) => {
        struct $ty(Arc<dyn ZoneHooks>);
        impl Plugin for $ty {
            const NAME: &'static str = $name;
            const VERSION: &'static str = "0";
            const REQUIRES: ApiVersion = ApiVersion { major: 1, minor: 0 };
            fn zone(&self) -> Option<Arc<dyn ZoneHooks>> {
                Some(self.0.clone())
            }
        }
    };
}
plugin!(A, "a");
plugin!(B, "b");

fn thin<T: ?Sized>(a: &Arc<T>) -> *const () {
    Arc::as_ptr(a) as *const ()
}

#[test]
fn no_plugin_is_vanilla() {
    let set = PluginSet::new();
    let z = set.zone_hooks().unwrap();
    let v = rust_zone::Hooks::vanilla();
    assert_eq!(z.rules.as_ptr(), v.rules.as_ptr());
    let s = server();
    assert_eq!(z.zone.camp_delay_ms(&s, 1), None);
    assert_eq!(z.zone.class_mask(1, 3), 1 << 3);
    assert!(z.zone.leave_group_on_disconnect());
    assert_eq!(z.zone.zone_version(&Rules::default(), 2, 7), 7);
    assert_eq!(z.zone.exp_bonus_percent(&s, 1), 0);
    assert!(z.zone.extra_skills().is_empty());
    assert_eq!(z.npc.content_version(&Rules::default(), 4), 4);
    let w = set.world_hooks().unwrap();
    assert!(w.world.name_char_ok(b'a') && !w.world.name_char_ok(b'1'));
    assert!(w.world.ip_over_limit(3, 2, false) && !w.world.ip_over_limit(2, 2, false));
    assert!(w.world.enter_world_ip_check(9));
    assert_eq!(
        w.rules.as_ptr(),
        rust_world::Hooks::vanilla().rules.as_ptr()
    );
    assert!(PluginSet::new().install_items().is_ok());
}

#[test]
fn one_plugin_is_used_as_it_is() {
    let log = Log::default();
    let mine: Arc<dyn ZoneHooks> = Arc::new(rec("a", &log));
    let set = PluginSet::new().add(A(mine.clone()));
    assert_eq!(thin(&set.zone_hooks().unwrap().zone), thin(&mine));
    let info = set.plugins();
    assert_eq!(info[0].layers, ["zone"]);
    assert_eq!(info[0].to_string(), "a 0 (interface 1.0): zone");
}

#[tokio::test(flavor = "current_thread")]
async fn notify_runs_all_in_order_and_handled_stops_at_the_first_yes() {
    let log = Log::default();
    let mut a = rec("a", &log);
    let mut b = rec("b", &log);
    let set = PluginSet::new()
        .add(A(Arc::new(rec("a", &log))))
        .add(B(Arc::new(rec("b", &log))));
    let z = set.zone_hooks().unwrap().zone;
    let mut s = server();
    z.complete_connect(&mut s, 1).await;
    assert_eq!(*log.lock().unwrap(), ["a", "b"]);
    log.lock().unwrap().clear();
    assert!(!z.client_packet(&mut s, 1, eq_rof2::ops::OP_Camp, &[]).await);
    assert_eq!(*log.lock().unwrap(), ["a", "b"]);

    // a handles: b never sees the packet
    log.lock().unwrap().clear();
    a.handles = true;
    b.handles = true;
    let z = PluginSet::new()
        .add(A(Arc::new(a)))
        .add(B(Arc::new(b)))
        .zone_hooks()
        .unwrap()
        .zone;
    assert!(z.client_packet(&mut s, 1, eq_rof2::ops::OP_Camp, &[]).await);
    assert_eq!(*log.lock().unwrap(), ["a"]);
}

#[test]
fn answers_first_combine_and_chain() {
    let log = Log::default();
    let s = server();
    let mut a = rec("a", &log);
    let mut b = rec("b", &log);
    // first non-vanilla answer, in the order the plugins were added
    b.camp = Some(500);
    a.camp = None;
    a.leave = false; // false wins
    a.bonus = 10;
    b.bonus = 25; // sums
    a.version_add = 1;
    let z = PluginSet::new()
        .add(A(Arc::new(a)))
        .add(B(Arc::new(b)))
        .zone_hooks()
        .unwrap()
        .zone;
    assert_eq!(z.camp_delay_ms(&s, 1), Some(500));
    assert!(!z.leave_group_on_disconnect());
    assert_eq!(z.exp_bonus_percent(&s, 1), 35);
    // chain: a adds 1, then b doubles: (5 + 1) * 2
    assert_eq!(z.zone_version(&Rules::default(), 2, 5), 12);

    // the order decides when both answer
    let (mut a, mut b) = (rec("a", &log), rec("b", &log));
    a.camp = Some(1);
    b.camp = Some(2);
    let z = PluginSet::new()
        .add(B(Arc::new(b)))
        .add(A(Arc::new(a)))
        .zone_hooks()
        .unwrap()
        .zone;
    assert_eq!(z.camp_delay_ms(&s, 1), Some(2));
}

struct Names;
impl WorldHooks for Names {
    fn name_char_ok(&self, c: u8) -> bool {
        c.is_ascii_digit() || c.is_ascii_alphabetic()
    }
    fn extra_character_tables(&self) -> &'static [(&'static str, &'static str)] {
        &[("t1", "cid")]
    }
}
struct Strict;
impl WorldHooks for Strict {
    fn ip_over_limit(&self, count: i32, limit: i32, _e: bool) -> bool {
        count >= limit
    }
    fn enter_world_ip_check(&self, zone: u32) -> bool {
        zone != 5
    }
    fn extra_character_tables(&self) -> &'static [(&'static str, &'static str)] {
        &[("t2", "cid")]
    }
}
struct W1;
impl Plugin for W1 {
    const NAME: &'static str = "names";
    const VERSION: &'static str = "0";
    const REQUIRES: ApiVersion = ApiVersion { major: 1, minor: 0 };
    fn world(&self) -> Option<Arc<dyn WorldHooks>> {
        Some(Arc::new(Names))
    }
}
struct W2;
impl Plugin for W2 {
    const NAME: &'static str = "strict";
    const VERSION: &'static str = "0";
    const REQUIRES: ApiVersion = ApiVersion { major: 1, minor: 0 };
    fn world(&self) -> Option<Arc<dyn WorldHooks>> {
        Some(Arc::new(Strict))
    }
}

#[test]
fn world_hooks_compose() {
    let w = PluginSet::new()
        .add(W1)
        .add(W2)
        .world_hooks()
        .unwrap()
        .world;
    assert!(w.name_char_ok(b'7') && w.name_char_ok(b'x') && !w.name_char_ok(b'-'));
    assert!(w.ip_over_limit(2, 2, false) && !w.ip_over_limit(1, 2, false));
    assert!(w.enter_world_ip_check(1) && !w.enter_world_ip_check(5));
    assert_eq!(w.extra_character_tables(), [("t1", "cid"), ("t2", "cid")]);
}

struct N1;
impl NpcHooks for N1 {
    fn content_version(&self, _r: &Rules, v: u16) -> u16 {
        v + 1
    }
    fn loot_item_candidates(&self, _r: &Rules, _id: u32) -> Vec<u32> {
        vec![3, 1]
    }
}
struct N2;
impl NpcHooks for N2 {
    fn content_version(&self, _r: &Rules, v: u16) -> u16 {
        v * 10
    }
    fn loot_item_candidates(&self, _r: &Rules, _id: u32) -> Vec<u32> {
        vec![1, 2]
    }
}
macro_rules! npc_plugin {
    ($ty:ident, $name:literal, $hook:expr) => {
        struct $ty;
        impl Plugin for $ty {
            const NAME: &'static str = $name;
            const VERSION: &'static str = "0";
            const REQUIRES: ApiVersion = ApiVersion { major: 1, minor: 0 };
            fn npc(&self) -> Option<Arc<dyn NpcHooks>> {
                Some(Arc::new($hook))
            }
        }
    };
}
npc_plugin!(P1, "n1", N1);
npc_plugin!(P2, "n2", N2);

#[test]
fn npc_hooks_compose() {
    let n = PluginSet::new().add(P1).add(P2).zone_hooks().unwrap().npc;
    let r = Rules::default();
    assert_eq!(n.content_version(&r, 4), 50);
    assert_eq!(n.loot_item_candidates(&r, 9), [1, 2, 3]);
}

struct Rules1(&'static [RuleDef]);
impl Plugin for Rules1 {
    const NAME: &'static str = "rules1";
    const VERSION: &'static str = "0";
    const REQUIRES: ApiVersion = ApiVersion { major: 1, minor: 0 };
    fn rules(&self) -> &'static [RuleDef] {
        self.0
    }
}
struct Rules2(&'static [RuleDef]);
impl Plugin for Rules2 {
    const NAME: &'static str = "rules2";
    const VERSION: &'static str = "0";
    const REQUIRES: ApiVersion = ApiVersion { major: 1, minor: 0 };
    fn rules(&self) -> &'static [RuleDef] {
        self.0
    }
}

const NEW_RULE: RuleDef = RuleDef {
    name: "Plugintest:Number",
    kind: RuleKind::Int,
    default: "7",
};

#[test]
fn rules_are_added_and_clashes_fail() {
    let one = PluginSet::new().add(Rules1(&[NEW_RULE]));
    let z = one.zone_hooks().unwrap();
    assert_eq!(z.rules.len(), rust_zone::Hooks::vanilla().rules.len() + 1);
    assert_eq!(z.rules.last().unwrap().0, "Plugintest:Number");
    assert_eq!(
        one.world_hooks().unwrap().rules.len(),
        rust_world::Hooks::vanilla().rules.len() + 1
    );
    // the same name from two plugins
    let two = PluginSet::new()
        .add(Rules1(&[NEW_RULE]))
        .add(Rules2(&[NEW_RULE]));
    assert_eq!(
        two.zone_hooks().err(),
        Some(Error::RuleTwice("Plugintest:Number", "rules2"))
    );
    // a vanilla name
    let vanilla = rust_zone::Hooks::vanilla().rules[0].0;
    let clash: &'static [RuleDef] = Box::leak(Box::new([RuleDef {
        name: vanilla,
        ..NEW_RULE
    }]));
    assert!(matches!(
        PluginSet::new().add(Rules1(clash)).zone_hooks().err(),
        Some(Error::RuleTwice(..))
    ));
}

struct SkillHook(u8);
impl ZoneHooks for SkillHook {
    fn extra_skills(&self) -> &'static [(u8, &'static str)] {
        match self.0 {
            1 => &[(200, "One")],
            2 => &[(201, "Two")],
            _ => &[(200, "Again")],
        }
    }
}
macro_rules! skill_plugin {
    ($ty:ident, $name:literal, $n:literal) => {
        struct $ty;
        impl Plugin for $ty {
            const NAME: &'static str = $name;
            const VERSION: &'static str = "0";
            const REQUIRES: ApiVersion = ApiVersion { major: 1, minor: 0 };
            fn zone(&self) -> Option<Arc<dyn ZoneHooks>> {
                Some(Arc::new(SkillHook($n)))
            }
        }
    };
}
skill_plugin!(S1, "s1", 1);
skill_plugin!(S2, "s2", 2);
skill_plugin!(S3, "s3", 3);

#[test]
fn skills_are_combined_and_an_id_twice_fails() {
    let z = PluginSet::new().add(S1).add(S2).zone_hooks().unwrap().zone;
    assert_eq!(z.extra_skills(), [(200, "One"), (201, "Two")]);
    assert_eq!(
        PluginSet::new().add(S1).add(S3).zone_hooks().err(),
        Some(Error::SkillTwice(200))
    );
}

#[test]
fn the_same_plugin_twice_fails() {
    let log = Log::default();
    let set = PluginSet::new()
        .add(A(Arc::new(rec("a", &log))))
        .add(A(Arc::new(rec("a", &log))));
    assert_eq!(set.zone_hooks().err(), Some(Error::DuplicatePlugin("a")));
    assert!(set.world_hooks().is_err() && set.install_items().is_err());
}

struct Items1;
impl eq_plugin::items::ItemHooks for Items1 {}
struct ItemsPlugin;
impl Plugin for ItemsPlugin {
    const NAME: &'static str = "items";
    const VERSION: &'static str = "0";
    const REQUIRES: ApiVersion = ApiVersion { major: 1, minor: 0 };
    fn items(&self) -> Option<Arc<dyn eq_plugin::items::ItemHooks>> {
        Some(Arc::new(Items1))
    }
}

/// the process-wide item hooks: the first install wins (the only test of this binary that installs)
#[test]
fn item_hooks_install_once() {
    assert_eq!(PluginSet::new().add(ItemsPlugin).install_items(), Ok(()));
    assert_eq!(
        PluginSet::new().add(ItemsPlugin).install_items(),
        Err(Error::ItemHooksTaken)
    );
}
