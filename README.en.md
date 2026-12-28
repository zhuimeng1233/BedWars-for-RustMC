<div align="center">

# Horizon BedWars & Hub

<p>
  <a href="https://github.com/zhuimeng1233/BedWars-for-RustMC">GitHub</a>
  ·
  <a href="https://github.com/zhuimeng1233/BedWars-for-RustMC/releases">Releases</a>
  ·
  <a href="https://github.com/zhuimeng1233/BedWars-for-RustMC/issues">Issues</a>
  ·
  <a href="README.md"><strong>简体中文</strong></a>
</p>

<p>
  <img src="https://img.shields.io/badge/License-MIT-blue?style=flat-square" alt="License: MIT" />
  <img src="https://img.shields.io/badge/Horizon-26.4.1-2da44e?style=flat-square" alt="Horizon 26.4.1" />
  <img src="https://img.shields.io/badge/Mod%20API-0.2-0969da?style=flat-square" alt="Mod API 0.2" />
  <img src="https://img.shields.io/badge/Side-Server--Only-d97706?style=flat-square" alt="Server-Only" />
  <img src="https://img.shields.io/badge/Version-0.2.1-7c3aed?style=flat-square" alt="Version 0.2.1" />
  <img src="https://img.shields.io/badge/Rust-2024-e34c26?style=flat-square" alt="Rust 2024" />
</p>

<p>
  <strong>Play out of the box — zero client mods required.</strong><br />
  A pure server-side native BedWars &amp; Lobby Hub mod for <strong>Horizon (Minecraft 26.4.1)</strong>.<br />
  Configurable Hub &amp; Player Showcase ↔ Survival ↔ BedWars (2 built-in MIT maps · Real Enchantments · Netherite Gear · Time-Scaled Generators · Upgraded 3D A* AI).
</p>

</div>

---

## Features

- **Three Isolated Zones & Configurable Lobby Hub**
  - Separates **Survival** (`minecraft:overworld`, `the_nether`, `the_end`), **Lobby Hub** (`horizon_bedwars:lobby`), and **BedWars Arena** (`horizon_bedwars:arena`) into dedicated void runtime dimensions.
  - **Data-driven Lobby Hub**: includes the classic circular hub plus an East **Player Showcase Plaza**. Place custom `config.json` + `hub.rle` packs under `world/horizon-mod-data/horizon_bedwars/hubs/<id>/` and hot-switch via `/hub switch <id>` (**OP 4**).
  - **Player Showcase & Leaderboards**: scans all saved player records (including offline players) to display `minecraft:mannequin` champion statues and `minecraft:text_display` floating **Top 5 Wins / Kills / Beds** leaderboards.
  - **Two-Level Navigation Menu**: Compass → Mode Selector (Survival / BedWars) → Map Selector (auto-discovers built-in and custom maps); the hotbar bed opens the Map Selector directly.
  - **NPC Drift Recovery**: periodically snaps displaced Hub/Shop villagers back to configured coordinates if accidentally moved (e.g., by `/tp @e`). Survival saves leave vanilla `playerdata` intact on logout.

- **Two Built-in Original MIT Maps (No External Downloads)**

| Map ID | Name | Teams & Scale | Size / Blocks | Void Y / Chests |
| --- | --- | --- | --- | --- |
| `autumn_garden_4x5` *(default)* | Autumn Chinese Garden v3.1 | 4 Teams × up to 5 | `201×201` / `49,360` | `61×61` 3-story pavilion · `6` emerald gens (2 on 2F) · `void_y=-31` · Chests |
| `twin_castle_2x4` | Medieval Twin Castle | 2 Teams × up to 4 | `64×256` / `12,986` | `void_y=-31` · Team Chest + Ender Chest per island |

  - Enemy Team Chests are locked against looting and emptied automatically on match start/reset. Map switching wipes the **union of old and new bounds** while holding players safely in Spectator.
  - Extend or override maps under `world/horizon-mod-data/horizon_bedwars/maps/<id>/` (`config.json` + `map.rle`).

- **Fast-Paced BedWars Gameplay (`v0.2.0`)**
  - **XP + Diamond economy**: picked-up iron (`+1`), gold (`+4`), and emerald (`+16`) auto-convert to XP levels; diamonds buy team upgrades.
  - **Configurable Time-Scaled Base Generators**: starts at **10 min**, steps every **5 min**, caps at **20 min** (`1.0x → 1.5x → 2.0x → 2.5x` by default). **Multiplies WITH diamond Forge upgrades**, configurable per map and via `/bw genrate`.
  - **Real Enchantments, Unbreakable Gear, Dyed Armor & Netherite**:
    - Every weapon, armor piece, tool, shears, and bow carries **`minecraft:unbreakable`**.
    - Player leather armor is dyed to team color (`minecraft:dyed_color`).
    - Item Shop now includes **Netherite Sword (96 XP)** and **permanent Netherite Armor (128 XP, leggings + boots)**.
    - Team Upgrades grant real **Sharpness I / II (4 / 8 diamonds)** and **Protection I–IV (2 / 4 / 8 / 16 diamonds)** enchantments, refreshing all living teammates and team AI gear immediately.
  - **Zero-Gap Bridge Egg & Rescue Platform**:
    - **Bridge Egg (32 XP)**: places the first wool pair right under your front step (no 1-block gap) and raymarches a continuous 2-wide bridge.
    - **Rescue Platform (20 XP)**: spawns a temporary 5×5 rounded team stained-glass + center slime-block platform (8s lifetime).
  - **Classic slow natural regen**: food pinned at `20` with `0.0` saturation.

- **Target-Team-Size 3D A* Steve AI**
  - **Clear team-size filling**: configure **Target Team Size (`1–5`, shortfall filled by AI)** and **Fill Own Team ON/OFF** (e.g., `team_size=2` with `1` human spawns **1** ally AI instead of 2).
  - **Zero equipment drops & accurate kill credit**: `drop_chances: 0.0f` prevents dropping swords/armor; killing bots increments sidebar **Kills / Final Kills**, updates persistent stats, and awards XP directly. Friendly fire against ally bots is blocked.
  - **Richer AI tactics & silent execution**: assigned roles (Rusher / Defender patrolling 3 blocks in front of bed / Collector / Balanced), lane-biased 3D A* routing, wool wall breaking, strafing, jump-crits, mid-range bow shots, timed gear upgrades, and bot-vs-bot `/damage` combat; internal commands run via silent `run_command` with zero OP chat spam.

---

## Commands

### Hub & General Commands

| Command | Permission | Description |
| --- | :---: | --- |
| `/hub` / `/lobby` | Everyone | Return to the Lobby Hub |
| `/hub help` | Everyone | Show Hub & general command help |
| `/hub maps` | Everyone | List available Hub configs |
| `/hub switch <id>` | **OP 4** | Hot-switch Lobby Hub |
| `/hub rebuild` | **OP 4** | Wipe and rebuild the Lobby Hub, NPCs & showcase |
| `/hub showcase` | **OP 4** | Refresh Player Showcase statues & leaderboards |
| `/survival` | Everyone | Enter persistent Survival |
| `/bedwars` | Everyone | Join the BedWars waiting room |
| `/bw help` | Everyone | Show grouped BedWars command help |
| `/bw join <red\|blue\|green\|yellow>` | Everyone | Pick a team (Chinese aliases supported) |
| `/bw start` / `/bw leave` | Everyone | Start match / leave to Hub |
| `/bw shop` / `/bw upgrade` | Everyone | Open Item Shop / Team Upgrades |
| `/bw maps` / `/bw status` | Everyone | List maps / view runtime status |

### BedWars Admin Commands

| Command | Permission | Description |
| --- | :---: | --- |
| `/bw teamsize <1-5>` | **OP 4** | Set target team size (fills shortfall with AI; alias `/bw bots`) |
| `/bw ai <on\|off>` | **OP 4** | Toggle AI filling (off = pure PvP) |
| `/bw fillteam <on\|off>` | **OP 4** | Toggle filling human teams with AI (alias `/bw aiteammates`) |
| `/bw map <id>` | **OP 4** | Hot-switch built-in or custom map |
| `/bw rebuildmap [id]` | **OP 4** | Wipe and re-import current or specified map |
| `/bw voidy <-64-120>` | **OP 4** | Live-adjust active map void height (default `-31`, 96 below spawn) |
| `/bw genrate [start step max]` | **OP 4** | Inspect or configure base generator scaling (minutes) |
| `/bw forcestart` / `/bw restart` | **OP 4** | Force immediate start / reset & restart match |
| `/bw reset` / `/bw forceend [team]` | **OP 4** | Reset arena / force-end (optional winner) |
| `/bw tpall <hub\|arena\|wait>` | **OP 4** | Safely teleport all players without touching NPCs |
| `/bw killbots` / `/bw breakbed <team>` | **OP 4** | Clear AI bots / force-break a team's bed |

> All configuration commands and Team Selector AI toggles enforce **OP level 4** (server console is always permitted).

---

## Build & Deploy

Pinned target in [horizon-mod.toml](horizon-mod.toml):
- Minecraft / Horizon: `26.4.1` (`32847fd831fbc510add5a2596e3350a8df2d0790`)
- Mixins: `4b21053b491513f3991272cca1898e39889de06c`
- Content API: `0.2`

```bash
horizon-launcher native-lock .
horizon-launcher native-build . --version nightly-2026-12-27-32847fd --server-output ./out --trust-native-code
```

Deploy the exported server binaries to your standalone Horizon server directory. Vanilla Horizon `26.4.1` clients connect directly.

---

## Project Layout

```text
horizon-bedwars/
├── horizon-mod.toml          # Horizon mod manifest (v0.2.1)
├── Cargo.toml / Cargo.lock   # Rust dependencies and lockfile
├── LICENSE                   # MIT License
├── README.md / README.en.md  # Bilingual documentation (ZH / EN)
├── hubs/
│   └── default_hub/          # Reference default hub config & RLE (with Showcase Plaza)
├── maps/
│   ├── LICENSE               # MIT License for built-in original maps
│   ├── autumn_garden_4x5/    # Autumn Chinese Garden (config.json + map.rle)
│   ├── twin_castle_2x4/      # Medieval Twin Castle (config.json + map.rle)
│   └── generator/            # Reproducible Python map generator
└── src/
    ├── lib.rs                # Hooks, chest locking, bot kill attribution, commands
    ├── keys.rs               # Cached keys & SNBT equipment factory (dye/unbreakable/enchants)
    ├── model.rs              # HubConfig, MapConfig, GenScaleConfig, state structs
    ├── storage.rs            # Isolated Survival state & full leaderboard scan
    ├── hub.rs                # Configurable hub importer, showcase, NPC drift guard
    ├── builtin_hub.rs        # Embedded default hub module
    ├── arena.rs              # Multi-map importer, chest resets, 3D collision cache
    ├── builtin_maps.rs       # Embedded dual map module
    ├── game.rs               # Match loop, time scaling, zero-gap Bridge Egg, Rescue Platform
    ├── shop.rs               # Two-level hub menu, Netherite shop & enchantment upgrades
    └── ai.rs                 # Team-size filling & role-based 3D A* AI
```

---

## License

All code and built-in maps/hubs are licensed under the [MIT License](LICENSE) (see also [maps/LICENSE](maps/LICENSE)).
