//! Tests of the zone list.

use super::*;

#[test]
fn uptime_text() {
    assert_eq!(ms_to_time(0), "Unknown");
    assert_eq!(ms_to_time(999), "999 Milliseconds");
    assert_eq!(ms_to_time(1000), "1 Second");
    assert_eq!(ms_to_time(61_000), "1 Minute and 1 Second");
    assert_eq!(ms_to_time(3_661_000), "1 Hour, 1 Minute, and 1 Second");
    assert_eq!(
        ms_to_time(90_061_000),
        "1 Day, 1 Hour, 1 Minute, and 1 Second"
    );
    assert_eq!(ms_to_time(7_200_000), "2 Hours");
}

#[test]
fn emote_layout() {
    // ServerEmoteMessage_Struct: to[64], guilddbid u32, minstatus i16, type u32, message
    let p = emote_packet(b"Bob", 7, 80, 15, b"hi");
    assert_eq!(p.len(), 74 + 3);
    assert_eq!(&p[..3], b"Bob");
    assert_eq!(&p[64..68], &7u32.to_le_bytes());
    assert_eq!(&p[68..70], &80i16.to_le_bytes());
    assert_eq!(&p[70..74], &15u32.to_le_bytes());
    assert_eq!(&p[74..], b"hi\0");
}
