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
                // falls through to `Some`: the C++ `GetPet()` still finds this pet, so `SpellEffect::SummonPet`
                // (spell_effects.cpp) resets the pet buttons for it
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
        // owner client onto the list with no hate, unless the owner is dead or out of the zone (then C++ returns); a
        // feigning one goes to the feign memory instead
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
                let feigned = c.combat.feigned;
                if let Some(t) = self.entity.npcs.get_mut(&target) {
                    if feigned {
                        t.combat.add_feign_memory(owner);
                    } else if !t.combat.hate.contains(owner) {
                        t.combat.hate.add(owner, 0, 0);
                    }
                }
            }
        }
        let Some(owner) = self
            .entity
            .npcs
            .get(&pet)
            .and_then(|n| Self::owner_of_npc(n))
        else {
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
    /// `Mob::SetOwnerID(0)`: a pet of type None (an LDoN rescue captive) is let go and stays.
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
            if n.pet.as_ref().is_some_and(|p| p.pet_type == pet_type::NONE) {
                n.pet = None;
            } else {
                n.p_depop = true;
            }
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
mod tests;
