//! The `eq.popup_*` string builders against `DialogueWindow` (zone/dialogue_window.cpp): break and indent
//! repeat a tag, link and the table pieces wrap text in tags (an empty text makes "" except for a table cell,
//! which is "<td></td>"), `popup_color_message` looks the colour up case-sensitively in `html_colors` and
//! leaves the text as is for an unknown one, and `popup_center_message` pads with `&nbsp;` up to
//! `53 - 0.8 * length` of the text without its tags. Runs a real stack; skips without `EQEMU_SERVER_DIR`.

use crate::common::*;
use crate::harness::run_cases;

/// `DialogueWindow::CenterMessage`
fn center(message: &str) -> String {
    if message.is_empty() {
        return String::new();
    }
    let mut clean = String::new();
    let mut in_tag = false;
    for c in message.chars() {
        match c {
            '<' => in_tag = true,
            '>' if in_tag => in_tag = false,
            _ if !in_tag => clean.push(c),
            _ => {}
        }
    }
    let initial = 53.0 - clean.len() as f64 * 0.80;
    let mut pad = String::new();
    let mut i = 0.0;
    while i < initial {
        pad.push_str("&nbsp;");
        i += 1.0;
    }
    format!("{pad} {message}")
}

#[test]
fn popup_string_builders() {
    run_with(vec![], |st| async move {
        let mut cases: Vec<(String, String)> = Vec::new();
        let mut add = |e: &str, w: String| cases.push((e.to_string(), w));
        add("eq.popup_break()", "<br>".into());
        add("eq.popup_break(0)", String::new());
        add("eq.popup_break(3)", "<br><br><br>".into());
        add("eq.popup_indent()", "&nbsp;".repeat(8));
        add("eq.popup_indent(0)", String::new());
        add("eq.popup_indent(2)", "&nbsp;".repeat(16));
        add(
            "eq.popup_link(\"http://a\")",
            "<a href=\"http://a\">http://a</a>".into(),
        );
        add(
            "eq.popup_link(\"http://a\", \"here\")",
            "<a href=\"http://a\">here</a>".into(),
        );
        add("eq.popup_link(\"\", \"here\")", String::new());
        add("eq.popup_table(\"x\")", "<table>x</table>".into());
        add("eq.popup_table(\"\")", String::new());
        add("eq.popup_table_row(\"x\")", "<tr>x</tr>".into());
        add("eq.popup_table_row(\"\")", String::new());
        add("eq.popup_table_cell()", "<td></td>".into());
        add("eq.popup_table_cell(\"\")", "<td></td>".into());
        add("eq.popup_table_cell(\"x\")", "<td>x</td>".into());
        add(
            "eq.popup_color_message(\"black\", \"hi\")",
            "<c \"#000000\">hi</c>".into(),
        );
        add(
            "eq.popup_color_message(\"brown\", \"hi\")",
            "<c \"#804000\">hi</c>".into(),
        );
        add("eq.popup_color_message(\"Black\", \"hi\")", "hi".into());
        add("eq.popup_color_message(\"nope\", \"hi\")", "hi".into());
        add("eq.popup_color_message(\"\", \"hi\")", "hi".into());
        add("eq.popup_color_message(\"black\", \"\")", String::new());
        for m in [
            "hi",
            "a much longer line of text to center",
            "<b>tagged</b> text",
            "x",
        ] {
            add(&format!("eq.popup_center_message(\"{m}\")"), center(m));
        }
        add("eq.popup_center_message(\"\")", String::new());
        run_cases(&st, "Popupone", "", &cases).await;
    });
}
