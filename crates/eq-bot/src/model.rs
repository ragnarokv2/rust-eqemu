//! The bot's picture of the world, fed by decoded server packets. `Model::apply` is a pure function of
//! (model, packet): it updates the model and returns the events to publish, so it is unit-testable
//! without a network.

use std::collections::BTreeMap;

use eq_rof2::{EmuOp, ops};

use crate::wire::{self, Chat, DoorInfo, ObjectInfo, SpawnInfo, ZonePoint};

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Me {
    pub name: String,
    /// our spawn id in this zone (from OP_SpawnAppearance SpawnID, or our own spawn)
    pub id: u16,
    pub zone_id: u16,
    pub instance: u16,
    pub level: u8,
    pub class: u8,
    pub race: u32,
    pub gender: u8,
    pub x: f32,
    pub y: f32,
    pub z: f32,
    pub heading: f32,
    /// our hit points in percent (from OP_HPUpdate for our own spawn; 100 until the server tells)
    pub hp_pct: u8,
    /// how often the zone has told us where we are in this zone (an OP_ClientUpdate with our id). The
    /// first is part of the zone-in (Client::SendMobPositions, after OP_ClientReady): until it has come,
    /// a position we walked to is overwritten by it.
    pub placed: u32,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Spawn {
    pub info: SpawnInfo,
    pub hp_cur: Option<u32>,
    pub hp_max: Option<i32>,
}

#[derive(Clone, Debug, Default)]
pub struct Model {
    pub me: Me,
    pub spawns: BTreeMap<u16, Spawn>,
    pub target: Option<u16>,
    pub chat: Vec<Chat>,
    /// the expedition window: (expedition name, leader) and the member names
    pub expedition: Option<(String, String)>,
    pub expedition_members: Vec<String>,
    /// each member's status (OP_DzMemberList, then OP_DzMemberListStatus): 1 online, 2 offline, 3 in the
    /// dynamic zone, 4 link dead
    pub expedition_status: BTreeMap<String, u8>,
    /// OP_DzExpeditionLockoutTimers: (expedition, event, seconds)
    pub lockout_timers: Vec<(String, String, u32)>,
    /// OP_SimpleMessage / OP_FormattedMessage string ids seen
    pub messages: Vec<u32>,
    /// OP_FormattedMessage seen: (string id, the arguments of its text, each up to its NUL)
    pub formatted: Vec<(u32, Vec<String>)>,
    /// OP_SpecialMesg texts seen
    pub texts: Vec<String>,
    /// OP_TaskSelectWindow: the windows of offered tasks the zone opened
    pub task_offers: Vec<wire::TaskOffer>,
    /// OP_Damage seen (RoF2 CombatDamage_Struct): (target, source, spell id, damage)
    pub damage_seen: Vec<(u16, u16, u32, i32)>,
    /// the extended target slots the zone sent: (spawn id, name), 0 = empty
    pub xtargets: Vec<(u32, String)>,
    /// the raid we are in: member name -> raid group (0xFFFFFFFF = ungrouped)
    pub raid: BTreeMap<String, u32>,
    /// OP_DelegateAbility / OP_RaidDelegateAbility the server sent: (ability, action, name)
    pub delegates: Vec<(u32, u32, String)>,
    /// OP_MarkNPC / OP_MarkRaidNPC: (target id, number); number 0 removes the mark
    pub marks: Vec<(u32, u32)>,
    /// the last OP_SetGroupTarget: (target id, number)
    pub group_target: Option<(u32, u32)>,
    /// the names of the last OP_GroupUpdateB, the receiver first (empty before one)
    pub group_members: Vec<String>,
    /// the group leader's leadership AA ranks of the last OP_GroupLeadershipAAUpdate
    pub leader_aas: [u32; 16],
    /// OP_UpdateLeadershipAA the server sent: (ability, new rank, points left)
    pub leadership_bought: Vec<(u32, u32, u32)>,
    /// OP_GroupRoles the server sent: (name, role number, toggle)
    pub roles: Vec<(String, u32, u8)>,
    pub zone_short: String,
    pub zone_long: String,
    pub zone_points: Vec<ZonePoint>,
    /// every OP_Adventure* reply and update and every OP_Charm, in order, for the scenarios to read
    pub adventure: Vec<(EmuOp, Vec<u8>)>,
    /// doors by door id, and objects / ground spawns by drop id
    pub doors: BTreeMap<u8, DoorInfo>,
    pub objects: BTreeMap<u32, ObjectInfo>,
    /// item count and first item's (inventory type, slot) from OP_CharInventory
    pub inventory: Option<(u32, Option<(u8, u16)>)>,
    /// the item serial numbers in OP_CharInventory (16 digit strings), in packet order
    pub item_serials: Vec<u64>,
    /// what the bot carries in its possession slots (22 to 33, the cursor is 33): slot -> item id. Filled from
    /// OP_CharInventory and the OP_ItemPacket of items that arrive, and kept by the bot's own moves.
    pub inv: BTreeMap<i16, u32>,
    pub packets_seen: u64,
    /// every incoming packet by emu opcode, so a test can check that the server answered
    pub op_counts: BTreeMap<u16, u64>,
    /// the payload of the last OP_RezzRequest (a resurrection offer), to answer it
    pub last_rezz_request: Vec<u8>,
    /// spawns that died (OP_Death) and have not left or respawned yet, with the killer's id
    pub dead: BTreeMap<u16, u32>,
    /// the first byte of each OP_MoneyOnCorpse (the loot response: 1 = normal, 6 = loot all)
    pub loot_responses: Vec<u8>,
    /// how many OP_MoneyOnCorpse carried coin (platinum, gold, silver, copper at 4..20): the coin of a corpse reaches
    /// the client in it alone (opening a corpse sends no OP_MoneyUpdate)
    pub corpse_coin_packets: u64,
    /// (to_mob_id, from_mob_id) of each OP_TradeRequestAck: a client opens its trade window with the mob
    /// in `from_mob_id`
    pub trade_acks: Vec<(u32, u32)>,
    /// the command of each OP_ShopRequest the zone sent (MerchantClick_Struct: 1 = open the window, 0 = close)
    pub shop_commands: Vec<u32>,
}

/// What happened, for `Bot::events`.
#[derive(Clone, Debug, PartialEq)]
pub enum Event {
    /// login server accepted the credentials
    LoginAccepted {
        lsid: u32,
    },
    /// the character list at world
    CharacterList(Vec<wire::CharEntry>),
    /// world told us which zone process to join
    ZoneServer {
        ip: String,
        port: u16,
    },
    /// the player profile arrived (we know who and where we are)
    Profile,
    NewZone {
        short: String,
        long: String,
    },
    Spawn(u16),
    Despawn(u16),
    Position {
        id: u16,
    },
    Hp {
        id: u16,
    },
    Target(Option<u16>),
    Chat(Chat),
    /// OP_SimpleMessage / OP_FormattedMessage with this string id
    Message(u32),
    /// OP_SpecialMesg: a server text message (color type, text), e.g. the answer to a GM command
    Text(u32, String),
    /// OP_OnLevelMessage: a popup window (title, text), e.g. the window of `#show stats`
    Window(String, String),
    Inventory {
        count: u32,
    },
    ZonePoints(usize),
    /// OP_SpawnDoor arrived with this many doors
    Doors(usize),
    /// a door opened or closed
    DoorMoved {
        id: u8,
        open: bool,
    },
    /// a world object or ground spawn appeared
    Object(u32),
    /// one went away (picked up, decayed)
    ObjectGone(u32),
    /// we sent OP_ClientReady: in the zone
    ZonedIn,
    /// the server asked us to change zone
    ZoneChange {
        zone_id: u16,
        instance: u16,
    },
    /// move_to finished
    Arrived,
    /// we left (camp or logout finished) or the session ended
    Disconnected,
    Death {
        spawn_id: u32,
    },
    LootRequest,
    LootItem,
    LootComplete,
    ShopRequest,
    ShopPlayerBuy,
    ShopPlayerSell,
    ShopEndConfirm,
    GroupInvite {
        inviter: String,
        invitee: String,
    },
    GroupFollow,
    /// somebody invited us to a raid
    RaidInvite {
        inviter: String,
    },
    GroupAcknowledge,
    GroupUpdateB,
    GroupDisband,
    /// OP_FindPersonReply: the points of the path (x, y, z), the destination first; empty = no path
    FindPath(Vec<[f32; 3]>),
    /// anything else, by emu opcode
    Other(u16),
}

impl Model {
    pub fn spawn_by_name(&self, name: &str) -> Option<&Spawn> {
        self.spawns
            .values()
            .find(|s| s.info.name.eq_ignore_ascii_case(name))
            .or_else(|| {
                // NPC names carry underscores and a number: "a_decaying_skeleton00"
                let want = name.replace(' ', "_").to_lowercase();
                self.spawns
                    .values()
                    .find(|s| s.info.name.to_lowercase().contains(&want))
            })
    }

    /// Apply one decoded server packet.
    pub fn apply(&mut self, op: EmuOp, d: &[u8]) -> Vec<Event> {
        self.packets_seen += 1;
        *self.op_counts.entry(op.0).or_default() += 1;
        let mut ev = vec![];
        if op == ops::OP_TradeRequestAck && d.len() >= 8 {
            let id = |i: usize| u32::from_le_bytes([d[i], d[i + 1], d[i + 2], d[i + 3]]);
            self.trade_acks.push((id(0), id(4)));
        }
        if matches!(
            op,
            ops::OP_AdventureData
                | ops::OP_AdventureUpdate
                | ops::OP_AdventureFinish
                | ops::OP_AdventureInfo
                | ops::OP_AdventurePointsUpdate
                | ops::OP_AdventureStatsReply
                | ops::OP_AdventureMerchantResponse
                | ops::OP_AdventureLeaderboardReply
                | ops::OP_Charm
        ) {
            self.adventure.push((op, d.to_vec()));
        }
        match op {
            ops::OP_PlayerProfile => {
                if let Some(p) = wire::player_profile(d, &self.me.name) {
                    let me = &mut self.me;
                    (me.gender, me.race, me.class, me.level) = (p.gender, p.race, p.class, p.level);
                    (me.zone_id, me.instance) = (p.zone_id, p.instance);
                    (me.x, me.y, me.z, me.heading) = (p.x, p.y, p.z, p.heading);
                    ev.push(Event::Profile);
                }
            }
            ops::OP_ZoneEntry | ops::OP_NewSpawn => {
                if let Some(s) = wire::spawn(d) {
                    let id = s.id as u16;
                    if s.name == self.me.name && !s.is_npc {
                        self.me.id = id;
                        self.me.hp_pct = s.hp_pct;
                    }
                    self.dead.remove(&id);
                    self.spawns.insert(
                        id,
                        Spawn {
                            info: s,
                            hp_cur: None,
                            hp_max: None,
                        },
                    );
                    ev.push(Event::Spawn(id));
                }
            }
            ops::OP_DeleteSpawn => {
                if let Some(id) = wire::u32_at(d, 0).map(|v| v as u16) {
                    self.dead.remove(&id);
                    if self.spawns.remove(&id).is_none() {
                        return ev;
                    }
                    if self.target == Some(id) {
                        self.target = None;
                        ev.push(Event::Target(None));
                    }
                    ev.push(Event::Despawn(id));
                }
            }
            ops::OP_ClientUpdate => {
                if let Some(u) = wire::pos_update(d) {
                    if let Some(s) = self.spawns.get_mut(&u.id) {
                        (s.info.x, s.info.y, s.info.z, s.info.heading) = (u.x, u.y, u.z, u.heading);
                    }
                    if u.id == self.me.id && self.me.id != 0 {
                        // the server's word on where we are (teleport, push)
                        (self.me.x, self.me.y, self.me.z, self.me.heading) =
                            (u.x, u.y, u.z, u.heading);
                        self.me.placed += 1;
                    }
                    ev.push(Event::Position { id: u.id });
                }
            }
            ops::OP_HPUpdate => {
                if let Some((id, cur, max)) = wire::hp_update(d) {
                    if let Some(s) = self.spawns.get_mut(&id) {
                        (s.hp_cur, s.hp_max) = (Some(cur), Some(max));
                    }
                    // our own hit points: the percent of the current over the maximum (the spawn struct
                    // of the zone-in is only a first guess)
                    if id == self.me.id && max > 0 {
                        self.me.hp_pct = (u64::from(cur) * 100 / max as u64).min(100) as u8;
                    }
                    ev.push(Event::Hp { id });
                }
            }
            ops::OP_Damage if d.len() >= 13 => {
                self.damage_seen.push((
                    u16::from_le_bytes([d[0], d[1]]),
                    u16::from_le_bytes([d[2], d[3]]),
                    u32::from_le_bytes([d[5], d[6], d[7], d[8]]),
                    i32::from_le_bytes([d[9], d[10], d[11], d[12]]),
                ));
            }
            ops::OP_MobHealth => {
                if let Some((id, pct)) = wire::mob_health(d) {
                    if let Some(s) = self.spawns.get_mut(&id) {
                        s.info.hp_pct = pct;
                    }
                    if id == self.me.id {
                        self.me.hp_pct = pct;
                    }
                    ev.push(Event::Hp { id });
                }
            }
            ops::OP_SpawnAppearance => {
                // SpawnAppearance_Struct {spawn_id u16, type u16, parameter u32}; type 16 = SpawnID
                if d.len() >= 8 && u16::from_le_bytes([d[2], d[3]]) == 16 && self.me.id == 0 {
                    self.me.id = wire::u32_at(d, 4).unwrap_or(0) as u16;
                }
            }
            ops::OP_ChannelMessage => {
                if let Some(c) = wire::channel_message(d) {
                    self.chat.push(c.clone());
                    ev.push(Event::Chat(c));
                }
            }
            ops::OP_XTargetResponse => {
                if let Some((max, slots)) = wire::xtarget_response(d) {
                    if self.xtargets.len() < max as usize {
                        self.xtargets.resize(max as usize, (0, String::new()));
                    }
                    for (slot, id, name) in slots {
                        if let Some(s) = self.xtargets.get_mut(slot as usize) {
                            *s = (id, name);
                        }
                    }
                }
            }
            ops::OP_DelegateAbility | ops::OP_RaidDelegateAbility => {
                if let Some((ability, _, action, _, name)) = wire::delegate_ability_in(d) {
                    self.delegates.push((ability, action, name));
                }
            }
            ops::OP_MarkNPC | ops::OP_MarkRaidNPC => {
                if let Some((target, number, _)) = wire::mark_npc_in(d) {
                    self.marks.retain(|m| m.0 != target);
                    if number != 0 {
                        self.marks.push((target, number));
                    }
                }
            }
            ops::OP_RaidClearNPCMarks => self.marks.clear(),
            ops::OP_GroupLeadershipAAUpdate => {
                if d.len() >= 68 {
                    for (i, r) in self.leader_aas.iter_mut().enumerate() {
                        *r = u32::from_le_bytes(d[4 + i * 4..8 + i * 4].try_into().unwrap());
                    }
                }
            }
            ops::OP_UpdateLeadershipAA => {
                let w = |i: usize| {
                    d.get(i * 4..i * 4 + 4)
                        .map(|b| u32::from_le_bytes(b.try_into().unwrap()))
                };
                if let (Some(a), Some(b), Some(c)) = (w(0), w(1), w(2)) {
                    self.leadership_bought.push((a, b, c));
                }
            }
            ops::OP_SetGroupTarget => {
                self.group_target = wire::mark_npc_in(d).map(|(t, n, _)| (t, n));
            }
            ops::OP_GroupRoles => {
                if let Some((name, _, role, toggle)) = wire::group_role_in(d) {
                    self.roles.push((name, role, toggle));
                }
            }
            ops::OP_RaidUpdate => {
                if let Some((action, player, leader, param)) = wire::raid_update(d) {
                    match action {
                        0 => {
                            self.raid.insert(player, param);
                        }
                        1 => {
                            self.raid.remove(&player);
                        }
                        5 => self.raid.clear(),
                        20 => ev.push(Event::RaidInvite { inviter: leader }),
                        _ => {}
                    }
                }
            }
            ops::OP_DzExpeditionInfo => {
                if let Some((assigned, name, leader)) = wire::dz_info(d) {
                    self.expedition = assigned.then_some((name, leader));
                }
            }
            ops::OP_DzMemberList => {
                if let Some(l) = wire::dz_member_list(d) {
                    self.expedition_status = l.iter().cloned().collect();
                    self.expedition_members = l.into_iter().map(|(n, _)| n).collect();
                }
            }
            // the member list with the one member whose status changed
            ops::OP_DzMemberListStatus => {
                if let Some(l) = wire::dz_member_list(d) {
                    self.expedition_status.extend(l);
                }
            }
            ops::OP_DzExpeditionLockoutTimers => {
                if let Some(l) = wire::dz_lockout_timers(d) {
                    self.lockout_timers = l;
                }
            }
            ops::OP_SpecialMesg => {
                if let Some((typ, text)) = wire::special_mesg(d) {
                    self.texts.push(text.clone());
                    ev.push(Event::Text(typ, text));
                }
            }
            // OP_ColoredText: a colour and the text up to its NUL (Client::SendColoredText)
            ops::OP_ColoredText if d.len() > 4 => {
                let end = d[4..]
                    .iter()
                    .position(|&c| c == 0)
                    .map_or(d.len(), |i| 4 + i);
                let text = String::from_utf8_lossy(&d[4..end]).into_owned();
                let color = u32::from_le_bytes([d[0], d[1], d[2], d[3]]);
                self.texts.push(text.clone());
                ev.push(Event::Text(color, text));
            }
            ops::OP_TaskSelectWindow => {
                if let Some(o) = wire::task_select_window(d) {
                    self.task_offers.push(o);
                }
            }
            ops::OP_OnLevelMessage => {
                if let Some((title, text)) = wire::popup_window(d) {
                    ev.push(Event::Window(title, text));
                }
            }
            ops::OP_SimpleMessage | ops::OP_FormattedMessage => {
                // SimpleMessage {string_id, color, unknown}; FormattedMessage {unknown, string_id, type, ...}
                let id = if op == ops::OP_SimpleMessage {
                    wire::u32_at(d, 0)
                } else {
                    wire::u32_at(d, 4)
                };
                if let Some(id) = id {
                    if op == ops::OP_FormattedMessage && d.len() > 12 {
                        // FormattedMessage_Struct: unknown, string id, type, then the arguments
                        let args = d[12..]
                            .split(|&c| c == 0)
                            .filter(|a| !a.is_empty())
                            .map(|a| String::from_utf8_lossy(a).into_owned())
                            .collect();
                        self.formatted.push((id, args));
                    }
                    self.messages.push(id);
                    ev.push(Event::Message(id));
                }
            }
            ops::OP_NewZone => {
                if let Some((short, long)) = wire::new_zone(d) {
                    self.zone_short = short.clone();
                    self.zone_long = long.clone();
                    ev.push(Event::NewZone { short, long });
                }
            }
            ops::OP_SendZonepoints => {
                if let Some(z) = wire::zone_points(d) {
                    ev.push(Event::ZonePoints(z.len()));
                    self.zone_points = z;
                }
            }
            ops::OP_SpawnDoor => {
                let v = wire::doors(d);
                ev.push(Event::Doors(v.len()));
                for x in v {
                    self.doors.insert(x.id, x);
                }
            }
            ops::OP_MoveDoor => {
                if let [id, action, ..] = *d
                    && let Some(door) = self.doors.get_mut(&id)
                {
                    // OPEN_DOOR (2) opens, CLOSE_DOOR (3) closes; an inverted door is the other way
                    door.open = (action == 2) != door.invert;
                    ev.push(Event::DoorMoved {
                        id,
                        open: door.open,
                    });
                }
            }
            ops::OP_GroundSpawn => {
                if let Some(o) = wire::ground_spawn(d) {
                    let id = o.drop_id;
                    self.objects.insert(id, o);
                    ev.push(Event::Object(id));
                }
            }
            ops::OP_ClickObject => {
                // the server's click removes the object from every client
                if let Some(id) = wire::u32_at(d, 0)
                    && self.objects.remove(&id).is_some()
                {
                    ev.push(Event::ObjectGone(id));
                }
            }
            ops::OP_ItemPacket => {
                // an item that arrives in the inventory (ItemPacketTrade: a purchase, a trade, a parcel, a loot
                // put on the cursor; ItemPacketLimbo: a tradeskill result or a summoned item on the cursor); the other kinds (merchant lists, the partner's window, corpses, parcels
                // listed) are not what the bot carries
                eprintln!(
                    "DEBUG itempacket type {:?} refs {:?}",
                    wire::u32_at(d, 0),
                    wire::item_refs(d.get(4..).unwrap_or(&[]))
                );
                if matches!(wire::u32_at(d, 0), Some(103 | 106)) {
                    for r in wire::item_refs(&d[4..]) {
                        if r.slot_type == 0 && r.sub == 0xffff && (22..=33).contains(&r.slot) {
                            self.inv.insert(r.slot as i16, r.item_id);
                        }
                    }
                }
            }
            ops::OP_CharInventory => {
                self.inv.clear();
                for r in wire::item_refs(d.get(4..).unwrap_or(&[])) {
                    if r.slot_type == 0 && r.sub == 0xffff && (22..=33).contains(&r.slot) {
                        self.inv.insert(r.slot as i16, r.item_id);
                    }
                }
                self.item_serials = wire::item_serials(d);
                if let Some(i) = wire::inventory_summary(d) {
                    ev.push(Event::Inventory { count: i.0 });
                    self.inventory = Some(i);
                }
            }
            ops::OP_TargetCommand | ops::OP_TargetMouse => {
                if let Some(id) = wire::u32_at(d, 0) {
                    self.target = (id != 0).then_some(id as u16);
                    ev.push(Event::Target(self.target));
                }
            }
            ops::OP_TargetReject => {
                self.target = None;
                ev.push(Event::Target(None));
            }
            ops::OP_RequestClientZoneChange => {
                if let Some((z, i, ..)) = wire::request_zone_change(d) {
                    ev.push(Event::ZoneChange {
                        zone_id: z,
                        instance: i,
                    });
                }
            }
            ops::OP_RezzRequest => self.last_rezz_request = d.to_vec(),
            ops::OP_Death => {
                let spawn_id = wire::u32_at(d, 0).unwrap_or(0);
                self.dead
                    .insert(spawn_id as u16, wire::u32_at(d, 4).unwrap_or(0));
                ev.push(Event::Death { spawn_id });
            }
            ops::OP_MoneyOnCorpse => {
                if d.len() >= 20 && d[4..20].iter().any(|&b| b != 0) {
                    self.corpse_coin_packets += 1;
                }
                if let Some(&r) = d.first() {
                    self.loot_responses.push(r);
                    self.loot_responses
                        .drain(..self.loot_responses.len().saturating_sub(32));
                }
            }
            ops::OP_LootRequest => {
                ev.push(Event::LootRequest);
            }
            ops::OP_LootItem => {
                ev.push(Event::LootItem);
            }
            ops::OP_LootComplete => {
                ev.push(Event::LootComplete);
            }
            ops::OP_ShopRequest => {
                if let Some(cmd) = wire::u32_at(d, 8) {
                    self.shop_commands.push(cmd);
                }
                ev.push(Event::ShopRequest);
            }
            ops::OP_ShopPlayerBuy => {
                ev.push(Event::ShopPlayerBuy);
            }
            ops::OP_ShopPlayerSell => {
                ev.push(Event::ShopPlayerSell);
            }
            ops::OP_ShopEndConfirm => {
                ev.push(Event::ShopEndConfirm);
            }
            ops::OP_GroupInvite => {
                let (inviter, invitee) = wire::group_invite_names(d);
                ev.push(Event::GroupInvite { inviter, invitee });
            }
            ops::OP_GroupFollow => {
                ev.push(Event::GroupFollow);
            }
            ops::OP_GroupAcknowledge => {
                ev.push(Event::GroupAcknowledge);
            }
            ops::OP_GroupUpdateB => {
                self.group_members = wire::group_update_b_names(d);
                ev.push(Event::GroupUpdateB);
            }
            ops::OP_GroupDisbandYou | ops::OP_GroupDisbandOther => {
                ev.push(Event::GroupDisband);
            }
            ops::OP_FindPersonReply => {
                // FindPersonResult_Struct: the destination, then the path, each y, x, z
                let f = |b: &[u8]| f32::from_le_bytes([b[0], b[1], b[2], b[3]]);
                let pts = d
                    .as_chunks::<12>()
                    .0
                    .iter()
                    .map(|p| [f(&p[4..]), f(p), f(&p[8..])])
                    .collect();
                ev.push(Event::FindPath(pts));
            }
            _ => ev.push(Event::Other(op.0)),
        }
        ev
    }

    /// Forget the old zone's world (a new zone-in follows).
    pub fn reset_zone(&mut self) {
        self.spawns.clear();
        self.target = None;
        self.zone_points.clear();
        self.doors.clear();
        self.objects.clear();
        self.inventory = None;
        self.me.id = 0;
        self.me.placed = 0;
    }

    /// The zone-in is over: we know our spawn id and the zone has placed us (`Me::placed`).
    pub fn zoned_in(&self) -> bool {
        self.me.id != 0 && self.me.placed > 0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spawn_appearance_sets_our_id_once() {
        let mut m = Model::default();
        let mut d = vec![0, 0, 16, 0];
        d.extend(77u32.to_le_bytes());
        m.apply(ops::OP_SpawnAppearance, &d);
        assert_eq!(m.me.id, 77);
    }

    #[test]
    fn our_hit_points_follow_op_hpupdate() {
        let mut m = Model::default();
        m.me.id = 5;
        let hp = |id: u16, cur: u32, max: i32| {
            let mut d = id.to_le_bytes().to_vec();
            d.extend(cur.to_le_bytes());
            d.extend(max.to_le_bytes());
            d
        };
        m.apply(ops::OP_HPUpdate, &hp(5, 30, 120));
        assert_eq!(m.me.hp_pct, 25);
        // another spawn's update does not touch ours
        m.apply(ops::OP_HPUpdate, &hp(9, 1, 100));
        assert_eq!(m.me.hp_pct, 25);
        // a zero maximum is ignored
        m.apply(ops::OP_HPUpdate, &hp(5, 0, 0));
        assert_eq!(m.me.hp_pct, 25);
    }

    #[test]
    fn chat_and_garbage() {
        let mut m = Model::default();
        let ev = m.apply(
            ops::OP_ChannelMessage,
            &wire::channel_message_out(8, "", "hi"),
        );
        assert!(matches!(&ev[0], Event::Chat(c) if c.text == "hi"));
        // truncated and unknown packets never panic
        for op in [
            ops::OP_ZoneEntry,
            ops::OP_ClientUpdate,
            ops::OP_HPUpdate,
            ops::OP_NewZone,
        ] {
            m.apply(op, &[1, 2, 3]);
        }
        assert!(m.spawns.is_empty());
    }

    #[test]
    fn doors_and_objects_follow_the_packets() {
        let mut m = Model::default();
        let mut d = vec![0u8; 200];
        d[..5].copy_from_slice(b"DOOR1");
        d[60] = 4;
        d[100..105].copy_from_slice(b"DOOR2");
        d[160] = 5;
        d[163] = 1; // inverted
        let ev = m.apply(ops::OP_SpawnDoor, &d);
        assert_eq!(ev, vec![Event::Doors(2)]);
        assert!(!m.doors[&4].open);
        let ev = m.apply(ops::OP_MoveDoor, &[4, 2]);
        assert_eq!(ev, vec![Event::DoorMoved { id: 4, open: true }]);
        m.apply(ops::OP_MoveDoor, &[4, 3]);
        assert!(!m.doors[&4].open);
        // an inverted door: action 3 opens it
        m.apply(ops::OP_MoveDoor, &[5, 3]);
        assert!(m.doors[&5].open);
        let mut o = 9u32.to_le_bytes().to_vec();
        o.extend(b"IT63\x00");
        o.extend([0u8; 12]);
        o.extend([0u8; 16]);
        o.extend([0u8; 12]);
        o.extend(0u32.to_le_bytes());
        assert_eq!(m.apply(ops::OP_GroundSpawn, &o), vec![Event::Object(9)]);
        let click = [9u8, 0, 0, 0, 1, 0, 0, 0];
        assert_eq!(
            m.apply(ops::OP_ClickObject, &click),
            vec![Event::ObjectGone(9)]
        );
        assert!(m.objects.is_empty());
        // unknown ids and short packets are ignored
        assert!(m.apply(ops::OP_MoveDoor, &[99, 2]).is_empty());
        assert!(m.apply(ops::OP_GroundSpawn, &[1, 2]).is_empty());
    }

    #[test]
    fn despawn_clears_target() {
        let mut m = Model::default();
        m.spawns.insert(5, Spawn::default());
        m.target = Some(5);
        let ev = m.apply(ops::OP_DeleteSpawn, &[5, 0, 0, 0, 1]);
        assert_eq!(ev, vec![Event::Target(None), Event::Despawn(5)]);
        assert_eq!(m.target, None);
    }
}
