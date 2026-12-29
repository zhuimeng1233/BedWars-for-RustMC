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
  <img src="https://img.shields.io/badge/Version-0.3.0-7c3aed?style=flat-square" alt="Version 0.3.0" />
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
  - **Player Showcase & Leaderboards**: scans all saved player records (including offline players) to display `minecraft:mannequin` champion statues and `minecraft:text_display` floating **Top 5 Wins / Kills / Beds** leaderboards. Captures signed skin `textures` via `player_login_profile` into local player records only (never bundled into `.hmod` or Git), with automatic name/default fallback.
  - **Two-Level Navigation Menu**: Compass → Mode Selector (Survival / BedWars) → Map Selector (auto-discovers built-in and custom maps); the hotbar bed opens the Map Selector directly.
  - **NPC Drift Recovery**: periodically snaps displaced Hub/Shop villagers back to configured coordinates if accidentally moved (e.g., by `/tp @e`). Survival saves leave vanilla `playerdata` intact on logout.

- **Two Built-in Original MIT Maps (No External Downloads)**

| Map ID | Name | Teams & Scale | Size / Blocks | Void Y / Chests |
| --- | --- | --- | --- | --- |
| `autumn_garden_4x5` *(default)* | Autumn Chinese Garden v3.1 | 4 Teams × up to 5 | `201×201` / `49,360` | `61×61` 3-story pavilion · `6` emerald gens (2 on 2F) · `void_y=-31` · Chests |
| `twin_castle_2x4` | Medieval Twin Castle | 2 Teams × up to 4 | `64×256` / `12,986` | `void_y=-31` · Team Chest + Ender Chest per island |

  - Enemy Team Chests are locked against looting and emptied automatically on match start/reset. Map switching wipes the **union of old and new bounds** while holding players safely in Spectator.
  - Extend or override maps under `world/horizon-mod-data/horizon_bedwars/maps/<id>/` (`config.json` + `map.rle`).

- **Fast-Paced BedWars Gameplay (`v0.3.0`)**
  - **XP + Diamond economy & 4× Emeralds**: picked-up iron (`+1`), gold (`+4`), and emerald (`+16`) auto-convert to XP levels; diamonds buy team upgrades. Center emerald single-point `1.0×` rate is boosted **4×** (`10s`/emerald; `autumn_garden_4x5` 6 points: `576 → 1440 XP/min`).
  - **Unified Kill Transfer & Unattributed Burn**: Player↔Player, Player↔AI, and AI↔AI kills transfer **`floor(xp * 0.7)` (no minimum floor) + `100%` diamonds** (overflow drops at killer's feet when inventory is full). Unattributed deaths (self-walk into void, >10s expired, self, teammate, departed killer) burn resources instead of transferring them to teammates.
  - **Configurable Time-Scaled Base Generators**: starts at **10 min**, steps every **5 min**, caps at **20 min** (`1.0x → 1.5x → 2.0x → 2.5x` by default), multiplying WITH diamond Forge upgrades.
  - **Updated Shop & Real Enchantments**:
    - Every weapon, armor piece, tool, shears, and bow carries **`minecraft:unbreakable`**; leather armor is team-dyed; **Ender Chests persist across in-match death & respawn**.
    - **Quick Bulk Buy (Shift-Click)**: for stackable items (blocks, arrows, golden apples, fireballs, TNT, ender pearls, bridge eggs), **left- and right-click both buy 1 pack**, while **Shift-click** buys up to a full stack (e.g., wool `x64`, end stone `x60`, pearl/bridge egg `x16`), automatically capped by current XP when balance is less than a full stack.
    - **Swords never auto-replace**: buying a sword always gives an extra sword without deleting existing ones, and team **Sharpness I–II** upgrades merge cleanly with other existing enchantments.
    - **Standalone tools**: wood/stone/iron/diamond/netherite pickaxes & axes are sold individually and vanish on death (no upgrade/downgrade tiers; shears remain permanent).
    - Includes **Netherite Sword (96 XP)**, **permanent Netherite Armor (128 XP)**, **Protection I–IV**, and **Knockback Stick (Knockback I)**.
  - **Fireball Tuning, Cooldowns & Friendly-Fire Rules**:
    - Fireball direct damage reduced (`0.38×`, capped at `5.0`) with boosted knockback impulse and preserved **fireball-jumping**; **`0.5s` cooldown** (`10` ticks). Live fireball/TNT tracking prevents neighboring TNT blasts from being misclassified.
    - **Explosives (Fireball & TNT) have NO teammate immunity** (shop NPCs & showcase statues stay protected; teammate kills grant zero reward). **Arrows and melee KEEP teammate friendly-fire immunity**.
  - **Always-Noon View, Zero-Gap Bridge Egg, Rescue Platform & Return Scroll**:
    - Hub and Arena players stay pinned to noon via per-player `set_time(6000)` (with bed sleeping blocked) without touching global `time set` or `gamerule`, leaving Survival Overworld clocks untouched.
    - **Bridge Egg (32 XP)** and **Rescue Platform (20 XP, `30s` cooldown)** use strict `custom_data` tag matching; Rescue Platform protects its center slime block from blasts and grants short Resistance II only when actually falling (no 100% invincibility).
    - **Return Scroll (20 XP, player-only, `60s` cooldown)**: right-click to channel **`5s`** standing still; **moving, explosions, knockback, or any incoming damage** cancels without consuming the scroll; scroll is consumed only upon successful teleport back to base.
    - Lava bucket pouring is blocked in the Arena and player-poured water is tracked & swept on reset while preserving landscape water. Players may directly extinguish `minecraft:fire` / `minecraft:soul_fire` anywhere in the Arena (no longer blocked by the placed-blocks check). Classic slow regen (`food=20`, `saturation=0.0`).

- **Virtual-Economy 3D A* Steve AI (Phase-1 Utilities + Defender Shell)**
  - **Clear team-size filling**: configure **Target Team Size (`1–5`)** and **Fill Own Team ON/OFF**.
  - **Lightweight virtual economy**: AI bots **never loot home-island drops**; instead they earn passive **`25%`** of their team's base generator XP rate (scaling with Forge & time multiplier), pick up **mid-island** XP drops only when truly idle (real `discard`), may **void-shop anywhere** (Defender bed-shell wrapping remains base-local), and can **void-bridge with wool** when stock hits zero while still paying **`0.25 XP/block`** (clamped at `-8.0` XP debt, never overwriting protected cells).
  - **Phase-1 utilities ONLY (no Golden Apple, no Return Scroll) + Defender bed-shell wrapping**: Bridge Egg, Rescue Platform (**`30s` cooldown**, matching players), upgraded Bow (synchronous summon + instant attribution + LOS + arc + wind-up + facing), Knockback Stick, material-aware virtual tools (incl. Netherite pick/axe), Heal Pool / Haste sync, Netherite sword/armor tiers, and Defender bed-shell wrapping (wool → planks → end stone). Excludes Golden Apple, Return Scroll, Fireball, TNT, Ender Pearl, Water Bucket, Ladder, and Potions.
  - **Safe physics & save resilience**: combat `hurt()`/`/damage` actions run deferred outside the `STATE` mutex, natural gravity replaces mid-air wool/feather-fall cheating, 3D LOS prevents mining beds through walls, half-slab start lift + safe `1..=10` ledge drops + coherent straight fallback walking prevent high-ledge trapping and spinning, **last-resort unattributed suicide** frees trapped bots after `8s` stalled when their bed is alive (paused during bed/wall mining and bow wind-up), winning bots stay during the 7s `Ending` celebration, and player saves use `#[serde(default)]` with one-time `.corrupt` backup, finiteness guards, and rollback protection.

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
- Minecraft / Horizon: `26.4.1` (`0ee5716f88bfaa425dfff7755b64244b5e99f17d`)
- Mixins: `4b21053b491513f3991272cca1898e39889de06c`
- Content API: `0.2`

```bash
horizon-launcher native-lock .
horizon-launcher native-build . --version nightly-2026-12-28-0ee5716 --server-output ./out --trust-native-code
```

Deploy the exported server binaries to your standalone Horizon server directory. Vanilla Horizon `26.4.1` clients connect directly.

---

## Project Layout

```text
horizon-bedwars/
├── horizon-mod.toml          # Horizon mod manifest (v0.3.0)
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
