//! DialogueWindow::Render (zone/dialogue_window.cpp): a quest's markdown becomes an OP_OnLevelMessage
//! popup (Client::SendFullPopup), with the response bookkeeping kept in entity variables.
//!
//! The text is the client's Latin-1 text decoded one char per byte, so char positions are the C++
//! byte positions. Kept from the C++: a color tag that is not in the table stays in the text and
//! stops the tag pass at the first one (the pass looks at the first `{..}` only), and the
//! wintype/popupid/secondresponseid values end at the next space.
//! Different from the C++: saylinks in the markdown stay plain `[text]` here, and a `]`
//! before a `[` (which makes the C++ loop forever) ends the bracket search.
//! The response to the popup (OP_PopupResponse) is `handle_popup_response` (ops_b.rs): a button says its stored response.

use crate::Server;
use crate::dialogue_tables::{ANIMATIONS, HTML_COLORS};
use crate::strings;
use crate::worldserver::chat;

const RESPONSE_ONE_KEY: &str = "diawind_npc_response_one";
const RESPONSE_TWO_KEY: &str = "diawind_npc_response_two";
const POPUPID_DIAWIND_ONE: u32 = 99999;
const POPUPID_DIAWIND_TWO: u32 = 100000;
/// RoF2 SAY_LINK_BODY_SIZE
const SAY_LINK_BODY_SIZE: usize = 56;

/// Strings::FindReplace
fn find_replace(s: &mut String, search: &str, replace: &str) {
    if search.is_empty() || !s.contains(search) {
        return;
    }
    *s = s.replace(search, replace);
}

/// Strings::Split
fn split(s: &str, delim: &str) -> Vec<String> {
    s.split(delim).map(str::to_string).collect()
}

/// Strings::GetBetween (a missing start gives "")
fn get_between(s: &str, start: &str, stop: &str) -> String {
    if !s.contains(start) && !s.contains(stop) {
        return String::new();
    }
    let first = split(s, start);
    let Some(rest) = first.get(1) else {
        return String::new();
    };
    split(rest, stop).swap_remove(0)
}

fn trim(s: &str) -> String {
    s.trim_matches([' ', '\u{c}', '\n', '\r', '\t', '\u{b}'])
        .to_string()
}

/// The value after `key` up to the next space (the end of the text when it is one char long),
/// and the text with `key value` cut out: the wintype / popupid / secondresponseid options.
fn option(markdown: &str, output: &mut String, key: &str) -> Option<String> {
    if !markdown.contains(key) {
        return None;
    }
    let first = split(output, key);
    let after = first.get(1).cloned().unwrap_or_default();
    let mut value = split(&after, " ").swap_remove(0);
    if after.chars().count() == 1 {
        value = after;
    }
    find_replace(output, &format!("{key}{value}"), "");
    Some(value)
}

fn number_or_zero(s: &str) -> u32 {
    if strings::is_number(s) {
        strings::to_int(s) as u32
    } else {
        0
    }
}

/// What Render sends and does, apart from reading the client.
#[derive(Debug, Default, PartialEq)]
pub struct Rendered {
    pub title: String,
    pub text: String,
    pub popup_id: u32,
    pub negative_id: u32,
    pub window_type: u32,
    pub expire_seconds: u32,
    pub button_one: String,
    pub button_two: String,
    /// (entity variable, value) in the order they are set
    pub vars: Vec<(&'static str, String)>,
    /// animations of the speaking NPC, in order
    pub animations: Vec<i32>,
    /// chat lines for the client
    pub messages: Vec<String>,
}

/// DialogueWindow::Render without the client: `greet` is the random pick of the default
/// animation (used when the markdown names none and the rule is on).
pub fn render(
    markdown: &str,
    client_name: &str,
    target_name: &str,
    greet: Option<usize>,
) -> Rendered {
    let mut r = Rendered {
        popup_id: POPUPID_DIAWIND_ONE,
        negative_id: POPUPID_DIAWIND_TWO,
        ..Default::default()
    };
    let mut output = markdown.to_string();
    r.vars.push((RESPONSE_ONE_KEY, String::new()));
    r.vars.push((RESPONSE_TWO_KEY, String::new()));

    for (k, v) in [
        ("~", "</c>"),
        ("{y}", "<c \"#CCFF33\">"),
        ("{lb}", "<c \"#00FFFF\">"),
        ("{r}", "<c \"#FF0000\">"),
        ("{g}", "<c \"#00FF00\">"),
        ("{gold}", "<c \"#FFFF66\">"),
        ("{orange}", "<c \"#FFA500\">"),
        ("{gray}", "<c \"#808080\">"),
        ("{tan}", "<c \"#daa520\">"),
        ("{bullet}", "•"),
        ("{name}", client_name),
        (
            "{linebreak}",
            "--------------------------------------------------------------------",
        ),
        ("{rowpad}", "<tr><td>{tdpad}<\"td><td>{tdpad}<\"td><\"tr>"),
        ("{tdpad}", "----------------------"),
        ("{in}", "&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;&nbsp;"),
    ] {
        find_replace(&mut output, k, v);
    }

    let mysterious = markdown.contains("{mysterious}");
    if mysterious {
        find_replace(&mut output, "{mysterious}", "");
    }
    let noquotes = markdown.contains("noquotes");
    if noquotes {
        find_replace(&mut output, "noquotes", "");
    }
    let nobracket = markdown.contains("nobracket");
    if nobracket {
        find_replace(&mut output, "nobracket", "");
    }
    let hiddenresponse = markdown.contains("hiddenresponse");
    if hiddenresponse {
        find_replace(&mut output, "hiddenresponse", "");
    }

    // animations: "+name+" or "+number+"
    let animation = get_between(&output, "+", "+");
    if !animation.is_empty() {
        let mut found = false;
        if strings::is_number(&animation) {
            r.animations.push(strings::to_int(&animation));
            found = true;
        } else {
            let lower = animation.to_lowercase();
            for (name, id) in ANIMATIONS {
                if name.contains(lower.as_str()) {
                    r.animations.push(*id);
                    found = true;
                }
            }
        }
        if found {
            find_replace(&mut output, &format!("+{animation}+"), "");
        }
    }
    if animation.is_empty()
        && let Some(i) = greet
    {
        // wave, nodyes, point, salute, tapfoot, bowto
        r.animations.push([29, 48, 64, 67, 69, 70][i.min(5)]);
    }

    // window expire time: "=seconds="
    let expire = get_between(&output, "=", "=");
    if !expire.is_empty() {
        find_replace(&mut output, &format!("={expire}="), "");
        if strings::is_number(&expire) {
            r.expire_seconds = strings::to_int(&expire) as u32;
        }
    }

    let wintype = option(markdown, &mut output, "wintype:").unwrap_or_default();
    if let Some(p) = option(markdown, &mut output, "popupid:")
        && !p.is_empty()
    {
        r.popup_id = number_or_zero(&p);
    }
    if let Some(p) = option(markdown, &mut output, "secondresponseid:")
        && !p.is_empty()
    {
        r.negative_id = number_or_zero(&p);
    }

    // button names
    if markdown.contains("{button_one:") && markdown.contains("{button_two:") {
        let one = get_between(&output, "{button_one:", "}");
        if !one.is_empty() {
            find_replace(&mut output, &format!("{{button_one:{one}}}"), "");
            r.button_one = trim(&one);
        }
        let two = get_between(&output, "{button_two:", "}");
        if !two.is_empty() {
            find_replace(&mut output, &format!("{{button_two:{two}}}"), "");
            r.button_two = trim(&two);
        }
    }

    // bracket responses
    let mut responses: Vec<String> = vec![];
    let mut bracket_responses: Vec<String> = vec![];
    if markdown.contains('[') && markdown.contains(']') {
        // saylinks in the text are cut back to their text: [<link>text<link>] becomes [text]
        let mut strip = output.clone();
        let mut replacements: Vec<(String, String)> = vec![];
        while strip.contains('[') && strip.contains(']') {
            let msg = get_between(&strip, "[", "]");
            let chars: Vec<char> = msg.chars().collect();
            let open = chars.iter().position(|&c| c == '\u{12}');
            let close = chars.iter().rposition(|&c| c == '\u{12}');
            if let (Some(o), Some(c)) = (open, close)
                && o != c
                && chars.len() - o > SAY_LINK_BODY_SIZE
            {
                let text: String = chars.iter().skip(SAY_LINK_BODY_SIZE + 1).collect();
                replacements.push((msg.clone(), text));
            }
            let before = strip.len();
            find_replace(&mut strip, &format!("[{msg}]"), "");
            if strip.len() == before {
                break;
            }
        }
        for (from, to) in replacements {
            let mut t = to;
            t.pop();
            find_replace(&mut output, &from, &t);
        }
        let mut content = output.clone();
        let mut index = 0;
        while content.contains('[') && content.contains(']') {
            let msg = get_between(&content, "[", "]");
            responses.push(msg.clone());
            find_replace(&mut content, &format!("[{msg}]"), "");
            if index > 100 {
                break;
            }
            index += 1;
        }
    }
    if responses.len() > 1 {
        bracket_responses = responses.iter().map(|x| format!("[{x}]")).collect();
    }

    if !r.button_one.is_empty() && !r.button_two.is_empty() {
        r.vars.push((RESPONSE_ONE_KEY, r.button_one.clone()));
        r.vars.push((RESPONSE_TWO_KEY, r.button_two.clone()));
    }

    // silent responses: "[text>" or the one bracket
    let mut silent = String::new();
    if responses.is_empty() && markdown.contains('[') && markdown.contains('>') {
        silent = get_between(&output, "[", ">");
        r.vars.push((RESPONSE_ONE_KEY, silent.clone()));
        find_replace(&mut output, &format!("[{silent}>"), "");
    } else if let Some(first) = responses.first() {
        silent = first.clone();
        r.vars.push((RESPONSE_ONE_KEY, silent.clone()));
        find_replace(&mut output, &format!("[{silent}]"), "");
    }
    if nobracket {
        find_replace(&mut output, "[", "");
        find_replace(&mut output, "]", "");
    }

    // title
    let mut speaking = format!("{target_name} says");
    if mysterious {
        speaking = "A Mysterious Voice says".into();
    }
    let mut title = String::new();
    if markdown.contains("{title:") {
        let t = get_between(&output, "{title:", "}");
        if !t.is_empty() {
            find_replace(&mut output, &format!("{{title:{t}}}"), "");
            title = trim(&t);
        }
    }
    if title.is_empty() {
        title = format!("Dialogue [{speaking}]");
    }
    let quote = if noquotes { "" } else { "'" };

    r.window_type = number_or_zero(&wintype);
    let button = if r.window_type == 1 { "Yes" } else { "OK" };
    let mut click = format!("<c \"#F07F00\">Click [{button}] to continue...</c>");
    if r.expire_seconds > 0 {
        click = format!(
            "<c \"#F07F00\">This message will disappear in {} second(s)...</c>",
            r.expire_seconds
        );
    }
    if !silent.is_empty() {
        click = format!("<c \"#F07F00\">Click [{button}] to respond with [{silent}]...</c>");
    }
    if !r.button_one.is_empty() && !r.button_two.is_empty() {
        click = format!(
            "<c \"#F07F00\">Click [{0}] to respond with [{0}]...<br>Click [{1}] to respond with [{1}]...</c>",
            r.button_one, r.button_two
        );
    }

    // color tags: only the first {..} is looked at each pass
    if markdown.contains('{') && markdown.contains('}') {
        let mut index = 0;
        while output.contains('{') && output.contains('}') {
            let tag = get_between(&output, "{", "}");
            for (name, color) in HTML_COLORS {
                if tag.contains(name) {
                    find_replace(
                        &mut output,
                        &format!("{{{name}}}"),
                        &format!("<c \"{color}\">"),
                    );
                }
            }
            if index > 100 {
                break;
            }
            index += 1;
        }
    }

    r.text = if hiddenresponse {
        format!("{quote}{}{quote}", trim(&output))
    } else {
        format!("{quote}{}{quote} <br><br> {click}", trim(&output))
    };
    r.title = title;
    if !bracket_responses.is_empty() {
        r.messages
            .push(" --- Select Response from Options --- ".into());
        r.messages.push(bracket_responses.join(" "));
    }
    r
}

/// Client::SendFullPopup: OP_OnLevelMessage (the emu struct, 4294 bytes); None when a text is too long.
pub fn popup_packet(r: &Rendered) -> Option<Vec<u8>> {
    let title = eq_db_repos::latin1_encode(&r.title);
    let text = eq_db_repos::latin1_encode(&r.text);
    let b0 = eq_db_repos::latin1_encode(&r.button_one);
    let b1 = eq_db_repos::latin1_encode(&r.button_two);
    if text.len() > 4095 || title.len() > 127 || b0.len() > 24 || b1.len() > 24 {
        return None;
    }
    let mut b = vec![0u8; 4294];
    b[..title.len()].copy_from_slice(&title);
    b[128..128 + text.len()].copy_from_slice(&text);
    b[4224..4228].copy_from_slice(&r.window_type.to_le_bytes());
    let duration = if r.expire_seconds > 0 {
        r.expire_seconds.wrapping_mul(1000) // uint32 arithmetic, as the C++
    } else {
        0xffff_ffff
    };
    b[4228..4232].copy_from_slice(&duration.to_le_bytes());
    b[4232..4236].copy_from_slice(&r.popup_id.to_le_bytes());
    b[4236..4240].copy_from_slice(&r.negative_id.to_le_bytes());
    // SoundControls (4240) stays 0
    b[4244..4244 + b0.len()].copy_from_slice(&b0);
    b[4269..4269 + b1.len()].copy_from_slice(&b1);
    Some(b)
}

impl Server {
    /// DialogueWindow::Render(client, markdown)
    pub(crate) fn dialogue_window(&mut self, id: u16, markdown: &str) {
        let Some(c) = self.entity.clients.get(&id) else {
            return;
        };
        if !c.data_loaded {
            return;
        }
        let target = c
            .combat
            .target
            .filter(|t| self.entity.clients.contains_key(t) || self.entity.npcs.contains_key(t))
            .unwrap_or(id);
        let client_name = eq_db_repos::latin1_decode(&self.clean_name(id));
        let target_name = eq_db_repos::latin1_decode(&self.clean_name(target));
        let greet = if self.rules.b("Chat:DialogueWindowAnimatesNPCsIfNoneSet") {
            self.zone
                .as_mut()
                .map(|z| z.spawns.random.roll0(5) as usize)
        } else {
            None
        };
        let r = render(markdown, &client_name, &target_name, greet);
        for (k, v) in &r.vars {
            self.quest_prox
                .npc_vars
                .insert((id, (*k).to_string()), v.clone());
        }
        for a in &r.animations {
            self.do_anim(target, *a as u8);
        }
        if let Some(p) = popup_packet(&r)
            && let Some(c) = self.cl(id)
        {
            c.queue(eq_rof2::ops::OP_OnLevelMessage, p);
        }
        if let Some(c) = self.cl(id) {
            for m in &r.messages {
                c.message(chat::WHITE, m);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plain_text_gets_quotes_the_click_line_and_a_title() {
        let r = render("Hello {name}.", "Bob", "Guard", None);
        assert_eq!(r.title, "Dialogue [Guard says]");
        assert_eq!(
            r.text,
            "'Hello Bob.' <br><br> <c \"#F07F00\">Click [OK] to continue...</c>"
        );
        assert_eq!((r.popup_id, r.negative_id), (99999, 100000));
        assert_eq!(r.vars.len(), 2);
    }

    #[test]
    fn options_and_responses_are_cut_out_of_the_text() {
        let r = render(
            "{title:Hi there} wintype:1 popupid:5 =20= +wave+ Take [this>",
            "Bob",
            "Guard",
            None,
        );
        assert_eq!(r.title, "Hi there");
        assert_eq!((r.window_type, r.popup_id, r.expire_seconds), (1, 5, 20));
        assert!(r.animations.contains(&29), "{:?}", r.animations);
        assert!(
            !r.text
                .contains("This message will disappear in 20 second(s)")
        );
        // a silent response wins over the timer line
        assert!(
            r.text.contains("Click [Yes] to respond with [this]"),
            "{}",
            r.text
        );
        assert!(r.vars.contains(&(RESPONSE_ONE_KEY, "this".to_string())));
        assert!(!r.text.contains("wintype") && !r.text.contains("+wave+"));
    }

    #[test]
    fn several_brackets_become_a_choice_line_and_the_first_is_the_response() {
        let r = render("Pick [one] or [two].", "Bob", "Guard", None);
        assert_eq!(
            r.messages,
            vec![" --- Select Response from Options --- ", "[one] [two]"]
        );
        assert!(r.vars.contains(&(RESPONSE_ONE_KEY, "one".to_string())));
        let r = render(
            "x {button_one:Yes!} {button_two: No } y",
            "Bob",
            "Guard",
            None,
        );
        assert_eq!(
            (r.button_one.as_str(), r.button_two.as_str()),
            ("Yes!", "No")
        );
        assert!(
            r.text
                .contains("Click [Yes!] to respond with [Yes!]...<br>Click [No]")
        );
    }

    #[test]
    fn color_tags_and_flags() {
        let r = render(
            "{cyan}hi~ noquotes hiddenresponse {mysterious}",
            "Bob",
            "Guard",
            None,
        );
        assert_eq!(r.text, "<c \"#00FFFF\">hi</c>");
        assert_eq!(r.title, "Dialogue [A Mysterious Voice says]");
        // an unknown first tag stops the pass: the later known one stays
        let r = render("{nope} {cyan}", "Bob", "Guard", None);
        assert!(r.text.contains("{cyan}"));
        // a stray ] before [ must not hang
        let _ = render("]a[", "Bob", "Guard", None);
    }

    #[test]
    fn the_popup_packet_is_the_emu_struct() {
        let r = render("Hi", "Bob", "Guard", None);
        let p = popup_packet(&r).unwrap();
        assert_eq!(p.len(), 4294);
        assert!(p[128..].starts_with(b"'Hi'"));
        assert_eq!(
            u32::from_le_bytes(p[4228..4232].try_into().unwrap()),
            0xffff_ffff
        );
        let long = Rendered {
            text: "x".repeat(4096),
            ..Default::default()
        };
        assert!(popup_packet(&long).is_none());
    }

    /// A popup that expires after 5 million seconds does not overflow the millisecond count (found by the
    /// zone fuzz of the quest engine: uint32 arithmetic in the C++).
    #[test]
    fn a_popup_with_a_huge_expiry_is_a_packet_not_a_panic() {
        let r = Rendered {
            expire_seconds: u32::MAX,
            ..Default::default()
        };
        assert!(popup_packet(&r).is_some());
    }
}
