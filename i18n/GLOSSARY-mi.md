# Pogue in te reo Māori: glossary and conventions (mi)

Every string in i18n/mi.po follows this list: one term per concept. Pass 1 (first translation); pass 2 (review)
checked the [check] terms against the sources below and changed the ones Microsoft's Māori Windows has an attested
term for. Terms still marked **[check]** have no attested term (a coinage) and should be looked at by a native speaker.

Sources, abbreviated in the tables:
- **TA**: Te Aka Māori Dictionary (maoridictionary.co.nz), the headwords and glosses as published (looked up for this list).
- **TTW**: Te Taura Whiri i te Reo Māori's terminology (Te Matatiki, the Kupu o te Rā lists), the source of most of
  TA's computing headwords (rorohiko, taupānga, kōnae, tikiake, tāuta, papapātuhi, papamahi ...).
- **MS**: Microsoft's te reo Māori Windows/Office language packs (Windows 7 LIP onward; the mi-NZ download pages use
  "Tikiake", "tāuta") and the Microsoft Terminology Collection's mi-NZ terms as widely used in NZ schools' software.
- **Taiuru**: Karaitiana Taiuru, *A Dictionary of Māori Computer and Social Media Terms*, ed. 3 (2016), which lists
  each term with where it is used: Microsoft (the Microsoft Language Portal, i.e. Windows/Office mi-NZ), 2Degrees
  Mobile, Moodle, Linux. "MS (Taiuru)" below = a Microsoft string found there.
- **MS (MT)**: the Microsoft Terminology Collection's mi-NZ entries as reproduced by Multitran (comp., MS).
- **G**: Google's Māori interface (Google Search/Android "Te Reo Māori").
- **own**: a phrase made for Pogue from TA words, where no established term was found (explained in the row).

## Conventions

### Spelling
- Macrons always: ā ē ī ō ū (and Ā Ē Ī Ō Ū). Never doubled vowels (Waikato-style "aa"), never a missing macron.
  Check words that differ only by the macron: kēmu (game), tāuta (install), tīmata (start), kōnae (file), kōpaki
  (folder), kōwhiri (choose), pātuhi (key), pātene (button), wātea (free/available), whārangi (page), hōtaka (program).
- Loanwords keep Māori spelling (kēmu, kāmera, meneti, hāora), brand and product names stay as they are
  (Pogue, wine-pogue, Wine, Proton, DOSBox-X, Steam, Lutris, Heroic, Bottles, GOG, Xbox, Microsoft Store, UWP,
  DirectX, Vulkan, DXVK ...). Keycap names stay in English as printed on keys (Esc, Ctrl, Alt, Shift, Tab, Enter,
  Home, End, Page Up, Insert, Caps Lock, Num Lock, Backspace, F11) and controller letters (A, B, X, Y, L3, R3).
  "Space" is not printed on the key and is translated (Mokowā, TA "pātuhi mokowā" = space bar).

### Sentence structure
- Verb first (VSO): "Kua tāutahia a {title}." (= "{title} is installed."), "Kāore i taea te tikiake i ..." for
  "couldn't download ...". English word order is not kept.
- Tense/aspect particles: "kua" for done states (Kua oti, Kua tāutahia), "e ... ana" for progress lines
  ("E tāuta ana i a {title}" = "Installing {title}"), "ka" for what will happen, "kāore i/kāore anō kia" for
  negatives (past / not yet).
- Errors that start lower case in English (they are put inside other sentences, after "{title}: ") also start lower
  case in Māori: "kāore i taea te ...".

### Buttons and commands (imperatives)
One convention, the one Māori software (MS, G) uses:
- **A one-word button or menu item with no object: the bare verb** (the dictionary form), as MS does:
  Tāuta (Install), Tiaki (Save), Muku (Delete), Whakakore (Cancel), Kati (Close), Tīmata (Start),
  Tākaro (Play), Whakahou (Update), Tikiake (Download), Tango (Remove), Tārua (Copy), Rapu (Search).
- **A command with an object: the passive imperative** (the grammatical rule for transitive commands):
  "Tāutahia a {name}", "Mukua te kōpaki", "Tangohia i Steam", "Kōwhiria he kōpaki", "Whakamahia mō tēnei kēmu".
  Passives used (TA's suffixes): tāuta → tāutahia; tikiake → tikiakehia; whakahou → whakahoungia; muku → mukua;
  whakakore → whakakorea; tiaki → tiakina; kati → katia; huaki → huakina; tango → tangohia; tāpiri → tāpirihia;
  tārua → tāruatia; kōwhiri → kōwhiria; rapu → rapua; tuku → tukua; whakamahi → whakamahia; whakaatu →
  whakaaturia; huna → hunaia; whakarite → whakaritea; whakarewa → whakarewahia; whakahaere → whakahaerehia;
  kaweake → kaweakehia; kawemai → kawemaihia; tapa → tapaina; wetewete → wetekina; tākai → tākaia; tiro → tirohia;
  whakaū → whakaūngia; whakarārangi → whakarārangitia; tuhi → tuhia; pānui → pānuitia; hono → honoa.
- Checkbox labels (an option that is on or off) follow the same two rules as buttons (pass 3 made them one
  pattern; most already were): with an object the passive, "Whakaaturia te mokatere tāpare", "Mukua hoki ōna
  tiakinga", "Tāutahia aunoatia ngā whakahoutanga o wine-pogue" (automatically → aunoatia after a passive, as
  "ka whakahoungia aunoatia"); without one the bare verb, "Tīmata ki tētahi matapihi", "Tukutahi ki te mata";
  or a noun phrase, "Tāpa hohe", "Matapihi waea".
- Section headings and tab names that are one plural noun stay bare, without ngā (Putanga, Kōnae, Pokatata,
  Whakaaetanga, Whakahoutanga); a heading joining two nouns has ngā/te on both ("Ngā whakahoutanga me ngā
  pūrongo", "Te puna me te tākaro").
- "Not yet": always "kāore anō kia [verb] a X" (Kāore anō kia tāutahia a wine-pogue, Kāore anō kia weto a
  Windows), never "kāore anō a X kia ...". "At the same time / together": "i te wā kotahi".
- Progress lines (title of a running job): "E ... ana": "E tikiake ana i a {name}".
- Ellipsis "…" kept where English has it (the button opens a dialog).
- Lists of a Store app's capabilities and Xbox Live privileges (what an app "may do") are written as nominalised
  verbs with "Te": "Te whakamahi i te kāmera", "Te pānui i ō hoapā", "Te hono atu ki ngā rōpū", so they read as
  abilities, not as orders to the player.
- Questions before removing something: "Me tango a {title}?" (= should {title} be removed?).
- Errors: "kāore i taea te ..." (couldn't ...), "kāore i tutuki ..." (... failed), "kāore anō kia tāutahia a X"
  (X isn't installed), "ehara ... i te ..." (isn't a ...).

### Address
- The player is "koe" (singular, friendly), as MS/G software does; possessives tō/tāu (singular): "tō puna",
  "āu kēmu", "tō rorohiko", "tō ingoa", "ō tautuhinga".
- Possession: "o" for the parts and belongings of a game/app/program (inanimate possessor): "ngā tiakinga o {title}",
  "te kōpaki o te kēmu", "te ata o te hōtaka". "a/ā" for what the player owns or makes: "āu kēmu", "āu kōnae".

### {placeholders} and particles
- {title}, {name}, {game}, {launcher} (a game's or program's name) are treated as proper names:
  - as subject after the verb, or as object after "i", with the personal article **a**: "Kua tāutahia a {title}"
    (subject), "E tāuta ana i a {title}" (object). Possessor "o {title}", "mō {title}" (for), "ki a {title}" (to).
  - Where a location inside it is meant, a head noun is used instead: "i roto i te kēmu {title}".
  - Never "te {title}".
- {folder}, {file}, {prefix}, {path} (paths) get a head noun so the particle is natural:
  "te kōpaki {folder}", "te kōnae {file}", "te kuhimua {prefix}". After i/ki: "ki te kōpaki {folder}".
- {n} counts: alone, number before the noun, as Māori UI counters do ("{n} kēmu"); in a sentence, "te kēmu ({n})" for one and "ngā kēmu e {n}" for more (msgstr[0] / msgstr[1]), as the file does throughout.
- {e}, {error}, {why} (an error text) after a colon, as in English.
- Units stay: B, KB, MB, GB, TB, km, m. Time: hāora (hour), meneti (minute), rā (day).

### Plurals (Plural-Forms: nplurals=2; plural=(n > 1);)
- Māori marks number on the determiner, not the noun: te (one) / ngā (more); tēnei/ēnei, tērā/ērā, tōna/ōna,
  tō/ō. msgstr[0] (n = 0 or 1) uses te/tēnei/tōna; msgstr[1] uses ngā/ēnei/ōna. Where a sentence has no
  determiner the two forms can be the same.
- A few nouns lengthen a vowel in the plural (tangata → tāngata, wahine → wāhine, tamaiti → tamariki); none of
  them occurs in Pogue's text except "kaitākaro" (player), which does not change.

### Loanwords
- An established Māori term is preferred over a transliteration (rorohiko not "kamupūta", kōnae not "pūkete
  kōnae"), unless the transliteration is itself the established word (kēmu, kāmera, meneti, hāora).
- Where Māori has no established term for a technical name (backtrace, shader, manifest, checksum, CRT), the
  Māori phrase is followed by the English in brackets the first time in a string, so it can be searched for:
  "te rārangi karanga (backtrace)".

## Terms

| English | Māori (used) | Alternatives | Source / reason |
|---|---|---|---|
| computer, PC | rorohiko | — | TTW/TA "rorohiko" computer. "PC" in names (Windows PC) → "rorohiko Windows". |
| game | kēmu | tākaro (play, game) | TA/TTW "kēmu" (game, incl. video games); tākaro kept for the verb "play". |
| app | taupānga | pūmanawa tautono | TA: both = "application software, app"; taupānga is the short TTW term MS/G use. |
| Store app | taupānga Store | — | Microsoft Store kept in English. |
| program (.exe) | hōtaka | papatono | TA "hōtaka" programme; for a Windows .exe. |
| software | pūmanawa | — | TA/TTW. |
| settings | Tautuhinga | Whakaritenga | MS/G Windows "Tautuhinga" (from tautuhi, TA "to specify, define"). |
| options (a game's) | Kōwhiringa | — | TA "kōwhiringa" option, selection. Distinct from Settings (Pogue's own). |
| file | kōnae | — | TA/TTW. |
| folder | kōpaki | — | TA "kōpaki" folder, envelope; MS. |
| download (v / n) | tikiake / tikiakenga | tuku mai | TA "tikiake" to download; MS mi-NZ "Tikiake". |
| upload / send | tuku / tukuake | — | TA "tuku" send, submit. |
| install | tāuta | whakauru | TA "tāuta" to install (example: software); MS. |
| uninstall | wetetāuta | tangotāuta | Taiuru: "Uninstall → Wetetāuta" (2Degrees); MS has "Tangotāuta". Kept apart from tango (Remove), which Pogue uses for taking a game out of the library. |
| remove | tango | — | TA "tango" take away, remove. |
| delete | muku | whakakore | TA "muku" delete; "pātuhi muku" delete key. |
| cancel | Whakakore | — | TA "whakakore" cancel, call off, undo; MS button. |
| update (v) | whakahou (whakahoungia) | whakahāngai | TA "whakahou" update, renew. |
| update (n) | whakahoutanga | whakahōunga (MS) | TA lists whakahoutanga as a noun of whakahou (renewal); MS writes whakahōunga, with a macron TA doesn't use. Kept TA's spelling, as for the verb. |
| up to date | hou tonu | — | "kei te hou tonu" = still current. |
| version | putanga | — | TTW/MS "putanga" edition, version (release). |
| release (n) | tukunga | putanga | tuku = release; "tukunga" so it doesn't clash with putanga (version). |
| pre-release | tukunga whakamātau | — | own: test release. |
| error | hapa | hē | TA "hapa" error, fault; MS. |
| crash (v / n) | hinga / hinganga | — | Taiuru: "crash → hinga". |
| crash report | pūrongo hinganga | — | pūrongo = report (TTW). |
| problem report | pūrongo raruraru | — | raruraru = problem, trouble. |
| log (n) | rangitaki | — | MS (MT) log → rangitaki; MS (Taiuru) "Log files → Ngā kōnae rangitaki". pūkete is MS's "account". |
| backtrace | rārangi karanga (backtrace) | — | own: list of calls; no term found in TA, MS or Taiuru. English kept in brackets. **[check]** |
| window | matapihi | — | TA/MS. |
| full screen | mata katoa | — | TA "mata" (computer) screen + katoa. |
| screen | mata | papa whakaata | TA "mata" (computer) screen. |
| in a window | i tētahi matapihi | — | |
| maximise / minimise / restore | Whakanui / Whakamōkito / Whakaora | — | TA "pātene whakamōkito" minimise button, "pātene whakaora" restore button; whakanui (enlarge) for maximise as MS. |
| controller (game pad) | pūmana kēmu | papakēmu (gamepad) | MS (Taiuru): "Game Controllers → Ngā Pūmana Kēmu", "Installed game controllers → Ngā pūmana kēmu kua tāutangia"; "Gamepad → Papakēmu". Replaces pass 1's coinage pūrere tākaro. |
| keyboard | papapātuhi | papapato | TA "papa pātuhi" keyboard (computer); written as one word as MS. |
| key (keyboard) | pātuhi | — | TA "pātuhi" key. |
| mouse | kiore | — | TTW/MS. |
| mouse button left/right/middle | pātene kiore mauī / matau / waenga | — | |
| mouse pointer | atatohu kiore | — | MS (MT): mouse pointer → atatohu kiore, pointer → atatohu. pehu is MS/TA's text cursor, so not used for the pointer. |
| button | pātene | — | TA "pātene" button (UI and device). |
| stick (thumbstick) | kakautohu (mauī / matau) | — | MS (MT, Taiuru): joystick → kakautohu ("Joystick Devices → Ngā Pūrere Kakautohu"); no separate term for a thumbstick, which is a small joystick. "Pēhi kakautohu mauī (L3)" for stick click. |
| joystick | kakautohu | — | MS (MT, Taiuru). Replaces pass 1's rākau tākaro. |
| shoulder button | pātene pakihiwi | — | own: pakihiwi = shoulder. |
| D-pad | papa ahunga | — | own: ahunga = direction; no attested term (MS's arrow keys are Pere Runga/Raro/...). **[check]** |
| arrow keys | pātuhi pere | — | pere = arrow. |
| keypad | papa nama | papa tau | own: number pad (keycaps say "Num"). |
| Space (key) | Mokowā | — | TA "pātuhi mokowā" space bar. |
| library | puna | kohinga | MS (Taiuru): "Add to Library → Tāpiri Ki Te Puna" (Windows Media Player); MS (MT) library → puna. Pass 1's pātaka is MS's word for Store ("Microsoft Store → Pātaka"), which would clash. Also for code libraries (DLLs). |
| play (v) | tākaro (tākarohia) | — | TA. Button: "Tākaro". |
| playing (in game) | e tākaro ana | — | |
| play time | wā tākaro | — | |
| player | kaitākaro | — | TA "kaitākaro" player. |
| quit / exit (game) | Puta | Whakamutu | puta = go out; for the in-game menu "Puta i te Kēmu". |
| resume | Haere tonu | — | carry on. |
| start (a program, v.t.) | whakarewa (whakarewahia) | tīmata | TA "whakarewa" to launch (also a ship). |
| start (v.i., "it starts") | tīmata | — | TA. Button "Start" → "Tīmata". |
| run (a program) | whakahaere | — | TA "whakahaere" operate, run; MS "Run" = Whakahaere. |
| runner (Wine build) | pūwhakahaere | — | own, on TTW's pattern pū- (instrument) + verb (pūtirotiro browser, pūmanawa software): the thing that runs games. Not kaiwhakahaere, which is MS's "administrator". No attested term found. Runner names (wine-pogue-runner) kept. **[check]** |
| administrator | kaiwhakahaere | — | MS. |
| launcher (menu shortcut) | pokatata | — | TA "pokatata" shortcut; Pogue's launchers are desktop shortcuts. |
| launcher (Steam, Lutris, Heroic) | kaiwhakarewa | — | own: launches games. |
| shortcut | pokatata | — | TA "pokatata"; "pokatata papa pātuhi" keyboard shortcut. |
| applications menu | tahua taupānga | — | TA "tahua" menu (computers). |
| menu | tahua | rārangi kōwhiri | TA "tahua" menu (computers), "pae tahua" menu bar. |
| desktop | papamahi | — | TA "papa mahi" desktop; MS one word. |
| icon | ata | tohu | TA "ata" icon, computer icon. |
| picture, image | whakaahua | pikitia | TA/TTW. |
| profile picture | whakaahua kōtaha | — | TA "kōtaha" profile. |
| skin (Minecraft) | kiri | — | TA "kiri" skin, as "ngā kiri" in the content other players make. |
| classic (arms) | tuku iho | — | TA "tuku iho" handed down, traditional: Minecraft's standard arms. **[check]** |
| slim (arms) | whāiti | — | TA "whāiti" narrow. **[check]** |
| disc | kōpae | — | TA "kōpae" disc (CD/DVD). |
| disc image (.iso) | atahanga kōpae | — | MS (MT): image → atahanga, disk → kōpae. |
| drive (D:) | puku | — | MS (MT): drive → puku; puku kōpae (disk drive). |
| mount / unmount | tāmau / wetetāmau | whakatū | Taiuru: "Mount → Tāmau", "Unmount → Wetetāmau" (2Degrees); MS "Mounted Volume → Rōrahi Tāmautia". Replaces pass 1's whakaeke/whakaheke. |
| package (UWP) | mōkihi | pūkei | TA "mōkihi" parcel, package. |
| framework package | mōkihi anga | — | anga = framework, frame. |
| runtime | wāhanga whakahaere | — | own (runtime library); no term found in TA, MS or Taiuru. English kept in names (.NET runtime). **[check]** |
| bundle (.pogue) | paihere | — | TA "paihere" bundle. Also the .appxbundle. |
| pack / unpack | tākai / wetewete (wetekina) | — | TA "tākai" wrap up; "wetewete" untie, undo. |
| export / import | kaweake / kawemai | — | TA "kaweake" export, "kawemai" import. |
| copy (v / n) | tārua | — | TA/MS "tārua" copy, duplicate. |
| rename | tapa anō | — | tapa = name (v). |
| search | rapu | — | TA/MS. |
| browse… | Tirotiro… | — | MS "Tirotiro" browse. |
| choose / pick | kōwhiri | — | TA. |
| add | tāpiri | — | TA "tāpiri" add. |
| add-on (DLC) | tāpiringa (DLC) | tāpiri-atu | own: regular noun of tāpiri (TA "anything added"). MS (MT) has tāpiri-atu for add-on devices and Tāpiri-mai for Office add-ins, no Store add-on term. **[check]** |
| save (v) | tiaki | pupuri | TA "tiaki" save (computer); "tiaki hei" save as. |
| saves (game saves, n) | tiakinga | kēmu i tiakina | own noun of tiaki; MS (Taiuru) "Saved Games → Ngā Kēmu I Tiakina" is the same verb. |
| saves and settings | ngā tiakinga me ngā tautuhinga | — | |
| delete prefix | muku i te kuhimua | — | |
| Wine prefix | kuhimua Wine | — | TA "kuhimua" prefix; MS (Taiuru) also kuhimua. |
| default | taunoa | — | MS/TTW "taunoa" default. |
| automatic / auto | aunoa / Aunoa | — | TTW "aunoa" automatic. |
| custom | ritenga motuhake | — | own: a special setting. |
| on / off | Kā / Weto | — | MS toggles "Kā"/"Weto". |
| hidden / shown | huna / e kitea ana | — | |
| language | reo | — | TA. |
| appearance | āhua | — | |
| light / dark (theme) | Mārama / Pōuri | — | |
| internet | ipurangi | — | TTW/MS. |
| online / offline | tuihono / tuimotu | — | TTW. |
| network / LAN | whatunga / whatunga ā-rohe (LAN) | — | TTW "whatunga" network. |
| web, web page, website | tukutuku, whārangi tukutuku, paetukutuku | — | TTW. |
| web view | tirohanga tukutuku | — | own: web view inside an app. |
| link | hononga | hono | TA. |
| address (IP, internet) | wāhitau | — | TTW/MS "wāhitau". |
| port | tauranga | — | MS (MT) tauranga = hardware/software port. |
| firewall | pātūahi | taiapa ahi | MS. |
| server | tūmau | — | TTW/MS. |
| browser | pūtirotiro | — | TTW. |
| device | pūrere | taputapu | TA "pūrere" device, machine. |
| driver/hardware | taputapu (hardware) | — | |
| account | pūkete | — | MS/G "pūkete" account. |
| sign in | takiuru | — | MS/G "Takiuru". |
| notification | whakamōhiotanga | pānui | MS (Notifications). pānui is kept for Pogue's own notices/banners. |
| permissions | whakaaetanga | mana | consent, permission. |
| location | tauwāhi | — | TTW. |
| sound | oro | — | TA. |
| microphone | hopuoro | — | TA. |
| camera | kāmera | — | TA. |
| clipboard | papatopenga | — | MS (MT, Taiuru "Papatopenga Putu" = clipboard empty). |
| graphics chip | pūtukatuka whakairoiro | — | MS (MT) processor → pūtukatuka, TA whakairoiro = graphics. Pass 1's rehu is a stone chip (TA), not a microchip. |
| pixel | pika | — | TTW "pika" pixel. |
| scanlines | rārangi matawai (scanlines) | — | own: TA matawai = scan. No attested term. |
| CRT monitor | mata CRT | — | CRT kept. |
| shader | shader (DOSBox-X) | — | kept: DOSBox-X's own term, its file names. |
| scale (up) | whakarahi | — | TA "whakarahi" enlarge. |
| size | rahi | — | |
| speed | tere | — | |
| frame rate / frame | mokatere tāpare / tāpare | — | MS (Taiuru): "Frame rate → Mokatere tāpare" (several Windows strings). anga stays framework only. |
| free (no charge) / free space | utu kore / wātea | — | |
| paid | utu | — | "Me utu" / "He utu". |
| purchase (n/v) | hoko | — | |
| emulate / emulator | whairite (whairitea) / pūmanawa whairite | — | MS (Taiuru): "Emulated LANs → Ngā LAN i whairitea". Pass 1's whakatau mostly means decide/settle. |
| developer | kaiwhakawhanake | — | TTW "whakawhanake" develop. |
| background (in the) | i te papamuri | — | MS "papamuri". |
| service | ratonga | — | TTW. |
| process | tukanga | — | TTW. |
| memory | pūmahara | — | TTW. |
| registry | rēhita | rārangi rēhita | MS (MT) registry → rēhita. |
| command line / terminal | rārangi whakahau / matapihi whakahau | — | whakahau = command. |
| environment variables | tāupe taiao | — | MS (Taiuru): "Environment Variables → Ngā Tāupe Taiao". |
| checksum | tohu manatoko (checksum) | — | own: verification mark. |
| exit status | waehere mutunga | — | own: ending code. Pass 1's tohu putanga read as "version mark" (putanga = version); MS's "putaatu" (exit) breaks the macron convention. **[check]** |
| job (queue) | mahi | — | |
| warning | whakatūpato | — | TA. |
| notice | pānui | — | |
| friend | hoa | — | |
| party (group chat) | rōpū | — | |
| chat | kōrerorero | — | |
| share | tiri | — | MS/G "Tiri". |
| profile | kōtaha | — | TA. |
| achievement | paetae | — | TA "paetae" achievement (not in Pogue's text yet). |
| parental controls | mana mātua | — | own. |
| television | pouaka whakaata | — | TA. |
| bit (16-bit, 64-bit) | 16-bit, 64-bit | — | kept as written in Windows. |
| title bar / sidebar | pae taitara / pae taha | — | MS "pae" bar. |
| grid / list (view) | Mātiti / Rārangi | — | MS (MT) grid → mātiti. |
| card (library tile) | kāri | — | |
| live tile / tile | tāpa hohe / tāpa | — | MS (Taiuru): "live tile → tāpa hohe", "Tile → Tāpa". |
| mod (n/v) | whakarerekē (mod) | — | TA whakarerekē modify. |
| change (v.t.) | whakarerekē (whakarerekētia) | — | TA whakarerekē to change, alter; also for mod (above). |
| today / yesterday / never | i tēnei rā / inanahi / kāore anō | — | |
| minute / hour / day | meneti / hāora / rā | — | |
| OK / Done | Kua oti | — | |
| Not now / No thanks | Ā tōna wā / Kāo, kia ora | — | |
| Try again / Check again | Ngana anō / Tirohia anō | — | |
| Welcome | Nau mai | Haere mai | |
| About | Mō Pogue | — | MS "Mō" (About). |
| Apply | Whakahāngai | — | MS. |
| Reset to defaults | Tautuhi anō ki ngā taunoa | — | TA "tautuhi anō" reset. |
| installer (setup.exe) | kaitāuta | — | own: kai- + tāuta, the program that installs. |
| tick (a checkbox) | tohu (tohua) | — | TA "tohu" mark. |
| click / double-click | pāwhiri / pāwhiri-rua | — | TA example "pāwhiria te pātene tīmata". |
| drop (drag and drop) | whakataka (whakatakahia) | — | TA "whakataka" drop. |
| host a game / join | whakatū / hono atu | — | whakatū = set up; host = kaiwhakatū. |
| pause (a game) | whakatārewa | Taihoa (button) | TA "whakatārewa" suspend; in sentences. MS's Pause button is "Taihoa" (Resume "Haere anō"), for a button if one is added. |
| encrypt / decrypt | whakamuna / wetemuna | — | TTW. |
| manifest (AppxManifest.xml) | whakaaturanga | — | own: the declaration of what an app is; file names kept. No MS term found (Moodle is inconsistent). **[check]** |
| analytics | tātaritanga | — | TTW "tātari" analyse. |
| tutorial | akoranga | — | |
| Next / Back / Skip | Panuku / Hoki / Peke | — | MS wizard buttons. |
| skip (a step, with an object) | pekea (passive of peke) | pekehia | TA "peke" jump, leap over; passive "pekea". |
| logo | waitohu | — | TTW. |
| input / output | tāuru / huaputa | — | TA "tāuru" input (computers); TTW "huaputa" output. |
| content | ihirangi | — | TTW. |
| user | kaiwhakamahi | — | TTW. |
| data | raraunga | — | TTW. |
| standard (runner) | paerewa | — | TTW "paerewa" standard. |
| turn on / off | whakakā / whakaweto | — | |
| accessories | taputapu āpiti | — | own. |
| Start menu | tahua Tīmata | — | MS. |
| text editor | ētita kuputuhi | — | |
| byte / sector / block | paita / rāngai / poraka | — | TTW. |
| partition / volume | pātaki / rōrahi | — | MS (MT, Taiuru): Partition → Pātaki, pātaki kōpae; volume → rōrahi. |
| operating system | pūnaha whakahaere | — | MS "pūnaha whakahaere". Pogue's text names Windows itself ("he tāutanga Windows katoa"), so the term is rarely needed. |
| installation (a whole Windows) | tāutanga | — | regular -nga noun of tāuta (TA's suffix pattern, as tikiakenga, whakahoutanga). "He tāutanga Windows katoa" = a whole Windows installation. **[check]** |
| boot (a PC, Windows) | tīmata / whakarewa | — | no separate term used: a booted Windows "tīmata" (starts), Pogue "whakarewa" (launches) it, as for programs. |
| shut down (Windows) | whakaweto (whakawetohia); weto | — | MS: Shut down → Whakaweto / "Whakawetohia" (and the file's turn off → whakaweto). "E whakaweto ana…" = Shutting down…; "kāore anō kia weto" = hasn't shut down. Windows' own menu item "Shut Down" is kept in English, as it shows in the (English) Windows. |
| force quit | Whakamutu ināianei (whakamutua ināianei) | — | own: "end (it) now", the button that replaces Whakamutu (Stop); the English tooltip says "end it now". **[check]** |
| tune (for Pogue) | whakapai (whakapaingia) mō Pogue | — | TA "whakapai" to improve, make good, prepare. Kept apart from whakarite (set up) and whakahāngai (Apply). The changes = ngā huringa. **[check]** |
| disk image (hard disk) | atahanga kōpae mārō | — | MS (MT): image → atahanga; TTW/TA "kōpae mārō" hard disk. kōpae is disc and disk alike, as MS. |
| floppy disk (image) | kōpae ngohengohe (atahanga kōpae ngohengohe) | — | own: kōpae + TA "ngohengohe" soft, flexible (MS has no floppy term found). **[check]** |
| setup disks (Windows') | kōpae tāuta | — | own: installation disks. Windows' Setup program ("te Setup o Windows 3.0", never "te tāuta": tāuta is the verb), its English choices (Express Setup, Return to MS-DOS, Reboot) and window names (Windows 95/98's Welcome window: "te matapihi Welcome", not Nau mai) are kept in English, as the player sees them. |

| printer | pūreretā | — | TA/TTW "pūreretā" printer (computer). |
| real mode (Windows 2) | aratau tūturu (real mode) | — | own: MS (MT) mode → aratau + TA tūturu real, genuine; the English kept in brackets, as the player sees it in old manuals. **[check]** |
| 386 mode (Windows/386) | aratau 386 | — | own: MS (MT) mode → aratau, as real mode. Checkbox "Run in 386 mode" → "Whakahaere i te aratau 386" (run = whakahaere, bare verb as the checkbox rule; "rere" is not used for programs in the file). **[check]** |
| boot disk / boot floppy (MS-DOS) | kōpae hei whakarewa i a MS-DOS; atahanga kōpae ngohengohe hei whakarewa i a MS-DOS | kōpae whakarewa | own: a disk to launch MS-DOS with, as boot = whakarewa (row above); no attested term. **[check]** |
| top level of a folder (root) | te taumata tuatahi o te kōpaki | kōpaki pūtake | own: TA "taumata" level + tuatahi first; "pūtake" is kept for the file's "pūtake anga" (framework root). **[check]** |
| copy back (changes, into the C: folder) | whakahoki (whakahokia) ki te kōpaki C: | tārua anō | TA "whakahoki" to return, give back; "tārua anō" reads as "copy again". |
| release (the mouse) | tuku (mā Ctrl+F10 e tuku te kiore) | — | TA "tuku" let go, release. |
| setup disks (Windows') | kōpae tāuta | — | own: installation disks. Windows' Setup program and its English choices (Express Setup, Return to MS-DOS, Reboot) are kept in English, as the player sees them. |
| product key | kī hua | — | own: TA "hua" product + "kī" as in the file's "kī rēhita" (registry key); not pātuhi, which is a keyboard key. **[check]** |
| memory / RAM | pūmahara | — | TTW/MS (already in the table under memory); "{memory} MB pūmahara". |
| graphics card | kāri whakairoiro | — | own, on the file's pattern: kāri (as "kāri pūmahara" memory card) + TA whakairoiro graphics (as pūtukatuka whakairoiro). **[check]** |
| sound card | kāri oro | — | own: kāri + TA "oro" sound. **[check]** |
| driver (device) | pūtaraiwa; display driver = pūtaraiwa mata | — | pū- + TA "taraiwa" driver, as pass 1 used it ("pūtaraiwa whakairoiro"); no attested MS term found. **[check]** |
| screen saver | tiaki mata | — | own: TA "tiaki" guard, protect + mata screen. **[check]** |
| power management / standby | whakahaere hiko / whakamoe | — | own: TA "hiko" electricity; standby as MS's Sleep (Moe) → whakamoe (put to sleep). Windows' scheme name "Always On" kept in English. **[check]** |
| file cache | keteroki kōnae | — | "keteroki" (cache), the computing term as remembered from TTW's lists; not verified against TA or MS in this pass. **[check]** |
| volume (sound) | Rōrahi | — | TA "rōrahi" volume (capacity), MS (MT)'s term for a disk volume (in the table); used for sound volume too, in the in-game menu. Not verified as MS's sound term. **[check]** |
| screenshot | hopumata | — | hopu (capture, TA) + mata (screen); in the file since pass 1 ("ngā hopumata"). Not verified in MS's list. **[check]** |
| achievements | Paetae | — | TA "paetae" achievement (already in the table). |
| on-screen keyboard | papapātuhi ā-mata | — | own: keyboard on the screen. **[check]** |
| "or" (alone, between two key pictures) | rānei | — | own: "rānei" normally follows the last choice; alone it is the shortest divider. **[check]** |
| CPU / card model names | kept | — | 486 DX2, Pentium MMX, S3 Trio64, Tseng ET4000, Sound Blaster 16, plug and play, VGA, VESA, MHz: kept as printed; "Standard VGA" → "VGA paerewa". |
| descriptor (UDF) | whakaahuatanga (descriptor) | — | own: TA whakaahuatanga = description; only in disc-reading errors, English kept in brackets. Pass 1's kaiwhakaahua is TA's "photographer". **[check]** |
| trust (a computer) | whakawhirinaki (whakawhirinakitia) | whirinaki | TA "whakawhirinaki" to trust, rely on; the passive for the checkbox and "kua whakawhirinakitia" for a trusted computer ("Ngā rorohiko kua whakawhirinakitia"). |
| accept / decline (an offer) | whakaae (whakaaetia) / Whakakāhore | — | TA "whakaae" agree, accept (already in the file); TA "whakakāhore" refuse, reject, say no, for the Decline button. |
| offer (n / v) | tāpaetanga / tāpae (tāpaetia) | — | TA "tāpae" to present, offer; regular -tanga noun. "Kua unuhia e {name} tāna tāpaetanga" (TA "unu" withdraw) = took back its offer. |
| pair (two computers, with a code) | hono (Hono ki a {name}) | tūhono | own: TA "hono" join, connect; the pairing code = te waehere hono. Kept apart from tūhono, used for a network connection (E tūhono ana ki a {name} = Connecting to). **[check]** |
| code (pairing, six digits) | waehere | — | TTW "waehere" code (already in the file for program code and exit codes). |
| type (a code) | patopato (patopatohia) | — | as "Rapu (patopato, ...)" in the file; TA "pato" to tap, type. |
| transfer (n) | whakawhitinga | — | TA "whakawhiti" exchange, transfer; regular -nga noun. |
| receive | whiwhi | — | TA "whiwhi" to get, receive (already in the file: "Te whiwhi i ngā mea ka tiria mai"). "E whiwhi ana i ngā mea mai i a {name}" = Receiving from {name}. |
| ID (this Pogue's, a key's fingerprint) | ID | — | kept, as the file's "ID Store". |
| back up (saves) | pupuri i tētahi tārua | — | own: keep a copy; TA "tārua" copy. No backup noun needed in these strings. **[check]** |
| the other computer | te rorohiko kē | tērā atu rorohiko | kē = other, different. |
| try, attempt (n: "{n} tries left") | nganatanga | ngana (verb only) | TA "nganatanga" attempt, effort, the noun of ngana; "e toe ana ngā nganatanga e {n}". The button "Try again" stays the verb, Ngana anō. |
| received from {name} | i tukuna mai e {name} | nā {name} | "Kua tae mai te kēmu ({n}) i tukuna mai e {name}" (arrived, sent by {name}), as "ngā mea i tukuna mai e {name}"; nā {name} reads as "because of / belonging to {name}". |
| German (language; a German Windows) | reo Tiamana (he Windows 98 reo Tiamana) | Tiamana alone | TA "Tiamana" German, Germany; "reo Tiamana" for a Windows in that language, as a Windows is in a language, not of a people. |
| came with (a CD that came with a PC: OEM) | tae tahi mai me (i tae tahi mai tēnei CD me tētahi rorohiko) | i hokona tahitia me | own: TA "tae mai" arrive + "tahi" together; "OEM" kept, as the CD says it. **[check]** |
| Shut Down dialog (Windows') | te matapihi Shut Down | — | the file's "matapihi" for a dialog (matapihi tāuta); its name and choice (Shut down) kept in English, as row "shut down (Windows)". |
| press (a key) | pēhi (pēhia) | — | TA "pēhi" to press; with a key as object the passive, "Pēhia a Ctrl+Alt+Del" (Pogue's menu item, a command with an object), as "Pēhia a Shift+Esc". Named in a sentence in quotes: kōwhiria a "Pēhia a Ctrl+Alt+Del". |
| log on (Windows NT) | takiuru | — | as sign in (MS/G "Takiuru"). "Takiuru hei Administrator" = log on as Administrator. |
| user name | ingoa kaiwhakamahi | — | MS "ingoa kaiwhakamahi" (user = kaiwhakamahi, TTW); already in the file ("tō ingoa kaiwhakamahi"). |
| password | kupuhipa | — | MS/G "Kupuhipa" (Taiuru: Password → Kupuhipa). "me te kore kupuhipa" = with no password. |
| local account | pūkete ā-rohe | — | pūkete (account, MS/G) + ā-rohe (local, as whatunga ā-rohe for LAN). |
| right-click (a game) | pāwhiria ... ki te pātene kiore matau | pāwhiri-matau | own: TA pāwhiri (click) + the table's "pātene kiore matau" (right mouse button), so no new verb is needed; pāwhiri-matau (MS-style compound) not verified. **[check]** |
| display (monitor, Windows NT's "found your display") | mata | — | the table's screen (TA "mata"). Not whakaaturanga, which is the manifest in this file. |
| boot menu (Windows NT, BOOT.INI) | tahua whakarewa | — | own: tahua (menu) + whakarewa (boot, as row "boot"). Not "tahua tīmata", which reads as the Start menu (tahua Tīmata). **[check]** |
| then (between two choices: "No Network, then OK") | i muri iho ko ... | — | TA "i muri iho" afterwards: "kōwhiria a No Network, i muri iho ko OK". Not "ka mutu", which reads as "moreover / once finished". |
| Old Windows (the Install menu's whole-Windows items: "Old Windows: ...") | He Windows tawhito: ... | Ngā Windows tawhito; Windows onamata; Windows tawhiti | TA "tawhito" old, ancient, former (as the file's "te pūwhakahaere tawhito"); not "onamata" (ancient times, mostly adverbial), "tawhiti" (far, distant) or "o mua" (former, reads as "the previous Windows"). Singular "he", as each item adds one Windows, like the file's "He kēmu DOS:" prefixes; the rest of the items says ōna/tōna (its, singular possessor), which a plural "ngā" would contradict. The name Windows kept in English. |
| image file (.iso/.img file) | kōnae atahanga | — | own: kōnae (file) + atahanga (MS (MT) image), as "atahanga kōpae"; used in "He Windows tawhito mai i tētahi kōnae atahanga: …" (the Install menu: from a folder / from an image file; "mai i" = from, as the picker choice). **[check]** |
| manually (by hand) | ā-ringa | — | TA "ā-ringa" by hand, manual; after the verb, as "nekehia ā-ringa" and "te tāpiri ā-ringa i ō rātou waehere". |
| own (a game, an add-on the player bought) | nāu (Mēnā nāu ēnei = if you own them) | nōu | a-class, as "āu kēmu" and "He whakaahua nāu" (what the player acquires or makes); nōu reads as belonging by nature or relation. |
| Android game | kēmu Android | — | as "kēmu Windows"; Android, Wayland, X11, binder kept. |
| what Android games run on (the small Android Pogue downloads) | te pūnaha o ngā kēmu Android | te pūnaha whakahaere o ngā kēmu Android | own: pūnaha (system, as "pūnaha whakahaere" operating system); shorter, and the player never meets it as an operating system. **[check]** |
| session (a desktop's, chosen when logging in) | wātū (he wātū Wayland) | wāhanga (a multiplayer session, in the file) | as remembered from MS's list (session → wātū), not verified in this pass; wāhanga is part, section. **[check]** |
| step (one more step) | hipanga | mahi (a job in the queue) | TA "hipanga" step, stage. |
| sign (a program, digitally) | haina (nā tētahi atu te haina = signed by somebody else) | waitohu | TA "haina" to sign, signature; waitohu is logo in this file. |
| user numbers (user IDs, for a container) | tau kaiwhakamahi | ID kaiwhakamahi | own: tau (number) + kaiwhakamahi (user), as the English says numbers for the player. **[check]** |
| processor | pūtukatuka | — | MS (MT), as in "pūtukatuka whakairoiro" (graphics chip). |
| Xbox game, Xbox 360 game (in the file "{console}") | kēmu Xbox, kēmu Xbox 360 | — | as "kēmu Android", "kēmu Windows"; Xbox 360, xenia-pogue, waydroid-pogue, wine-pogue-gecko kept. |
| what {console} games run on (what Pogue downloads for them) | te pūnaha o ngā kēmu {console} | — | own: the same phrase as "te pūnaha o ngā kēmu Android", so the two read alike. **[check]** |
| game patches (players' optional changes, such as 60 FPS) | whakarerekētanga kēmu (patches) | tapi | own: as the file's "ngā whakarerekētanga (mods)"; TA "whakarerekē" change, alteration, modification (TA has no -tanga entry). They change a game rather than mend it: TA "tapi" is to patch, mend, darn, with no computing sense given. English kept in brackets. **[check]** |
| Retro Gaming / retro games | Kēmu tawhito | kēmu o mua | own: TA "tawhito" old, out of date; no entry for retro in TA. As "He Windows tawhito". **[check]** |
| Modern Gaming / modern games | Kēmu o nāianei | kēmu hou | own: TA "o nāianei" of the present time, contemporary. Not hou alone, which also reads as "new games"; "newer" is hou ake. **[check]** |
| Modern Windows / Retro (the library filter's choices) | Windows o nāianei / Kēmu tawhito | Tawhito | own: as the two rows above. Not "Tawhito" alone, which has nothing to describe and reads as just "old". **[check]** |
| Players (sidebar) / Player {n} | Kaitākaro / Kaitākaro {n} | — | TA "kaitākaro" (in the table). A controller for a player to use: mā ("Mā te kaitākaro 1 ngā pūmana kēmu katoa"). |
| resolution | taumira | — | MS (MT, Taiuru): "screen resolution → taumira mata". Not in TA. |
| texture (graphics) | kanokano | kakano | MS (MT, Taiuru): "Add Texture → Tāpirihia te Kanokano". TA "kakano" is grain, texture of cloth, colour. |
| full version (not a trial) | te putanga katoa | — | Taiuru (Google): "Full version → Putanga katoa". Singular te; "ngā putanga katoa" = every version. |
| trial version | putanga whakamātautau | putanga whakamātau (pre-release) | own: MS (Taiuru) "after trial → i muri i te wā whakamātautau". **[check]** |
| unlock (a full game) | wetewete (wetekina) | — | own: TA "wetewete" release, set free. **[check]** |
| arcade game | kēmu ārakeiti | — | own: transliteration; not in TA. **[check]** |
| vibration (controller) | wiri | — | own: TA "wiri" tremble, shake. **[check]** |
| plugged in (a controller) | kua honoa mai | — | TA "hono" connect, as in the file ("ina honoa mai he puku"). |
| required (a part that can't be left out) | me mātua tāuta | herenga | own: "must be installed"; TA "me mātua ..." must, first and foremost. TA "whakature" is compulsory by law, "herenga" an obligation. **[check]** |
| support (Android support) | tautoko | — | TA "tautoko" support (verb, modifier, noun), as "tautoko 16-bit" in the file. |
| counts, takes effect (from the next start) | ka whai mana | — | as in the file ("ka whai mana tēnei mai i tōna tīmatanga e whai ake nei"); no entry for the phrase in TA. **[check]** |
| console (a games machine) | pūrere kēmu | mīhini kēmu | own: TA "pūrere" device, machine (in the table) + kēmu, as "pūmana kēmu" (controller). Not papatākaro: TA "papa tākaro" is a playground, sports field. **[check]** |
| original Xbox (the first one) | Xbox taketake | — | own: TA "taketake" long-established, original; as the file's "te Steam taketake". It can also read as native. **[check]** |
| cheats (patches that make a game easier) | tinihanga | — | own: TA "tinihanga" to deceive, cheat, trick; as a noun deceit, cheating, trickery. TA "purei tāhae" is to cheat at games, but of a person against other players. No computing sense given. **[check]** |
| fixes (patches that mend a game's faults) | whakatikanga | — | own: regular -nga noun of TA "whakatika" to correct, fix (TA has no whakatikanga entry; it lists whakatika itself as a noun, solution, correction, which as a heading would read as a command). **[check]** |
| widescreen | mata whānui | — | own: mata (screen, in the table) + TA "whānui" broad, wide; no attested term found. **[check]** |
| stopped responding (a game) | kāore ... e whakautu ana | — | TA "whakautu" to answer, respond: is not responding. **[check]** |
| memory card | kāri pūmahara | — | already in the file ("ngā kāri pūmahara", USB drives and memory cards); own compound, kāri + pūmahara (TTW). **[check]** |
| slot (for a memory card) | kapiti | haenga | TA "kapiti" (noun) slot; its example is a card put into one. |
| motion sensors | paerongo nekehanga | pūoko nekehanga | own compound: TA "paerongo" sensor + TA "nekehanga" movement. **[check]** |
| frame rate limit | tepe mokatere tāpare | tepenga | TA "tepe" boundary, limit + the glossary's mokatere tāpare. **[check]** |
| at the most, maximum | mōrahi | — | TA "mōrahi" maximum, upper limit. |
| accuracy (of the drawing) | tika o te tuhi | — | own: TA "tika" be correct, accurate; TA has no entry for accuracy. **[check]** |
| Normal / High / Full (accuracy) | Paerewa / Tino tika / Tika katoa | — | own: standard (glossary) / very accurate / wholly accurate. Not māori (TA: normal, ordinary), which on its own reads as the people or language. **[check]** |
| Safe / Fast / Fastest | Haumaru / Tere / Tere rawa atu | marutau (safe) | TA "haumaru" safe, risk-free; "rawa atu" for the superlative, as "tere rawa" is "too fast" in the file. |
| smooth | maene | — | TA "maene" be smooth; as in the file. |
| soft / softer (textures) | ngāwari / ngāwari ake | — | TA "ngāwari" soft; as the file's soft scanlines. |
| Drawn (textures that look drawn) | he mea tuhi | — | own: tuhi is the file's verb for drawing. **[check]** |
| steady 3D | 3D pūmau | — | own: TA "pūmau" fixed, constant; noun stability. **[check]** |
| wobble (of the 3D) | ngāueue | hūkokikoki, tītaka | TA "ngāueue" to shake, tremble. Not wiri, which is the controller's vibration. |
| whole (deinterlaced) pictures | whakaahua tōpū | whakaahua katoa | own: TA "tōpū" combined, merged, united (the two half pictures made one); as in the file's "tau tōpū" (whole number). Label and tooltip alike; "whakaahua katoa" as a label reads as "all pictures". **[check]** |
| flicker | kōpura | kapokapo | TA "kōpura" (verb) to flash, flicker, twinkle; used as a verb, as the noun is a seed kūmara. TA's "kapokapo" is to twinkle, and as a noun clutching, grabbing. **[check]** |
| blur | pūrehurehu | tārekoreko | TA "pūrehurehu" be hazy, blurred. |
| shape (of the picture, the screen) | āhuahanga | āhua, hanga | TA "āhuahanga" (noun) shape; āhua is "appearance" in the file. |
| stretch / stretched | kūmea / kua kūmea | — | TA "kume" pull, stretch; passive kūmea, with a macron. |
| torn (pictures) | haehae | tīhae | as in the file for screen tearing ("kāore he haehae"); TA "haehae" to cut up, tear; (noun) slashing, tearing. For screen tearing: **[check]** |
| leave out (pictures) | tīpoka (tīpokahia) | peke | TA "tīpoka" skip over, pass by, omit. peke stays for skipping a step. |
| late (appear late) | tōmuri | tūreiti | TA "tōmuri" be late. |
| stereo | tīwharawhara | — | TA "tīwharawhara" stereo. |
| surround sound | oro karapoti | — | own: oro (sound) + TA "karapoti" surround, encircle. **[check]** |
| see-through | pūataata | — | TA "pūataata" transparent. |
| light (drawn in a game) | tūrama | mārama | TA "tūrama" (noun) light, lighting; Mārama is the light theme. |
| true colours | tae tūturu | — | own: tae (in the file) + tūturu real, as "aratau tūturu". **[check]** |
| dotted (shades) | tongitongi | — | TA "tongitongi" to be speckled; be grainy (of an image). |
| 3D scenes | wāhanga 3D | kāpeka | own: the 3D parts; TA "kāpeka" is a scene of a play. **[check]** |
| films | kiriata | — | TA "kiriata" film, movie. |
| the console's own software (system software) | te pūmanawa ake o te {console} | pūmanawa pūnaha | own: "the console's own software". A console is a thing, so "te {console}". **[check]** |
| BIOS | te BIOS o tētahi PlayStation 2; BIOS PlayStation 2 | — | kept. |
| circle / cross (buttons) | porohita / rīpeka | porowhita | TA "porohita" circle; TA "rīpeka" cross. As button names: **[check]** |
| laptop | rorohiko pōnaho | — | TA "rorohiko pōnaho" laptop computer. |
| saves power | penapena hiko | — | own: TA "penapena" save up, husband + hiko. **[check]** |
| Downloads folder | kōpaki Tikiakenga | kōpaki Tikiake | own: the glossary's noun; the name in a Māori desktop was not verified. **[check]** |
| progress (in a game) | kauneke | ahunga whakamua | TA "kauneke" to progress, develop. As a noun for progress in a game: **[check]** |
| extra content | ihirangi tāpiri | tāpiringa | own: ihirangi (TTW) + tāpiri; wider than tāpiringa (DLC). **[check]** |
| installed data | raraunga kua tāutahia | — | own, from the file's words. |
| licence file | kōnae raihana | — | TA "raihana" licence; raihana is in the file. |
| copy-protected | kua āraia te tārua | — | own: copying is blocked; the file's āraia (block). **[check]** |
| key (that decrypts a disc) | kī | — | as the file's "kī rēhita", "kī hua". |
| the console's shop | te toa o te pūrere kēmu | — | TA "toa" (loan, noun) shop, store. |
| testers | kaiwhakamātau | — | own: kai- + whakamātau (test), as "tukunga whakamātau". **[check]** |
| a fifth faster | ka piki mā te 20% te tere | — | a figure, as TA has no entry for haurima (fifth). |
| Europe / Japan | Ūropi / Hapani | Iuropi / Tiapani | TA. |
