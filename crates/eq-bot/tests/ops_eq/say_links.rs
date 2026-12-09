//! `eq.say_link` / `eq.silent_say_link` / `eq.item_link` against `Saylink::Create` and `SayLinkEngine`
//! (common/say_link.cpp): a link is 0x12, a 56 character RoF2 body, the text and 0x12; the body of a quest say
//! link names the proxy item 0xFFFFF and puts the saylink id in the first augment slot (the second for a silent
//! link); the phrase is saved once in `saylink` and the same id comes back for the same phrase; the link text is
//! the phrase, or the third argument. An item link names the item and its name is the text. The links are built in
//! the connect event, parsed in a second one and compared with the `saylink` rows afterwards. Runs a real stack;
//! skips without `EQEMU_SERVER_DIR`.

use crate::common::*;
use crate::harness::run_phased;
use mysql_async::prelude::Queryable;

const PARSE: &str = "local function parts(l) return string.format('%d|%s|%s|%s|%s|%d', #l, l:sub(2, 2), l:sub(3, 7), l:sub(8, 12), l:sub(13, 17), #l) end";

#[test]
fn say_links_and_item_links() {
    let tweaks =
        vec!["INSERT IGNORE INTO {p}items SELECT * FROM items WHERE id = 1001".to_string()];
    run_with(tweaks, |st| async move {
        let p = st.prefix.clone();
        let prelude = format!(
            "{PARSE}\nlocal function body(l) return l:sub(2, 57), l:sub(58, #l - 1), l:byte(1), l:byte(#l) end"
        );
        let setup = [
            "local function put(k, l) local b, t, f, s = body(l) eq.set_data('oe:' .. k, b:sub(1, 1) .. '/' .. b:sub(2, 6) .. '/' .. b:sub(7, 11) .. '/' .. b:sub(12, 16) .. '/' .. #b .. '/' .. t .. '/' .. f .. '/' .. s) end",
            "put('la', eq.say_link('oe link a'))",
            "put('lb', eq.silent_say_link('oe link b'))",
            "put('lc', eq.say_link('oe link a', false, 'shown text'))",
            "put('ld', eq.say_link('oe link a'))",
            "put('li', eq.item_link(1001))",
        ];
        let cases: Vec<(String, String)> =
            [("eq.get_data('oe:la') == eq.get_data('oe:ld')", "true")]
                .iter()
                .map(|(e, w)| (e.to_string(), w.to_string()))
                .collect();
        run_phased(&st, "Linkone", &prelude, &setup, &cases).await;
        let mut c = st.conn().await;
        let get = |k: &'static str| {
            format!("SELECT `value` FROM {p}data_buckets WHERE `key` LIKE '%oe:{k}' LIMIT 1")
        };
        let la: String = c.query_first(get("la")).await.unwrap().unwrap();
        let lb: String = c.query_first(get("lb")).await.unwrap().unwrap();
        let lc: String = c.query_first(get("lc")).await.unwrap().unwrap();
        let li: String = c.query_first(get("li")).await.unwrap().unwrap();
        let id_of = |phrase: &str| format!("SELECT id FROM {p}saylink WHERE phrase = '{phrase}'");
        let a: i64 = c
            .query_first(id_of("oe link a"))
            .await
            .unwrap()
            .expect("phrase a saved");
        let b: i64 = c
            .query_first(id_of("oe link b"))
            .await
            .unwrap()
            .expect("phrase b saved");
        let n: i64 = c
            .query_first(format!(
                "SELECT COUNT(*) FROM {p}saylink WHERE phrase = 'oe link a'"
            ))
            .await
            .unwrap()
            .unwrap();
        assert_eq!(n, 1, "the phrase is saved once");
        // action 0, proxy item 0xFFFFF, then the augment slots; the byte 18 (0x12) before and after
        assert_eq!(la, format!("0/FFFFF/{a:05X}/00000/56/oe link a/18/18"));
        assert_eq!(lb, format!("0/FFFFF/00000/{b:05X}/56/oe link b/18/18"));
        assert_eq!(lc, format!("0/FFFFF/{a:05X}/00000/56/shown text/18/18"));
        // the item link: the item id, no augments, the item's name
        let name: String = c
            .query_first(format!("SELECT name FROM {p}items WHERE id = 1001"))
            .await
            .unwrap()
            .unwrap();
        assert_eq!(li, format!("0/003E9/00000/00000/56/{name}/18/18"));
    });
}
