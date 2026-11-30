//! `EQEmuLogSys::ProcessConsoleMessage`: the console line, `Platform | Category | func message`, with rang's
//! bright ANSI colors. Colors are only written to a terminal (rang's auto mode); the text is identical.

use crate::{CATEGORY_NAMES, Category};

/// `rang::fgB`
#[derive(Clone, Copy)]
pub(crate) enum Fg {
    Black = 90,
    Red = 91,
    Green = 92,
    Yellow = 93,
    Blue = 94,
    Magenta = 95,
    Cyan = 96,
    Gray = 97,
}

pub(crate) struct Painter {
    pub s: String,
    color: bool,
}

impl Painter {
    pub fn new(color: bool) -> Self {
        Self {
            s: String::new(),
            color,
        }
    }
    fn code(&mut self, n: u8) {
        if self.color {
            self.s.push_str(&format!("\x1b[{n}m"));
        }
    }
    pub fn fg(&mut self, c: Fg) -> &mut Self {
        self.code(c as u8);
        self
    }
    pub fn bold(&mut self) -> &mut Self {
        self.code(1);
        self
    }
    pub fn reset(&mut self) -> &mut Self {
        self.code(0);
        self
    }
    pub fn text(&mut self, t: &str) -> &mut Self {
        self.s.push_str(t);
        self
    }
}

/// `std::map<std::string, rang::fgB>` iterates in key order; the order decides which escape comes first when a
/// token matches more than one.
const COLOR_TAGS: [(&str, Fg); 8] = [
    ("<black>", Fg::Black),
    ("<blue>", Fg::Blue),
    ("<cyan>", Fg::Cyan),
    ("<gray>", Fg::Gray),
    ("<green>", Fg::Green),
    ("<magenta>", Fg::Magenta),
    ("<red>", Fg::Red),
    ("<yellow>", Fg::Yellow),
];
const WORD_MATCHES: [(&str, Fg); 3] = [("error", Fg::Red), ("missing", Fg::Red), ("ok", Fg::Green)];

pub(crate) fn is_error_category(c: Category) -> bool {
    matches!(
        c,
        Category::Error | Category::MySQLError | Category::Crash | Category::QuestErrors
    )
}

/// The origination info `-- [zone_short] (zone_long) inst_id [n]` suffix.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct OriginationInfo {
    pub zone_short_name: String,
    pub zone_long_name: String,
    pub instance_id: i32,
}

/// The bytes ProcessConsoleMessage writes (to stderr for the error categories, else stdout), newline included.
#[allow(clippy::too_many_arguments)] // mirrors ProcessConsoleMessage's inputs
pub(crate) fn format_console(
    p: &mut Painter,
    platform_name: &str,
    category: Category,
    message: &str,
    file: &str,
    func: &str,
    line: u32,
    print_file_func_line: bool,
    origination: &OriginationInfo,
) {
    let is_error = is_error_category(category);
    let is_warning = category == Category::Warning;
    let cat_name: String = CATEGORY_NAMES[category as usize].chars().take(10).collect();
    let plat: String = platform_name.chars().take(6).collect();

    p.fg(Fg::Black).bold().text(&format!("{plat:>6}")).reset();
    p.fg(Fg::Gray).text(" | ");
    p.fg(if is_error || is_warning {
        Fg::Red
    } else {
        Fg::Gray
    })
    .bold();
    p.text(&format!("{cat_name:^10}")).reset();
    p.fg(Fg::Gray)
        .text(" | ")
        .fg(Fg::Gray)
        .bold()
        .text(func)
        .reset()
        .fg(Fg::Gray)
        .text(" ");

    if print_file_func_line {
        let name = file.rsplit(['/', '\\']).next().unwrap_or(file);
        p.fg(Fg::Green)
            .bold()
            .text(&format!("{name}:{func}:{line}"))
            .reset()
            .text(" | ");
    }

    if category == Category::MySQLQuery {
        // upstream drops a query message that has no "--"
        let parts: Vec<&str> = message.split("--").collect();
        if parts.len() > 1 {
            p.fg(Fg::Green).text(parts[0].trim()).reset();
            p.fg(Fg::Black).text(" -- ").text(parts[1].trim()).reset();
        }
    } else if message.contains('[') {
        for tok in message.split(' ') {
            if tok.contains('[') && tok.contains(']') {
                let mut e = tok.replace(['[', ']'], "");
                let is_upper = e.bytes().any(|b| b.is_ascii_uppercase());
                let mut matched = false;
                for (tag, c) in COLOR_TAGS {
                    if e.contains(tag) {
                        e = e.replace(tag, "");
                        p.fg(Fg::Gray)
                            .text("[")
                            .bold()
                            .fg(c)
                            .text(&e)
                            .reset()
                            .fg(Fg::Gray)
                            .text("] ");
                        matched = true;
                    }
                }
                for (word, c) in WORD_MATCHES {
                    if e.contains(word) {
                        p.fg(Fg::Gray)
                            .text("[")
                            .bold()
                            .fg(c)
                            .text(&e)
                            .reset()
                            .fg(Fg::Gray)
                            .text("] ");
                        matched = true;
                    }
                }
                if !matched {
                    if !is_upper {
                        p.fg(Fg::Gray)
                            .text("[")
                            .bold()
                            .fg(Fg::Yellow)
                            .text(&e)
                            .reset()
                            .fg(Fg::Gray)
                            .text("] ");
                    } else {
                        p.fg(Fg::Gray).text("[").text(&e).text("] ");
                    }
                }
            } else {
                p.fg(if is_error { Fg::Red } else { Fg::Gray })
                    .text(tok)
                    .text(" ");
            }
        }
    } else {
        p.fg(if is_error { Fg::Red } else { Fg::Gray })
            .text(message)
            .text(" ");
    }

    if !origination.zone_short_name.is_empty() {
        p.fg(Fg::Black).text("-- ").text(&format!(
            "[{}] ({}) inst_id [{}]",
            origination.zone_short_name, origination.zone_long_name, origination.instance_id
        ));
    }
    p.reset().text("\n");
}
