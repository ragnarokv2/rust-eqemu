//! `^spelltypeids` and `^spelltypenames` (zone/bot_commands/bot_spelltypes.cpp, `SendSpellTypeWindow` in
//! bot_command.cpp:780): the spell types in a popup table.

use super::chat;
use crate::Server;
use crate::bot::spells::names::{spell_type_name, spell_type_short_name};
use crate::bot::spells::types as t;
use crate::gmcmd::Sep;
use crate::gmcmd_rest::help_color;

impl Server {
    /// `SendSpellTypeWindow(c, sep, short_names)`
    pub(crate) fn bot_spell_type_window(&mut self, id: u16, sep: &Sep, short_names: bool) {
        let arg1 = sep.a(1);
        // `BotSpellTypes::END <= 19` is false for the 58 spell types here
        let (min, max, client_only) = match arg1.as_str() {
            "0-19" => (t::START, 19, false),
            "20-39" => (20u16.min(t::END), 39u16.min(t::END), false),
            "40+" => (40u16.min(t::END), t::END, false),
            "commanded" => (t::COMMANDED_START, t::COMMANDED_END, false),
            "client" => (t::START, t::END, true),
            _ => {
                self.bot_msg(id, chat::YELLOW, "You must choose a valid range option");
                return;
            }
        };
        let row = |a: String, b: String| format!("<tr><td>{a}</td><td>{b}</td></tr>");
        let second = if short_names { "Short Name" } else { "ID" };
        let mut text = row(
            help_color("goldenrod", "Spell Type"),
            help_color("goldenrod", second),
        );
        let filler = "-----------";
        text.push_str(&row(help_color("gold", filler), help_color("gold", filler)));
        for i in min..=max {
            if client_only && !t::is_client(i) {
                continue;
            }
            let value = if short_names {
                spell_type_short_name(i).to_string()
            } else {
                i.to_string()
            };
            text.push_str(&row(
                help_color("forest_green", spell_type_name(i)),
                help_color("slate_blue", &value),
            ));
        }
        self.send_popup(id, "Spell Types", &format!("<table>{text}</table>"));
    }
}
