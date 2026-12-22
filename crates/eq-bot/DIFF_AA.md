# Activated AAs of the caster classes: C++ (1d9cb5c) against Rust, `diff_cpp` scenario `aa`

Run: `EQBOT_AA=1 cargo test -p eq-bot --test diff_cpp -- <class>_aas --nocapture` (C++ build + PEQ database, see the workflow of the `differential` job). A level 100 character owns every AA of its class that casts a spell at its last rank (every expansion), a group member (second bot), a dummy NPC (melee disabled), its class pet if there is one; each AA is activated, left to run and activated again; what both bots received is compared AA by AA (first and second activation together). SAME = the packets of both bots agree in kind and count and in the body after the masks; DIFF lists the opcodes that differ (`C<n>/R<n>` the C++ and Rust count, `c:` the caster's packets, `m:` the group member's). AAs that leave the zone (Gate, Origin, Exodus, Teleport...) and those that kill the caster (Life Burn, Crippling Apparition) are not run, as a harness limit; charms run last.

Tags: **[start]** the C++ starts the cast and fails after the cast time (target not a corpse / not the right body type), the Rust of that run refused at once. An AA's cast now asks range, sight and kind of its target as it finishes, as the C++ does (`begin_aa_cast`); the [start] rows were not run again. **[oracle]** the C++ side stopped answering (zone or bot gone) from this AA on: nothing to compare. **[noise]** entity ids, buff lists with timing or pet differences, regeneration. Unlabelled DIFF rows were not analysed.


## Cleric: 34 of 46 identical

| AA | result | difference |
|---|---|---|
| pet spell 1721 | FAIL | c:BeginCast C2/R1, c:PetCommandState C10/R1, c:SkillUpdate C-/R1, c:TargetHoTT C2/R1, m:BeginCast C2/R1 |
| 35 Mass Group Buff | pass |  |
| 36 Divine Resurrection | FAIL | [start] c:AAAction C2/R-, c:BeginCast C2/R-, c:InterruptCast C-/R2, c:SimpleMessage C4/R2, m:BeginCast C2/R-, m:InterruptCast C-/R2 |
| 37 Innate Invis to Undead | pass |  |
| 39 Bestow Divine Aura | pass |  |
| 41 Purify Soul | pass |  |
| 136 Repel the Wicked | FAIL | [start] c:AAAction C2/R-, c:BeginCast C2/R-, c:InterruptCast C-/R2, c:SimpleMessage C4/R-, m:BeginCast C2/R-, m:InterruptCast C-/R2 |
| 138 Blessed Chains | FAIL | c:SkillUpdate C1/R- |
| 153 Radiant Cure | pass |  |
| 169 Divine Arbitration | FAIL | c:ManaChange C1/R3 |
| 346 Unknown AA 15771 | pass |  |
| 396 Sanctuary | pass |  |
| 464 Divine Peace | FAIL | c:SpawnAppearance C2/R1, m:SpawnAppearance C2/R1, m:XTargetResponse C1/R1 |
| 494 Silent Casting | pass |  |
| 506 Ward of Purity | pass |  |
| 585 Glyph of Dragon Scales | FAIL | c:RespondAA C1/R1 |
| 586 Glyph of Indeterminable Reward | pass |  |
| 587 Glyph of Arcane Secrets | pass |  |
| 588 Glyph of Draconic Potential | pass |  |
| 589 Glyph of Destruction | pass |  |
| 626 Purified Spirits | pass |  |
| 679 Unknown AA 16083 | pass |  |
| 706 Unknown AA 16160 | pass |  |
| 711 Unknown AA 16162 | pass |  |
| 798 Veturika's Perseverance | FAIL | c:FormattedMessage C1/R1 |
| 992 Tranquil Blessings | pass |  |
| 1061 Cascading Divine Aura | pass |  |
| 1062 Group Purify Soul | pass |  |
| 1212 Group Perfected Invisibility to Undead | pass |  |
| 1470 Fundament: First Spire of Divinity | FAIL | c:SkillUpdate C-/R1 |
| 1471 Fundament: Second Spire of Divinity | pass |  |
| 1472 Fundament: Third Spire of Divinity | pass |  |
| 2047 Call of the Herald | FAIL | [start] c:AAAction C2/R-, c:BeginCast C2/R-, c:InterruptCast C-/R2, c:ManaChange C6/R2, c:SimpleMessage C4/R2, m:BeginCast C2/R-, m:InterruptCast C-/R2 |
| 3800 Blessing of Resurrection | FAIL | [start] c:AAAction C2/R-, c:BeginCast C2/R-, c:InterruptCast C-/R2, c:ManaChange C6/R2, c:SimpleMessage C4/R2, m:BeginCast C2/R-, m:InterruptCast C-/R2 |
| 5000 Glyph of Courage | pass |  |
| 5002 Glyph of Stored Life | pass |  |
| 5004 Glyph of Angry Thoughts | pass |  |
| 7003 Forceful Rejuvenation | pass |  |
| 7016 Glyph of the Master | pass |  |
| 7017 Glyph of Lost Secrets | pass |  |
| 7018 Glyph of Genari Might | pass |  |
| 7019 Glyph of the Cataclysm | pass |  |
| 7689 Burst of Life | pass |  |
| 8504 Improved Sanctuary | pass |  |
| 8505 Blessing of Sanctuary | pass |  |
| 9102 Sense the Dead | FAIL | c:Action C2/R2, c:Damage C1/R1, c:TargetHoTT C-/R1, m:Damage C1/R1 |

## Druid: 31 of 48 identical

| AA | result | difference |
|---|---|---|
| 35 Mass Group Buff | pass |  |
| 80 Innate Camouflage | pass |  |
| 153 Radiant Cure | pass |  |
| 219 Entrap | FAIL | c:ManaChange C1/R2 |
| 232 Veil of the Underbrush | FAIL | c:SpawnAppearance C2/R1, m:SpawnAppearance C2/R1, m:XTargetResponse C1/R1 |
| 246 Hidden Communion of the Cheetah | pass |  |
| 346 Unknown AA 15771 | pass |  |
| 404 Call of the Wild | FAIL | [start] c:AAAction C2/R-, c:BeginCast C2/R-, c:InterruptCast C-/R2, c:ManaChange C4/R2, c:SimpleMessage C4/R2, m:BeginCast C2/R-, m:InterruptCast C-/R2 |
| 494 Silent Casting | pass |  |
| 518 Shared Camouflage | pass |  |
| 585 Glyph of Dragon Scales | FAIL | c:RespondAA C1/R1 |
| 586 Glyph of Indeterminable Reward | pass |  |
| 587 Glyph of Arcane Secrets | pass |  |
| 588 Glyph of Draconic Potential | pass |  |
| 589 Glyph of Destruction | pass |  |
| 626 Purified Spirits | pass |  |
| 678 Unknown AA 16082 | pass |  |
| 679 Unknown AA 16083 | pass |  |
| 756 Enlightened Focus of Arcanum | pass |  |
| 813 Unknown AA 16222 | pass |  |
| 839 Unknown AA 16360 | pass |  |
| 939 Communion of the Cheetah | FAIL | c:SkillUpdate C-/R1 |
| 992 Tranquil Blessings | pass |  |
| 1202 Perfected Levitation | FAIL | c:SkillUpdate C1/R1, c:SpawnAppearance C-/R1 |
| 1211 Focus of Arcanum | FAIL | c:DeleteSpawn C-/R1, m:DeleteSpawn C-/R1 |
| 1480 Fundament: First Spire of Nature | FAIL | c:SkillUpdate C1/R- |
| 1481 Fundament: Second Spire of Nature | pass |  |
| 1482 Fundament: Third Spire of Nature | FAIL | c:DeleteSpawn C1/R-, m:DeleteSpawn C1/R- |
| 1666 Group Perfected Levitation | FAIL | c:SpawnAppearance C-/R1 |
| 1668 Acute Focus of Arcanum | pass |  |
| 2051 Rejuvenation of Spirit | FAIL | [start] c:AAAction C2/R-, c:BeginCast C2/R-, c:InterruptCast C-/R2, c:ManaChange C4/R2, c:SimpleMessage C4/R2, m:BeginCast C2/R-, m:InterruptCast C-/R2 |
| 3714 Protection of Direwood | FAIL | c:SkillUpdate C-/R1 |
| 5000 Glyph of Courage | pass |  |
| 5002 Glyph of Stored Life | FAIL | c:SpecialMesg C2/R2 |
| 5004 Glyph of Angry Thoughts | pass |  |
| 7003 Forceful Rejuvenation | pass |  |
| 7016 Glyph of the Master | pass |  |
| 7017 Glyph of Lost Secrets | pass |  |
| 7018 Glyph of Genari Might | pass |  |
| 7019 Glyph of the Cataclysm | pass |  |
| 8600 Spirit of Eagle | pass |  |
| 8601 Flight of Eagles | FAIL | c:SkillUpdate C2/R1, c:SpawnAppearance C-/R2 |
| 8604 Wall of Wind | pass |  |
| 10424 Hand of Ro | pass |  |
| 10425 Fixation of Ro | FAIL | c:SkillUpdate C-/R1 |
| 10426 Peaceful Spirit of the Wood | pass |  |
| 10427 Peaceful Convergence of Spirits | FAIL | c:DeleteSpawn C-/R1, m:DeleteSpawn C-/R1 |
| 317 Dire Charm | FAIL | c:PetBuffWindow C1/R1, c:PlayerStateRemove C1/R-, c:SpawnAppearance C1/R2, c:TargetBuffs C1/R-, c:TargetHoTT C-/R1, m:PlayerStateRemove C1/R-, m:SpawnAppearance |

## Shaman: 20 of 49 identical

| AA | result | difference |
|---|---|---|
| pet spell 15250 | FAIL | c:TargetHoTT C2/R1 |
| 35 Mass Group Buff | pass |  |
| 152 Communion of the Cheetah | FAIL | c:SkillUpdate C-/R2 |
| 153 Radiant Cure | pass |  |
| 171 Virulent Paralysis | pass |  |
| 176 Suspended Minion | FAIL | c:Action C4/R4, c:Damage C2/R2, m:Action C2/R2, m:Damage C2/R2 |
| 346 Unknown AA 15771 | pass |  |
| 404 Call of the Wild | FAIL | [start] c:AAAction C2/R-, c:BeginCast C2/R-, c:InterruptCast C-/R2, c:ManaChange C6/R2, c:SimpleMessage C4/R2, m:BeginCast C2/R-, m:InterruptCast C-/R2 |
| 446 Spiritual Channeling | FAIL | c:Action C2/R2, c:Damage C1/R1, m:Action C1/R1, m:Damage C1/R1 |
| 494 Silent Casting | FAIL | c:Action C2/R2, c:Damage C1/R1, m:Action C1/R1, m:Damage C1/R1 |
| 585 Glyph of Dragon Scales | FAIL | c:Action C2/R2, c:Damage C1/R1, c:RespondAA C1/R1, m:Action C1/R1, m:Damage C1/R1 |
| 586 Glyph of Indeterminable Reward | pass |  |
| 587 Glyph of Arcane Secrets | pass |  |
| 588 Glyph of Draconic Potential | pass |  |
| 589 Glyph of Destruction | pass |  |
| 626 Purified Spirits | pass |  |
| 627 Group Spirit Walk | FAIL | c:Action C6/R6, c:Damage C2/R2, c:SkillUpdate C-/R1, c:SpawnAppearance C1/R2, m:Action C4/R4, m:Damage C2/R2 |
| 630 Group Silent Presence | FAIL | c:Action C6/R6, c:Damage C2/R2, m:Action C4/R4, m:Damage C2/R2 |
| 679 Unknown AA 16083 | pass |  |
| 756 Enlightened Focus of Arcanum | FAIL | c:Action C2/R2, c:Damage C1/R1, c:SkillUpdate C-/R1, m:Action C1/R1, m:Damage C1/R1 |
| 856 Tigir's Insect Swarm | FAIL | c:Action C6/R6, c:Animation C8/R8, c:BuffCreate C1/R-, c:Damage C14/R17, c:PlayerStateAdd C3/R4, c:XTargetResponse C3/R1, m:Action C3/R3, m:Animation C8/R8, m:D |
| 859 Spirit Walk | FAIL | c:AAAction C9/R1, c:Action C4/R4, c:AltCurrency C1/R-, c:Animation C-/R7, c:BeginCast C1/R1, c:Buff C-/R4, c:BuffCreate C3/R8, c:ChangeSize C1/R-, c:CharInvento |
| 992 Tranquil Blessings | FAIL | c:AAAction C1/R-, c:Action C2/R-, c:Animation C-/R6, c:BeginCast C1/R-, c:Damage C1/R8, c:ManaChange C1/R-, c:MemorizeSpell C1/R-, c:SimpleMessage C1/R2, c:Spec |
| 1202 Perfected Levitation | FAIL | c:AAAction C1/R2, c:AAExpUpdate C-/R1, c:Action C2/R4, c:Animation C-/R1, c:BeginCast C1/R2, c:Buff C2/R10, c:BuffCreate C4/R18, c:CancelTrade C-/R2, c:ClientRe |
| 1211 Focus of Arcanum | FAIL | c:AAAction C-/R1, c:Action C-/R2, c:BeginCast C-/R1, c:BuffCreate C-/R1, c:Damage C-/R1, c:ManaChange C-/R1, c:MemorizeSpell C-/R1, c:SpecialMesg C2/R1, m:Actio |
| 1215 Summon Companion | FAIL | c:Action C2/R2, c:BeginCast C1/R1, c:Damage C1/R1, c:SimpleMessage C1/R-, m:Action C1/R1, m:BeginCast C1/R1, m:Damage C1/R1 |
| 1490 Fundament: First Spire of Ancestors | FAIL | c:Action C2/R2, c:BeginCast C1/R1, c:BuffCreate C1/R1, c:Damage C1/R1, c:SkillUpdate C1/R-, m:Action C1/R1, m:BeginCast C1/R1, m:Damage C1/R1 |
| 1491 Fundament: Second Spire of Ancestors | pass |  |
| 1492 Fundament: Third Spire of Ancestors | pass |  |
| 1580 Divine Companion Aura | pass |  |
| 1666 Group Perfected Levitation | FAIL | c:Action C2/R3, c:BeginCast C1/R1, c:BuffCreate C-/R1, c:Damage C-/R1, c:SimpleMessage C2/R1, c:SpawnAppearance C-/R1, m:Action C2/R2, m:BeginCast C1/R1, m:Dama |
| 1668 Acute Focus of Arcanum | pass |  |
| 2049 Talisman of Celerity | FAIL | c:Action C4/R6, c:BeginCast C2/R2, c:Buff C-/R2, c:BuffCreate C-/R5, c:ColoredText C-/R1, c:Damage C-/R2, c:SimpleMessage C4/R2, m:Action C4/R4, m:BeginCast C2/ |
| 2051 Rejuvenation of Spirit | FAIL | [start] c:Action C2/R-, c:BeginCast C1/R1, m:BeginCast C1/R1 |
| 3729 Turgur's Swarm | FAIL | c:Action C2/R2, c:BeginCast C1/R1, c:Damage C1/R1, c:SkillUpdate C1/R-, c:TargetHoTT C1/R1, m:Action C1/R1, m:BeginCast C1/R1, m:Damage C1/R1 |
| 3730 Silent Presence | FAIL | c:Action C4/R4, c:BeginCast C2/R2, c:Buff C2/R2, c:BuffCreate C5/R5, c:Damage C2/R2, c:SkillUpdate C1/R-, c:SpawnAppearance C3/R3, m:Action C2/R2, m:BeginCast C |
| 3816 Companion's Relocation | FAIL | c:Buff C2/R2, c:BuffCreate C3/R3, c:SpawnAppearance C1/R1, m:SpawnAppearance C1/R1 |
| 5000 Glyph of Courage | FAIL | c:AAAction C-/R1, c:Action C-/R2, c:BeginCast C-/R1, c:Buff C-/R2, c:BuffCreate C-/R4, c:ColoredText C-/R1, c:Damage C-/R1, c:ManaChange C-/R1, c:MemorizeSpell  |
| 5002 Glyph of Stored Life | pass |  |
| 5003 Glyph of Frantic Infusion | pass |  |
| 5004 Glyph of Angry Thoughts | pass |  |
| 7003 Forceful Rejuvenation | FAIL | c:Action C2/R2, c:BeginCast C1/R1, c:Damage C1/R1, m:Action C1/R1, m:BeginCast C1/R1, m:Damage C1/R1 |
| 7016 Glyph of the Master | FAIL | c:SpecialMesg C2/R2 |
| 7017 Glyph of Lost Secrets | FAIL | c:SpecialMesg C2/R2 |
| 7018 Glyph of Genari Might | pass |  |
| 7019 Glyph of the Cataclysm | pass |  |
| 9503 Group Shrink | FAIL | c:Action C4/R4, c:BeginCast C1/R1, c:ChangeSize C2/R2, c:Damage C2/R2, m:Action C3/R3, m:BeginCast C1/R1, m:ChangeSize C2/R2, m:Damage C2/R2 |
| 9504 Inconspicuous Totem | pass |  |
| 638 Crippling Apparition | FAIL | c:AAAction C10/R1, c:Action C13/R24, c:AltCurrency C1/R-, c:Animation C1/R19, c:BeginCast C1/R1, c:Buff C2/R-, c:BuffCreate C5/R-, c:CancelTrade C2/R-, c:Change |

## Necromancer: 8 of 61 identical

| AA | result | difference |
|---|---|---|
| pet spell 338 | FAIL | c:PetBuffWindow C-/R1, c:TargetHoTT C2/R1, c:ZoneEntry C1/R1, m:ZoneEntry C1/R1 |
| 35 Mass Group Buff | pass |  |
| 37 Innate Invis to Undead | pass |  |
| 58 Mend Companion | pass |  |
| 69 Dead Mesmerization | FAIL | c:Action C5/R7, c:SimpleMessage C1/R-, m:Action C5/R7 |
| 70 Fear Storm | FAIL | [oracle] c:AAAction C-/R1, c:AAExpUpdate C-/R1, c:Action C-/R5, c:Animation C-/R7, c:BuffCreate C-/R1, c:CancelTrade C-/R2, c:ClientReady C-/R1, c:CompletedTasks C-/R1,  |
| 71 Flesh to Bone | FAIL | [oracle] c:AAAction C-/R1, c:Action C-/R2, c:BeginCast C-/R1, c:Damage C-/R1, c:ManaChange C-/R1, c:MemorizeSpell C-/R1, c:SpecialMesg C-/R2, m:Action C-/R1, m:BeginCast |
| 175 Wake the Dead | FAIL | [oracle] c:AAAction C-/R1, c:Action C-/R2, c:Animation C-/R1, c:BeginCast C-/R1, c:Damage C-/R4, c:ManaChange C-/R1, c:MemorizeSpell C-/R1, c:PlayerStateAdd C-/R1, c:Res |
| 176 Suspended Minion | FAIL | [oracle] c:AAAction C-/R2, c:Action C-/R4, c:Animation C-/R5, c:BeginCast C-/R2, c:Damage C-/R11, c:ManaChange C-/R2, c:MemorizeSpell C-/R2, m:Action C-/R2, m:Animation  |
| 346 Unknown AA 15771 | FAIL | [oracle] c:Animation C-/R3, c:Damage C-/R4, m:Animation C-/R3, m:Damage C-/R4 |
| 428 Death Peace | FAIL | [oracle] c:AAAction C-/R1, c:Action C-/R2, c:Animation C-/R2, c:BeginCast C-/R1, c:Damage C-/R3, c:ManaChange C-/R1, c:MemorizeSpell C-/R1, c:RestState C-/R2, c:SpecialM |
| 430 Mercurial Torment | FAIL | [oracle] c:AAAction C-/R1, c:Action C-/R2, c:Animation C-/R1, c:BeginCast C-/R1, c:BuffCreate C-/R1, c:Damage C-/R2, c:ManaChange C-/R1, c:MemorizeSpell C-/R1, c:SkillUp |
| 431 Pestilent Paralysis | FAIL | [oracle] c:AAAction C-/R1, c:Action C-/R2, c:Animation C-/R2, c:BeginCast C-/R1, c:Damage C-/R5, c:ManaChange C-/R1, c:MemorizeSpell C-/R1, c:SpecialMesg C-/R1, m:Action |
| 433 Embalmer's Carapace | FAIL | [oracle] c:AAAction C-/R1, c:Action C-/R2, c:Animation C-/R2, c:BeginCast C-/R1, c:BuffCreate C-/R1, c:Damage C-/R4, c:ManaChange C-/R1, c:MemorizeSpell C-/R1, c:Special |
| 500 Silent Casting | FAIL | [oracle] c:AAAction C-/R1, c:Action C-/R2, c:Animation C-/R3, c:BeginCast C-/R1, c:BuffCreate C-/R1, c:Damage C-/R7, c:ManaChange C-/R1, c:MemorizeSpell C-/R1, c:Special |
| 524 Blood Magic | FAIL | [oracle] c:AAAction C-/R1, c:Action C-/R2, c:Animation C-/R4, c:BeginCast C-/R1, c:BuffCreate C-/R1, c:Damage C-/R8, c:ManaChange C-/R1, c:MemorizeSpell C-/R1, c:Special |
| 531 Cloak of Shadows | FAIL | [oracle] c:AAAction C-/R1, c:Action C-/R2, c:Animation C-/R1, c:BeginCast C-/R1, c:BuffCreate C-/R1, c:Damage C-/R3, c:ManaChange C-/R1, c:MemorizeSpell C-/R1, c:SpawnAp |
| 533 Unknown AA 16016 | FAIL | [oracle] c:Animation C-/R2, c:Damage C-/R3, c:DeleteSpawn C-/R1, m:Animation C-/R2, m:Damage C-/R3, m:DeleteSpawn C-/R1 |
| 547 Unknown AA 16081 | FAIL | [oracle] c:Action C-/R2, c:Buff C-/R2, c:BuffCreate C-/R4, c:ColoredText C-/R1, c:Damage C-/R1, m:Action C-/R1, m:Damage C-/R1 |
| 585 Glyph of Dragon Scales | FAIL | [oracle] c:AAAction C-/R1, c:Action C-/R2, c:BeginCast C-/R1, c:BuffCreate C-/R1, c:Damage C-/R1, c:ManaChange C-/R1, c:MemorizeSpell C-/R1, c:RespondAA C-/R1, m:Action  |
| 586 Glyph of Indeterminable Reward | FAIL | [oracle] c:FormattedMessage C-/R2, c:SpecialMesg C-/R2 |
| 587 Glyph of Arcane Secrets | FAIL | [oracle] c:AAAction C-/R1, c:AAExpUpdate C-/R1, c:Action C-/R2, c:BeginCast C-/R1, c:Buff C-/R10, c:BuffCreate C-/R17, c:CancelTrade C-/R2, c:ClientReady C-/R1, c:Colore |
| 588 Glyph of Draconic Potential | FAIL | [oracle] c:SpecialMesg C-/R2 |
| 589 Glyph of Destruction | FAIL | [oracle] c:SpecialMesg C-/R2 |
| 629 Gathering Dusk | FAIL | [oracle] c:AAAction C-/R1, c:Action C-/R2, c:BeginCast C-/R1, c:Damage C-/R1, c:ManaChange C-/R1, c:MemorizeSpell C-/R1, c:PlayerStateAdd C-/R1, c:RestState C-/R1, c:Spe |
| 676 Convergence | FAIL | [oracle] c:AAAction C-/R2, c:BeginCast C-/R2, c:FormattedMessage C-/R2, c:InterruptCast C-/R2, c:ManaChange C-/R2, c:SimpleMessage C-/R4, m:BeginCast C-/R2, m:InterruptC |
| 677 Gift of Deathly Resolve | FAIL | [oracle] c:AAAction C-/R1, c:Action C-/R3, c:BeginCast C-/R1, c:BuffCreate C-/R1, c:Damage C-/R1, c:FormattedMessage C-/R1, c:ManaChange C-/R1, c:MemorizeSpell C-/R1, c: |
| 679 Unknown AA 16083 | pass |  |
| 756 Enlightened Focus of Arcanum | FAIL | [oracle] c:AAAction C-/R1, c:Action C-/R2, c:BeginCast C-/R1, c:BuffCreate C-/R1, c:Damage C-/R1, c:ManaChange C-/R1, c:MemorizeSpell C-/R1, c:SpecialMesg C-/R1, m:Actio |
| 773 Death's Effigy | FAIL | [oracle] c:AAAction C-/R1, c:Action C-/R2, c:BeginCast C-/R1, c:Damage C-/R1, c:ManaChange C-/R1, c:MemorizeSpell C-/R1, c:PlayerStateRemove C-/R1, c:RestState C-/R1, c: |
| 821 Harmshield | FAIL | [oracle] c:AAAction C-/R1, c:Action C-/R2, c:BeginCast C-/R1, c:BuffCreate C-/R1, c:Damage C-/R2, c:ManaChange C-/R1, c:MemorizeSpell C-/R1, c:SpawnAppearance C-/R1, c:S |
| 826 Encroaching Darkness | pass |  |
| 901 Whisperwind | pass |  |
| 933 Improved Death Peace | FAIL | [oracle] c:Buff C-/R2, c:BuffCreate C-/R3, c:ColoredText C-/R1 |
| 992 Tranquil Blessings | FAIL | [oracle] c:AAAction C-/R1, c:Action C-/R2, c:BeginCast C-/R1, c:Damage C-/R1, c:ManaChange C-/R1, c:MemorizeSpell C-/R1, c:SimpleMessage C-/R1, c:SpecialMesg C-/R1, m:Ac |
| 1211 Focus of Arcanum | FAIL | [oracle] c:Buff C-/R2, c:BuffCreate C-/R3, c:ColoredText C-/R1, c:SpecialMesg C-/R2 |
| 1212 Group Perfected Invisibility to Undead | FAIL | [oracle] c:AAAction C-/R1, c:Action C-/R3, c:BeginCast C-/R1, c:BuffCreate C-/R1, c:Damage C-/R1, c:ManaChange C-/R1, c:MemorizeSpell C-/R1, c:SimpleMessage C-/R1, c:Ski |
| 1215 Summon Companion | FAIL | [oracle] c:AAAction C-/R1, c:Action C-/R2, c:BeginCast C-/R1, c:Buff C-/R2, c:BuffCreate C-/R3, c:ColoredText C-/R1, c:Damage C-/R1, c:ManaChange C-/R1, c:MemorizeSpell  |
| 1390 Fundament: First Spire of Necromancy | FAIL | [oracle] c:AAAction C-/R1, c:Action C-/R2, c:BeginCast C-/R1, c:BuffCreate C-/R1, c:Damage C-/R1, c:ManaChange C-/R1, c:MemorizeSpell C-/R1, c:SpecialMesg C-/R1, m:Actio |
| 1391 Fundament: Second Spire of Necromancy | FAIL | [oracle] c:SpecialMesg C-/R2 |
| 1392 Fundament: Third Spire of Necromancy | FAIL | [oracle] c:SpecialMesg C-/R2 |
| 1505 Unknown AA 16103 | FAIL | [oracle] c:AAAction C-/R1, c:Action C-/R2, c:BeginCast C-/R1, c:BuffCreate C-/R1, c:ManaChange C-/R1, c:MemorizeSpell C-/R1, c:SpecialMesg C-/R1, m:Action C-/R1, m:Begin |
| 1580 Divine Companion Aura | pass |  |
| 1668 Acute Focus of Arcanum | FAIL | [oracle] c:SpecialMesg C-/R2 |
| 2709 Perfected Dead Man Floating | FAIL | [oracle] c:SimpleMessage C-/R2 |
| 3816 Companion's Relocation | pass |  |
| 5000 Glyph of Courage | FAIL | [oracle] c:SpecialMesg C-/R2 |
| 5002 Glyph of Stored Life | FAIL | [oracle] c:Buff C-/R2, c:BuffCreate C-/R3, c:ColoredText C-/R1, c:SpecialMesg C-/R2 |
| 5003 Glyph of Frantic Infusion | FAIL | [oracle] c:SpecialMesg C-/R3 |
| 5004 Glyph of Angry Thoughts | FAIL | [oracle] c:SpecialMesg C-/R2 |
| 7002 Summon Remains | FAIL | [oracle] c:AAAction C-/R1, c:Action C-/R2, c:BeginCast C-/R1, c:Damage C-/R1, c:ManaChange C-/R1, c:MemorizeSpell C-/R1, c:SpecialMesg C-/R2, m:Action C-/R2, m:BeginCast |
| 7003 Forceful Rejuvenation | FAIL | [oracle] c:AAAction C-/R1, c:Action C-/R2, c:BeginCast C-/R1, c:Damage C-/R1, c:ManaChange C-/R1, c:MemorizeSpell C-/R1, c:SpecialMesg C-/R1, m:Action C-/R1, m:BeginCast |
| 7016 Glyph of the Master | FAIL | [oracle] c:Buff C-/R2, c:BuffCreate C-/R3, c:ColoredText C-/R1, c:SpecialMesg C-/R2 |
| 7017 Glyph of Lost Secrets | FAIL | [oracle] c:SpecialMesg C-/R2 |
| 7018 Glyph of Genari Might | FAIL | [oracle] c:SpecialMesg C-/R2 |
| 7019 Glyph of the Cataclysm | FAIL | [oracle] c:SpecialMesg C-/R2 |
| 7698 Dead Man Floating | FAIL | [oracle] c:Buff C-/R2, c:BuffCreate C-/R3, c:ColoredText C-/R1, c:SimpleMessage C-/R2 |
| 7703 Death Bloom | FAIL | [oracle] c:AAAction C-/R2, c:Action C-/R4, c:BeginCast C-/R2, c:Buff C-/R4, c:BuffCreate C-/R8, c:CancelTrade C-/R2, c:ColoredText C-/R2, c:Death C-/R1, c:ManaChange C-/ |
| 9102 Sense the Dead | FAIL | [oracle] c:AAAction C-/R2, c:AAExpUpdate C-/R1, c:Action C-/R2, c:BeginCast C-/R2, c:Buff C-/R2, c:BuffCreate C-/R4, c:CancelTrade C-/R2, c:ClientReady C-/R1, c:ColoredT |
| 68 Life Burn | FAIL | [oracle] c:AAAction C-/R1, c:Action C-/R4, c:BeginCast C-/R1, c:BuffCreate C-/R1, c:Damage C-/R2, c:FormattedMessage C-/R2, c:ManaChange C-/R1, c:MemorizeSpell C-/R1, c: |
| 318 Dire Charm | FAIL | [oracle] c:FormattedMessage C-/R3, c:InterruptCast C-/R2, c:ManaChange C-/R2, m:FormattedMessage C-/R3, m:InterruptCast C-/R2 |

## Wizard: 34 of 55 identical

| AA | result | difference |
|---|---|---|
| pet spell 1722 | FAIL | c:BeginCast C2/R1, c:PetCommandState C10/R1, c:TargetHoTT C2/R1, m:BeginCast C2/R1 |
| 117 Strong Root | pass |  |
| 208 Call of Xuzl | pass |  |
| 280 Group Perfected Invisibility to Undead | pass |  |
| 291 Perfected Invisibility to Undead | FAIL | c:SpecialMesg C2/R2 |
| 303 Ro's Flaming Familiar | FAIL | c:PetBuffWindow C-/R1 |
| 304 E'ci's Icy Familiar | pass |  |
| 305 Druzzil's Mystical Familiar | pass |  |
| 308 Frenzied Devastation | FAIL | c:BuffCreate C2/R1 |
| 346 Unknown AA 15771 | FAIL | c:Buff C1/R- |
| 365 A Hole In Space | pass |  |
| 491 Atol's Unresistable Shackles | pass |  |
| 492 Dimensional Shield | FAIL | c:Buff C1/R-, c:BuffCreate C2/R1 |
| 493 Improved Sustained Destruction | pass |  |
| 500 Silent Casting | FAIL | c:BuffCreate C1/R1, c:ManaChange C1/R3, c:TargetBuffs C1/R1 |
| 512 Translocational Anchor | pass |  |
| 547 Unknown AA 16081 | pass |  |
| 565 Mana Burn | pass |  |
| 585 Glyph of Dragon Scales | FAIL | c:BuffCreate C1/R1, c:RespondAA C1/R1, c:TargetBuffs C1/R1 |
| 586 Glyph of Indeterminable Reward | pass |  |
| 587 Glyph of Arcane Secrets | pass |  |
| 588 Glyph of Draconic Potential | pass |  |
| 589 Glyph of Destruction | pass |  |
| 625 Volatile Mana Blaze | FAIL | c:BuffCreate C3/R3 |
| 639 Dimensional Instability | FAIL | c:AAAction C1/R2, c:Action C4/R8, c:BeginCast C1/R2, c:Buff C2/R4, c:BuffCreate C4/R8, c:ColoredText C1/R2, c:Damage C2/R4, c:ManaChange C1/R2, c:MemorizeSpell  |
| 678 Unknown AA 16082 | FAIL | c:Buff C4/R2, c:BuffCreate C7/R4, c:ColoredText C2/R1, c:TargetBuffs C3/R2 |
| 679 Unknown AA 16083 | FAIL | c:Action C-/R2, c:Buff C2/R4, c:BuffCreate C3/R6, c:ColoredText C1/R2, c:Damage C-/R1, c:SpecialMesg C1/R-, m:Action C-/R1, m:Damage C-/R1 |
| 756 Enlightened Focus of Arcanum | FAIL | c:Buff C2/R-, c:BuffCreate C4/R1, c:ColoredText C1/R-, c:TargetBuffs C2/R1 |
| 793 Mana Blast | pass |  |
| 794 Mana Blaze | pass |  |
| 839 Unknown AA 16360 | pass |  |
| 851 Unknown AA 16369 | pass |  |
| 881 Unknown AA 16395 | pass |  |
| 1155 Atol's Shackles | pass |  |
| 1202 Perfected Levitation | FAIL | c:BuffCreate C1/R1, c:SkillUpdate C-/R1, c:SpawnAppearance C-/R1, c:TargetBuffs C1/R1 |
| 1210 Group Perfected Invisibility | FAIL | c:BuffCreate C1/R1, c:ManaChange C1/R3, c:TargetBuffs C1/R1 |
| 1211 Focus of Arcanum | pass |  |
| 1350 Fundament: First Spire of Arcanum | FAIL | c:BuffCreate C4/R4, c:TargetBuffs C2/R2 |
| 1351 Fundament: Second Spire of Arcanum | pass |  |
| 1352 Fundament: Third Spire of Arcanum | pass |  |
| 1666 Group Perfected Levitation | FAIL | c:BuffCreate C1/R1, c:SkillUpdate C-/R1, c:SpawnAppearance C-/R1, c:TargetBuffs C1/R1 |
| 1668 Acute Focus of Arcanum | pass |  |
| 3812 Perfected Invisibility | FAIL | c:BuffCreate C1/R1, c:TargetBuffs C1/R1 |
| 5000 Glyph of Courage | pass |  |
| 5002 Glyph of Stored Life | pass |  |
| 5004 Glyph of Angry Thoughts | pass |  |
| 6106 Sustained Destruction | pass |  |
| 7003 Forceful Rejuvenation | FAIL | c:BuffCreate C3/R3, c:TargetBuffs C1/R1 |
| 7016 Glyph of the Master | pass |  |
| 7017 Glyph of Lost Secrets | pass |  |
| 7018 Glyph of Genari Might | pass |  |
| 7019 Glyph of the Cataclysm | pass |  |
| 8801 Aspect of Zomm | FAIL | c:Buff C-/R4, c:BuffCreate C1/R7, c:ColoredText C-/R2, c:TargetBuffs C1/R3 |
| 9701 Netherstep | FAIL | c:Buff C4/R2, c:BuffCreate C6/R3, c:ColoredText C2/R1, c:TargetBuffs C2/R1 |
| 9702 Beam of Displacement | pass |  |

## Magician: 32 of 56 identical

| AA | result | difference |
|---|---|---|
| pet spell 315 | FAIL | c:PetBuffWindow C-/R1, c:TargetHoTT C2/R1, c:ZoneEntry C1/R1, m:ZoneEntry C1/R1 |
| 35 Mass Group Buff | pass |  |
| 58 Mend Companion | pass |  |
| 174 Servant of Ro | pass |  |
| 176 Suspended Minion | FAIL | c:FormattedMessage C2/R2, c:PetBuffWindow C1/R2, c:PetCommandState C10/R9, c:ZoneEntry C1/R1, m:ZoneEntry C1/R1 |
| 280 Group Perfected Invisibility to Undead | FAIL | c:SkillUpdate C1/R- |
| 291 Perfected Invisibility to Undead | FAIL | c:SpecialMesg C2/R2 |
| 346 Unknown AA 15771 | pass |  |
| 492 Dimensional Shield | FAIL | c:Buff C3/R2, c:BuffCreate C5/R4 |
| 500 Silent Casting | pass |  |
| 543 Diminutive Companion | FAIL | c:ChangeSize C2/R2, c:SkillUpdate C1/R-, m:ChangeSize C2/R2 |
| 547 Unknown AA 16081 | pass |  |
| 585 Glyph of Dragon Scales | FAIL | c:RespondAA C1/R1 |
| 586 Glyph of Indeterminable Reward | pass |  |
| 587 Glyph of Arcane Secrets | pass |  |
| 588 Glyph of Draconic Potential | pass |  |
| 589 Glyph of Destruction | pass |  |
| 596 Small Modulation Shard | FAIL | c:Action C4/R6, c:Damage C2/R3, c:FormattedMessage C-/R1, c:ItemPacket C1/R1, c:SkillUpdate C-/R1, m:Action C3/R4, m:Damage C2/R3, m:ItemPacket C1/R1 |
| 597 Medium Modulation Shard | pass |  |
| 598 Large Modulation Shard | FAIL | c:Action C4/R6, c:Damage C2/R3, c:FormattedMessage C1/R2, c:SkillUpdate C-/R1, m:Action C3/R4, m:Damage C2/R3 |
| 603 Shield of the Elements | pass |  |
| 639 Dimensional Instability | FAIL | c:AAAction C1/R2, c:Action C4/R8, c:BeginCast C1/R2, c:Buff C2/R4, c:BuffCreate C4/R8, c:ColoredText C1/R2, c:Damage C2/R4, c:ManaChange C1/R2, c:MemorizeSpell  |
| 679 Unknown AA 16083 | FAIL | c:Action C6/R4, c:Buff C6/R4, c:BuffCreate C10/R7, c:ColoredText C3/R2, c:Damage C3/R2, m:Action C3/R2, m:Damage C3/R2 |
| 756 Enlightened Focus of Arcanum | FAIL | c:Buff C2/R-, c:BuffCreate C4/R1, c:ColoredText C1/R-, c:TargetBuffs C2/R1 |
| 784 Heart of Flames | pass |  |
| 785 Heart of Vapor | pass |  |
| 786 Heart of Ice | pass |  |
| 787 Heart of Stone | pass |  |
| 852 Unknown AA 16370 | pass |  |
| 992 Tranquil Blessings | pass |  |
| 1202 Perfected Levitation | FAIL | c:SkillUpdate C1/R-, c:SpawnAppearance C-/R1 |
| 1210 Group Perfected Invisibility | pass |  |
| 1211 Focus of Arcanum | pass |  |
| 1215 Summon Companion | FAIL | c:SkillUpdate C-/R1, c:SpawnAppearance C3/R2, m:SpawnAppearance C3/R2 |
| 1370 Fundament: First Spire of the Elements | pass |  |
| 1371 Fundament: Second Spire of the Elements | pass |  |
| 1372 Fundament: Third Spire of the Elements | FAIL | c:FormattedMessage C-/R1, c:PetBuffWindow C-/R1 |
| 1580 Divine Companion Aura | FAIL | c:SkillUpdate C-/R1 |
| 1666 Group Perfected Levitation | FAIL | c:SpawnAppearance C-/R1 |
| 1668 Acute Focus of Arcanum | pass |  |
| 2061 Cloak of Shadows | FAIL | c:FormattedMessage C-/R1, c:PetBuffWindow C-/R1, c:SpawnAppearance C2/R1, m:SpawnAppearance C2/R1 |
| 3812 Perfected Invisibility | FAIL | c:FormattedMessage C1/R-, c:PetBuffWindow C1/R-, c:SkillUpdate C-/R1 |
| 3816 Companion's Relocation | FAIL | c:SkillUpdate C1/R- |
| 3841 Call Hither | FAIL | m:SpecialMesg C1/R- |
| 5000 Glyph of Courage | pass |  |
| 5002 Glyph of Stored Life | pass |  |
| 5003 Glyph of Frantic Infusion | pass |  |
| 5004 Glyph of Angry Thoughts | pass |  |
| 7003 Forceful Rejuvenation | pass |  |
| 7016 Glyph of the Master | pass |  |
| 7017 Glyph of Lost Secrets | pass |  |
| 7018 Glyph of Genari Might | pass |  |
| 7019 Glyph of the Cataclysm | pass |  |
| 7050 Call of the Hero | FAIL | c:DeleteSpawn C1/R2, c:GroupDisbandYou C1/R-, c:GroupLeadershipAAUpdate C1/R-, c:SpecialMesg C1/R2, c:XTargetResponse C5/R-, c:ZoneEntry C1/R1, m:AltCurrency C1 |
| 8341 Drape of Shadows | FAIL | c:SpawnAppearance C3/R1, c:TargetBuffs C-/R1, m:SpawnAppearance C3/R1 |
| 8801 Aspect of Zomm | FAIL | c:BuffCreate C1/R1, c:ManaChange C1/R2, c:SkillUpdate C1/R1, c:SpawnAppearance C-/R2, c:TargetBuffs C1/R1, m:SpawnAppearance C-/R2 |

## Enchanter: 26 of 50 identical

| AA | result | difference |
|---|---|---|
| pet spell 285 | FAIL | c:PetBuffWindow C-/R1, c:TargetHoTT C2/R1, c:ZoneEntry C1/R1, m:ZoneEntry C1/R1 |
| 35 Mass Group Buff | pass |  |
| 57 Gather Mana | pass |  |
| 176 Suspended Minion | FAIL | c:FormattedMessage C2/R2, c:PetBuffWindow C1/R2, c:PetCommandState C10/R9, c:ZoneEntry C1/R1, m:ZoneEntry C1/R1 |
| 217 Project Illusion | pass |  |
| 280 Group Perfected Invisibility to Undead | pass |  |
| 291 Perfected Invisibility to Undead | FAIL | c:SpecialMesg C2/R2 |
| 346 Unknown AA 15771 | pass |  |
| 409 Stasis | FAIL | c:PlayerStateAdd C-/R1, c:RestState C2/R1, c:TargetHoTT C-/R1, c:XTargetResponse C2/R1, m:PlayerStateAdd C-/R1, m:XTargetResponse C-/R1 |
| 492 Dimensional Shield | FAIL | c:Buff C1/R-, c:BuffCreate C2/R1, c:SkillUpdate C1/R- |
| 500 Silent Casting | pass |  |
| 547 Unknown AA 16081 | pass |  |
| 585 Glyph of Dragon Scales | FAIL | c:RespondAA C1/R1 |
| 586 Glyph of Indeterminable Reward | pass |  |
| 587 Glyph of Arcane Secrets | pass |  |
| 588 Glyph of Draconic Potential | pass |  |
| 589 Glyph of Destruction | pass |  |
| 639 Dimensional Instability | FAIL | c:AAAction C1/R2, c:Action C4/R8, c:BeginCast C1/R2, c:Buff C2/R4, c:BuffCreate C4/R8, c:ColoredText C1/R2, c:Damage C2/R4, c:ManaChange C1/R2, c:MemorizeSpell  |
| 679 Unknown AA 16083 | FAIL | c:Action C6/R4, c:Buff C6/R4, c:BuffCreate C10/R7, c:ColoredText C3/R2, c:Damage C3/R2, m:Action C3/R2, m:Damage C3/R2 |
| 756 Enlightened Focus of Arcanum | FAIL | c:Action C2/R4, c:Buff C-/R2, c:BuffCreate C1/R4, c:ColoredText C-/R1, c:Damage C1/R2, c:TargetBuffs C1/R2, m:Action C1/R2, m:Damage C1/R2 |
| 881 Unknown AA 16395 | pass |  |
| 992 Tranquil Blessings | FAIL | c:AAAction C1/R-, c:Action C2/R-, c:BeginCast C1/R-, c:Damage C1/R-, c:ManaChange C1/R-, c:MemorizeSpell C1/R-, c:SimpleMessage C1/R2, c:SpecialMesg C1/R-, m:Ac |
| 1120 Self Stasis | FAIL | c:AAAction C2/R2 |
| 1122 Phantasmal Opponent | FAIL | c:SkillUpdate C1/R- |
| 1202 Perfected Levitation | FAIL | c:BuffCreate C1/R1, c:SpawnAppearance C-/R1, c:TargetBuffs C1/R1 |
| 1210 Group Perfected Invisibility | FAIL | c:BuffCreate C1/R1, c:SkillUpdate C-/R1, c:TargetBuffs C1/R1 |
| 1211 Focus of Arcanum | pass |  |
| 1215 Summon Companion | FAIL | c:BuffCreate C6/R6, c:PlayerStateRemove C-/R1, c:RestState C-/R1, c:SkillUpdate C-/R1, c:SpawnAppearance C3/R2, c:TargetBuffs C1/R2, c:XTargetResponse C-/R1, m: |
| 1380 Fundament: First Spire of Enchantment | FAIL | c:Buff C1/R-, c:BuffCreate C2/R1, c:TargetBuffs C1/R1 |
| 1381 Fundament: Second Spire of Enchantment | pass |  |
| 1382 Fundament: Third Spire of Enchantment | FAIL | c:FormattedMessage C1/R1 |
| 1580 Divine Companion Aura | FAIL | c:SkillUpdate C1/R- |
| 1666 Group Perfected Levitation | FAIL | c:BuffCreate C1/R1, c:SpawnAppearance C-/R1, c:TargetBuffs C1/R1 |
| 1668 Acute Focus of Arcanum | pass |  |
| 2202 Illusions of Grandeur | FAIL | c:BuffCreate C1/R1, c:FormattedMessage C-/R1, c:PetBuffWindow C-/R1, c:TargetBuffs C1/R1 |
| 2206 Blanket of Forgetfulness | FAIL | c:Action C8/R8, c:Damage C2/R4, c:FormattedMessage C2/R1, c:PetBuffWindow C1/R-, c:SimpleMessage C4/R-, c:SpecialMesg C2/R5, m:Action C7/R5, m:Damage C2/R4, m:S |
| 3551 Beguiler's Directed Banishment | pass |  |
| 3812 Perfected Invisibility | FAIL | c:BuffCreate C1/R1, c:SkillUpdate C-/R1, c:TargetBuffs C1/R1 |
| 3816 Companion's Relocation | FAIL | c:BuffCreate C3/R3, c:TargetBuffs C1/R1 |
| 5000 Glyph of Courage | pass |  |
| 5002 Glyph of Stored Life | pass |  |
| 5003 Glyph of Frantic Infusion | pass |  |
| 5004 Glyph of Angry Thoughts | FAIL | c:BuffCreate C3/R3, c:TargetBuffs C1/R1 |
| 7003 Forceful Rejuvenation | pass |  |
| 7016 Glyph of the Master | pass |  |
| 7017 Glyph of Lost Secrets | pass |  |
| 7018 Glyph of Genari Might | pass |  |
| 7019 Glyph of the Cataclysm | pass |  |
| 8702 Friendly Stasis | pass |  |
| 46 Dire Charm | pass |  |

## Beastlord (non-melee AAs): 28 of 34 identical

| AA | result | difference |
|---|---|---|
| 35 Mass Group Buff | pass |  |
| 58 Mend Companion | pass |  |
| 126 Hobble of Spirits | pass |  |
| 176 Suspended Minion | pass |  |
| 240 Cheetah's Pounce | FAIL | c:SkillUpdate C-/R1 |
| 346 Unknown AA 15771 | pass |  |
| 543 Diminutive Companion | pass |  |
| 585 Glyph of Dragon Scales | FAIL | c:RespondAA C1/R1 |
| 586 Glyph of Indeterminable Reward | pass |  |
| 587 Glyph of Arcane Secrets | pass |  |
| 588 Glyph of Draconic Potential | pass |  |
| 589 Glyph of Destruction | pass |  |
| 980 Natural Invisibility | pass |  |
| 992 Tranquil Blessings | pass |  |
| 1202 Perfected Levitation | FAIL | c:SkillUpdate C1/R-, c:SpawnAppearance C1/R2 |
| 1215 Summon Companion | FAIL | c:SimpleMessage C1/R-, c:SkillUpdate C1/R- |
| 1240 Frenzied Swipes | FAIL | c:SkillUpdate C1/R-, c:SpecialMesg C2/R1 |
| 1430 Fundament: First Spire of the Savage Lord | pass |  |
| 1431 Fundament: Second Spire of the Savage Lord | pass |  |
| 1432 Fundament: Third Spire of the Savage Lord | pass |  |
| 1580 Divine Companion Aura | pass |  |
| 1666 Group Perfected Levitation | FAIL | c:SkillUpdate C1/R-, c:SpawnAppearance C-/R1 |
| 3816 Companion's Relocation | pass |  |
| 5000 Glyph of Courage | pass |  |
| 5002 Glyph of Stored Life | pass |  |
| 5003 Glyph of Frantic Infusion | pass |  |
| 5004 Glyph of Angry Thoughts | pass |  |
| 7003 Forceful Rejuvenation | pass |  |
| 7016 Glyph of the Master | pass |  |
| 7017 Glyph of Lost Secrets | pass |  |
| 7018 Glyph of Genari Might | pass |  |
| 7019 Glyph of the Cataclysm | pass |  |
| 7025 Group Shrink | pass |  |
| 8301 Improved Natural Invisibility | pass |  |
