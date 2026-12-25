//! `^owneroption` (zone/bot_commands/bot_owner_option.cpp): the per-owner options of `Client::bot_owner_options`.
//! The values a command sets are kept in `BotCommands::owner_opts` (the client's array); a value never set is read
//! from `bot_owner_options` (`BotDatabase::LoadOwnerOptions`), then the defaults of `Client::Client`.

use super::chat;
use super::is_help_or_usage;
use super::manage::{
    OPTION_AUTO_DEFEND, OPTION_SPAWN_MESSAGE_CLASS_SPECIFIC, OPTION_SPAWN_MESSAGE_SAY,
    OPTION_SPAWN_MESSAGE_TELL,
};
use crate::Server;
use crate::bot::commands::manage::OPTION_BUFF_COUNTER;
use crate::gmcmd::Sep;

const DEATH_MARQUEE: u16 = 0;
const STATS_UPDATE: u16 = 1;
const MONK_WU_MESSAGE: u16 = 8;

impl Server {
    /// `Client::SetBotOption`
    fn set_owner_option(&mut self, id: u16, option: u16, value: bool) {
        if let Some(cid) = self.entity.clients.get(&id).map(|c| c.character_id) {
            self.bot_commands.owner_opts.insert((cid, option), value);
        }
    }

    /// `Client::GetBotOption` of a client in the zone
    async fn get_owner_option(&self, id: u16, option: u16) -> bool {
        let cid = self.entity.clients.get(&id).map_or(0, |c| c.character_id);
        if let Some(&v) = self.bot_commands.owner_opts.get(&(cid, option)) {
            return v;
        }
        self.owner_option(cid, option).await
    }

    /// `BotDatabase::SaveOwnerOption`: `ReplaceOne`, for the options that table allows
    async fn save_owner_options(&self, id: u16, list: &[(u16, bool)]) {
        let cid = self.entity.clients.get(&id).map_or(0, |c| c.character_id);
        if cid == 0 {
            return;
        }
        let rows: Vec<String> = list
            .iter()
            .map(|(t, v)| format!("({cid}, {t}, {})", u8::from(*v)))
            .collect();
        self.db
            .raw_ok(&format!(
                "REPLACE INTO `{}` (`owner_id`, `option_type`, `option_value`) VALUES {}",
                self.db.t("bot_owner_options"),
                rows.join(",")
            ))
            .await;
    }

    /// `bot_command_owner_option` (bot_owner_option.cpp:20)
    pub(crate) async fn bot_command_owner_option(&mut self, id: u16, sep: &Sep) {
        if is_help_or_usage(&sep.a(1)) {
            self.bot_msg(
                id,
                chat::WHITE,
                &format!("usage: {} [option] [argument]", sep.a(0)),
            );
            let row = |opt: &str, arg: &str, note: &str| {
                format!(
                    "<tr><td><c \"#CCCCCC\">{opt}</td><td>{arg}</td><td><c \"#888888\">{note}</td></tr>"
                )
            };
            let ed = "<c \"#00CC00\">enable <c \"#CCCCCC\">| <c \"#00CC00\">disable";
            let toggle =
                "<tr><td></td><td><c \"#00CCCC\">null</td><td><c \"#888888\">(toggles)</td></tr>";
            let mut w = String::from(
                "<table><tr><td><c \"#FFFFFF\">Option<br>------</td><td><c \"#00FF00\">Argument<br>-------</td><td><c \"#AAAAAA\">Notes<br>-----</td></tr>",
            );
            w.push_str(&row("deathmarquee", ed, "marquee message on death"));
            w.push_str(toggle);
            w.push_str(&row("statsupdate", ed, "report stats on update"));
            w.push_str(toggle);
            w.push_str(&row(
                "spawnmessage",
                "<c \"#00CC00\">say <c \"#CCCCCC\">| <c \"#00CC00\">tell <c \"#CCCCCC\">| <c \"#00CC00\">silent",
                "spawn message into channel",
            ));
            w.push_str("<tr><td></td><td><c \"#00CC00\">class <c \"#CCCCCC\">| <c \"#00CC00\">default</td><td><c \"#888888\">spawn with class-based message</td></tr>");
            w.push_str(toggle);
            w.push_str(&row("autodefend", ed, "bots defend owner when aggroed"));
            w.push_str(toggle);
            w.push_str(&row(
                "buffcounter",
                ed,
                "marquee message on buff counter change",
            ));
            w.push_str(toggle);
            w.push_str(&row(
                "monkwumessage",
                ed,
                "displays monk wu trigger messages",
            ));
            w.push_str(toggle);
            w.push_str("<tr><td><c \"#CCCCCC\">current</td><td></td><td><c \"#888888\">show current settings</td></tr></table>");
            self.send_popup(id, "Bot Owner Options", &w);
            return;
        }
        let option = sep.a(1);
        let arg = sep.a(2);
        let toggled = |cur: bool| match arg.as_str() {
            "enable" => true,
            "disable" => false,
            _ => !cur,
        };
        let ed = |v: bool| if v { "enabled" } else { "disabled" };
        match option.as_str() {
            "deathmarquee" | "statsupdate" | "buffcounter" | "monkwumessage" => {
                let (opt, label) = match option.as_str() {
                    "deathmarquee" => (DEATH_MARQUEE, "death marquee"),
                    "statsupdate" => (STATS_UPDATE, "stats update"),
                    "buffcounter" => (OPTION_BUFF_COUNTER, "buff counter"),
                    _ => (MONK_WU_MESSAGE, "monk wu message"),
                };
                let cur = self.get_owner_option(id, opt).await;
                let v = toggled(cur);
                self.set_owner_option(id, opt, v);
                self.save_owner_options(id, &[(opt, v)]).await;
                self.bot_msg(id, chat::WHITE, &format!("Bot '{label}' is now {}.", ed(v)));
            }
            "spawnmessage" => {
                let class_option = match arg.as_str() {
                    "say" | "tell" | "silent" => false,
                    "class" | "default" => true,
                    _ => {
                        self.bot_msg(
                            id,
                            chat::WHITE,
                            &format!("Owner option '{option}' argument '{arg}' is not recognized."),
                        );
                        return;
                    }
                };
                if class_option {
                    let v = arg == "class";
                    self.set_owner_option(id, OPTION_SPAWN_MESSAGE_CLASS_SPECIFIC, v);
                    self.save_owner_options(id, &[(OPTION_SPAWN_MESSAGE_CLASS_SPECIFIC, v)])
                        .await;
                } else {
                    let (say, tell) = (arg == "say", arg == "tell");
                    self.set_owner_option(id, OPTION_SPAWN_MESSAGE_SAY, say);
                    self.set_owner_option(id, OPTION_SPAWN_MESSAGE_TELL, tell);
                    self.save_owner_options(
                        id,
                        &[
                            (OPTION_SPAWN_MESSAGE_SAY, say),
                            (OPTION_SPAWN_MESSAGE_TELL, tell),
                        ],
                    )
                    .await;
                }
                self.bot_msg(
                    id,
                    chat::WHITE,
                    &format!("Bot 'spawn message' is now {arg}."),
                );
            }
            "autodefend" => {
                if self.rules.b("Bots:AllowOwnerOptionAutoDefend") {
                    let cur = self.get_owner_option(id, OPTION_AUTO_DEFEND).await;
                    let v = toggled(cur);
                    self.set_owner_option(id, OPTION_AUTO_DEFEND, v);
                    self.save_owner_options(id, &[(OPTION_AUTO_DEFEND, v)])
                        .await;
                    self.bot_msg(
                        id,
                        chat::WHITE,
                        &format!("Bot 'auto defend' is now {}.", ed(v)),
                    );
                } else {
                    self.bot_msg(
                        id,
                        chat::WHITE,
                        "Bot owner option 'autodefend' is not allowed on this server.",
                    );
                }
            }
            "current" => {
                let g = |o| self.get_owner_option(id, o);
                let (death, stats, say, tell, class, auto, buff, wu) = (
                    g(DEATH_MARQUEE).await,
                    g(STATS_UPDATE).await,
                    g(OPTION_SPAWN_MESSAGE_SAY).await,
                    g(OPTION_SPAWN_MESSAGE_TELL).await,
                    g(OPTION_SPAWN_MESSAGE_CLASS_SPECIFIC).await,
                    g(OPTION_AUTO_DEFEND).await,
                    g(OPTION_BUFF_COUNTER).await,
                    g(MONK_WU_MESSAGE).await,
                );
                let auto_text = if self.rules.b("Bots:AllowOwnerOptionAutoDefend") {
                    ed(auto)
                } else {
                    "restricted"
                };
                let rowv = |name: &str, v: &str| {
                    format!("<tr><td><c \"#CCCCCC\">{name}</td><td><c \"#00CC00\">{v}</td></tr>")
                };
                let w = format!(
                    "<table><tr><td><c \"#FFFFFF\">Option<br>------</td><td><c \"#00FF00\">Argument<br>-------</td></tr>{}{}{}{}{}{}{}</table>",
                    rowv("deathmarquee", ed(death)),
                    rowv("statsupdate", ed(stats)),
                    rowv(
                        "spawnmessage",
                        if say {
                            "say"
                        } else if tell {
                            "tell"
                        } else {
                            "silent"
                        }
                    ),
                    rowv("spawnmessage", if class { "class" } else { "default" }),
                    rowv("autodefend", auto_text),
                    rowv("buffcounter", ed(buff)),
                    rowv("monkwumessage", ed(wu)),
                );
                self.send_popup(id, "Current Bot Owner Options Settings", &w);
            }
            _ => {
                self.bot_msg(
                    id,
                    chat::WHITE,
                    &format!("Owner option '{option}' is not recognized."),
                );
            }
        }
    }
}
