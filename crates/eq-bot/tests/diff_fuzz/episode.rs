//! The episode: what one fuzz character does, and the pure function from a seed to one. No database, no bot: the
//! catalog (what the content tables offer) is plain data, so the generator is a function of `(seed, catalog)` and
//! an episode prints as text a person can read and `parse` reads back (a replay).

use std::collections::BTreeSet;
use std::fmt::Write as _;

/// splitmix64: the same sequence on every platform, no dependency
pub struct Rng(pub u64);

impl Rng {
    pub fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }
    /// 0..n (n > 0)
    pub fn below(&mut self, n: usize) -> usize {
        (self.next() % n.max(1) as u64) as usize
    }
    pub fn chance(&mut self, percent: u64) -> bool {
        self.next() % 100 < percent
    }
    pub fn pick<'a, T>(&mut self, v: &'a [T]) -> Option<&'a T> {
        if v.is_empty() {
            None
        } else {
            Some(&v[self.below(v.len())])
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct SpellRow {
    pub id: u32,
    pub level: u32,
    pub target: u32,
    pub good: bool,
    pub cast_ms: u32,
    pub recovery_ms: u32,
    pub pet: bool,
}

/// a gear candidate: server slot (the bit of `items.slots`), the item, the level it needs
#[derive(Clone, Debug, PartialEq)]
pub struct ItemRow {
    pub slot: u8,
    pub id: u32,
    pub req: u32,
    /// what it does besides being worn, as bits: 1 a proc, 2 a click (`FX_CLICK`), 4 a focus, 8 a worn effect (items.proceffect,
    /// clickeffect, focuseffect, worneffect above 0)
    pub fx: u8,
}

/// bit 2 of `ItemRow::fx` (the others: 1 a proc, 4 a focus, 8 a worn effect, which need no action: wearing the item is enough)
pub const FX_CLICK: u8 = 2;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct ClassCat {
    pub class: u32,
    pub spells: Vec<SpellRow>,
    /// disciplines (no mana, an endurance cost) the class has
    pub discs: Vec<SpellRow>,
    /// combat ability skills with the first level the class has them at
    pub skills: Vec<(u32, u32)>,
    /// the first level the class has Feign Death at
    pub feign: Option<u32>,
    pub gear: Vec<ItemRow>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Catalog {
    pub classes: Vec<ClassCat>,
    /// (npc_types id, level)
    pub npcs: Vec<(u32, u32)>,
    /// every episode ends with a `cut` (`EQBOT_FUZZ_CUT=1`)
    pub cut_all: bool,
    /// items of any kind (a bag, a book, an augment, a stack, a charm-file item) a character may carry in its general slots
    pub misc: Vec<u32>,
    /// bags (item id, the slots it has) for a general slot: with things inside
    pub bags: Vec<(u32, u32)>,
    /// the no-drop items (`items.nodrop` 0)
    pub nodrop: BTreeSet<u32>,
}

/// The first server slot inside the bag in general slot `general` (invbag::GENERAL_BAGS_BEGIN 4010, 200 a bag:
/// rof2_limits.h:225).
fn bag_slot(general: u8) -> u16 {
    4010 + 200 * u16::from(general - 23)
}

/// Whether a client lets what general slot `slot` holds into a trade window: neither it nor anything in it is no-drop (the
/// server kicks a client that tries).
fn tradeable(slot: u8, gear: &[(u8, u32)], store: &[(u16, u32)], nodrop: &BTreeSet<u32>) -> bool {
    let bag = bag_slot(slot);
    let held = gear.iter().filter(|g| g.0 == slot).map(|g| g.1);
    let inside = store
        .iter()
        .filter(|s| (bag..bag + 200).contains(&s.0))
        .map(|s| s.1);
    held.chain(inside).all(|id| !nodrop.contains(&id))
}

/// `IsDiscipline` (spdat.cpp:1160): no mana and an endurance cost or upkeep. No spell book holds one, so it goes in no gem; a
/// spell with mana and an endurance cost is an ordinary one.
pub fn is_discipline(mana: i32, cost: i32, upkeep: i32) -> bool {
    mana == 0 && (cost != 0 || upkeep != 0)
}

#[derive(Clone, Debug, PartialEq)]
pub enum Action {
    /// auto attack for this many seconds
    Melee(u32),
    /// a spell on the target NPC (or on oneself when it can only target oneself)
    Cast(u32),
    /// a spell on oneself
    Buff(u32),
    /// OP_CombatAbility with this skill
    Skill(u32),
    /// a pet spell
    Pet(u32),
    /// OP_PetCommands with this command
    PetCmd(u32),
    Sit,
    Stand,
    /// sit and wait this many seconds
    Med(u32),
    /// click the item worn in this slot (OP_ItemVerifyRequest): its click effect is cast
    Click(u8),
    /// camp and enter the world again (the zone-in)
    Zone,
    /// invite every mate; each accepts
    Group,
    /// leave the group
    Disband,
    /// invite every mate to the raid; each accepts
    Raid,
    /// open the merchant's window, buy its n-th item, sell the carried one back (n 5 and up sell the first worn piece too), close
    Shop(u32),
    /// use a discipline the character has learned (OP_CastSpell in the discipline slot)
    Disc(u32),
    /// the first mate that has this spell casts it on the leader
    MateCast(u32),
    /// hand the item carried in this general slot to the first mate (the merchant when there is none): a trade window, both accept
    Trade(u32),
    /// not an act: the window of the first zone-in, before the character does anything (the harness records it, no episode has it)
    Enter,
    /// a group or raid leader's act (`LEAD_OPS`): move a member, delegate, mark the NPC, a role, a chat line
    Lead(u32),
    /// open a window and cut it short, `what * 10 + how`: a cast (1), a trade (2) or a merchant (3) cut by a death (1), a
    /// camp (2) or a feign (3). The last action of an episode: what was in the window must end up in one place
    Cut(u32),
    /// walk out from the NPC, in one of 8 directions, and stay there
    Walk(u32),
    /// OP_Consider on the NPC
    Consider,
    /// walk to the NPC's corpse, open it, take from the first slots, close
    Loot,
    /// die of a fall, follow to the bind point, walk back to the NPC
    Die,
    /// a death, a helper cleric's Resurrection, the offer accepted and the corpse looted
    Rez,
    /// speak with a stock quest NPC (`TALK`), and throw away what it summons
    Talk(u32),
    /// mail through the chat server (`mail::send`): to itself and read (0), to nobody (1), to itself and deleted (2)
    Mail(u32),
    /// OP_Forage
    Forage,
    /// the carried fishing pole into the primary slot, OP_Fishing, the two swapped back
    Fish,
    /// walk to the n-th door of the zone, click it, walk back
    Door(u32),
    /// combine what is in the session's kit (general slot 30, `KIT`)
    Craft,
    /// through a zone line into the second zone and back through another
    Cross,
    /// camp, the character's rows seeded again, enter: both stacks are alike again (a session's, `session`)
    Reset,
}

/// (the stock quest NPC, what is said to it): `diff_death/quests/<name>.lua`
pub const TALK: [(&str, &[&str]); 2] = [
    (
        "Baxok_Curhunter",
        &[
            "Hail, Baxok_Curhunter",
            "new recruit",
            "serve the crown",
            "trades",
        ],
    ),
    ("Kimble_Nogflop", &["Hail, Kimble_Nogflop", "regurgitonic"]),
];

pub const CUT_CAST: u32 = 1;
pub const CUT_TRADE: u32 = 2;
pub const CUT_SHOP: u32 = 3;
pub const CUT_DIE: u32 = 1;
pub const CUT_CAMP: u32 = 2;
pub const CUT_FEIGN: u32 = 3;

/// What `Action::Lead(n)` does, by n (the fuzzer's wording; mod.rs `do_action` is the one that sends them)
pub const LEAD_OPS: [(u32, &str); 7] = [
    (1, "raid: move the first mate to raid group 2"),
    (2, "raid: delegate the main assist to the first mate"),
    (3, "raid: mark the NPC 1"),
    (4, "group: make the first mate the tank"),
    (5, "group: mark the NPC 1"),
    (6, "group chat"),
    (7, "raid chat"),
];

impl Action {
    /// an action that is about the other characters of the episode
    pub fn needs_mates(&self) -> bool {
        matches!(
            self,
            Action::Group | Action::Disband | Action::Raid | Action::Lead(_) | Action::MateCast(_)
        )
    }
    /// "melee", "cast", ...: the kind a cluster is named by
    pub fn kind(&self) -> &'static str {
        match self {
            Action::Melee(_) => "melee",
            Action::Cast(_) => "cast",
            Action::Buff(_) => "buff",
            Action::Skill(_) => "skill",
            Action::Pet(_) => "pet",
            Action::PetCmd(_) => "petcmd",
            Action::Sit => "sit",
            Action::Stand => "stand",
            Action::Med(_) => "med",
            Action::Zone => "zone",
            Action::Click(_) => "click",
            Action::Group => "group",
            Action::Disband => "disband",
            Action::Raid => "raid",
            Action::Enter => "enter",
            Action::Shop(_) => "shop",
            Action::Trade(_) => "trade",
            Action::MateCast(_) => "matecast",
            Action::Disc(_) => "disc",
            Action::Lead(_) => "lead",
            Action::Cut(_) => "cut",
            Action::Walk(_) => "walk",
            Action::Consider => "consider",
            Action::Loot => "loot",
            Action::Die => "die",
            Action::Rez => "rez",
            Action::Talk(_) => "talk",
            Action::Mail(_) => "mail",
            Action::Forage => "forage",
            Action::Fish => "fish",
            Action::Door(_) => "door",
            Action::Craft => "craft",
            Action::Cross => "cross",
            Action::Reset => "reset",
        }
    }
    /// the spell, skill or command it is about
    pub fn arg(&self) -> Option<u32> {
        match self {
            Action::Melee(n)
            | Action::Med(n)
            | Action::Lead(n)
            | Action::Shop(n)
            | Action::Trade(n)
            | Action::MateCast(n)
            | Action::Disc(n)
            | Action::Walk(n)
            | Action::Door(n)
            | Action::Talk(n)
            | Action::Mail(n)
            | Action::Cut(n) => Some(*n),
            Action::Click(s) => Some(u32::from(*s)),
            Action::Cast(n)
            | Action::Buff(n)
            | Action::Skill(n)
            | Action::Pet(n)
            | Action::PetCmd(n) => Some(*n),
            _ => None,
        }
    }
    pub fn spell(&self) -> Option<u32> {
        match self {
            Action::Cast(s) | Action::Buff(s) | Action::Pet(s) => Some(*s),
            _ => None,
        }
    }
    /// the cell the statistics of this action are kept in: "cast:292", "melee", "skill:30"
    pub fn cell(&self) -> String {
        match self {
            Action::Cast(a)
            | Action::Buff(a)
            | Action::Skill(a)
            | Action::Pet(a)
            | Action::PetCmd(a)
            | Action::Lead(a)
            | Action::Shop(a)
            | Action::Trade(a)
            | Action::MateCast(a)
            | Action::Disc(a)
            | Action::Walk(a)
            | Action::Door(a)
            | Action::Talk(a)
            | Action::Mail(a)
            | Action::Cut(a) => {
                format!("{}:{a}", self.kind())
            }
            Action::Click(s) => format!("click:{s}"),
            _ => self.kind().to_string(),
        }
    }
    fn text(&self) -> String {
        match self.arg() {
            Some(a) => format!("act {} {a}", self.kind()),
            None => format!("act {}", self.kind()),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Episode {
    pub seed: u64,
    pub class: u32,
    pub level: u32,
    /// (server slot, item id)
    pub gear: Vec<(u8, u32)>,
    /// (server slot, item id) of what is in a bag of the general slots (4010 +), or in the bank (2000 +)
    pub store: Vec<(u16, u32)>,
    pub npc: u32,
    /// classes of the other characters that stand by and join the group (`Action::Group`)
    pub mates: Vec<u32>,
    /// the spell each mate has memorized for `Action::MateCast` (0: none)
    pub mate_spells: Vec<u32>,
    pub actions: Vec<Action>,
}

impl Episode {
    /// the spells memorized into gems 0.., in the order the actions first use them
    pub fn spells(&self) -> Vec<u32> {
        let mut v: Vec<u32> = vec![];
        for s in self.actions.iter().filter_map(Action::spell) {
            if !v.contains(&s) {
                v.push(s);
            }
        }
        v.truncate(8);
        v
    }

    /// the disciplines the character learned: the ones its actions use
    pub fn discs(&self) -> Vec<u32> {
        let mut v: Vec<u32> = vec![];
        for a in &self.actions {
            if let Action::Disc(d) = a
                && !v.contains(d)
            {
                v.push(*d);
            }
        }
        v
    }

    pub fn to_text(&self) -> String {
        let mut s = format!(
            "episode\nseed {}\nclass {}\nlevel {}\nnpc {}\n",
            self.seed, self.class, self.level, self.npc
        );
        if self.mate_spells.iter().any(|s| *s != 0) {
            s.push_str("mspells");
            for sp in &self.mate_spells {
                let _ = write!(s, " {sp}");
            }
            s.push('\n');
        }
        if !self.mates.is_empty() {
            s.push_str("mates");
            for c in &self.mates {
                let _ = write!(s, " {c}");
            }
            s.push('\n');
        }
        if !self.store.is_empty() {
            s.push_str("store");
            for (slot, id) in &self.store {
                let _ = write!(s, " {slot}={id}");
            }
            s.push('\n');
        }
        if !self.gear.is_empty() {
            s.push_str("gear");
            for (slot, id) in &self.gear {
                let _ = write!(s, " {slot}={id}");
            }
            s.push('\n');
        }
        for a in &self.actions {
            s.push_str(&a.text());
            s.push('\n');
        }
        s
    }

    /// One episode of `to_text`'s format.
    pub fn parse(text: &str) -> Result<Episode, String> {
        let mut e = Episode {
            seed: 0,
            class: 0,
            level: 1,
            gear: vec![],
            store: vec![],
            npc: 0,
            mates: vec![],
            mate_spells: vec![],
            actions: vec![],
        };
        for line in text
            .lines()
            .map(str::trim)
            .filter(|l| !l.is_empty() && !l.starts_with('#'))
        {
            let w: Vec<&str> = line.split_whitespace().collect();
            let num = |i: usize| -> Result<u64, String> {
                w.get(i)
                    .and_then(|x| x.parse().ok())
                    .ok_or(format!("a number in {line:?}"))
            };
            match w[0] {
                "episode" => {}
                "seed" => e.seed = num(1)?,
                "class" => e.class = num(1)? as u32,
                "level" => e.level = num(1)? as u32,
                "npc" => e.npc = num(1)? as u32,
                "mspells" => {
                    for p in &w[1..] {
                        e.mate_spells
                            .push(p.parse().map_err(|_| format!("spell in {line:?}"))?);
                    }
                }
                "mates" => {
                    for p in &w[1..] {
                        e.mates
                            .push(p.parse().map_err(|_| format!("class in {line:?}"))?);
                    }
                }
                "store" => {
                    for p in &w[1..] {
                        let (a, b) = p.split_once('=').ok_or(format!("slot=item in {line:?}"))?;
                        e.store.push((
                            a.parse().map_err(|_| format!("slot in {line:?}"))?,
                            b.parse().map_err(|_| format!("item in {line:?}"))?,
                        ));
                    }
                }
                "gear" => {
                    for p in &w[1..] {
                        let (a, b) = p.split_once('=').ok_or(format!("slot=item in {line:?}"))?;
                        e.gear.push((
                            a.parse().map_err(|_| format!("slot in {line:?}"))?,
                            b.parse().map_err(|_| format!("item in {line:?}"))?,
                        ));
                    }
                }
                "act" => {
                    let n = || num(2).map(|x| x as u32);
                    e.actions.push(match *w.get(1).ok_or("an action")? {
                        "melee" => Action::Melee(n()?),
                        "cast" => Action::Cast(n()?),
                        "buff" => Action::Buff(n()?),
                        "skill" => Action::Skill(n()?),
                        "pet" => Action::Pet(n()?),
                        "petcmd" => Action::PetCmd(n()?),
                        "click" => {
                            Action::Click(n()?.try_into().map_err(|_| "a slot".to_string())?)
                        }
                        "sit" => Action::Sit,
                        "stand" => Action::Stand,
                        "med" => Action::Med(n()?),
                        "zone" => Action::Zone,
                        "group" => Action::Group,
                        "disband" => Action::Disband,
                        "raid" => Action::Raid,
                        "shop" => Action::Shop(n()?),
                        "trade" => Action::Trade(n()?),
                        "matecast" => Action::MateCast(n()?),
                        "disc" => Action::Disc(n()?),
                        "lead" => Action::Lead(n()?),
                        "cut" => Action::Cut(n()?),
                        "walk" => Action::Walk(n()?),
                        "consider" => Action::Consider,
                        "loot" => Action::Loot,
                        "die" => Action::Die,
                        "rez" => Action::Rez,
                        "talk" => Action::Talk(n()?),
                        "mail" => Action::Mail(n()?),
                        "forage" => Action::Forage,
                        "fish" => Action::Fish,
                        "door" => Action::Door(n()?),
                        "craft" => Action::Craft,
                        "cross" => Action::Cross,
                        "reset" => Action::Reset,
                        o => return Err(format!("unknown action {o:?}")),
                    })
                }
                o => return Err(format!("unknown line {o:?}")),
            }
        }
        if e.class == 0 || e.npc == 0 {
            return Err("an episode needs a class and an npc".into());
        }
        Ok(e)
    }

    /// Several episodes, blank-line separated at each `episode` line.
    pub fn parse_all(text: &str) -> Result<Vec<Episode>, String> {
        let mut out = vec![];
        let mut cur = String::new();
        // (the report's file says in a comment whether its run was still or live)
        for l in text.lines().filter(|l| !l.starts_with('#')) {
            if l.trim() == "episode" && !cur.trim().is_empty() {
                out.push(Episode::parse(&cur)?);
                cur.clear();
            }
            cur.push_str(l);
            cur.push('\n');
        }
        if !cur.trim().is_empty() {
            out.push(Episode::parse(&cur)?);
        }
        Ok(out)
    }

    /// does it have an act only a session has
    pub fn is_session(&self) -> bool {
        self.actions.iter().any(|a| {
            matches!(
                a,
                Action::Walk(_)
                    | Action::Consider
                    | Action::Loot
                    | Action::Die
                    | Action::Rez
                    | Action::Mail(_)
                    | Action::Forage
                    | Action::Fish
                    | Action::Door(_)
                    | Action::Craft
                    | Action::Cross
            )
        })
    }
    /// Every episode that drops one action, or a half of them (a long one: a quarter down to a sixteenth too): what the
    /// shrinker tries, the biggest drops first.
    pub fn smaller(&self) -> Vec<Episode> {
        let n = self.actions.len();
        let mut out = vec![];
        // without the mates (and so without the group), keeping at least one action
        let solo: Vec<Action> = self
            .actions
            .iter()
            .filter(|a| !a.needs_mates())
            .cloned()
            .collect();
        if !self.mates.is_empty() && !solo.is_empty() {
            out.push(Episode {
                mates: vec![],
                mate_spells: vec![],
                actions: solo,
                ..self.clone()
            });
        }
        let mut with = |actions: Vec<Action>| {
            if !actions.is_empty() && actions.len() < n {
                out.push(Episode {
                    actions,
                    ..self.clone()
                });
            }
        };
        if n >= 4 {
            with(self.actions[..n / 2].to_vec());
            with(self.actions[n / 2..].to_vec());
        }
        if n > 16 {
            for parts in [4, 8, 16] {
                let size = n.div_ceil(parts);
                for start in (0..n).step_by(size) {
                    let mut a = self.actions.clone();
                    a.drain(start..n.min(start + size));
                    with(a);
                }
            }
        }
        for i in 0..n {
            let mut a = self.actions.clone();
            a.remove(i);
            with(a);
        }
        out
    }
}

/// spell target types an episode can use: line of sight, group, PB area, single, self, targeted area, group v2
const USABLE: &[u32] = &[1, 3, 4, 5, 6, 8, 41];
/// the pet commands worth sending: health report, attack, follow, guard, sit, back off
const PET_COMMANDS: &[u32] = &[0, 2, 4, 5, 6, 28];
pub const MELEE_SECONDS: &[u32] = &[6, 10, 15, 20];

fn on_npc(s: &SpellRow) -> bool {
    !s.good && !s.pet && matches!(s.target, 1 | 3 | 4 | 5 | 8)
}
fn on_self(s: &SpellRow) -> bool {
    !s.pet && (matches!(s.target, 3 | 4 | 6 | 41) || (s.good && s.target == 5))
}

/// The episode of `seed`: a pure function of the catalog. None when the catalog has nothing to build one from.
pub fn generate(seed: u64, cat: &Catalog) -> Option<Episode> {
    generate_for(seed, cat, None)
}

/// `generate` for a given class and level (a session's further acts).
fn generate_for(seed: u64, cat: &Catalog, who: Option<(u32, u32)>) -> Option<Episode> {
    let mut r = Rng(seed ^ 0xE0E0_1234_5678_9ABC);
    r.next();
    let drawn = r.pick(&cat.classes)?;
    let cc = match who {
        Some((c, _)) => cat.classes.iter().find(|x| x.class == c)?,
        None => drawn,
    };
    let drawn = 1 + r.below(60) as u32;
    let level = who.map_or(drawn, |w| w.1);
    // the NPC: the closest level to the character's, within a band of 3 when there is one
    let band: Vec<&(u32, u32)> = cat
        .npcs
        .iter()
        .filter(|n| n.1.abs_diff(level) <= 3)
        .collect();
    let npc = if band.is_empty() {
        cat.npcs
            .iter()
            .min_by_key(|n| (n.1.abs_diff(level), n.0))?
            .0
    } else {
        r.pick(&band)?.0
    };
    // gear: most slots, one item each, of a level the character can use
    let mut gear: Vec<(u8, u32)> = vec![];
    let mut slots: Vec<u8> = cc.gear.iter().map(|g| g.slot).collect();
    slots.sort_unstable();
    slots.dedup();
    for s in slots {
        let cands: Vec<&ItemRow> = cc
            .gear
            .iter()
            .filter(|g| g.slot == s && g.req <= level)
            .collect();
        if r.chance(75)
            && let Some(g) = r.pick(&cands)
        {
            gear.push((s, g.id));
        }
    }
    let known: Vec<&SpellRow> = cc
        .spells
        .iter()
        .filter(|s| s.level <= level && USABLE.contains(&s.target))
        .collect();
    let nukes: Vec<&&SpellRow> = known.iter().filter(|s| on_npc(s)).collect();
    let goods: Vec<&&SpellRow> = known
        .iter()
        .filter(|s| s.good && !s.pet && s.target == 5)
        .collect();
    let buffs: Vec<&&SpellRow> = known.iter().filter(|s| on_self(s)).collect();
    let pets: Vec<&&SpellRow> = known.iter().filter(|s| s.pet).collect();
    let skills: Vec<&(u32, u32)> = cc.skills.iter().filter(|s| s.1 <= level).collect();
    let mut actions: Vec<Action> = vec![];
    let mut distinct: Vec<u32> = vec![];
    let want = 4 + r.below(7);
    let (mut pet_out, mut zoned) = (false, false);
    let mut tries = 0;
    while actions.len() < want && tries < 60 {
        tries += 1;
        // melee 3, a spell at the NPC 4, a good spell at the NPC 1, a buff 2, a skill 2, a pet 1, sit/stand/med 2, zone 1
        let a = match r.below(15) {
            0..=2 => Some(Action::Melee(*r.pick(MELEE_SECONDS)?)),
            3..=6 => r.pick(&nukes).map(|s| Action::Cast(s.id)),
            7 => r.pick(&goods).map(|s| Action::Cast(s.id)),
            8 | 9 => r.pick(&buffs).map(|s| Action::Buff(s.id)),
            10 | 11 => r.pick(&skills).map(|s| Action::Skill(s.0)),
            12 if !pets.is_empty() && !pet_out => {
                pet_out = true;
                r.pick(&pets).map(|s| Action::Pet(s.id))
            }
            12 if pet_out => Some(Action::PetCmd(*r.pick(PET_COMMANDS)?)),
            13 => Some(match r.below(3) {
                0 => Action::Sit,
                1 => Action::Stand,
                _ => Action::Med(6 * (1 + r.below(2) as u32)),
            }),
            14 if !zoned && r.chance(25) => {
                zoned = true;
                Some(Action::Zone)
            }
            _ => None,
        };
        let Some(a) = a else { continue };
        // eight gems: an episode that would need a ninth spell takes another action
        if let Some(s) = a.spell()
            && !distinct.contains(&s)
        {
            if distinct.len() == 8 {
                continue;
            }
            distinct.push(s);
        }
        actions.push(a);
        // a pet is followed by a command or two
        if matches!(actions.last(), Some(Action::Pet(_))) && r.chance(70) {
            actions.push(Action::PetCmd(*r.pick(PET_COMMANDS)?));
        }
    }
    if actions.is_empty() {
        actions.push(Action::Melee(12));
    }
    // a group: one or two other characters join (drawn last, so the episodes of the seeds without a group stay the same)
    let mut mates = vec![];
    if r.chance(25) {
        for _ in 0..=r.below(2) {
            mates.push(r.pick(&cat.classes)?.class);
        }
        actions.insert(r.below(actions.len().min(3) + 1), Action::Group);
        if r.chance(30) {
            let at = actions.iter().position(|a| *a == Action::Group)? + 1;
            actions.insert(at + r.below(actions.len() - at + 1), Action::Disband);
        }
    }
    // a click of a worn item that has a click effect (drawn last, like the group: the draws before it do not move)
    let clickable: Vec<u8> = gear
        .iter()
        .filter(|(s, id)| {
            cc.gear
                .iter()
                .any(|g| g.id == *id && g.slot == *s && g.fx & FX_CLICK != 0)
        })
        .map(|g| g.0)
        .collect();
    if !clickable.is_empty() && r.chance(50) {
        let s = clickable[r.below(clickable.len())];
        actions.insert(r.below(actions.len() + 1), Action::Click(s));
    }
    // a raid (before the group more often than after: a member of the leader's group cannot be invited) and a leader's acts after
    // both (drawn after everything else: the episodes of the older seeds do not move)
    if !mates.is_empty() {
        let g = actions.iter().position(|a| *a == Action::Group)?;
        if r.chance(40) {
            let at = if r.chance(60) {
                r.below(g + 1)
            } else {
                g + 1 + r.below(actions.len() - g)
            };
            actions.insert(at, Action::Raid);
        }
        let from = actions
            .iter()
            .rposition(|a| matches!(a, Action::Group | Action::Raid))?
            + 1;
        for _ in 0..r.below(3) {
            let op = LEAD_OPS[r.below(LEAD_OPS.len())].0;
            actions.insert(from + r.below(actions.len() - from + 1), Action::Lead(op));
        }
    }
    // what it carries: a few items of any kind in the general slots 23.. (the same list as the worn gear, slots 23 and up; drawn
    // before the visit so that the merchant has something to buy back)
    if !cat.misc.is_empty() && r.chance(60) {
        for k in 0..1 + r.below(4) as u8 {
            gear.push((23 + k, *r.pick(&cat.misc)?));
        }
    }
    // a discipline or two it has learned (drawn after the draws above: older seeds do not move)
    if r.chance(35) {
        let usable: Vec<u32> = cc
            .discs
            .iter()
            .filter(|d| d.level <= level)
            .map(|d| d.id)
            .collect();
        for _ in 0..1 + r.below(2) {
            if !usable.is_empty() {
                let d = usable[r.below(usable.len())];
                actions.insert(r.below(actions.len() + 1), Action::Disc(d));
            }
        }
    }
    // a spell a mate casts on the leader (a single target beneficial one of the mate's class it can have at the level)
    let mut mate_spells = vec![];
    for &mc in &mates {
        let sp = cat
            .classes
            .iter()
            .find(|c| c.class == mc)
            .map(|c| {
                c.spells
                    .iter()
                    .filter(|s| s.good && s.target == 5 && s.level <= level && !s.pet)
                    .map(|s| s.id)
                    .collect::<Vec<u32>>()
            })
            .unwrap_or_default();
        mate_spells.push(if sp.is_empty() || r.chance(30) {
            0
        } else {
            sp[r.below(sp.len())]
        });
    }
    if mate_spells.iter().all(|s| *s == 0) {
        mate_spells.clear();
    }
    for sp in mate_spells.iter().copied().filter(|s| *s != 0) {
        if r.chance(60) {
            actions.insert(r.below(actions.len() + 1), Action::MateCast(sp));
        }
    }
    // a bag with things in it, and a few things in the bank (a bag's contents sit at `bag_slot(slot) + k`)
    let mut store: Vec<(u16, u32)> = vec![];
    if !cat.bags.is_empty() && !cat.misc.is_empty() && r.chance(35) {
        let used = gear.iter().filter(|g| g.0 >= 23).count() as u8;
        let slot = 23 + used.min(7);
        let (bag, size) = *r.pick(&cat.bags)?;
        gear.push((slot, bag));
        for k in 0..r.below(size as usize + 1) {
            store.push((bag_slot(slot) + k as u16, *r.pick(&cat.misc)?));
        }
    }
    if !cat.misc.is_empty() && r.chance(35) {
        for k in 0..1 + r.below(4) as u16 {
            store.push((2000 + k, *r.pick(&cat.misc)?));
        }
    }
    // a trade of something it carries (drawn after the carried items it needs, before the visit)
    let carried: Vec<u8> = gear
        .iter()
        .map(|g| g.0)
        .filter(|s| *s >= 23 && tradeable(*s, &gear, &store, &cat.nodrop))
        .collect();
    if !carried.is_empty() && r.chance(50) {
        let s = carried[r.below(carried.len())];
        actions.insert(r.below(actions.len() + 1), Action::Trade(u32::from(s)));
    }
    // a visit to the merchant (drawn last, again: nothing before it moves)
    if r.chance(20) {
        actions.insert(
            r.below(actions.len() + 1),
            Action::Shop(1 + r.below(8) as u32),
        );
    }
    // a window cut short, last (drawn last: the draws before it do not move). A feign wants the skill at the level
    // (client_packet.cpp:6418): without it OP_FeignDeath is dropped
    if cat.cut_all || r.chance(10) {
        let mut whats = vec![CUT_SHOP];
        if actions.iter().any(|a| a.spell().is_some()) {
            whats.push(CUT_CAST);
        }
        if gear.iter().any(|g| g.0 >= 23) {
            whats.push(CUT_TRADE);
        }
        let mut hows = vec![CUT_DIE, CUT_CAMP];
        if cc.feign.is_some_and(|l| l <= level) {
            hows.push(CUT_FEIGN);
        }
        let what = whats[r.below(whats.len())];
        actions.push(Action::Cut(what * 10 + hows[r.below(hows.len())]));
    }
    Some(Episode {
        seed,
        class: cc.class,
        level,
        gear,
        store,
        npc,
        mates,
        mate_spells,
        actions,
    })
}

#[cfg(test)]
pub fn test_catalog() -> Catalog {
    let spell = |id, level, target, good, pet| SpellRow {
        id,
        level,
        target,
        good,
        cast_ms: 2000,
        recovery_ms: 500,
        pet,
    };
    let class = |class| ClassCat {
        class,
        discs: vec![spell(700 + class, 3, 6, true, false)],
        spells: vec![
            spell(100 + class, 1, 5, false, false),
            spell(200 + class, 5, 6, true, false),
            spell(300 + class, 8, 5, true, false),
            spell(400 + class, 4, 6, true, true),
        ],
        skills: vec![(10, 1), (30, 5)],
        feign: (class == 11).then_some(17),
        gear: (0..20)
            .map(|i| ItemRow {
                fx: if i % 4 == 0 { FX_CLICK } else { 0 },
                slot: [2, 13, 14, 17][i % 4],
                id: 1000 + i as u32,
                req: i as u32,
            })
            .collect(),
    };
    Catalog {
        classes: vec![class(1), class(2), class(11)],
        npcs: (1..=70).map(|l| (5000 + l, l)).collect(),
        cut_all: false,
        misc: (1..=40).map(|i| 9000 + i).collect(),
        bags: vec![(9500, 4), (9501, 8)],
        nodrop: BTreeSet::new(),
    }
}

/// the fishing pole and the bait a session carries, in general slots `generate` leaves free
const FISHING: [(u8, u32); 2] = [(31, 13100), (32, 13101)];

/// The session's tradeskill: a kit in general slot 30 with the two things of a recipe that cannot fail
/// (`diff_fuzz::seed` adds it).
pub const KIT: (u8, u32) = (30, 17128);
pub const KIT_PARTS: [u32; 2] = [1726, 5598];
pub const KIT_RESULT: u32 = 9124;

/// The most actions of a session between two `Reset`s: what a death that only one stack had can cost the compare.
pub const RESET_EVERY: usize = 10;

/// A play session of `seed`: one character does `len` or more things. Its setup is the episode of `seed`. It begins with
/// what every session does (walk, consider, fight, loot, hand something in, camp), so even a short one has all of it; then
/// the acts of that episode and of further ones of its class and level, with movement, consider, loot, death and return,
/// foraging, fishing and doors between them. No cut: a session goes on.
pub fn session(seed: u64, cat: &Catalog, len: usize) -> Option<Episode> {
    let mut s = generate(seed, cat)?;
    let who = Some((s.class, s.level));
    s.actions.retain(|a| !matches!(a, Action::Cut(_)));
    s.gear.extend(FISHING);
    // (a setup that carries eight things has none left for the kit: its combines are refused)
    if s.gear.iter().all(|g| g.0 != KIT.0) {
        s.gear.push(KIT);
        let at = bag_slot(KIT.0);
        s.store.extend([(at, KIT_PARTS[0]), (at + 1, KIT_PARTS[1])]);
    }
    let mut distinct = s.spells();
    let mut r = Rng(seed ^ 0x5E55_1011);
    // an NPC well under the character (an episode's is within 3 levels): a death that only one stack had stops the compare
    // until the next reset, and an even fight killed the character about once in 14 windows
    let under: Vec<&(u32, u32)> = cat
        .npcs
        .iter()
        .filter(|n| n.1 <= s.level.saturating_sub(5).max(1) && n.1 + 8 >= s.level)
        .collect();
    if let Some(n) = r.pick(&under) {
        s.npc = n.0;
    }
    let carried = (23..30u8).find(|slot| {
        s.gear.iter().any(|g| g.0 == *slot) && tradeable(*slot, &s.gear, &s.store, &cat.nodrop)
    });
    let hand_in = match carried {
        Some(slot) => slot,
        None => {
            let free = (23..30u8).find(|slot| s.gear.iter().all(|g| g.0 != *slot))?;
            let loose: Vec<u32> = cat
                .misc
                .iter()
                .copied()
                .filter(|i| !cat.nodrop.contains(i))
                .collect();
            s.gear.push((free, *r.pick(&loose)?));
            free
        }
    };
    let backbone = [
        Action::Walk(r.below(8) as u32),
        Action::Consider,
        Action::Melee(*r.pick(MELEE_SECONDS)?),
        Action::Loot,
        Action::Trade(u32::from(hand_in)),
        Action::Zone,
    ];
    s.actions.splice(0..0, backbone);
    let mut k = 0u64;
    while s.actions.len() < len && k < len as u64 {
        k += 1;
        for a in generate_for(seed.wrapping_add(k * 0x9E37_79B9), cat, who)?.actions {
            let fits = match a {
                // (its gear is the first episode's)
                Action::Cut(_) | Action::Click(_) => false,
                Action::Trade(n) => s
                    .gear
                    .iter()
                    .any(|g| u32::from(g.0) == n && tradeable(g.0, &s.gear, &s.store, &cat.nodrop)),
                Action::MateCast(n) => s.mate_spells.contains(&n),
                ref a => !a.needs_mates() || !s.mates.is_empty(),
            };
            if !fits {
                continue;
            }
            if let Some(sp) = a.spell()
                && !distinct.contains(&sp)
            {
                if distinct.len() == 8 {
                    continue;
                }
                distinct.push(sp);
            }
            s.actions.push(a);
        }
        for _ in 0..=r.below(4) {
            let a = match r.below(21) {
                0..=2 => Action::Walk(r.below(8) as u32),
                3 | 4 => Action::Consider,
                5 | 6 => Action::Loot,
                7 => Action::Die,
                8 => Action::Forage,
                9 => Action::Fish,
                10 => Action::Door(r.below(4) as u32),
                11 => Action::Craft,
                12 => Action::Cross,
                13 => Action::Rez,
                14 => Action::Talk(r.below(TALK.len()) as u32),
                15 => Action::Mail(r.below(3) as u32),
                _ => {
                    // a fight is followed by its loot
                    s.actions.push(Action::Melee(*r.pick(MELEE_SECONDS)?));
                    Action::Loot
                }
            };
            s.actions.push(a);
        }
    }
    let mut at = RESET_EVERY;
    while at < s.actions.len() {
        s.actions.insert(at, Action::Reset);
        at += RESET_EVERY + 1;
    }
    Some(s)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_character_with_the_skill_feigns() {
        let mut cat = test_catalog();
        cat.cut_all = true;
        let mut feigned = std::collections::BTreeSet::new();
        for seed in 0..3000 {
            let Some(ep) = generate(seed, &cat) else {
                continue;
            };
            if matches!(ep.actions.last(), Some(Action::Cut(n)) if n % 10 == CUT_FEIGN) {
                assert!(ep.class == 11 && ep.level >= 17, "{ep:?}");
                feigned.insert(ep.class);
            }
        }
        assert_eq!(feigned, std::collections::BTreeSet::from([11]));
    }

    #[test]
    fn only_a_discipline_is_kept_out_of_the_gems() {
        assert!(is_discipline(0, 10, 0) && is_discipline(0, 0, 24));
        // mana and endurance: a spell like any other; neither: too
        assert!(!is_discipline(50, 10, 0) && !is_discipline(0, 0, 0));
    }

    #[test]
    fn a_seed_gives_the_same_episode_and_text_reads_back() {
        let cat = test_catalog();
        let mut kinds = std::collections::BTreeSet::new();
        let mut grouped = 0;
        for seed in 0..300 {
            let a = generate(seed, &cat).unwrap();
            assert_eq!(a, generate(seed, &cat).unwrap());
            assert_eq!(Episode::parse(&a.to_text()).unwrap(), a, "{}", a.to_text());
            assert!(!a.actions.is_empty() && a.spells().len() <= 8);
            let n = cat.npcs.iter().find(|n| n.0 == a.npc).unwrap().1;
            assert!(n.abs_diff(a.level) <= 3, "the NPC is in the level band");
            // every spell is one of the class's at the level, every item needs no more than the level
            let cc = cat.classes.iter().find(|c| c.class == a.class).unwrap();
            for s in a.spells() {
                assert!(cc.spells.iter().any(|x| x.id == s && x.level <= a.level));
            }
            for (_, id) in a.gear.iter().filter(|g| g.0 < 23) {
                assert!(cc.gear.iter().any(|g| g.id == *id && g.req <= a.level));
            }
            kinds.extend(a.actions.iter().map(Action::kind));
            // a click names a worn item that has a click effect
            for act in &a.actions {
                if let Action::Click(slot) = act {
                    let id = a.gear.iter().find(|g| g.0 == *slot).unwrap().1;
                    assert!(cc.gear.iter().any(|g| g.id == id && g.fx & FX_CLICK != 0));
                }
            }
            // a group has someone to invite, and only a group has a Group action
            assert_eq!(!a.mates.is_empty(), a.actions.contains(&Action::Group));
            grouped += usize::from(!a.mates.is_empty());
        }
        assert!(kinds.len() >= 8, "{kinds:?}");
        assert!(kinds.contains("click"), "{kinds:?}");
        assert!(
            (30..=120).contains(&grouped),
            "{grouped} of 300 have a group"
        );
    }

    /// Before, a session traded a bag with a no-drop item in it and both servers kicked the character; and what was
    /// meant for the bag in slot 24 went into the one in slot 23, so no episode held a second bag's contents.
    #[test]
    fn a_bag_with_a_no_drop_item_is_not_traded() {
        let gear = [(23, 9500), (24, 9001)];
        let store = [(4010, 9002), (4210, 9003)];
        let nodrop = BTreeSet::from([9003]);
        assert!(tradeable(23, &gear, &store, &nodrop));
        assert!(!tradeable(24, &gear, &store, &nodrop));
    }

    #[test]
    fn a_session_is_long_keeps_its_setup_and_reads_back() {
        let cat = test_catalog();
        let s = session(3, &cat, 60).unwrap();
        assert!(s.actions.len() >= 60 && s.is_session());
        assert_eq!(session(3, &cat, 60).unwrap(), s);
        assert_eq!(Episode::parse(&s.to_text()).unwrap(), s);
        let base = generate(3, &cat).unwrap();
        assert_eq!((s.class, s.level), (base.class, base.level));
        // a weaker NPC than an episode's, and never long without a reset
        let npc = cat.npcs.iter().find(|n| n.0 == s.npc).unwrap();
        assert!(npc.1 + 5 <= s.level);
        assert!(
            s.actions
                .split(|a| *a == Action::Reset)
                .all(|c| c.len() <= RESET_EVERY)
        );
        assert!(!s.actions.iter().any(|a| matches!(a, Action::Cut(_))));
        // however short, a session walks, considers, fights, loots, hands in and camps
        for seed in 1..40 {
            let short = session(seed, &cat, 1).unwrap();
            let did: Vec<&str> = short.actions.iter().take(6).map(Action::kind).collect();
            assert_eq!(did[..2], ["walk", "consider"]);
            assert_eq!(did[3..], ["loot", "trade", "zone"]);
            assert!(matches!(short.actions[2], Action::Melee(_)));
        }
        assert!(!s.mates.is_empty() || !s.actions.iter().any(Action::needs_mates));
        // (a long one is cut in big pieces first)
        assert_eq!(
            s.smaller()[2].actions.len(),
            s.actions.len() - s.actions.len().div_ceil(4)
        );
    }

    #[test]
    fn several_episodes_and_the_shrink_candidates() {
        let cat = test_catalog();
        let eps: Vec<Episode> = (1..4).filter_map(|s| generate(s, &cat)).collect();
        let text: String = eps.iter().map(Episode::to_text).collect();
        assert_eq!(Episode::parse_all(&text).unwrap(), eps);
        assert_eq!(
            Episode::parse_all(&format!("# still\n{text}")).unwrap(),
            eps
        );
        let e = Episode {
            actions: vec![
                Action::Sit,
                Action::Stand,
                Action::Melee(8),
                Action::Zone,
                Action::Med(6),
            ],
            mates: vec![],
            ..eps[0].clone()
        };
        let c = e.smaller();
        // two halves and five single drops
        assert_eq!(c.len(), 7);
        assert!(
            c.iter()
                .all(|x| x.actions.len() < 5 && !x.actions.is_empty())
        );
        assert!(Episode::parse("seed 1").is_err());
        assert!(Episode::parse("class 1\nnpc 2\nact dance").is_err());
    }

    const GOLDEN: &str = "episode\nseed 1\nclass 1\nlevel 42\nnpc 5042\ngear 13=1013 14=1018 17=1015\nact sit\nact cast 101\nact cast 101\nact stand\nact cast 101\nact skill 30\nact med 12\nact cast 101\n";

    #[test]
    fn dropping_the_mates_keeps_an_action_and_a_seed_without_a_group_is_pinned() {
        let cat = test_catalog();
        let lone = Episode {
            mates: vec![2],
            actions: vec![Action::Group, Action::Disband],
            ..generate(1, &cat).unwrap()
        };
        assert!(
            lone.smaller()
                .iter()
                .all(|c| !c.actions.is_empty() && !c.mates.is_empty())
        );
        let with = Episode {
            actions: vec![Action::Group, Action::Melee(6)],
            ..lone
        };
        assert!(
            with.smaller()
                .iter()
                .any(|c| c.mates.is_empty() && c.actions == vec![Action::Melee(6)])
        );
        // the episodes of the seeds without a group do not move when the generator grows
        let e = (1..200)
            .filter_map(|s| generate(s, &cat))
            .find(|e| e.mates.is_empty())
            .unwrap();
        assert_eq!(e.to_text(), GOLDEN, "{}", e.to_text());
    }
}
