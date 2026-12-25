//! What a mod or a global script adds to the server without a build (ADR 0006): `eq.register_command`.
//! An entry belongs to the file that was loading and goes when that file's state does.

use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};
use std::rc::Weak;

use mlua::{Function, Lua, Table, Value, Variadic};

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

pub(crate) struct Command {
    help: String,
    status: i16,
    func: Function,
    file: PathBuf,
}

#[derive(Default)]
pub(crate) struct Registry {
    /// The file running now, when it may register: a mod, `global_npc`, `global_player`, `script_init`.
    pub(crate) file: Option<PathBuf>,
    commands: BTreeMap<String, Command>,
    /// `commands` changed since the zone last asked
    changed: bool,
}

impl Registry {
    /// Takes out what `file` registered.
    pub(crate) fn take(&mut self, file: &Path) -> Vec<(String, Command)> {
        let names: Vec<String> = self
            .commands
            .iter()
            .filter(|(_, c)| c.file == file)
            .map(|(n, _)| n.clone())
            .collect();
        self.changed |= !names.is_empty();
        names
            .into_iter()
            .filter_map(|n| self.commands.remove_entry(&n))
            .collect()
    }

    /// Puts back what [`Registry::take`] took (the file kept its previous version).
    pub(crate) fn restore(&mut self, taken: Vec<(String, Command)>) {
        self.changed |= !taken.is_empty();
        self.commands.extend(taken);
    }

    /// Forgets everything (`#reload quests`).
    pub(crate) fn clear(&mut self) {
        self.changed = true;
        self.commands.clear();
    }
}

pub(crate) fn install(lua: &Lua, eq: &Table, me: Weak<Inner>) -> mlua::Result<()> {
    eq.set(
        "register_command",
        lua.create_function(move |_, a: Variadic<Value>| {
            let Some(inner) = me.upgrade() else {
                return Ok(());
            };
            inner.register_command(&a).map_err(mlua::Error::runtime)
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

    /// [`script_commands`](Self::script_commands), when they changed since the last call of this.
    pub fn changed_script_commands(&self) -> Option<Vec<ScriptCommand>> {
        let changed = std::mem::take(&mut self.0.st.borrow_mut().reg.changed);
        changed.then(|| self.script_commands())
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
            r##"eq.register_command("twice", "", function() end)"##,
        );
        d.put(
            "mods/b.lua",
            r##"for _, bad in ipairs({ { "zone" }, { "twice" }, { "Upper" }, { "" }, { "x", "y" }, { "x", 300 }, { "x", 1.5 } }) do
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
