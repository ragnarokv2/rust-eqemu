//! What a mod or a global script adds to the server without a build (ADR 0006): `eq.register_command`,
//! `eq.register_setting`.
//! An entry belongs to the file that was loading and goes when that file's state does.

use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};
use std::rc::Weak;

use mlua::{Function, IntoLua, Lua, Table, Value, Variadic};

use crate::{Event, Inner, PlayerPkg, QuestEngine};

/// The status a command asks for when its script names none: the lowest the server's GM commands ask for
/// (`AccountStatus::QuestTroupe`), so a forgotten status is closed to players.
pub const DEFAULT_COMMAND_STATUS: i16 = 80;

/// A `#command` a script registered.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ScriptCommand {
    pub name: String,
    pub help: String,
    pub status: i16,
}

/// A setting's value; the variant of its default is its type.
#[derive(Clone, Debug, PartialEq)]
pub enum SettingValue {
    Int(i64),
    Real(f64),
    Bool(bool),
    Str(String),
}

impl SettingValue {
    /// `text` (a `rule_values` row, a `#rules set` value) as a value of this one's type.
    pub fn parse(&self, text: &str) -> Option<SettingValue> {
        match self {
            Self::Int(_) => text.trim().parse().ok().map(Self::Int),
            Self::Real(_) => text
                .trim()
                .parse()
                .ok()
                .filter(|r: &f64| r.is_finite())
                .map(Self::Real),
            Self::Bool(_) => match text.trim().to_ascii_lowercase().as_str() {
                "true" | "yes" | "on" | "enabled" | "1" => Some(Self::Bool(true)),
                "false" | "no" | "off" | "disabled" | "0" => Some(Self::Bool(false)),
                _ => None,
            },
            Self::Str(_) => Some(Self::Str(text.to_string())),
        }
    }

    fn type_name(&self) -> &'static str {
        match self {
            Self::Int(_) => "int",
            Self::Real(_) => "real",
            Self::Bool(_) => "bool",
            Self::Str(_) => "string",
        }
    }
}

impl std::fmt::Display for SettingValue {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Int(v) => v.fmt(f),
            Self::Real(v) => v.fmt(f),
            Self::Bool(v) => v.fmt(f),
            Self::Str(v) => v.fmt(f),
        }
    }
}

/// A setting a script declared.
#[derive(Clone, Debug, PartialEq)]
pub struct ScriptSetting {
    pub name: String,
    pub default: SettingValue,
    pub note: String,
}

/// Whether `name` can be a script's setting: `Mod:<mod>:<setting>`, short enough for `rule_values`.
pub fn is_setting_name(name: &str) -> bool {
    let part = |p: &str| !p.is_empty() && p.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
    name.len() <= 64
        && name
            .strip_prefix("Mod:")
            .and_then(|r| r.split_once(':'))
            .is_some_and(|(m, s)| part(m) && part(s))
}

pub(crate) struct Command {
    help: String,
    status: i16,
    func: Function,
    file: PathBuf,
}

pub(crate) struct Setting {
    default: SettingValue,
    note: String,
    file: PathBuf,
}

/// What one file registered.
#[derive(Default)]
pub(crate) struct Taken {
    commands: Vec<(String, Command)>,
    settings: Vec<(String, Setting)>,
}

/// Removes and returns the entries `file` made.
fn take_of<V>(
    map: &mut BTreeMap<String, V>,
    file: &Path,
    of: impl Fn(&V) -> &PathBuf,
) -> Vec<(String, V)> {
    let names: Vec<String> = map
        .iter()
        .filter(|(_, v)| of(v) == file)
        .map(|(n, _)| n.clone())
        .collect();
    names
        .into_iter()
        .filter_map(|n| map.remove_entry(&n))
        .collect()
}

#[derive(Default)]
pub(crate) struct Registry {
    /// The file running now, when it may register: a mod, `global_npc`, `global_player`, `script_init`.
    pub(crate) file: Option<PathBuf>,
    commands: BTreeMap<String, Command>,
    settings: BTreeMap<String, Setting>,
    /// the settings whose value was wrong and is already logged
    warned: HashSet<String>,
    /// `commands` or `settings` changed since the zone last asked
    changed: bool,
}

impl Registry {
    /// Takes out what `file` registered.
    pub(crate) fn take(&mut self, file: &Path) -> Taken {
        let taken = Taken {
            commands: take_of(&mut self.commands, file, |c| &c.file),
            settings: take_of(&mut self.settings, file, |s| &s.file),
        };
        self.changed |= !taken.commands.is_empty() || !taken.settings.is_empty();
        taken
    }

    /// Puts back what [`Registry::take`] took (the file kept its previous version).
    pub(crate) fn restore(&mut self, taken: Taken) {
        self.changed |= !taken.commands.is_empty() || !taken.settings.is_empty();
        self.commands.extend(taken.commands);
        self.settings.extend(taken.settings);
    }

    /// True the first time since the last reload that `key` (a setting, a hook) has something to log.
    pub(crate) fn first_warning(&mut self, key: &str) -> bool {
        self.warned.insert(key.to_string())
    }

    /// Forgets everything (`#reload quests`).
    pub(crate) fn clear(&mut self) {
        self.changed = true;
        self.commands.clear();
        self.settings.clear();
        self.warned.clear();
    }
}

pub(crate) fn install(lua: &Lua, eq: &Table, me: Weak<Inner>) -> mlua::Result<()> {
    let inner = me.clone();
    eq.set(
        "register_command",
        lua.create_function(move |_, a: Variadic<Value>| {
            let Some(inner) = inner.upgrade() else {
                return Ok(());
            };
            inner.register_command(&a).map_err(mlua::Error::runtime)
        })?,
    )?;
    let inner = me.clone();
    eq.set(
        "register_setting",
        lua.create_function(move |_, a: Variadic<Value>| {
            let Some(inner) = inner.upgrade() else {
                return Ok(());
            };
            inner.register_setting(&a).map_err(mlua::Error::runtime)
        })?,
    )?;
    eq.set(
        "get_setting",
        lua.create_function(move |lua, name: String| match me.upgrade() {
            Some(inner) => match inner.setting(&name).map_err(mlua::Error::runtime)? {
                SettingValue::Int(v) => v.into_lua(lua),
                SettingValue::Real(v) => v.into_lua(lua),
                SettingValue::Bool(v) => v.into_lua(lua),
                SettingValue::Str(v) => v.into_lua(lua),
            },
            None => Ok(Value::Nil),
        })?,
    )
}

fn text(v: Option<&Value>) -> Option<String> {
    match v {
        Some(Value::String(s)) => Some(s.to_string_lossy()),
        _ => None,
    }
}

impl QuestEngine {
    /// The names a script cannot take: the commands the server has.
    pub fn set_server_commands(&self, names: HashSet<String>) {
        *self.0.server_commands.borrow_mut() = names;
    }

    /// The commands and settings the scripts registered, when they changed since the last call of this.
    pub fn changed_registrations(&self) -> Option<(Vec<ScriptCommand>, Vec<ScriptSetting>)> {
        let changed = std::mem::take(&mut self.0.st.borrow_mut().reg.changed);
        changed.then(|| (self.script_commands(), self.script_settings()))
    }

    /// The settings the loaded scripts declared, by name.
    pub fn script_settings(&self) -> Vec<ScriptSetting> {
        self.0
            .st
            .borrow()
            .reg
            .settings
            .iter()
            .map(|(name, s)| ScriptSetting {
                name: name.clone(),
                default: s.default.clone(),
                note: s.note.clone(),
            })
            .collect()
    }

    /// The commands the loaded scripts registered, by name.
    pub fn script_commands(&self) -> Vec<ScriptCommand> {
        self.0
            .st
            .borrow()
            .reg
            .commands
            .iter()
            .map(|(name, c)| ScriptCommand {
                name: name.clone(),
                help: c.help.clone(),
                status: c.status,
            })
            .collect()
    }
}

impl Inner {
    /// `eq.register_command(name, help, [status,] handler)`
    fn register_command(&self, a: &[Value]) -> Result<(), String> {
        const USAGE: &str = "register_command(name, help, [status,] handler)";
        let (status, func) = match a {
            [_, _, Value::Function(f)] | [_, _, Value::Nil, Value::Function(f)] => (None, f),
            [_, _, s, Value::Function(f)] => (Some(s), f),
            _ => return Err(USAGE.into()),
        };
        let status = match status {
            None => DEFAULT_COMMAND_STATUS,
            Some(Value::Integer(n)) if (0..=255).contains(n) => *n as i16,
            Some(Value::Number(n)) if (0.0..=255.0).contains(n) && n.fract() == 0.0 => *n as i16,
            Some(_) => return Err(format!("{USAGE}: status is a number from 0 to 255")),
        };
        let (Some(name), Some(help)) = (text(a.first()), text(a.get(1))) else {
            return Err(format!("{USAGE}: name and help are strings"));
        };
        let ok = |c: char| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_';
        if name.is_empty() || name.len() > 64 || !name.chars().all(ok) {
            return Err(format!(
                "register_command: '{name}' is not a name (a-z, 0-9 and _, at most 64)"
            ));
        }
        if self.server_commands.borrow().contains(&name) {
            return Err(format!(
                "register_command: the server has a #{name} command"
            ));
        }
        let mut st = self.st.borrow_mut();
        let Some(file) = st.reg.file.clone() else {
            return Err(
                "register_command: only while a mod, global_npc, global_player or script_init loads"
                    .into(),
            );
        };
        if let Some(c) = st.reg.commands.get(&name) {
            return Err(format!(
                "register_command: #{name} is already registered by {}",
                c.file.display()
            ));
        }
        let func = func.clone();
        st.reg.changed = true;
        st.reg.commands.insert(
            name,
            Command {
                help,
                status,
                func,
                file,
            },
        );
        Ok(())
    }

    /// `eq.register_setting(name, type, default, note)`
    fn register_setting(&self, a: &[Value]) -> Result<(), String> {
        const USAGE: &str = "register_setting(name, type, default, note)";
        let (Some(name), Some(kind), Some(value), Some(note)) =
            (text(a.first()), text(a.get(1)), a.get(2), text(a.get(3)))
        else {
            return Err(format!("{USAGE}: name, type and note are strings"));
        };
        let default = match (kind.as_str(), value) {
            ("int", Value::Integer(n)) => Some(SettingValue::Int(*n)),
            ("int", Value::Number(n)) if n.fract() == 0.0 && n.abs() < 9e15 => {
                Some(SettingValue::Int(*n as i64))
            }
            ("real", Value::Integer(n)) => Some(SettingValue::Real(*n as f64)),
            ("real", Value::Number(n)) if n.is_finite() => Some(SettingValue::Real(*n)),
            ("bool", Value::Boolean(b)) => Some(SettingValue::Bool(*b)),
            ("string", Value::String(s)) => Some(SettingValue::Str(s.to_string_lossy())),
            _ => None,
        };
        let Some(default) = default else {
            return Err(format!(
                "{USAGE}: type is int, real, bool or string, and the default is one"
            ));
        };
        if !is_setting_name(&name) {
            return Err(format!(
                "register_setting: '{name}' is not a name (Mod:<mod>:<setting> of letters, digits and _, at most 64)"
            ));
        }
        let mut st = self.st.borrow_mut();
        let Some(file) = st.reg.file.clone() else {
            return Err(
                "register_setting: only while a mod, global_npc, global_player or script_init loads"
                    .into(),
            );
        };
        if let Some(s) = st.reg.settings.get(&name) {
            return Err(format!(
                "register_setting: {name} is already registered by {}",
                s.file.display()
            ));
        }
        st.reg.changed = true;
        st.reg.settings.insert(
            name,
            Setting {
                default,
                note,
                file,
            },
        );
        Ok(())
    }

    /// `eq.get_setting(name)`: the `rule_values` row, else the declared default.
    fn setting(&self, name: &str) -> Result<SettingValue, String> {
        let default = match self.st.borrow().reg.settings.get(name) {
            Some(s) => s.default.clone(),
            None => return Err(format!("get_setting: no script registered {name}")),
        };
        let Some(text) = self.host.rule(name) else {
            return Ok(default);
        };
        if let Some(v) = default.parse(&text) {
            return Ok(v);
        }
        if self.st.borrow_mut().reg.first_warning(name) {
            self.add_error(format!(
                "{name} is '{text}', which is no {}; using the default {default}",
                default.type_name()
            ));
        }
        Ok(default)
    }

    /// Runs the handler of the script command `data` ("#name args") names; None when no script has it.
    pub(crate) fn run_script_command(&self, client: u32, data: &str) -> Option<i32> {
        let name = data.split_whitespace().next()?.get(1..)?;
        let func = self.st.borrow().reg.commands.get(name)?.func.clone();
        Some(self.run(
            ("global_player", Event::Command),
            func,
            Self::running_for_player(client),
            |lua, t| self.fill_player_args(lua, t, Event::Command, client, data),
        ))
    }

    /// Global scripts load on their first event; one that registers something loads with the mods, so
    /// that what it registers exists before anyone asks for it.
    /// (`register_npc_event` and the like do not count.)
    /// shortcut: found by the function's name in the source; a script that builds the name registers only
    /// once something else has loaded it.
    pub(crate) fn load_registering_globals(&self) {
        let registers = |name: &str| {
            self.find_global(name)
                .and_then(|f| std::fs::read(f).ok())
                .is_some_and(|src| {
                    [&b"register_command"[..], b"register_setting"]
                        .iter()
                        .any(|n| src.windows(n.len()).any(|w| w == *n))
                })
        };
        if registers("global_npc") {
            self.ensure_global_npc();
        }
        if registers("global_player") {
            self.ensure_player(PlayerPkg::Global);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::QuestPaths;
    use crate::api_list::NoZone;

    pub(super) struct Dir(pub(super) PathBuf);

    impl Dir {
        pub(super) fn new(name: &str) -> Dir {
            let p = std::env::temp_dir().join(format!(
                "eq-quest-lua-register-{}-{name}",
                std::process::id()
            ));
            let _ = std::fs::remove_dir_all(&p);
            std::fs::create_dir_all(&p).unwrap();
            Dir(p)
        }

        pub(super) fn put(&self, rel: &str, src: &str) -> PathBuf {
            let f = self.0.join(rel);
            std::fs::create_dir_all(f.parent().unwrap()).unwrap();
            std::fs::write(&f, src).unwrap();
            f
        }

        pub(super) fn engine(&self) -> QuestEngine {
            let e = QuestEngine::new(
                std::rc::Rc::new(NoZone),
                QuestPaths {
                    quest_dirs: vec![self.0.join("quests")],
                    ..Default::default()
                },
            );
            e.set_mods_dir(Some(self.0.join("mods")));
            e
        }
    }

    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn names(e: &QuestEngine) -> Vec<(String, i16)> {
        e.script_commands()
            .into_iter()
            .map(|c| (c.name, c.status))
            .collect()
    }

    fn command(e: &QuestEngine, data: &str) -> Option<i32> {
        e.0.run_script_command(1, data)
    }

    #[test]
    fn a_mod_and_a_global_script_register_commands() {
        let d = Dir::new("commands");
        d.put("mods/load_order.txt", "a.lua\n");
        d.put(
            "mods/a.lua",
            r##"eq.register_command("hello", "says hello", function(e) return 1 end)
eq.register_command("wave", "waves", 0, function(e) return #e.args end)"##,
        );
        d.put(
            "quests/global/global_player.lua",
            r##"eq.register_command("where_am_i", "", 100, function(e) return 7 end)"##,
        );
        let e = d.engine();
        assert_eq!(e.errors(), Vec::<String>::new());
        assert_eq!(
            names(&e),
            [
                ("hello".into(), DEFAULT_COMMAND_STATUS),
                ("wave".into(), 0),
                ("where_am_i".into(), 100)
            ]
        );
        assert_eq!(command(&e, "#hello"), Some(1));
        assert_eq!(command(&e, "#wave a b c"), Some(3));
        assert_eq!(command(&e, "#where_am_i"), Some(7));
        assert_eq!(command(&e, "#nothing"), None);
    }

    #[test]
    fn a_name_that_is_taken_or_wrong_is_an_error() {
        let d = Dir::new("taken");
        d.put("mods/load_order.txt", "a.lua\nb.lua\n");
        d.put(
            "mods/a.lua",
            r##"eq.register_command("twice", "", function() end)
assert(not pcall(eq.register_command, "twice", "", 0, function() end), "same file")"##,
        );
        d.put(
            "mods/b.lua",
            r##"for _, bad in ipairs({ { "zone" }, { "twice" }, { "twice", 0 },{ "Upper" }, { "" }, { "x", "y" }, { "x", 300 }, { "x", 1.5 } }) do
  local ok = pcall(eq.register_command, bad[1], "", bad[2], function() end)
  assert(not ok, bad[1])
end"##,
        );
        let e = QuestEngine::new(std::rc::Rc::new(NoZone), QuestPaths::default());
        e.set_server_commands(["zone".to_string()].into());
        e.set_mods_dir(Some(d.0.join("mods")));
        assert_eq!(e.errors(), Vec::<String>::new());
        assert_eq!(names(&e), [("twice".into(), DEFAULT_COMMAND_STATUS)]);
        // the taken name keeps its first owner
        assert_eq!(command(&e, "#twice"), Some(0));
    }

    #[test]
    fn a_command_goes_when_its_script_does() {
        let d = Dir::new("reload");
        d.put("mods/load_order.txt", "a.lua\n");
        let a = d.put(
            "mods/a.lua",
            r##"eq.register_command("one", "", function() return 1 end)"##,
        );
        let e = d.engine();
        assert_eq!(command(&e, "#one"), Some(1));

        // the file changed: what it registers now replaces what it registered
        d.put(
            "mods/a.lua",
            r##"eq.register_command("two", "", function() return 2 end)"##,
        );
        assert_eq!(e.reload_file(&a), Vec::<String>::new());
        assert_eq!(names(&e), [("two".into(), DEFAULT_COMMAND_STATUS)]);

        // a version that does not load leaves the previous one
        d.put("mods/a.lua", "eq.register_command(");
        assert_eq!(e.reload_file(&a).len(), 1);
        assert_eq!(command(&e, "#two"), Some(2));

        // and a file that fails half way registers nothing
        d.put(
            "mods/a.lua",
            r##"eq.register_command("three", "", function() end)
error("no")"##,
        );
        e.reload_quests(false);
        assert_eq!(names(&e), []);

        d.put("mods/load_order.txt", "");
        d.put("mods/a.lua", "");
        e.reload_quests(false);
        assert_eq!(names(&e), []);
    }

    #[test]
    fn a_setting_has_its_row_or_its_default() {
        let d = Dir::new("settings");
        d.put("mods/load_order.txt", "a.lua\n");
        d.put(
            "mods/a.lua",
            r##"eq.register_setting("Mod:a:count", "int", 3, "how many")
eq.register_setting("Mod:a:scale", "real", 1.5, "")
eq.register_setting("Mod:a:on", "bool", false, "")
eq.register_setting("Mod:a:word", "string", "hi", "")
for _, bad in ipairs({
  { "Mod:a:count", "int", 1 }, { "a:b", "int", 1 }, { "Mod:a", "int", 1 }, { "Mod::b", "int", 1 },
  { "Mod:a:b:c", "int", 1 }, { "Mod:a:b", "int", 1.5 }, { "Mod:a:b", "int", "1" }, { "Mod:a:b", "text", "" },
}) do
  assert(not pcall(eq.register_setting, bad[1], bad[2], bad[3], ""), bad[1])
end
assert(not pcall(eq.get_setting, "Mod:a:nothing"))
eq.register_command("show", "", function()
  local t = {}
  for _, n in ipairs({ "count", "scale", "on", "word" }) do
    t[#t + 1] = tostring(eq.get_setting("Mod:a:" .. n))
  end
  eq.register_command(table.concat(t, ","), "", function() end)
end)"##,
        );
        let e = d.engine();
        assert_eq!(e.errors(), Vec::<String>::new());
        assert_eq!(
            e.script_settings()
                .into_iter()
                .map(|s| (s.name, s.default.to_string()))
                .collect::<Vec<_>>(),
            [
                ("Mod:a:count".into(), "3".into()),
                ("Mod:a:on".into(), "false".into()),
                ("Mod:a:scale".into(), "1.5".into()),
                ("Mod:a:word".into(), "hi".into()),
            ]
        );
        assert_eq!(e.0.setting("Mod:a:count"), Ok(SettingValue::Int(3)));
        assert!(e.0.setting("Mod:a:nothing").is_err());
    }

    #[test]
    fn a_setting_reads_its_type_only() {
        use SettingValue::{Bool, Int, Real, Str};
        assert_eq!(Int(0).parse(" 7 "), Some(Int(7)));
        assert_eq!(Int(0).parse("7.5"), None);
        assert_eq!(Real(0.0).parse("7.5"), Some(Real(7.5)));
        assert_eq!(Real(0.0).parse("nan"), None);
        assert_eq!(Real(0.0).parse("1e999"), None);
        assert_eq!(Bool(false).parse("TRUE"), Some(Bool(true)));
        assert_eq!(Bool(true).parse("0"), Some(Bool(false)));
        assert_eq!(Bool(true).parse("maybe"), None);
        assert_eq!(Str(String::new()).parse("7"), Some(Str("7".into())));
        assert!(is_setting_name("Mod:a:b_2"));
        assert!(!is_setting_name(&format!("Mod:a:{}", "b".repeat(60))));
    }

    #[test]
    fn only_a_loading_script_registers() {
        let d = Dir::new("later");
        d.put("mods/load_order.txt", "a.lua\n");
        d.put(
            "mods/a.lua",
            r##"eq.register_command("late", "", function()
  eq.register_command("later", "", function() end)
end)"##,
        );
        let e = d.engine();
        command(&e, "#late");
        assert_eq!(e.errors().len(), 1, "{:?}", e.errors());
        assert_eq!(names(&e).len(), 1);
    }
}
