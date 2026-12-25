//! Lua mods (`LuaMod`, zone/lua_mod.cpp; `LuaParser::LoadScript` of `mods/load_order.txt` in
//! zone/lua_parser.cpp): scripts the server loads at each Lua state start, in the order of
//! `<mods>/load_order.txt`, each in its own environment named after its file. A mod overrides a part of
//! the zone by defining a hook function (`MeleeMitigation`, `GetEXPForLevel`, `CommonDamage`, ...): the
//! hook gets one event table `e` and may return a table with `IgnoreDefault` (`ignore_default` for the
//! newer hooks: skip the zone's own code), `ReturnValue` (`return_value`) and the `hit` / `opts` tables
//! changed. Every mod that defines the hook runs, in load order: a later return value wins, the ignore
//! flags add up, and each sees the hit table the earlier ones left.

use std::path::PathBuf;

use mlua::Value;

use crate::host::EntRef;
use crate::{Inner, QuestEngine};

/// A value of a hook's event table.
#[derive(Clone, Debug, PartialEq)]
pub enum ModVal {
    Num(f64),
    Bool(bool),
    Str(String),
    /// a mob (`Lua_Mob`, a client's `Lua_Client`); a null ref is nil
    Mob(EntRef),
    /// a table of numbers (`hit`, `opts`); what the hooks return for it is read back
    Table(Vec<(String, f64)>),
}

/// What the mods made of one hook call.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ModOut {
    /// `ignoreDefault`: a mod asked to skip the zone's own code
    pub ignore_default: bool,
    /// the last return value a mod gave (a number or a boolean)
    pub ret: Option<ModVal>,
    /// the event's number tables as the mods left them, by name
    pub tables: Vec<(String, Vec<(String, f64)>)>,
    /// a hook of ADR 0006 raised or returned nothing usable
    pub failed: bool,
}

impl ModOut {
    /// A number return value.
    pub fn num(&self) -> Option<f64> {
        match self.ret {
            Some(ModVal::Num(n)) => Some(n),
            _ => None,
        }
    }

    /// A boolean return value.
    pub fn flag(&self) -> Option<bool> {
        match self.ret {
            Some(ModVal::Bool(b)) => Some(b),
            _ => None,
        }
    }

    /// A number of a table the mods returned (None: the table or the key was not there).
    pub fn field(&self, table: &str, key: &str) -> Option<f64> {
        let t = self.tables.iter().find(|(n, _)| n == table)?;
        t.1.iter().find(|(k, _)| k == key).map(|(_, v)| *v)
    }
}

/// The C++ hooks (zone/lua_mod.cpp).
pub(crate) const HOOKS: [&str; 17] = [
    "MeleeMitigation",
    "ApplyDamageTable",
    "AvoidDamage",
    "CheckHitChance",
    "TryCriticalHit",
    "GetRequiredAAExperience",
    "GetEXPForLevel",
    "GetExperienceForKill",
    "CommonOutgoingHitSuccess",
    "CalcSpellEffectValue_formula",
    "UpdatePersonalFaction",
    "RegisterBug",
    "CommonDamage",
    "HealDamage",
    "IsImmuneToSpell",
    "SetAAEXP",
    "SetEXP",
];

/// The hooks of ADR 0006 and the range each one's `return_value` must be in. Unlike the C++ hooks above,
/// their value is checked: a Lua error, a value of another type or one out of range means the zone's own
/// result, logged once until the next reload.
pub(crate) const CHECKED: [(&str, f64, f64); 9] = [
    ("GetRespawnTime", 1.0, 4_000_000.0),
    ("GetMerchantPriceMod", 0.001, 1000.0),
    ("GetTradeskillChance", 0.0, 1e6),
    ("GetSkillUpChance", 0.0, 1e6),
    ("GetDeathExpLoss", 0.0, i32::MAX as f64),
    ("GetMaxHP", 1.0, i32::MAX as f64),
    ("GetMaxMana", 0.0, i32::MAX as f64),
    ("GetHPRegen", 0.0, i32::MAX as f64),
    ("GetManaRegen", 0.0, i32::MAX as f64),
];

fn checked(hook: &str) -> Option<(f64, f64)> {
    let c = CHECKED.iter().find(|c| c.0 == hook)?;
    Some((c.1, c.2))
}

/// The hooks that read `ignore_default` / `return_value` (the others: `IgnoreDefault` / `ReturnValue`).
fn snake_case(hook: &str) -> bool {
    matches!(
        hook,
        "UpdatePersonalFaction"
            | "RegisterBug"
            | "CommonDamage"
            | "HealDamage"
            | "IsImmuneToSpell"
            | "SetEXP"
            | "SetAAEXP"
    ) || checked(hook).is_some()
}

impl QuestEngine {
    /// `PathManager::GetLuaModsPath()`: the directory of `load_order.txt` (None: no mods). The mods load
    /// now and again with every fresh Lua state (`ReloadQuests`).
    pub fn set_mods_dir(&self, dir: Option<PathBuf>) {
        *self.0.mods_dir.borrow_mut() = dir;
        self.0.load_mods();
        self.0.load_registering_globals();
    }

    /// The hooks some loaded mod defines (`LuaMod::Init`'s `m_has_*`).
    pub fn mod_hooks(&self) -> Vec<String> {
        let mods = self.0.st.borrow().mods.clone();
        HOOKS
            .iter()
            .chain(CHECKED.iter().map(|c| &c.0))
            .filter(|h| mods.iter().any(|m| self.0.has_function(h, m)))
            .map(|h| h.to_string())
            .collect()
    }

    /// Some mod of `load_order.txt` did not load.
    pub fn mods_broken(&self) -> bool {
        let st = self.0.st.borrow();
        st.mods
            .iter()
            .any(|m| !m.is_empty() && !st.loaded.contains(m))
    }

    /// The maximum hooks of the mods that did not load and had them when they last did.
    pub fn lost_max_hooks(&self) -> Vec<&'static str> {
        let st = self.0.st.borrow();
        let had = self.0.max_mods.borrow();
        had.iter()
            .filter(|(_, m)| st.mods.contains(m) && !st.loaded.contains(m))
            .map(|&(hook, _)| hook)
            .collect()
    }

    /// `LuaParser::<hook>`: every mod that defines `hook` runs with the event table `e`. The hooks:
    /// `LuaParser::MeleeMitigation`, `LuaParser::ApplyDamageTable`, `LuaParser::AvoidDamage`,
    /// `LuaParser::CheckHitChance`, `LuaParser::TryCriticalHit`, `LuaParser::CommonOutgoingHitSuccess`,
    /// `LuaParser::GetRequiredAAExperience`, `LuaParser::GetEXPForLevel`, `LuaParser::GetExperienceForKill`,
    /// `LuaParser::CalcSpellEffectValue_formula`, `LuaParser::UpdatePersonalFaction`, `LuaParser::RegisterBug`,
    /// `LuaParser::CommonDamage`, `LuaParser::HealDamage`, `LuaParser::IsImmuneToSpell`, `LuaParser::SetEXP`,
    /// `LuaParser::SetAAEXP`; and the hooks of ADR 0006 ([`CHECKED`]).
    pub fn mod_hook(&self, hook: &str, e: &[(&str, ModVal)]) -> ModOut {
        let mut out = ModOut {
            tables: e
                .iter()
                .filter_map(|(k, v)| match v {
                    ModVal::Table(t) => Some((k.to_string(), t.clone())),
                    _ => None,
                })
                .collect(),
            ..Default::default()
        };
        let mods = self.0.st.borrow().mods.clone();
        let (ignore_key, ret_key) = if snake_case(hook) {
            ("ignore_default", "return_value")
        } else {
            ("IgnoreDefault", "ReturnValue")
        };
        let range = checked(hook);
        let mut wrong = None;
        for m in mods {
            let Some(f) = self.0.package_function(hook, &m) else {
                continue;
            };
            match self.0.run_mod(&f, e, &mut out, ignore_key, ret_key) {
                Ok(true) => {}
                Ok(false) => wrong = Some(format!("{m} returned a {ret_key} that is no number")),
                Err(err) if range.is_some() => wrong = Some(err.to_string()),
                Err(err) => self.0.add_error(err.to_string()),
            }
        }
        if let Some((min, max)) = range {
            if wrong.is_none()
                && out.ignore_default
                && !out.num().is_some_and(|v| (min..=max).contains(&v))
            {
                let got = match &out.ret {
                    Some(ModVal::Num(n)) => n.to_string(),
                    Some(ModVal::Bool(b)) => b.to_string(),
                    _ => "nothing".to_string(),
                };
                wrong = Some(format!(
                    "{ret_key} is {got}, not a number from {min} to {max}"
                ));
            }
            if let Some(why) = wrong {
                out.ignore_default = false;
                out.ret = None;
                out.failed = true;
                if self.0.st.borrow_mut().reg.first_warning(hook) {
                    self.0.add_error(format!(
                        "mod hook {hook}: {why}; the server's own result is used (logged once until the next reload)"
                    ));
                }
            }
        }
        out
    }
}

impl Inner {
    /// The mods of `load_order.txt`: one file name a line, up to the first space or line end.
    pub(crate) fn load_mods(&self) {
        self.st.borrow_mut().mods.clear();
        let Some(dir) = self.mods_dir.borrow().clone() else {
            return;
        };
        let Ok(list) = std::fs::read_to_string(dir.join("load_order.txt")) else {
            return;
        };
        for line in list.lines() {
            let name = line.split([' ', '\r']).next().unwrap_or("");
            self.st.borrow_mut().mods.push(name.to_string());
            self.load_script(&dir.join(name), name);
            // a mod that did not load keeps what it had
            if self.st.borrow().loaded.contains(name) {
                for hook in ["GetMaxHP", "GetMaxMana"] {
                    let key = (hook, name.to_string());
                    if self.has_function(hook, name) {
                        self.max_mods.borrow_mut().insert(key);
                    } else {
                        self.max_mods.borrow_mut().remove(&key);
                    }
                }
            }
        }
    }

    /// Runs one mod's hook into `out`; false when it gave a return value of a type no hook reads.
    fn run_mod(
        &self,
        f: &mlua::Function,
        e: &[(&str, ModVal)],
        out: &mut ModOut,
        ignore_key: &str,
        ret_key: &str,
    ) -> mlua::Result<bool> {
        let lua = self.lua();
        let t = lua.create_table()?;
        for (k, v) in e {
            let v = match v {
                ModVal::Num(n) => Value::Number(*n),
                ModVal::Bool(b) => Value::Boolean(*b),
                ModVal::Str(s) => Value::String(lua.create_string(s)?),
                ModVal::Mob(r) if r.kind == crate::host::EntKind::Null => Value::Nil,
                ModVal::Mob(r) => Value::UserData(crate::api::mk(&lua, &self.host, *r)?),
                ModVal::Table(_) => {
                    let cur = out.tables.iter().find(|(n, _)| n == k);
                    let sub = lua.create_table()?;
                    for (key, n) in cur.map_or(&[][..], |c| &c.1[..]) {
                        sub.set(key.as_str(), *n)?;
                    }
                    Value::Table(sub)
                }
            };
            t.set(*k, v)?;
        }
        let Value::Table(r) = f.call::<Value>(t)? else {
            return Ok(true);
        };
        if let Value::Boolean(b) = r.get::<Value>(ignore_key)? {
            out.ignore_default |= b;
        }
        match r.get::<Value>(ret_key)? {
            Value::Number(n) => out.ret = Some(ModVal::Num(n)),
            Value::Integer(n) => out.ret = Some(ModVal::Num(n as f64)),
            Value::Boolean(b) => out.ret = Some(ModVal::Bool(b)),
            Value::Nil => {}
            _ => return Ok(false),
        }
        for (name, fields) in &mut out.tables {
            let Value::Table(sub) = r.get::<Value>(name.as_str())? else {
                continue;
            };
            for (key, n) in fields.iter_mut() {
                match sub.get::<Value>(key.as_str())? {
                    Value::Number(v) => *n = v,
                    Value::Integer(v) => *n = v as f64,
                    _ => {}
                }
            }
        }
        Ok(true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::QuestPaths;

    fn engine_with(mods: &[&str]) -> (QuestEngine, PathBuf) {
        static NEXT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("eq-mods-{}-{n}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut order = String::new();
        for (i, lua) in mods.iter().enumerate() {
            std::fs::write(dir.join(format!("m{i}.lua")), lua).unwrap();
            order += &format!("m{i}.lua\n");
        }
        std::fs::write(dir.join("load_order.txt"), order).unwrap();
        let e = QuestEngine::new(
            std::rc::Rc::new(crate::api_list::NoZone),
            QuestPaths::default(),
        );
        e.set_mods_dir(Some(dir.clone()));
        (e, dir)
    }

    fn hp(body: &str) -> String {
        format!("function GetMaxHP(e) {body} end")
    }

    #[test]
    fn a_bad_value_or_an_error_means_the_stock_result_and_one_log_line() {
        for bad in [
            "0/0", "1/0", "-5", "0", "1e18", "'many'", "{}", "true", "nil",
        ] {
            let body = format!("return {{ ignore_default = true, return_value = {bad} }}");
            let (e, dir) = engine_with(&[&hp(&body)]);
            for _ in 0..3 {
                let out = e.mod_hook("GetMaxHP", &[]);
                assert_eq!((out.ignore_default, out.num()), (false, None), "{bad}");
            }
            assert_eq!(e.errors().len(), 1, "{bad}: {:?}", e.errors());
            std::fs::remove_dir_all(dir).unwrap();
        }
        let (e, dir) = engine_with(&[&hp("error('broken')")]);
        for _ in 0..3 {
            assert!(!e.mod_hook("GetMaxHP", &[]).ignore_default);
        }
        assert_eq!(e.errors().len(), 1, "{:?}", e.errors());
        assert!(e.errors()[0].contains("broken"));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn two_mods_on_one_hook_run_in_load_order() {
        let ask = hp("return { ignore_default = true, return_value = 10 }");
        let later = hp("return { return_value = 20 }");
        let silent = hp("");
        for (mods, want) in [
            // any mod sets the flag; the last value wins
            ([&ask, &later], Some(20.0)),
            ([&later, &ask], Some(10.0)),
            // a mod that returns nothing changes nothing
            ([&ask, &silent], Some(10.0)),
        ] {
            let (e, dir) = engine_with(&[mods[0], mods[1]]);
            assert_eq!(e.mod_hooks(), ["GetMaxHP"]);
            let out = e.mod_hook("GetMaxHP", &[]);
            assert_eq!((out.ignore_default, out.num()), (true, want), "{mods:?}");
            assert_eq!(e.errors(), Vec::<String>::new());
            std::fs::remove_dir_all(dir).unwrap();
        }
        // one broken mod takes the whole call back to the stock result
        let (e, dir) = engine_with(&[&hp("error('no')"), &ask]);
        assert!(!e.mod_hook("GetMaxHP", &[]).ignore_default);
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// The example of docs/modding.md, loaded the way a server's `mods` folder is.
    #[test]
    fn the_example_mod_doubles_earned_experience_only() {
        let e = QuestEngine::new(
            std::rc::Rc::new(crate::api_list::NoZone),
            QuestPaths::default(),
        );
        e.set_mods_dir(Some(
            PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("mod-examples"),
        ));
        assert_eq!(e.errors(), Vec::<String>::new());
        assert_eq!(e.mod_hooks(), ["SetEXP"]);
        let run = |source: f64, from: f64, to: f64| {
            let out = e.mod_hook(
                "SetEXP",
                &[
                    ("exp_source", ModVal::Num(source)),
                    ("current_exp", ModVal::Num(from)),
                    ("set_exp", ModVal::Num(to)),
                ],
            );
            (out.ignore_default, out.num())
        };
        assert_eq!(run(2.0, 100.0, 150.0), (true, Some(200.0)));
        // a resurrection, and a loss
        assert_eq!(run(4.0, 100.0, 150.0), (false, None));
        assert_eq!(run(3.0, 150.0, 100.0), (false, None));
    }
}
