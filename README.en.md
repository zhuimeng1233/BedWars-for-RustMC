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
  <img src="https://img.shields.io/badge/Maps-2%20Built--in%20MIT-7c3aed?style=flat-square" alt="2 Built-in MIT Maps" />
  <img src="https://img.shields.io/badge/Rust-2024-e34c26?style=flat-square" alt="Rust 2024" />
</p>

<p>
  <strong>Play out of the box — zero client mods required.</strong><br />
  A pure server-side native BedWars &amp; Lobby Hub mod for <strong>Horizon (Minecraft 26.4.1)</strong>.<br />
  Survival ↔ Lobby Hub ↔ BedWars (2 built-in original MIT maps · XP + Diamond economy · Bridge Eggs · Rescue Platforms · 3D A* Steve AI).
</p>

</div>

---

## Features

- **Three Isolated Zones in One Save (`RuntimeLevel`)**
  - Separates **Survival** (`minecraft:overworld`, `the_nether`, `the_end`), **Lobby Hub** (`horizon_bedwars:lobby`), and **BedWars Arena** (`horizon_bedwars:arena`) into dedicated void runtime dimensions.
  - Survival inventory, ender chest, coordinates, health, XP, and bed/anchor respawn config are snapshotted independently. Logging out in Survival leaves vanilla `playerdata` untouched so reconnecting (or uninstalling the mod) never loses items.
  - Anti-drop Hub hotbar items (`compass` / `red_bed` / `grass_block`) auto-restore every second; the Mode Selector jumps straight to **Survival**, **4-Team BedWars**, or **2-Team BedWars**.

- **Two Built-in Original MIT Maps (No External Downloads)**

| Map ID | Name | Teams & Scale | Size / Blocks | Highlights |
| --- | --- | --- | --- | --- |
| `autumn_garden_4x5` *(default)* | Autumn Chinese Garden | 4 Teams × up to 5 | `201×201` / `29,385` | Strict 90° symmetry, Chinese pavilions, poplar foliage, 0 wool |
| `twin_castle_2x4` | Medieval Twin Castle | 2 Teams × up to 4 | `64×256` / `12,986` | 180° corridor, twin stone castles, elevated walkways, 0 wool |

  - Switching maps automatically wipes the **union of old and new bounds** to leave zero floating remnants, holding waiting players safely in Spectator during the 1–2s import.
  - Drop custom `config.json` + `map.rle` files into `world/horizon-mod-data/horizon_bedwars/maps/<id>/` to extend or override maps.

- **Fast-Paced BedWars Gameplay**
  - **XP + Diamond economy**: picked-up iron (`+1` lvl), gold (`+4` lvl), and emerald (`+16` lvl) auto-convert into XP levels; physical diamonds remain solely for Team Upgrades.
  - **Classic slow natural regen**: food pinned at `20` with `0.0` saturation (full hunger bar, infinite sprint, slow `4s / 0.5-heart` vanilla regen only, no fast saturation healing).
  - **Signature utility items**:
    - **Bridge Egg** (`minecraft:egg`, 32 XP): 0.25-block raymarched 2-wide continuous team wool bridges with diagonal and vertical links.
    - **Rescue Platform** (`minecraft:blaze_rod`, 20 XP): right-click to spawn a 5×5 rounded team stained-glass + center slime-block platform under your feet (arrests fall velocity, brief resistance, 8s lifetime).
  - **Clean arena resets**: atomic `fill` bed removal (zero dropped bed items), persistent `placed_blocks.txt` tracking, immediate inventory clear & Adventure mode on match end, auto-reset when the last player disconnects, and a team-wool sweep safety net.

- **Configurable 3D A* Steve AI**
  - Uses native `minecraft:mannequin` Steve player models (no sunburn, `hide_description:1b`).
  - Zero-IPC 4-way **3D A*** pathfinding against the in-memory 3D box RLE collision grid with dynamic replanning on newly placed walls.
  - Real **bot-vs-bot combat** via `/damage` (hurt flash, knockback, sound, drops, respawn/elimination).
  - Team Selector includes **AI Bots ON/OFF**, **Bots/Team (`0–3`)**, and **AI Teammates ON/OFF** (**requires OP level 4**). Turning AI off enables pure PvP matches, including 2-player 1v1 duels on the 4-team map.

---

## Commands

| Command | Permission | Description |
| --- | :---: | --- |
| `/hub` / `/lobby` | Everyone | Return to the Lobby Hub |
| `/survival` | Everyone | Enter persistent Survival (restores saved state) |
| `/bedwars` | Everyone | Join the BedWars waiting room |
| `/bw join <red\|blue\|green\|yellow>` | Everyone | Pick a team (Chinese aliases supported) |
| `/bw start` | Everyone | Start the match |
| `/bw shop` / `/bw upgrade` | Everyone | Open Item Shop / Team Upgrades |
| `/bw maps` / `/bw status` | Everyone | List maps / view current status |
| `/bw ai <on\|off>` | **OP 4** | Toggle AI bots (off = pure PvP) |
| `/bw bots <0-3>` | **OP 4** | Set bots per team (`0` = no bots) |
| `/bw aiteammates <on\|off>` | **OP 4** | Toggle AI teammates on human teams |
| `/bw map <id>` | **OP 4** | Hot-switch built-in or custom map |
| `/bw end` / `/bw reset` | **OP 4** | End match / reset arena |
| `/bw rebuildmap` | **OP 4** | Wipe and re-import the active map |
| `/bw breakbed <team>` | **OP 4** | Force-break a team's bed |

> All configuration commands and the AI controls in the Team Selector require **OP level 4** (server console is always permitted).

---

## Build & Deploy

Pinned target in [horizon-mod.toml](horizon-mod.toml):
- Minecraft / Horizon: `26.4.1` (`0342a42bd8279d6d5ba4b06ef6f3271b797f5667`)
- Mixins: `4b21053b491513f3991272cca1898e39889de06c`
- Content API: `0.2`

```bash
horizon-launcher native-lock .
horizon-launcher native-build . --version nightly-2026-12-25-0342a42 --server-output ./out --trust-native-code
```

Deploy the exported server binaries to your standalone Horizon server directory. Vanilla Horizon `26.4.1` clients connect directly.

---

## Project Layout

```text
horizon-bedwars/
├── horizon-mod.toml          # Horizon mod manifest
├── Cargo.toml / Cargo.lock   # Rust dependencies and lockfile
├── LICENSE                   # MIT License
├── README.md / README.en.md  # Bilingual documentation (ZH / EN)
├── maps/
│   ├── LICENSE               # MIT License for built-in original maps
│   ├── autumn_garden_4x5/    # Autumn Chinese Garden (config.json + map.rle)
│   ├── twin_castle_2x4/      # Medieval Twin Castle (config.json + map.rle)
│   └── generator/            # Reproducible Python map generator
└── src/
    ├── lib.rs                # Hooks, OP 4 checks, and commands
    ├── keys.rs               # Cached block/item/effect registry keys
    ├── model.rs              # MapConfig, team geometry, and state structs
    ├── storage.rs            # Isolated Survival state persistence
    ├── hub.rs                # Lobby construction and transfers
    ├── arena.rs              # Multi-map importer, 3D collision cache, resets
    ├── builtin_maps.rs       # Pure-Rust embedded dual map module
    ├── game.rs               # Match loop, Bridge Egg, Rescue Platform
    ├── shop.rs               # Bilingual GUI menus and AI config controls
    └── ai.rs                 # 3D A* pathfinding and bot-vs-bot combat
```

---

## License

All code and both built-in maps are licensed under the [MIT License](LICENSE) (see also [maps/LICENSE](maps/LICENSE)).
