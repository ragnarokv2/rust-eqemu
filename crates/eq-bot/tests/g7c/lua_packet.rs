//! `Packet` (lua_packet.cpp, gate G7): a player script builds a packet, writes every value type at the write
//! position and at an offset, moves the write position, reads the values back, and sets the two opcodes (upstream's
//! `SetOpcode` writes the bypass and `SetRawOpcode` the emu opcode); the scenario compares each answer with what
//! the C++ buffer holds (little endian, a string with its NUL, a fixed length string with a 32 bit length). Runs a
//! real stack (scratch tables); skips without `EQEMU_SERVER_DIR`.

use std::collections::HashMap;
use std::time::Duration;

use crate::common::*;
use mysql_async::prelude::Queryable;

/// (key, Lua expression, expected text)
const CASES: &[(&str, &str, &str)] = &[
    ("size", "p:GetSize()", "128"),
    (
        "opcode",
        "tostring(p:GetOpcode() == Opcode.AckPacket)",
        "true",
    ),
    ("rawop", "p:GetRawOpcode()", "0"),
    ("proto", "p:GetProtocolOpcode()", "0"),
    ("wpos0", "p:GetWritePosition()", "0"),
    // after the writes at the write position: 1 + 2 + 4 + 8 + 4 + 8 + 4 ("abc" and its NUL) + 4 + 3
    ("wpos1", "w:GetWritePosition()", "38"),
    ("i8", "w:ReadInt8(0)", "127"),
    ("i16", "w:ReadInt16(1)", "4660"),
    ("i32", "w:ReadInt32(3)", "16909060"),
    ("i64", "w:ReadInt64(7)", "1234567890123"),
    ("f32", "w:ReadFloat(15)", "1.5"),
    ("f64", "w:ReadDouble(19)", "2.25"),
    ("str", "w:ReadString(27)", "abc"),
    ("flen", "w:ReadInt32(31)", "3"),
    ("fstr", "w:ReadFixedLengthString(35, 3)", "xyz"),
    // a negative byte reads signed
    ("neg8", "w:ReadInt8(100)", "-1"),
    // the offset forms leave the write position alone
    ("o16", "o:ReadInt16(64)", "7919"),
    ("o64", "o:ReadInt64(72)", "-2"),
    ("of32", "o:ReadFloat(80)", "-0.5"),
    ("of64", "o:ReadDouble(88)", "3.125"),
    ("ostr", "o:ReadString(100)", "hello"),
    (
        "ofix",
        "table.concat({o:ReadFixedLengthString(108, 4):byte(1, 4)}, ',')",
        "97,98,0,0",
    ),
    ("owpos", "o:GetWritePosition()", "0"),
    // SetWritePosition: the next write lands there
    (
        "setw",
        "s:GetWritePosition() .. ',' .. s:ReadInt8(0)",
        "1,5",
    ),
    // the opcodes: SetOpcode is the wire (bypass) opcode, SetRawOpcode the emu one
    (
        "setop",
        "q:GetRawOpcode() .. ',' .. tostring(q:GetOpcode() == Opcode.Emote)",
        "77,true",
    ),
    // a raw packet has the wire opcode and no emu opcode
    ("raw", "r:GetRawOpcode() .. ',' .. r:GetOpcode()", "300,0"),
    // a read past the end answers 0, a null packet answers its defaults
    ("past", "p:ReadInt32(126) .. ',' .. p:ReadInt32(500)", "0,0"),
    (
        "null",
        "tostring(n.valid) .. ',' .. tostring(n.null) .. ',' .. n:GetSize() .. ',' .. n:GetOpcode()",
        "false,true,0,0",
    ),
];

#[test]
fn group7c_packet_methods() {
    let qdir = std::env::temp_dir().join(format!("eq-bot-quests-{}", std::process::id()));
    let global = qdir.join("quests").join("global");
    std::fs::create_dir_all(&global).unwrap();
    run_with(vec![], |st| async move {
        let p = st.prefix.clone();
        let mut script = String::from(
            "local function rec(k, f)\n  local ok, v = pcall(f)\n  eq.set_data('g7c:n' .. k, ok and tostring(v) or ('ERR ' .. tostring(v)))\nend\nfunction event_command(e)\n  if e.command == 'g7cpk' then\n",
        );
        script += "    local p = Packet(Opcode.AckPacket, 128)\n    local w = Packet(Opcode.AckPacket, 128)\n    w:WriteInt8(127)\n    w:WriteInt16(0x1234)\n    w:WriteInt32(0x01020304)\n    w:WriteInt64(1234567890123)\n    w:WriteFloat(1.5)\n    w:WriteDouble(2.25)\n    w:WriteString('abc')\n    w:WriteFixedLengthString('xyz')\n    w:WriteInt8(100, 255)\n";
        script += "    local o = Packet(Opcode.AckPacket, 128)\n    o:WriteInt16(64, 7919)\n    o:WriteInt64(72, -2)\n    o:WriteFloat(80, -0.5)\n    o:WriteDouble(88, 3.125)\n    o:WriteString(100, 'hello')\n    o:WriteFixedLengthString(108, 'ab', 4)\n";
        script += "    local s = Packet(Opcode.AckPacket, 16)\n    s:WriteInt32(99)\n    s:SetWritePosition(0)\n    s:WriteInt8(5)\n";
        script += "    local q = Packet(Opcode.AckPacket, 8)\n    q:SetOpcode(77)\n    q:SetRawOpcode(Opcode.Emote)\n";
        script += "    local r = Packet(300, 8, true)\n    local n = Packet()\n";
        for (k, expr, _) in CASES {
            script += &format!("    rec('{k}', function() return {expr} end)\n");
        }
        script += "    eq.set_data('g7c:done', '1')\n  end\nend\n";
        std::fs::write(global.join("global_player.lua"), script).unwrap();
        eq_bot::time::sleep(Duration::from_millis(3000)).await;
        let mut bot = st.new_character("packbot", "Packbot").await;
        st.enter(&mut bot, "Packbot").await;
        bot.say("#g7cpk");
        let mut c = st.conn().await;
        let mut have: HashMap<String, String> = HashMap::new();
        for _ in 0..100 {
            let rows: Vec<(String, String)> = c
                .query(format!(
                    "SELECT `key`, `value` FROM {p}data_buckets WHERE `key` LIKE '%g7c:%'"
                ))
                .await
                .unwrap();
            have = rows
                .into_iter()
                .map(|(k, v)| (k.rsplit("g7c:").next().unwrap().to_string(), v))
                .collect();
            if have.contains_key("done") {
                break;
            }
            eq_bot::time::sleep(Duration::from_millis(300)).await;
        }
        assert!(have.contains_key("done"), "the script never finished");
        let bad: Vec<String> = CASES
            .iter()
            .filter_map(|(k, expr, want)| {
                let got = have.get(&format!("n{k}")).cloned().unwrap_or_default();
                (got != *want).then(|| format!("{expr}: want {want:?} got {got:?}"))
            })
            .collect();
        assert!(bad.is_empty(), "{} wrong: {:#?}", bad.len(), bad);
        let _ = std::fs::remove_file(global.join("global_player.lua"));
    });
}
