//! `Lua_Packet` and the `Opcode` constants (zone/lua_packet.cpp): a script builds an application packet
//! byte by byte and `Client:QueuePacket` sends it; `event_unhandled_opcode` hands a script the packet
//! the zone had no handler for.
//!
//! The packet a script holds is its own copy: the C++ wraps the zone's packet in the event without
//! copying it, but nothing reads that packet after the event. A write past the end of the buffer, which
//! the C++ does without a check for the forms without an offset, leaves the buffer as it is here; the
//! write position still moves, as it does there.

use mlua::{AnyUserData, Lua, Table, UserData, UserDataMethods, Value, Variadic};

use crate::bindings::Ent;
use crate::host::HostAction;

/// The largest buffer a script may ask for. The C++ has no limit (`Packet(op, -1)` asks for 4 GB there).
const MAX_SIZE: i64 = 1 << 20;

/// `EQApplicationPacket` as a script sees it.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Data {
    /// the emu opcode (`GetOpcode`, written by `SetRawOpcode`: upstream's names are crossed)
    pub opcode: u16,
    /// the opcode bypass: when not 0, the opcode sent on the wire (`GetRawOpcode`, `SetOpcode`)
    pub bypass: u16,
    /// the wire opcode a received packet came with (0 for a packet a script made)
    pub protocol: u16,
    pub buf: Vec<u8>,
    pub wpos: usize,
}

impl Data {
    /// `b` at `at` when all of it is inside the buffer
    fn put(&mut self, at: i64, b: &[u8]) -> bool {
        let Some(range) = usize::try_from(at)
            .ok()
            .and_then(|at| Some(at..at.checked_add(b.len())?))
            .filter(|r| r.end <= self.buf.len())
        else {
            return false;
        };
        self.buf[range].copy_from_slice(b);
        true
    }

    /// `b` at the write position, which moves past it
    fn push(&mut self, b: &[u8]) {
        self.put(self.wpos as i64, b);
        self.wpos = self.wpos.saturating_add(b.len());
    }

    fn get<const N: usize>(&self, at: i64) -> Option<[u8; N]> {
        let at = usize::try_from(at).ok()?;
        self.buf.get(at..at.checked_add(N)?)?.try_into().ok()
    }
}

/// `Lua_Packet`; `None` is the null object of `Packet()`: every call answers its default.
pub(crate) struct Packet(pub(crate) Option<Data>);

/// luabind's `int` / `int64` argument
fn int(v: &Value) -> i64 {
    match v {
        Value::Integer(i) => *i,
        Value::Number(n) => *n as i64,
        Value::Boolean(b) => i64::from(*b),
        Value::String(s) => s
            .to_str()
            .ok()
            .and_then(|s| s.trim().parse::<f64>().ok())
            .map_or(0, |n| n as i64),
        _ => 0,
    }
}

fn real(v: &Value) -> f64 {
    match v {
        Value::Integer(i) => *i as f64,
        Value::Number(n) => *n,
        Value::String(s) => s
            .to_str()
            .ok()
            .and_then(|s| s.trim().parse().ok())
            .unwrap_or(0.0),
        _ => 0.0,
    }
}

/// luabind's `std::string` argument: the bytes of the Lua string
fn bytes(v: &Value) -> Vec<u8> {
    match v {
        Value::String(s) => s.as_bytes().to_vec(),
        Value::Integer(i) => i.to_string().into_bytes(),
        Value::Number(n) => n.to_string().into_bytes(),
        _ => Vec::new(),
    }
}

fn no_overload(method: &str) -> mlua::Error {
    mlua::Error::runtime(format!("No matching overload found for Packet:{method}"))
}

/// `Write*(value)` at the write position and `Write*(offset, value)`
fn write<const N: usize>(
    p: &mut Packet,
    method: &str,
    a: &[Value],
    enc: impl Fn(&Value) -> [u8; N],
) -> mlua::Result<()> {
    match (p.0.as_mut(), a) {
        (_, [] | [_, _, _, ..]) => return Err(no_overload(method)),
        (None, _) => {}
        (Some(d), [value]) => d.push(&enc(value)),
        (Some(d), [offset, value, ..]) => {
            d.put(int(offset), &enc(value));
        }
    }
    Ok(())
}

fn read<const N: usize, R: Default>(p: &Packet, offset: i64, dec: impl Fn([u8; N]) -> R) -> R {
    p.0.as_ref()
        .and_then(|d| d.get(offset))
        .map(dec)
        .unwrap_or_default()
}

impl UserData for Packet {
    // Lua_Ptr's `null` / `valid` properties
    fn add_fields<F: mlua::UserDataFields<Self>>(f: &mut F) {
        f.add_field_method_get("valid", |_, p| Ok(p.0.is_some()));
        f.add_field_method_get("null", |_, p| Ok(p.0.is_none()));
    }

    fn add_methods<M: UserDataMethods<Self>>(m: &mut M) {
        m.add_method("GetSize", |_, p, ()| {
            Ok(p.0.as_ref().map_or(0, |d| d.buf.len()))
        });
        m.add_method("GetOpcode", |_, p, ()| {
            Ok(p.0.as_ref().map_or(0, |d| d.opcode))
        });
        m.add_method("GetRawOpcode", |_, p, ()| {
            Ok(p.0.as_ref().map_or(0, |d| d.bypass))
        });
        m.add_method("GetProtocolOpcode", |_, p, ()| {
            Ok(p.0.as_ref().map_or(0, |d| d.protocol))
        });
        m.add_method("GetWritePosition", |_, p, ()| {
            Ok(p.0.as_ref().map_or(0, |d| d.wpos))
        });
        // SetOpcode sets the bypass and SetRawOpcode the emu opcode, as upstream has them
        m.add_method_mut("SetOpcode", |_, p, op: Value| {
            if let Some(d) = p.0.as_mut() {
                d.bypass = int(&op) as u16;
            }
            Ok(())
        });
        m.add_method_mut("SetRawOpcode", |_, p, op: Value| {
            if let Some(d) = p.0.as_mut() {
                d.opcode = int(&op) as u16;
            }
            Ok(())
        });
        m.add_method_mut("SetWritePosition", |_, p, offset: Value| {
            if let Some(d) = p.0.as_mut() {
                d.wpos = int(&offset) as u32 as usize;
            }
            Ok(())
        });

        m.add_method_mut("WriteInt8", |_, p, a: Variadic<Value>| {
            write(p, "WriteInt8", &a, |v| [int(v) as u8])
        });
        m.add_method_mut("WriteInt16", |_, p, a: Variadic<Value>| {
            write(p, "WriteInt16", &a, |v| (int(v) as u16).to_le_bytes())
        });
        m.add_method_mut("WriteInt32", |_, p, a: Variadic<Value>| {
            write(p, "WriteInt32", &a, |v| (int(v) as u32).to_le_bytes())
        });
        m.add_method_mut("WriteInt64", |_, p, a: Variadic<Value>| {
            write(p, "WriteInt64", &a, |v| int(v).to_le_bytes())
        });
        m.add_method_mut("WriteFloat", |_, p, a: Variadic<Value>| {
            write(p, "WriteFloat", &a, |v| (real(v) as f32).to_le_bytes())
        });
        m.add_method_mut("WriteDouble", |_, p, a: Variadic<Value>| {
            write(p, "WriteDouble", &a, |v| real(v).to_le_bytes())
        });
        // WriteString(value): the text up to its first NUL and a NUL, at the write position.
        // WriteString(offset, value): all of the text and a NUL, when they fit.
        m.add_method_mut("WriteString", |_, p, a: Variadic<Value>| {
            match (p.0.as_mut(), a.as_slice()) {
                (_, [] | [_, _, _, ..]) => return Err(no_overload("WriteString")),
                (None, _) => {}
                (Some(d), [value]) => {
                    let mut s = bytes(value);
                    s.truncate(s.iter().position(|b| *b == 0).unwrap_or(s.len()));
                    s.push(0);
                    d.push(&s);
                }
                (Some(d), [offset, value, ..]) => {
                    let mut s = bytes(value);
                    s.push(0);
                    d.put(int(offset), &s);
                }
            }
            Ok(())
        });
        // WriteFixedLengthString(value): the length as 32 bits and the text, at the write position.
        // WriteFixedLengthString(offset, value, length): `length` bytes, the text and zeros after it.
        m.add_method_mut("WriteFixedLengthString", |_, p, a: Variadic<Value>| {
            match (p.0.as_mut(), a.as_slice()) {
                (_, [] | [_, _] | [_, _, _, _, ..]) => {
                    return Err(no_overload("WriteFixedLengthString"));
                }
                (None, _) => {}
                (Some(d), [value]) => {
                    let s = bytes(value);
                    d.push(&(s.len() as u32).to_le_bytes());
                    d.push(&s);
                }
                (Some(d), [offset, value, length, ..]) => {
                    // the C++ copies all of the text, past `length` when it is longer
                    let mut s = bytes(value);
                    s.resize(usize::try_from(int(length).min(MAX_SIZE)).unwrap_or(0), 0);
                    d.put(int(offset), &s);
                }
            }
            Ok(())
        });

        m.add_method("ReadInt8", |_, p, offset: Value| {
            Ok(read(p, int(&offset), |b: [u8; 1]| i64::from(b[0] as i8)))
        });
        m.add_method("ReadInt16", |_, p, offset: Value| {
            Ok(read(p, int(&offset), |b| i64::from(i16::from_le_bytes(b))))
        });
        m.add_method("ReadInt32", |_, p, offset: Value| {
            Ok(read(p, int(&offset), |b| i64::from(i32::from_le_bytes(b))))
        });
        m.add_method("ReadInt64", |_, p, offset: Value| {
            Ok(read(p, int(&offset), i64::from_le_bytes))
        });
        m.add_method("ReadFloat", |_, p, offset: Value| {
            Ok(read(p, int(&offset), |b| f64::from(f32::from_le_bytes(b))))
        });
        m.add_method("ReadDouble", |_, p, offset: Value| {
            Ok(read(p, int(&offset), f64::from_le_bytes))
        });
        // the text from the offset to the first NUL or the end of the buffer
        m.add_method("ReadString", |lua, p, offset: Value| {
            let s =
                p.0.as_ref()
                    .zip(usize::try_from(int(&offset)).ok())
                    .and_then(|(d, at)| d.buf.get(at..))
                    .map(|b| &b[..b.iter().position(|c| *c == 0).unwrap_or(b.len())])
                    .unwrap_or_default();
            lua.create_string(s)
        });
        // `length` bytes from the offset, NULs and all
        m.add_method(
            "ReadFixedLengthString",
            |lua, p, (offset, length): (Value, Value)| {
                let s =
                    p.0.as_ref()
                        .zip(usize::try_from(int(&offset)).ok())
                        .zip(usize::try_from(int(&length)).ok())
                        .and_then(|((d, at), n)| d.buf.get(at..at.checked_add(n)?))
                        .unwrap_or_default();
                lua.create_string(s)
            },
        );
    }
}

/// `Packet()`, `Packet(opcode, size)` and `Packet(opcode, size, raw)`: with `raw` the opcode is the one
/// on the wire and the emu opcode is OP_Unknown.
fn construct(a: &[Value]) -> mlua::Result<Packet> {
    let (opcode, size, raw) = match a {
        [] => return Ok(Packet(None)),
        [opcode, size] => (opcode, size, false),
        [opcode, size, raw] => (
            opcode,
            size,
            !matches!(raw, Value::Nil | Value::Boolean(false)),
        ),
        _ => {
            return Err(mlua::Error::runtime(
                "No matching overload found for Packet",
            ));
        }
    };
    let size = int(size).max(0);
    if size > MAX_SIZE {
        return Err(mlua::Error::runtime(format!(
            "Packet: a size of {size} bytes is over the limit of {MAX_SIZE}"
        )));
    }
    let op = int(opcode) as u16;
    Ok(Packet(Some(Data {
        opcode: if raw { 0 } else { op },
        bypass: if raw { op } else { 0 },
        protocol: 0,
        buf: vec![0; size as usize],
        wpos: 0,
    })))
}

/// The globals `Packet` (the class: calling it makes a packet) and `Opcode` (the emu opcode numbers).
pub(crate) fn install(lua: &Lua) -> mlua::Result<()> {
    let g = lua.globals();
    let class = lua.create_table()?;
    let mt = lua.create_table()?;
    mt.set(
        "__call",
        lua.create_function(|_, (_, a): (Value, Variadic<Value>)| construct(&a))?,
    )?;
    class.set_metatable(Some(mt));
    g.set("Packet", class)?;

    let numbers: std::collections::HashMap<&str, usize> = eq_rof2::ops::NAMES
        .iter()
        .enumerate()
        .map(|(i, n)| (*n, i))
        .collect();
    let opcode = lua.create_table()?;
    for name in OPCODE_NAMES {
        if let Some(i) = numbers.get(format!("OP_{name}").as_str()) {
            opcode.set(*name, *i)?;
        }
    }
    g.set("Opcode", opcode)
}

/// `Client:QueuePacket(packet[, ack_req[, client_connection_status[, filter]]])`
pub(crate) fn add_ent_methods<M: UserDataMethods<Ent>>(m: &mut M) {
    m.add_method(
        "QueuePacket",
        |_, e, (app, a): (AnyUserData, Variadic<Value>)| {
            e.client_only("QueuePacket")?;
            let app = app.borrow::<Packet>()?;
            let Some(d) = app.0.as_ref() else {
                return Ok(());
            };
            e.host.act(HostAction::QueuePacket {
                client: e.r.id,
                opcode: d.opcode,
                bypass: d.bypass,
                data: d.buf.clone(),
                // Client::QueuePacket's defaults: CLIENT_CONNECTED, FilterNone
                required_state: a.get(1).map_or(1, |v| int(v) as i32),
                filter: a.get(2).map_or(0, |v| int(v) as i32),
            });
            Ok(())
        },
    );
}

/// The `data` of EVENT_UNHANDLED_OPCODE as the zone passes it to `event_player`: whether the client was
/// still connecting, the emu opcode, the wire opcode and the packet's bytes.
pub fn unhandled_opcode_data(connecting: bool, opcode: u16, wire: u16, body: &[u8]) -> String {
    use std::fmt::Write;
    let mut s = format!("{} {opcode} {wire} ", u8::from(connecting));
    for b in body {
        let _ = write!(s, "{b:02x}");
    }
    s
}

/// handle_player_packet: `e.packet` and `e.connecting` from [`unhandled_opcode_data`]
pub(crate) fn set_event_args(lua: &Lua, t: &Table, data: &str) -> mlua::Result<()> {
    let mut words = data.split(' ');
    let connecting = words.next() == Some("1");
    let mut number = || {
        words
            .next()
            .and_then(|w| w.parse::<u16>().ok())
            .unwrap_or(0)
    };
    let (opcode, protocol) = (number(), number());
    let hex = words.next().unwrap_or("").as_bytes();
    let buf = hex
        .as_chunks::<2>()
        .0
        .iter()
        .filter_map(|c| u8::from_str_radix(std::str::from_utf8(c).ok()?, 16).ok())
        .collect();
    t.set(
        "packet",
        lua.create_userdata(Packet(Some(Data {
            opcode,
            bypass: 0,
            protocol,
            buf,
            wpos: 0,
        })))?,
    )?;
    t.set("connecting", connecting)
}

/// The names of `lua_register_packet_opcodes` (upstream 1d9cb5c): `Opcode.<name>` is the number of
/// `OP_<name>` in the emu opcode list.
pub(crate) const OPCODE_NAMES: &[&str] = &[
    "0x0193",
    "0x0347",
    "AAAction",
    "AAExpUpdate",
    "AcceptNewTask",
    "AckPacket",
    "Action",
    "Action2",
    "AdventureData",
    "AdventureDetails",
    "AdventureFinish",
    "AdventureInfo",
    "AdventureInfoRequest",
    "AdventureLeaderboardReply",
    "AdventureLeaderboardRequest",
    "AdventureMerchantPurchase",
    "AdventureMerchantRequest",
    "AdventureMerchantResponse",
    "AdventureMerchantSell",
    "AdventurePointsUpdate",
    "AdventureRequest",
    "AdventureStatsReply",
    "AdventureStatsRequest",
    "AdventureUpdate",
    "AltCurrency",
    "AltCurrencyMerchantReply",
    "AltCurrencyMerchantRequest",
    "AltCurrencyPurchase",
    "AltCurrencyReclaim",
    "AltCurrencySell",
    "AltCurrencySellSelection",
    "Animation",
    "AnnoyingZoneUnknown",
    "ApplyPoison",
    "ApproveName",
    "ApproveWorld",
    "ApproveZone",
    "Assist",
    "AssistGroup",
    "AugmentInfo",
    "AugmentItem",
    "AutoAttack",
    "AutoAttack2",
    "AutoFire",
    "Bandolier",
    "BankerChange",
    "Barter",
    "Bazaar",
    "BazaarInspect",
    "BazaarSearch",
    "BecomeCorpse",
    "BecomeTrader",
    "Begging",
    "BeginCast",
    "Bind_Wound",
    "BlockedBuffs",
    "BoardBoat",
    "Buff",
    "BuffCreate",
    "BuffRemoveRequest",
    "Bug",
    "CameraEffect",
    "Camp",
    "CancelTask",
    "CancelTrade",
    "CastSpell",
    "ChangeSize",
    "ChannelMessage",
    "CharInventory",
    "CharacterCreate",
    "CharacterCreateRequest",
    "Charm",
    "ChatMessage",
    "ClearBlockedBuffs",
    "ClearNPCMarks",
    "ClearObject",
    "ClearSurname",
    "ClickDoor",
    "ClickObject",
    "ClickObjectAction",
    "ClientError",
    "ClientReady",
    "ClientTimeStamp",
    "ClientUpdate",
    "CloseContainer",
    "CloseTributeMaster",
    "ColoredText",
    "CombatAbility",
    "Command",
    "CompletedTasks",
    "ConfirmDelete",
    "Consent",
    "ConsentDeny",
    "ConsentResponse",
    "Consider",
    "ConsiderCorpse",
    "Consume",
    "ControlBoat",
    "CorpseDrag",
    "CorpseDrop",
    "CrashDump",
    "CrystalCountUpdate",
    "CrystalCreate",
    "CrystalReclaim",
    "CustomTitles",
    "Damage",
    "Death",
    "DelegateAbility",
    "DeleteCharacter",
    "DeleteCharge",
    "DeleteItem",
    "DeletePetition",
    "DeleteSpawn",
    "DeleteSpell",
    "DenyResponse",
    "Disarm",
    "DisarmTraps",
    "DisciplineTimer",
    "DisciplineUpdate",
    "DiscordMerchantInventory",
    "DoGroupLeadershipAbility",
    "DuelAccept",
    "DuelDecline",
    "DumpName",
    "Dye",
    "DynamicWall",
    "DzAddPlayer",
    "DzChooseZone",
    "DzChooseZoneReply",
    "DzCompass",
    "DzExpeditionEndsWarning",
    "DzExpeditionInfo",
    "DzExpeditionInvite",
    "DzExpeditionInviteResponse",
    "DzExpeditionLockoutTimers",
    "DzListTimers",
    "DzMakeLeader",
    "DzMemberList",
    "DzMemberListName",
    "DzMemberListStatus",
    "DzPlayerList",
    "DzQuit",
    "DzRemovePlayer",
    "DzSetLeaderName",
    "DzSwapPlayer",
    "Emote",
    "EndLootRequest",
    "EnduranceUpdate",
    "EnterChat",
    "EnterWorld",
    "EnvDamage",
    "ExpUpdate",
    "ExpansionInfo",
    "ExploreUnknown",
    "FaceChange",
    "Feedback",
    "FeignDeath",
    "FellowshipUpdate",
    "FindPersonReply",
    "FindPersonRequest",
    "FinishTrade",
    "FinishWindow",
    "FinishWindow2",
    "Fishing",
    "Fling",
    "FloatListThing",
    "Forage",
    "ForceFindPerson",
    "FormattedMessage",
    "FriendsWho",
    "GMApproval",
    "GMBecomeNPC",
    "GMDelCorpse",
    "GMEmoteZone",
    "GMEndTraining",
    "GMEndTrainingResponse",
    "GMFind",
    "GMGoto",
    "GMHideMe",
    "GMKick",
    "GMKill",
    "GMLastName",
    "GMNameChange",
    "GMSearchCorpse",
    "GMServers",
    "GMSummon",
    "GMToggle",
    "GMTrainSkill",
    "GMTrainSkillConfirm",
    "GMTraining",
    "GMZoneRequest",
    "GMZoneRequest2",
    "GetGuildMOTD",
    "GetGuildMOTDReply",
    "GetGuildsList",
    "GiveMoney",
    "GroundSpawn",
    "GroupAcknowledge",
    "GroupCancelInvite",
    "GroupDelete",
    "GroupDisband",
    "GroupDisbandOther",
    "GroupDisbandYou",
    "GroupFollow",
    "GroupFollow2",
    "GroupInvite",
    "GroupInvite2",
    "GroupLeaderChange",
    "GroupLeadershipAAUpdate",
    "GroupMakeLeader",
    "GroupRoles",
    "GroupUpdate",
    "GroupUpdateB",
    "GroupUpdateLeaderAA",
    "GuildBank",
    "GuildCreate",
    "GuildDelete",
    "GuildDemote",
    "GuildInvite",
    "GuildInviteAccept",
    "GuildLeader",
    "GuildMOTD",
    "GuildManageAdd",
    "GuildManageBanker",
    "GuildManageRemove",
    "GuildManageStatus",
    "GuildMemberLevelUpdate",
    "GuildMemberList",
    "GuildMemberUpdate",
    "GuildPeace",
    "GuildPromote",
    "GuildPublicNote",
    "GuildRemove",
    "GuildStatus",
    "GuildTributeInfo",
    "GuildUpdate",
    "GuildWar",
    "GuildsList",
    "HPUpdate",
    "Heartbeat",
    "Hide",
    "HideCorpse",
    "Illusion",
    "IncreaseStats",
    "InitialHPUpdate",
    "InitialMobHealth",
    "InspectAnswer",
    "InspectMessageUpdate",
    "InspectRequest",
    "InstillDoubt",
    "InterruptCast",
    "ItemLinkClick",
    "ItemLinkResponse",
    "ItemLinkText",
    "ItemName",
    "ItemPacket",
    "ItemPreview",
    "ItemPreviewRequest",
    "ItemVerifyReply",
    "ItemVerifyRequest",
    "ItemViewUnknown",
    "Jump",
    "KeyRing",
    "KnowledgeBase",
    "LDoNButton",
    "LDoNDisarmTraps",
    "LDoNInspect",
    "LDoNOpen",
    "LDoNPickLock",
    "LDoNSenseTraps",
    "LFGAppearance",
    "LFGCommand",
    "LFGGetMatchesRequest",
    "LFGGetMatchesResponse",
    "LFGResponse",
    "LFGuild",
    "LFPCommand",
    "LFPGetMatchesRequest",
    "LFPGetMatchesResponse",
    "LeadershipExpToggle",
    "LeadershipExpUpdate",
    "LeaveAdventure",
    "LeaveBoat",
    "LevelAppearance",
    "LevelUpdate",
    "LoadSpellSet",
    "LocInfo",
    "LockoutTimerInfo",
    "LogServer",
    "Login",
    "LoginAccepted",
    "LoginComplete",
    "LoginUnknown1",
    "LoginUnknown2",
    "Logout",
    "LogoutReply",
    "LootComplete",
    "LootItem",
    "LootRequest",
    "MOTD",
    "ManaChange",
    "ManaUpdate",
    "MarkNPC",
    "Marquee",
    "MemorizeSpell",
    "Mend",
    "MendHPUpdate",
    "MercenaryAssign",
    "MercenaryCommand",
    "MercenaryDataRequest",
    "MercenaryDataResponse",
    "MercenaryDataUpdate",
    "MercenaryDataUpdateRequest",
    "MercenaryDismiss",
    "MercenaryHire",
    "MercenarySuspendRequest",
    "MercenarySuspendResponse",
    "MercenaryTimer",
    "MercenaryTimerRequest",
    "MercenaryUnknown1",
    "MercenaryUnsuspendResponse",
    "MobEnduranceUpdate",
    "MobHealth",
    "MobManaUpdate",
    "MobRename",
    "MobUpdate",
    "MoneyOnCorpse",
    "MoneyUpdate",
    "MoveCoin",
    "MoveDoor",
    "MoveItem",
    "MoveLogDisregard",
    "MoveLogRequest",
    "MultiLineMsg",
    "NewSpawn",
    "NewTitlesAvailable",
    "NewZone",
    "OnLevelMessage",
    "OpenContainer",
    "OpenDiscordMerchant",
    "OpenGuildTributeMaster",
    "OpenInventory",
    "OpenTributeMaster",
    "PDeletePetition",
    "PVPLeaderBoardDetailsReply",
    "PVPLeaderBoardDetailsRequest",
    "PVPLeaderBoardReply",
    "PVPLeaderBoardRequest",
    "PVPStats",
    "PetBuffWindow",
    "PetCommands",
    "Petition",
    "PetitionBug",
    "PetitionCheckIn",
    "PetitionCheckout",
    "PetitionCheckout2",
    "PetitionDelete",
    "PetitionQue",
    "PetitionRefresh",
    "PetitionResolve",
    "PetitionSearch",
    "PetitionSearchResults",
    "PetitionSearchText",
    "PetitionUnCheckout",
    "PetitionUpdate",
    "PickPocket",
    "PickZoneWindow",
    "PlayEverquestRequest",
    "PlayEverquestResponse",
    "PlayMP3",
    "PlayerProfile",
    "PlayerStateAdd",
    "PlayerStateRemove",
    "Poll",
    "PollResponse",
    "PopupResponse",
    "PotionBelt",
    "PreLogoutReply",
    "PurchaseLeadershipAA",
    "QueryResponseThing",
    "RaidInvite",
    "RaidJoin",
    "RaidUpdate",
    "RandomNameGenerator",
    "RandomReply",
    "RandomReq",
    "ReadBook",
    "RecipeAutoCombine",
    "RecipeDetails",
    "RecipeReply",
    "RecipesFavorite",
    "RecipesSearch",
    "ReclaimCrystals",
    "ReloadUI",
    "RemoveAllDoors",
    "RemoveBlockedBuffs",
    "RemoveNimbusEffect",
    "Report",
    "ReqClientSpawn",
    "ReqNewZone",
    "RequestClientZoneChange",
    "RequestDuel",
    "RequestKnowledgeBase",
    "RequestTitles",
    "RespawnWindow",
    "RespondAA",
    "RestState",
    "Rewind",
    "RezzAnswer",
    "RezzComplete",
    "RezzRequest",
    "Sacrifice",
    "SafeFallSuccess",
    "SafePoint",
    "Save",
    "SaveOnZoneReq",
    "SelectTribute",
    "SendAAStats",
    "SendAATable",
    "SendCharInfo",
    "SendExpZonein",
    "SendFindableNPCs",
    "SendGuildTributes",
    "SendLoginInfo",
    "SendMaxCharacters",
    "SendMembership",
    "SendMembershipDetails",
    "SendSystemStats",
    "SendTitleList",
    "SendTributes",
    "SendZonepoints",
    "SenseHeading",
    "SenseTraps",
    "ServerListRequest",
    "ServerListResponse",
    "SessionReady",
    "SetChatServer",
    "SetChatServer2",
    "SetGroupTarget",
    "SetGuildMOTD",
    "SetGuildRank",
    "SetRunMode",
    "SetServerFilter",
    "SetStartCity",
    "SetTitle",
    "SetTitleReply",
    "SharedTaskPlayerList",
    "Shielding",
    "ShopDelItem",
    "ShopEnd",
    "ShopEndConfirm",
    "ShopItem",
    "ShopPlayerBuy",
    "ShopPlayerSell",
    "ShopRequest",
    "SimpleMessage",
    "SkillUpdate",
    "Sneak",
    "Some3ByteHPUpdate",
    "Some6ByteHPUpdate",
    "SomeItemPacketMaybe",
    "Sound",
    "SpawnAppearance",
    "SpawnDoor",
    "SpawnPositionUpdate",
    "SpecialMesg",
    "SpellEffect",
    "Split",
    "Stamina",
    "Stun",
    "Surname",
    "SwapSpell",
    "TGB",
    "TargetBuffs",
    "TargetCommand",
    "TargetHoTT",
    "TargetMouse",
    "TargetReject",
    "TaskActivity",
    "TaskActivityComplete",
    "TaskDescription",
    "TaskHistoryReply",
    "TaskHistoryRequest",
    "TaskSelectWindow",
    "Taunt",
    "TestBuff",
    "TimeOfDay",
    "Track",
    "TrackTarget",
    "TrackUnknown",
    "TradeAcceptClick",
    "TradeBusy",
    "TradeCoins",
    "TradeMoneyUpdate",
    "TradeRequest",
    "TradeRequestAck",
    "TradeSkillCombine",
    "TradeSkillRecipeInspect",
    "Trader",
    "TraderBuy",
    "TraderDelItem",
    "TraderItemUpdate",
    "TraderShop",
    "Translocate",
    "TributeInfo",
    "TributeItem",
    "TributeMoney",
    "TributeNPC",
    "TributePointUpdate",
    "TributeTimer",
    "TributeToggle",
    "TributeUpdate",
    "Untargetable",
    "UpdateAA",
    "UpdateLeadershipAA",
    "VetClaimReply",
    "VetClaimRequest",
    "VetRewardsAvaliable",
    "VoiceMacroIn",
    "VoiceMacroOut",
    "WeaponEquip1",
    "WearChange",
    "Weather",
    "Weblink",
    "WhoAllRequest",
    "WhoAllResponse",
    "WorldClientReady",
    "WorldComplete",
    "WorldLogout",
    "WorldObjectsSent",
    "WorldUnknown001",
    "World_Client_CRC1",
    "World_Client_CRC2",
    "XTargetAutoAddHaters",
    "XTargetRequest",
    "XTargetResponse",
    "YellForHelp",
    "ZoneChange",
    "ZoneComplete",
    "ZoneEntry",
    "ZoneGuildList",
    "ZoneInUnknown",
    "ZonePlayerToBind",
    "ZoneServerInfo",
    "ZoneSpawns",
    "ZoneUnavail",
];
