//! #logs, #worldshutdown, #shutdown, #hotfix, #load_shared_memory and #apply_shared_memory (zone/command.cpp and
//! zone/gm_commands, upstream 1d9cb5c). Saylinks are plain text.

use eq_log::{CATEGORY_NAMES, Category, MAX_CATEGORY_ID};

use crate::Server;
use crate::gmcmd::{Sep, to_int};

const LOGS_USAGE: [&str; 4] = [
    "#logs list - Shows current log settings and categories loaded into the current process' memory for the first 50 log categories",
    "#logs list [Start Category ID] - Shows current log settings and categories loaded into the current process' memory, only shows 50 at a time starting at specified Category ID",
    "#logs reload - Reload all settings in world and all zone processes with what is defined in the database",
    "#logs set [console|file|gmsay] [Category ID] [Debug Level (1-3)] - Sets log settings during the lifetime of the zone",
];

const SHUTDOWN_USAGE: [&str; 4] = [
    "#worldshutdown - Shuts down the server and all zones.",
    "Usage: #worldshutdown now - Shuts down the server and all zones immediately.",
    "Usage: #worldshutdown disable - Stops the server from a previously scheduled shut down.",
    "Usage: #worldshutdown [timer] [interval] - Shuts down the server and all zones after [timer] seconds and notifies players every [interval] seconds.",
];

impl Server {
    pub(crate) async fn run_command_rest16(&mut self, id: u16, func: &str, sep: &Sep) -> bool {
        match func {
            "command_logs" => self.cmd_logs(id, sep).await,
            "command_bot" => self.command_bot(id, sep).await,
            "command_worldshutdown" => self.cmd_worldshutdown(id, sep),
            "command_shutdown" => self.cmd_shutdown(id, sep),
            "command_hotfix" | "command_load_shared_memory" | "command_apply_shared_memory" => {
                self.cmd_hotfix(id, func).await;
            }
            _ => return false,
        }
        true
    }

    async fn cmd_logs(&mut self, id: u16, sep: &Sep) {
        let sub = sep.a(1).to_lowercase();
        if sep.argnum == 0 || !["list", "reload", "set"].contains(&sub.as_str()) {
            for m in LOGS_USAGE {
                self.gm_msg(id, m);
            }
            return;
        }
        let log = eq_log::instance();
        if sub == "list" || (sub == "set" && !sep.is_number(3)) {
            let start = if sep.is_number(2) {
                to_int(&sep.a(2)).max(0) as usize
            } else {
                1
            };
            // the 50 categories from `start`, stopping at the last one
            let max = (start + 49).min(MAX_CATEGORY_ID - 1);
            self.gm_msg(id, "------------------------------------------------");
            for (index, cname) in CATEGORY_NAMES.iter().enumerate().take(max + 1).skip(start) {
                if cname.contains("Deprecated") {
                    continue;
                }
                let Some(cat) = Category::from_index(index) else {
                    continue;
                };
                let s = log.settings_of(cat);
                // the current value is a plain number upstream and the others saylinks (all plain here)
                let levels = |_: u8| "0-1-2";
                self.gm_msg(
                    id,
                    &format!(
                        "[{index}] GM [{}] Console [{}] File [{}] Discord [{}] [{}] ",
                        levels(s.log_to_gmsay),
                        levels(s.log_to_console),
                        levels(s.log_to_file),
                        levels(s.log_to_discord),
                        cname
                    ),
                );
            }
            self.gm_msg(id, "------------------------------------------------");
            let name = |i: usize| CATEGORY_NAMES.get(i).copied().unwrap_or("");
            self.gm_msg(
                id,
                &format!(
                    "Viewing log category settings from {} ({start}) to {} ({max}).",
                    name(start),
                    name(max)
                ),
            );
            self.gm_msg(id, "------------------------------------------------");
            let next = max + 1;
            if next < MAX_CATEGORY_ID {
                self.gm_msg(
                    id,
                    &format!("To view the next 50 log settings, you can use [#logs list {next}]."),
                );
            }
        } else if sub == "reload" {
            self.gm_msg(id, "Attempting to reload Log Settings globally.");
            self.send_reload(crate::hot_reload::kind::LOGS, true);
        } else {
            let which = sep.a(2).to_lowercase();
            if !sep.is_number(4)
                || !["console", "file", "gmsay", "discord"].contains(&which.as_str())
            {
                self.gm_msg(id, LOGS_USAGE[3]);
                return;
            }
            let index = to_int(&sep.a(3)).max(0) as usize;
            let setting = to_int(&sep.a(4)).clamp(0, 255) as u8;
            // fixed vs C++: an id above the last category indexes past the settings array upstream
            let Some(cat) = Category::from_index(index) else {
                self.gm_msg(id, &format!("Log category ID {index} does not exist."));
                return;
            };
            let mut s = log.settings_of(cat);
            match which.as_str() {
                "console" => s.log_to_console = setting,
                "file" => s.log_to_file = setting,
                "gmsay" => s.log_to_gmsay = setting,
                _ => s.log_to_discord = setting,
            }
            s.is_category_enabled = u8::from(setting != 0);
            log.set_settings_of(cat, s);
            self.gm_msg(
                id,
                &format!(
                    "{} ({index}) is now set to Debug Level {setting} for {}. This is temporary and only in memory for the current zone.",
                    CATEGORY_NAMES[index],
                    sep.a(2)
                ),
            );
        }
    }

    /// WorldShutDown_Struct { time u32, interval u32 } (milliseconds)
    fn cmd_worldshutdown(&mut self, id: u16, sep: &Sep) {
        use crate::czww::{Msg, What, Who};
        if !self.world.connected() {
            self.gm_msg(id, "Error: World server is disconnected.");
            return;
        }
        let everybody = Who::Status { min: 0, max: 0 };
        let (time, interval) = (to_int(&sep.a(1)), to_int(&sep.a(2)));
        if sep.is_number(1) && sep.is_number(2) && time > 0 && interval > 0 {
            let minutes = time / 60;
            self.send_cz_ww(&Msg {
                who: everybody,
                what: What::Message {
                    typ: 335,
                    text: format!("[SYSTEM] World will be shutting down in {minutes} minutes."),
                },
            });
            self.gm_msg(
                id,
                &format!(
                    "World will be shutting down in {minutes} minutes, notifying every {interval} seconds"
                ),
            );
            // uint32 arithmetic, as the C++
            let mut p = (time as u32).wrapping_mul(1000).to_le_bytes().to_vec();
            p.extend((interval as u32).wrapping_mul(1000).to_le_bytes());
            self.world.send(crate::servertalk::OP_SHUTDOWN_ALL, &p);
        } else if sep.a(1).eq_ignore_ascii_case("now") {
            self.send_cz_ww(&Msg {
                who: everybody,
                what: What::Message {
                    typ: 15,
                    text: "[SYSTEM] World is shutting down now.".into(),
                },
            });
            self.gm_msg(id, "World is shutting down now.");
            self.world.send(crate::servertalk::OP_SHUTDOWN_ALL, &[]);
        } else if sep.a(1).eq_ignore_ascii_case("disable") {
            self.gm_msg(id, "World shutdown has been aborted.");
            self.world
                .send(crate::servertalk::OP_SHUTDOWN_ALL, &[0u8; 8]);
        } else {
            for m in SHUTDOWN_USAGE {
                self.gm_msg(id, m);
            }
        }
    }

    /// #shutdown confirm: this zone ends like a signal would end it
    fn cmd_shutdown(&mut self, id: u16, sep: &Sep) {
        if sep.argnum == 0 {
            self.gm_msg(
                id,
                "Using this command will shut down your current zone. Please [#shutdown confirm] this is what you want to do.",
            );
            return;
        }
        if sep.a(1).eq_ignore_ascii_case("confirm") {
            self.gm_msg(id, "Shutting down your current zone.");
            self.running = false;
        }
    }

    /// #hotfix, #load_shared_memory, #apply_shared_memory. The port reads items and spells from the database and
    /// keeps no shared memory segment, so a hotfix is a reload of both in every zone.
    async fn cmd_hotfix(&mut self, id: u16, func: &str) {
        use crate::hot_reload::kind;
        if func == "command_hotfix" {
            self.gm_msg(id, "Creating and applying hotfix");
        } else {
            self.gm_msg(
                id,
                "This server keeps no shared memory: items and spells are read from the database, reloading them.",
            );
        }
        self.send_reload(kind::ITEMS, true);
        self.send_reload(kind::SPELLS, true);
        if func == "command_hotfix" {
            // WorldServer::SendEmoteMessage(0, 0, AccountStatus::ApprenticeGuide, Chat::Yellow, ..)
            self.send_emote_message_min(None, 0, 20, 15, "Hotfix applied");
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::gmcmd_rest::tests::{gm, run};

    #[tokio::test]
    async fn logs_shutdown_and_hotfix() {
        let (mut s, a, _) = gm();
        assert_eq!(run(&mut s, a, "#logs").await.len(), 4);
        let l = run(&mut s, a, "#logs list").await;
        assert_eq!(l[0], "------------------------------------------------");
        assert!(l.iter().any(|m| m.starts_with("[1] GM [")), "{l:?}");
        assert!(
            l.iter()
                .any(|m| m.starts_with("Viewing log category settings from "))
        );
        let r = run(&mut s, a, "#logs set console 2 3").await;
        assert!(
            r[0].contains("(2) is now set to Debug Level 3 for console."),
            "{r:?}"
        );
        let cat = eq_log::Category::from_index(2).unwrap();
        let mut st = eq_log::instance().settings_of(cat);
        assert_eq!(st.log_to_console, 3);
        st.log_to_console = 0;
        st.is_category_enabled = 0;
        eq_log::instance().set_settings_of(cat, st);
        assert_eq!(
            run(&mut s, a, "#logs set console 9999 1").await,
            ["Log category ID 9999 does not exist."]
        );
        assert_eq!(
            run(&mut s, a, "#worldshutdown now").await,
            ["Error: World server is disconnected."]
        );
        assert_eq!(run(&mut s, a, "#shutdown").await.len(), 1);
    }
}
