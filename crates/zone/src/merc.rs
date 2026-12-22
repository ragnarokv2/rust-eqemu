//! Mercenaries (track M of docs/bots-mercs-plan.md): the templates, the merchant window and the owner's
//! mercenary slots. C++: zone/merc.cpp (`Client::*Merc*`, `NPC::LoadMercenary*`), zone/zone.cpp
//! (`Zone::LoadMercenaryTemplates`), zone/client_packet.cpp (`Handle_OP_Mercenary*`).
//! With `Mercs:AllowMercs` false each handler does what upstream does with the rule off.

use std::collections::{BTreeMap, HashMap};

use eq_db_repos::tables::merc_stance_entries::MercStanceEntries;
use eq_db_repos::tables::mercs::Mercs;
use eq_rof2::ops::*;
use eq_rof2::pod::{bytes, zeroed};
use eq_rof2::structs::emu::{MercenaryDataUpdate_Struct, MercenaryMerchantList_Struct};

use crate::db::ok;
use crate::inventory::USE_NPC_RANGE2;
use crate::worldserver::chat;
use crate::{Server, log};

/// zone/merc.h MAXMERCS
pub const MAXMERCS: usize = 11;
/// zone/zonedb.h MaxMercStanceID
pub const MAX_MERC_STANCE_ID: usize = 9;
/// common/eq_packet_structs.h MAX_MERC, MAX_MERC_GRADES, MAX_MERC_STANCES
const MAX_MERC: usize = 100;
const MAX_MERC_GRADES: usize = 10;
const MAX_MERC_STANCES: usize = 10;
/// `Class::MercenaryLiaison`
pub const CLASS_MERCENARY_LIAISON: u8 = 71;
/// `static_cast<unsigned int>(ClientVersion())`: RoF2
const CLIENT_VERSION: u32 = crate::client::CLIENT_VERSION_ROF2 as u32;
/// the alternate currency of mercenary costs (Bayle Mark)
const ALT_CURRENCY_TYPE: u32 = 19;

/// zone/zonedb.h `MercStanceInfo`
#[derive(Clone, Copy, Debug)]
pub struct MercStanceInfo {
    pub proficiency_id: u8,
    pub class_id: u8,
    pub stance_id: u32,
    pub is_default: u8,
}

/// zone/zonedb.h `MercTemplate`
#[derive(Clone, Debug, Default)]
pub struct MercTemplate {
    pub merc_template_id: u32,
    pub merc_type: u32,
    pub merc_sub_type: u32,
    pub race_id: u16,
    pub class_id: u8,
    pub merc_npc_id: u32,
    pub proficiency_id: u8,
    pub tier_id: u8,
    pub cost_formula: u8,
    pub client_version: u32,
    pub stances: [u32; MAX_MERC_STANCE_ID],
}

/// `Zone::merc_templates` and `Zone::merc_stance_list`
#[derive(Default, Debug)]
pub struct MercTemplates {
    pub templates: BTreeMap<u32, MercTemplate>,
    pub stance_list: HashMap<u32, Vec<MercStanceInfo>>,
    /// `Zone::merc_spells_list`: by class
    pub spell_list: HashMap<u32, Vec<MercSpellEntry>>,
}

/// zone/zonedb.h `MercInfo`: one of the owner's mercenary slots
#[derive(Clone, Debug, Default)]
pub struct MercInfo {
    pub mercid: u32,
    pub slot: u8,
    pub merc_name: String,
    pub merc_template_id: u32,
    pub suspended_time: u32,
    pub is_suspended: bool,
    pub merc_timer_remaining: u32,
    pub gender: u8,
    pub merc_size: f32,
    pub state: i32,
    pub stance: u32,
    pub hp: i32,
    pub mana: i32,
    pub endurance: i32,
    pub face: u8,
    pub luclin_hair_style: u32,
    pub luclin_hair_color: u32,
    pub luclin_eye_color: u32,
    pub luclin_eye_color2: u32,
    pub luclin_beard_color: u32,
    pub luclin_beard: u32,
    pub drakkin_heritage: u32,
    pub drakkin_tattoo: u32,
    pub drakkin_details: u32,
}

/// What a `Merc` has beyond an `NPC` (zone/merc.h): an `Npc` whose `merc` is `Some`.
#[derive(Clone, Debug, Default)]
pub struct MercState {
    /// `_MercID`: the `mercs` row, 0 before the first save
    pub merc_id: u32,
    /// `_MercTemplateID`, `_MercType`, `_MercSubType`, `_ProficiencyID`, `_TierID`, `_CostFormula`
    pub template_id: u32,
    pub merc_type: u32,
    pub merc_sub_type: u32,
    pub proficiency_id: u8,
    pub tier_id: u8,
    pub cost_formula: u8,
    /// `GetOwnerID()`: the owner's entity id, 0 for none
    pub owner: u16,
    /// `owner_char_id`
    pub owner_character_id: u32,
    /// `_suspended`
    pub suspended: bool,
    /// `GetStance()`
    pub stance: u32,
    /// `merc_spells` (`Merc::LoadMercenarySpells`): the spells of the merc's class, proficiency and level,
    /// the highest slot first
    pub spells: Vec<MercSpell>,
    /// the AI's timers and counters (merc_ai.rs)
    pub ai: crate::merc_ai::MercAi,
}

/// zone/zonedb.h `MercSpellEntry`: a row of `merc_spell_list_entries` of a class and proficiency
#[derive(Clone, Copy, Debug)]
pub struct MercSpellEntry {
    pub proficiency_id: u8,
    pub spell_id: u16,
    /// 0 = never, must be one (and only one) of the defined spell types
    pub kind: u32,
    /// 0 = all stances, + = only this stance, - = all except this stance
    pub stance: i16,
    pub min_level: u8,
    pub max_level: u8,
    pub slot: i16,
    pub proc_chance: u16,
}

/// zone/merc.h `MercSpell`: a spell of one merc
#[derive(Clone, Copy, Debug)]
pub struct MercSpell {
    pub spell_id: u16,
    pub kind: u32,
    pub stance: i16,
    pub slot: i16,
    pub proc_chance: u16,
    /// when the merc can cast it next
    pub time_cancast: u32,
}

impl MercTemplates {
    /// `Zone::GetMercTemplate` (zone/merc.cpp:5638) is `&merc_templates[template_id]`: a template id the
    /// zone does not know is inserted zeroed and returned, so upstream's "no such template" tests
    /// (`if (merc_template)`) never fail.
    pub fn get_or_insert(&mut self, template_id: u32) -> &MercTemplate {
        self.templates.entry(template_id).or_default()
    }
}

/// zone/merc.h NO_MERC_ID, MERC_STATE_NORMAL, MERC_STATE_SUSPENDED, NOT_SUSPENDED_TIME
pub const NO_MERC_ID: u32 = 0;
pub const MERC_STATE_NORMAL: u32 = 5;
pub const MERC_STATE_SUSPENDED: u32 = 1;
pub const NOT_SUSPENDED_TIME: u32 = 0;

/// What `Client::SendMercResponsePackets` (zone/merc.cpp:4688) sends to an RoF client for a response
/// type: the type `SendMercMerchantResponsePacket` is called with.
pub fn rof_response_type(response_type: u32) -> i32 {
    match response_type {
        0 => 0,
        1 => 1,
        2 => 2,
        3 => 3,
        4 => 4,
        5 => 5,
        6 => 6,
        7 => 6,
        8 => 7,
        9 => 8,
        10 => 9,
        11 => 10,
        12 => 11,
        13 => 12,
        14 => 13,
        15 => 14,
        16 => 15,
        17 => 16,
        18 => 17,
        19 => 18,
        20 => 19,
        21 => 20,
        22 => 21,
        23 => 22,
        _ => 3,
    }
}

/// `Merc::CalcPurchaseCost` and `Merc::CalcUpkeepCost` (zone/merc.cpp:5900, 5933: the same formula)
pub fn calc_cost(t: &MercTemplates, template_id: u32, level: u8, currency_type: u8) -> u32 {
    let Some(m) = t.templates.get(&template_id) else {
        return 0;
    };
    match currency_type {
        0 => match m.cost_formula {
            0 => {
                let above = if level > 10 { i32::from(level) - 10 } else { 0 };
                let mut cost = above * 300;
                cost += if level >= 10 { 100 } else { 0 };
                (cost / 100) as u32
            }
            _ => 0,
        },
        19 => 1,
        _ => 0,
    }
}

impl Server {
    /// `Zone::LoadMercenaryTemplates` (zone/zone.cpp:736); read only with `Mercs:AllowMercs`.
    pub async fn load_mercenary_templates(&mut self) {
        let db = self.db.clone();
        let mut t = MercTemplates::default();
        let stances: Vec<MercStanceEntries> = ok(
            async {
                db.repo::<MercStanceEntries>()
                    .get_all_ordered(&mut db.conn().await?)
                    .await
            }
            .await,
            "LoadMercenaryTemplates",
        );
        if !stances.is_empty() {
            let stances: Vec<MercStanceInfo> = stances
                .iter()
                .map(|e| MercStanceInfo {
                    proficiency_id: e.proficiency_id,
                    class_id: e.class_id as u8,
                    stance_id: u32::from(e.stance_id),
                    is_default: e.isdefault as u8,
                })
                .collect();
            let rows = db
                .raw(&format!(
                    "SELECT DISTINCT MTem.merc_template_id, MTyp.dbstring \
                     AS merc_type_id, MTem.dbstring \
                     AS merc_subtype_id, MTyp.race_id, MS.class_id, MTyp.proficiency_id, MS.tier_id, 0 \
                     AS CostFormula, MTem.clientversion, MTem.merc_npc_type_id \
                     FROM {} MTyp, {} MTem, {} MS \
                     WHERE MTem.merc_type_id = MTyp.merc_type_id AND MTem.merc_subtype_id = MS.merc_subtype_id \
                     ORDER BY MTyp.race_id, MS.class_id, MTyp.proficiency_id",
                    db.t("merc_types"),
                    db.t("merc_templates"),
                    db.t("merc_subtypes")
                ))
                .await;
            for r in rows {
                let n = |i: usize| crate::db::cell_u32(&r, i);
                let mut m = MercTemplate {
                    merc_template_id: n(0),
                    merc_type: n(1),
                    merc_sub_type: n(2),
                    race_id: n(3) as u16,
                    class_id: n(4) as u8,
                    merc_npc_id: n(9),
                    proficiency_id: n(5) as u8,
                    tier_id: n(6) as u8,
                    cost_formula: n(7) as u8,
                    client_version: n(8),
                    stances: [0; MAX_MERC_STANCE_ID],
                };
                let mut idx = 0;
                for s in &stances {
                    if s.class_id != m.class_id || s.proficiency_id != m.proficiency_id {
                        continue;
                    }
                    t.stance_list
                        .entry(m.merc_template_id)
                        .or_default()
                        .push(*s);
                    // (upstream writes Stances[stance_index] without a bound)
                    if idx < MAX_MERC_STANCE_ID {
                        m.stances[idx] = s.stance_id;
                    }
                    idx += 1;
                }
                t.templates.insert(m.merc_template_id, m);
            }
        }
        if let Some(z) = self.zone.as_mut() {
            t.spell_list = std::mem::take(&mut z.merc.spell_list);
            z.merc = t;
        }
    }

    /// `Zone::LoadMercenarySpells` (zone/zone.cpp:818); read only with `Mercs:AllowMercs`.
    pub async fn load_mercenary_spells(&mut self) {
        let db = self.db.clone();
        let rows = db
            .raw(&format!(
                "SELECT msl.class_id, msl.proficiency_id, msle.spell_id, msle.spell_type, \
                 msle.stance_id, msle.minlevel, msle.maxlevel, msle.slot, msle.procChance \
                 FROM {} msl, {} msle \
                 WHERE msle.merc_spell_list_id = msl.merc_spell_list_id \
                 ORDER BY msl.class_id, msl.proficiency_id, msle.spell_type, msle.minlevel, msle.slot",
                db.t("merc_spell_lists"),
                db.t("merc_spell_list_entries")
            ))
            .await;
        let mut list: HashMap<u32, Vec<MercSpellEntry>> = HashMap::new();
        for r in rows {
            let n = |i: usize| crate::db::cell_u32(&r, i);
            let signed = |i: usize| {
                crate::db::cell(&r, i).map_or(0, |v| eq_db_repos::cparse::atoi(v.as_bytes()))
            };
            list.entry(n(0)).or_default().push(MercSpellEntry {
                proficiency_id: n(1) as u8,
                spell_id: n(2) as u16,
                kind: n(3),
                stance: signed(4) as i16,
                min_level: n(5) as u8,
                max_level: n(6) as u8,
                slot: signed(7) as i16,
                proc_chance: n(8) as u16,
            });
        }
        if let Some(z) = self.zone.as_mut() {
            z.merc.spell_list = list;
        }
    }

    /// `Zone::LoadMercenaryTemplates` and `LoadMercenarySpells` replace their own parts only: keep what
    /// the other loaded.
    fn merc_templates(&self) -> Option<&MercTemplates> {
        self.zone.as_ref().map(|z| &z.merc)
    }

    /// `Client::GetNumberOfMercenaries`
    pub fn number_of_mercenaries(&self, id: u16) -> u8 {
        self.entity.clients.get(&id).map_or(0, |c| {
            c.merc_info.iter().filter(|m| m.mercid != 0).count() as u8
        })
    }

    /// `Client::SendMercMerchantResponsePacket` (zone/merc.cpp:5691): OP_MercenaryHire, which brings up
    /// the Mercenary Manager window (SoD and later; the port serves RoF2).
    pub fn send_merc_merchant_response_packet(&mut self, id: u16, response_type: i32) {
        if let Some(c) = self.cl(id) {
            c.queue(OP_MercenaryHire, response_type.to_le_bytes().to_vec());
        }
        log!(
            Mercenaries,
            "Sent SendMercMerchantResponsePacket ResponseType: {}, Client: {}.",
            response_type,
            self.name_of(id)
        );
    }

    /// `Client::SendMercResponsePackets` (zone/merc.cpp:4688), the RoF column.
    pub fn send_merc_response_packets(&mut self, id: u16, response_type: u32) {
        self.send_merc_merchant_response_packet(id, rof_response_type(response_type));
        log!(
            Mercenaries,
            "SendMercResponsePackets {} for {}.",
            response_type,
            self.name_of(id)
        );
    }

    /// `Client::SendMercTimerPacket` (zone/merc.cpp:5731): OP_MercenaryTimer, a `MercenaryStatus_Struct`.
    pub fn send_merc_timer_packet(
        &mut self,
        id: u16,
        entity_id: i32,
        merc_state: i32,
        suspended_time: i32,
        update_interval: i32,
        unk01: i32,
    ) {
        let mut p = Vec::with_capacity(20);
        for v in [
            entity_id,
            update_interval,
            unk01,
            merc_state,
            suspended_time,
        ] {
            p.extend_from_slice(&v.to_le_bytes());
        }
        if let Some(c) = self.cl(id) {
            c.queue(OP_MercenaryTimer, p);
        }
        log!(
            Mercenaries,
            "Sent SendMercTimerPacket EndID: {}, State: {}, SuspendTime: {}, Interval: {}, Unk1: {}, Client: {}.",
            entity_id,
            merc_state,
            suspended_time,
            update_interval,
            unk01,
            self.name_of(id)
        );
    }

    /// `Client::SendMercSuspendResponsePacket` (zone/merc.cpp:5724): OP_MercenarySuspendResponse.
    pub fn send_merc_suspend_response_packet(&mut self, id: u16, suspended_time: u32) {
        if let Some(c) = self.cl(id) {
            c.queue(
                OP_MercenarySuspendResponse,
                suspended_time.to_le_bytes().to_vec(),
            );
        }
    }

    /// `Client::SendMercenaryUnknownPacket` (zone/merc.cpp:5708): OP_MercenaryUnknown1, one byte.
    pub fn send_mercenary_unknown_packet(&mut self, id: u16, kind: u8) {
        if let Some(c) = self.cl(id) {
            c.queue(OP_MercenaryUnknown1, vec![kind]);
        }
    }

    /// `Client::SendMercenaryUnsuspendPacket` (zone/merc.cpp:5717): OP_MercenaryUnsuspendResponse.
    pub fn send_mercenary_unsuspend_packet(&mut self, id: u16, kind: u8) {
        if let Some(c) = self.cl(id) {
            c.queue(OP_MercenaryUnsuspendResponse, vec![kind]);
        }
    }

    /// `Client::SendMercAssignPacket` (zone/merc.cpp:5744): OP_MercenaryAssign.
    pub fn send_merc_assign_packet(&mut self, id: u16, entity_id: u32, unk01: u32, unk02: u32) {
        let mut p = Vec::with_capacity(12);
        for v in [entity_id, unk01, unk02] {
            p.extend_from_slice(&v.to_le_bytes());
        }
        if let Some(c) = self.cl(id) {
            c.queue(OP_MercenaryAssign, p);
        }
    }

    /// `Client::SendMercTimer(merc)` (zone/merc.cpp:5182): `merc` is the spawned merc's entity id and
    /// whether it is suspended.
    pub fn send_merc_timer(&mut self, id: u16, merc: Option<(u16, bool)>) {
        let Some(c) = self.entity.clients.get(&id) else {
            return;
        };
        let info = &c.merc_info[c.merc_slot as usize];
        if info.mercid == 0 {
            return;
        }
        let (suspended_time, remaining) = (info.suspended_time, info.merc_timer_remaining);
        let interval = self.rules.i("Mercs:SuspendIntervalMS");
        match merc {
            Some((eid, false)) => self.send_merc_timer_packet(
                id,
                i32::from(eid),
                MERC_STATE_NORMAL as i32,
                NOT_SUSPENDED_TIME as i32,
                remaining as i32,
                interval,
            ),
            _ => self.send_merc_timer_packet(
                id,
                NO_MERC_ID as i32,
                MERC_STATE_SUSPENDED as i32,
                suspended_time as i32,
                remaining as i32,
                interval,
            ),
        }
    }

    /// `Client::SendClearMercInfo` (zone/client.cpp:8101): a `NoMercenaryHired_Struct`.
    pub fn send_clear_merc_info(&mut self, id: u16) {
        let mut p = Vec::with_capacity(12);
        p.extend_from_slice(&(-1i32).to_le_bytes());
        p.extend_from_slice(&0u32.to_le_bytes());
        p.extend_from_slice(&1u32.to_le_bytes());
        if let Some(c) = self.cl(id) {
            c.queue(OP_MercenaryDataUpdate, p);
        }
    }

    /// `Client::SendMercPersonalInfo` (zone/client.cpp:7941), the RoF path (the only client version
    /// the port serves).
    pub fn send_merc_personal_info(&mut self, id: u16) {
        let count = u32::from(self.number_of_mercenaries(id));
        if count == 0 {
            self.send_clear_merc_info(id);
            return;
        }
        let max_slots = (self.rules.i("Mercs:MaxMercSlots").max(0) as usize).min(MAXMERCS);
        let (Some(c), Some(t)) = (self.entity.clients.get(&id), self.merc_templates()) else {
            return;
        };
        let level = c.level;
        let mut mdus: Box<MercenaryDataUpdate_Struct> = Box::new(zeroed());
        mdus.MercStatus = 0;
        mdus.MercCount = count;
        let mut index = 0usize;
        let order = std::iter::once(c.merc_slot as usize)
            .filter(|&s| s < max_slots && c.merc_info[s].mercid != 0)
            .chain((0..max_slots).filter(|&s| s != c.merc_slot as usize));
        for slot in order {
            let info = &c.merc_info[slot];
            if info.mercid == 0 || index >= MAX_MERC {
                continue;
            }
            let Some(m) = t.templates.get(&info.merc_template_id) else {
                continue;
            };
            let stances = t.stance_list.get(&m.merc_template_id);
            let stance_count = stances.map_or(0, |s| s.len());
            if stance_count > MAX_MERC_STANCES {
                log!(
                    Mercenaries,
                    "SendMercPersonalInfo: stance count {} exceeds max for slot {}, skipping",
                    stance_count,
                    slot
                );
                continue;
            }
            let e = &mut mdus.MercData[index];
            e.MercID = m.merc_template_id;
            e.MercType = m.merc_type;
            e.MercSubType = m.merc_sub_type;
            e.PurchaseCost = calc_cost(t, m.merc_template_id, level, 0);
            e.UpkeepCost = calc_cost(t, m.merc_template_id, level, 0);
            e.Status = u32::from(!info.is_suspended);
            e.AltCurrencyCost = calc_cost(t, m.merc_template_id, level, 19);
            // upstream sends CalcPurchaseCost here (zone/client.cpp:7998)
            e.AltCurrencyUpkeep = calc_cost(t, m.merc_template_id, level, 19);
            e.AltCurrencyType = ALT_CURRENCY_TYPE;
            e.MercUnk01 = 0;
            e.TimeLeft = info.merc_timer_remaining as i32;
            e.MerchantSlot = index as u32 + 1;
            e.MercUnk02 = u32::from(slot == c.merc_slot as usize);
            e.StanceCount = stance_count as u32;
            e.MercUnk03 = 0;
            e.MercUnk04 = 1;
            let name = info.merc_name.as_bytes();
            for (d, s) in e.MercName.iter_mut().zip(name.iter().take(63)) {
                *d = *s as i8;
            }
            for (i, s) in stances.into_iter().flatten().enumerate() {
                e.Stances[i].StanceIndex = i as u32;
                e.Stances[i].Stance = s.stance_id;
            }
            e.MercUnk05 = max_slots as u32;
            index += 1;
        }
        mdus.MercCount = index as u32;
        if let Some(c) = self.cl(id) {
            c.queue(OP_MercenaryDataUpdate, bytes(&*mdus).to_vec());
        }
    }

    /// `ZoneDatabase::DeleteMercenary` (zone/zonedb.cpp:2470)
    async fn delete_mercenary(&mut self, merc_id: u32) -> bool {
        if merc_id == 0 {
            return false;
        }
        let db = self.db.clone();
        let _ = ok(
            async {
                let mut c = db.conn().await?;
                db.repo::<eq_db_repos::tables::merc_buffs::MercBuffs>()
                    .delete_where(&mut c, &format!("`MercID` = {merc_id}"))
                    .await
            }
            .await,
            "DeleteMercenary",
        );
        let deleted = ok(
            async {
                let mut c = db.conn().await?;
                db.repo::<Mercs>().delete_one(&mut c, merc_id).await
            }
            .await,
            "DeleteMercenary",
        );
        deleted != 0
    }

    /// `Client::DismissMerc` (zone/merc.cpp:5331)
    pub async fn dismiss_merc(&mut self, id: u16, merc_id: u32) -> bool {
        let dismissed = if self.delete_mercenary(merc_id).await {
            log!(Mercenaries, "Dismiss Successful for {}.", self.name_of(id));
            true
        } else {
            log!(
                Mercenaries,
                "Dismiss Failed Database Query for MercID: {}, Client: {}.",
                merc_id,
                self.name_of(id)
            );
            false
        };
        if let Some(m) = self.get_merc(id) {
            self.merc_depop(m).await;
        }
        if let Some(c) = self.cl(id) {
            let slot = c.merc_slot as usize;
            c.merc_info[slot] = MercInfo::default();
        }
        self.client_set_merc(id, None);
        if self.number_of_mercenaries(id) > 0 {
            self.send_merc_personal_info(id);
        } else {
            self.send_clear_merc_info(id);
        }
        dismissed
    }

    /// The rows of `NPC::LoadMercenaryTypes` / `NPC::LoadMercenaries` for the merchant's npc type,
    /// read when asked (upstream reads them when the NPC is made).
    async fn merchant_merc_rows(&self, npc_type: u32, types: bool) -> Vec<Vec<Option<Vec<u8>>>> {
        let db = &self.db;
        let sql = if types {
            format!(
                "SELECT DISTINCT MTyp.dbstring, MTyp.clientversion \
                 FROM {} MME, {} MMTE, {} MTyp, {} MTem \
                 WHERE MME.merchant_id = {npc_type} \
                 AND MME.merc_merchant_template_id = MMTE.merc_merchant_template_id \
                 AND MMTE.merc_template_id = MTem.merc_template_id \
                 AND MTem.merc_type_id = MTyp.merc_type_id",
                db.t("merc_merchant_entries"),
                db.t("merc_merchant_template_entries"),
                db.t("merc_types"),
                db.t("merc_templates")
            )
        } else {
            format!(
                "SELECT DISTINCT MTem.merc_template_id, MTyp.dbstring AS merc_type_id, \
                 MTem.dbstring AS merc_subtype_id, 0 AS CostFormula, \
                 CASE WHEN MTem.clientversion > MTyp.clientversion \
                 THEN MTem.clientversion \
                 ELSE MTyp.clientversion END AS clientversion, MTem.merc_npc_type_id \
                 FROM {} MME, {} MMTE, {} MTyp, {} MTem \
                 WHERE MME.merchant_id = {npc_type} AND \
                 MME.merc_merchant_template_id = MMTE.merc_merchant_template_id \
                 AND MMTE.merc_template_id = MTem.merc_template_id \
                 AND MTem.merc_type_id = MTyp.merc_type_id",
                db.t("merc_merchant_entries"),
                db.t("merc_merchant_template_entries"),
                db.t("merc_types"),
                db.t("merc_templates")
            )
        };
        db.raw(&sql).await
    }

    /// Handle_OP_MercenaryDataRequest (zone/client_packet.cpp:10475)
    pub(crate) async fn handle_mercenary_data_request(&mut self, id: u16, d: &[u8]) {
        if d.len() != 4 {
            log!(
                Debug,
                "Size mismatch in OP_MercenaryDataRequest expected 4 got [{}]",
                d.len()
            );
            return;
        }
        let merchant_id = u32::from_le_bytes([d[0], d[1], d[2], d[3]]);
        log!(
            Mercenaries,
            "Data Request for Merchant ID ({}) for {}.",
            merchant_id,
            self.name_of(id)
        );
        if merchant_id == 0 && self.number_of_mercenaries(id) > 0 {
            log!(
                Mercenaries,
                "SendMercPersonalInfo Request for {}.",
                self.name_of(id)
            );
            self.send_merc_personal_info(id);
        } else if merchant_id == 0 {
            log!(
                Mercenaries,
                "SendMercPersonalInfo Not Sent - no mercs owned for {}.",
                self.name_of(id)
            );
        }
        if !self.rules.b("Mercs:AllowMercs") {
            return;
        }
        let Some(c) = self.entity.clients.get(&id) else {
            return;
        };
        let Some(n) = self.entity.npcs.get(&(merchant_id as u16)) else {
            return;
        };
        let dist = (0..3)
            .map(|i| (c.position[i] - n.position[i]).powi(2))
            .sum::<f32>();
        if dist > USE_NPC_RANGE2 || n.class_ != CLASS_MERCENARY_LIAISON {
            return;
        }
        let (npc_type, level) = (n.npc_type.npc_id, c.level);
        let types: Vec<(u32, u32)> = self
            .merchant_merc_rows(npc_type, true)
            .await
            .iter()
            .map(|r| (crate::db::cell_u32(r, 0), crate::db::cell_u32(r, 1)))
            .filter(|&(_, cv)| cv <= CLIENT_VERSION)
            .collect();
        // NPC::GetMercenariesList: rows with a template of the zone, as the template says
        let rows = self.merchant_merc_rows(npc_type, false).await;
        let charge_purchase = self.rules.b("Mercs:ChargeMercPurchaseCost");
        let charge_upkeep = self.rules.b("Mercs:ChargeMercUpkeepCost");
        // NPC::GetMercenariesList asks the zone for each template (GetMercTemplate inserts)
        if let Some(z) = self.zone.as_mut() {
            for r in rows
                .iter()
                .filter(|r| crate::db::cell_u32(r, 4) <= CLIENT_VERSION)
            {
                z.merc.get_or_insert(crate::db::cell_u32(r, 0));
            }
        }
        let Some(t) = self.merc_templates() else {
            return;
        };
        let listed: Vec<&MercTemplate> = rows
            .iter()
            .filter(|r| crate::db::cell_u32(r, 4) <= CLIENT_VERSION)
            .filter_map(|r| t.templates.get(&crate::db::cell_u32(r, 0)))
            .collect();
        if listed.len() > MAX_MERC {
            return;
        }
        let mut mml: Box<MercenaryMerchantList_Struct> = Box::new(zeroed());
        mml.MercTypeCount = types.len() as u32;
        for (i, (grade, _)) in types.iter().take(MAX_MERC_GRADES).enumerate() {
            mml.MercGrades[i] = *grade;
        }
        mml.MercCount = listed.len() as u32;
        for (i, m) in listed.iter().enumerate() {
            let e = &mut mml.Mercs[i];
            let tid = m.merc_template_id;
            e.MercID = tid;
            e.MercType = m.merc_type;
            e.MercSubType = m.merc_sub_type;
            e.PurchaseCost = if charge_purchase {
                calc_cost(t, tid, level, 0)
            } else {
                0
            };
            e.UpkeepCost = if charge_upkeep {
                calc_cost(t, tid, level, 0)
            } else {
                0
            };
            e.Status = 0;
            e.AltCurrencyCost = if charge_purchase {
                calc_cost(t, tid, level, 19)
            } else {
                0
            };
            e.AltCurrencyUpkeep = if charge_upkeep {
                calc_cost(t, tid, level, 19)
            } else {
                0
            };
            e.AltCurrencyType = ALT_CURRENCY_TYPE;
            e.MercUnk01 = 0;
            e.TimeLeft = -1;
            e.MerchantSlot = i as u32 + 1;
            e.MercUnk02 = 1;
            let stances = t.stance_list.get(&tid);
            e.StanceCount = stances.map_or(0, |s| s.len()) as u32;
            e.MercUnk03 = 519044964;
            e.MercUnk04 = 1;
            for (k, s) in stances
                .into_iter()
                .flatten()
                .take(MAX_MERC_STANCES)
                .enumerate()
            {
                e.Stances[k].StanceIndex = k as u32;
                e.Stances[k].Stance = s.stance_id;
            }
        }
        if let Some(c) = self.cl(id) {
            c.queue(OP_MercenaryDataResponse, bytes(&*mml).to_vec());
        }
    }

    /// Handle_OP_MercenaryDataUpdateRequest (zone/client_packet.cpp:10606)
    pub(crate) fn handle_mercenary_data_update_request(&mut self, id: u16, d: &[u8]) {
        if !d.is_empty() {
            if let Some(c) = self.cl(id) {
                c.message(
                    chat::RED,
                    &format!(
                        "Size mismatch in OP_MercenaryDataUpdateRequest expected 0 got {}",
                        d.len()
                    ),
                );
            }
            log!(
                Debug,
                "Size mismatch in OP_MercenaryDataUpdateRequest expected 0 got [{}]",
                d.len()
            );
            return;
        }
        // GetMercenaryID(): the merc spawned for this client (M3)
        if self.entity.clients.get(&id).is_some_and(|c| c.merc_id != 0) {
            self.send_merc_personal_info(id);
        }
    }

    /// Handle_OP_MercenaryDismiss (zone/client_packet.cpp:10625)
    pub(crate) async fn handle_mercenary_dismiss(&mut self, id: u16, d: &[u8]) {
        if d.len() > 1 {
            if let Some(c) = self.cl(id) {
                c.message(
                    chat::RED,
                    &format!(
                        "Size mismatch in OP_MercenaryDismiss expected 0 got {}",
                        d.len()
                    ),
                );
            }
            log!(
                Debug,
                "Size mismatch in OP_MercenaryDismiss expected 0 got [{}]",
                d.len()
            );
            return;
        }
        let merc_id = self
            .entity
            .clients
            .get(&id)
            .map_or(0, |c| c.merc_info[c.merc_slot as usize].mercid);
        self.dismiss_merc(id, merc_id).await;
    }

    /// Handle_OP_MercenaryCommand (zone/client_packet.cpp:10423)
    pub(crate) fn handle_mercenary_command(&mut self, id: u16, d: &[u8]) {
        if d.len() != 8 {
            if let Some(c) = self.cl(id) {
                c.message(
                    chat::RED,
                    &format!(
                        "Size mismatch in OP_MercenaryCommand expected 8 got {}",
                        d.len()
                    ),
                );
            }
            log!(
                Debug,
                "Size mismatch in OP_MercenaryCommand expected [8] got [{}]",
                d.len()
            );
            return;
        }
        let option = i32::from_le_bytes([d[4], d[5], d[6], d[7]]);
        if !self.rules.b("Mercs:AllowMercs") || option < 0 {
            return;
        }
        let Some(c) = self.entity.clients.get_mut(&id) else {
            return;
        };
        let slot = c.merc_slot as usize;
        c.merc_info[slot].state = option;
        // `merc` is the spawned Merc (M3); the stance it takes is stored with the slot's info
        if c.merc_id != 0 {
            let Some(z) = self.zone.as_mut() else { return };
            let tid = c.merc_info[slot].merc_template_id;
            let num = z.merc.stance_list.get(&tid).map_or(0, |s| s.len());
            let t = z.merc.get_or_insert(tid);
            if (option as usize) < num {
                let stance = t.stances[(option as usize).min(MAX_MERC_STANCE_ID - 1)];
                c.merc_info[slot].stance = stance;
                // merc->SetStance(mercTemplate->Stances[option])
                let merc = c.merc_id;
                if let Some(m) = self
                    .entity
                    .npcs
                    .get_mut(&merc)
                    .and_then(|n| n.merc.as_deref_mut())
                {
                    m.stance = stance;
                }
                log!(Mercenaries, "Set Stance: {} for slot {}", stance, slot);
            }
        }
    }

    /// Handle_OP_MercenaryHire (zone/client_packet.cpp:10650)
    pub(crate) async fn handle_mercenary_hire(&mut self, id: u16, d: &[u8]) {
        if d.len() != 16 {
            log!(
                Debug,
                "Size mismatch in OP_MercenaryHire expected [16] got [{}]",
                d.len()
            );
            return;
        }
        let word = |i: usize| u32::from_le_bytes([d[i], d[i + 1], d[i + 2], d[i + 3]]);
        let (template_id, merchant_id) = (word(0), word(4));
        log!(
            Mercenaries,
            "Template ID ({}), Merchant ID ({}), Unknown1 ({}), Unknown2 ({}), Client: {}",
            template_id,
            merchant_id,
            word(8),
            word(12),
            self.name_of(id)
        );
        self.set_hott(id, None);
        if let Some(c) = self.cl(id) {
            c.queue(OP_TargetCommand, 0u32.to_le_bytes().to_vec());
        }
        if !self.rules.b("Mercs:AllowMercs") {
            return;
        }
        self.merc_hire(id, template_id, merchant_id).await;
    }

    /// Handle_OP_MercenarySuspendRequest (zone/client_packet.cpp:10744)
    pub(crate) async fn handle_mercenary_suspend_request(&mut self, id: u16, d: &[u8]) {
        // sizeof(SuspendMercenary_Struct): one uint8
        if d.len() != 1 {
            if let Some(c) = self.cl(id) {
                c.message(
                    chat::RED,
                    &format!(
                        "Size mismatch in OP_MercenarySuspendRequest expected 1 got {}",
                        d.len()
                    ),
                );
            }
            log!(
                Debug,
                "Size mismatch in OP_MercenarySuspendRequest expected [1] got [{}]",
                d.len()
            );
            return;
        }
        log!(
            Mercenaries,
            "Suspend ( {} ) received for {}.",
            d[0],
            self.name_of(id)
        );
        if !self.rules.b("Mercs:AllowMercs") {
            return;
        }
        self.suspend_merc_command(id).await;
    }

    /// Handle_OP_MercenarySwitch (zone/client_packet.cpp:10763)
    pub(crate) async fn handle_mercenary_switch(&mut self, id: u16, d: &[u8]) {
        if d.len() != 4 {
            log!(
                Debug,
                "Size mismatch in OP_MercenarySwitch expected [4] got [{}]",
                d.len()
            );
            return;
        }
        if !self.rules.b("Mercs:AllowMercs") {
            return;
        }
        self.merc_switch(id, u32::from_le_bytes([d[0], d[1], d[2], d[3]]))
            .await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn templates(formula: u8) -> MercTemplates {
        let mut t = MercTemplates::default();
        t.templates.insert(
            7,
            MercTemplate {
                merc_template_id: 7,
                cost_formula: formula,
                ..Default::default()
            },
        );
        t
    }

    /// `Merc::CalcPurchaseCost` / `CalcUpkeepCost` (zone/merc.cpp:5900, 5933): formula 0 is
    /// (300 per level above 10, plus 100 from level 10) / 100 gold; the Bayle Mark cost is 1; an
    /// unknown template or formula costs nothing.
    #[test]
    fn costs() {
        let t = templates(0);
        assert_eq!(calc_cost(&t, 7, 9, 0), 0);
        assert_eq!(calc_cost(&t, 7, 10, 0), 1);
        assert_eq!(calc_cost(&t, 7, 11, 0), 4);
        assert_eq!(calc_cost(&t, 7, 60, 0), 151);
        assert_eq!(calc_cost(&t, 7, 60, 19), 1);
        assert_eq!(calc_cost(&t, 8, 60, 0), 0);
        assert_eq!(calc_cost(&templates(1), 7, 60, 0), 0);
    }

    /// `Client::SendMercResponsePackets` (zone/merc.cpp:4688), RoF client: 7 and 8 and the types above
    /// shift down by one (7 repeats the "maximum number of mercenaries" text of 6); an unknown type is 3.
    #[test]
    fn response_types_for_rof() {
        assert_eq!(rof_response_type(6), 6);
        assert_eq!(rof_response_type(7), 6);
        assert_eq!(rof_response_type(8), 7);
        assert_eq!(rof_response_type(12), 11);
        assert_eq!(rof_response_type(17), 16);
        assert_eq!(rof_response_type(23), 22);
        assert_eq!(rof_response_type(24), 3);
        assert_eq!(rof_response_type(99), 3);
    }

    /// `Zone::GetMercTemplate` (zone/merc.cpp:5638) inserts the id it is asked for.
    #[test]
    fn unknown_template_is_inserted_zeroed() {
        let mut t = MercTemplates::default();
        assert_eq!(t.get_or_insert(5).merc_npc_id, 0);
        assert!(t.templates.contains_key(&5));
    }

    /// `Client::SendClearMercInfo` (zone/client.cpp:8101) is the 12 byte `NoMercenaryHired_Struct`;
    /// ENCODE(OP_MercenaryDataUpdate) (rof2.cpp:2262) reads only its head.
    #[test]
    fn clear_info_encodes() {
        let mut p = Vec::new();
        p.extend_from_slice(&(-1i32).to_le_bytes());
        p.extend_from_slice(&[0; 4]);
        p.extend_from_slice(&1u32.to_le_bytes());
        let out = eq_rof2::encode(&Default::default(), OP_MercenaryDataUpdate, &p).unwrap();
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].data, p);
    }
}
