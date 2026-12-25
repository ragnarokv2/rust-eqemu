use super::*;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

fn loot<'a>(character: &'a str, zone: &'a str, data: &'a [u8]) -> Record<'a> {
    Record {
        time: 1_764_806_400,
        type_id: 14,
        type_name: "Loot Item",
        account_id: 1,
        account: "acct",
        character_id: 12,
        character,
        guild_id: 3,
        guild: "The \"Guild\"",
        zone_id: 45,
        zone,
        zone_name: "The Qeynos Aqueduct System",
        instance_id: 0,
        position: [1.5, -2.0, 3.25, 128.0],
        data,
    }
}

fn death<'a>(character: &'a str) -> Record<'a> {
    Record {
        type_id: 31,
        type_name: "Death",
        ..loot(character, "qcat", b"{}")
    }
}

#[test]
fn the_type_name_becomes_one_word() {
    assert_eq!(kind_of("Loot Item"), "LOOT_ITEM");
    assert_eq!(kind_of("GM Command"), "GM_COMMAND");
    assert_eq!(kind_of("Killed NPC"), "KILLED_NPC");
    assert_eq!(
        kind_of(" Guild Tribute: Donate  Item "),
        "GUILD_TRIBUTE_DONATE_ITEM"
    );
    assert_eq!(kind_of(""), "");
}

#[test]
fn an_event_is_one_line_of_json_with_the_zones_body_inside() {
    let hub = Hub::new(10);
    assert_eq!(
        hub.publish(&loot(
            "Soandso",
            "qcat",
            br#"{"item_id":1001,"item_name":"Rusty Dagger"}"#
        )),
        1
    );
    // a body that is not JSON goes through as a string
    assert_eq!(hub.publish(&loot("Other", "qcat", b"plain \"text\"")), 2);
    // JSON over several lines becomes one line
    assert_eq!(
        hub.publish(&loot("Third", "qcat", b"{\n \"b\": 1,\n \"a\": 2\n}")),
        3
    );
    let all = hub.after(0, &Filter::default());
    assert_eq!(all.len(), 3);
    // the body keeps the order the zone wrote it in
    assert!(
        all[0]
            .json
            .ends_with(r#","data":{"item_id":1001,"item_name":"Rusty Dagger"}}"#),
        "{}",
        all[0].json
    );
    assert!(!all[2].json.contains('\n'), "{}", all[2].json);
    let v: serde_json::Value = serde_json::from_str(&all[2].json).unwrap();
    assert_eq!(
        (v["data"]["a"].as_i64(), v["data"]["b"].as_i64()),
        (Some(2), Some(1))
    );
    assert!(!all[0].json.contains('\n'));
    assert!(
        all[0].json.starts_with(
            r#"{"seq":1,"time":1764806400,"type":"LOOT_ITEM","type_id":14,"type_name":"Loot Item","#
        ),
        "{}",
        all[0].json
    );
    let v: serde_json::Value = serde_json::from_str(&all[0].json).unwrap();
    assert_eq!(v["character"], "Soandso");
    assert_eq!(v["guild"], "The \"Guild\"");
    assert_eq!(v["zone"], "qcat");
    assert_eq!(v["zone_name"], "The Qeynos Aqueduct System");
    assert_eq!(
        (v["x"].as_f64(), v["y"].as_f64(), v["heading"].as_f64()),
        (Some(1.5), Some(-2.0), Some(128.0))
    );
    assert_eq!(v["data"]["item_name"], "Rusty Dagger");
    let v: serde_json::Value = serde_json::from_str(&all[1].json).unwrap();
    assert_eq!(
        (v["seq"].as_u64(), v["data"].as_str()),
        (Some(2), Some("plain \"text\""))
    );
}

#[test]
fn the_ring_keeps_the_last_events_and_the_filters_pick_from_it() {
    let hub = Hub::new(3);
    for name in ["Aa", "Bb", "Cc", "Dd"] {
        hub.publish(&loot(name, "qcat", b"{}"));
    }
    hub.publish(&death("Dd"));
    let seqs = |since: u64, f: &Filter| -> Vec<u64> {
        hub.after(since, f).iter().map(|e| e.seq).collect()
    };
    let all = Filter::default();
    // five published, three kept
    assert_eq!(seqs(0, &all), [3, 4, 5]);
    assert_eq!(seqs(4, &all), [5]);
    assert_eq!(seqs(5, &all), [] as [u64; 0]);
    // a number this run has not reached is from an earlier run: everything
    assert_eq!(seqs(900, &all), [3, 4, 5]);
    let (f, since, limit) = parse_query("type=death,14&character=DD&zone=QCAT&since=2&limit=7");
    assert_eq!((since, limit), (Some(2), Some(7)));
    assert_eq!(f.types, ["DEATH", "14"]);
    assert_eq!(seqs(0, &f), [4, 5]);
    assert_eq!(seqs(0, &parse_query("type=DEATH").0), [5]);
    assert_eq!(seqs(0, &parse_query("type=14").0), [3, 4]);
    assert_eq!(seqs(0, &parse_query("character=cc").0), [3]);
    assert_eq!(seqs(0, &parse_query("zone=other").0), [] as [u64; 0]);
    // nothing asked, or asked badly: no filter
    assert_eq!(parse_query(""), (Filter::default(), None, None));
    assert_eq!(parse_query("type=&since=x&limit=").0, Filter::default());
    assert_eq!(
        parse_query("character=Two%20Words+More")
            .0
            .character
            .as_deref(),
        Some("two words more")
    );
    let (next, held, capacity, listeners, _) = hub.info();
    assert_eq!((next, held, capacity, listeners), (6, 3, 3, 0));
}

/// One request on a new connection; reads until `until` shows in the answer.
async fn get(
    addr: SocketAddr,
    path: &str,
    headers: &str,
    until: &str,
) -> (tokio::net::TcpStream, String) {
    let mut s = tokio::net::TcpStream::connect(addr).await.unwrap();
    s.write_all(format!("GET {path} HTTP/1.1\r\nHost: x\r\n{headers}\r\n").as_bytes())
        .await
        .unwrap();
    let text = read_until(&mut s, String::new(), until).await;
    (s, text)
}

async fn read_until(s: &mut tokio::net::TcpStream, mut text: String, until: &str) -> String {
    let mut buf = [0u8; 4096];
    while !text.contains(until) {
        let n = eq_clock::real::timeout(std::time::Duration::from_secs(5), s.read(&mut buf))
            .await
            .unwrap_or_else(|_| panic!("no {until:?} within 5 s in {text:?}"))
            .unwrap();
        assert!(n > 0, "the connection ended before {until:?}: {text:?}");
        text.push_str(&String::from_utf8_lossy(&buf[..n]));
    }
    text
}

#[tokio::test]
async fn the_pages_answer_with_json() {
    let hub = Hub::new(100);
    let (addr, _task) = serve(0, hub.clone()).await.unwrap();
    assert!(addr.ip().is_loopback());
    for name in ["Aa", "Bb", "Cc"] {
        hub.publish(&loot(name, "qcat", br#"{"item_id":7}"#));
    }
    hub.publish(&death("Bb"));
    let body = |text: &str| text.split_once("\r\n\r\n").unwrap().1.to_string();
    let (_, text) = get(
        addr,
        "/events/info",
        "Connection: close\r\n",
        "\"listeners\":0}",
    )
    .await;
    assert!(text.starts_with("HTTP/1.1 200"), "{text}");
    assert!(
        text.to_lowercase()
            .contains("content-type: application/json"),
        "{text}"
    );
    assert!(
        body(&text).contains("\"next_seq\":5,\"held\":4,\"capacity\":100,"),
        "{text}"
    );
    let (_, text) = get(
        addr,
        "/events/recent?limit=2",
        "Connection: close\r\n",
        "}]",
    )
    .await;
    let v: serde_json::Value = serde_json::from_str(
        body(&text)
            .trim_start_matches(|c: char| c != '[')
            .split("\r\n")
            .next()
            .unwrap(),
    )
    .unwrap();
    let seqs: Vec<u64> = v
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e["seq"].as_u64().unwrap())
        .collect();
    assert_eq!(seqs, [3, 4], "the newest two, oldest first");
    let (_, text) = get(
        addr,
        "/events/recent?character=bb&type=DEATH",
        "Connection: close\r\n",
        "}]",
    )
    .await;
    assert!(
        body(&text).contains("\"seq\":4,") && !body(&text).contains("\"seq\":2,"),
        "{text}"
    );
    let (_, text) = get(
        addr,
        "/events/recent?zone=nowhere",
        "Connection: close\r\n",
        "[]",
    )
    .await;
    assert!(text.starts_with("HTTP/1.1 200"), "{text}");
}

#[tokio::test]
async fn the_feed_sends_what_was_missed_and_then_each_event_as_it_comes() {
    let hub = Hub::new(100);
    let (addr, _task) = serve(0, hub.clone()).await.unwrap();
    hub.publish(&loot("Aa", "qcat", b"{}"));
    hub.publish(&death("Aa"));
    hub.publish(&loot("Bb", "qcat", b"{}"));

    // a reader without `since` starts at the present
    let (mut now, text) = get(addr, "/events", "", "\r\n\r\n").await;
    assert!(text.starts_with("HTTP/1.1 200"), "{text}");
    assert!(
        text.to_lowercase()
            .contains("content-type: text/event-stream"),
        "{text}"
    );
    // one that asks for everything after 1 gets 2 and 3 first
    let (mut all, text) = get(addr, "/events?since=1", "", "id: 3").await;
    assert!(
        text.contains("id: 2\n") && text.contains("data: {\"seq\":2,"),
        "{text}"
    );
    assert!(!text.contains("\"seq\":1,"), "{text}");
    // one that comes back after 2, as a browser does, and only wants loot
    let (mut loot_only, text) = get(
        addr,
        "/events?type=LOOT_ITEM&since=0",
        "Last-Event-ID: 2\r\n",
        "id: 3",
    )
    .await;
    assert!(
        !text.contains("\"seq\":1,") && !text.contains("\"seq\":2,"),
        "{text}"
    );

    while hub.info().3 < 3 {
        tokio::task::yield_now().await;
    }
    hub.publish(&death("Cc"));
    hub.publish(&loot("Cc", "qcat", b"{}"));
    let text = read_until(&mut now, String::new(), "id: 5").await;
    assert!(
        text.contains("id: 4\n") && !text.contains("id: 3\n"),
        "{text}"
    );
    let text = read_until(&mut all, String::new(), "id: 5").await;
    assert!(
        text.contains("data: {\"seq\":4,") && text.contains("\"type\":\"DEATH\""),
        "{text}"
    );
    let text = read_until(&mut loot_only, String::new(), "id: 5").await;
    assert!(!text.contains("id: 4\n"), "{text}");
}

#[tokio::test]
async fn a_reader_that_falls_behind_is_caught_up_from_the_ring() {
    let hub = Hub::new(5000);
    let (addr, _task) = serve(0, hub.clone()).await.unwrap();
    let (mut s, _) = get(addr, "/events", "", "\r\n\r\n").await;
    while hub.info().3 < 1 {
        tokio::task::yield_now().await;
    }
    // more at once than the live channel holds (1024): the reader's channel reports the loss
    for _ in 0..3000 {
        hub.publish(&death("Aa"));
    }
    let text = read_until(&mut s, String::new(), "id: 3000\n").await;
    let ids: Vec<u64> = text
        .lines()
        .filter_map(|l| l.strip_prefix("id: ").and_then(|n| n.trim().parse().ok()))
        .collect();
    assert_eq!(
        ids,
        (1..=3000).collect::<Vec<u64>>(),
        "each once and in order"
    );
}
