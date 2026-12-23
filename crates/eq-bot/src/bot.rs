//! The bot: login flow, then a zone task that keeps the world model current and carries out actions.

use std::net::{IpAddr, SocketAddr};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use eq_rof2::{EmuOp, ops};
use tokio::sync::broadcast;
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};

use crate::login;
use crate::model::{Event, Model};
use crate::net::Link;
use crate::wire::{self, CharEntry};

pub type Result<T> = std::result::Result<T, BotError>;

#[derive(Debug, Clone)]
pub struct BotError(pub String);
impl std::fmt::Display for BotError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}
impl std::error::Error for BotError {}
impl From<String> for BotError {
    fn from(s: String) -> Self {
        BotError(s)
    }
}
impl From<&str> for BotError {
    fn from(s: &str) -> Self {
        BotError(s.into())
    }
}

/// Where the bot may connect. It never talks to any other address: the zone server world names must
/// be on the world's host (or one of `allowed_hosts`).
#[derive(Clone, Debug)]
pub struct Config {
    /// the loginserver's RoF2 (SoD) UDP port; None to skip it and give world a session key
    pub login_addr: Option<SocketAddr>,
    /// world's client UDP port
    pub world_addr: SocketAddr,
    /// the server list id to play (default: the first listed)
    pub server_id: Option<u32>,
    /// hosts a zone server may be on besides world's and the loginserver's
    pub allowed_hosts: Vec<IpAddr>,
    /// connect to the zone at this host instead of the one in OP_ZoneServerInfo (must be allowed)
    pub zone_host: Option<IpAddr>,
    /// network and phase timeout
    pub timeout: Duration,
    /// movement speed in units per second (default 28 = run speed 0.7 * 40)
    pub speed: f32,
    /// record every packet (the differential harness)
    pub capture: Option<crate::net::Capture>,
    /// how long the bot waits between world's OP_ZoneServerInfo and its connection to that zone
    /// (default 150 ms). World sends the zone its record of the client and the client the zone's address
    /// at the same moment; a zone that gets OP_ZoneEntry before the record drops the packet without an
    /// answer (upstream too: "failed zone auth check"). A real client needs seconds to get there; a bot
    /// on the same machine got there in 8 ms and lost that race (Acceptance run 47185153625, arm64).
    pub zone_connect_delay: Duration,
    /// how long the bot waits after leaving a zone before it comes back to world (a slow client)
    pub world_return_delay: Duration,
    /// ask for the AA tables during the zone-in like the client does (OP_SendAAStats, OP_SendAATable, OP_UpdateAA);
    /// off by default: only the AA scenarios want the hundreds of packets
    pub request_aa: bool,
}

impl Config {
    pub fn new(world_addr: SocketAddr) -> Config {
        Config {
            login_addr: None,
            world_addr,
            server_id: None,
            allowed_hosts: vec![],
            zone_host: None,
            timeout: Duration::from_secs(10),
            speed: 28.0,
            capture: None,
            zone_connect_delay: Duration::from_millis(150),
            world_return_delay: Duration::ZERO,
            request_aa: false,
        }
    }

    pub(crate) async fn link(&self, to: SocketAddr, label: &'static str) -> Result<Link> {
        Ok(Link::connect_cap(to, self.timeout, self.capture.clone().map(|c| (c, label))).await?)
    }

    fn host_allowed(&self, ip: IpAddr) -> bool {
        ip == self.world_addr.ip()
            || self.login_addr.is_some_and(|l| l.ip() == ip)
            || self.allowed_hosts.contains(&ip)
    }
}

fn wop(op: EmuOp) -> u16 {
    eq_rof2::opcodes().emu_to_eq(op)
}
fn eop(w: u16) -> EmuOp {
    eq_rof2::opcodes().eq_to_emu(w)
}
fn send(l: &Link, op: EmuOp, body: &[u8]) {
    l.send(wop(op), body)
}

/// Wait on a link for one packet with emu opcode `op`; others go to `other`.
async fn expect(
    l: &mut Link,
    op: EmuOp,
    t: Duration,
    mut other: impl FnMut(EmuOp, &[u8]),
) -> Result<Vec<u8>> {
    let end = tokio::time::Instant::now() + t;
    loop {
        let left = end.saturating_duration_since(tokio::time::Instant::now());
        match tokio::time::timeout(left, l.recv()).await {
            Err(_) => return Err(format!("no {op:?} within {t:?}").into()),
            Ok(None) => return Err(format!("session closed waiting for {op:?}").into()),
            Ok(Some((w, d))) => {
                let o = eop(w);
                if o == op {
                    return Ok(d);
                }
                other(o, &d);
            }
        }
    }
}

/// Open the world session and log in with the loginserver's account id and key.
async fn world_login(cfg: &Config, ls_id: u32, key: &str, zoning: bool) -> Result<Link> {
    let mut l = cfg.link(cfg.world_addr, "world").await?;
    let mut li = vec![0u8; 464];
    let s = format!("{ls_id}\0{key}");
    li[..s.len().min(63)].copy_from_slice(&s.as_bytes()[..s.len().min(63)]);
    li[188] = zoning as u8;
    send(&l, ops::OP_SendLoginInfo, &li);
    let _ = &mut l;
    Ok(l)
}

/// The zone server world named, checked against the config.
fn zone_addr(cfg: &Config, ip: &str, port: u16) -> Result<SocketAddr> {
    let host: IpAddr = match cfg.zone_host {
        Some(h) => h,
        None => ip
            .parse()
            .map_err(|_| BotError(format!("zone server host {ip:?} is not an IP address")))?,
    };
    if !cfg.host_allowed(host) {
        return Err(format!("world sent us to {host}, which is not in the bot's config").into());
    }
    Ok(SocketAddr::new(host, port))
}

#[derive(Debug)]
enum Cmd {
    Send(EmuOp, Vec<u8>),
    Chat(u32, String, String),
    MoveTo(f32, f32, f32),
    /// turn on the spot toward (x, y)
    Face(f32, f32),
    Stop,
    Target(u16),
    Attack(bool),
    Camp(Duration),
    Logout,
    ZoneTo(u16, u16),
    HoldZoneChange(u32),
    SlowReturn(Duration),
    Shutdown,
}

/// Subscription to the bot's events.
pub struct Events {
    rx: broadcast::Receiver<Event>,
}

impl Events {
    pub async fn next(&mut self) -> Option<Event> {
        loop {
            match self.rx.recv().await {
                Ok(e) => return Some(e),
                Err(broadcast::error::RecvError::Lagged(_)) => continue,
                Err(_) => return None,
            }
        }
    }

    /// The first event matching `pred` within `timeout`.
    pub async fn wait_for(
        &mut self,
        pred: impl Fn(&Event) -> bool,
        timeout: Duration,
    ) -> Result<Event> {
        let end = tokio::time::Instant::now() + timeout;
        loop {
            let left = end.saturating_duration_since(tokio::time::Instant::now());
            match tokio::time::timeout(left, self.next()).await {
                Err(_) => return Err(format!("no matching event within {timeout:?}").into()),
                Ok(None) => return Err("event stream closed".into()),
                Ok(Some(e)) if pred(&e) => return Ok(e),
                Ok(Some(_)) => {}
            }
        }
    }
}

/// What OP_CharacterCreate needs (the combination and the stats come from the server's tables).
#[derive(Clone, Debug, Default)]
pub struct CharSpec {
    pub name: String,
    pub race: u32,
    pub class: u32,
    pub deity: u32,
    pub start_zone: u32,
    pub gender: u32,
    /// STR, DEX, AGI, STA, INT, WIS, CHA
    pub stats: [u32; 7],
}

pub struct Bot {
    cfg: Config,
    login: Option<Link>,
    auth: Option<(u32, String)>,
    world: Option<Link>,
    model: Arc<Mutex<Model>>,
    events: broadcast::Sender<Event>,
    cmd: Option<UnboundedSender<Cmd>>,
    task: Option<tokio::task::JoinHandle<()>>,
}

impl Bot {
    /// Open the first session: the loginserver when the config has one, else nothing yet (world is
    /// contacted by `login_world`).
    pub async fn connect(cfg: Config) -> Result<Bot> {
        let login = match cfg.login_addr {
            Some(a) => Some(cfg.link(a, "login").await?),
            None => None,
        };
        Ok(Bot {
            cfg,
            login,
            auth: None,
            world: None,
            model: Arc::default(),
            events: broadcast::channel(8192).0,
            cmd: None,
            task: None,
        })
    }

    pub fn events(&self) -> Events {
        Events {
            rx: self.events.subscribe(),
        }
    }

    /// A copy of the current world model.
    pub fn model(&self) -> Model {
        self.model.lock().unwrap().clone()
    }

    /// Read the model without cloning it.
    pub fn with_model<T>(&self, f: impl FnOnce(&Model) -> T) -> T {
        f(&self.model.lock().unwrap())
    }

    /// The first event matching `pred` within `timeout`, from now on. Subscribe first with
    /// `events()` when the action that causes the event comes before this call; `wait_until` has no
    /// such race.
    pub async fn wait_for(
        &self,
        pred: impl Fn(&Event) -> bool,
        timeout: Duration,
    ) -> Result<Event> {
        self.events().wait_for(pred, timeout).await
    }

    /// Poll the model until `pred` holds.
    pub async fn wait_until(&self, pred: impl Fn(&Model) -> bool, timeout: Duration) -> Result<()> {
        let end = tokio::time::Instant::now() + timeout;
        loop {
            if self.with_model(&pred) {
                return Ok(());
            }
            if tokio::time::Instant::now() >= end {
                return Err(format!("condition not met within {timeout:?}").into());
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }

    fn publish(&self, e: Event) {
        let _ = self.events.send(e);
    }

    /// Log in at the loginserver, play on the configured server and open the world session. Returns
    /// the account's characters.
    pub async fn login(&mut self, user: &str, pass: &str) -> Result<Vec<CharEntry>> {
        let t = self.cfg.timeout;
        let mut l = self
            .login
            .take()
            .ok_or("no login_addr in the config (use login_world)")?;
        let r = login::login(&mut l, user, pass, t).await?;
        self.publish(Event::LoginAccepted {
            lsid: r.accepted.lsid,
        });
        let id = match self.cfg.server_id {
            Some(id) => id,
            None => r.servers.first().ok_or("the server list is empty")?.id,
        };
        login::play(&mut l, id, t).await?;
        self.login = Some(l);
        self.login_world(r.accepted.lsid, &r.accepted.key).await
    }

    /// Open the world session with a loginserver account id and key (what `login` obtains).
    pub async fn login_world(&mut self, ls_id: u32, key: &str) -> Result<Vec<CharEntry>> {
        let mut w = world_login(&self.cfg, ls_id, key, false).await?;
        self.auth = Some((ls_id, key.to_string()));
        let d = expect(&mut w, ops::OP_SendCharInfo, self.cfg.timeout, |_, _| {}).await?;
        let chars = wire::char_select(&d).ok_or("bad OP_SendCharInfo")?;
        self.world = Some(w);
        self.publish(Event::CharacterList(chars.clone()));
        Ok(chars)
    }

    /// Create a character (OP_ApproveName, then OP_CharacterCreate); returns the new character list.
    pub async fn create_character(&mut self, c: &CharSpec) -> Result<Vec<CharEntry>> {
        let t = self.cfg.timeout;
        let w = self.world.as_mut().ok_or("not logged in to world")?;
        let mut na = vec![0u8; 72];
        na[..c.name.len().min(63)].copy_from_slice(&c.name.as_bytes()[..c.name.len().min(63)]);
        na[64..68].copy_from_slice(&c.race.to_le_bytes());
        na[68..72].copy_from_slice(&c.class.to_le_bytes());
        send(w, ops::OP_ApproveName, &na);
        let r = expect(w, ops::OP_ApproveName, t, |_, _| {}).await?;
        if r != [1] {
            return Err(format!("name {:?} was not approved", c.name).into());
        }
        let mut cc: eq_rof2::structs::rof2::CharCreate_Struct = eq_rof2::pod::zeroed();
        (cc.gender, cc.race, cc.class_, cc.deity, cc.start_zone) =
            (c.gender, c.race, c.class, c.deity, c.start_zone);
        (cc.STR, cc.DEX, cc.AGI, cc.STA, cc.INT, cc.WIS, cc.CHA) = (
            c.stats[0], c.stats[1], c.stats[2], c.stats[3], c.stats[4], c.stats[5], c.stats[6],
        );
        send(w, ops::OP_CharacterCreate, eq_rof2::pod::bytes(&cc));
        let d = expect(w, ops::OP_SendCharInfo, t, |_, _| {}).await?;
        let chars = wire::char_select(&d).ok_or("bad OP_SendCharInfo")?;
        self.publish(Event::CharacterList(chars.clone()));
        Ok(chars)
    }

    /// Send any client packet to world at character select (emu opcode, RoF2 body).
    pub fn world_send(&self, op: EmuOp, body: &[u8]) -> Result<()> {
        send(
            self.world.as_ref().ok_or("not logged in to world")?,
            op,
            body,
        );
        Ok(())
    }

    /// Wait for a packet from world at character select; other packets are dropped.
    pub async fn world_expect(&mut self, op: EmuOp, t: Duration) -> Result<Vec<u8>> {
        let w = self.world.as_mut().ok_or("not logged in to world")?;
        expect(w, op, t, |_, _| {}).await
    }

    /// True when world ends the session within `t` (what it still sends before that is dropped).
    pub async fn world_closed(&mut self, t: Duration) -> bool {
        let Some(w) = self.world.as_mut() else {
            return true;
        };
        let end = tokio::time::Instant::now() + t;
        loop {
            let left = end.saturating_duration_since(tokio::time::Instant::now());
            match tokio::time::timeout(left, w.recv()).await {
                Err(_) => return false,
                Ok(None) => {
                    self.world = None;
                    return true;
                }
                Ok(Some(_)) => {}
            }
        }
    }

    /// Enter the world as `name`, follow world to the zone server and zone in (through
    /// OP_ClientReady and the zone's first OP_ClientUpdate about us).
    pub async fn enter_world(&mut self, name: &str) -> Result<()> {
        let t = self.cfg.timeout;
        let mut w = self.world.take().ok_or("not logged in to world")?;
        let mut ew = vec![0u8; 72];
        ew[..name.len().min(63)].copy_from_slice(&name.as_bytes()[..name.len().min(63)]);
        send(&w, ops::OP_EnterWorld, &ew);
        let d = expect(&mut w, ops::OP_ZoneServerInfo, t, |_, _| {}).await?;
        let (ip, port) = wire::zone_server_info(&d).ok_or("bad OP_ZoneServerInfo")?;
        let addr = zone_addr(&self.cfg, &ip, port)?;
        self.publish(Event::ZoneServer { ip, port });
        self.model.lock().unwrap().me.name = name.to_string();
        tokio::time::sleep(self.cfg.zone_connect_delay).await;
        let zone = self.cfg.link(addr, "zone").await?;
        let (cmd, rx) = unbounded_channel();
        let mut sub = self.events();
        let task = ZoneTask {
            zone,
            world: Some(w),
            cfg: self.cfg.clone(),
            auth: self.auth.clone().unwrap_or_default(),
            model: self.model.clone(),
            events: self.events.clone(),
            cmd: rx,
            stage: Stage::WaitProfile,
            seq: 0,
            walk: None,
            attacking: false,
            logout_at: None,
            logout_zeros: None,
            zeros: 0,
            zoning_zeros: None,
            zoning_to: 0,
            zone_change_hold: None,
            ready_at: None,
        };
        self.task = Some(tokio::spawn(task.run()));
        self.cmd = Some(cmd);
        sub.wait_for(|e| *e == Event::ZonedIn, t + Duration::from_secs(5))
            .await
            .map_err(|e| BotError(format!("zone-in did not finish: {e}")))?;
        // The zone answers OP_ClientReady with its own word on where every mob stands, we included
        // (Client::SendMobPositions). A step we walked before that arrives would be overwritten by it,
        // so the zone-in ends with it. A server that does not send it within 5 s is entered all the same.
        let _ = self
            .wait_until(|m| m.me.placed > 0, Duration::from_secs(5))
            .await;
        Ok(())
    }

    fn cmd(&self, c: Cmd) {
        if let Some(t) = &self.cmd {
            let _ = t.send(c);
        }
    }

    /// Keep the reply to the next zone request back until an OP_FormattedMessage with this string id has arrived:
    /// for a message the zone being left sends on its own tick, which a prompt reply can beat.
    pub fn hold_zone_change(&self, string_id: u32) {
        self.cmd(Cmd::HoldZoneChange(string_id));
    }

    /// Send any client packet (emu opcode, RoF2 body).
    pub fn send_raw(&self, op: EmuOp, body: Vec<u8>) {
        self.cmd(Cmd::Send(op, body));
    }
    /// /find: OP_FindPersonRequest for a spawn (the server answers with OP_FindPersonReply)
    pub fn find_person(&self, spawn_id: u16) {
        // RoF2::structs::FindPersonRequest_Struct (40 bytes): the spawn id is at 4
        let mut b = vec![0u8; 40];
        b[4..8].copy_from_slice(&u32::from(spawn_id).to_le_bytes());
        self.send_raw(ops::OP_FindPersonRequest, b);
    }
    pub fn say(&self, text: &str) {
        self.cmd(Cmd::Chat(8, String::new(), text.into()));
    }
    pub fn shout(&self, text: &str) {
        self.cmd(Cmd::Chat(3, String::new(), text.into()));
    }
    pub fn ooc(&self, text: &str) {
        self.cmd(Cmd::Chat(5, String::new(), text.into()));
    }
    pub fn tell(&self, to: &str, text: &str) {
        self.cmd(Cmd::Chat(7, to.into(), text.into()));
    }
    /// Walk in a straight line to (x, y, z), sending position updates at the client's 10 Hz cadence.
    pub fn move_to(&self, x: f32, y: f32, z: f32) {
        self.cmd(Cmd::MoveTo(x, y, z));
    }
    /// Turn on the spot toward (x, y), as a player does before an auto attack (the zone swings only at a target
    /// within about 56 degrees of the facing, and not at one that is exactly where we stand).
    pub fn face(&self, x: f32, y: f32) {
        self.cmd(Cmd::Face(x, y));
    }
    /// `move_to`, then wait until the model says we are there.
    pub async fn move_to_and_wait(&self, x: f32, y: f32, z: f32, timeout: Duration) -> Result<()> {
        self.move_to(x, y, z);
        self.wait_until(
            |m| (m.me.x - x).abs() < 0.5 && (m.me.y - y).abs() < 0.5 && (m.me.z - z).abs() < 0.5,
            timeout,
        )
        .await
    }
    pub fn stop(&self) {
        self.cmd(Cmd::Stop);
    }
    pub fn target_id(&self, id: u16) {
        self.cmd(Cmd::Target(id));
    }
    /// Target the spawn with this name (NPC names match with spaces for underscores); false if unknown.
    pub fn target_name(&self, name: &str) -> bool {
        let id = self.with_model(|m| m.spawn_by_name(name).map(|s| s.info.id as u16));
        id.map(|id| self.target_id(id)).is_some()
    }
    /// OP_MoveItem between two (inventory type, slot) positions of the RoF2 numbering (main
    /// inventory is type 0, the cursor is slot 33); sub and augment index are -1 (none).
    pub fn move_item(&self, from: (i16, i16), to: (i16, i16), count: u32) {
        let mut b = Vec::with_capacity(28);
        for (t, sl) in [from, to] {
            for v in [t, 0, sl, -1, -1, 0] {
                b.extend(v.to_le_bytes());
            }
        }
        b.extend(count.to_le_bytes());
        self.send_raw(ops::OP_MoveItem, b);
    }
    /// Move the item in a general slot into a sub-slot of the bag in another general slot.
    pub fn move_item_to_bag(&self, from_slot: i16, bag_slot: i16, sub: i16) {
        self.model.lock().unwrap().inv.remove(&from_slot);
        let mut b = Vec::with_capacity(28);
        for v in [0i16, 0, from_slot, -1, -1, 0, 0, 0, bag_slot, sub, -1, 0] {
            b.extend(v.to_le_bytes());
        }
        b.extend(0u32.to_le_bytes());
        self.send_raw(ops::OP_MoveItem, b);
    }
    /// OP_ClickDoor for the door with this id (a door of the zone's OP_SpawnDoor).
    pub fn click_door(&self, door_id: u8) {
        let me = self.with_model(|m| m.me.id);
        self.send_raw(ops::OP_ClickDoor, wire::click_door(door_id, me));
    }
    /// OP_ClickObject for an object or ground spawn (its drop id).
    pub fn click_object(&self, drop_id: u32) {
        let me = self.with_model(|m| u32::from(m.me.id));
        self.send_raw(ops::OP_ClickObject, wire::click_object(drop_id, me));
    }
    pub fn auto_attack(&self, on: bool) {
        self.cmd(Cmd::Attack(on));
    }
    /// /camp: send OP_Camp, then OP_Logout after `wait` (the real client's 30 s countdown; the Bazaar
    /// camps instantly). Resolves when the server finished the logout.
    pub async fn camp(&self, wait: Duration) -> Result<()> {
        let mut e = self.events();
        self.cmd(Cmd::Camp(wait));
        e.wait_for(|e| *e == Event::Disconnected, wait + self.cfg.timeout)
            .await
            .map(|_| ())
    }
    /// OP_Logout without a camp countdown.
    pub fn logout(&self) {
        self.cmd(Cmd::Logout);
    }
    /// From now on wait `d` between leaving a zone and coming back to world (a slow client).
    pub fn slow_return(&self, d: Duration) {
        self.cmd(Cmd::SlowReturn(d));
    }
    /// Ask to zone to `zone_id` (the client's OP_ZoneChange); follows world to the new zone on success.
    pub fn zone_to(&self, zone_id: u16, instance: u16) {
        self.cmd(Cmd::ZoneTo(zone_id, instance));
    }
    /// Request to loot a corpse (OP_LootRequest).
    pub fn loot_request(&self, corpse_id: u32) {
        self.send_raw(ops::OP_LootRequest, corpse_id.to_le_bytes().to_vec());
    }
    /// Take an item from a corpse (OP_LootItem).
    pub fn loot_item(&self, corpse_id: u32, slot_id: u16) {
        let me = self.with_model(|m| m.me.id as u32);
        self.send_raw(ops::OP_LootItem, wire::loot_item(corpse_id, me, slot_id));
    }
    /// End looting a corpse (OP_EndLootRequest).
    pub fn end_loot(&self, corpse_id: u32) {
        self.send_raw(ops::OP_EndLootRequest, corpse_id.to_le_bytes().to_vec());
    }
    /// Open a merchant shop window (OP_ShopRequest).
    pub fn open_shop(&self, merchant_id: u32) {
        let me = self.with_model(|m| m.me.id as u32);
        self.send_raw(ops::OP_ShopRequest, wire::click_merchant(merchant_id, me));
    }
    /// Buy an item from a merchant (OP_ShopPlayerBuy).
    pub fn buy_item(&self, merchant_id: u32, slot_id: u32) {
        self.send_raw(ops::OP_ShopPlayerBuy, wire::buy_item(merchant_id, slot_id));
    }
    /// Sell an item to a merchant (OP_ShopPlayerSell).
    pub fn sell_item(&self, merchant_id: u32, inventory_slot: u32) {
        self.send_raw(
            ops::OP_ShopPlayerSell,
            wire::sell_item(merchant_id, inventory_slot),
        );
    }
    /// Close a merchant shop window (OP_ShopEnd).
    pub fn close_shop(&self) {
        self.send_raw(ops::OP_ShopEnd, vec![]);
    }
    /// Cast a spell (OP_CastSpell).
    pub fn cast_spell(&self, spell_id: u32, target_id: u32, slot: u32) {
        self.send_raw(
            ops::OP_CastSpell,
            wire::cast_spell(spell_id, target_id, slot),
        );
    }
    /// Activate an alternate advancement ability (OP_AAAction, action 0; `rank_id` is the id of the rank
    /// the client owns, `target_id` the spawn it is aimed at).
    pub fn aa_activate(&self, rank_id: u32, target_id: u32) {
        let mut b = 0u32.to_le_bytes().to_vec();
        b.extend(rank_id.to_le_bytes());
        b.extend(target_id.to_le_bytes());
        b.extend(0u32.to_le_bytes());
        self.send_raw(ops::OP_AAAction, b);
    }
    /// Invite a player to group (OP_GroupInvite).
    pub fn group_invite(&self, target_name: &str) {
        let my_name = self.with_model(|m| m.me.name.clone());
        self.send_raw(
            ops::OP_GroupInvite,
            wire::group_invite(target_name, &my_name),
        );
    }
    /// Accept a group invite (OP_GroupFollow).
    pub fn group_accept(&self, inviter_name: &str) {
        let my_name = self.with_model(|m| m.me.name.clone());
        self.send_raw(
            ops::OP_GroupFollow,
            wire::group_follow(inviter_name, &my_name),
        );
    }
    /// Buy one rank of a leadership ability (OP_PurchaseLeadershipAA).
    pub fn purchase_leadership_aa(&self, ability: u32) {
        self.send_raw(ops::OP_PurchaseLeadershipAA, ability.to_le_bytes().to_vec());
    }
    /// Disband from group (OP_GroupDisband).
    pub fn group_disband(&self) {
        let my_name = self.with_model(|m| m.me.name.clone());
        self.send_raw(ops::OP_GroupDisband, wire::group_disband(&my_name));
    }
    /// Send group chat (/gsay).
    pub fn group_say(&self, text: &str) {
        self.cmd(Cmd::Chat(2, String::new(), text.into()));
    }
    /// Ask a player to trade (OP_TradeRequest to their spawn id).
    pub fn trade_request(&self, to: u32) {
        let me = u32::from(self.with_model(|m| m.me.id));
        self.send_raw(ops::OP_TradeRequest, wire::trade_pair(to, me));
    }
    /// Agree to a trade a player asked for (OP_TradeRequestAck).
    pub fn trade_request_ack(&self, to: u32) {
        let me = u32::from(self.with_model(|m| m.me.id));
        self.send_raw(ops::OP_TradeRequestAck, wire::trade_pair(to, me));
    }
    /// Click Accept in the trade window (OP_TradeAcceptClick).
    pub fn trade_accept(&self, with: u32) {
        let me = u32::from(self.with_model(|m| m.me.id));
        self.send_raw(ops::OP_TradeAcceptClick, wire::trade_pair(with, me));
    }
    /// Cancel the trade (OP_CancelTrade).
    pub fn trade_cancel(&self, with: u32) {
        let me = u32::from(self.with_model(|m| m.me.id));
        self.send_raw(ops::OP_CancelTrade, wire::trade_pair(me, with));
    }
    /// Move an item between two server slots (OP_MoveItem); trade slots are 3000-3007, the cursor 33.
    pub fn move_item_slot(&self, from: u32, to: u32, count: u32) {
        self.send_raw(ops::OP_MoveItem, wire::move_item_slot(from, to, count));
        // the model follows the bot's own move (a whole stack): an item goes where it is put, what was there
        // goes back to where it came from; the trade window and the bags are not tracked
        let mut m = self.model.lock().unwrap();
        let (from, to) = (from as i16, to as i16);
        if let Some(item) = m.inv.remove(&from) {
            if let Some(old) = m.inv.remove(&to) {
                m.inv.insert(from, old);
            }
            if (22..=33).contains(&to) {
                m.inv.insert(to, item);
            }
        }
    }
    /// The lowest possession slot the bot knows this item in (its own model of what it carries).
    pub fn item_slot(&self, item_id: u32) -> Option<i16> {
        self.with_model(|m| m.inv.iter().find(|e| *e.1 == item_id).map(|e| *e.0))
    }
    /// The bot gave that slot's item away (sold, sent by parcel, destroyed).
    pub fn forget_slot(&self, slot: i16) {
        self.model.lock().unwrap().inv.remove(&slot);
    }
    /// Move coin (OP_MoveCoin): slot 1 is the purse, 3 the trade window; type 0 copper .. 3 platinum.
    pub fn move_coin(&self, from: i32, to: i32, coin_type: i32, amount: i32) {
        self.send_raw(
            ops::OP_MoveCoin,
            wire::move_coin(from, to, coin_type, amount),
        );
    }
    /// How many packets with this opcode have arrived so far.
    pub fn op_count(&self, op: EmuOp) -> u64 {
        self.with_model(|m| m.op_counts.get(&op.0).copied().unwrap_or(0))
    }
    /// Wait until more than `since` packets with this opcode have arrived; false on timeout.
    pub async fn wait_op(&self, op: EmuOp, since: u64, timeout: Duration) -> bool {
        self.wait_until(
            |m| m.op_counts.get(&op.0).copied().unwrap_or(0) > since,
            timeout,
        )
        .await
        .is_ok()
    }
    /// A pet command (OP_PetCommands: command, target spawn id).
    pub fn pet_command(&self, command: u32, target: u32) {
        let mut b = command.to_le_bytes().to_vec();
        b.extend(target.to_le_bytes());
        b.extend(0u32.to_le_bytes());
        self.send_raw(ops::OP_PetCommands, b);
    }
    /// Destroy the item on the cursor (OP_DeleteItem from slot 33).
    pub fn destroy_cursor(&self) {
        self.send_raw(ops::OP_DeleteItem, wire::destroy_cursor());
        self.forget_slot(33);
    }
    /// Guild chat (/gu, channel 0).
    pub fn guild_say(&self, text: &str) {
        self.cmd(Cmd::Chat(0, String::new(), text.into()));
    }
    /// Accept a task by id without a quest offer (OP_AcceptNewTask).
    pub fn accept_task(&self, task_id: u32) {
        self.send_raw(ops::OP_AcceptNewTask, wire::accept_new_task(task_id));
    }
    /// Accept the shared task that the NPC with this entity id offered (OP_SharedTaskAcceptNew).
    pub fn accept_shared_task(&self, task_id: u32, master: u32) {
        self.send_raw(
            ops::OP_SharedTaskAcceptNew,
            wire::shared_task_accept(task_id, master),
        );
    }
    /// Combine what is in the container at this main inventory slot (OP_TradeSkillCombine).
    pub fn combine(&self, container_slot: i16) {
        self.send_raw(ops::OP_TradeSkillCombine, wire::combine(container_slot));
    }
    /// Combine what is in the world container the bot has open (OP_TradeSkillCombine, slot 1000).
    pub fn combine_world(&self) {
        self.send_raw(ops::OP_TradeSkillCombine, wire::combine_slot(1000));
    }
    /// Invite a player to the raid (OP_RaidInvite, RaidCommandInvite).
    pub fn raid_invite(&self, target_name: &str) {
        let my_name = self.with_model(|m| m.me.name.clone());
        self.send_raw(
            ops::OP_RaidInvite,
            wire::raid_general(3, target_name, &my_name, 0),
        );
    }
    /// Accept a raid invite (RaidCommandAcceptInvite).
    pub fn raid_accept(&self, inviter_name: &str) {
        let my_name = self.with_model(|m| m.me.name.clone());
        self.send_raw(
            ops::OP_RaidInvite,
            wire::raid_general(1, inviter_name, &my_name, 0),
        );
    }
    /// Move a raid member to a raid group, 0xFFFFFFFF = ungrouped (RaidCommandMoveGroup).
    pub fn raid_move(&self, member: &str, group: u32) {
        let my_name = self.with_model(|m| m.me.name.clone());
        self.send_raw(
            ops::OP_RaidInvite,
            wire::raid_general(6, &my_name, member, group),
        );
    }
    /// Delegate (or take away) the raid main assist (OP_RaidDelegateAbility 3).
    pub fn raid_delegate_assist(&self, name: &str) {
        self.send_raw(ops::OP_RaidDelegateAbility, wire::delegate_ability(3, name));
    }
    /// Delegate (or take away) the raid marker (OP_RaidDelegateAbility 4).
    pub fn raid_delegate_marker(&self, name: &str) {
        self.send_raw(ops::OP_RaidDelegateAbility, wire::delegate_ability(4, name));
    }
    /// Mark the target with 1 to 3 for the raid (OP_DoGroupLeadershipAbility 16).
    pub fn raid_mark_npc(&self, number: u32) {
        self.send_raw(
            ops::OP_DoGroupLeadershipAbility,
            wire::do_group_leadership_ability(16, number),
        );
    }
    /// Clear the raid's marks (OP_RaidClearNPCMarks).
    pub fn raid_clear_marks(&self) {
        self.send_raw(ops::OP_RaidClearNPCMarks, vec![]);
    }
    /// Give a group role to a member, role 1 tank, 2 assist, 3 puller; toggle 0 takes it away.
    pub fn group_role(&self, name: &str, role: u32, toggle: u8) {
        self.send_raw(ops::OP_GroupRoles, wire::group_role(name, role, toggle));
    }
    /// Mark the target with 1 to 3 for the group (OP_DoGroupLeadershipAbility 0).
    pub fn group_mark_npc(&self, number: u32) {
        self.send_raw(
            ops::OP_DoGroupLeadershipAbility,
            wire::do_group_leadership_ability(0, number),
        );
    }
    /// Make one extended target slot take a type (OP_XTargetRequest).
    pub fn xtarget_request(&self, slot: u32, ty: u32, name: &str) {
        self.send_raw(
            ops::OP_XTargetRequest,
            wire::xtarget_request(slot, ty, name),
        );
    }
    /// Raid chat (/rs).
    pub fn raid_say(&self, text: &str) {
        self.cmd(Cmd::Chat(15, String::new(), text.into()));
    }
    /// Total incoming packets decoded into the model.
    pub fn packets_seen(&self) -> u64 {
        self.with_model(|m| m.packets_seen)
    }
}

impl Drop for Bot {
    fn drop(&mut self) {
        self.cmd(Cmd::Shutdown);
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Stage {
    WaitProfile,
    WaitNewZone,
    WaitObjects,
    WaitReady,
    InZone,
}

struct Walk {
    to: (f32, f32, f32),
}

struct ZoneTask {
    zone: Link,
    world: Option<Link>,
    cfg: Config,
    auth: (u32, String),
    model: Arc<Mutex<Model>>,
    events: broadcast::Sender<Event>,
    cmd: UnboundedReceiver<Cmd>,
    stage: Stage,
    seq: u16,
    walk: Option<Walk>,
    attacking: bool,
    logout_at: Option<tokio::time::Instant>,
    /// `zeros` when OP_Logout was sent: its two replies are the next two (zoning brought earlier ones)
    logout_zeros: Option<u32>,
    zeros: u32,
    /// `zeros` when a zone change was requested: the real client sends OP_DeleteSpawn on the
    /// OP_PreLogoutReply and goes to world on the OP_LogoutReply (both wire opcode 0)
    zoning_zeros: Option<u32>,
    /// the zone the pending OP_ZoneChange asked for
    zoning_to: u16,
    /// `hold_zone_change`: the string id waited for and the OP_ZoneChange kept back
    zone_change_hold: Option<(u32, Option<Vec<u8>>)>,
    ready_at: Option<tokio::time::Instant>,
}

impl ZoneTask {
    fn publish(&self, e: Event) {
        let _ = self.events.send(e);
    }

    fn name(&self) -> String {
        self.model.lock().unwrap().me.name.clone()
    }

    fn zone_entry(&self) {
        let name = self.name();
        let mut b = vec![0u8; 76];
        b[4..4 + name.len().min(63)].copy_from_slice(&name.as_bytes()[..name.len().min(63)]);
        send(&self.zone, ops::OP_ZoneEntry, &b);
    }

    async fn run(mut self) {
        self.zone_entry();
        let mut tick = tokio::time::interval(Duration::from_millis(100));
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        loop {
            tokio::select! {
                p = self.zone.recv() => match p {
                    Some((w, d)) => self.on_packet(w, d).await,
                    None => break,
                },
                c = self.cmd.recv() => match c {
                    Some(Cmd::Shutdown) | None => break,
                    Some(c) => self.on_cmd(c),
                },
                _ = tick.tick() => self.on_tick(),
            }
            if self.stage == Stage::InZone && self.logout_zeros.is_some_and(|z| self.zeros >= z + 2)
            {
                break;
            }
        }
        self.publish(Event::Disconnected);
    }

    async fn on_packet(&mut self, w: u16, d: Vec<u8>) {
        let op = eop(w);
        if w == 0 {
            // OP_PreLogoutReply / OP_LogoutReply share the unmapped wire opcode 0 in patch_RoF2.conf;
            // so does every other opcode the zone has no RoF2 number for, but those carry a body
            if !d.is_empty() {
                return;
            }
            self.zeros += 1;
            if let Some(z0) = self.zoning_zeros {
                match self.zeros - z0 {
                    1 => {
                        let id = self.model.lock().unwrap().me.id;
                        send(
                            &self.zone,
                            ops::OP_DeleteSpawn,
                            &u32::from(id).to_le_bytes(),
                        );
                    }
                    2 => {
                        self.zoning_zeros = None;
                        eprintln!("[eq-bot] zoning on the OP_LogoutReply");
                        if let Err(e) = self.rezone().await {
                            eprintln!("[eq-bot] zoning failed: {e}");
                            self.publish(Event::Disconnected);
                        }
                    }
                    _ => {}
                }
            }
            return;
        }
        let events = self.model.lock().unwrap().apply(op, &d);
        match op {
            ops::OP_PlayerProfile if self.stage == Stage::WaitProfile => {
                self.stage = Stage::WaitNewZone
            }
            ops::OP_NewZone if self.stage == Stage::WaitNewZone => {
                if self.cfg.request_aa {
                    for op in [ops::OP_SendAAStats, ops::OP_SendAATable, ops::OP_UpdateAA] {
                        send(&self.zone, op, &[]);
                    }
                }
                send(&self.zone, ops::OP_ReqClientSpawn, &[]);
                self.stage = Stage::WaitObjects;
            }
            ops::OP_WorldObjectsSent if self.stage == Stage::WaitObjects => {
                send(&self.zone, ops::OP_WorldObjectsSent, &[]);
                self.stage = Stage::WaitReady;
                // the zone's last zone-in packet is OP_RaidUpdate; go ahead without it after 2 s
                self.ready_at = Some(tokio::time::Instant::now() + Duration::from_secs(2));
            }
            ops::OP_RaidUpdate if self.stage == Stage::WaitReady => self.client_ready(),
            ops::OP_RequestClientZoneChange => {
                // one zone request at a time: a second one is cancelled by the zone (success 1 naming
                // the current zone), which must not be read as the answer to the first
                if self.zoning_zeros.is_none()
                    && let Some((z, i, ry, rx, zz)) = wire::request_zone_change(&d)
                {
                    // the zone is the one the client is in (a teleport inside the zone): the client moves itself and
                    // tells the zone where it is, it does not zone (`Client::ZonePC` for the same zone, zoning.cpp:932)
                    let (here, inst, id, h) = {
                        let m = self.model.lock().unwrap();
                        (m.me.zone_id, m.me.instance, m.me.id, m.me.heading)
                    };
                    if z == here && i == inst {
                        self.seq = self.seq.wrapping_add(1);
                        send(
                            &self.zone,
                            ops::OP_ClientUpdate,
                            &wire::client_update(self.seq, id, rx, ry, zz, h, (0.0, 0.0, 0.0)),
                        );
                        {
                            let mut m = self.model.lock().unwrap();
                            (m.me.x, m.me.y, m.me.z) = (rx, ry, zz);
                        }
                        self.walk = None;
                        self.publish(Event::Position { id });
                    } else {
                        self.zoning_zeros = Some(self.zeros);
                        self.zoning_to = z;
                        let n = self.name();
                        let body = wire::zone_change(&n, z, i, ry, rx, zz);
                        match &mut self.zone_change_hold {
                            Some((_, held)) => *held = Some(body),
                            None => send(&self.zone, ops::OP_ZoneChange, &body),
                        }
                    }
                }
            }
            ops::OP_FormattedMessage => {
                // FormattedMessage_Struct: the string id is at 4
                if let Some((id, _)) = self.zone_change_hold
                    && d.get(4..8) == Some(&id.to_le_bytes()[..])
                    && let Some((_, Some(body))) = self.zone_change_hold.take()
                {
                    send(&self.zone, ops::OP_ZoneChange, &body);
                }
            }
            // the zone sends a dead player home (Client::Death without hover): the client asks to zone to its
            // bind (the bind zone, or this one when the packet says 0) and follows world there on success
            ops::OP_ZonePlayerToBind if d.len() >= 16 => {
                if self.zoning_zeros.is_none() {
                    let f = |i: usize| f32::from_le_bytes([d[i], d[i + 1], d[i + 2], d[i + 3]]);
                    let (zone, inst) = (
                        u16::from_le_bytes([d[0], d[1]]),
                        u16::from_le_bytes([d[2], d[3]]),
                    );
                    let (z, i) = if zone == 0 {
                        let m = self.model.lock().unwrap();
                        (m.me.zone_id, m.me.instance)
                    } else {
                        (zone, inst)
                    };
                    self.zoning_zeros = Some(self.zeros);
                    self.zoning_to = z;
                    let n = self.name();
                    send(
                        &self.zone,
                        ops::OP_ZoneChange,
                        &wire::zone_change(&n, z, i, f(8), f(4), f(12)),
                    );
                }
            }
            ops::OP_ZoneChange => {
                let reply = wire::zone_change_reply(&d);
                // a refused zone request (success 0 or an error) ends it: the next request is answered
                if reply.is_some_and(|(_, _, success)| success != 1) {
                    self.zoning_zeros = None;
                }
                // SendZoneCancel also says success 1, naming the current zone: only the zone asked for is a go
                if let Some((z, _, success)) = reply
                    && success == 1
                    && z == self.zoning_to
                    && self.zoning_zeros.take().is_some()
                    && let Err(e) = self.rezone().await
                {
                    eprintln!("[eq-bot] zoning failed: {e}");
                    self.publish(Event::Disconnected);
                }
            }
            _ => {}
        }
        for e in events {
            self.publish(e);
        }
    }

    fn client_ready(&mut self) {
        send(&self.zone, ops::OP_ClientReady, &[]);
        self.stage = Stage::InZone;
        self.ready_at = None;
        self.publish(Event::ZonedIn);
    }

    /// Reconnect to world as a zoning client and follow it to the next zone.
    async fn rezone(&mut self) -> Result<()> {
        let t = self.cfg.timeout;
        let (id, key) = self.auth.clone();
        let name = self.name();
        self.world = None;
        tokio::time::sleep(self.cfg.world_return_delay).await;
        let mut w = world_login(&self.cfg, id, &key, true).await?;
        // World sends OP_EnterWorld to a zoning client; client replies with OP_EnterWorld
        let _ = expect(&mut w, ops::OP_EnterWorld, t, |_, _| {}).await?;
        let mut ew = vec![0u8; 72];
        ew[..name.len().min(63)].copy_from_slice(&name.as_bytes()[..name.len().min(63)]);
        send(&w, ops::OP_EnterWorld, &ew);
        let d = expect(&mut w, ops::OP_ZoneServerInfo, t, |_, _| {}).await?;
        let (ip, port) = wire::zone_server_info(&d).ok_or("bad OP_ZoneServerInfo")?;
        let addr = zone_addr(&self.cfg, &ip, port)?;
        self.publish(Event::ZoneServer { ip, port });
        tokio::time::sleep(self.cfg.zone_connect_delay).await;
        self.zone = self.cfg.link(addr, "zone").await?;
        self.world = Some(w);
        self.model.lock().unwrap().reset_zone();
        self.stage = Stage::WaitProfile;
        self.walk = None;
        self.zone_entry();
        Ok(())
    }

    fn on_cmd(&mut self, c: Cmd) {
        match c {
            Cmd::Send(op, b) => send(&self.zone, op, &b),
            Cmd::Chat(ch, target, text) => send(
                &self.zone,
                ops::OP_ChannelMessage,
                &wire::channel_message_out(ch, &target, &text),
            ),
            Cmd::MoveTo(x, y, z) => self.walk = Some(Walk { to: (x, y, z) }),
            Cmd::Face(x, y) => self.face_toward(x, y),
            Cmd::Stop => self.walk = None,
            Cmd::Target(id) => {
                send(&self.zone, ops::OP_TargetMouse, &(id as u32).to_le_bytes());
                self.model.lock().unwrap().target = Some(id);
                self.publish(Event::Target(Some(id)));
            }
            Cmd::Attack(on) => {
                self.attacking = on;
                send(&self.zone, ops::OP_AutoAttack, &(on as u32).to_le_bytes());
            }
            Cmd::Camp(wait) => {
                send(&self.zone, ops::OP_Camp, &[]);
                self.logout_at = Some(tokio::time::Instant::now() + wait);
            }
            Cmd::Logout => self.send_logout(),
            Cmd::ZoneTo(z, i) => {
                self.zoning_zeros = Some(self.zeros);
                self.zoning_to = z;
                let (n, me) = {
                    let m = self.model.lock().unwrap();
                    (m.me.name.clone(), m.me.clone())
                };
                send(
                    &self.zone,
                    ops::OP_ZoneChange,
                    &wire::zone_change(&n, z, i, me.y, me.x, me.z),
                );
            }
            Cmd::HoldZoneChange(id) => self.zone_change_hold = Some((id, None)),
            Cmd::SlowReturn(d) => self.cfg.world_return_delay = d,
            Cmd::Shutdown => {}
        }
    }

    fn send_logout(&mut self) {
        send(&self.zone, ops::OP_Logout, &[]);
        self.logout_zeros = Some(self.zeros);
        self.logout_at = None;
    }

    /// Send our own position with a heading toward (x, y), without moving.
    fn face_toward(&mut self, x: f32, y: f32) {
        if self.stage != Stage::InZone {
            return;
        }
        let (id, px, py, pz) = {
            let m = self.model.lock().unwrap();
            (m.me.id, m.me.x, m.me.y, m.me.z)
        };
        let (dx, dy) = (x - px, y - py);
        if dx.abs() + dy.abs() <= 0.01 {
            return;
        }
        let h = heading_toward(dx, dy);
        self.seq = self.seq.wrapping_add(1);
        send(
            &self.zone,
            ops::OP_ClientUpdate,
            &wire::client_update(self.seq, id, px, py, pz, h, (0.0, 0.0, 0.0)),
        );
        self.model.lock().unwrap().me.heading = h;
        self.publish(Event::Position { id });
    }

    fn on_tick(&mut self) {
        let now = tokio::time::Instant::now();
        if self.stage == Stage::WaitReady && self.ready_at.is_some_and(|t| now >= t) {
            self.client_ready();
        }
        if self.logout_at.is_some_and(|t| now >= t) {
            self.send_logout();
        }
        if self.stage != Stage::InZone {
            return;
        }
        let Some(walk) = &self.walk else { return };
        let step = self.cfg.speed * 0.1;
        let (id, from, heading) = {
            let m = self.model.lock().unwrap();
            (m.me.id, (m.me.x, m.me.y, m.me.z), m.me.heading)
        };
        let (dx, dy, dz) = (walk.to.0 - from.0, walk.to.1 - from.1, walk.to.2 - from.2);
        let dist = (dx * dx + dy * dy + dz * dz).sqrt();
        let arrived = dist <= step;
        let (nx, ny, nz) = if arrived {
            walk.to
        } else {
            (
                from.0 + dx / dist * step,
                from.1 + dy / dist * step,
                from.2 + dz / dist * step,
            )
        };
        // shortcut: heading is atan2(dx, dy) scaled to 0..512 (0 = +y); the real client's table is
        // not reproduced
        let h = if dx.abs() + dy.abs() > 0.01 {
            heading_toward(dx, dy)
        } else {
            heading
        };
        let vel = if arrived {
            (0.0, 0.0, 0.0)
        } else {
            (dx / dist * step, dy / dist * step, dz / dist * step)
        };
        self.seq = self.seq.wrapping_add(1);
        send(
            &self.zone,
            ops::OP_ClientUpdate,
            &wire::client_update(self.seq, id, nx, ny, nz, h, vel),
        );
        {
            let mut m = self.model.lock().unwrap();
            (m.me.x, m.me.y, m.me.z, m.me.heading) = (nx, ny, nz, h);
        }
        self.publish(Event::Position { id });
        if arrived {
            self.walk = None;
            self.publish(Event::Arrived);
        }
    }
}

/// The heading (0..512, 0 = +y, clockwise toward +x) of a step of (dx, dy).
/// shortcut: the real client's table is not reproduced
fn heading_toward(dx: f32, dy: f32) -> f32 {
    (dx.atan2(dy).to_degrees().rem_euclid(360.0)) * 512.0 / 360.0
}
