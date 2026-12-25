//! Pets: zone/pets.cpp (MakePoweredPet, naming, the base pet items, PetRecord lookup), the pet
//! parts of spell_effects.cpp (SE_SummonPet / SE_Familiar), Client::Handle_OP_PetCommands, the
//! pet branches of mob_ai.cpp (follow / guard / sit, pets defending their owner), the pet parts of
//! attack.cpp (owner XP credit, no corpse for a dead pet) and the pet rows Client::Save and
//! Handle_Connect_OP_ZoneEntry keep in character_pet_info / character_pet_buffs /
//! character_pet_inventory.
//!
//! A pet is an `Npc` whose `pet` field is set: the owner link (`PetState::owner`, the C++
//! ownerid) lives on the pet, and `Server::pet_of(owner)` is the C++ `Mob::GetPet()`.
//! The owner is a mob: a client, an NPC caster or a bot (an NPC with `bot` set). Merc owners, charmed pets,
//! swarm pets and suspended minions of a bot are not ported: see PORTING_STATUS.md.

use std::sync::Arc;

use eq_db_repos::tables::character_pet_buffs::CharacterPetBuffs;
use eq_db_repos::tables::character_pet_info::CharacterPetInfo;
use eq_db_repos::tables::character_pet_inventory::CharacterPetInventory;
use eq_db_repos::tables::character_pet_name::CharacterPetName;
use eq_db_repos::tables::lootdrop_entries::LootdropEntries;
use eq_db_repos::tables::pets::Pets;
use eq_db_repos::tables::pets_beastlord_data::PetsBeastlordData;
use eq_rof2::ops::*;
use eq_rof2::structs::emu::PetBuff_Struct;

use crate::Server;
use crate::buffs::Buff;
use crate::movement::{self, Ctx, Mode};
use crate::npc::{EA_STANDING, Npc, remove_numbers};
use crate::random::ZoneRandom;
use crate::spell_mods::FocusKind;

const SE_ADD_PET_COMMAND: i32 = 267;
const SE_FEIGNED_MINION: i32 = 281;
const SE_PET_MAX_HP: i32 = 213;
const SE_PET_FLURRY: i32 = 280;
const SE_ZONE_SUSPEND_MINION: i32 = 308;
const MAGENTA: u32 = 5;
const BLUE: u32 = 16;
const ONLY_SUMMONED_PETS: u32 = 3269;
const SUSPEND_MINION_UNSUSPEND: u32 = 3267;
const SUSPEND_MINION_SUSPEND: u32 = 3268;
const SUSPEND_MINION_FIGHTING: u32 = 3270;
const SUSPEND_MINION_HAS_AGGRO: u32 = 256;
const SE_PC_PET_RAMPAGE: i32 = 464;
/// `PetCommand::Max`
const PET_COMMAND_MAX: i32 = 34;

/// PET_* (zone/common.h): the commands the RoF2 client sends.
pub mod cmd {
    pub const HEALTHREPORT: u32 = 0;
    pub const LEADER: u32 = 1;
    pub const ATTACK: u32 = 2;
    pub const QATTACK: u32 = 3;
    pub const FOLLOWME: u32 = 4;
    pub const GUARDHERE: u32 = 5;
    pub const SIT: u32 = 6;
    pub const SITDOWN: u32 = 7;
    pub const STANDUP: u32 = 8;
    pub const STOP: u32 = 9;
    pub const STOP_ON: u32 = 10;
    pub const STOP_OFF: u32 = 11;
    pub const TAUNT: u32 = 12;
    pub const TAUNT_ON: u32 = 13;
    pub const TAUNT_OFF: u32 = 14;
    pub const HOLD: u32 = 15;
    pub const HOLD_ON: u32 = 16;
    pub const HOLD_OFF: u32 = 17;
    pub const GHOLD: u32 = 18;
    pub const GHOLD_ON: u32 = 19;
    pub const GHOLD_OFF: u32 = 20;
    pub const SPELLHOLD: u32 = 21;
    pub const SPELLHOLD_ON: u32 = 22;
    pub const SPELLHOLD_OFF: u32 = 23;
    pub const FOCUS: u32 = 24;
    pub const FOCUS_ON: u32 = 25;
    pub const FOCUS_OFF: u32 = 26;
    pub const FEIGN: u32 = 27;
    pub const BACKOFF: u32 = 28;
    pub const GETLOST: u32 = 29;
    pub const GUARDME: u32 = 30;
    pub const REGROUP: u32 = 31;
    pub const REGROUP_ON: u32 = 32;
    pub const REGROUP_OFF: u32 = 33;
}

/// PET_BUTTON_* / PetButtonState
pub mod button {
    pub const SIT: u8 = 0;
    pub const STOP: u8 = 1;
    pub const REGROUP: u8 = 2;
    pub const FOLLOW: u8 = 3;
    pub const GUARD: u8 = 4;
    pub const TAUNT: u8 = 5;
    pub const HOLD: u8 = 6;
    pub const GHOLD: u8 = 7;
    pub const FOCUS: u8 = 8;
    pub const SPELLHOLD: u8 = 9;
}

/// PetType (common/emu_constants.h)
pub mod pet_type {
    pub const FAMILIAR: u8 = 0;
    pub const ANIMATION: u8 = 1;
    pub const NORMAL: u8 = 2;
    pub const CHARMED: u8 = 3;
    pub const FOLLOW: u8 = 4;
    pub const TARGET_LOCK: u8 = 5;
    /// `PetType::None`: made a pet by a script (`Mob::SetPet`) without being one; it stays when the owner goes
    pub const NONE: u8 = 255;
    /// not a C++ `PetType`: the pet link of a client's swarm pet (the C++ has only the swarm owner)
    pub const SWARM: u8 = 6;
}

/// The eqstr ids the pet code uses (zone/string_ids.h).
pub mod sid {
    pub const ONLY_ONE_PET: u32 = 246;
    pub const PET_REPORT_HP: u32 = 488;
    pub const PET_NO_TAUNT: u32 = 489;
    pub const PET_DO_TAUNT: u32 = 490;
    pub const GENERIC_STRINGID_SAY: u32 = 554;
    pub const CANNOT_WAKE: u32 = 555;
    pub const PET_SIT_STRING: u32 = 1130;
    pub const PET_CALMING: u32 = 1131;
    pub const PET_FOLLOWING: u32 = 1132;
    pub const PET_GUARDME_STRING: u32 = 1133;
    pub const PET_GUARDINGLIFE: u32 = 1134;
    pub const PET_GETLOST_STRING: u32 = 1135;
    pub const PET_LEADERIS: u32 = 1136;
    pub const I_FOLLOW_NOONE: u32 = 1137;
    pub const NOT_LEGAL_TARGET: u32 = 1139;
    pub const STRING_FEIGNFAILED: u32 = 1456;
    pub const PET_ATTACKING: u32 = 5501;
    pub const PET_NOW_HOLDING: u32 = 6834;
    pub const PET_ON_HOLD: u32 = 1138;
    pub const PET_ON_GHOLD: u32 = 6843;
    pub const PET_OFF_GHOLD: u32 = 6846;
    pub const PET_GHOLD_ON_MSG: u32 = 6847;
    pub const PET_HOLD_SET_ON: u32 = 698;
    pub const PET_HOLD_SET_OFF: u32 = 699;
    pub const PET_CASTING: u32 = 9291;
    pub const PET_NOT_CASTING: u32 = 9264;
    pub const PET_SPELLHOLD_SET_ON: u32 = 702;
    pub const PET_SPELLHOLD_SET_OFF: u32 = 703;
    pub const PET_NOW_FOCUSING: u32 = 9254;
    pub const PET_NOT_FOCUSING: u32 = 9263;
    pub const PET_FOCUS_SET_ON: u32 = 700;
    pub const PET_FOCUS_SET_OFF: u32 = 701;
    pub const PET_ON_REGROUPING: u32 = 6854;
    pub const PET_OFF_REGROUPING: u32 = 6855;
}

/// Chat::NPCQuestSay and Chat::PetResponse
pub const NPC_QUEST_SAY: u32 = 10;
pub const PET_RESPONSE: u32 = 337;

/// PetOrder
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PetOrder {
    Follow,
    Sit,
    Guard,
    Feign,
}

/// What the C++ keeps on a pet NPC (Mob::ownerid, type_of_pet, pet_power, NPC::pet_spell_id,
/// m_pet_order, held, gheld, nocast, focused, pet_stop, pet_regroup, taunting, ...).
#[derive(Clone, Debug)]
pub struct PetState {
    /// the owning mob's entity id (ownerid): a client, an NPC or a bot
    pub owner: u16,
    pub owner_name: Vec<u8>,
    pub pet_type: u8,
    pub power: i16,
    pub spell_id: u16,
    pub order: PetOrder,
    pub previous_order: PetOrder,
    pub taunting: bool,
    pub held: bool,
    pub gheld: bool,
    pub nocast: bool,
    pub focused: bool,
    pub stop: bool,
    pub regroup: bool,
    pub feigned: bool,
    /// m_PetTargetLockID
    pub target_lock: u16,
    /// the target the owner was last told about (OP_PetHoTT, the MyPetTarget XTarget)
    pub hott_target: Option<u16>,
    /// what the owner's AAs and buffs give the pet (`GetPetACBonusFromOwner` and friends)
    pub owner_bonus: PetOwnerBonus,
    /// the owner is an NPC (an NPC caster's pet): fights as a plain NPC, IsPetOwnerClient false
    pub owner_npc: bool,
    /// the owner is a bot (`pet_owner_bot`); `owner_npc` is also true then: both mean "no client owns it"
    pub owner_bot: bool,
    /// saved equipment (slot, item id) whose item could not be read: not worn, but written back by every save
    pub unread_items: Vec<(u8, u32)>,
}

/// The owner's bonuses a pet fights with: `PetMeleeMitigation`, `PetAvoidance` and `PetCriticalHit` (plus
/// `Combat:PetBaseCritChance`) and the owner's `Pet_Crit_Melee_Damage_Pct_Owner`. Refreshed every 3 s by
/// `refresh_pet_owner_bonuses` (the C++ reads the owner's bonuses at every swing).
#[derive(Clone, Debug, Default)]
pub struct PetOwnerBonus {
    pub ac: i32,
    /// `GetPetATKBonusFromOwner` (SE 494)
    pub atk: i32,
    pub avoidance: i32,
    pub crit_chance: i32,
    /// `aabonuses + itembonuses + spellbonuses .Pet_Crit_Melee_Damage_Pct_Owner` of the owner (SE 474)
    pub crit_dmg_pct: i32,
    /// the `current_time` of the last refresh
    pub at: Option<u32>,
}

impl PetState {
    /// `Mob::IsFamiliar`: a familiar, which no hate list takes the owner's enemies onto
    pub(crate) fn is_familiar(&self) -> bool {
        self.pet_type == pet_type::FAMILIAR
    }

    pub fn new(owner: u16, owner_name: Vec<u8>, pet_type: u8, spell_id: u16, power: i16) -> Self {
        PetState {
            owner,
            owner_name,
            pet_type,
            power,
            spell_id,
            order: PetOrder::Follow,
            previous_order: PetOrder::Follow,
            // Pet::Pet: "All pets start at false on newer clients"
            taunting: false,
            held: false,
            gheld: false,
            nocast: false,
            focused: false,
            stop: false,
            regroup: false,
            feigned: false,
            target_lock: 0,
            hott_target: None,
            owner_bonus: PetOwnerBonus::default(),
            owner_npc: false,
            owner_bot: false,
            unread_items: Vec::new(),
        }
    }

    /// Mob::SetPetOrder
    pub fn set_order(&mut self, order: PetOrder) {
        if matches!(order, PetOrder::Sit | PetOrder::Feign)
            && matches!(self.order, PetOrder::Follow | PetOrder::Guard)
        {
            self.previous_order = self.order;
        }
        self.order = order;
    }
}

/// What a pet command does to the world; `PetState::command` returns these in the C++ order.
#[derive(Clone, Debug, PartialEq)]
pub enum Effect {
    /// `mypet->SayString(this, Chat::PetResponse, id)`
    Say(u32, Vec<Vec<u8>>),
    /// `MessageString(Chat::PetResponse, id)` to the owner
    Msg(u32),
    /// `SetPetCommandState(button, state)`
    Button(u8, u8),
    /// `mypet->SetAppearance(EmuAppearance)`
    Appearance(u8),
    StopNavigation,
    /// StopNavigation unless the pet has a target ("they twitch if they're chasing something")
    StopNavigationIfIdle,
    ClearTarget,
    WipeHate,
    SaveGuardSpot,
    /// `MessageString(PET_REPORT_HP, ratio)` and `ShowBuffs`
    Report,
    /// `SetPet(nullptr)`, the line, then `Depop()`
    GetLost,
    /// STRING_FEIGNFAILED to everyone within 200
    FeignFailed,
    /// `if (!mypet->UseBardSpellLogic()) mypet->InterruptSpell()` (an NPC's cast is never a bard's
    /// gem song, so it always stops)
    Interrupt,
    /// PET_FEIGN's `SetSpecialAbility(AggroImmunity, 1)` and, when the owner has none of its own,
    /// `SetSpecialAbility(AggroImmunity, 0)` (`has_aggro_immunity` is read off the client, not the pet): the
    /// pet is left without an AggroImmunity of its own
    FeignAggroImmunity,
    /// `mypet->SetFeigned(true)`: `EntityList::ClearFeignAggro`
    ClearFeignAggro,
}

/// The inputs of the command state machine that are not the pet's own state.
pub struct CmdCtx<'a> {
    pub feared: bool,
    /// `aabonuses.PetCommands[command]`
    pub aa: &'a dyn Fn(u32) -> bool,
    /// `aabonuses.FeignedMinionChance` and the `zone->random.Int(0, 99)` roll for PET_FEIGN
    pub feign_chance: i32,
    pub feign_roll: i32,
}

impl PetState {
    fn set_taunting(&mut self, on: bool, e: &mut Vec<Effect>) {
        // NPC::SetTaunting: the client's taunt button follows
        self.taunting = on;
        e.push(Effect::Button(button::TAUNT, u8::from(on)));
    }

    /// The fix-the-GUI part shared by every command that makes the pet stand up
    fn stand(&mut self, e: &mut Vec<Effect>) {
        e.push(Effect::Button(button::SIT, 0));
        e.push(Effect::Appearance(EA_STANDING));
    }

    fn stop_off(&mut self, e: &mut Vec<Effect>) {
        if self.stop {
            self.stop = false;
            e.push(Effect::Button(button::STOP, 0));
        }
    }

    fn regroup_off(&mut self, e: &mut Vec<Effect>) {
        if self.regroup {
            self.regroup = false;
            e.push(Effect::Button(button::REGROUP, 0));
        }
    }

    /// The bookkeeping of a legal /pet attack or /pet qattack, once the world checks passed
    /// (feign off, stop / regroup off, the sit button up, and a sitting or feigning pet stands).
    pub fn attack_started(&mut self) -> Vec<Effect> {
        let mut e = vec![];
        self.feigned = false;
        self.stop_off(&mut e);
        self.regroup_off(&mut e);
        e.push(Effect::Button(button::SIT, 0));
        if matches!(self.order, PetOrder::Sit | PetOrder::Feign) {
            self.order = self.previous_order;
            e.push(Effect::Appearance(EA_STANDING));
        }
        e
    }

    /// Handle_OP_PetCommands for every command that needs nothing from the world but the pet's
    /// own state (everything but PET_LEADER, PET_ATTACK and PET_QATTACK, whose target checks the
    /// server does).
    pub fn command(&mut self, command: u32, cx: &CmdCtx) -> Vec<Effect> {
        use cmd::*;
        let mut e = vec![];
        if self.pet_type == pet_type::TARGET_LOCK && command != HEALTHREPORT && command != GETLOST {
            return e;
        }
        // "just let the command /pet get lost work for familiars"
        if self.pet_type == pet_type::FAMILIAR && command != GETLOST {
            return e;
        }
        let allowed = self.pet_type != pet_type::ANIMATION || (cx.aa)(command);
        let aa = (cx.aa)(command);
        let feared = cx.feared;
        match command {
            BACKOFF => {
                if !feared && allowed {
                    e.push(Effect::Say(sid::PET_CALMING, vec![]));
                    e.push(Effect::WipeHate);
                    e.push(Effect::ClearTarget);
                    self.stop_off(&mut e);
                }
            }
            HEALTHREPORT => {
                if allowed {
                    e.push(Effect::Report);
                }
            }
            // a charmed pet ignores it (`Charmed()`)
            GETLOST if self.pet_type != pet_type::CHARMED => {
                e.push(Effect::Say(sid::PET_GETLOST_STRING, vec![]));
                e.push(Effect::GetLost);
            }
            GETLOST => {}
            GUARDHERE => {
                if !feared && allowed {
                    self.feigned = false;
                    e.push(Effect::Button(button::SIT, 0));
                    e.push(Effect::Appearance(EA_STANDING));
                    e.push(Effect::Say(sid::PET_GUARDINGLIFE, vec![]));
                    self.set_order(PetOrder::Guard);
                    e.push(Effect::SaveGuardSpot);
                    e.push(Effect::StopNavigationIfIdle);
                    self.stop_off(&mut e);
                }
            }
            FOLLOWME => {
                if !feared && allowed {
                    self.feigned = false;
                    e.push(Effect::Say(sid::PET_FOLLOWING, vec![]));
                    self.set_order(PetOrder::Follow);
                    self.stand(&mut e);
                    self.stop_off(&mut e);
                }
            }
            TAUNT => {
                if allowed {
                    if self.taunting {
                        e.push(Effect::Msg(sid::PET_NO_TAUNT));
                        self.set_taunting(false, &mut e);
                    } else {
                        e.push(Effect::Msg(sid::PET_DO_TAUNT));
                        self.set_taunting(true, &mut e);
                    }
                }
            }
            TAUNT_ON => {
                if allowed {
                    e.push(Effect::Msg(sid::PET_DO_TAUNT));
                    self.set_taunting(true, &mut e);
                }
            }
            TAUNT_OFF => {
                if allowed {
                    e.push(Effect::Msg(sid::PET_NO_TAUNT));
                    self.set_taunting(false, &mut e);
                }
            }
            GUARDME => {
                if !feared && allowed {
                    self.feigned = false;
                    e.push(Effect::Say(sid::PET_GUARDME_STRING, vec![]));
                    self.set_order(PetOrder::Follow);
                    self.stand(&mut e);
                    self.stop_off(&mut e);
                }
            }
            SIT => {
                if !feared && allowed {
                    self.feigned = false;
                    e.push(Effect::Say(sid::PET_SIT_STRING, vec![]));
                    if self.order == PetOrder::Sit {
                        self.order = self.previous_order;
                        e.push(Effect::Appearance(EA_STANDING));
                    } else {
                        self.set_order(PetOrder::Sit);
                        e.push(Effect::Interrupt);
                        e.push(Effect::Appearance(1));
                    }
                }
            }
            STANDUP => {
                if !feared && allowed {
                    self.feigned = false;
                    e.push(Effect::Say(sid::PET_SIT_STRING, vec![]));
                    e.push(Effect::Button(button::SIT, 0));
                    self.order = self.previous_order;
                    e.push(Effect::Appearance(EA_STANDING));
                }
            }
            SITDOWN => {
                if !feared && allowed {
                    self.feigned = false;
                    e.push(Effect::Say(sid::PET_SIT_STRING, vec![]));
                    e.push(Effect::Button(button::SIT, 1));
                    self.set_order(PetOrder::Sit);
                    e.push(Effect::Interrupt);
                    e.push(Effect::Appearance(1));
                }
            }
            HOLD => {
                if aa {
                    if self.held {
                        e.push(Effect::Msg(sid::PET_HOLD_SET_OFF));
                        self.held = false;
                    } else {
                        e.push(Effect::Msg(sid::PET_HOLD_SET_ON));
                        e.push(Effect::Say(sid::PET_NOW_HOLDING, vec![]));
                        self.held = true;
                    }
                    self.gheld = false;
                    e.push(Effect::Button(button::GHOLD, 0));
                }
            }
            HOLD_ON => {
                if aa && !self.held {
                    e.push(Effect::Msg(sid::PET_HOLD_SET_ON));
                    e.push(Effect::Say(sid::PET_NOW_HOLDING, vec![]));
                    self.held = true;
                    self.gheld = false;
                    e.push(Effect::Button(button::GHOLD, 0));
                }
            }
            HOLD_OFF => {
                if aa && self.held {
                    e.push(Effect::Msg(sid::PET_HOLD_SET_OFF));
                    self.held = false;
                }
            }
            GHOLD => {
                if aa {
                    if self.gheld {
                        e.push(Effect::Msg(sid::PET_OFF_GHOLD));
                        self.gheld = false;
                    } else {
                        e.push(Effect::Msg(sid::PET_ON_GHOLD));
                        e.push(Effect::Say(sid::PET_GHOLD_ON_MSG, vec![]));
                        self.gheld = true;
                    }
                    self.held = false;
                    e.push(Effect::Button(button::HOLD, 0));
                }
            }
            GHOLD_ON => {
                if aa {
                    e.push(Effect::Msg(sid::PET_ON_GHOLD));
                    e.push(Effect::Say(sid::PET_GHOLD_ON_MSG, vec![]));
                    self.gheld = true;
                    self.held = false;
                    e.push(Effect::Button(button::HOLD, 0));
                }
            }
            GHOLD_OFF => {
                if aa && self.gheld {
                    e.push(Effect::Msg(sid::PET_OFF_GHOLD));
                    self.gheld = false;
                }
            }
            SPELLHOLD => {
                if aa && !feared {
                    if self.nocast {
                        e.push(Effect::Msg(sid::PET_CASTING));
                        e.push(Effect::Msg(sid::PET_SPELLHOLD_SET_OFF));
                        self.nocast = false;
                    } else {
                        e.push(Effect::Msg(sid::PET_NOT_CASTING));
                        e.push(Effect::Msg(sid::PET_SPELLHOLD_SET_ON));
                        self.nocast = true;
                    }
                }
            }
            SPELLHOLD_ON => {
                if aa && !feared && !self.nocast {
                    e.push(Effect::Msg(sid::PET_NOT_CASTING));
                    e.push(Effect::Msg(sid::PET_SPELLHOLD_SET_ON));
                    self.nocast = true;
                }
            }
            SPELLHOLD_OFF => {
                if aa && !feared && self.nocast {
                    e.push(Effect::Msg(sid::PET_CASTING));
                    e.push(Effect::Msg(sid::PET_SPELLHOLD_SET_OFF));
                    self.nocast = false;
                }
            }
            FOCUS => {
                if aa && !feared {
                    if self.focused {
                        e.push(Effect::Msg(sid::PET_NOT_FOCUSING));
                        e.push(Effect::Msg(sid::PET_FOCUS_SET_OFF));
                        self.focused = false;
                    } else {
                        e.push(Effect::Msg(sid::PET_NOW_FOCUSING));
                        e.push(Effect::Msg(sid::PET_FOCUS_SET_ON));
                        self.focused = true;
                    }
                }
            }
            FOCUS_ON => {
                if aa && !feared && !self.focused {
                    e.push(Effect::Msg(sid::PET_NOW_FOCUSING));
                    e.push(Effect::Msg(sid::PET_FOCUS_SET_ON));
                    self.focused = true;
                }
            }
            FOCUS_OFF => {
                if aa && !feared && self.focused {
                    e.push(Effect::Msg(sid::PET_NOT_FOCUSING));
                    e.push(Effect::Msg(sid::PET_FOCUS_SET_OFF));
                    self.focused = false;
                }
            }
            FEIGN => {
                if aa && !feared {
                    if cx.feign_roll > cx.feign_chance {
                        self.feigned = false;
                        e.push(Effect::FeignFailed);
                    } else {
                        e.push(Effect::FeignAggroImmunity);
                        e.push(Effect::WipeHate);
                        self.set_order(PetOrder::Feign);
                        e.push(Effect::StopNavigation);
                        e.push(Effect::Appearance(3));
                        self.feigned = true;
                        e.push(Effect::ClearFeignAggro);
                        e.push(Effect::ClearTarget);
                        e.push(Effect::Interrupt);
                    }
                }
            }
            STOP => {
                if !feared && allowed {
                    if self.stop {
                        self.stop = false;
                    } else {
                        self.stop = true;
                        e.push(Effect::StopNavigation);
                        e.push(Effect::ClearTarget);
                        self.regroup_off(&mut e);
                    }
                    e.push(Effect::Say(sid::PET_GETLOST_STRING, vec![]));
                }
            }
            STOP_ON => {
                if !feared && allowed {
                    self.stop = true;
                    e.push(Effect::StopNavigation);
                    e.push(Effect::ClearTarget);
                    e.push(Effect::Say(sid::PET_GETLOST_STRING, vec![]));
                    self.regroup_off(&mut e);
                }
            }
            STOP_OFF => {
                if !feared && allowed {
                    self.stop = false;
                    e.push(Effect::Say(sid::PET_GETLOST_STRING, vec![]));
                }
            }
            REGROUP => {
                if !feared && aa {
                    if self.regroup {
                        self.regroup = false;
                        e.push(Effect::Say(sid::PET_OFF_REGROUPING, vec![]));
                    } else {
                        self.regroup = true;
                        e.push(Effect::ClearTarget);
                        e.push(Effect::Say(sid::PET_ON_REGROUPING, vec![]));
                        self.stop_off(&mut e);
                    }
                }
            }
            REGROUP_ON => {
                if !feared && aa {
                    self.regroup = true;
                    e.push(Effect::ClearTarget);
                    e.push(Effect::Say(sid::PET_ON_REGROUPING, vec![]));
                    self.stop_off(&mut e);
                }
            }
            REGROUP_OFF if !feared && aa => {
                self.regroup = false;
                e.push(Effect::Say(sid::PET_OFF_REGROUPING, vec![]));
            }
            _ => {}
        }
        e
    }
}

/// GetRandPetName (zone/pets.cpp): "Gabtik"-style names from four syllable tables.
pub fn rand_pet_name(rng: &mut dyn ZoneRandom) -> String {
    const PART1: [&str; 7] = ["G", "J", "K", "L", "V", "X", "Z"];
    const PART2: [Option<&str>; 9] = [
        None,
        Some("ab"),
        Some("ar"),
        Some("as"),
        Some("eb"),
        Some("en"),
        Some("ib"),
        Some("ob"),
        Some("on"),
    ];
    const PART3: [Option<&str>; 5] = [None, Some("an"), Some("ar"), Some("ek"), Some("ob")];
    const PART4: [&str; 4] = ["er", "ab", "n", "tik"];
    let i1 = rng.int(0, PART1.len() as i32 - 1) as usize;
    let i2 = rng.int(0, PART2.len() as i32 - 1) as usize;
    let i3 = rng.int(0, PART3.len() as i32 - 1) as usize;
    let mut i4 = rng.int(0, PART4.len() as i32 - 1) as usize;
    // if both of these are empty, we would get an illegally short name
    if i2 == 0 && i3 == 0 {
        i4 = PART4.len() - 1;
    }
    // "ektik" isn't allowed either
    if i3 == 3 && i4 == 3 {
        i4 = rng.int(0, PART4.len() as i32 - 2) as usize;
    }
    // "Laser" isn't allowed either
    if i1 == 3 && i2 == 3 && i3 == 0 && i4 == 0 {
        i4 = rng.int(1, PART4.len() as i32 - 2) as usize;
    }
    let mut s = String::from(PART1[i1]);
    s.push_str(PART2[i2].unwrap_or(""));
    s.push_str(PART3[i3].unwrap_or(""));
    s.push_str(PART4[i4]);
    s
}

/// The pet name MakePoweredPet builds (without MakeNameUnique, which AddNPC does) for a pet that
/// was not given a name. `owner` is the owner's name (`GetName`), `clean` its clean name (`GetCleanName`);
/// `db_name` the NPC type's own name.
/// Naming 0 `s pet (clean name), 1 `s familiar, 2 `s Warder, 3 random (client owners), 4 the DB name,
/// 5 `s ward (client owners); anything else (and 3 / 5 for non-clients) `s pet.
pub fn pet_name(
    naming: i8,
    owner: &[u8],
    clean: &[u8],
    owner_is_client: bool,
    db_name: &[u8],
    rng: &mut dyn ZoneRandom,
) -> Vec<u8> {
    let with = |base: &[u8], keep: usize, suffix: &[u8]| {
        let mut v: Vec<u8> = base.iter().take(keep).copied().collect();
        v.extend_from_slice(suffix);
        v
    };
    match naming {
        0 => with(clean, 25, b"`s_pet"),
        1 => with(owner, 19, b"`s_familiar"),
        2 => with(owner, 21, b"`s_Warder"),
        4 => db_name.to_vec(),
        3 if owner_is_client => rand_pet_name(rng).into_bytes(),
        5 if owner_is_client => with(owner, 24, b"`s_ward"),
        _ => with(clean, 25, b"`s_pet"),
    }
}

/// `Mob::MakePoweredPet` (pets.cpp:119): only a client's or bot's pet is stat scaled, and only for a pets
/// row with petpower -1; an NPC owner's pet keeps the row's stats and the -1.
pub(crate) fn pet_stats_scale(owner_is_client: bool, row_petpower: i32) -> bool {
    owner_is_client && row_petpower == -1
}

/// Pet::Pet's "- (base) pet power" stat scaling for a pets row with petpower -1 (stat
/// scaling): returns the scaled (max_hp, ac, level, min_dmg, max_dmg, size).
#[allow(clippy::too_many_arguments)]
pub fn scale_pet_stats(
    act_power: i16,
    level_cap: f32,
    max_hp: i64,
    ac: i32,
    level: u8,
    min_dmg: u32,
    max_dmg: u32,
    size: f32,
) -> (i64, i32, u8, u32, u32, f32) {
    let scale = f32::from(act_power) / 100.0;
    if scale <= 0.0 {
        return (max_hp, ac, level, min_dmg, max_dmg, size);
    }
    let hp = (max_hp as f32 * (1.0 + scale)) as i64;
    let ac = (ac as f32 * (1.0 + scale)) as i32;
    let gain = 1 + i32::from(act_power) / 25;
    let add = if gain as f32 > f32::from(level) + level_cap {
        level_cap
    } else {
        gain as f32
    };
    let level = (f32::from(level) + add) as u8;
    let min_dmg = (min_dmg as f32 * (1.0 + scale / 2.0)) as u32;
    let max_dmg = (max_dmg as f32 * (1.0 + scale / 2.0)) as u32;
    let grown = size * (1.0 + scale / 2.0);
    let size = if grown > size * 3.0 {
        size * 3.0
    } else {
        grown
    };
    (hp, ac, level, min_dmg, max_dmg, size)
}

/// The slots a pet wears and carries in character_pet_inventory (invslot EQUIPMENT_BEGIN..=END).
const EQUIPMENT_COUNT: usize = 23;

/// `LootdropEntriesRepository::NewNpcEntity()` as the pet code uses it: worn, one charge.
fn pet_loot_entry() -> LootdropEntries {
    LootdropEntries {
        equip_item: 1,
        item_charges: 1,
        ..Default::default()
    }
}

/// A Client's pet rows (PetInfo): what Save writes and the zone-in reads.
#[derive(Default, Clone, Debug)]
pub struct SavedPet {
    pub name: String,
    pub power: i16,
    pub spell_id: u16,
    pub hp: i64,
    pub mana: i64,
    pub size: f32,
    pub taunting: bool,
    /// (slot, spell id, caster level, ticsremaining, counters, instrument mod)
    pub buffs: Vec<(u16, u16, u8, i32, i32, u8)>,
    /// (slot, item id)
    pub items: Vec<(u8, u32)>,
}

fn nearest(a: [f32; 4], b: [f32; 4]) -> f32 {
    let [dx, dy, dz] = std::array::from_fn(|i| a[i] - b[i]);
    dx * dx + dy * dy + dz * dz
}

impl crate::entity::EntityList {
    /// `Mob::GetOwner()` as `CheckWillAggro` reads it: `owner_of_npc`, or a merc's client
    /// (merc.cpp:4120-4130), and like the C++ only while that owner is in the zone, a corpse
    /// included (`GetMob` by id, mob.cpp:4526-4539)
    pub(crate) fn aggro_owner_of(&self, n: &crate::npc::Npc) -> Option<u16> {
        crate::Server::owner_of_npc(n)
            .or_else(|| n.merc.as_deref().map(|m| m.owner))
            .filter(|o| {
                self.clients.contains_key(o)
                    || self.npcs.contains_key(o)
                    || self.corpses.contains_key(o)
            })
    }
}

impl Server {
    /// Mob::GetPet for a client: the live pet NPC whose owner it is.
    pub fn pet_of(&self, owner: u16) -> Option<u16> {
        self.entity
            .npcs
            .iter()
            .find(|(_, n)| {
                !n.p_depop
                    && n.pet
                        .as_ref()
                        .is_some_and(|p| p.owner == owner && p.pet_type != pet_type::SWARM)
            })
            .map(|(&id, _)| id)
    }

    /// `Client::ProcessMovePC` for a move inside this zone (zoning.cpp:694-711): a client the zone drives is only placed
    /// (true: there is nothing else to do), and the pet of any other goes along unless the client was summoned.
    pub(crate) fn move_within_zone(
        &mut self,
        id: u16,
        zone_id: u32,
        instance_id: u32,
        to: [f32; 4],
        mode: crate::client::ZoneMode,
    ) -> bool {
        if !self
            .zone
            .as_ref()
            .is_some_and(|z| z.zone_id == zone_id && z.instance_id == instance_id)
        {
            return false;
        }
        if self.client_ai_controlled(id) {
            // GMMove(x, y, z): the heading is its default
            self.gm_move_client(id, [to[0], to[1], to[2], 0.01]);
            return true;
        }
        if mode != crate::client::ZoneMode::SummonPC {
            for pet in self.hooks.clone().pets_moved_with(self, id) {
                if let Some(p) = self.entity.npcs.get_mut(&pet).and_then(|n| n.pet.as_mut()) {
                    p.set_order(PetOrder::Follow);
                }
                self.gm_move_npc(pet, [to[0] + 15.0, to[1], to[2], 0.01]);
            }
        }
        false
    }

    /// `(IsPet() || IsTempPet()) && IsPetOwnerOfClientBot()`: the owning client or bot of a pet.
    pub(crate) fn pet_bonus_owner(&self, id: u16) -> Option<u16> {
        let owner = self.entity.npcs.get(&id)?.pet.as_ref()?.owner;
        // `IsPetOwnerOfClientBot`: a client or a bot
        (self.entity.clients.contains_key(&owner)
            || self
                .entity
                .npcs
                .get(&owner)
                .is_some_and(|n| n.bot.is_some()))
        .then_some(owner)
    }

    /// `owner->aabonuses.PetFlurry + spellbonuses.PetFlurry` (the item bonuses are not computed).
    pub(crate) fn pet_flurry_chance(&mut self, owner: u16) -> i32 {
        (self.aa_effect_sum(owner, SE_PET_FLURRY) + self.buff_effect_sum(owner, SE_PET_FLURRY).0)
            as i32
    }

    /// The pet's own `spellbonuses.PC_Pet_Rampage`: the summed chance (base values) and the highest
    /// damage modifier (limit values) of the buffs on it (SPA 464).
    pub(crate) fn pc_pet_rampage(&self, pet: u16) -> (i32, i32) {
        self.pc_pet_rampage_effect(pet, SE_PC_PET_RAMPAGE)
    }

    /// The same for SPA 465 (`PC_Pet_AE_Rampage`): the chance of an extra rampage and the damage modifier of
    /// an area rampage.
    pub(crate) fn pc_pet_ae_rampage(&self, pet: u16) -> (i32, i32) {
        self.pc_pet_rampage_effect(pet, 465)
    }

    /// SPA 466 (`PC_Pet_Flurry_Chance`): the summed chance of the pet's own buffs.
    pub(crate) fn pc_pet_flurry_chance(&self, pet: u16) -> i32 {
        self.pc_pet_rampage_effect(pet, 466).0
    }

    fn pc_pet_rampage_effect(&self, pet: u16, effect: i32) -> (i32, i32) {
        let (mut chance, mut dmg_mod) = (0, 0);
        let Some(m) = self.entity.mob_ref(pet) else {
            return (0, 0);
        };
        for b in m.buffs.slots.iter().flatten() {
            let Some(sd) = self.spells.get(b.row.spell_id) else {
                continue;
            };
            for (i, &e) in sd.formula.effect_id.iter().enumerate() {
                if e == effect {
                    chance += sd.formula.base_value[i];
                    dmg_mod = dmg_mod.max(sd.limit_value[i]);
                }
            }
        }
        (chance, dmg_mod)
    }

    /// Mob::GetUltimateOwner for the damage and kill credit: a pet's owning client, else `id`.
    pub(crate) fn ultimate_owner(&self, id: u16) -> u16 {
        // a client an NPC charmed fights on its owner's side
        if let Some(o) = self.entity.clients.get(&id).and_then(|c| c.charmed_by) {
            return o;
        }
        let Some(n) = self.entity.npcs.get(&id) else {
            return id;
        };
        // `Merc::GetOwner`: a merc's owner is the client that hired it
        n.pet
            .as_ref()
            .map(|p| p.owner)
            .or_else(|| n.merc.as_deref().map(|m| m.owner))
            .filter(|o| self.entity.clients.contains_key(o))
            .unwrap_or(id)
    }

    /// `Mob::GetCleanName` (CleanMobName): `_` becomes a space, only letters and the backquote stay
    pub(crate) fn clean_name(&self, id: u16) -> Vec<u8> {
        let name = if let Some(c) = self.entity.clients.get(&id) {
            &c.name
        } else if let Some(n) = self.entity.npcs.get(&id) {
            &n.name
        } else {
            return vec![];
        };
        let end = name
            .iter()
            .position(|&b| b == 0)
            .unwrap_or(name.len())
            .min(63);
        name[..end]
            .iter()
            .filter_map(|&b| match b {
                b'_' => Some(b' '),
                b if b.is_ascii_alphabetic() || b == b'`' => Some(b),
                _ => None,
            })
            .collect()
    }

    /// Mob::SayString(Client *to, type, string_id, args...): the pet "says" a eqstr to its owner.
    pub(crate) fn pet_say_to(&mut self, pet: u16, to: u16, typ: u32, id: u32, args: &[Vec<u8>]) {
        let name = self.clean_name(pet);
        let mut a: Vec<&[u8]> = vec![&name];
        let id_str = id.to_string().into_bytes();
        a.push(&id_str);
        a.extend(args.iter().map(Vec::as_slice));
        if let Some(c) = self.entity.clients.get_mut(&to) {
            c.message_string_args(typ, sid::GENERIC_STRINGID_SAY, &a);
        }
    }

    /// Mob::SayString(string_id, ...): MessageCloseString(this, false, 200, 10, ...)
    pub(crate) fn pet_say_close(&mut self, pet: u16, id: u32, args: &[Vec<u8>]) {
        let Some(at) = self.combat_body(pet).map(|b| b.pos) else {
            return;
        };
        let name = self.clean_name(pet);
        let id_str = id.to_string().into_bytes();
        let mut a: Vec<&[u8]> = vec![&name, &id_str];
        a.extend(args.iter().map(Vec::as_slice));
        for c in self.entity.clients.values_mut() {
            if nearest(c.position, at) < 200.0 * 200.0 {
                c.message_string_args(NPC_QUEST_SAY, sid::GENERIC_STRINGID_SAY, &a);
            }
        }
    }

    /// Client::SetPetCommandState: OP_PetCommandState { button_id, state }
    pub(crate) fn pet_button(&mut self, owner: u16, button: u8, state: u8) {
        if let Some(c) = self.entity.clients.get_mut(&owner) {
            let mut b = u32::from(button).to_le_bytes().to_vec();
            b.extend(u32::from(state).to_le_bytes());
            c.queue_connected(OP_PetCommandState, b);
        }
    }

    /// The buttons a freshly summoned pet resets (SE_SummonPet, UF and later clients).
    fn pet_reset_buttons(&mut self, owner: u16) {
        for (b, s) in [
            (button::SIT, 0),
            (button::STOP, 0),
            (button::REGROUP, 0),
            (button::FOLLOW, 1),
            (button::GUARD, 0),
            (button::HOLD, 0),
            (button::GHOLD, 0),
            (button::FOCUS, 0),
            (button::SPELLHOLD, 0),
        ] {
            self.pet_button(owner, b, s);
        }
    }

    /// Mob::SendPetBuffsToClient: OP_PetBuffWindow to the owner.
    pub(crate) fn send_pet_buffs(&mut self, pet: u16) {
        let Some(n) = self.entity.npcs.get(&pet) else {
            return;
        };
        let Some(owner) = n.pet.as_ref().map(|p| p.owner) else {
            return;
        };
        let mut pbs: PetBuff_Struct = eq_rof2::pod::zeroed();
        pbs.petid = u32::from(pet);
        let mut ids = [0u32; 30];
        let mut tics = [0i32; 30];
        let mut count = 0u32;
        for (i, b) in n.buffs.slots.iter().take(30).enumerate() {
            if let Some(b) = b {
                ids[i] = u32::from(b.row.spell_id);
                tics[i] = b.row.ticsremaining;
                count += 1;
            }
        }
        pbs.spellid = ids;
        pbs.ticsremaining = tics;
        pbs.buffcount = count;
        if let Some(c) = self.entity.clients.get_mut(&owner) {
            c.queue_connected(OP_PetBuffWindow, eq_rof2::pod::bytes(&pbs).to_vec());
        }
    }

    /// CompleteConnect: the owner of a restored pet gets its buff window.
    pub(crate) fn send_pet_buff_window_to(&mut self, owner: u16) {
        if let Some(pet) = self.pet_of(owner) {
            self.send_pet_buffs(pet);
        }
    }

    /// The pets-table row for `pet_type`: ZoneDatabase::GetPoweredPetEntry.
    /// `ZoneDatabase::GetPetEntry`
    pub(crate) async fn powered_pet_entry(&self, pet_type: &str, power: i16) -> Option<Pets> {
        let mut conn = self.db.conn().await.ok()?;
        crate::db::ok(
            self.db
                .repo::<Pets>()
                .get_powered_pet_entry(&mut conn, pet_type, power)
                .await,
            "GetPoweredPetEntry",
        )
    }

    /// ZoneDatabase::GetBasePetItems: the nested equipment sets (a slot keeps the first item).
    async fn base_pet_items(&self, set: i32) -> Option<[u32; EQUIPMENT_COUNT]> {
        if set < 0 {
            return None;
        }
        let mut items = [0u32; EQUIPMENT_COUNT];
        let (mut cur, mut depth) = (set, 0);
        while cur >= 0 && depth < 5 {
            let sets = self
                .db
                .raw_ok(&format!(
                    "SELECT nested_set FROM {} WHERE set_id = '{cur}'",
                    self.db.t("pets_equipmentset")
                ))
                .await?;
            if sets.len() != 1 {
                crate::log!(
                    Error,
                    "Error in GetBasePetItems equipment set [{cur}] does not exist"
                );
                return None;
            }
            let next = crate::strings::to_int(&crate::db::cell(&sets[0], 0).unwrap_or_default());
            if let Some(rows) = self
                .db
                .raw_ok(&format!(
                    "SELECT slot, item_id FROM {} WHERE set_id='{cur}'",
                    self.db.t("pets_equipmentset_entries")
                ))
                .await
            {
                for r in rows {
                    let slot = crate::strings::to_int(&crate::db::cell(&r, 0).unwrap_or_default());
                    let item =
                        crate::strings::to_int(&crate::db::cell(&r, 1).unwrap_or_default()) as u32;
                    if (0..EQUIPMENT_COUNT as i32).contains(&slot) && items[slot as usize] == 0 {
                        items[slot as usize] = item;
                    }
                }
            }
            cur = next;
            depth += 1;
        }
        Some(items)
    }

    /// Mob::MakePoweredPet for a client owner (`petpower` -1 = the equipped pet focus, which this
    /// port does not compute: 0). Returns the pet's entity id.
    #[allow(clippy::too_many_arguments)]
    pub(crate) async fn make_powered_pet(
        &mut self,
        owner: u16,
        spell_id: u16,
        pettype: &str,
        petpower: i16,
        petname: Option<&[u8]>,
        in_size: f32,
    ) -> Option<u16> {
        if self.pet_of(owner).is_some() {
            return None;
        }
        // the owner is a client or an NPC caster (`Mob::MakePoweredPet`)
        self.combat_body(owner)?;
        let owner_name = self.clean_name(owner);
        // petpower -1: the pet power of the owner's foci (focusPetPower)
        let act_power: i16 = if petpower == -1 {
            match self.spells.get(spell_id).cloned() {
                Some(sd) => self.focus_effect(owner, FocusKind::PetPower, &sd) as i16,
                None => 0,
            }
        } else {
            petpower.max(0)
        };
        let Some(mut record) = self.powered_pet_entry(pettype, act_power).await else {
            if let Some(c) = self.entity.clients.get_mut(&owner) {
                c.message(13, &format!("Unable to find data for pet {pettype}"));
            }
            crate::log!(
                Error,
                "Unable to find data for pet [{pettype}], check pets table"
            );
            return None;
        };
        // find the NPC data for the specified NPC type
        let disable_last = self.rules.b("NPC:DisableLastNames");
        let mut table = std::mem::take(&mut self.zone.as_mut()?.spawns.npctable);
        let base = self
            .db
            .load_npc_types_data(&mut table, record.npcID as u32, None, disable_last)
            .await;
        self.zone.as_mut()?.spawns.npctable = table;
        let Some(base) = base else {
            if let Some(c) = self.entity.clients.get_mut(&owner) {
                c.message(13, &format!("Unable to load NPC data for pet {pettype}"));
            }
            crate::log!(
                Error,
                "Unable to load NPC data for pet [{pettype}] (NPC ID [{}]), check pets and npc_types tables",
                record.npcID
            );
            return None;
        };
        // we copy the npc_type data because we need to edit it a bit
        let mut t = (*base).clone();
        // If pet power is set to -1 in the DB, use stat scaling (a client's or bot's pet only)
        let owner_bot = self
            .entity
            .npcs
            .get(&owner)
            .is_some_and(|n| n.bot.is_some());
        // `(IsClient() || IsBot()) && record.petpower == -1`
        if pet_stats_scale(
            self.entity.clients.contains_key(&owner) || owner_bot,
            record.petpower,
        ) {
            let cap = self.rules.r("Pets:PetPowerLevelCap");
            let (hp, ac, level, min, max, size) = scale_pet_stats(
                act_power,
                cap,
                t.max_hp,
                t.combat.ac,
                t.level,
                t.combat.min_damage,
                t.combat.max_damage,
                t.size,
            );
            if act_power > 0 {
                t.max_hp = hp;
                t.current_hp = hp;
                t.combat.ac = ac;
                t.level = level;
                t.combat.min_damage = min;
                t.combat.max_damage = max;
                t.size = size;
            }
            record.petpower = i32::from(act_power);
        }
        // Live AA - Elemental Durability: aabonuses + itembonuses + spellbonuses .PetMaxHP
        let max_hp_pct = self.aa_effect_sum(owner, SE_PET_MAX_HP)
            + self.item_pet_max_hp(owner)
            + self.buff_effect_sum(owner, SE_PET_MAX_HP).0;
        if max_hp_pct != 0 {
            t.max_hp += t.max_hp * max_hp_pct / 100;
            t.current_hp = t.max_hp;
        }

        // Pet naming, the vanity name first
        let mut name = petname.map(<[u8]>::to_vec);
        if name.is_none() {
            let vanity = async {
                let mut conn = self.db.conn().await.ok()?;
                let cid = self.entity.clients.get(&owner)?.character_id;
                let row = self
                    .db
                    .repo::<CharacterPetName>()
                    .get_where(&mut conn, &format!("character_id = {cid}"))
                    .await
                    .ok()?;
                row.into_iter().next().map(|r| r.name)
            }
            .await;
            name = vanity
                .filter(|n| !n.is_empty())
                .map(|n| eq_db_repos::latin1_encode(&n));
        }
        let pet_name_bytes = if let Some(n) = name {
            let mut n = n;
            n.truncate(63);
            remove_numbers(&n)
        } else {
            // GetName: the owner's whole name (an NPC's with its number)
            let raw: Vec<u8> = match self.entity.clients.get(&owner) {
                Some(c) => c.name.clone(),
                None => self
                    .entity
                    .npcs
                    .get(&owner)
                    .map(|n| n.name.clone())
                    .unwrap_or_default(),
            };
            let raw: Vec<u8> = raw.iter().take_while(|&&b| b != 0).copied().collect();
            let owner_is_client = self.entity.clients.contains_key(&owner);
            let rng = self.zone.as_mut()?.spawns.random.as_mut();
            pet_name(
                record.petnaming,
                &raw,
                &owner_name,
                owner_is_client,
                &eq_db_repos::latin1_encode(&t.name),
                rng,
            )
        };
        t.name = eq_db_repos::latin1_decode(&pet_name_bytes);
        // Beastlord pets
        if record.petnaming == 2 {
            let race = match self.entity.clients.get(&owner) {
                Some(c) => c.pp.race,
                None => u32::from(self.entity.npcs.get(&owner)?.race),
            };
            let d = async {
                let mut conn = self.db.conn().await.ok()?;
                self.db
                    // ZoneDatabase::GetBeastlordPetData
                    .repo::<PetsBeastlordData>()
                    .get_where(&mut conn, &format!("player_race = {race}"))
                    .await
                    .ok()?
                    .into_iter()
                    .next()
            }
            .await;
            // an unknown race leaves the PetStruct defaults (zonedb.h: a wolf, neuter, size modifier 1)
            let d = d.unwrap_or(PetsBeastlordData {
                player_race: 0,
                pet_race: 42,
                texture: 0,
                helm_texture: 0,
                gender: 2,
                size_modifier: 1.0,
                face: 0,
            });
            t.race = d.pet_race as u16;
            t.texture = d.texture;
            t.helmtexture = d.helm_texture;
            t.gender = d.gender;
            t.luclinface = d.face;
            t.size *= d.size_modifier;
        }
        // monster summoning pet appearance
        if record.monsterflag != 0 {
            let zone_short = self
                .zone
                .as_ref()
                .map(|z| z.short_name.clone())
                .unwrap_or_default();
            let q = format!(
                "SELECT npcID FROM ({se} INNER JOIN {s2} ON {s2}.spawngroupID = {se}.spawngroupID) \
                 INNER JOIN {nt} ON {nt}.id = {se}.npcID \
                 WHERE {s2}.zone = '{}' AND {nt}.bodytype NOT IN (11, 33, 66, 67) \
                 AND {nt}.race NOT IN (0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 44, \
                 55, 67, 71, 72, 73, 77, 78, 81, 90, 92, 93, 94, 106, 112, 114, 127, 128, \
                 130, 139, 141, 183, 236, 237, 238, 239, 254, 266, 329, 330, 378, 379, \
                 380, 381, 382, 383, 404, 522) ORDER BY RAND() LIMIT 1",
                eq_db_repos::escape(&zone_short),
                se = self.db.t("spawnentry"),
                s2 = self.db.t("spawn2"),
                nt = self.db.t("npc_types"),
            );
            let rows = self.db.raw_ok(&q).await?;
            let mut monster = rows
                .first()
                .map(|r| crate::strings::to_int(&crate::db::cell(r, 0).unwrap_or_default()))
                .unwrap_or(0);
            // since we don't have any monsters, just make it look like an earth pet
            if monster == 0 {
                monster = 567;
            }
            let mut table = std::mem::take(&mut self.zone.as_mut()?.spawns.npctable);
            let m = self
                .db
                .load_npc_types_data(&mut table, monster as u32, None, disable_last)
                .await;
            self.zone.as_mut()?.spawns.npctable = table;
            if let Some(m) = m {
                t.race = m.race;
                t.size = m.size;
                t.texture = m.texture;
                t.gender = m.gender;
                t.luclinface = m.luclinface;
                t.helmtexture = m.helmtexture;
                t.herosforgemodel = m.herosforgemodel;
            } else {
                crate::log!(
                    Error,
                    "Error loading NPC data for monster summoning pet (NPC ID [{monster}])"
                );
            }
        }

        // Pet::Pet: next to the owner (+2, +2), a pet of the record's control type
        let opos = self.combat_body(owner)?.pos;
        let pos = [opos[0] + 2.0, opos[1] + 2.0, opos[2], opos[3]];
        // NPC::NPC: the pet's type may roll a level too
        let (t, level_roll) = self.npc_roll_level(Arc::new(t));
        let mut npc = Npc::new(t, 0, pos, level_roll);
        npc.pet = Some(PetState {
            owner_npc: !self.entity.clients.contains_key(&owner),
            owner_bot,
            ..PetState::new(
                owner,
                owner_name.clone(),
                record.petcontrol as u8,
                spell_id,
                record.petpower as i16,
            )
        });
        {
            let sp = &self.zone.as_ref()?.spawns;
            movement::send_to(
                sp.map.as_ref(),
                sp.water.as_ref(),
                &self.rules,
                &mut npc,
                eq_map::Vec3::new(pos[0], pos[1], pos[2]),
            );
        }
        // NPC::AI_Start: SaveGuardSpot
        npc.save_guard_spot(npc.position);
        if self.rules.b("Pets:ClientPetsUseOwnerNameInLastName") {
            let mut last = owner_name.clone();
            last.extend_from_slice(b"'s Pet");
            if last.len() < 32 {
                npc.lastname = last;
            }
        }
        // the base items: always loaded
        if let Some(items) = self.base_pet_items(record.equipmentset).await {
            let entry = pet_loot_entry();
            self.load_items(items.to_vec()).await;
            for id in items.into_iter().filter(|&i| i != 0) {
                if let Some(item) = self.items.source.get_item(id) {
                    crate::loot::add_loot_drop(&mut npc, &item, &entry);
                }
            }
        }
        // finally, override size if one was provided
        if in_size > 0.0 {
            npc.size = in_size;
        }
        let pet_type_now = npc.pet.as_ref().map_or(0, |p| p.pet_type);
        // NPC::AI_Start: the pet's `npc_spells_id` list (a caster pet), its mana
        self.npc_add_spells(&mut npc).await;
        let id = self.add_npc(npc);
        self.flush_spawn_now();
        // We need to handle PetType 5 (the owner's target is the only thing the pet fights)
        if pet_type_now == pet_type::TARGET_LOCK {
            // Mob::GetTarget of the owner: a client's, an NPC's or a bot's
            let target = match self.entity.clients.get(&owner) {
                Some(c) => c.combat.target,
                None => self.entity.npcs.get(&owner).and_then(|n| n.combat.target),
            };
            let target_type = self.spells.get(spell_id).map(|s| s.formula.target_type);
            let mut activate = false;
            if let Some(t) = target.filter(|&t| t != owner)
                && let (Some(tb), true) = (
                    self.combat_body(t),
                    self.entity.npcs.contains_key(&t) || self.entity.clients.contains_key(&t),
                )
            {
                activate = if target_type == Some(6) {
                    // ST_Self: "Live distance on targetlock pets that self cast"
                    nearest(tb.pos, opos) <= 200.0 * 200.0
                } else {
                    true
                };
                let refused = self.hate_refused(id, t);
                if activate && let Some(p) = self.entity.npcs.get_mut(&id) {
                    let rampage = p.rampage_ability();
                    if refused {
                        p.combat.add_rampage(t, rampage);
                    } else {
                        p.combat.add_hate(t, 1, 0, rampage);
                    }
                    p.combat.target = Some(t);
                    // nobody else gets on its hate list (SpecialAbility::AggroImmunity)
                    p.ai.special[crate::special_attacks::spec::AGGRO_IMMUNITY] = 1;
                    if let Some(ps) = p.pet.as_mut() {
                        ps.target_lock = t;
                    }
                }
            }
            if !activate {
                // boxed: the cast path is a large future and make_powered_pet sits on the spell path
                Box::pin(self.unsummon_self(id)).await;
                return None;
            }
        }
        Some(id)
    }

    /// `itembonuses.PetMaxHP`: SE_PetMaxHP of the owner's worn and focus item spells
    fn item_pet_max_hp(&self, owner: u16) -> i64 {
        self.entity.clients.get(&owner).map_or(0, |c| {
            c.vitals
                .worn_all
                .iter()
                .filter(|f| f.id == SE_PET_MAX_HP)
                .map(|f| i64::from(f.value))
                .sum()
        })
    }

    /// `CastSpell(SPELL_UNSUMMON_SELF, GetID())`, then `Kill()` if the pet is still alive: "Live like
    /// behavior, damages self for 20K".
    pub(crate) async fn unsummon_self(&mut self, id: u16) {
        const SPELL_UNSUMMON_SELF: u32 = 892;
        Box::pin(self.quest_cast_spell(id, id, SPELL_UNSUMMON_SELF, -1)).await;
        let hp = self.entity.npcs.get(&id).map_or(0, |n| n.current_hp);
        if hp > 0 {
            // Mob::Kill
            Box::pin(self.apply_spell_damage(0, id, hp + 20, 0xFFFF, true)).await;
        }
    }

    /// AddNPC(npc, true, dont_queue = true): the spawn packet goes out now, not after 50 ms.
    pub(crate) fn flush_spawn_now(&mut self) {
        if self.npcs.ts_first_spawn.is_some() {
            self.npcs.ts_first_spawn = Some(crate::timer::current_time().wrapping_sub(100));
            self.check_spawn_queue();
        }
    }

    /// SE_SummonPet / SE_Familiar / SE_SummonBSTPet: `MakePet(spell_id, spell.teleport_zone)`
    pub(crate) async fn summon_pet_effect(
        &mut self,
        owner: u16,
        spell: &crate::spell_data::SpellData,
    ) {
        if self.pet_of(owner).is_some() {
            if let Some(c) = self.entity.clients.get_mut(&owner) {
                c.message_string(chat_shout(), sid::ONLY_ONE_PET);
            }
            return;
        }
        if self
            .make_powered_pet(owner, spell.id, &spell.teleport_zone, -1, None, 0.0)
            .await
            .is_some()
        {
            self.pet_reset_buttons(owner);
        }
    }

    /// Handle_OP_PetCommands
    pub(crate) async fn handle_pet_commands(&mut self, id: u16, d: &[u8]) {
        // the decoder turned the RoF2 struct into the 8-byte emu struct
        let Some(p) = eq_rof2::pod::read::<eq_rof2::structs::emu::PetCommand_Struct>(d)
            .ok()
            .filter(|_| d.len() == size_of::<eq_rof2::structs::emu::PetCommand_Struct>())
        else {
            crate::log!(
                Error,
                "Wrong size: OP_PetCommands, size=[{}], expected [{}]",
                d.len(),
                size_of::<eq_rof2::structs::emu::PetCommand_Struct>()
            );
            return;
        };
        let (command, target) = (p.command, p.target as u16);
        let pet = self.pet_of(id);
        if pet.is_none() || command == cmd::LEADER {
            if command == cmd::LEADER {
                // we either send the ID of an NPC we're interested in or no ID for our own pet
                let target_owner = self
                    .entity
                    .npcs
                    .get(&target)
                    .map(|n| n.pet.as_ref().map(|p| p.owner));
                if let Some(owner) = target_owner {
                    // GetOwner: a player or an NPC that is still here
                    match owner.filter(|o| self.entity.mob_ref(*o).is_some()) {
                        Some(o) => {
                            let nm = self.clean_name(o);
                            self.pet_say_close(target, sid::PET_LEADERIS, &[nm]);
                        }
                        None => self.pet_say_close(target, sid::I_FOLLOW_NOONE, &[]),
                    }
                } else if self.entity.clients.contains_key(&target) {
                    self.pet_say_close(target, sid::I_FOLLOW_NOONE, &[]);
                } else if let Some(pet) = pet {
                    let nm = self.entity.clients.get(&id).map(|c| c.name.clone());
                    self.pet_say_close(pet, sid::PET_LEADERIS, &[nm.unwrap_or_default()]);
                }
            }
            return;
        }
        let pet = pet.unwrap();
        let Some(state) = self.entity.npcs.get(&pet).and_then(|n| n.pet.clone()) else {
            return;
        };
        if state.pet_type == pet_type::TARGET_LOCK
            && command != cmd::HEALTHREPORT
            && command != cmd::GETLOST
        {
            return;
        }
        if state.pet_type == pet_type::FAMILIAR && command != cmd::GETLOST {
            return;
        }
        if command == cmd::ATTACK || command == cmd::QATTACK {
            self.pet_attack_command(id, pet, command, target).await;
            return;
        }
        let (aa_cmds, feign_chance) = self.aa_pet_bonuses(id);
        let aa = |c: u32| aa_cmds.contains(&c);
        let feared = self.is_feared(pet);
        // `zone->random.Int(0, 99)` of PET_FEIGN (client_packet.cpp:11705): drawn for that command only, once the pet
        // has the AA and is not feared; no other pet command draws
        let feign_roll = if command == cmd::FEIGN && aa(cmd::FEIGN) && !feared {
            self.zone.as_mut().map_or(0, |z| z.spawns.random.int(0, 99))
        } else {
            0
        };
        let cx = CmdCtx {
            feared,
            aa: &aa,
            feign_chance,
            feign_roll,
        };
        let mut st = state;
        let effects = st.command(command, &cx);
        if let Some(n) = self.entity.npcs.get_mut(&pet) {
            n.pet = Some(st);
        }
        self.run_pet_effects(id, pet, effects);
    }

    /// `aabonuses.PetCommands[command]`
    fn aa_pet_command(&self, owner: u16, command: u32) -> bool {
        self.aa_pet_bonuses(owner).0.contains(&command)
    }

    /// The effects of the AA ranks a client owns (`ApplyAABonuses` walks the same list).
    pub(crate) fn aa_rank_effects(&self, owner: u16) -> Vec<crate::aa::RankEffect> {
        let (Some(c), Some(z)) = (self.entity.clients.get(&owner), self.zone.as_ref()) else {
            return vec![];
        };
        c.aa.ranks
            .iter()
            .filter_map(|(&aa, &(points, _))| z.aa.ability_and_rank(aa, points as i32))
            .flat_map(|(_, r)| r.effects.iter().cloned())
            .collect()
    }

    /// `aabonuses.PetCommands[command]` (SE_AddPetCommand sets `limit` when `base` is nonzero,
    /// SE_FeignedMinion sets Feign) and `aabonuses.FeignedMinionChance` (the highest `base`).
    fn aa_pet_bonuses(&self, owner: u16) -> (Vec<u32>, i32) {
        let (mut cmds, mut feign) = (vec![], 0);
        for e in self.aa_rank_effects(owner) {
            match e.effect_id {
                SE_ADD_PET_COMMAND
                    if e.base_value != 0 && (0..PET_COMMAND_MAX).contains(&e.limit_value) =>
                {
                    cmds.push(e.limit_value as u32)
                }
                SE_FEIGNED_MINION => {
                    feign = feign.max(e.base_value);
                    cmds.push(cmd::FEIGN);
                }
                _ => {}
            }
        }
        (cmds, feign)
    }

    /// Apply a command's effects to the world.
    pub(crate) fn run_pet_effects(&mut self, owner: u16, pet: u16, effects: Vec<Effect>) {
        for e in effects {
            match e {
                Effect::Say(id, args) => self.pet_say_to(pet, owner, PET_RESPONSE, id, &args),
                Effect::Msg(id) => {
                    if let Some(c) = self.entity.clients.get_mut(&owner) {
                        c.message_string(PET_RESPONSE, id);
                    }
                }
                Effect::Button(b, s) => self.pet_button(owner, b, s),
                Effect::Appearance(a) => self.set_pet_appearance(pet, a),
                Effect::StopNavigation => {
                    if let Some(n) = self.entity.npcs.get_mut(&pet) {
                        movement::stop_navigation(n);
                    }
                }
                Effect::StopNavigationIfIdle => {
                    if let Some(n) = self.entity.npcs.get_mut(&pet)
                        && n.combat.target.is_none()
                    {
                        movement::stop_navigation(n);
                    }
                }
                Effect::ClearTarget => {
                    if let Some(n) = self.entity.npcs.get_mut(&pet) {
                        n.combat.target = None;
                    }
                }
                Effect::WipeHate => {
                    if let Some(n) = self.entity.npcs.get_mut(&pet) {
                        n.combat.hate = Default::default();
                        n.combat.target = None;
                    }
                }
                Effect::SaveGuardSpot => {
                    if let Some(n) = self.entity.npcs.get_mut(&pet) {
                        n.save_guard_spot(n.position);
                    }
                }
                Effect::Report => {
                    // ConvertArrayF(GetHPRatio()): "%0.2f"
                    let ratio = self.entity.npcs.get(&pet).map_or(0.0, |n| {
                        crate::special_attacks::hp_ratio(n.current_hp, n.max_hp)
                    });
                    if let Some(c) = self.entity.clients.get_mut(&owner) {
                        c.message_string_args(
                            PET_RESPONSE,
                            sid::PET_REPORT_HP,
                            &[format!("{ratio:.2}").as_bytes()],
                        );
                    }
                    // mypet->ShowBuffs(this): the buff popup
                    self.show_buffs_of(owner, crate::gmcmd_cmds::Tgt::Npc(pet));
                }
                Effect::GetLost => {
                    if let Some(n) = self.entity.npcs.get_mut(&pet) {
                        n.p_depop = true;
                        // SetPet(nullptr): the owner link is gone
                        n.pet = None;
                    }
                }
                Effect::Interrupt => self.interrupt_active_spell(pet),
                Effect::ClearFeignAggro => self.clear_feign_aggro(pet),
                Effect::FeignAggroImmunity => {
                    let owner_has = self.spell_mob(owner).is_some_and(|m| {
                        m.special[crate::special_attacks::spec::AGGRO_IMMUNITY] != 0
                    });
                    if let Some(n) = self.entity.npcs.get_mut(&pet) {
                        n.ai.special[crate::special_attacks::spec::AGGRO_IMMUNITY] =
                            i32::from(owner_has);
                        n.sync_special_abilities();
                    }
                }
                Effect::FeignFailed => {
                    let name = self.clean_name(pet);
                    self.pet_say_close_plain(pet, sid::STRING_FEIGNFAILED, &name);
                }
            }
        }
    }

    /// MessageCloseString(this, false, 200, 10, id, name)
    fn pet_say_close_plain(&mut self, pet: u16, id: u32, name: &[u8]) {
        let Some(at) = self.combat_body(pet).map(|b| b.pos) else {
            return;
        };
        for c in self.entity.clients.values_mut() {
            if nearest(c.position, at) < 200.0 * 200.0 {
                c.message_string_args(10, id, &[name]);
            }
        }
    }

    /// Mob::SetAppearance for a pet: the animation to everyone when it changes.
    fn set_pet_appearance(&mut self, pet: u16, a: u8) {
        let Some(n) = self.entity.npcs.get_mut(&pet) else {
            return;
        };
        if n.appearance == a {
            return;
        }
        n.appearance = a;
        self.npc_appearance_packet(pet, a, false);
    }

    /// PET_ATTACK and PET_QATTACK
    async fn pet_attack_command(&mut self, owner: u16, pet: u16, command: u32, target_id: u16) {
        // a feared pet attacks nothing (QATTACK checks it first)
        if command == cmd::QATTACK && self.is_feared(pet) {
            return;
        }
        // PET_QATTACK attacks the owner's own target
        let target = if command == cmd::QATTACK {
            match self
                .entity
                .clients
                .get(&owner)
                .and_then(|c| c.combat.target)
            {
                Some(t) => t,
                None => return,
            }
        } else {
            target_id
        };
        let Some(tbody) = self.combat_body(target) else {
            return;
        };
        let Some(pbody) = self.combat_body(pet) else {
            return;
        };
        // Mob::DoLosChecks of the client (the owner), not of the pet
        if self.rules.b("Pets:PetsRequireLoS") && !self.do_los_checks(owner, target) {
            self.pet_say_to(pet, owner, NPC_QUEST_SAY, sid::NOT_LEGAL_TARGET, &[]);
            return;
        }
        // a mezzed target is not woken: the owner hears CANNOT_WAKE
        if self.entity.mob_ref(target).is_some_and(|m| m.buffs.mezzed) {
            let (pn, tn) = (self.clean_name(pet), self.clean_name(target));
            if let Some(c) = self.entity.clients.get_mut(&owner) {
                c.message_string_args(NPC_QUEST_SAY, sid::CANNOT_WAKE, &[&pn, &tn]);
            }
            return;
        }
        if self.is_feared(pet) {
            return;
        }
        // `mypet->IsAttackAllowed(target)` (client_packet.cpp:11228): no-combat zones, immunities, mounts, the owner and other
        // players' pets all answer NOT_LEGAL_TARGET
        let legal = self.attack_allowed(pet, target);
        if !legal {
            self.pet_say_to(pet, owner, NPC_QUEST_SAY, sid::NOT_LEGAL_TARGET, &[]);
            return;
        }
        let ptype = self
            .entity
            .npcs
            .get(&pet)
            .and_then(|n| n.pet.as_ref())
            .map_or(0, |p| p.pet_type);
        if command == cmd::ATTACK {
            // Aggro:PetAttackRange (squared distance, takes Z into account)
            if nearest(pbody.pos, tbody.pos) >= self.rules.r("Aggro:PetAttackRange") {
                return;
            }
        }
        let range = self.rules.r("Pets:AttackCommandRange");
        let close = if command == cmd::ATTACK {
            nearest(pbody.pos, tbody.pos)
        } else {
            // DistanceSquaredNoZ
            let (dx, dy) = (pbody.pos[0] - tbody.pos[0], pbody.pos[1] - tbody.pos[1]);
            dx * dx + dy * dy
        } <= range * range;
        if ptype == pet_type::ANIMATION && !self.aa_pet_command(owner, command) {
            return;
        }
        if !close {
            return;
        }
        let Some(mut st) = self.entity.npcs.get(&pet).and_then(|n| n.pet.clone()) else {
            return;
        };
        let effects = st.attack_started();
        // AddToHateList returns for a target with BeingAggroImmunity (and the pet's own immunities); the command goes on
        let refused = self.hate_refused(pet, target);
        if let Some(n) = self.entity.npcs.get_mut(&pet) {
            let initial = crate::aggro::initial_aggro_bonus(&self.rules, n);
            n.pet = Some(st);
            // classic acts like qattack
            let mut hate = 1;
            if command == cmd::ATTACK && n.is_engaged() {
                let top = n.combat.hate.target();
                if let Some(top) = top.filter(|&t| t != target) {
                    hate += n.combat.hate.hate_of(top) - n.combat.hate.hate_of(target) + 100;
                }
            }
            let on_list = n.combat.hate.contains(target);
            let rampage = n.rampage_ability();
            if refused {
                n.combat.add_rampage(target, rampage);
            } else {
                n.combat
                    .add_hate(target, hate + if on_list { 0 } else { initial }, 0, rampage);
            }
            n.combat.target = n.combat.hate.target();
            // (a target the pet refuses to hate is not its target: only the hate list picks it, as in C++)
            if command == cmd::ATTACK && !refused {
                n.combat.target = Some(target);
            }
        }
        self.run_pet_effects(owner, pet, effects);
        let (pn, tn) = (self.clean_name(pet), self.clean_name(target));
        if let Some(c) = self.entity.clients.get_mut(&owner) {
            c.message_string_args(PET_RESPONSE, sid::PET_ATTACKING, &[&pn, &tn]);
            if command == cmd::ATTACK {
                c.combat.target = Some(target);
            }
        }
    }

    /// Mob::Damage's "Sending pet into battle due to attack": the owner was hurt by `attacker`.
    pub(crate) fn pet_defend_owner(&mut self, owner: u16, attacker: u16) {
        let Some(pet) = self.pet_of(owner) else {
            return;
        };
        if attacker == pet || attacker == owner {
            return;
        }
        let attacker_ok = self
            .entity
            .npcs
            .get(&attacker)
            .is_some_and(|n| !n.p_depop && n.current_hp > 0 && n.pet.is_none());
        if !attacker_ok {
            return;
        }
        let Some(n) = self.entity.npcs.get_mut(&pet) else {
            return;
        };
        let initial = crate::aggro::initial_aggro_bonus(&self.rules, n);
        let engaged = n.is_engaged();
        let Some(st) = n.pet.as_mut() else { return };
        if st.pet_type == pet_type::FAMILIAR
            || engaged
            || st.gheld
            || st.held
            // Mob::AddToHateList: stop / regroup pets are not engaged, so they refuse
            || st.stop
            || st.regroup
        {
            return;
        }
        let mut effects = vec![];
        if st.order == PetOrder::Sit {
            st.order = st.previous_order;
        }
        effects.push(Effect::Button(button::SIT, 0));
        effects.push(Effect::Appearance(EA_STANDING));
        n.combat.hate.add(attacker, 1 + initial, 0);
        n.combat.target = Some(attacker);
        self.run_pet_effects(owner, pet, effects);
        let (pn, an) = (self.clean_name(pet), self.clean_name(attacker));
        if let Some(c) = self.entity.clients.get_mut(&owner) {
            c.message_string_args(NPC_QUEST_SAY, sid::PET_ATTACKING, &[&pn, &an]);
        }
    }

    /// `Mob::GetOwner()` of an NPC as `AddToHateList` reads it (attack.cpp:3080-3083): its pet owner, for a swarm pet the owner its
    /// swarm info names (mob.cpp:4533-4535), and for a bot its owner client (bot.cpp:5654-5661). A swarm pet is no `IsPet()`, but
    /// it has an owner here.
    pub(crate) fn owner_of_npc(n: &crate::npc::Npc) -> Option<u16> {
        n.pet
            .as_ref()
            .filter(|p| p.pet_type != pet_type::SWARM)
            .map(|p| p.owner)
            .or_else(|| n.swarm.as_ref().map(|s| s.owner))
            .or_else(|| n.bot.as_ref().and_then(|b| b.owner))
    }

    /// A pet hit `target`: the target also hates the pet's owner (hate 0), as AddToHateList does
    /// "if other is a pet, add the pet owner".
    pub(crate) fn pet_owner_joins_hate(&mut self, pet: u16, target: u16) {
        self.pet_owner_joins_hate_ex(pet, target, false);
    }

    /// [`Self::pet_owner_joins_hate`] for a buff tic too: the pet's owner is added with `!iBuffTic` (attack.cpp:3247), so a tic
    /// adds no owner who is not on the list already (one that is has its entry refreshed); the bot's owner client is added whatever
    /// the tic (:3188-3214). Returns the mob the rest of `AddToHateList` goes on with (`other`, which a bot's pet gives way to its
    /// bot, :3189-3191), or None where C++ returns: a bot with no owner client, or one whose owner is dead or out of the zone.
    pub(crate) fn pet_owner_joins_hate_ex(
        &mut self,
        pet: u16,
        target: u16,
        buff_tic: bool,
    ) -> Option<u16> {
        let mut effective = pet;
        // `Mob::AddToHateList` (attack.cpp:3188): with `Bots:Enabled`, a bot (or the pet of one) that hits brings its
        // owner client onto the list with no hate, unless the owner is dead or out of the zone (then C++ returns) or feigning
        // (then the feign memory takes it: not ported here)
        if self.rules.b("Bots:Enabled") {
            let bot = self.entity.npcs.get(&pet).and_then(|n| {
                if n.bot.is_some() {
                    return Some(pet);
                }
                // (`other->GetOwner()->IsBot()`: a swarm pet's owner too, attack.cpp:3189)
                Self::owner_of_npc(n)
                    .filter(|o| self.entity.npcs.get(o).is_some_and(|o| o.bot.is_some()))
            });
            if let Some(bot) = bot {
                effective = bot;
                let owner = self
                    .entity
                    .npcs
                    .get(&bot)
                    .and_then(|n| n.bot.as_deref())
                    .and_then(|b| b.owner)
                    .filter(|o| self.entity.clients.contains_key(o))?;
                let c = &self.entity.clients[&owner];
                if c.combat.dead || !c.in_zone() {
                    return None;
                }
                if !c.combat.feigned
                    && let Some(t) = self.entity.npcs.get_mut(&target)
                    && !t.combat.hate.contains(owner)
                {
                    t.combat.hate.add(owner, 0, 0);
                }
            }
        }
        let Some(owner) = self.entity.npcs.get(&pet).and_then(Self::owner_of_npc) else {
            return Some(effective);
        };
        // the owner (a client, a bot or an NPC) joins unless its own AggroImmunity or the target's immunity to its kind
        // refuses (attack.cpp:3232-3248); a feigning client is the feign memory's
        let special = if let Some(c) = self.entity.clients.get(&owner) {
            if c.combat.dead || !c.in_zone() || c.combat.feigned {
                return Some(effective);
            }
            Some((None, 49))
        } else {
            self.entity
                .npcs
                .get(&owner)
                .filter(|o| !o.p_depop && o.current_hp > 0)
                .map(|o| {
                    (
                        Some(o.ai.special[24]),
                        if o.bot.is_some() { 56 } else { 50 },
                    )
                })
        };
        let Some((owner_24, kind)) = special else {
            return Some(effective);
        };
        let Some(t) = self.entity.npcs.get_mut(&target) else {
            return Some(effective);
        };
        // `AddEntToHateList(owner, 0, 0, false, !iBuffTic)`: on a tic an owner already on the list is only refreshed
        if owner_24.unwrap_or(0) == 0
            && t.ai.special[kind] == 0
            && (!buff_tic || t.combat.hate.contains(owner))
        {
            t.combat.hate.add(owner, 0, 0);
        }
        Some(effective)
    }

    /// (`Mob::SetOwnerID(0)`: a non-charmed pet without an owner depops)
    /// Each pass before the NPCs move: a pet whose owner is gone or dead depops (SetOwnerID(0) on
    /// a non-charmed pet), and a feigning pet has no target.
    pub(crate) fn pets_tick(&mut self) {
        self.npc_owned_pets_share_hate();
        self.npc_swarm_pets_share_hate();
        // NPC::SetTarget -> TryDepopTargetLockedPets (npc.cpp:533-538, pets.cpp:319-331): a swarm pet locked to a target that goes
        // for another one leaves. The places that take a target off or set one call `Npc::try_depop_target_locked` themselves
        // (feign death, the hate list removals of the zone, of a spell and of a quest, a quest's `SetTarget`, `HateSummon`); a
        // memory blur keeps the pointer in C++ (the pet stays; Rust clears the target and keeps `swarm_lock_engaged`). What the AI sets is
        // seen here.
        // shortcut: the switch is seen at this pass, not at the `SetTarget`; a switch and back within a pass is not seen.
        for n in self.entity.npcs.values_mut() {
            let lock = n.swarm_target_lock;
            if lock != 0 && n.combat.target == Some(lock) {
                n.swarm_lock_engaged = true;
            } else if n.combat.target.is_some() {
                n.try_depop_target_locked();
            }
        }
        // an NPC owner that is alive (NPC::Death's SetPet(0) depops the pet of a dead one)
        // (of the pets' owners only: a zone without pets collects nothing)
        let npcs = &self.entity.npcs;
        let npc_owners: std::collections::HashSet<u16> = npcs
            .values()
            .filter_map(|n| n.pet.as_ref().map(|p| p.owner))
            .filter(|o| npcs.get(o).is_some_and(|n| !n.p_depop && n.current_hp > 0))
            .collect();
        let clients = &self.entity.clients;
        let assist_cap = self.rules.i("Combat:NPCAssistCap");
        // NPC::SetTarget of a pet: the owner hears of its pet's new target (OP_PetHoTT) and the
        // MyPetTarget XTarget slots follow (Mob::SetTarget)
        let mut told: Vec<(u16, Option<u16>)> = vec![];
        for n in self.entity.npcs.values_mut() {
            // NPC::Process's assist timer (npc.cpp:773-778): an engaged pet (not a charmed NPC) without a target takes the
            // top of its hate list, a stopped or regrouping one too (it does not fight it: AI_Process has it not engaged)
            if n.pet
                .as_ref()
                .is_some_and(|p| p.pet_type != pet_type::CHARMED)
                && !n.asleep
                && n.ai.assist_timer.check()
                && n.combat.target.is_none()
                && !n.combat.hate.is_empty()
                && !n.ai.assist_aggro
                && n.ai.assist_cap < assist_cap
            {
                n.combat.target = n.combat.hate.target();
            }
            let target = n.combat.target;
            let Some(p) = n.pet.as_mut() else { continue };
            // (a camping owner stays until ~Client has saved the pet: client_destroy)
            // (a swarm pet outlives its owner's death: DestroyTempPets runs when the owner is destroyed)
            let gone = match clients.get(&p.owner) {
                Some(c) => c.combat.dead && p.pet_type != pet_type::SWARM,
                None => !npc_owners.contains(&p.owner),
            };
            // Mob::SetOwnerID(0) of a PetType::None pet: it is no pet any more, and stays
            if gone && p.pet_type == pet_type::NONE {
                n.pet = None;
                continue;
            }
            // (a stopped or regrouping pet keeps a target: the commands clear it, the assist timer gives one back)
            let target = if p.feigned { None } else { target };
            if p.hott_target != target {
                p.hott_target = target;
                if p.pet_type != pet_type::SWARM {
                    told.push((p.owner, target));
                }
            }
            if gone && !n.p_depop {
                n.p_depop = true;
            }
            if p.feigned {
                n.combat.target = None;
            }
        }
        for (owner, target) in told {
            let Some(c) = self.entity.clients.get_mut(&owner) else {
                continue;
            };
            c.queue_connected(
                OP_PetHoTT,
                u32::from(target.unwrap_or(0)).to_le_bytes().to_vec(),
            );
            self.update_xtarget_type(owner, crate::xtargets::kind::MY_PET_TARGET, target, None);
        }
    }

    /// `Mob::AddToHateList` between an NPC and its pet: who gets on the hate list of the one gets on the other's. A swarm pet
    /// tells its NPC (or bot) owner only (`my_owner`, attack.cpp:3271-3285, its `GetOwner()` being the swarm owner); the owner tells
    /// the swarm pet in `npc_swarm_pets_share_hate`.
    /// The refusals are those of attack.cpp:3252-3285: the AggroImmunity of the one that is told, the pet's BotAggroImmunity when
    /// the owner is a bot and its NPCAggroImmunity otherwise (`Bot::IsNPC()` is false, bot.h:326), and no familiar is told. Whoever
    /// is told has no hate for it (`AddEntToHateList(other, 0, 0)`).
    /// shortcut: shared once per pass, not at the moment of the hit; fine at the AI's speed.
    fn npc_owned_pets_share_hate(&mut self) {
        let pairs: Vec<(u16, u16, bool)> = self
            .entity
            .npcs
            .iter()
            .filter(|(_, n)| !n.p_depop)
            .filter_map(|(&id, n)| {
                n.pet
                    .as_ref()
                    .map(|p| (id, p.owner, false))
                    .or_else(|| n.swarm.as_ref().map(|s| (id, s.owner, true)))
            })
            .filter(|(_, o, _)| self.entity.npcs.contains_key(o))
            .collect();
        for (pet, owner, swarm) in pairs {
            // attack.cpp:3255-3270: a bot's pet is told of its owner's enemies only when it is not a familiar and
            // the bot has it under control (`HasControllablePet(BotAnimEmpathy::Attack)`)
            let bot_pet_listens = self.entity.npcs.get(&owner).is_none_or(|n| n.bot.is_none())
                || self.bot_has_controllable_pet(owner, 2);
            let (Some(o), Some(p)) = (self.entity.npcs.get(&owner), self.entity.npcs.get(&pet))
            else {
                continue;
            };
            let familiar = p.pet.as_ref().is_some_and(|p| p.is_familiar());
            // (the immunity of the pet to the kind of mob its owner is: a bot's BotAggroImmunity, else NPCAggroImmunity)
            let kind = if o.bot.is_some() { 56 } else { 50 };
            let (owner_immune, pet_immune) = (
                o.ai.special[24] != 0 || p.ai.special[kind] != 0,
                p.ai.special[24] != 0 || p.ai.special[kind] != 0,
            );
            // (`else if (my_owner)`: a pet that has a pet of its own tells it, not its owner, attack.cpp:3252-3271)
            let pet_has_pet = self.pet_of(pet).is_some();
            for (from, to) in [(owner, pet), (pet, owner)] {
                if from == owner && (swarm || !bot_pet_listens || familiar || pet_immune) {
                    continue;
                }
                if from == pet && (owner_immune || pet_has_pet) {
                    continue;
                }
                let Some(top) = self
                    .entity
                    .npcs
                    .get(&from)
                    .and_then(|n| n.combat.hate.target())
                else {
                    continue;
                };
                if top == pet || top == owner {
                    continue;
                }
                if let Some(n) = self.entity.npcs.get_mut(&to)
                    && !n.combat.hate.contains(top)
                {
                    n.combat.hate.add(top, 0, 0);
                }
            }
        }
    }

    /// `EntityList::AddTempPetsToHateList`: whoever gets on an NPC's hate list gets on the lists of its swarm
    /// pets too (hate 0), unless the pet is immune to aggro from that kind of mob.
    /// The refusals are those of entity.cpp:4351-4354: AggroImmunity, BotAggroImmunity for a bot, ClientAggroImmunity for a client
    /// and NPCAggroImmunity for what is neither (a bot is no `IsNPC()`, bot.h:326).
    /// shortcut: shared once per pass, not at the moment of the hit, as `npc_owned_pets_share_hate`.
    fn npc_swarm_pets_share_hate(&mut self) {
        let pairs: Vec<(u16, u16)> = self
            .entity
            .npcs
            .iter()
            .filter(|(_, n)| !n.p_depop)
            .filter_map(|(&id, n)| n.swarm.as_ref().map(|s| (id, s.owner)))
            .filter(|(_, o)| self.entity.npcs.contains_key(o))
            .collect();
        for (pet, owner) in pairs {
            let haters: Vec<u16> = self.entity.npcs[&owner].combat.hate.ids().collect();
            for other in haters {
                if other == pet {
                    continue;
                }
                let is_client = self.entity.clients.contains_key(&other);
                let is_bot = self
                    .entity
                    .npcs
                    .get(&other)
                    .is_some_and(|o| o.bot.is_some());
                let Some(n) = self.entity.npcs.get_mut(&pet) else {
                    continue;
                };
                // AggroImmunity, BotAggroImmunity, ClientAggroImmunity, NPCAggroImmunity
                let s = &n.ai.special;
                if s[24] != 0
                    || (is_bot && s[56] != 0)
                    || (is_client && s[49] != 0)
                    || (!is_client && !is_bot && s[50] != 0)
                {
                    continue;
                }
                if !n.combat.hate.contains(other) {
                    n.combat.hate.add(other, 0, 0);
                }
            }
        }
    }

    /// Mob::AI_Process's idle pet branch: do as we're told (follow, sit, guard, feign).
    pub(crate) fn pet_idle(
        ctx: &mut Ctx,
        n: &mut Npc,
        owner_pos: Option<[f32; 4]>,
        appearance: &mut Vec<(u16, u8)>,
    ) {
        let Some(p) = n.pet.as_ref() else { return };
        // A teleport queued by the owner's command (`^botsummon`) runs on this pass's movement step. In the C++ the AI
        // rarely thinks between the push and that step, so its `StopNavigation` does not meet the queued teleport; here
        // the pet thinks on every pass and would wipe it (movement.rs `teleport`).
        if n.mv
            .commands
            .iter()
            .any(|c| matches!(c, movement::Cmd::Teleport { .. }))
        {
            return;
        }
        if p.stop || n.is_rooted() || !n.ai_movement_timer.check() {
            return;
        }
        match p.order {
            PetOrder::Follow => {
                let Some(o) = owner_pos else { return };
                let dist = nearest(n.position, o);
                let z_distance = o[2] - n.position[2];
                if dist >= 400.0 || z_distance > 100.0 {
                    // Distance: >= 35 (run if far away)
                    let mode = if dist >= 1225.0 {
                        Mode::Running
                    } else {
                        Mode::Walking
                    };
                    movement::navigate_to(ctx, n, o[0], o[1], o[2], mode);
                } else {
                    movement::stop_navigation(n);
                }
            }
            PetOrder::Sit => {
                if n.appearance != 1 {
                    n.appearance = 1;
                    appearance.push((n.id, 1));
                }
            }
            PetOrder::Guard => {
                // NPC::NextGuardPosition
                let g = n.guard_point;
                let (dx, dy) = (n.position[0] - g[0], n.position[1] - g[1]);
                if dx * dx + dy * dy > 25.0 {
                    movement::navigate_to(ctx, n, g[0], g[1], g[2], Mode::Running);
                } else {
                    movement::stop_navigation(n);
                }
            }
            PetOrder::Feign => {
                if n.appearance != 3 {
                    n.appearance = 3;
                    appearance.push((n.id, 3));
                }
            }
        }
    }

    /// The pet of a dying owner (Client::Death's SetPet(0)) or leaving owner (~Client).
    pub fn depop_pet_of(&mut self, owner: u16) {
        // a charmed NPC is let go, not depopped (Client::Death: BuffFadeByEffect(Charm))
        if let Some(pet) = self.pet_of(owner)
            && self
                .entity
                .npcs
                .get(&pet)
                .and_then(|n| n.pet.as_ref())
                .is_some_and(|p| p.pet_type == pet_type::CHARMED)
        {
            self.buff_fade_charm(pet);
            return;
        }
        if let Some(pet) = self.pet_of(owner)
            && let Some(n) = self.entity.npcs.get_mut(&pet)
        {
            n.p_depop = true;
        }
    }

    // ---- character_pet_info / character_pet_buffs / character_pet_inventory ----

    /// The pet's state for Client::Save (None when there is no saveable pet).
    /// `NPC::GetPetState`
    pub(crate) fn pet_to_save(&self, owner: u16) -> Option<SavedPet> {
        let c = self.entity.clients.get(&owner)?;
        if c.combat.dead {
            return None;
        }
        self.pet_state_of(owner)
    }

    /// `NPC::GetPetState` of the owner's pet, whoever the owner is (a client's, an NPC's or a bot's).
    pub(crate) fn pet_state_of(&self, owner: u16) -> Option<SavedPet> {
        let pet = self.pet_of(owner)?;
        let n = self.entity.npcs.get(&pet)?;
        let p = n.pet.as_ref().filter(|p| p.spell_id != 0)?;
        let buffs = n
            .buffs
            .slots
            .iter()
            .take(self.rules.i("Spells:MaxTotalSlotsPET").clamp(0, 30) as usize)
            .enumerate()
            .filter_map(|(i, b)| {
                b.as_ref().map(|b| {
                    (
                        i as u16,
                        b.row.spell_id,
                        b.row.caster_level,
                        b.row.ticsremaining,
                        b.row.counters as i32,
                        b.row.instrument_mod as u8,
                    )
                })
            })
            .collect();
        let mut items: Vec<(u8, u32)> = n
            .equipment
            .iter()
            .enumerate()
            .filter_map(|(i, e)| e.as_ref().map(|it| (i as u8, it.ID)))
            .collect();
        // the unread ones keep their slot, or the first free one if the pet has since worn something there
        for &(slot, item) in &p.unread_items {
            let free = std::iter::once(slot)
                .chain(0..EQUIPMENT_COUNT as u8)
                .find(|s| items.iter().all(|(used, _)| used != s));
            if let Some(slot) = free {
                items.push((slot, item));
            }
        }
        Some(SavedPet {
            name: eq_db_repos::latin1_decode(&n.name),
            power: p.power,
            spell_id: p.spell_id,
            hp: n.current_hp,
            mana: n.mana,
            size: n.size,
            taunting: p.taunting,
            buffs,
            items,
        })
    }

    /// ZoneDatabase::SavePetInfo for the current pet (PetInfoType::Current = 0) and the suspended
    /// minion (Suspended = 1).
    pub(crate) async fn save_pet_info(&mut self, owner: u16) {
        let Some(c) = self.entity.clients.get(&owner) else {
            return;
        };
        let cid = c.character_id;
        if cid == 0 || !c.data_loaded {
            return;
        }
        let keep_suspended_rows = c.suspended_pet_unread && c.suspended_pet.is_none();
        let saved = [self.pet_to_save(owner), c.suspended_pet.clone()];
        let keep_current_rows = c.pet_unread && saved[0].is_none();
        if saved[0].is_some()
            && let Some(c) = self.entity.clients.get_mut(&owner)
        {
            // this pet's rows replace the ones that could not be read
            c.pet_unread = false;
        }
        let saved = std::sync::Arc::new(saved);
        self.writer
            .submit(cid, move |db| {
                let [current, suspended] = (*saved).clone();
                async move {
                    let r: crate::db::R<()> = async {
                        let mut conn = db.conn().await?;
                        // READ COMMITTED: the deletes by character do not take gap locks (see save_buff_rows)
                        let mut opts = mysql_async::TxOpts::default();
                        opts.with_isolation_level(mysql_async::IsolationLevel::ReadCommitted);
                        let mut tx = conn.start_transaction(opts).await?;
                        for (which, saved) in [(0i32, current), (1, suspended)] {
                            if [keep_current_rows, keep_suspended_rows][which as usize] {
                                continue;
                            }
                            let filter = format!("`char_id` = {cid} AND `pet` = {which}");
                            db.repo::<CharacterPetInfo>()
                                .delete_where(&mut tx, &filter)
                                .await?;
                            db.repo::<CharacterPetBuffs>()
                                .delete_where(&mut tx, &filter)
                                .await?;
                            db.repo::<CharacterPetInventory>()
                                .delete_where(&mut tx, &filter)
                                .await?;
                            if let Some(p) = saved {
                                let mut info = db.repo::<CharacterPetInfo>().new_entity();
                                info.char_id = cid as i32;
                                info.pet = which;
                                info.petname = p.name.clone();
                                info.petpower = i32::from(p.power);
                                info.spell_id = i32::from(p.spell_id);
                                info.hp = p.hp;
                                info.mana = p.mana;
                                info.size = p.size;
                                info.taunting = i8::from(p.taunting);
                                db.repo::<CharacterPetInfo>()
                                    .insert_many(&mut tx, &[info])
                                    .await?;
                                let buffs: Vec<_> = p
                                    .buffs
                                    .iter()
                                    .map(|&(slot, spell, level, tics, counters, imod)| {
                                        let mut b = db.repo::<CharacterPetBuffs>().new_entity();
                                        b.char_id = cid as i32;
                                        b.pet = which;
                                        b.slot = i32::from(slot);
                                        b.spell_id = i32::from(spell);
                                        b.caster_level = level as i8;
                                        b.ticsremaining = tics;
                                        b.counters = counters;
                                        b.instrument_mod = imod;
                                        b
                                    })
                                    .collect();
                                if !buffs.is_empty() {
                                    db.repo::<CharacterPetBuffs>()
                                        .insert_many(&mut tx, &buffs)
                                        .await?;
                                }
                                let items: Vec<_> = p
                                    .items
                                    .iter()
                                    .map(|&(slot, item)| {
                                        let mut i = db.repo::<CharacterPetInventory>().new_entity();
                                        i.char_id = cid as i32;
                                        i.pet = which;
                                        i.slot = i32::from(slot);
                                        i.item_id = item as i32;
                                        i
                                    })
                                    .collect();
                                if !items.is_empty() {
                                    db.repo::<CharacterPetInventory>()
                                        .insert_many(&mut tx, &items)
                                        .await?;
                                }
                            }
                        }
                        tx.commit().await
                    }
                    .await;
                    if db.pool.is_some() {
                        crate::db::ok(r, "SavePetInfo");
                    }
                }
            })
            .await;
    }

    /// ZoneDatabase::LoadPetInfo for the current pet.
    /// Handle_Connect_OP_ZoneEntry's "Load Pet": MakePoweredPet from the saved row, then
    /// SetPetState (buffs, items), SetHP, and the taunting flag.
    pub(crate) async fn restore_pet(
        &mut self,
        owner: u16,
        pre: Option<Result<Option<SavedPet>, ()>>,
        suspended: Option<Result<Option<SavedPet>, ()>>,
        ingame: bool,
    ) {
        self.load_suspended_minion(owner, suspended).await;
        if !self.rules.b("Character:PetZoneWithOwner") {
            return;
        }
        let Some(cid) = self.entity.clients.get(&owner).map(|c| c.character_id) else {
            return;
        };
        let loaded = match pre {
            Some(p) => p,
            None => load_pet_row(&self.db, cid, 0).await,
        };
        // as for the minion: rows that could not be read are not "no pet"
        if let Some(c) = self.entity.clients.get_mut(&owner) {
            c.pet_unread = loaded.is_err();
        }
        let Ok(Some(p)) = loaded else {
            return;
        };
        if p.spell_id <= 1
            || u32::from(p.spell_id) > self.spells.records
            || self.pet_of(owner).is_some()
        {
            return;
        }
        let Some(spell) = self.spells.get(p.spell_id).cloned() else {
            return;
        };
        let name = eq_db_repos::latin1_encode(&p.name);
        let Some(pet) = self
            .make_powered_pet(
                owner,
                p.spell_id,
                &spell.teleport_zone,
                p.power,
                Some(&name),
                p.size,
            )
            .await
        else {
            return;
        };
        self.set_pet_state(pet, &p).await;
        self.recalculate_buffs(pet);
        if let Some(n) = self.entity.npcs.get_mut(&pet) {
            n.current_hp = p.hp.clamp(0, n.max_hp.max(0));
            // SetMana(m_petinfo.Mana / m_suspendedminion.Mana)
            n.mana = p.mana.clamp(0, n.max_mana.max(0));
            // "Taunt persists when zoning on newer clients" (client_packet.cpp:1736-1741): not for a character still `ingame`
            if !ingame && let Some(st) = n.pet.as_mut() {
                st.taunting = p.taunting;
            }
        }
        // "Taunt persists when zoning on newer clients" (client_packet.cpp:1736): `pet->SetTaunting(m_petinfo.taunting)` moves
        // the taunt button, unless the character was still `ingame` (it did not log out cleanly)
        if !ingame {
            self.pet_button(owner, button::TAUNT, u8::from(p.taunting));
        }
        self.pet_reset_buttons(owner);
    }

    /// `LoadPetInfo(Suspended)`, then the "Moved here so it's after where we load the pet data"
    /// check: the minion is dropped unless an AA or buff has SE_ZoneSuspendMinion (308; the item
    /// bonuses are not computed).
    /// `pre`: the rows as the zone entry reads have them; None reads them here.
    async fn load_suspended_minion(
        &mut self,
        owner: u16,
        pre: Option<Result<Option<SavedPet>, ()>>,
    ) {
        let Some(cid) = self.entity.clients.get(&owner).map(|c| c.character_id) else {
            return;
        };
        let saved = match pre {
            Some(p) => p,
            None => load_pet_row(&self.db, cid, 1).await,
        };
        // aabonuses, spellbonuses and itembonuses .ZoneSuspendMinion
        let keep = self.aa_effect_sum(owner, SE_ZONE_SUSPEND_MINION) != 0
            || self.buff_effect_sum(owner, SE_ZONE_SUSPEND_MINION).0 != 0
            || self
                .item_effects(owner, SE_ZONE_SUSPEND_MINION)
                .iter()
                .any(|e| e.0 != 0);
        if let Some(c) = self.entity.clients.get_mut(&owner) {
            // Fixed vs C++: a read that failed leaves the minion's rows alone at the saves of this
            // stay (the C++ takes it as no minion and deletes them)
            c.suspended_pet_unread = saved.is_err();
            c.suspended_pet = saved.unwrap_or(None).filter(|p| keep && p.spell_id != 0);
        }
    }

    /// `Client::SuspendMinion(value)` (SE_SuspendPet): with a pet and no suspended one, the pet is put
    /// away (value 0: name only; 1: with buffs and equipment); with no pet and a suspended one, it
    /// comes back.
    pub(crate) async fn suspend_minion(&mut self, owner: u16, value: i32) {
        let Some(c) = self.entity.clients.get(&owner) else {
            return;
        };
        let suspended = c.suspended_pet.is_some();
        let Some(pet) = self.pet_of(owner) else {
            let Some(p) = c.suspended_pet.clone() else {
                return;
            };
            if u32::from(p.spell_id) >= self.spells.records {
                if let Some(c) = self.entity.clients.get_mut(&owner) {
                    c.message(
                        13,
                        &format!("Invalid suspended minion spell id ({}).", p.spell_id),
                    );
                    c.suspended_pet = None;
                }
                return;
            }
            let Some(spell) = self.spells.get(p.spell_id).cloned() else {
                return;
            };
            let name = eq_db_repos::latin1_encode(&p.name);
            let made = self
                .make_powered_pet(
                    owner,
                    p.spell_id,
                    &spell.teleport_zone,
                    p.power,
                    Some(&name),
                    p.size,
                )
                .await;
            let Some(pet) = made else {
                if let Some(c) = self.entity.clients.get_mut(&owner) {
                    c.message(13, "Failed to recall suspended minion.");
                }
                return;
            };
            if value >= 1 {
                self.set_pet_state(pet, &p).await;
                self.send_pet_buffs(pet);
            }
            self.recalculate_buffs(pet);
            if let Some(n) = self.entity.npcs.get_mut(&pet) {
                n.current_hp = p.hp.clamp(0, n.max_hp.max(0));
                // SetMana(m_petinfo.Mana / m_suspendedminion.Mana)
                n.mana = p.mana.clamp(0, n.max_mana.max(0));
                if let Some(st) = n.pet.as_mut() {
                    st.taunting = p.taunting;
                }
            }
            // NPC::SetTaunting(m_suspendedminion.taunting) (client.cpp:6397): the taunt button follows, before the message
            self.pet_button(owner, button::TAUNT, u8::from(p.taunting));
            let nm = self.clean_name(pet);
            if let Some(c) = self.entity.clients.get_mut(&owner) {
                c.message_string_args(MAGENTA, SUSPEND_MINION_UNSUSPEND, &[&nm]);
                c.suspended_pet = None;
            }
            self.pet_reset_buttons(owner);
            return;
        };
        let Some(n) = self.entity.npcs.get(&pet) else {
            return;
        };
        let spell_id = n.pet.as_ref().map_or(0, |p| p.spell_id);
        let engaged = !n.combat.hate.is_empty();
        if spell_id == 0 {
            if let Some(c) = self.entity.clients.get_mut(&owner) {
                c.message_string(chat_red(), ONLY_SUMMONED_PETS);
            }
            return;
        }
        let fighting = self
            .entity
            .npcs
            .values()
            .any(|o| o.combat.hate.contains(pet));
        if suspended {
            if let Some(c) = self.entity.clients.get_mut(&owner) {
                c.message_string(chat_red(), sid::ONLY_ONE_PET);
            }
        } else if engaged {
            if let Some(c) = self.entity.clients.get_mut(&owner) {
                c.message_string(chat_red(), SUSPEND_MINION_FIGHTING);
            }
        } else if fighting {
            // the C++ says so and goes on without suspending
            if let Some(c) = self.entity.clients.get_mut(&owner) {
                c.message_string(BLUE, SUSPEND_MINION_HAS_AGGRO);
            }
        } else {
            let Some(mut saved) = self.pet_to_save(owner) else {
                return;
            };
            if value < 1 {
                saved.buffs.clear();
                saved.items.clear();
            }
            saved.taunting = false;
            let nm = self.clean_name(pet);
            if let Some(c) = self.entity.clients.get_mut(&owner) {
                c.message_string_args(MAGENTA, SUSPEND_MINION_SUSPEND, &[&nm]);
                c.suspended_pet = Some(saved);
            }
            // Depop(false), SetPetID(0)
            if let Some(n) = self.entity.npcs.get_mut(&pet) {
                n.p_depop = true;
                n.pet = None;
            }
        }
    }

    /// NPC::SetPetState: the saved buffs (no duplicates, valid spells, charm / rune / illusion /
    /// negate dropped) and the saved equipment (no-drop items only when the rule allows).
    pub(crate) async fn set_pet_state(&mut self, pet: u16, p: &SavedPet) {
        // a database-backed item source only knows the ids it was asked to load
        self.load_items(p.items.iter().map(|&(_, id)| id).collect())
            .await;
        // `RuleB(Pets, CanTakeNoDrop) && _CLIENTPET(this) && GetPetType() <= petOther` (pets.cpp:578): the pet of a bot or
        // an NPC takes no no-drop item, nor does a charmed one
        let can_take_no_drop = self.rules.b("Pets:CanTakeNoDrop")
            && self
                .entity
                .npcs
                .get(&pet)
                .and_then(|n| n.pet.as_ref())
                .is_some_and(|p| !p.owner_npc && p.pet_type <= pet_type::NORMAL);
        let mut buffs: Vec<(u16, Buff)> = vec![];
        let max_slots = self.rules.i("Spells:MaxTotalSlotsPET");
        for &(slot, spell, level, tics, counters, imod) in &p.buffs {
            // LoadPetInfo: a saved slot past the rule is not read back (zonedb.cpp:3317)
            if i32::from(slot) >= max_slots {
                continue;
            }
            let Some(sp) = self.spells.get(spell) else {
                continue;
            };
            if tics == 0 || buffs.iter().any(|(_, b)| b.row.spell_id == spell) {
                continue;
            }
            // Charm, Rune, NegateAttacks, Illusion are not restored
            if sp
                .formula
                .effect_id
                .iter()
                .any(|e| matches!(e, 22 | 55 | 169 | 58))
            {
                continue;
            }
            let level = if level == 0 || level > 100 { 1 } else { level };
            buffs.push((
                slot,
                Buff {
                    row: eq_db_repos::tables::character_buffs::CharacterBuffs {
                        spell_id: spell,
                        caster_level: level,
                        ticsremaining: tics,
                        counters: counters as u32,
                        instrument_mod: i32::from(imod),
                        ..Default::default()
                    },
                    caster: 0,
                },
            ));
        }
        let mut worn = vec![];
        let mut unread = vec![];
        for &(slot, item) in &p.items {
            match self.items.source.get_item(item) {
                Some(it) if it.NoDrop != 0 || can_take_no_drop => worn.push(it),
                Some(_) => {}
                None if item != 0 => {
                    crate::log!(
                        Error,
                        "Pet item [{item}] could not be read: kept in the pet's rows"
                    );
                    unread.push((slot, item));
                }
                None => {}
            }
        }
        let Some(n) = self.entity.npcs.get_mut(&pet) else {
            return;
        };
        for (slot, b) in buffs {
            let slot = usize::from(slot);
            if n.buffs.slots.len() <= slot {
                n.buffs.slots.resize_with(slot + 1, || None);
            }
            n.buffs.slots[slot] = Some(b);
        }
        if let Some(st) = n.pet.as_mut() {
            st.unread_items = unread;
        }
        let entry = pet_loot_entry();
        let mut looks = vec![];
        for it in worn {
            crate::loot::add_loot_drop(n, &it, &entry);
            let slot = n.loot_items.last().map_or(-1, |l| l.equip_slot);
            looks.push(crate::trade::pet_wear_change(pet, &it, slot, true));
        }
        // `AddLootDrop(.., wear_change = true)` (pets.cpp:582): the pet is already spawned, so show what it wears
        for w in looks {
            self.entity
                .queue_clients(Some(pet), false, eq_rof2::ops::OP_WearChange, &w);
        }
        self.npc_update_light(pet);
    }

    /// Everything Client::Save and Client::~Client do for the pet: the rows are written by
    /// `save_pet_info`; a leaving owner's pet then depops.
    pub(crate) async fn pet_owner_left(&mut self, owner: u16) {
        self.depop_pet_of(owner);
    }

    /// The positions of pet owners for the follow branch.
    pub(crate) fn pet_owner_positions(&self) -> std::collections::HashMap<u16, [f32; 4]> {
        self.entity
            .npcs
            .values()
            .filter_map(|n| n.pet.as_ref())
            .filter_map(|p| self.combat_body(p.owner).map(|b| (p.owner, b.pos)))
            .collect()
    }
}

fn chat_red() -> u32 {
    13
}

fn chat_shout() -> u32 {
    crate::worldserver::chat::SHOUT
}

/// ZoneDatabase::LoadPetInfo: the `pet` rows `which` (0 current, 1 suspended minion). `Err`: a query
/// failed (counted on the thread, see `db::query_fails`), which is not "no pet": the rows are still there.
pub(crate) async fn load_pet_row(
    db: &crate::db::Db,
    cid: u32,
    which: u8,
) -> Result<Option<SavedPet>, ()> {
    let mut conn = db.conn().await.map_err(|_| ())?;
    let filter = format!("`char_id` = {cid} AND `pet` = {which}");
    let info = db
        .repo::<CharacterPetInfo>()
        .get_where(&mut conn, &filter)
        .await
        .map_err(|e| crate::db::note_err(&e))?
        .into_iter()
        .next();
    let Some(info) = info else {
        return Ok(None);
    };
    let mut p = SavedPet {
        name: info.petname,
        power: info.petpower as i16,
        spell_id: info.spell_id as u16,
        hp: info.hp,
        mana: info.mana,
        size: info.size,
        taunting: info.taunting != 0,
        ..Default::default()
    };
    for b in db
        .repo::<CharacterPetBuffs>()
        .get_where(&mut conn, &filter)
        .await
        .map_err(|e| crate::db::note_err(&e))?
    {
        if (0..30).contains(&b.slot) {
            p.buffs.push((
                b.slot as u16,
                b.spell_id as u16,
                b.caster_level as u8,
                b.ticsremaining,
                b.counters,
                b.instrument_mod,
            ));
        }
    }
    for i in db
        .repo::<CharacterPetInventory>()
        .get_where(&mut conn, &filter)
        .await
        .map_err(|e| crate::db::note_err(&e))?
    {
        if (0..EQUIPMENT_COUNT as i32).contains(&i.slot) {
            p.items.push((i.slot as u8, i.item_id as u32));
        }
    }
    Ok(Some(p))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::random::Scripted;
    use std::sync::Arc;

    /// ProcessMovePC for a move inside the zone (zoning.cpp:694-711): the pet goes along, 15 to the east and
    /// following, unless the client was summoned or leaves the zone.
    #[tokio::test]
    async fn a_move_inside_the_zone_takes_the_pet() {
        use crate::client::ZoneMode::{EvacToSafeCoords, GMSummon, SummonPC, ZoneSolicited};
        let (mut s, id, pet) = crate::spell_effects::tests::zone_fixture();
        let mut state = PetState::new(id, b"Owner".to_vec(), pet_type::NORMAL, 0, 0);
        state.set_order(PetOrder::Guard);
        s.entity.npcs.get_mut(&pet).unwrap().pet = Some(state);
        let at = |s: &Server| s.entity.npcs[&pet].position;
        let home = at(&s);
        s.move_pc_mode(id, 2, 0, [100.0, 200.0, 5.0, 0.0], SummonPC);
        s.move_pc_mode(id, 9, 0, [100.0, 200.0, 5.0, 0.0], ZoneSolicited);
        assert_eq!(at(&s), home);

        // zone 0 is here, and the pet goes by the caller's point, not the safe point the mode asks for
        s.move_pc_mode(id, 0, 0, [100.0, 200.0, 5.0, 0.0], EvacToSafeCoords);
        assert_eq!(at(&s), [115.0, 200.0, 5.0, 0.01]);
        let p = s.entity.npcs[&pet].pet.as_ref().unwrap();
        assert!(p.order == PetOrder::Follow);

        s.zone_pc(id, 2, 0, [10.0, 20.0, 5.0, 0.0], 1, GMSummon);
        assert_eq!(at(&s), [25.0, 20.0, 5.0, 0.01]);

        // rewind stays in the zone's own instance
        s.zone.as_mut().unwrap().instance_id = 7;
        s.entity.clients.get_mut(&id).unwrap().rewind = [30.0, 40.0, 5.0];
        s.handle_rewind(id);
        assert_eq!(at(&s), [45.0, 40.0, 5.0, 0.01]);
        s.zone.as_mut().unwrap().instance_id = 0;

        // Mob::GMMove of a script places the client alone
        s.quest_do(eq_quest_lua::HostAction::Teleport {
            id: u32::from(id),
            pos: [70.0, 80.0, 5.0, 9.0],
        })
        .await;
        assert_eq!(at(&s), [45.0, 40.0, 5.0, 0.01]);
        assert_eq!(s.entity.clients[&id].position, [70.0, 80.0, 5.0, 9.0]);
        s.zone_pc(id, 2, 0, [10.0, 20.0, 5.0, 0.0], 1, GMSummon);

        // a client the zone drives (feared) is placed and nothing else: its pet stays
        let run = crate::npc::Npc::new(
            Arc::new(crate::npc_types::NpcType::default()),
            0,
            [0.0; 4],
            None,
        );
        s.entity.clients.get_mut(&id).unwrap().fear_run = Some(Box::new(run));
        s.move_pc_mode(id, 2, 0, [50.0, 60.0, 5.0, 0.0], ZoneSolicited);
        assert_eq!(at(&s), [25.0, 20.0, 5.0, 0.01]);
        assert_eq!(s.entity.clients[&id].position[..2], [50.0, 60.0]);

        // -1 (`#zoneshard <zone> -1`) is the public copy and not yet "here": a request goes out with instance 0
        // (zoning.cpp:694 compares before :841 turns it into 0) and the shard pick leaves it alone
        s.cl(id).unwrap().outbox.clear();
        s.move_pc_mode(id, 2, u32::MAX, [90.0, 90.0, 5.0, 0.0], ZoneSolicited);
        let c = &s.entity.clients[&id];
        let request = c
            .outbox
            .iter()
            .find(|(o, _)| *o == eq_rof2::ops::OP_RequestClientZoneChange)
            .expect("a zone change request");
        assert_eq!(request.1[..4], [2, 0, 0, 0]);
        assert!(c.shard_skip);
        assert_eq!(c.position[..2], [50.0, 60.0]);
    }

    /// NPC::Death's SetPet(0): the pet of an NPC that is dead or gone depops, one of a live NPC stays, and a
    /// pet of PetType::None is then a pet no more.
    #[tokio::test]
    async fn an_npcs_pet_leaves_when_its_owner_is_dead_or_gone() {
        let (mut s, _) = crate::itest::server(
            0,
            crate::itest::dead_db(),
            vec![crate::itest::test_zone_row()],
        );
        let npc = |s: &mut crate::Server, hp: i64| {
            let mut n = crate::npc::Npc::new(Arc::new(Default::default()), 0, [0.0; 4], None);
            n.current_hp = hp;
            s.add_npc(n)
        };
        let alive = npc(&mut s, 10);
        let dead = npc(&mut s, 0);
        let cases = [
            (alive, pet_type::NORMAL),
            (dead, pet_type::NORMAL),
            (999, pet_type::NORMAL),
            (999, pet_type::NONE),
        ];
        let pets = cases.map(|(owner, t)| {
            let id = npc(&mut s, 10);
            s.entity.npcs.get_mut(&id).unwrap().pet =
                Some(PetState::new(owner, b"Owner".to_vec(), t, 1234, 0));
            id
        });
        s.pets_tick();
        let left = pets.map(|id| {
            let n = &s.entity.npcs[&id];
            (n.p_depop, n.pet.is_some())
        });
        assert_eq!(
            left,
            [(false, true), (true, true), (true, true), (false, false)]
        );
    }

    fn state(t: u8) -> PetState {
        PetState::new(7, b"Owner".to_vec(), t, 1234, 0)
    }

    fn cx<'a>(aa: &'a dyn Fn(u32) -> bool) -> CmdCtx<'a> {
        CmdCtx {
            feared: false,
            aa,
            feign_chance: 0,
            feign_roll: 0,
        }
    }

    #[test]
    fn sit_toggles_and_remembers_the_previous_order() {
        let none = |_| false;
        let mut s = state(pet_type::NORMAL);
        s.set_order(PetOrder::Guard);
        let e = s.command(cmd::SIT, &cx(&none));
        assert_eq!(s.order, PetOrder::Sit);
        assert_eq!(s.previous_order, PetOrder::Guard);
        assert_eq!(
            e,
            vec![
                Effect::Say(sid::PET_SIT_STRING, vec![]),
                Effect::Interrupt,
                Effect::Appearance(1)
            ]
        );
        let e = s.command(cmd::SIT, &cx(&none));
        assert_eq!(s.order, PetOrder::Guard);
        assert_eq!(e.last(), Some(&Effect::Appearance(EA_STANDING)));
        // sit twice more: previous order stays the standing one
        s.command(cmd::SITDOWN, &cx(&none));
        assert_eq!(s.previous_order, PetOrder::Guard);
        s.command(cmd::STANDUP, &cx(&none));
        assert_eq!(s.order, PetOrder::Guard);
    }

    #[test]
    fn follow_and_guard_orders() {
        let none = |_| false;
        let mut s = state(pet_type::NORMAL);
        let e = s.command(cmd::GUARDHERE, &cx(&none));
        assert_eq!(s.order, PetOrder::Guard);
        assert!(e.contains(&Effect::SaveGuardSpot));
        assert!(e.contains(&Effect::Say(sid::PET_GUARDINGLIFE, vec![])));
        let e = s.command(cmd::FOLLOWME, &cx(&none));
        assert_eq!(s.order, PetOrder::Follow);
        assert!(e.contains(&Effect::Say(sid::PET_FOLLOWING, vec![])));
        let e = s.command(cmd::GUARDME, &cx(&none));
        assert_eq!(s.order, PetOrder::Follow);
        assert!(e.contains(&Effect::Say(sid::PET_GUARDME_STRING, vec![])));
    }

    #[test]
    fn taunt_toggles_and_updates_the_button() {
        let none = |_| false;
        let mut s = state(pet_type::NORMAL);
        assert!(!s.taunting);
        let e = s.command(cmd::TAUNT, &cx(&none));
        assert!(s.taunting);
        assert_eq!(
            e,
            vec![
                Effect::Msg(sid::PET_DO_TAUNT),
                Effect::Button(button::TAUNT, 1)
            ]
        );
        let e = s.command(cmd::TAUNT, &cx(&none));
        assert!(!s.taunting);
        assert_eq!(e[0], Effect::Msg(sid::PET_NO_TAUNT));
        s.command(cmd::TAUNT_ON, &cx(&none));
        assert!(s.taunting);
        s.command(cmd::TAUNT_OFF, &cx(&none));
        assert!(!s.taunting);
    }

    #[test]
    fn backoff_wipes_hate_and_clears_stop() {
        let none = |_| false;
        let mut s = state(pet_type::NORMAL);
        s.stop = true;
        let e = s.command(cmd::BACKOFF, &cx(&none));
        assert!(!s.stop);
        assert_eq!(
            e,
            vec![
                Effect::Say(sid::PET_CALMING, vec![]),
                Effect::WipeHate,
                Effect::ClearTarget,
                Effect::Button(button::STOP, 0)
            ]
        );
    }

    #[test]
    fn stop_toggles_and_regroup_needs_the_aa() {
        let none = |_| false;
        let mut s = state(pet_type::NORMAL);
        s.regroup = true;
        s.command(cmd::STOP, &cx(&none));
        assert!(s.stop && !s.regroup);
        s.command(cmd::STOP, &cx(&none));
        assert!(!s.stop);
        // regroup, hold, spellhold, focus and feign need the AA bonus
        for c in [
            cmd::REGROUP,
            cmd::HOLD,
            cmd::GHOLD,
            cmd::SPELLHOLD,
            cmd::FOCUS,
            cmd::FEIGN,
        ] {
            assert!(s.command(c, &cx(&none)).is_empty());
        }
        let all = |_| true;
        s.command(cmd::HOLD, &cx(&all));
        assert!(s.held && !s.gheld);
        s.command(cmd::GHOLD, &cx(&all));
        assert!(s.gheld && !s.held);
        s.command(cmd::SPELLHOLD, &cx(&all));
        assert!(s.nocast);
        s.command(cmd::FOCUS, &cx(&all));
        assert!(s.focused);
        s.command(cmd::REGROUP, &cx(&all));
        assert!(s.regroup);
    }

    #[test]
    fn feign_uses_the_roll_against_the_chance() {
        let all = |_| true;
        let mut s = state(pet_type::NORMAL);
        let mut c = cx(&all);
        c.feign_chance = 50;
        c.feign_roll = 60;
        assert_eq!(s.command(cmd::FEIGN, &c), vec![Effect::FeignFailed]);
        assert!(!s.feigned);
        c.feign_roll = 10;
        let e = s.command(cmd::FEIGN, &c);
        assert!(s.feigned && s.order == PetOrder::Feign);
        assert!(e.contains(&Effect::Appearance(3)));
    }

    #[test]
    fn familiar_and_target_lock_pets_only_listen_to_a_few_commands() {
        let none = |_| false;
        let mut f = state(pet_type::FAMILIAR);
        assert!(f.command(cmd::SIT, &cx(&none)).is_empty());
        assert!(f.command(cmd::TAUNT, &cx(&none)).is_empty());
        assert_eq!(
            f.command(cmd::GETLOST, &cx(&none)),
            vec![
                Effect::Say(sid::PET_GETLOST_STRING, vec![]),
                Effect::GetLost
            ]
        );
        let mut t = state(pet_type::TARGET_LOCK);
        assert!(t.command(cmd::FOLLOWME, &cx(&none)).is_empty());
        assert_eq!(
            t.command(cmd::HEALTHREPORT, &cx(&none)),
            vec![Effect::Report]
        );
        assert_eq!(t.command(cmd::GETLOST, &cx(&none)).len(), 2);
        // an animation pet needs the AA for everything but get lost
        let mut a = state(pet_type::ANIMATION);
        assert!(a.command(cmd::FOLLOWME, &cx(&none)).is_empty());
        let all = |_| true;
        assert!(!a.command(cmd::FOLLOWME, &cx(&all)).is_empty());
    }

    #[test]
    fn a_feared_pet_ignores_movement_commands() {
        let none = |_| false;
        let mut s = state(pet_type::NORMAL);
        let mut c = cx(&none);
        c.feared = true;
        for cm in [
            cmd::BACKOFF,
            cmd::GUARDHERE,
            cmd::FOLLOWME,
            cmd::SIT,
            cmd::STOP,
        ] {
            assert!(s.command(cm, &c).is_empty());
        }
        // but it still reports health and can be sent away
        assert!(!s.command(cmd::GETLOST, &c).is_empty());
    }

    /// PET_LEADER on the pet of an NPC: the pet names its NPC owner (before, only a player owner counted and the
    /// pet said it follows no one), by its clean name (`_` as a space).
    #[tokio::test]
    async fn an_npcs_pet_names_its_npc_leader() {
        let (mut s, owner, _other, _pet) = fixture();
        s.entity.clients.get_mut(&owner).unwrap().position = [0.0; 4];
        let mut boss = Npc::new(Arc::new(Default::default()), 0, [0.0; 4], None);
        boss.name = b"Lord_Bob".to_vec();
        let boss = s.add_npc(boss);
        let mut st = PetState::new(boss, b"Lord_Bob".to_vec(), pet_type::NORMAL, 5, 0);
        st.owner_npc = true;
        let mut minion = Npc::new(Arc::new(Default::default()), 0, [1.0, 0.0, 0.0, 0.0], None);
        minion.pet = Some(st);
        let minion = s.add_npc(minion);
        s.entity.clients.get_mut(&owner).unwrap().outbox.clear();
        let mut p = cmd::LEADER.to_le_bytes().to_vec();
        p.extend(u32::from(minion).to_le_bytes());
        s.handle_pet_commands(owner, &p).await;
        let said = s.entity.clients[&owner]
            .outbox
            .iter()
            .any(|(_, b)| b.windows(8).any(|w| w == b"Lord Bob"));
        assert!(said);
    }

    /// `zone->random.Int(0, 99)` belongs to PET_FEIGN alone (client_packet.cpp:11705); a back off, a health report and the
    /// other commands draw nothing, so the seeded draws of the two stacks stay in step.
    #[tokio::test]
    async fn only_the_feign_command_draws() {
        let (mut s, owner, _other, _pet) = fixture();
        s.zone = Some(crate::zone::Zone::new(
            &s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0,
        ));
        let log = Arc::new(std::sync::Mutex::new(vec![]));
        s.zone.as_mut().unwrap().spawns.random = Box::new(crate::random::Recorded(log.clone()));
        for c in [cmd::BACKOFF, cmd::HEALTHREPORT, cmd::SITDOWN, cmd::STOP] {
            s.handle_pet_commands(owner, &[c.to_le_bytes(), [0; 4]].concat())
                .await;
        }
        assert!(log.lock().unwrap().is_empty(), "{:?}", log.lock().unwrap());
    }

    /// AI_Process: a pet whose target is mezzed tells its owner CANNOT_WAKE and drops the target from its hate.
    #[tokio::test]
    async fn a_pet_lets_its_mezzed_target_be() {
        let (mut s, owner, _other, pet) = fixture();
        s.zone = Some(crate::zone::Zone::new(
            &s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0,
        ));
        let mob = s.add_npc(Npc::new(
            Arc::new(crate::npc_types::NpcType {
                max_hp: 100,
                current_hp: 100,
                ..Default::default()
            }),
            0,
            [5.0, 0.0, 0.0, 0.0],
            None,
        ));
        let n = s.entity.npcs.get_mut(&pet).unwrap();
        n.combat.hate.add(mob, 10, 0);
        n.combat.target = Some(mob);
        s.entity.npcs.get_mut(&mob).unwrap().buffs.mezzed = true;
        s.entity.clients.get_mut(&owner).unwrap().outbox.clear();
        s.npc_melee_tick(pet).await;
        let n = &s.entity.npcs[&pet];
        assert!(!n.combat.hate.contains(mob) && n.combat.target.is_none());
        let told = s.entity.clients[&owner].outbox.iter().any(|(o, p)| {
            *o == OP_FormattedMessage
                && p.len() > 12
                && u32::from_le_bytes(p[4..8].try_into().unwrap()) == sid::CANNOT_WAKE
        });
        assert!(told);
    }

    /// PET_HEALTHREPORT: the owner hears the pet's ratio as "%0.2f" and gets the ShowBuffs popup.
    /// Before, the ratio was a whole number and the pet buff window was sent instead of the popup.
    #[tokio::test]
    async fn a_health_report_gives_two_decimals_and_the_buff_popup() {
        let (mut s, owner, _other, pet) = fixture();
        let n = s.entity.npcs.get_mut(&pet).unwrap();
        n.max_hp = 3;
        n.current_hp = 2;
        s.entity.clients.get_mut(&owner).unwrap().outbox.clear();
        s.handle_pet_commands(owner, &[cmd::HEALTHREPORT.to_le_bytes(), [0; 4]].concat())
            .await;
        let out = &s.entity.clients[&owner].outbox;
        assert!(out.iter().any(|(_, b)| b.windows(5).any(|w| w == b"66.67")));
        assert!(out.iter().any(|(o, _)| *o == OP_OnLevelMessage));
    }

    /// ZoneDatabase::LoadPetInfo (zonedb.cpp:3317) reads back the saved buff slots under Spells:MaxTotalSlotsPET only.
    /// Before, every saved slot came back whatever the rule said.
    #[tokio::test]
    async fn saved_pet_buffs_past_the_slot_rule_are_not_restored() {
        for (rule, kept) in [("30", 2), ("3", 1)] {
            let (mut s, _owner, _other, pet) = fixture();
            s.rules.set("Spells:MaxTotalSlotsPET", rule);
            let buff = |id| crate::spell_effects::tests::spell(id, 0, 1, 6, false);
            s.spells.insert_for_test(buff(5));
            s.spells.insert_for_test(buff(6));
            let saved = SavedPet {
                buffs: vec![(0, 5, 1, 6, 0, 0), (3, 6, 1, 6, 0, 0)],
                ..Default::default()
            };
            s.set_pet_state(pet, &saved).await;
            let slots = &s.entity.npcs[&pet].buffs.slots;
            assert_eq!(slots.iter().flatten().count(), kept, "rule {rule}");
        }
    }

    /// A database-backed item source has no item before it is asked to load it (a zone that has not seen the pet's
    /// equipment): the restored pet wears it, the next save keeps the rows, and an item that cannot be read stays in them.
    #[tokio::test]
    async fn a_restored_pet_keeps_items_the_zone_had_not_loaded() {
        let tables = [
            ("character_pet_info", ""),
            ("character_pet_buffs", ""),
            ("character_pet_inventory", ""),
            ("items", "id IN (1001, 5001)"),
        ];
        crate::itest::with_scratch(&tables, |db| async move {
            let (mut s, owner, _other, pet) = fixture_on(db.clone());
            s.items.source = Box::new(crate::item_data::DbItems::default());
            let c = s.entity.clients.get_mut(&owner).unwrap();
            c.character_id = 1;
            c.data_loaded = true;
            // two items the database has and one it does not (999999)
            db.raw(&format!(
                "INSERT INTO {} (char_id, pet, petname, spell_id) VALUES (1, 0, 'Pet', 5)",
                db.t("character_pet_info")
            ))
            .await;
            db.raw(&format!(
                "INSERT INTO {} (char_id, pet, slot, item_id) VALUES (1, 0, 13, 5001), (1, 0, 17, 1001), (1, 0, 20, 999999)",
                db.t("character_pet_inventory")
            ))
            .await;
            let rows = || async {
                let p = load_pet_row(&db, 1, 0).await.unwrap().unwrap();
                let mut ids: Vec<u32> = p.items.iter().map(|&(_, i)| i).collect();
                ids.sort_unstable();
                ids
            };
            assert_eq!(rows().await, [1001, 5001, 999999]);
            let saved = load_pet_row(&db, 1, 0).await.unwrap().unwrap();
            s.set_pet_state(pet, &saved).await;
            assert_eq!(s.entity.npcs[&pet].equipment.iter().flatten().count(), 2);
            s.entity.clients.get_mut(&owner).unwrap().pet_unread = true;
            s.save_pet_info(owner).await;
            assert!(!s.entity.clients[&owner].pet_unread, "replaced by this pet's rows");
            assert_eq!(rows().await, [1001, 5001, 999999]);

            // rows that could not be read at zone entry are not deleted by a save without a pet
            s.entity.npcs.remove(&pet);
            s.entity.clients.get_mut(&owner).unwrap().pet_unread = true;
            s.save_pet_info(owner).await;
            assert_eq!(rows().await, [1001, 5001, 999999]);
            s.entity.clients.get_mut(&owner).unwrap().pet_unread = false;
            s.save_pet_info(owner).await;
            assert!(load_pet_row(&db, 1, 0).await.unwrap().is_none());
        })
        .await;
    }

    /// PET_SITDOWN: a sitting pet stops the spell it was casting (`InterruptSpell`). Before, it went on
    /// casting while it sat.
    #[tokio::test]
    async fn a_pet_told_to_sit_stops_casting() {
        let (mut s, owner, _other, pet) = fixture();
        let sp = Arc::new(crate::spell_effects::tests::spell(5, 0, 1, 0, false));
        s.entity.npcs.get_mut(&pet).unwrap().mob.casting.active =
            Some(crate::spells::Cast::npc(sp, pet, 3000, 0, 0));
        s.handle_pet_commands(owner, &[cmd::SITDOWN.to_le_bytes(), [0; 4]].concat())
            .await;
        assert!(!s.entity.npcs[&pet].mob.casting.is_casting());
    }

    /// PET_GETLOST: a charmed pet (`Charmed()`) ignores it, so a charmed NPC is never depopped by it
    #[test]
    fn a_charmed_pet_ignores_get_lost() {
        let none = |_| false;
        let mut s = state(pet_type::CHARMED);
        assert!(s.command(cmd::GETLOST, &cx(&none)).is_empty());
    }

    /// PET_ATTACK on a mezzed target: the owner hears CANNOT_WAKE and the pet stays out of it; a feared
    /// (or fleeing) pet attacks nothing.
    #[tokio::test]
    async fn a_pet_does_not_wake_a_mezzed_target_or_attack_while_feared() {
        let (mut s, owner, _other, pet) = fixture();
        let mob = s.add_npc(Npc::new(
            Arc::new(crate::npc_types::NpcType {
                max_hp: 100,
                current_hp: 100,
                ..Default::default()
            }),
            0,
            [5.0, 0.0, 0.0, 0.0],
            None,
        ));
        s.entity.npcs.get_mut(&mob).unwrap().buffs.mezzed = true;
        s.entity.clients.get_mut(&owner).unwrap().outbox.clear();
        s.pet_attack_command(owner, pet, cmd::ATTACK, mob).await;
        let cannot_wake = s.entity.clients[&owner].outbox.iter().any(|(o, p)| {
            *o == OP_FormattedMessage
                && p.len() > 12
                && u32::from_le_bytes(p[4..8].try_into().unwrap()) == sid::CANNOT_WAKE
        });
        assert!(cannot_wake);
        assert!(s.entity.npcs[&pet].combat.hate.is_empty());
        s.entity.npcs.get_mut(&mob).unwrap().buffs.mezzed = false;
        s.entity.npcs.get_mut(&pet).unwrap().buffs.feared = true;
        s.pet_attack_command(owner, pet, cmd::ATTACK, mob).await;
        assert!(s.entity.npcs[&pet].combat.hate.is_empty(), "feared");
        s.entity.npcs.get_mut(&pet).unwrap().buffs.feared = false;
        s.pet_attack_command(owner, pet, cmd::ATTACK, mob).await;
        assert!(
            !s.entity.npcs[&pet].combat.hate.is_empty(),
            "attacks once neither"
        );
    }

    /// A focused pet does not ask ImprovedTaunt: it neither locks onto the caster of the taunt buff nor fades the buff when that
    /// caster is gone, while an unfocused one does both (mob_ai.cpp:1075-1086).
    #[tokio::test]
    async fn a_focused_pet_ignores_an_improved_taunt() {
        use crate::buffs::Buff;
        use eq_db_repos::tables::character_buffs::CharacterBuffs;
        for (focused, caster_here) in [(false, true), (true, true), (false, false), (true, false)] {
            let (mut s, _client, pet) = crate::spell_effects::tests::zone_fixture();
            s.zone.as_mut().unwrap().can_combat = true;
            let mk = |s: &mut Server| {
                s.add_npc(Npc::new(
                    Arc::new(crate::npc_types::NpcType {
                        max_hp: 100,
                        current_hp: 100,
                        ..Default::default()
                    }),
                    0,
                    [3.0, 0.0, 0.0, 0.0],
                    None,
                ))
            };
            let (first, taunter) = (mk(&mut s), mk(&mut s));
            {
                let n = s.entity.npcs.get_mut(&pet).unwrap();
                let mut st = PetState::new(0, b"Owner".to_vec(), pet_type::NORMAL, 0, 0);
                st.focused = focused;
                n.pet = Some(st);
                n.combat.hate.add(first, 10, 0);
                n.combat.target = Some(first);
                // Improved Taunt: up to level 255, buff slot 0, cast by the taunter (or by nobody that is here)
                n.buffs.stats.more.improved_taunt = [255, 0, 0];
                n.buffs.slots.resize_with(4, || None);
                n.buffs.slots[0] = Some(Buff {
                    row: CharacterBuffs {
                        spell_id: 900,
                        caster_level: 30,
                        ticsremaining: 50,
                        ..Default::default()
                    },
                    caster: if caster_here { taunter } else { 4000 },
                });
            }
            s.scan_npc_aggro();
            let n = &s.entity.npcs[&pet];
            if caster_here {
                assert_eq!(
                    n.combat.target,
                    Some(if focused { first } else { taunter }),
                    "target, focused {focused}"
                );
            } else {
                assert_eq!(
                    n.buffs.slots[0].is_some(),
                    focused,
                    "the buff of a caster that is gone, focused {focused}"
                );
            }
        }
    }

    /// `AddToHateList` runs AddRampage before its immunity returns: a hit that the target refuses the hate of (`hate` None) still
    /// puts the attacker on its rampage list (attack.cpp:3087).
    #[tokio::test]
    async fn a_hit_the_target_refuses_the_hate_of_still_adds_rampage() {
        let (mut s, _owner, _other, pet) = fixture();
        let t = crate::npc_types::NpcType {
            max_hp: 100,
            current_hp: 100,
            special_abilities: format!("{},1", crate::special_attacks::spec::RAMPAGE),
            ..Default::default()
        };
        let target = s.add_npc(Npc::new(Arc::new(t), 0, [5.0, 0.0, 0.0, 0.0], None));
        let hit = eq_formulas::combat::DamageHitInfo {
            damage_done: 5,
            ..Default::default()
        };
        s.deliver_hit(pet, target, hit, None).await;
        let n = &s.entity.npcs[&target];
        assert!(n.combat.rampage.contains(&pet));
        assert!(!n.combat.hate.contains(pet));
    }

    /// A focused pet keeps the target it has when another mob climbs its hate list; an unfocused one takes the top
    /// (mob_ai.cpp:1075-1086).
    #[tokio::test]
    async fn a_focused_pet_keeps_its_target() {
        for focused in [false, true] {
            let (mut s, _client, pet) = crate::spell_effects::tests::zone_fixture();
            s.zone.as_mut().unwrap().can_combat = true;
            let mk = |s: &mut Server| {
                s.add_npc(Npc::new(
                    Arc::new(crate::npc_types::NpcType {
                        max_hp: 100,
                        current_hp: 100,
                        ..Default::default()
                    }),
                    0,
                    [3.0, 0.0, 0.0, 0.0],
                    None,
                ))
            };
            let (first, second) = (mk(&mut s), mk(&mut s));
            let n = s.entity.npcs.get_mut(&pet).unwrap();
            let mut st = PetState::new(0, b"Owner".to_vec(), pet_type::NORMAL, 0, 0);
            st.focused = focused;
            n.pet = Some(st);
            n.combat.hate.add(first, 10, 0);
            n.combat.hate.add(second, 5000, 0);
            n.combat.target = Some(first);
            s.scan_npc_aggro();
            assert_eq!(
                s.entity.npcs[&pet].combat.target,
                Some(if focused { first } else { second }),
                "focused {focused}"
            );
        }
    }

    /// PET_QATTACK asks `IsFeared()` before anything else (client_packet.cpp:11277): a feared pet stays silent for a mezzed target
    /// (no CANNOT_WAKE); PET_ATTACK for the same target says it.
    #[tokio::test]
    async fn a_feared_pet_is_not_told_about_a_mezzed_target_by_qattack() {
        for (command, says) in [(cmd::QATTACK, false), (cmd::ATTACK, true)] {
            let (mut s, owner, _other, pet) = fixture();
            let mob = s.add_npc(Npc::new(
                Arc::new(crate::npc_types::NpcType {
                    max_hp: 100,
                    current_hp: 100,
                    ..Default::default()
                }),
                0,
                [5.0, 0.0, 0.0, 0.0],
                None,
            ));
            s.entity.npcs.get_mut(&mob).unwrap().buffs.mezzed = true;
            s.entity.npcs.get_mut(&pet).unwrap().buffs.feared = true;
            s.entity.clients.get_mut(&owner).unwrap().combat.target = Some(mob);
            s.entity.clients.get_mut(&owner).unwrap().outbox.clear();
            s.pet_attack_command(owner, pet, command, mob).await;
            let cannot_wake = s.entity.clients[&owner].outbox.iter().any(|(o, p)| {
                *o == OP_FormattedMessage
                    && p.len() > 12
                    && u32::from_le_bytes(p[4..8].try_into().unwrap()) == sid::CANNOT_WAKE
            });
            assert_eq!(cannot_wake, says, "command {command}");
        }
    }

    /// `Mob::AddToHateList` for a pet that is told to hold (attack.cpp:3109-3118): a pet on ghold, or on hold and focus, takes nobody
    /// new; a pet on hold, stop or regroup takes nobody while it is not engaged; AddRampage runs first. A pet on none of them does.
    #[tokio::test]
    async fn a_held_pet_takes_nobody_onto_its_hate_list() {
        // (gheld, held, focused, stop, engaged first, takes the stranger)
        for (gheld, held, focused, stop, engaged, takes) in [
            (false, false, false, false, false, true),
            (true, false, false, false, true, false),
            (false, true, true, false, true, false),
            (false, true, false, false, true, true),
            (false, true, false, false, false, false),
            (false, false, false, true, false, false),
            (false, false, false, true, true, true),
        ] {
            for via_hit in [false, true] {
                let (mut s, _owner, _other, pet) = fixture();
                let mut t = (*s.entity.npcs[&pet].npc_type).clone();
                t.special_abilities = format!("{},1", crate::special_attacks::spec::RAMPAGE);
                s.entity.npcs.get_mut(&pet).unwrap().npc_type = Arc::new(t);
                let mk = |s: &mut Server| {
                    s.add_npc(Npc::new(
                        Arc::new(Default::default()),
                        0,
                        [5.0, 0.0, 0.0, 0.0],
                        None,
                    ))
                };
                let (known, stranger) = (mk(&mut s), mk(&mut s));
                let p = s.entity.npcs.get_mut(&pet).unwrap();
                if engaged {
                    p.combat.hate.add(known, 5, 0);
                }
                let ps = p.pet.as_mut().unwrap();
                (ps.gheld, ps.held, ps.focused, ps.stop) = (gheld, held, focused, stop);
                if via_hit {
                    let hit = eq_formulas::combat::DamageHitInfo {
                        damage_done: 5,
                        ..Default::default()
                    };
                    s.deliver_hit(stranger, pet, hit, Some(10)).await;
                } else {
                    s.npc_add_to_hate_list(pet, stranger, 10, true);
                }
                let n = &s.entity.npcs[&pet];
                let case = format!(
                    "gheld {gheld} held {held} focused {focused} stop {stop} engaged {engaged} via_hit {via_hit}"
                );
                assert_eq!(n.combat.hate.contains(stranger), takes, "{case}");
                assert!(n.combat.rampage.contains(&stranger), "rampage, {case}");
            }
        }
    }

    /// PET_ATTACK asks `IsAttackAllowed`: a target with NPCDamageImmunity (48) is no legal target for an NPC's pet, and the zone
    /// that does no combat allows none (aggro.cpp:721-960).
    #[tokio::test]
    async fn a_pet_is_not_sent_at_a_target_that_is_not_attackable() {
        for (ability, no_combat) in [(0, false), (48, false), (0, true)] {
            let (mut s, owner, _other, pet) = fixture();
            let mob = s.add_npc(Npc::new(
                Arc::new(crate::npc_types::NpcType {
                    max_hp: 100,
                    current_hp: 100,
                    ..Default::default()
                }),
                0,
                [5.0, 0.0, 0.0, 0.0],
                None,
            ));
            if ability != 0 {
                s.entity.npcs.get_mut(&mob).unwrap().ai.special[ability] = 1;
            }
            if no_combat {
                s.zone = Some(crate::zone::Zone::new(
                    &s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0,
                ));
                s.zone.as_mut().unwrap().can_combat = false;
            }
            s.pet_attack_command(owner, pet, cmd::ATTACK, mob).await;
            assert_eq!(
                s.entity.npcs[&pet].combat.hate.contains(mob),
                ability == 0 && !no_combat,
                "ability {ability} no_combat {no_combat}"
            );
        }
    }

    /// PET_ATTACK at a target with BeingAggroImmunity: `AddToHateList` returns (attack.cpp:3150), so the pet says it attacks and hates nothing.
    #[tokio::test]
    async fn a_pet_does_not_hate_a_target_with_being_aggro_immunity() {
        for immune in [false, true] {
            let (mut s, owner, _other, pet) = fixture();
            let mob = s.add_npc(Npc::new(
                Arc::new(crate::npc_types::NpcType {
                    max_hp: 100,
                    current_hp: 100,
                    ..Default::default()
                }),
                0,
                [5.0, 0.0, 0.0, 0.0],
                None,
            ));
            s.entity.npcs.get_mut(&mob).unwrap().ai.special[crate::aggro::BEING_AGGRO_IMMUNITY] =
                i32::from(immune);
            // a rampage pet: AddRampage runs before AddToHateList's refusals
            let mut t = (*s.entity.npcs[&pet].npc_type).clone();
            t.special_abilities = format!("{},1", crate::special_attacks::spec::RAMPAGE);
            s.entity.npcs.get_mut(&pet).unwrap().npc_type = Arc::new(t);
            s.pet_attack_command(owner, pet, cmd::ATTACK, mob).await;
            assert_eq!(
                s.entity.npcs[&pet].combat.hate.contains(mob),
                !immune,
                "immune {immune}"
            );
            // the pet's target is whatever its hate list picks: a refused mob is not it
            assert_eq!(
                s.entity.npcs[&pet].combat.target == Some(mob),
                !immune,
                "target, immune {immune}"
            );
            assert!(
                s.entity.npcs[&pet].combat.rampage.contains(&mob),
                "rampage, immune {immune}"
            );
        }
    }

    /// A pet's owner joins the hate list of what the pet hit, unless that refuses clients (ClientAggroImmunity, attack.cpp:3238-3242).
    #[tokio::test]
    async fn a_pets_owner_joins_the_hate_list_unless_the_target_refuses_clients() {
        for immune in [false, true] {
            let (mut s, owner, _other, pet) = fixture();
            let mob = s.add_npc(Npc::new(
                Arc::new(crate::npc_types::NpcType {
                    max_hp: 100,
                    current_hp: 100,
                    ..Default::default()
                }),
                0,
                [5.0, 0.0, 0.0, 0.0],
                None,
            ));
            s.entity.npcs.get_mut(&mob).unwrap().ai.special[49] = i32::from(immune);
            let c = s.entity.clients.get_mut(&owner).unwrap();
            c.client_state = crate::client::ClientState::Connected;
            c.conn_state = crate::client::ConnState::ClientConnectFinished;
            s.pet_owner_joins_hate(pet, mob);
            assert_eq!(
                s.entity.npcs[&mob].combat.hate.contains(owner),
                !immune,
                "immune {immune}"
            );
        }
    }

    /// The pet of an NPC or a bot brings its owner onto the target's list too: unless the owner has AggroImmunity or the target
    /// refuses the owner's kind (NPCAggroImmunity for an NPC, BotAggroImmunity for a bot).
    #[tokio::test]
    async fn the_pet_of_an_npc_or_a_bot_brings_its_owner_onto_the_hate_list() {
        for (bot, ability, owner_24, joins) in [
            (false, 50, false, false),
            (false, 56, false, true),
            (true, 56, false, false),
            (true, 50, false, true),
            (false, 0, true, false),
            (false, 0, false, true),
        ] {
            let (mut s, _owner, _other, _pet) = fixture();
            let o = if bot {
                let row = eq_db_repos::tables::bot_data::BotData {
                    bot_id: 7,
                    owner_id: 1,
                    name: "Botty".into(),
                    race: 1,
                    class_: 1,
                    level: 60,
                    ..Default::default()
                };
                let mut b = crate::bot::spawn::bot_from_data(&row, None);
                b.max_hp = 100;
                b.current_hp = 100;
                s.add_bot(b)
            } else {
                let mut o = Npc::new(Arc::new(Default::default()), 0, [0.0; 4], None);
                o.current_hp = 10;
                s.add_npc(o)
            };
            let on = s.entity.npcs.get_mut(&o).unwrap();
            on.ai.special[24] = i32::from(owner_24);
            let mut p = Npc::new(Arc::new(Default::default()), 0, [0.0; 4], None);
            p.pet = Some(PetState::new(o, b"Owner".to_vec(), pet_type::NORMAL, 0, 0));
            let p = s.add_npc(p);
            let mob = s.add_npc(Npc::new(
                Arc::new(Default::default()),
                0,
                [5.0, 0.0, 0.0, 0.0],
                None,
            ));
            s.entity.npcs.get_mut(&mob).unwrap().ai.special[ability] = 1;
            s.pet_owner_joins_hate(p, mob);
            assert_eq!(
                s.entity.npcs[&mob].combat.hate.contains(o),
                joins,
                "bot {bot}, ability {ability}, owner 24 {owner_24}"
            );
        }
    }

    #[test]
    fn attack_wakes_a_sitting_pet_and_clears_stop_and_regroup() {
        let mut s = state(pet_type::NORMAL);
        s.set_order(PetOrder::Guard);
        s.set_order(PetOrder::Sit);
        s.stop = true;
        s.regroup = true;
        let e = s.attack_started();
        assert_eq!(s.order, PetOrder::Guard);
        assert!(!s.stop && !s.regroup);
        assert_eq!(
            e,
            vec![
                Effect::Button(button::STOP, 0),
                Effect::Button(button::REGROUP, 0),
                Effect::Button(button::SIT, 0),
                Effect::Appearance(EA_STANDING)
            ]
        );
    }

    #[test]
    fn pet_names_follow_the_naming_column() {
        let mut rng = Scripted::default();
        let owner = b"Soandso";
        assert_eq!(
            pet_name(0, owner, owner, true, b"db", &mut rng),
            b"Soandso`s_pet"
        );
        assert_eq!(
            pet_name(1, owner, owner, true, b"db", &mut rng),
            b"Soandso`s_familiar"
        );
        assert_eq!(
            pet_name(2, owner, owner, true, b"db", &mut rng),
            b"Soandso`s_Warder"
        );
        assert_eq!(pet_name(4, owner, owner, true, b"db", &mut rng), b"db");
        assert_eq!(
            pet_name(5, owner, owner, true, b"db", &mut rng),
            b"Soandso`s_ward"
        );
        // 3 and 5 for a non-client fall back to `s pet
        assert_eq!(
            pet_name(3, owner, owner, false, b"db", &mut rng),
            b"Soandso`s_pet"
        );
        assert_eq!(
            pet_name(9, owner, owner, true, b"db", &mut rng),
            b"Soandso`s_pet"
        );
        // long names are cut like the C++ char arrays: 25 / 19 / 21 / 24 characters
        let long = b"Abcdefghijklmnopqrstuvwxyzabcdef";
        assert_eq!(pet_name(0, long, long, true, b"", &mut rng).len(), 25 + 6);
        assert_eq!(pet_name(1, long, long, true, b"", &mut rng).len(), 19 + 11);
        assert_eq!(pet_name(2, long, long, true, b"", &mut rng).len(), 21 + 9);
        assert_eq!(pet_name(5, long, long, true, b"", &mut rng).len(), 24 + 7);
        // an NPC owner: `s pet takes its clean name (GetCleanName), the familiar its whole name (GetName); naming 5
        // is for client owners only
        let (raw, clean) = (b"a_wolf001".as_slice(), b"a wolf".as_slice());
        assert_eq!(
            pet_name(0, raw, clean, false, b"", &mut rng),
            b"a wolf`s_pet"
        );
        assert_eq!(
            pet_name(1, raw, clean, false, b"", &mut rng),
            b"a_wolf001`s_familiar"
        );
        assert_eq!(
            pet_name(5, raw, clean, false, b"", &mut rng),
            b"a wolf`s_pet"
        );
    }

    #[test]
    fn random_pet_names_use_the_syllable_tables() {
        // G + (no part 2) + (no part 3) -> forced "tik"... the all-empty case ends in "tik"
        let mut rng = Scripted::default();
        rng.values.extend([0.0, 0.0, 0.0, 0.0]);
        assert_eq!(rand_pet_name(&mut rng), "Gtik");
        // J + ab + an + er
        let mut rng = Scripted::default();
        rng.values.extend([1.0, 1.0, 1.0, 0.0]);
        assert_eq!(rand_pet_name(&mut rng), "Jabaner");
        // "ektik" is redrawn: Z + ob + ek + tik -> the redraw (0..=2) picks "er"
        let mut rng = Scripted::default();
        rng.values.extend([6.0, 7.0, 3.0, 3.0, 0.0]);
        assert_eq!(rand_pet_name(&mut rng), "Zobeker");
        // "Laser" is redrawn too: L + as + (none) + er -> redraw (1..=2)
        let mut rng = Scripted::default();
        rng.values.extend([3.0, 3.0, 0.0, 0.0, 1.0]);
        assert_eq!(rand_pet_name(&mut rng), "Lasab");
    }

    /// `Mob::MakePoweredPet` (pets.cpp:119) scales `-1` rows for a client owner only. Before, an NPC owner's
    /// pet was scaled too.
    /// PET_FEIGN (client_packet.cpp:11705) reads `has_aggro_immunity` off the client and then clears the pet's
    /// AggroImmunity when the client has none. Before, the pet kept the one it had.
    #[test]
    fn a_pets_feign_clears_its_own_aggro_immunity_like_upstream() {
        let (mut s, owner, _other, pet) = fixture();
        let imm = crate::special_attacks::spec::AGGRO_IMMUNITY;
        s.entity.npcs.get_mut(&pet).unwrap().ai.special[imm] = 1;
        s.run_pet_effects(owner, pet, vec![Effect::FeignAggroImmunity]);
        assert_eq!(s.entity.npcs[&pet].ai.special[imm], 0);
        let mut st = PetState::new(owner, b"Owner".to_vec(), pet_type::NORMAL, 5, 0);
        let cx = CmdCtx {
            feared: false,
            aa: &|_| true,
            feign_chance: 100,
            feign_roll: 0,
        };
        assert!(
            st.command(cmd::FEIGN, &cx)
                .iter()
                .any(|e| matches!(e, Effect::FeignAggroImmunity))
        );
    }

    #[test]
    fn an_npc_owners_pet_is_not_stat_scaled() {
        assert!(pet_stats_scale(true, -1));
        assert!(!pet_stats_scale(false, -1));
        assert!(!pet_stats_scale(true, 0));
    }

    #[test]
    fn stat_scaling_follows_pet_power() {
        // no power: nothing changes
        assert_eq!(
            scale_pet_stats(0, 10.0, 1000, 100, 10, 10, 20, 5.0),
            (1000, 100, 10, 10, 20, 5.0)
        );
        // power 50: x1.5 hp / ac, +3 levels, damage x1.25, size x1.25
        let (hp, ac, level, min, max, size) = scale_pet_stats(50, 10.0, 1000, 100, 10, 10, 20, 4.0);
        assert_eq!((hp, ac, level, min, max), (1500, 150, 13, 12, 25));
        assert_eq!(size, 5.0);
        // the level gain is capped by Pets:PetPowerLevelCap, the size at 3x
        let (_, _, level, _, _, size) = scale_pet_stats(1000, 10.0, 100, 10, 10, 1, 1, 2.0);
        assert_eq!(level, 20);
        assert_eq!(size, 6.0);
    }

    fn fixture() -> (Server, u16, u16, u16) {
        fixture_on(crate::itest::dead_db())
    }

    fn fixture_on(db: crate::db::Db) -> (Server, u16, u16, u16) {
        use crate::client::Client;
        use crate::itest::server;
        let (mut s, _) = server(0, db, vec![]);
        let owner = s
            .entity
            .add_client(Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules));
        let other = s
            .entity
            .add_client(Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules));
        let mut pet = Npc::new(Arc::new(Default::default()), 0, [0.0; 4], None);
        // (a pet with no hit points is dead to `IsAttackAllowed`)
        pet.current_hp = 100;
        pet.max_hp = 100;
        pet.pet = Some(PetState::new(
            owner,
            b"Owner".to_vec(),
            pet_type::NORMAL,
            5,
            0,
        ));
        let pet = s.add_npc(pet);
        (s, owner, other, pet)
    }

    /// A suspended minion whose rows could not be read is not "no minion": the read is an error, the
    /// client remembers it, and its saves leave those rows as they are.
    #[tokio::test]
    async fn a_suspended_minion_that_could_not_be_read_is_remembered() {
        let (mut s, owner, _other, _pet) = fixture();
        s.cl(owner).unwrap().character_id = 9;
        let fails = crate::db::query_fails();
        assert!(load_pet_row(&s.db, 9, 1).await.is_err());
        assert!(crate::db::query_fails() > fails, "the failure is counted");
        assert!(load_pet_row(&s.db, 9, 0).await.is_err());
        s.load_suspended_minion(owner, None).await;
        let c = s.cl(owner).unwrap();
        assert!(c.suspended_pet_unread && c.suspended_pet.is_none());
    }

    /// The rows the zone entry reads bring are taken as they are (no query on the zone thread): a failed
    /// read is remembered, and a minion without SE_ZoneSuspendMinion on its owner is dropped.
    #[tokio::test]
    async fn the_suspended_minion_of_the_zone_entry_reads_is_used_without_a_query() {
        let (mut s, owner, _other, _pet) = fixture();
        s.cl(owner).unwrap().character_id = 9;
        let fails = crate::db::query_fails();
        s.load_suspended_minion(owner, Some(Err(()))).await;
        let c = s.cl(owner).unwrap();
        assert!(c.suspended_pet_unread && c.suspended_pet.is_none());
        let minion = SavedPet {
            name: "Jonartik".into(),
            spell_id: 5,
            ..Default::default()
        };
        s.load_suspended_minion(owner, Some(Ok(Some(minion)))).await;
        let c = s.cl(owner).unwrap();
        assert!(!c.suspended_pet_unread && c.suspended_pet.is_none());
        // (the fixture's database is dead: a query would have failed and been counted)
        assert_eq!(crate::db::query_fails(), fails);
    }

    /// SE_AddPetCommand (base nonzero, limit = the command) and SE_FeignedMinion (base = the chance)
    /// ranks of a client's AAs give `aabonuses.PetCommands` / `FeignedMinionChance`.
    #[test]
    fn pet_aa_ranks_enable_commands_and_the_feign_chance() {
        use crate::aa::AaData;
        use eq_db_repos::tables::{
            aa_ability::AaAbility, aa_rank_effects::AaRankEffects, aa_ranks::AaRanks,
        };
        let (mut s, owner, _other, _pet) = fixture();
        s.zone = Some(crate::zone::Zone::new(
            &s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0,
        ));
        let ab = |id: u32, first: i32| AaAbility {
            id,
            first_rank_id: first,
            ..Default::default()
        };
        let rk = |id: u32| AaRanks {
            id,
            cost: 1,
            next_id: -1,
            ..Default::default()
        };
        let ef = |rank_id: u32, effect_id: i32, base1: i32, base2: i32| AaRankEffects {
            rank_id,
            slot: 1,
            effect_id,
            base1,
            base2,
        };
        s.zone.as_mut().unwrap().aa = Arc::new(AaData::from_rows(
            vec![ab(10, 100), ab(20, 200), ab(30, 300)],
            vec![rk(100), rk(200), rk(300)],
            vec![
                ef(100, 267, 1, cmd::HOLD as i32),
                ef(200, 281, 60, 0),
                ef(300, 267, 0, cmd::GHOLD as i32),
            ],
            vec![],
        ));
        assert_eq!(s.aa_pet_bonuses(owner), (vec![], 0));
        let c = s.entity.clients.get_mut(&owner).unwrap();
        for aa in [10, 20, 30] {
            c.aa.ranks.insert(aa, (1, 0));
        }
        let (mut cmds, chance) = s.aa_pet_bonuses(owner);
        cmds.sort();
        // base 0 on the ghold row adds nothing; Feigned Minion adds Feign
        assert_eq!((cmds, chance), (vec![cmd::HOLD, cmd::FEIGN], 60));
    }

    /// SE_PC_Pet_Rampage on the pet's buffs: chance summed, damage modifier the highest; SE_PetFlurry
    /// on the owner's buffs; a pet of a client is the bonus owner, a pet-less NPC is not.
    #[test]
    fn pet_rampage_and_flurry_bonuses_come_from_buffs() {
        use crate::buffs::Buff;
        use crate::spell_data::SpellData;
        use eq_db_repos::tables::{character_buffs::CharacterBuffs, spells_new::SpellsNew};
        let (mut s, owner, other, pet) = fixture();
        s.zone = Some(crate::zone::Zone::new(
            &s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0,
        ));
        let put = |s: &mut Server, mob: u16, spell: u16, effect: i32, base: i32, limit: i32| {
            let mut d = SpellData::from_row(SpellsNew::default(), spell);
            d.formula.effect_id = [254; 12];
            d.formula.effect_id[0] = effect;
            d.formula.base_value[0] = base;
            d.limit_value[0] = limit;
            d.formula.formula[0] = 100;
            s.spells.insert_for_test(d);
            let b = s.buffs_mut(mob).unwrap();
            let slot = b
                .slots
                .iter()
                .position(Option::is_none)
                .unwrap_or(b.slots.len());
            b.slots.resize_with(slot + 1, || None);
            b.slots[slot] = Some(Buff {
                row: CharacterBuffs {
                    spell_id: spell,
                    caster_level: 30,
                    ticsremaining: 50,
                    ..Default::default()
                },
                caster: 0,
            });
        };
        assert_eq!(s.pet_bonus_owner(pet), Some(owner));
        assert_eq!(s.pet_bonus_owner(other), None);
        assert_eq!(s.pc_pet_rampage(pet), (0, 0));
        put(&mut s, pet, 7001, SE_PC_PET_RAMPAGE, 20, 150);
        put(&mut s, pet, 7002, SE_PC_PET_RAMPAGE, 10, 200);
        assert_eq!(s.pc_pet_rampage(pet), (30, 200));
        assert_eq!(s.pet_flurry_chance(owner), 0);
        put(&mut s, owner, 7003, SE_PET_FLURRY, 25, 0);
        assert_eq!(s.pet_flurry_chance(owner), 25);
        // SPA 465 (the AE rampage chance and damage modifier) and SPA 466 (flurry after a double attack) are the
        // pet's own buff effects
        assert_eq!(s.pc_pet_ae_rampage(pet), (0, 0));
        put(&mut s, pet, 7004, 465, 15, 120);
        assert_eq!(s.pc_pet_ae_rampage(pet), (15, 120));
        assert_eq!(s.pc_pet_rampage(pet), (30, 200));
        put(&mut s, pet, 7005, 466, 40, 0);
        assert_eq!(s.pc_pet_flurry_chance(pet), 40);
    }

    /// `Mob::DoOffHandAttackRounds` (attack.cpp:6956): after an off hand double attack a client's pet may flurry by SPA 466, on
    /// its AI tick as well as in a flurry or rampage. Before, the tick's off hand never did.
    #[tokio::test]
    async fn a_pets_off_hand_double_attack_on_its_tick_may_flurry() {
        use crate::client::{ClientState, ConnState};
        use crate::spell_data::SpellData;
        let (mut s, owner, _other, pet) = fixture();
        let mut z = crate::zone::Zone::new(&s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0);
        z.can_combat = true;
        z.spawns.random = Box::new(crate::random::Scripted::new(&[]));
        s.zone = Some(z);
        let c = s.entity.clients.get_mut(&owner).unwrap();
        c.client_state = ClientState::Connected;
        c.conn_state = ConnState::ClientConnectFinished;
        let mut d = SpellData::from_row(Default::default(), 7005);
        d.formula.effect_id = [254; 12];
        d.formula.effect_id[0] = 466;
        d.formula.base_value[0] = 100;
        d.formula.formula[0] = 100;
        s.spells.insert_for_test(d);
        let buff = crate::buffs::Buff {
            row: eq_db_repos::tables::character_buffs::CharacterBuffs {
                spell_id: 7005,
                ticsremaining: 50,
                ..Default::default()
            },
            caster: 0,
        };
        s.buffs_mut(pet).unwrap().slots = vec![Some(buff)];
        let t = crate::npc_types::NpcType {
            max_hp: 100_000,
            current_hp: 100_000,
            ..Default::default()
        };
        let mob = s.add_npc(Npc::new(Arc::new(t), 0, [3.0, 0.0, 0.0, 0.0], None));
        let n = s.entity.npcs.get_mut(&pet).unwrap();
        (n.level, n.class_) = (50, 1);
        n.equipment[14] = Some(crate::item_instance::test_item(1, |d| d.Damage = 1));
        n.combat.target = Some(mob);
        // (not a new target, which would time the swings anew)
        n.combat.timers.timed_for = Some(mob);
        // the main hand is not up: only the off hand swings
        n.combat.timers.primary.start(60_000);
        n.combat.timers.secondary.start(1);
        n.combat.timers.secondary.trigger();
        s.npc_melee_tick(pet).await;
        let flurried = s.entity.clients[&owner].outbox.iter().any(|(o, p)| {
            *o == OP_FormattedMessage && p.len() > 12 && p[4..8] == 1045u32.to_le_bytes()
        });
        assert!(flurried);
    }

    /// `Mob::AI_Process` (mob_ai.cpp:1218-1305) rolls a pet's SPA 464, then its Rampage, then SPA 465, then area rampage.
    /// Before, SPA 465 was rolled before Rampage.
    #[tokio::test]
    async fn a_pet_rolls_its_rampage_before_the_spa_465_one() {
        use crate::spell_data::SpellData;
        let (mut s, owner, _other, pet) = fixture();
        let c = s.entity.clients.get_mut(&owner).unwrap();
        c.client_state = crate::client::ClientState::Connected;
        c.conn_state = crate::client::ConnState::ClientConnectFinished;
        let mut z = crate::zone::Zone::new(&s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0);
        // the first roll passes Rampage's 80 and not the buff's 30; the second passes neither
        z.spawns.random = Box::new(crate::random::Scripted::new(&[50.0, 99.0]));
        s.zone = Some(z);
        let mut d = SpellData::from_row(Default::default(), 7004);
        d.formula.effect_id = [254; 12];
        d.formula.effect_id[0] = 465;
        d.formula.base_value[0] = 30;
        d.formula.formula[0] = 100;
        s.spells.insert_for_test(d);
        let buff = crate::buffs::Buff {
            row: eq_db_repos::tables::character_buffs::CharacterBuffs {
                spell_id: 7004,
                ticsremaining: 50,
                ..Default::default()
            },
            caster: 0,
        };
        s.buffs_mut(pet).unwrap().slots = vec![Some(buff)];
        let n = s.entity.npcs.get_mut(&pet).unwrap();
        std::sync::Arc::make_mut(&mut n.npc_type).special_abilities = "3,1,80".into();
        s.npc_special_round(pet, pet).await;
        let rampaged = s.entity.clients[&owner].outbox.iter().any(|(o, p)| {
            *o == OP_FormattedMessage && p.len() > 12 && p[4..8] == 1044u32.to_le_bytes()
        });
        assert!(rampaged);
    }

    /// The flurry after a pet's off hand double attack is `Mob::Flurry`, which hits `GetTarget()` (mob_ai.cpp:1985) and not
    /// the mob a rampage is swinging at. Before, it hit the latter.
    #[tokio::test]
    async fn a_pets_off_hand_flurry_hits_its_own_target() {
        use crate::client::{ClientState, ConnState};
        use crate::spell_data::SpellData;
        let (mut s, owner, _other, pet) = fixture();
        let mut z = crate::zone::Zone::new(&s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0);
        z.can_combat = true;
        z.spawns.random = Box::new(crate::random::Scripted::new(&[]));
        s.zone = Some(z);
        let c = s.entity.clients.get_mut(&owner).unwrap();
        c.client_state = ClientState::Connected;
        c.conn_state = ConnState::ClientConnectFinished;
        let mut d = SpellData::from_row(Default::default(), 7005);
        d.formula.effect_id = [254; 12];
        d.formula.effect_id[0] = 466;
        d.formula.base_value[0] = 100;
        d.formula.formula[0] = 100;
        s.spells.insert_for_test(d);
        let buff = crate::buffs::Buff {
            row: eq_db_repos::tables::character_buffs::CharacterBuffs {
                spell_id: 7005,
                ticsremaining: 50,
                ..Default::default()
            },
            caster: 0,
        };
        s.buffs_mut(pet).unwrap().slots = vec![Some(buff)];
        let mut mob = |name: &str, pos| {
            let t = crate::npc_types::NpcType {
                name: name.into(),
                max_hp: 100_000,
                current_hp: 100_000,
                ..Default::default()
            };
            s.add_npc(Npc::new(Arc::new(t), 0, pos, None))
        };
        let tank = mob("Tank", [3.0, 0.0, 0.0, 0.0]);
        let near = mob("Near", [0.0, 3.0, 0.0, 0.0]);
        let n = s.entity.npcs.get_mut(&pet).unwrap();
        (n.level, n.class_) = (50, 1);
        n.equipment[14] = Some(crate::item_instance::test_item(1, |d| d.Damage = 1));
        n.combat.target = Some(tank);
        s.npc_attack_rounds(pet, near, Default::default(), false)
            .await;
        // the flurry's line names who it swings at
        let named = |s: &Server, id: u16| {
            let name = s.clean_name(id);
            s.entity.clients[&owner].outbox.iter().any(|(o, p)| {
                *o == OP_FormattedMessage
                    && p.len() > 12
                    && p[4..8] == 1045u32.to_le_bytes()
                    && p.windows(name.len()).any(|w| w == name)
            })
        };
        assert!(named(&s, tank) && !named(&s, near));
    }

    /// Client::SuspendMinion / GetPetState: the pet's mana goes with it (`m_suspendedminion.Mana`).
    /// Before, it was saved as 0, and a suspended or zoned pet came back with whatever it spawned with.
    #[tokio::test]
    async fn a_suspended_pet_keeps_its_mana() {
        let (mut s, owner, _other, pet) = fixture();
        let n = s.entity.npcs.get_mut(&pet).unwrap();
        (n.mana, n.max_mana) = (9, 20);
        n.pet.as_mut().unwrap().spell_id = 5;
        s.suspend_minion(owner, 1).await;
        let saved = s.entity.clients[&owner].suspended_pet.clone().unwrap();
        assert_eq!(saved.mana, 9);
    }

    /// A target-lock pet with nothing to lock on unsummons itself: it casts SPELL_UNSUMMON_SELF and dies
    /// (`Kill()`) when the spell did not kill it. Before, it was removed with no death.
    #[tokio::test]
    async fn an_unsummoned_target_lock_pet_dies() {
        let (mut s, _owner, _other, pet) = fixture();
        s.entity.npcs.get_mut(&pet).unwrap().max_hp = 50;
        s.entity.npcs.get_mut(&pet).unwrap().current_hp = 50;
        s.unsummon_self(pet).await;
        assert!(s.entity.npcs.get(&pet).is_none_or(|n| n.current_hp <= 0));
    }

    /// MakePoweredPet: SE_PetMaxHP of a worn item (`itembonuses.PetMaxHP`) raises the pet's HP like the
    /// AA and the buff do. Before, the item bonus was not counted.
    #[test]
    fn a_worn_pet_max_hp_effect_counts() {
        let (mut s, owner, _other, _pet) = fixture();
        let fx = |id, value| crate::spell_bonuses::Fx {
            id,
            value,
            limit: 0,
            base: value,
            max: 0,
            spell: 0,
            slot: -1,
            additive: false,
        };
        s.entity.clients.get_mut(&owner).unwrap().vitals.worn_all =
            vec![fx(SE_PET_MAX_HP, 10), fx(0, 50), fx(SE_PET_MAX_HP, 5)];
        assert_eq!(s.item_pet_max_hp(owner), 15);
    }

    /// SE_SuspendPet with a pet: only a summoned pet, only one at a time, only at peace; the pet
    /// leaves and its state waits in the client.
    #[tokio::test]
    async fn suspending_a_minion_keeps_its_state_and_has_rules() {
        let (mut s, owner, _other, pet) = fixture();
        s.entity.npcs.get_mut(&pet).unwrap().current_hp = 7;
        // not a summoned pet (no spell)
        s.entity
            .npcs
            .get_mut(&pet)
            .unwrap()
            .pet
            .as_mut()
            .unwrap()
            .spell_id = 0;
        s.suspend_minion(owner, 0).await;
        assert!(s.entity.clients[&owner].suspended_pet.is_none());
        s.entity
            .npcs
            .get_mut(&pet)
            .unwrap()
            .pet
            .as_mut()
            .unwrap()
            .spell_id = 5;
        // engaged: refused
        s.entity
            .npcs
            .get_mut(&pet)
            .unwrap()
            .combat
            .hate
            .add(owner, 1, 1);
        s.suspend_minion(owner, 0).await;
        assert!(s.entity.clients[&owner].suspended_pet.is_none());
        s.entity.npcs.get_mut(&pet).unwrap().combat.hate = Default::default();
        s.suspend_minion(owner, 1).await;
        let saved = s.entity.clients[&owner].suspended_pet.clone().unwrap();
        assert_eq!((saved.spell_id, saved.hp), (5, 7));
        let n = &s.entity.npcs[&pet];
        assert!(n.p_depop && n.pet.is_none());
        assert!(s.pet_of(owner).is_none());
    }

    /// `NPC::Process` ends its 6 s tic in `SendHPUpdate`, which says nothing when the whole percentage is the one sent last: whoever
    /// targets a full health NPC hears of its health once, not at every tic. Before, at every tic.
    #[test]
    fn the_tic_sends_the_npcs_health_only_when_the_percentage_changed() {
        use crate::client::{ClientState, ConnState};
        crate::timer::set_for_test(0);
        let (mut s, owner, other, pet) = fixture();
        {
            let c = s.entity.clients.get_mut(&owner).unwrap();
            c.client_state = ClientState::Connected;
            c.conn_state = ConnState::ClientConnectFinished;
            c.combat.target = Some(pet);
        }
        {
            let n = s.entity.npcs.get_mut(&pet).unwrap();
            n.max_hp = 100;
            n.current_hp = 100;
            n.combat.target = Some(other);
        }
        let health = |s: &Server| {
            s.entity.clients[&owner]
                .outbox
                .iter()
                .filter(|(op, _)| *op == eq_rof2::ops::OP_MobHealth)
                .count()
        };
        for tic in 1..=3u32 {
            crate::timer::set_for_test(6001 * tic);
            s.npc_regen_tick();
        }
        // the owner targets its pet, so it hears of it twice, as in the C++ (QueueClientsByTarget, then the pet block of
        // `SendHPUpdate`, mob.cpp:1573 and :1603)
        assert_eq!(health(&s), 2, "three tics, one update");
        s.entity.npcs.get_mut(&pet).unwrap().current_hp = 50;
        crate::timer::set_for_test(6001 * 4);
        s.npc_regen_tick();
        assert_eq!(health(&s), 4, "the percentage changed");
    }

    /// The owner hears of its pet's new target (OP_PetHoTT, once per change); a hurt pet heals on
    /// the 6 s tick: level / 5 out of combat, nothing extra while it fights.
    #[test]
    fn a_pet_tells_its_owner_its_target_and_regenerates() {
        use crate::client::{ClientState, ConnState};
        crate::timer::set_for_test(0);
        let (mut s, owner, other, pet) = fixture();
        {
            let c = s.entity.clients.get_mut(&owner).unwrap();
            c.client_state = ClientState::Connected;
            c.conn_state = ConnState::ClientConnectFinished;
        }
        {
            let n = s.entity.npcs.get_mut(&pet).unwrap();
            n.mob.level = 25;
            n.max_hp = 100;
            n.current_hp = 50;
            n.combat.target = Some(other);
        }
        let hott = |s: &Server| {
            s.entity.clients[&owner]
                .outbox
                .iter()
                .filter(|(op, _)| *op == OP_PetHoTT)
                .count()
        };
        s.pets_tick();
        s.pets_tick();
        assert_eq!(hott(&s), 1);
        s.entity.npcs.get_mut(&pet).unwrap().combat.target = None;
        s.pets_tick();
        assert_eq!(hott(&s), 2);
        crate::timer::set_for_test(6001);
        s.npc_regen_tick();
        assert_eq!(s.entity.npcs[&pet].current_hp, 55);
        // engaged: no out-of-combat bonus
        s.entity
            .npcs
            .get_mut(&pet)
            .unwrap()
            .combat
            .hate
            .add(other, 1, 1);
        crate::timer::set_for_test(12002);
        s.npc_regen_tick();
        assert_eq!(s.entity.npcs[&pet].current_hp, 55);
    }

    /// NPC::Process's assist timer (npc.cpp:773-778): a stopped pet with a foe on its hate list and no target takes
    /// the foe as its target again within 3 s, and the owner is told (OP_PetHoTT), though the pet does not fight.
    #[test]
    fn a_stopped_pet_takes_its_foe_as_target_again_on_the_assist_timer() {
        use crate::client::{ClientState, ConnState};
        crate::timer::set_for_test(0);
        let (mut s, owner, other, pet) = fixture();
        {
            let c = s.entity.clients.get_mut(&owner).unwrap();
            c.client_state = ClientState::Connected;
            c.conn_state = ConnState::ClientConnectFinished;
        }
        {
            let n = s.entity.npcs.get_mut(&pet).unwrap();
            n.combat.hate.add(other, 10, 0);
            n.pet.as_mut().unwrap().stop = true;
        }
        let hott = |s: &Server| {
            s.entity.clients[&owner]
                .outbox
                .iter()
                .filter(|(op, b)| *op == OP_PetHoTT && b[..2] == other.to_le_bytes())
                .count()
        };
        s.pets_tick();
        assert_eq!(s.entity.npcs[&pet].combat.target, None);
        crate::timer::set_for_test(3001);
        s.pets_tick();
        assert_eq!(s.entity.npcs[&pet].combat.target, Some(other));
        assert_eq!(hott(&s), 1);
    }

    /// An NPC caster's pet: the pet and its owner share their foes (each joins the other's top hate),
    /// it fights as a plain NPC (IsPetOwnerClient false), and it depops when its owner dies. Before,
    /// an NPC caster summoned no pet.
    #[test]
    fn an_npc_owned_pet_shares_hate_and_leaves_with_its_owner() {
        let (mut s, _owner, other, _pet) = fixture();
        let mut owner = Npc::new(Arc::new(Default::default()), 0, [0.0; 4], None);
        owner.current_hp = 100;
        let owner = s.add_npc(owner);
        let mut pet = Npc::new(Arc::new(Default::default()), 0, [0.0; 4], None);
        pet.current_hp = 100;
        pet.pet = Some(PetState {
            owner_npc: true,
            ..PetState::new(owner, vec![], pet_type::NORMAL, 5, 0)
        });
        let pet = s.add_npc(pet);
        s.entity
            .npcs
            .get_mut(&owner)
            .unwrap()
            .combat
            .hate
            .add(other, 10, 0);
        s.pets_tick();
        assert!(s.entity.npcs[&pet].combat.hate.contains(other));
        assert!(!s.entity.npcs[&pet].p_depop);
        let m = crate::combat::npc_mob(&s.entity.npcs[&pet], &s.combat_data, &s.rules);
        assert!(m.is_pet && !m.pet_owner_client);
        s.entity.npcs.get_mut(&owner).unwrap().current_hp = 0;
        s.pets_tick();
        assert!(s.entity.npcs[&pet].p_depop);
    }

    /// `Mob::SetPet` of an NPC that was no pet: it is a PetType::None pet, and when its owner goes it is no pet
    /// any more but stays (Mob::SetOwnerID(0) depops only a real pet).
    #[test]
    fn a_scripted_pet_stays_when_its_owner_goes() {
        let (mut s, _client, owner) = crate::spell_effects::tests::zone_fixture();
        let n = Npc::new(Arc::new(Default::default()), 0, [0.0; 4], None);
        let pet = s.add_npc(n);
        s.quest_mob_set(owner, "SetPet", [f64::from(pet), 0.0, 0.0, 0.0]);
        assert_eq!(
            s.entity.npcs[&pet].pet.as_ref().map(|p| p.pet_type),
            Some(pet_type::NONE)
        );
        s.entity.npcs.get_mut(&owner).unwrap().current_hp = 0;
        s.pets_tick();
        let n = &s.entity.npcs[&pet];
        assert!(!n.p_depop, "it stays");
        assert!(n.pet.is_none(), "and is nobody's pet");
    }

    /// `EntityList::AddTempPetsToHateList`: a swarm pet hates whoever its NPC owner hates, unless immune to
    /// that kind of aggro.
    #[test]
    fn an_npcs_swarm_pets_hate_its_haters() {
        let (mut s, client, owner) = crate::spell_effects::tests::zone_fixture();
        let mut add = |immune_to_clients: bool| {
            let mut n = Npc::new(Arc::new(Default::default()), 0, [0.0; 4], None);
            n.swarm = Some(crate::pet_kinds::SwarmInfo {
                owner_bonus: Default::default(),
                owner,
                duration: crate::timer::Timer::new(60_000),
                target: 0,
            });
            n.ai.special[49] = i32::from(immune_to_clients);
            s.add_npc(n)
        };
        let (pet, immune) = (add(false), add(true));
        s.entity
            .npcs
            .get_mut(&owner)
            .unwrap()
            .combat
            .hate
            .add(client, 100, 0);
        s.npc_swarm_pets_share_hate();
        assert!(s.entity.npcs[&pet].combat.hate.contains(client));
        assert!(!s.entity.npcs[&immune].combat.hate.contains(client));
    }

    /// NPC::TryDepopTargetLockedPets: a pet of type 5 and a swarm pet that was locked to a target leave
    /// when that target is gone; a normal pet only loses the lock. Before, all three stayed.
    #[test]
    fn a_pet_locked_to_a_target_leaves_with_it() {
        let (mut s, owner, _other, _pet) = fixture();
        let foe = s.add_npc(Npc::new(Arc::new(Default::default()), 0, [0.0; 4], None));
        let mut add = |ty: u8, swarm: bool| {
            let mut n = Npc::new(Arc::new(Default::default()), 0, [0.0; 4], None);
            if swarm {
                n.swarm = Some(crate::pet_kinds::SwarmInfo {
                    owner_bonus: Default::default(),
                    owner,
                    duration: crate::timer::Timer::new(60_000),
                    target: foe,
                });
                n.swarm_target_lock = foe;
                n.combat.target = Some(foe);
            } else {
                let mut p = PetState::new(owner, vec![], ty, 5, 0);
                p.target_lock = foe;
                n.pet = Some(p);
            }
            s.add_npc(n)
        };
        let (locked, normal, swarm) = (
            add(pet_type::TARGET_LOCK, false),
            add(pet_type::NORMAL, false),
            add(0, true),
        );
        s.clear_combat_target(foe);
        assert!(s.entity.npcs[&locked].p_depop, "the pet of type 5");
        assert!(s.entity.npcs[&swarm].p_depop, "the locked swarm pet");
        let n = &s.entity.npcs[&normal];
        assert!(!n.p_depop);
        assert_eq!(n.pet.as_ref().unwrap().target_lock, 0);
    }

    /// `TryDepopTargetLockedPets` needs the pet's lock id (npc.cpp:537): a swarm pet that was only sent after a target
    /// (`SetSwarmTarget`) stays when that target goes; one that is locked leaves with its locked target, whatever its swarm target says now.
    #[test]
    fn only_a_locked_swarm_pet_leaves_with_its_target() {
        let (mut s, owner, _other, _pet) = fixture();
        let foe = s.add_npc(Npc::new(Arc::new(Default::default()), 0, [0.0; 4], None));
        let other = s.add_npc(Npc::new(Arc::new(Default::default()), 0, [0.0; 4], None));
        let mut add = |lock: u16, target: u16| {
            let mut n = Npc::new(Arc::new(Default::default()), 0, [0.0; 4], None);
            n.swarm = Some(crate::pet_kinds::SwarmInfo {
                owner_bonus: Default::default(),
                owner,
                duration: crate::timer::Timer::new(60_000),
                target,
            });
            n.swarm_target_lock = lock;
            // (both have `foe` as their target)
            n.combat.target = Some(foe);
            s.add_npc(n)
        };
        let (unlocked, retargeted) = (add(0, foe), add(foe, other));
        s.clear_combat_target(foe);
        assert!(!s.entity.npcs[&unlocked].p_depop, "no lock, no depop");
        assert!(
            s.entity.npcs[&retargeted].p_depop,
            "locked to the one that went"
        );
    }

    /// `NPC::Process`: the per second regen (`hp_regen_per_second`) heals without a health update (`SetHP` sends nothing); the
    /// targeting client hears of the health at the 6 s tic's `SendHPUpdate`, hurt or not.
    #[test]
    fn the_per_second_regen_sends_no_health_update_and_the_tic_does() {
        use crate::client::{ClientState, ConnState};
        crate::timer::set_for_test(0);
        let (mut s, owner, _other, pet) = fixture();
        {
            let c = s.entity.clients.get_mut(&owner).unwrap();
            c.client_state = ClientState::Connected;
            c.conn_state = ConnState::ClientConnectFinished;
            c.combat.target = Some(pet);
            c.outbox.clear();
        }
        {
            let n = s.entity.npcs.get_mut(&pet).unwrap();
            n.max_hp = 100;
            n.current_hp = 50;
            std::sync::Arc::make_mut(&mut n.npc_type)
                .combat
                .hp_regen_per_second = 4;
        }
        let health = |s: &Server| {
            s.entity.clients[&owner]
                .outbox
                .iter()
                .filter(|(op, _)| *op == eq_rof2::ops::OP_MobHealth)
                .count()
        };
        crate::timer::set_for_test(1001);
        s.npc_regen_tick();
        assert_eq!(
            s.entity.npcs[&pet].current_hp, 54,
            "the per second regen healed"
        );
        assert_eq!(health(&s), 0, "and told nobody");
        crate::timer::set_for_test(6001);
        s.npc_regen_tick();
        assert_eq!(
            health(&s),
            2,
            "the tic's SendHPUpdate: the targeter and the owner"
        );
        // at full health the tic still sends it
        s.entity.npcs.get_mut(&pet).unwrap().current_hp = 100;
        crate::timer::set_for_test(12002);
        s.npc_regen_tick();
        assert_eq!(health(&s), 4);
    }

    #[tokio::test]
    async fn a_removed_pet_is_scrubbed_from_hate_targets_and_reused_ids() {
        let (mut s, _owner, other, pet) = fixture();
        let foe = s.add_npc(Npc::new(Arc::new(Default::default()), 0, [0.0; 4], None));
        let mut pet2 = Npc::new(Arc::new(Default::default()), 0, [0.0; 4], None);
        pet2.pet = Some(PetState::new(other, vec![], pet_type::NORMAL, 5, 0));
        pet2.combat.target = Some(pet);
        let pet2 = s.add_npc(pet2);
        s.entity
            .npcs
            .get_mut(&foe)
            .unwrap()
            .combat
            .hate
            .add(pet, 5, 1);
        s.entity.npcs.get_mut(&foe).unwrap().combat.target = Some(pet);
        s.entity.clients.get_mut(&other).unwrap().combat.target = Some(pet);
        s.entity
            .npcs
            .get_mut(&pet2)
            .unwrap()
            .pet
            .as_mut()
            .unwrap()
            .target_lock = pet;
        s.npc_death(pet, foe, &Default::default(), None, None).await;
        assert!(!s.entity.npcs.contains_key(&pet));
        assert!(!s.entity.npcs[&foe].combat.hate.contains(pet));
        assert_eq!(s.entity.npcs[&foe].combat.target, None);
        assert_eq!(s.entity.npcs[&pet2].combat.target, None);
        assert_eq!(s.entity.npcs[&pet2].pet.as_ref().unwrap().target_lock, 0);
        assert_eq!(s.entity.clients[&other].combat.target, None);
        // the id is released once, and its next user starts clean
        assert_eq!(s.entity.free_ids.iter().filter(|&&i| i == pet).count(), 1);
        // the pool is first-in first-out: put the freed id at the front so the next spawn reuses it
        s.entity.free_ids.retain(|&i| i != pet);
        s.entity.free_ids.push_front(pet);
        let reuse = s.add_npc(Npc::new(Arc::new(Default::default()), 0, [0.0; 4], None));
        assert_eq!(reuse, pet);
        assert!(!s.entity.npcs[&foe].combat.hate.contains(reuse));
        assert_ne!(s.entity.npcs[&foe].combat.target, Some(reuse));
        assert_ne!(s.entity.clients[&other].combat.target, Some(reuse));
    }

    /// Found by the eq-bot soak: a pet dismissed (/pet get lost) while it had a target kept its
    /// body, because the process loop took the "has a target" branch before it looked at p_depop.
    #[tokio::test]
    async fn a_depopped_pet_with_a_target_is_removed() {
        let (mut s, _owner, other, pet) = fixture();
        s.store.zones = vec![crate::itest::test_zone_row()];
        s.zone = Some(crate::zone::Zone::new(
            &s.store, &s.rules, 2, 0, 0, "qeynos2", 0, 0,
        ));
        {
            let n = s.entity.npcs.get_mut(&pet).unwrap();
            n.combat.target = Some(other);
            n.p_depop = true;
            n.pet = None;
        }
        s.npc_process_all().await;
        assert!(
            !s.entity.npcs.contains_key(&pet),
            "the depopped pet is still in the zone"
        );
    }

    #[test]
    fn a_removed_owner_depops_its_pet_before_the_id_is_reused() {
        let (mut s, owner, other, pet) = fixture();
        s.remove_entity(owner, Some(1));
        assert!(s.pet_of(owner).is_none());
        // a new client that reuses the owner's id does not inherit the pet
        let n = &s.entity.npcs[&pet];
        assert!(n.p_depop && n.pet.is_none());
        s.pets_tick();
        assert!(s.pet_of(other).is_none());
    }
    /// A client's pet is saved as before the owner was generalised: `pet_to_save` is `pet_state_of` plus the
    /// owner-is-a-living-client check, and the pet is not a bot's.
    #[test]
    fn a_clients_pet_saves_as_before() {
        let (mut s, owner, other, pet) = fixture();
        s.entity
            .npcs
            .get_mut(&pet)
            .unwrap()
            .pet
            .as_mut()
            .unwrap()
            .spell_id = 0;
        assert!(
            s.pet_to_save(owner).is_none(),
            "no spell: not a summoned pet"
        );
        let n = s.entity.npcs.get_mut(&pet).unwrap();
        n.pet.as_mut().unwrap().spell_id = 5;
        n.current_hp = 7;
        n.mana = 3;
        n.name = b"Gobbler".to_vec();
        let p = s.pet_to_save(owner).unwrap();
        assert_eq!(
            (p.spell_id, p.hp, p.mana, p.name.as_str()),
            (5, 7, 3, "Gobbler")
        );
        assert_eq!(
            format!("{p:?}"),
            format!("{:?}", s.pet_state_of(owner).unwrap())
        );
        // the pet is the client's own: not an NPC's, not a bot's
        let st = s.entity.npcs[&pet].pet.as_ref().unwrap();
        assert!(!st.owner_npc && !st.owner_bot);
        // another client has none
        assert!(s.pet_to_save(other).is_none());
        // a dead client saves no pet (Client::Save), the pet itself is still there
        s.entity.clients.get_mut(&owner).unwrap().combat.dead = true;
        assert!(s.pet_to_save(owner).is_none());
        assert!(s.pet_state_of(owner).is_some());
        // an entity that is no client has nothing to save through the client path
        assert!(s.pet_to_save(pet).is_none());
    }

    /// A bot owns a pet like any mob: `pet_of` finds it and `pet_state_of` reads its state (`NPC::GetPetState`),
    /// while the client-only `pet_to_save` stays out of it.
    #[tokio::test]
    async fn a_bots_pet_is_found_and_its_state_read() {
        let (mut s, bot, _npc, owner) = crate::bot::spells::casting::tests::world().await;
        assert!(s.pet_of(bot).is_none() && s.pet_state_of(bot).is_none());
        let mut st = PetState::new(bot, b"Warbot".to_vec(), pet_type::NORMAL, 5, 0);
        st.owner_npc = true;
        st.owner_bot = true;
        let mut pet = Npc::new(Arc::new(Default::default()), 0, [0.0; 4], None);
        pet.pet = Some(st);
        pet.current_hp = 9;
        let pet = s.add_npc(pet);
        // (a spawning NPC is given its full pool, NPC::NPC's RestoreMana: this one is set afterwards)
        s.entity.npcs.get_mut(&pet).unwrap().mana = 4;
        assert_eq!(s.pet_of(bot), Some(pet));
        // the bot's owner, a client, has no pet of its own
        assert!(s.pet_of(owner).is_none());
        let p = s.pet_state_of(bot).unwrap();
        assert_eq!((p.spell_id, p.hp, p.mana), (5, 9, 4));
        assert!(s.pet_to_save(bot).is_none());
    }

    /// attack.cpp:3255-3270: what a bot hates its pet hates too, unless the pet is a familiar or the bot has no control
    /// of it (an enchanter's animation pet without the AA).
    #[tokio::test]
    async fn a_bots_pet_hates_what_its_bot_hates_when_it_listens() {
        let (mut s, bot, _npc, _owner) = crate::bot::spells::casting::tests::world().await;
        let mut st = PetState::new(bot, b"Warbot".to_vec(), pet_type::NORMAL, 5, 0);
        st.owner_npc = true;
        st.owner_bot = true;
        let mut pet = Npc::new(Arc::new(Default::default()), 0, [0.0; 4], None);
        pet.pet = Some(st);
        let pet = s.add_npc(pet);
        s.entity
            .npcs
            .get_mut(&bot)
            .unwrap()
            .combat
            .hate
            .add(99, 5, 0);
        s.npc_owned_pets_share_hate();
        assert_eq!(s.entity.npcs[&pet].combat.hate.target(), Some(99));
        // a familiar does not
        s.entity.npcs.get_mut(&pet).unwrap().combat.hate.clear();
        s.entity
            .npcs
            .get_mut(&pet)
            .unwrap()
            .pet
            .as_mut()
            .unwrap()
            .pet_type = pet_type::FAMILIAR;
        s.npc_owned_pets_share_hate();
        assert!(s.entity.npcs[&pet].combat.hate.target().is_none());
        // nor an animation pet of an enchanter
        s.entity
            .npcs
            .get_mut(&pet)
            .unwrap()
            .pet
            .as_mut()
            .unwrap()
            .pet_type = pet_type::ANIMATION;
        s.entity.npcs.get_mut(&bot).unwrap().class_ = 14;
        s.npc_owned_pets_share_hate();
        assert!(s.entity.npcs[&pet].combat.hate.target().is_none());
    }

    /// bot.cpp:2258-3600: what the AI of a bot orders its pet. A pet that listens is told to attack, to stand back, to
    /// guard where the bot pulls from and to follow again; an enchanter's animation pet (no Animation Empathy) is told
    /// nothing of the fight but what `HasPet` alone allows.
    #[tokio::test]
    async fn the_ai_of_a_bot_orders_its_pet() {
        use crate::bot::process::PetAi;
        let (mut s, bot, _npc, _owner) = crate::bot::spells::casting::tests::world().await;
        let mut st = PetState::new(bot, b"Warbot".to_vec(), pet_type::NORMAL, 5, 0);
        st.owner_npc = true;
        st.owner_bot = true;
        let mut pet = Npc::new(Arc::new(Default::default()), 0, [0.0; 4], None);
        pet.pet = Some(st);
        let pet = s.add_npc(pet);
        let bot_pos = s.entity.npcs[&bot].position;
        let hate = |s: &Server| s.entity.npcs[&pet].combat.hate.target();
        let target = |s: &Server| s.entity.npcs[&pet].combat.target;
        let order = |s: &Server| s.entity.npcs[&pet].pet.as_ref().unwrap().order;

        // the pet is sent after what the bot attacks (the pet's hate list is wiped first)
        s.entity
            .npcs
            .get_mut(&pet)
            .unwrap()
            .combat
            .hate
            .add(50, 1, 0);
        s.bot_pet_order(bot, PetAi::Attack(7));
        assert_eq!((hate(&s), target(&s)), (Some(7), Some(7)));
        assert!(!s.entity.npcs[&pet].combat.hate.contains(50));
        // assist adds, target only points
        s.bot_pet_order(bot, PetAi::Assist(8));
        assert!(
            s.entity.npcs[&pet].combat.hate.contains(7)
                && s.entity.npcs[&pet].combat.hate.contains(8)
        );
        assert_eq!(target(&s), Some(8));
        s.bot_pet_order(bot, PetAi::Target(7));
        assert_eq!(target(&s), Some(7));
        // an invalid target leaves the lists
        s.bot_pet_order(bot, PetAi::Drop(7));
        assert!(!s.entity.npcs[&pet].combat.hate.contains(7));
        assert_eq!(target(&s), None);
        // a pull: the pet forgets the fight and guards where the bot stands
        s.bot_pet_order(bot, PetAi::PullGuard);
        assert_eq!(hate(&s), None);
        assert_eq!(order(&s), crate::pets::PetOrder::Guard);
        assert_eq!(s.entity.npcs[&pet].guard_point[..3], bot_pos[..3]);
        // the pull worked: the pet that listens stands back
        s.entity
            .npcs
            .get_mut(&pet)
            .unwrap()
            .combat
            .hate
            .add(9, 1, 0);
        s.bot_pet_order(bot, PetAi::PullHated(9));
        assert_eq!(hate(&s), None);
        // and the flags end: it follows, the guard spot cleared
        s.bot_pet_order(bot, PetAi::FollowClearGuard);
        assert_eq!(order(&s), crate::pets::PetOrder::Follow);
        assert_eq!(s.entity.npcs[&pet].guard_point, [0.0; 4]);

        // an enchanter's animation pet is not controllable: it is not sent, held back or told to guard; it joins a
        // pull that worked
        s.entity.npcs.get_mut(&bot).unwrap().class_ = 14;
        s.entity
            .npcs
            .get_mut(&pet)
            .unwrap()
            .pet
            .as_mut()
            .unwrap()
            .pet_type = pet_type::ANIMATION;
        s.bot_pet_order(bot, PetAi::Attack(7));
        assert_eq!(hate(&s), None);
        s.bot_pet_order(bot, PetAi::PullGuard);
        assert_eq!(order(&s), crate::pets::PetOrder::Follow);
        s.bot_pet_order(bot, PetAi::PullHated(9));
        assert_eq!((hate(&s), target(&s)), (Some(9), Some(9)));
        s.bot_pet_order(bot, PetAi::BackOff);
        assert_eq!(
            hate(&s),
            Some(9),
            "no back off for a pet that does not obey"
        );
        // stand down is the bot's own call (HasPet)
        s.bot_pet_order(bot, PetAi::StandDown);
        assert_eq!(hate(&s), None);
    }
}
