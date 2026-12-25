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
    )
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
        const HOOKS: [&str; 17] = [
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
        let mods = self.0.st.borrow().mods.clone();
        HOOKS
            .iter()
            .filter(|h| mods.iter().any(|m| self.0.has_function(h, m)))
            .map(|h| h.to_string())
            .collect()
    }

    /// `LuaParser::<hook>`: every mod that defines `hook` runs with the event table `e`. The hooks:
    /// `LuaParser::MeleeMitigation`, `LuaParser::ApplyDamageTable`, `LuaParser::AvoidDamage`,
    /// `LuaParser::CheckHitChance`, `LuaParser::TryCriticalHit`, `LuaParser::CommonOutgoingHitSuccess`,
    /// `LuaParser::GetRequiredAAExperience`, `LuaParser::GetEXPForLevel`, `LuaParser::GetExperienceForKill`,
    /// `LuaParser::CalcSpellEffectValue_formula`, `LuaParser::UpdatePersonalFaction`, `LuaParser::RegisterBug`,
    /// `LuaParser::CommonDamage`, `LuaParser::HealDamage`, `LuaParser::IsImmuneToSpell`, `LuaParser::SetEXP`,
    /// `LuaParser::SetAAEXP`.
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
        for m in mods {
            let Some(f) = self.0.package_function(hook, &m) else {
                continue;
            };
            if let Err(err) = self.0.run_mod(&f, e, &mut out, ignore_key, ret_key) {
                self.0.add_error(err.to_string());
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
        }
    }

    fn run_mod(
        &self,
        f: &mlua::Function,
        e: &[(&str, ModVal)],
        out: &mut ModOut,
        ignore_key: &str,
        ret_key: &str,
    ) -> mlua::Result<()> {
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
            return Ok(());
        };
        if let Value::Boolean(b) = r.get::<Value>(ignore_key)? {
            out.ignore_default |= b;
        }
        match r.get::<Value>(ret_key)? {
            Value::Number(n) => out.ret = Some(ModVal::Num(n)),
            Value::Integer(n) => out.ret = Some(ModVal::Num(n as f64)),
            Value::Boolean(b) => out.ret = Some(ModVal::Bool(b)),
            _ => {}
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
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::QuestPaths;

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
