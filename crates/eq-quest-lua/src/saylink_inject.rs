//! `EQ::SayLinkEngine::InjectSaylinksIfNotExist` (common/say_link.cpp): `[text]` in a message
//! becomes a saylink, gated by `Chat:AutoInjectSaylinksToSay` (Mob:Say) and
//! `Chat:AutoInjectSaylinksToClientMessage` (Mob:Message, EntityList:MessageClose).

use crate::host::{DataCall, QuestHost};

/// Rule on and no brackets: the text itself; otherwise the injected text. A missing rule is off.
pub(crate) fn inject_if(host: &dyn QuestHost, rule: &str, msg: String) -> String {
    let on = host
        .rule(rule)
        .is_some_and(|v| v == "1" || v.eq_ignore_ascii_case("true"));
    if !on || !msg.contains('[') {
        return msg;
    }
    inject(&msg, |phrase| {
        host.data_call(DataCall::Saylink {
            phrase: phrase.to_string(),
            silent: false,
            link_name: phrase.to_string(),
        })
        .unwrap_or_else(|| phrase.to_string())
    })
}

/// The C++ state machine, byte for byte: `create(text)` is `Saylink::Create(text)`. Quirks kept:
/// a `[` that is never closed drops the text after it, and a space right inside either bracket
/// ends the attempt (the text stays as typed).
pub(crate) fn inject(msg: &str, mut create: impl FnMut(&str) -> String) -> String {
    let b = msg.as_bytes();
    let mut out: Vec<u8> = Vec::with_capacity(b.len());
    let (mut in_bracket, mut in_link) = (false, false);
    let mut start = 0;
    for (i, &c) in b.iter().enumerate() {
        let abort_space =
            in_bracket && c == b' ' && (b[i - 1] == b'[' || b.get(i + 1) == Some(&b']'));
        if in_bracket && (c == b'[' || c == 0x12 || abort_space) {
            out.extend_from_slice(&b[start..i]);
            in_bracket = false;
        } else if in_bracket && c == b']' {
            if i != start {
                out.extend_from_slice(create(&msg[start..i]).as_bytes());
            }
            in_bracket = false;
        }
        if !in_bracket {
            out.push(c);
        }
        if c == b'[' && !in_link {
            start = i + 1;
            in_bracket = true;
        } else if c == 0x12 {
            in_link = !in_link;
        }
    }
    // the cuts are at ASCII bytes of a str and `create` returns text
    String::from_utf8(out).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::inject;

    fn t(s: &str) -> String {
        inject(s, |p| format!("<{p}>"))
    }

    #[test]
    fn brackets_become_links_like_the_cpp() {
        assert_eq!(t("plain"), "plain");
        assert_eq!(
            t("Hail, [Friend]! [two words] done"),
            "Hail, [<Friend>]! [<two words>] done"
        );
        // empty brackets and spaces touching a bracket are left alone
        assert_eq!(t("a [] b"), "a [] b");
        assert_eq!(t("a [ x] b [y ] c"), "a [ x] b [y ] c");
        // a nested [ restarts: the outer text is kept as typed
        assert_eq!(t("[a [b] c"), "[a [<b>] c");
        // an existing link (0x12 delimited) is not touched, nor is a [ inside it
        assert_eq!(t("\u{12}0abc[x]\u{12} [y]"), "\u{12}0abc[x]\u{12} [<y>]");
        assert_eq!(t("[a\u{12}b\u{12}]"), "[a\u{12}b\u{12}]");
        // C++ quirk: an unclosed [ drops the rest of the text
        assert_eq!(t("Hello [abc"), "Hello [");
        // multibyte text around and inside
        assert_eq!(t("é [é] é"), "é [<é>] é");
    }
}
