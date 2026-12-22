# Activated AAs of the melee and hybrid classes, C++ against Rust

The scenario kind `aamelee` of `crates/eq-bot/tests/diff_cpp.rs` (module `tests/diff_aamelee`), one test per class
(`cpp_and_rust_agree_on_the_activated_aas_of_a_<class>`). A level 70 character of the class owns every activatable AA of
its class at the top rank (the last rank of an enabled `aa_ability` whose rank has a spell that exists and no rank
effects; AAs whose spell leaves the zone, Origin and the like, are not activated). A `Dummy` NPC (taunt immune, does not
swing, nothing else in the zone) stands 4 units in front of it (a rogue stands behind it) and a second character is grouped with it.
Each AA is activated with OP_AAAction (the id of its top rank) aimed at itself or at the Dummy by its spell's target
type; the zone packets of the next `3 s + cast time` are kept, then a second activation inside the recast (for a recast
of 10 s or more) is kept for one more second. Both stacks run the same script against the same database; each AA's window
is compared per opcode with the masks of `diff_cpp.rs`. Left out as timing: movement, aggro meter and target info packets,
regen tics (`OP_ManaUpdate`, `OP_EnduranceUpdate`, `OP_Mob*Update`, an `OP_ManaChange` of keepcasting 1 with no spell),
food tics, the fade text of an earlier buff, the buff pass's `OP_Buff` refresh of the AA's own buff; hit point regen is off
altogether (`Character:HPRegenMultiplier` 0: its tic would fill the headroom of a max HP buff inside one stack's window
and not the other's); damage and health packets are compared by count only; the AA table
(`OP_RespondAA`) as a set. Run: `EQBOT_AA_ONCE=1 cargo test -p eq-bot --test diff_cpp cpp_and_rust_agree_on_the_activated_aas_of_a_warrior -- --nocapture`
(`AARESULT` lines, one per AA; `AADETAIL` lines show the packets that differ).

**Not covered here:** what being hit does (hit counters of incoming hits, runes, damage shields, procs on the defender,
pushback). The Dummy does not swing (special ability 39; it can still riposte, as in C++): once an AA's hate has it fight,
its swings fall at each stack's own times. `m_hit_counter` (`tests/diff_melee`) covers the counter of incoming hit
successes.

Results of the first runs, PASS = the two stacks sent the same packets in both windows. Differences the tables show were
fixed later; see "What still differs".

Regen tics: the 2 s mana tic and the 6 s tic (HP, buffs) fall at a phase of their own on each stack, and a tic inside a window
shows as an OP_ManaChange of keepcasting 1 carrying the casting spell, a buff tic byte (offset 19 of OP_BuffCreate) or an
HP update. So each activation of a class that regenerates mana starts just after the caster's next keepcasting 1 report
(`wait_for_regen_tic`, up to 7 s; a class that shows none, a warrior's or a berserker's, does not wait), and a window longer than
5.5 s leaves its keepcasting 1 reports out by content. A class with no mana still has its buff tics at a phase of their own.


## Warrior: 47 of 47 identical

| AA | spell | result | difference |
|---|---|---|---|
| Area Taunt (110) | Area Taunt (5234) | PASS |  |
| War Cry (111) | War Cry (21689) | PASS |  |
| Rage of Rallos Zek (131) | Rage of Rallos Zek (21773) | PASS |  |
| Enhanced Area Taunt (132) | Enhanced Area Taunt (21690) | PASS |  |
| Summon Personal Tribute Master (182) | Summon Tribute Master (27673) | PASS |  |
| Unknown AA 15771 (346) | Identify (38274) | PASS |  |
| Summon Permutation Peddler (453) | Summon Distiller Vendor (21815) | PASS |  |
| Press the Attack (467) | Press the Attack (27543) | PASS |  |
| Lesson of the Devoted (481) | Lesson of the Devoted (6880) | PASS |  |
| Infusion of the Faithful (482) | Infusion of the Faithful (6881) | PASS |  |
| Chaotic Jester (483) | Chaotic Jester (6882) | PASS |  |
| Expedient Recovery (484) | Expedient Recovery (6883) | PASS |  |
| Steadfast Servant (485) | Steadfast Servant (6884) | PASS |  |
| Staunch Recovery (486) | Staunch Recovery (6885) | PASS |  |
| Intensity of the Resolute (487) | Intensity of the Resolute (6886) | PASS |  |
| Call of Challenge (552) | Call of Challenge (23611) | PASS |  |
| Glyph of Dragon Scales (585) | Glyph of Dragon Scales (9475) | PASS |  |
| Glyph of Indeterminable Reward (586) | Greater Countenance (31643) | PASS |  |
| Glyph of Draconic Potential (588) | Glyph of Draconic Potential (9478) | PASS |  |
| Glyph of Destruction (589) | Glyph of Destruction (9479) | PASS |  |
| Grappling Strike (601) | Grappling Strike (11033) | PASS |  |
| Battle Leap (611) | Battle Leap (13599) | PASS |  |
| Unknown AA 16105 (685) | Two-Handed Proficiency (41086) | PASS |  |
| Unknown AA 16106 (686) | Dual-Wielding Proficiency (41087) | PASS |  |
| Unknown AA 16107 (687) | Defensive Proficiency (41088) | PASS |  |
| Unknown AA 16108 (688) | Rage of the Forsaken (41090) | PASS |  |
| Unknown AA 16113 (691) | Battle Stomp (41096) | PASS |  |
| Hold the Line (734) | Hold the Line (12671) | PASS |  |
| Warlord's Resurgence (911) | Warlord's Resurgence (23531) | PASS |  |
| Warlord's Fury (912) | Warlord's Fury (23528) | PASS |  |
| Stomping Leap (960) | Stomping Leap (16156) | PASS |  |
| Fundament: First Spire of the Warlord (1400) | First Spire of the Warlord (16295) | PASS |  |
| Fundament: Second Spire of the Warlord (1401) | Second Spire of the Warlord (16298) | PASS |  |
| Fundament: Third Spire of the Warlord (1402) | Third Spire of the Warlord (16301) | PASS |  |
| Summon Tome of the Hero's Journey (1687) | Summon Tome of the Hero's Journey (32910) | PASS |  |
| Armor of Experience (2000) | Armor of Experience (7619) | PASS |  |
| Projection of Fury (3213) | Projection of Fury (23538) | PASS |  |
| Furious Leap (3899) | Furious Leap (13512) | PASS |  |
| Glyph of Courage (5000) | Glyph of Courage (12748) | PASS |  |
| Glyph of Stored Life (5002) | Glyph of Stored Life (12750) | PASS |  |
| Glyph of Angry Thoughts (5004) | Glyph of Angry Thoughts (12752) | PASS |  |
| Glyph of the Master (7016) | Glyph of the Master (21658) | PASS |  |
| Glyph of Genari Might (7018) | Glyph of Genari Might (21660) | PASS |  |
| Glyph of the Cataclysm (7019) | Glyph of the Cataclysm (21661) | PASS |  |
| Summon Resupply Agent (8081) | Summon Resupply Agent (16995) | PASS |  |
| Summon Clockwork Banker (8130) | Summon Clockwork Banker (16601) | PASS |  |
| Banestrike (15073) | Banestrike (37668) | PASS |  |

## Paladin: 56 of 59 identical

| AA | spell | result | difference |
|---|---|---|---|
| Mass Group Buff (35) | Mass Group Buff (5228) | PASS |  |
| Act of Valor (76) | Act of Valor (2775) | PASS |  |
| Holy Steed (77) | Summon Holy Steed (2874) | PASS |  |
| Summon Personal Tribute Master (182) | Summon Tribute Master (27673) | PASS |  |
| Radiant Cure (285) | Radiant Cure (5862) | PASS |  |
| Purification   (286) | Purification (5248) | PASS |  |
| Unknown AA 15771 (346) | Identify (38274) | PASS |  |
| Summon Permutation Peddler (453) | Summon Distiller Vendor (21815) | PASS |  |
| Lesson of the Devoted (481) | Lesson of the Devoted (6880) | PASS |  |
| Infusion of the Faithful (482) | Infusion of the Faithful (6881) | PASS |  |
| Chaotic Jester (483) | Chaotic Jester (6882) | FAIL | zone < OP_SkillUpdate: C++ 1 Rust 0 |
| Expedient Recovery (484) | Expedient Recovery (6883) | FAIL | zone < OP_SkillUpdate: C++ 1 Rust 0 |
| Steadfast Servant (485) | Steadfast Servant (6884) | PASS |  |
| Staunch Recovery (486) | Staunch Recovery (6885) | FAIL | zone < OP_ManaChange: C++ 4 Rust 5 / zone < OP_ManaChange #3 at Some(12) len 20/20 C++ 00000000ffffffff Rust 01000000ffffffff / 12+1 |
| Intensity of the Resolute (487) | Intensity of the Resolute (6886) | PASS |  |
| Cloak of Light (529) | Cloak of Light (8221) | PASS |  |
| Valiant Steed (570) | Valiant Steed (8977) | PASS |  |
| Holy Warhorse (572) | Summon Holy Steed (8975) | PASS |  |
| Glyph of Dragon Scales (585) | Glyph of Dragon Scales (9475) | PASS |  |
| Glyph of Indeterminable Reward (586) | Greater Countenance (31643) | PASS |  |
| Glyph of Arcane Secrets (587) | Glyph of Arcane Secrets (9477) | PASS |  |
| Glyph of Draconic Potential (588) | Glyph of Draconic Potential (9478) | PASS |  |
| Glyph of Destruction (589) | Glyph of Destruction (9479) | PASS |  |
| Speed of the Savior (659) | Speed of the Savior (32312) | PASS |  |
| Hand of Disruption (702) | Hand of Disruption (11310) | PASS |  |
| Balefire Burst (739) | Blinding Balefire (27540) | PASS |  |
| Leap of Faith (741) | Leap of Faith (32160) | PASS |  |
| Marr's Salvation (769) | Marr's Salvation (38002) | PASS |  |
| Halt the Dead (892) | Halt The Dead (16142) | PASS |  |
| Tranquil Blessings (992) | Tranquil Blessings (23606) | PASS |  |
| Restoration of Life (1023) | Restoration of Life (32161) | PASS |  |
| Divine Steed (1158) | Divine Steed (23602) | PASS |  |
| Group Perfected Invisibility to Undead (1212) | Group Perfected Invisibility to Undead (16229) | PASS |  |
| Marr's Gift (1282) | Marr's Gift (37188) | PASS |  |
| Fundament: First Spire of Holiness (1440) | First Spire of Holiness (16337) | PASS |  |
| Fundament: Second Spire of Holiness (1441) | Second Spire of Holiness (16340) | PASS |  |
| Fundament: Third Spire of Holiness (1442) | Third Spire of Holiness (16343) | PASS |  |
| Hallowed Steed (1503) | Parade Armored Pegasus (32050) | PASS |  |
| Summon Tome of the Hero's Journey (1687) | Summon Tome of the Hero's Journey (32910) | PASS |  |
| Armor of Experience (2000) | Armor of Experience (7619) | PASS |  |
| Projection of Piety (3216) | Projection of Piety (23540) | PASS |  |
| Gift of Resurrection (3711) | Gift of Resurrection (13143) | PASS |  |
| Glyph of Courage (5000) | Glyph of Courage (12748) | PASS |  |
| Glyph of Stored Life (5002) | Glyph of Stored Life (12750) | PASS |  |
| Glyph of Angry Thoughts (5004) | Glyph of Angry Thoughts (12752) | PASS |  |
| Forceful Rejuvenation (7003) | Forceful Rejuvenation (16248) | PASS |  |
| Glyph of the Master (7016) | Glyph of the Master (21658) | PASS |  |
| Glyph of Lost Secrets (7017) | Glyph of Lost Secrets (21659) | PASS |  |
| Glyph of Genari Might (7018) | Glyph of Genari Might (21660) | PASS |  |
| Glyph of the Cataclysm (7019) | Glyph of the Cataclysm (21661) | PASS |  |
| Divine Aura (7108) | Divine Aura (13835) | PASS |  |
| Summon Resupply Agent (8081) | Summon Resupply Agent (16995) | PASS |  |
| Summon Clockwork Banker (8130) | Summon Clockwork Banker (16601) | PASS |  |
| Bestow Divine Aura (9100) | Divine Aura (16843) | PASS |  |
| Blessing of Purification (9101) | Blessing of Purification (16844) | PASS |  |
| Sense the Dead (9102) | Sense the Dead (16845) | PASS |  |
| Ageless Enmity (10392) | Ageless Enmity (27642) | PASS |  |
| Shackles of Tunare (10393) | Shackles of Tunare (3246) | PASS |  |
| Banestrike (15073) | Banestrike (37668) | PASS |  |

## Ranger: 48 of 49 identical

| AA | spell | result | difference |
|---|---|---|---|
| Mass Group Buff (35) | Mass Group Buff (5228) | PASS |  |
| Innate Camouflage (80) | Camouflage (2765) | PASS |  |
| Summon Personal Tribute Master (182) | Summon Tribute Master (27673) | PASS |  |
| Entrap (219) | Entrap (30682) | PASS |  |
| Glacial Arrow (260) | Glacial Arrow (30788) | PASS |  |
| Flaming Arrows (289) | Flaming Arrows (23557) | PASS |  |
| Unknown AA 15819 (306) | Bulwark of the Brownies (40807) | PASS |  |
| Unknown AA 15771 (346) | Identify (38274) | PASS |  |
| Summon Permutation Peddler (453) | Summon Distiller Vendor (21815) | PASS |  |
| Lesson of the Devoted (481) | Lesson of the Devoted (6880) | PASS |  |
| Infusion of the Faithful (482) | Infusion of the Faithful (6881) | PASS |  |
| Chaotic Jester (483) | Chaotic Jester (6882) | PASS |  |
| Expedient Recovery (484) | Expedient Recovery (6883) | PASS |  |
| Steadfast Servant (485) | Steadfast Servant (6884) | PASS |  |
| Staunch Recovery (486) | Staunch Recovery (6885) | FAIL | zone < OP_ManaChange: C++ 2 Rust 3 / zone < OP_ManaChange #1 at Some(12) len 20/20 C++ 00000000ffffffff Rust 01000000ffffffff / 12+1 |
| Intensity of the Resolute (487) | Intensity of the Resolute (6886) | PASS |  |
| Shared Camouflage (518) | Shared Camouflage (8170) | PASS |  |
| Grasp of Sylvan Spirits (584) | Grasp of Sylvan Spirits (30795) | PASS |  |
| Glyph of Dragon Scales (585) | Glyph of Dragon Scales (9475) | PASS |  |
| Glyph of Indeterminable Reward (586) | Greater Countenance (31643) | PASS |  |
| Glyph of Arcane Secrets (587) | Glyph of Arcane Secrets (9477) | PASS |  |
| Glyph of Draconic Potential (588) | Glyph of Draconic Potential (9478) | PASS |  |
| Glyph of Destruction (589) | Glyph of Destruction (9479) | PASS |  |
| Unknown AA 16096 (682) | Entropy of Nature (40972) | PASS |  |
| Unknown AA 16395 (881) | Bind Sight (41305) | PASS |  |
| Tranquil Blessings (992) | Tranquil Blessings (23606) | PASS |  |
| Perfected Levitation (1202) | Perfected Levitation (16226) | PASS |  |
| Fundament: First Spire of the Pathfinders (1460) | First Spire of the Pathfinders (16361) | PASS |  |
| Fundament: Second Spire of the Pathfinders (1461) | Second Spire of the Pathfinders (16364) | PASS |  |
| Fundament: Third Spire of the Pathfinders (1462) | Third Spire of the Pathfinders (16367) | PASS |  |
| Group Perfected Levitation (1666) | Group Perfected Levitation (13994) | PASS |  |
| Summon Tome of the Hero's Journey (1687) | Summon Tome of the Hero's Journey (32910) | PASS |  |
| Armor of Experience (2000) | Armor of Experience (7619) | PASS |  |
| Chameleon's Gift (2037) | Chameleon's Gift (38031) | PASS |  |
| Cover Tracks (2234) | Cover Tracks (21656) | PASS |  |
| Imbued Ferocity (2235) | Imbued Ferocity (21835) | PASS |  |
| Glyph of Courage (5000) | Glyph of Courage (12748) | PASS |  |
| Glyph of Stored Life (5002) | Glyph of Stored Life (12750) | PASS |  |
| Glyph of Angry Thoughts (5004) | Glyph of Angry Thoughts (12752) | PASS |  |
| Forceful Rejuvenation (7003) | Forceful Rejuvenation (16248) | PASS |  |
| Glyph of the Master (7016) | Glyph of the Master (21658) | PASS |  |
| Glyph of Lost Secrets (7017) | Glyph of Lost Secrets (21659) | PASS |  |
| Glyph of Genari Might (7018) | Glyph of Genari Might (21660) | PASS |  |
| Glyph of the Cataclysm (7019) | Glyph of the Cataclysm (21661) | PASS |  |
| Volatile Arrow (7747) | Volatile Arrow (21790) | PASS |  |
| Summon Resupply Agent (8081) | Summon Resupply Agent (16995) | PASS |  |
| Summon Clockwork Banker (8130) | Summon Clockwork Banker (16601) | PASS |  |
| Spirit of Eagle (8600) | Spirit of Eagle (16813) | PASS |  |
| Banestrike (15073) | Banestrike (37668) | PASS |  |

## Shadow Knight: 59 of 65 identical

| AA | spell | result | difference |
|---|---|---|---|
| Unholy Steed (85) | Summon Death Charger (2875) | PASS |  |
| Leech Touch (87) | Leech Touch (2766) | PASS |  |
| Suspended Minion (176) | Suspended Minion (3249) | PASS |  |
| Summon Personal Tribute Master (182) | Summon Tribute Master (27673) | FAIL | zone < OP_HPUpdate: C++ 2 Rust 0 |
| Unknown AA 15771 (346) | Identify (38274) | PASS |  |
| Death Peace (428) | Death Peace (13501) | PASS |  |
| Summon Permutation Peddler (453) | Summon Distiller Vendor (21815) | PASS |  |
| Lesson of the Devoted (481) | Lesson of the Devoted (6880) | FAIL | zone < OP_HPUpdate: C++ 0 Rust 2 / zone < OP_SimpleMessage: C++ 0 Rust 1 |
| Infusion of the Faithful (482) | Infusion of the Faithful (6881) | PASS |  |
| Chaotic Jester (483) | Chaotic Jester (6882) | PASS |  |
| Expedient Recovery (484) | Expedient Recovery (6883) | PASS |  |
| Steadfast Servant (485) | Steadfast Servant (6884) | PASS |  |
| Staunch Recovery (486) | Staunch Recovery (6885) | FAIL | zone < OP_DeleteSpawn: C++ 1 Rust 0 / zone < OP_ManaChange: C++ 4 Rust 5 / zone < OP_ManaChange #3 at Some(12) len 20/20 C++ 00000000ffffffff Rust 01000000ffffffff / 12+1 |
| Intensity of the Resolute (487) | Intensity of the Resolute (6886) | PASS |  |
| Cloak of Shadows (531) | Cloak of Shadows (8223) | PASS |  |
| Abyssal Steed (571) | Abyssal Steed (8978) | PASS |  |
| Unholy Warhorse (573) | Unholy Steed (8900) | FAIL | zone < OP_Damage: C++ 0 Rust 1 |
| Glyph of Dragon Scales (585) | Glyph of Dragon Scales (9475) | PASS |  |
| Glyph of Indeterminable Reward (586) | Greater Countenance (31643) | PASS |  |
| Glyph of Arcane Secrets (587) | Glyph of Arcane Secrets (9477) | PASS |  |
| Glyph of Draconic Potential (588) | Glyph of Draconic Potential (9478) | PASS |  |
| Glyph of Destruction (589) | Glyph of Destruction (9479) | PASS |  |
| Unknown AA 16188 (731) | Stream of Hatred (41126) | PASS |  |
| Unknown AA 16195 (732) | Mindless Hatred (41133) | FAIL | zone < OP_Death: C++ 0 Rust 1 / zone < OP_MobRename: C++ 0 Rust 1 / zone < OP_RestState: C++ 0 Rust 1 / zone < OP_TargetHoTT: C++ 0 Rust 1 / zone < OP_XTargetResponse: C++ 0 Rust 1 |
| Explosion of Spite (749) | Explosion of Spite (27559) | PASS |  |
| Unbridled Strike of Fear (771) | Unbridled Strike of Fear (27542) | PASS |  |
| Harmshield (821) | Harmshield (16098) | PASS |  |
| Explosion of Hatred (822) | Explosion of Hatred (23572) | PASS |  |
| Hate Step (824) | Hate Step (23573) | PASS |  |
| Encroaching Darkness (826) | Encroaching Darkness (16106) | PASS |  |
| Improved Death Peace (933) | Improved Death Peace (23643) | PASS |  |
| Group Perfected Invisibility to Undead (1212) | Group Perfected Invisibility to Undead (16229) | PASS |  |
| Summon Companion (1215) | Summon Companion (27404) | PASS |  |
| Improved Explosion of Spite (1274) | Explosion of Spite (38183) | PASS |  |
| Improved Explosion of Hatred (1275) | Explosion of Hatred (38184) | PASS |  |
| Soul Touch (1277) | Soul Touch (38187) | PASS |  |
| Fundament: First Spire of the Reavers (1450) | First Spire of the Reavers (16346) | PASS |  |
| Fundament: Second Spire of the Reavers (1451) | Second Spire of the Reavers (16349) | PASS |  |
| Fundament: Third Spire of the Reavers (1452) | Third Spire of the Reavers (16352) | PASS |  |
| Wicked Steed (1504) | Battle Armored Onyx Skystrider  (32058) | PASS |  |
| Divine Companion Aura (1580) | Divine Companion Aura (20184) | PASS |  |
| Summon Tome of the Hero's Journey (1687) | Summon Tome of the Hero's Journey (32910) | PASS |  |
| Armor of Experience (2000) | Armor of Experience (7619) | FAIL | zone < OP_SkillUpdate: C++ 0 Rust 1 |
| Purity of Death (2031) | Purity of Death (38013) | PASS |  |
| Gift of the Quick Spear (2034) | Gift of the Quick Spear (38016) | PASS |  |
| Projection of Doom (3215) | Projection of Doom (23539) | PASS |  |
| Companion's Relocation (3816) | Companion Relocation (13500) | PASS |  |
| Glyph of Courage (5000) | Glyph of Courage (12748) | PASS |  |
| Glyph of Stored Life (5002) | Glyph of Stored Life (12750) | PASS |  |
| Glyph of Frantic Infusion (5003) | Glyph of Frantic Infusion (12751) | PASS |  |
| Glyph of Angry Thoughts (5004) | Glyph of Angry Thoughts (12752) | PASS |  |
| Forceful Rejuvenation (7003) | Forceful Rejuvenation (16248) | PASS |  |
| Summon Remains (7007) | Summon Remains (16247) | PASS |  |
| Glyph of the Master (7016) | Glyph of the Master (21658) | PASS |  |
| Glyph of Lost Secrets (7017) | Glyph of Lost Secrets (21659) | PASS |  |
| Glyph of Genari Might (7018) | Glyph of Genari Might (21660) | PASS |  |
| Glyph of the Cataclysm (7019) | Glyph of the Cataclysm (21661) | PASS |  |
| Steed of Souls (7754) | Steed of Souls (21803) | PASS |  |
| Death's Effigy (7756) | Death's Effigy (21805) | PASS |  |
| Summon Resupply Agent (8081) | Summon Resupply Agent (16995) | PASS |  |
| Summon Clockwork Banker (8130) | Summon Clockwork Banker (16601) | PASS |  |
| Visage of Death (9403) | Visage of Death (32305) | PASS |  |
| Ageless Enmity (10392) | Ageless Enmity (27642) | PASS |  |
| Bobbing Corpse (10395) | Bobbing Corpse (23574) | PASS |  |
| Banestrike (15073) | Banestrike (37668) | PASS |  |

## Monk: 34 of 35 identical

| AA | spell | result | difference |
|---|---|---|---|
| Purify Body (98) | Purification (5248) | PASS |  |
| Summon Personal Tribute Master (182) | Summon Tribute Master (27673) | PASS |  |
| Destructive Force   (276) | Destructive Force (41159) | PASS |  |
| Unknown AA 15771 (346) | Identify (38274) | PASS |  |
| Distant Strike (376) | Distant Strike (31667) | PASS |  |
| Imitate Death (420) | Imitate Death (5918) | PASS |  |
| Summon Permutation Peddler (453) | Summon Distiller Vendor (21815) | PASS |  |
| Lesson of the Devoted (481) | Lesson of the Devoted (6880) | PASS |  |
| Infusion of the Faithful (482) | Infusion of the Faithful (6881) | PASS |  |
| Chaotic Jester (483) | Chaotic Jester (6882) | PASS |  |
| Expedient Recovery (484) | Expedient Recovery (6883) | PASS |  |
| Steadfast Servant (485) | Steadfast Servant (6884) | PASS |  |
| Staunch Recovery (486) | Staunch Recovery (6885) | PASS |  |
| Intensity of the Resolute (487) | Intensity of the Resolute (6886) | PASS |  |
| Glyph of Dragon Scales (585) | Glyph of Dragon Scales (9475) | PASS |  |
| Glyph of Indeterminable Reward (586) | Greater Countenance (31643) | PASS |  |
| Glyph of Draconic Potential (588) | Glyph of Draconic Potential (9478) | PASS |  |
| Glyph of Destruction (589) | Glyph of Destruction (9479) | PASS |  |
| Grappling Strike (601) | Grappling Strike (11033) | PASS |  |
| Hold the Line (734) | Hold the Line (12671) | PASS |  |
| Neshika's Blink (1011) | Neshika's Blink (16177) | PASS |  |
| Fundament: First Spire of the Sensei (1360) | First Spire of the Sensei (16251) | PASS |  |
| Fundament: Second Spire of the Sensei (1361) | Second Spire of the Sensei (16254) | PASS |  |
| Fundament: Third Spire of the Sensei (1362) | Third Spire of the Sensei (16257) | PASS |  |
| Summon Tome of the Hero's Journey (1687) | Summon Tome of the Hero's Journey (32910) | PASS |  |
| Armor of Experience (2000) | Armor of Experience (7619) | PASS |  |
| Glyph of Courage (5000) | Glyph of Courage (12748) | FAIL | zone < OP_AAAction #0 at Some(8) len 12/12 C++ bb4c1e6b Rust 854d1e6b / 8+2 / recast: zone < OP_AAAction #0 at Some(8) len 12/12 C++ be4c1e6b Rust 884d1e6b / 8+2 |
| Glyph of Stored Life (5002) | Glyph of Stored Life (12750) | PASS |  |
| Glyph of Angry Thoughts (5004) | Glyph of Angry Thoughts (12752) | PASS |  |
| Glyph of the Master (7016) | Glyph of the Master (21658) | PASS |  |
| Glyph of Genari Might (7018) | Glyph of Genari Might (21660) | PASS |  |
| Glyph of the Cataclysm (7019) | Glyph of the Cataclysm (21661) | PASS |  |
| Summon Resupply Agent (8081) | Summon Resupply Agent (16995) | PASS |  |
| Summon Clockwork Banker (8130) | Summon Clockwork Banker (16601) | PASS |  |
| Banestrike (15073) | Banestrike (37668) | PASS |  |

## Bard: 37 of 38 identical

| AA | spell | result | difference |
|---|---|---|---|
| Summon Personal Tribute Master (182) | Summon Tribute Master (27673) | PASS |  |
| Fading Memories (212) | Fading Memories (5243) | FAIL | zone < OP_ManaChange: C++ 1 Rust 2 / zone < OP_ManaChange #0 at Some(12) len 20/20 C++ 00000000ffffffff Rust 01000000ffffffff / 12+1 |
| Sonic Displacement (220) | Sonic Displacement (30773) | PASS |  |
| Lure of the Siren's Song (244) | Lure of the Siren's Song (30774) | PASS |  |
| Unknown AA 15771 (346) | Identify (38274) | PASS |  |
| Summon Permutation Peddler (453) | Summon Distiller Vendor (21815) | PASS |  |
| Lesson of the Devoted (481) | Lesson of the Devoted (6880) | PASS |  |
| Infusion of the Faithful (482) | Infusion of the Faithful (6881) | PASS |  |
| Chaotic Jester (483) | Chaotic Jester (6882) | PASS |  |
| Expedient Recovery (484) | Expedient Recovery (6883) | PASS |  |
| Steadfast Servant (485) | Steadfast Servant (6884) | PASS |  |
| Staunch Recovery (486) | Staunch Recovery (6885) | PASS |  |
| Intensity of the Resolute (487) | Intensity of the Resolute (6886) | PASS |  |
| Glyph of Dragon Scales (585) | Glyph of Dragon Scales (9475) | PASS |  |
| Glyph of Indeterminable Reward (586) | Greater Countenance (31643) | PASS |  |
| Glyph of Draconic Potential (588) | Glyph of Draconic Potential (9478) | PASS |  |
| Glyph of Destruction (589) | Glyph of Destruction (9479) | PASS |  |
| Unknown AA 16296 (834) | Dissonant Chord (41168) | PASS |  |
| Silent Displacement (1178) | Silent Displacement (38090) | PASS |  |
| Fundament: First Spire of the Minstrels (1420) | First Spire of the Minstrels (16319) | PASS |  |
| Fundament: Second Spire of the Minstrels (1421) | Second Spire of the Minstrels (16322) | PASS |  |
| Fundament: Third Spire of the Minstrels (1422) | Third Spire of the Minstrels (16325) | PASS |  |
| Summon Tome of the Hero's Journey (1687) | Summon Tome of the Hero's Journey (32910) | PASS |  |
| Armor of Experience (2000) | Armor of Experience (7619) | PASS |  |
| Fierce Eye (3506) | Fierce Eye Effect (12519) | PASS |  |
| Selo's Sonata (3704) | Selo's Sonata (12712) | PASS |  |
| Glyph of Courage (5000) | Glyph of Courage (12748) | PASS |  |
| Glyph of Stored Life (5002) | Glyph of Stored Life (12750) | PASS |  |
| Glyph of Angry Thoughts (5004) | Glyph of Angry Thoughts (12752) | PASS |  |
| Glyph of the Master (7016) | Glyph of the Master (21658) | PASS |  |
| Glyph of Genari Might (7018) | Glyph of Genari Might (21660) | PASS |  |
| Glyph of the Cataclysm (7019) | Glyph of the Cataclysm (21661) | PASS |  |
| Sionachie's Crescendo (7925) | Sionachie's Crescendo (16455) | PASS |  |
| Summon Resupply Agent (8081) | Summon Resupply Agent (16995) | PASS |  |
| Summon Clockwork Banker (8130) | Summon Clockwork Banker (16601) | PASS |  |
| Lyre Leap  (8202) | Lyre Leap (16787) | PASS |  |
| A Tune Stuck In Your Head (8261) | A Tune Stuck in Your Head (16786) | PASS |  |
| Banestrike (15073) | Banestrike (37668) | PASS |  |

## Rogue: 41 of 41 identical

| AA | spell | result | difference |
|---|---|---|---|
| Escape (102) | Escape (5244) | PASS |  |
| Purge Poison (107) | Purge Poison (5232) | PASS |  |
| Summon Personal Tribute Master (182) | Summon Tribute Master (27673) | PASS |  |
| Unknown AA 15771 (346) | Identify (38274) | PASS |  |
| Summon Permutation Peddler (453) | Summon Distiller Vendor (21815) | PASS |  |
| Lesson of the Devoted (481) | Lesson of the Devoted (6880) | PASS |  |
| Infusion of the Faithful (482) | Infusion of the Faithful (6881) | PASS |  |
| Chaotic Jester (483) | Chaotic Jester (6882) | PASS |  |
| Expedient Recovery (484) | Expedient Recovery (6883) | PASS |  |
| Steadfast Servant (485) | Steadfast Servant (6884) | PASS |  |
| Staunch Recovery (486) | Staunch Recovery (6885) | PASS |  |
| Intensity of the Resolute (487) | Intensity of the Resolute (6886) | PASS |  |
| Appraisal (536) | Appraisal (8240) | PASS |  |
| Glyph of Dragon Scales (585) | Glyph of Dragon Scales (9475) | PASS |  |
| Glyph of Indeterminable Reward (586) | Greater Countenance (31643) | PASS |  |
| Glyph of Draconic Potential (588) | Glyph of Draconic Potential (9478) | PASS |  |
| Glyph of Destruction (589) | Glyph of Destruction (9479) | PASS |  |
| Ligament Slice (672) | Ligament Slice (11253) | PASS |  |
| Tumble (673) | Tumble (12621) | PASS |  |
| Cunning Disguise: Shissar (715) | Cunning Disguise: Shissar (32328) | PASS |  |
| Sleight of Hand (841) | Sleight of Hand (16655) | PASS |  |
| Cunning Disguise: Human (844) | Cunning Disguise: Human (16148) | PASS |  |
| Cunning Disguise: Half-Elf (845) | Cunning Disguise: Half-Elf (16149) | PASS |  |
| Cunning Disguise: Barbarian (846) | Cunning Disguise: Barbarian (16150) | PASS |  |
| Cunning Disguise: Erudite (847) | Cunning Disguise: Erudite (16151) | PASS |  |
| Cunning Disguise: Troll (848) | Cunning Disguise: Troll (16152) | PASS |  |
| Cunning Disguise: Goblin (849) | Cunning Disguise: Goblin (16153) | PASS |  |
| Fundament: First Spire of the Rake (1410) | First Spire of the Rake (23996) | PASS |  |
| Fundament: Second Spire of the Rake (1411) | Second Spire of the Rake (24002) | PASS |  |
| Fundament: Third Spire of the Rake (1412) | Third Spire of the Rake (24005) | PASS |  |
| Summon Tome of the Hero's Journey (1687) | Summon Tome of the Hero's Journey (32910) | PASS |  |
| Armor of Experience (2000) | Armor of Experience (7619) | PASS |  |
| Glyph of Courage (5000) | Glyph of Courage (12748) | PASS |  |
| Glyph of Stored Life (5002) | Glyph of Stored Life (12750) | PASS |  |
| Glyph of Angry Thoughts (5004) | Glyph of Angry Thoughts (12752) | PASS |  |
| Glyph of the Master (7016) | Glyph of the Master (21658) | PASS |  |
| Glyph of Genari Might (7018) | Glyph of Genari Might (21660) | PASS |  |
| Glyph of the Cataclysm (7019) | Glyph of the Cataclysm (21661) | PASS |  |
| Summon Resupply Agent (8081) | Summon Resupply Agent (16995) | PASS |  |
| Summon Clockwork Banker (8130) | Summon Clockwork Banker (16601) | PASS |  |
| Banestrike (15073) | Banestrike (37668) | PASS |  |

## Beastlord: 43 of 48 identical

| AA | spell | result | difference |
|---|---|---|---|
| Mass Group Buff (35) | Mass Group Buff (5228) | PASS |  |
| Mend Companion (58) | Mend Companion (2752) | PASS |  |
| Hobble of Spirits (126) | Hobble of Spirits (13810) | PASS |  |
| Suspended Minion (176) | Suspended Minion (3249) | PASS |  |
| Summon Personal Tribute Master (182) | Summon Tribute Master (27673) | PASS |  |
| Cheetah's Pounce (240) | Cheetah's Pounce (30735) | PASS |  |
| Unknown AA 15771 (346) | Identify (38274) | PASS |  |
| Summon Permutation Peddler (453) | Summon Distiller Vendor (21815) | PASS |  |
| Lesson of the Devoted (481) | Lesson of the Devoted (6880) | PASS |  |
| Infusion of the Faithful (482) | Infusion of the Faithful (6881) | PASS |  |
| Chaotic Jester (483) | Chaotic Jester (6882) | PASS |  |
| Expedient Recovery (484) | Expedient Recovery (6883) | PASS |  |
| Steadfast Servant (485) | Steadfast Servant (6884) | PASS |  |
| Staunch Recovery (486) | Staunch Recovery (6885) | FAIL | zone < OP_ManaChange: C++ 2 Rust 3 / zone < OP_ManaChange #1 at Some(12) len 20/20 C++ 00000000ffffffff Rust 01000000ffffffff / 12+1 |
| Intensity of the Resolute (487) | Intensity of the Resolute (6886) | PASS |  |
| Diminutive Companion (543) | Diminutive Companion (27453) | PASS |  |
| Glyph of Dragon Scales (585) | Glyph of Dragon Scales (9475) | PASS |  |
| Glyph of Indeterminable Reward (586) | Greater Countenance (31643) | PASS |  |
| Glyph of Arcane Secrets (587) | Glyph of Arcane Secrets (9477) | PASS |  |
| Glyph of Draconic Potential (588) | Glyph of Draconic Potential (9478) | PASS |  |
| Glyph of Destruction (589) | Glyph of Destruction (9479) | PASS |  |
| Natural Invisibility (980) | Natural Invisibility (16167) | PASS |  |
| Tranquil Blessings (992) | Tranquil Blessings (23606) | PASS |  |
| Perfected Levitation (1202) | Perfected Levitation (16226) | PASS |  |
| Summon Companion (1215) | Summon Companion (27404) | PASS |  |
| Frenzied Swipes (1240) | Frenzied Swipes (38079) | PASS |  |
| Fundament: First Spire of the Savage Lord (1430) | First Spire of the Savage Lord (16328) | PASS |  |
| Fundament: Second Spire of the Savage Lord (1431) | Second Spire of the Savage Lord (16331) | PASS |  |
| Fundament: Third Spire of the Savage Lord (1432) | Third Spire of the Savage Lord (16334) | PASS |  |
| Divine Companion Aura (1580) | Divine Companion Aura (20184) | PASS |  |
| Group Perfected Levitation (1666) | Group Perfected Levitation (13994) | PASS |  |
| Summon Tome of the Hero's Journey (1687) | Summon Tome of the Hero's Journey (32910) | PASS |  |
| Armor of Experience (2000) | Armor of Experience (7619) | FAIL | zone < OP_SkillUpdate: C++ 0 Rust 1 |
| Companion's Relocation (3816) | Companion Relocation (13500) | PASS |  |
| Glyph of Courage (5000) | Glyph of Courage (12748) | FAIL | zone < OP_BuffCreate #0 at Some(19) len 116/116 C++ 1701000000000000 Rust 1601000000000000 / 19+1,45+1,71+1 / zone < OP_TargetBuffs #0 at Some(19) len 116/116 C++ 1701000000000000 Rust 160100000000000 |
| Glyph of Stored Life (5002) | Glyph of Stored Life (12750) | PASS |  |
| Glyph of Frantic Infusion (5003) | Glyph of Frantic Infusion (12751) | PASS |  |
| Glyph of Angry Thoughts (5004) | Glyph of Angry Thoughts (12752) | PASS |  |
| Forceful Rejuvenation (7003) | Forceful Rejuvenation (16248) | PASS |  |
| Glyph of the Master (7016) | Glyph of the Master (21658) | PASS |  |
| Glyph of Lost Secrets (7017) | Glyph of Lost Secrets (21659) | PASS |  |
| Glyph of Genari Might (7018) | Glyph of Genari Might (21660) | PASS |  |
| Glyph of the Cataclysm (7019) | Glyph of the Cataclysm (21661) | PASS |  |
| Group Shrink (7025) | Group Shrink (13838) | PASS |  |
| Summon Resupply Agent (8081) | Summon Resupply Agent (16995) | FAIL | zone < OP_BuffCreate #0 at Some(97) len 142/142 C++ 0700000000000000 Rust 0800000000000000 / 97+1 / zone < OP_TargetBuffs #0 at Some(97) len 142/142 C++ 0700000000000000 Rust 0800000000000000 / 97+1 |
| Summon Clockwork Banker (8130) | Summon Clockwork Banker (16601) | FAIL | zone < OP_BuffCreate #2 at Some(97) len 116/116 C++ 0600000000000000 Rust 0700000000000000 / 97+1 / zone < OP_BuffCreate #3 at Some(97) len 142/142 C++ 0600000000000000 Rust 0700000000000000 / 97+1 /  |
| Improved Natural Invisibility (8301) | Improved Natural Invisibility (16806) | PASS |  |
| Banestrike (15073) | Banestrike (37668) | PASS |  |

## Berserker: 41 of 42 identical

| AA | spell | result | difference |
|---|---|---|---|
| Summon Personal Tribute Master (182) | Summon Tribute Master (27673) | PASS |  |
| Unknown AA 15771 (346) | Identify (38274) | PASS |  |
| Tireless Sprint (372) | Tireless Sprint (6042) | PASS |  |
| Desperation (373) | Desperation (5853) | PASS |  |
| Untamed Rage (374) | Untamed Rage (5850) | PASS |  |
| Summon Permutation Peddler (453) | Summon Distiller Vendor (21815) | PASS |  |
| Lesson of the Devoted (481) | Lesson of the Devoted (6880) | FAIL | zone < OP_ManaChange: C++ 4 Rust 3 / zone < OP_ManaChange #2 at Some(12) len 20/20 C++ 01000000ffffffff Rust 00000000ffffffff / 12+1 |
| Infusion of the Faithful (482) | Infusion of the Faithful (6881) | PASS |  |
| Chaotic Jester (483) | Chaotic Jester (6882) | PASS |  |
| Expedient Recovery (484) | Expedient Recovery (6883) | PASS |  |
| Steadfast Servant (485) | Steadfast Servant (6884) | PASS |  |
| Staunch Recovery (486) | Staunch Recovery (6885) | PASS |  |
| Intensity of the Resolute (487) | Intensity of the Resolute (6886) | PASS |  |
| Cascading Rage (499) | Cascading Rage X - 1 (13585) | PASS |  |
| Cry of Battle (505) | Cry of Battle (8124) | PASS |  |
| Glyph of Dragon Scales (585) | Glyph of Dragon Scales (9475) | PASS |  |
| Glyph of Indeterminable Reward (586) | Greater Countenance (31643) | PASS |  |
| Glyph of Draconic Potential (588) | Glyph of Draconic Potential (9478) | PASS |  |
| Glyph of Destruction (589) | Glyph of Destruction (9479) | PASS |  |
| Battle Leap (611) | Battle Leap (13599) | PASS |  |
| Binding Axe (642) | Binding Axe (27514) | PASS |  |
| Agony of Absolution (643) | Agony of Absolution (27516) | PASS |  |
| Hold the Line (734) | Hold the Line (12671) | PASS |  |
| Unknown AA 16310 (836) | Juggernaut's Resolve (41169) | PASS |  |
| Stomping Leap (960) | Stomping Leap (16156) | PASS |  |
| Fundament: First Spire of Savagery (1500) | First Spire of Savagery (16400) | PASS |  |
| Fundament: Second Spire of Savagery (1501) | Second Spire of Savagery (16403) | PASS |  |
| Fundament: Third Spire of Savagery (1502) | Third Spire of Savagery (16406) | PASS |  |
| Summon Tome of the Hero's Journey (1687) | Summon Tome of the Hero's Journey (32910) | PASS |  |
| Armor of Experience (2000) | Armor of Experience (7619) | PASS |  |
| Reckless Abandon  (3710) | Reckless Abandon (12785) | PASS |  |
| Furious Leap (3899) | Furious Leap (13512) | PASS |  |
| Glyph of Courage (5000) | Glyph of Courage (12748) | PASS |  |
| Glyph of Stored Life (5002) | Glyph of Stored Life (12750) | PASS |  |
| Glyph of Angry Thoughts (5004) | Glyph of Angry Thoughts (12752) | PASS |  |
| Glyph of the Master (7016) | Glyph of the Master (21658) | PASS |  |
| Glyph of Genari Might (7018) | Glyph of Genari Might (21660) | PASS |  |
| Glyph of the Cataclysm (7019) | Glyph of the Cataclysm (21661) | PASS |  |
| Summon Resupply Agent (8081) | Summon Resupply Agent (16995) | PASS |  |
| Summon Clockwork Banker (8130) | Summon Clockwork Banker (16601) | PASS |  |
| Self Preservation (8400) | Self Preservation (38104) | PASS |  |
| Banestrike (15073) | Banestrike (37668) | PASS |  |

## What the scenarios found and the zone now does (C++ function in brackets)

1. An AA cast's closing `OP_ManaChange` names the gem that holds the spell, -1 for an AA or an item
   (`Mob::StopCasting`, `Mob::SendSpellBarEnable`). Rust sent the casting slot (255 for an AA).
2. A spell that is no lifetap, bind affinity, AE nuke or damage spell ends `SpellOnTarget` with a zero damage
   `OP_Damage` to everyone near the target. Rust sent none.
3. A target window's buff list is an `OP_TargetBuffs` (type 5 client, 7 NPC, no song slots), not the own-window
   `OP_BuffCreate` (`Mob::MakeBuffsPacket`). (The casters' branch made the same fix; main's copy is kept.)
4. `SpellFinished`'s tail for a client cast: `ApplyHealthTransferDamage`, and the caster's buff of a spell with hit
   numbers sent again (`Client::SendBuffNumHitPacket`). Rust had them only for a script's `SpellFinished`.
5. A new pet's owner gets no `OP_PetBuffWindow` (`Mob::MakePet` sends none).
6. A mana effect reports through `Client::SetMana` (`CheckManaEndUpdate`: mana, endurance and an `OP_ManaChange` that names
   the spell being cast), and the cost of a spell through `SetMana(GetMana() - mana_used)`.
7. A buff that does not stack stops `SpellOnTarget` (`SpellEffect` returns false): "Your spell did not take hold" for an
   AA cast, no recourse, no success action, no zero damage packet.
8. `AddBuff`'s `UpdateClient`: a buff with hit numbers or a lengthened duration is sent to its client at the next buff
   pass as an `OP_Buff` (`Client::SendBuffDurationPacket`, with the hits, counters and cast-on location).
9. An AA aimed at a pet that is not there is cancelled without a word (`DoCastingChecksOnTarget`; the casters' branch made
   the same fix, main's copy is kept).
10. The spell bar enable comes before the gem refresh and not at all for a bard's song (`CastedSpellFinished`).

## What still differs

Paladin (59 of 59), bard (38 of 38) and shadow knight run again against C++: the mounts (Valiant Steed, Abyssal Steed,
Holy and Unholy Warhorse), Halt the Dead, Shackles of Tunare, Staunch Recovery and Fading Memories send the same packets
on both now (struck from this list; the tables above are the older pass). What the later CI runs (50705638027,
50896026115) differed in is fixed or set up away above: the Dummy's swings (for AA 484 also the "You regain your
concentration" of a hit during the cast), the hit point regen tic, a hit counter counted on a miss (Armor of Experience)
and the buff pass's `OP_Buff` refresh.

- One `OP_ManaChange` of keepcasting 1 fewer in Rust (Lesson of the Devoted of a berserker): where the regen of mana and
  endurance is reported relative to the cast. Not run again.
- Summon Clockwork Banker, Beastlord `OP_BuffCreate` tics: a buff tic or a fade falling on either side of the window
  (timing).
- `OP_SkillUpdate` counts: skill-up rolls.
- Not activated: AAs whose spell leaves the zone (Gate, Teleport, Succor, Translocate, Origin, ...), AAs of other classes,
  passive AAs (the passive worker's scenarios), the casters' non-melee AAs of a Beastlord (the caster worker's).
