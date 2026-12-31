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
  <img src="https://img.shields.io/badge/Version-0.4.0-7c3aed?style=flat-square" alt="Version 0.4.0" />
  <img src="https://img.shields.io/badge/Rust-2024-e34c26?style=flat-square" alt="Rust 2024" />
</p>

<p>
  <strong>Play out of the box — zero client mods required.</strong><br />
  A pure server-side native BedWars &amp; Lobby Hub mod for <strong>Horizon (Minecraft 26.4.1 · nightly-2026-12-31-b7fad5b)</strong>.<br />
  Multi-Room Concurrency · 58 Live-Reloadable Rules · Per-Room Chat Isolation · Ready-Vote Start · Auto ZH/EN i18n · 3 Built-in MIT Maps · Potions &amp; Blindness Trap · Upgraded 3D A* AI.
</p>

</div>

---

## Key Features (`v0.4.0`)

- **Isolated Zones & Multi-Room Architecture**
  - Runs **Survival** (`minecraft:overworld`, `the_nether`, `the_end`), **Lobby Hub** (`horizon_bedwars:lobby`), and **concurrent BedWars arenas** (`horizon_bedwars:arena`, `horizon_bedwars:arena/r2`, …) in dedicated void `RuntimeLevel` dimensions.
  - **Multi-Room System**: `/bw room list | create [map] | join <id> | close <id>` plus a Lobby Room Selector GUI. Empty dynamic rooms auto-reclaim after `empty_room_reclaim_seconds` (default `60s`, `0` disables). Default `max_rooms = 4` (configurable `1..=16`; empirically verified 14 concurrent arenas + 1 lobby = 15 runtime levels on Horizon `1230` with graceful `CapReached` handling; `1231` has zero breaking changes across all 898 used API items).
  - **Ready-Vote Start (`6s` countdown / final `3s` locked)**: solo players start immediately via Nether Star or `/bw start`; multiplayer players toggle Ready (`x/n` broadcast & sidebar counter) and countdown begins once everyone is ready (new joins pause countdown). Includes `0.4s` dual-hook debounce, allows cancelling during the first `3s` (solo & multi), and locks during the final `3s` (`countdown_lock_seconds`); OP 4 `/bw forcestart` remains available.
  - **Per-Zone / Per-Room Chat Isolation**: `server_chat` and `chat_recipient` isolate public chat, `/say`, and `/me` across Survival, Lobby, and each room ID with colored `[Prefix][Name] message` formatting (`chat_isolation = true`). Under `chat_op_bypass = true`, OP 4 sends and receives across all rooms.
  - **Configurable Lobby Hub & Player Showcase**: custom hubs under `hubs/<id>/` hot-switch via `/hub switch <id>` (**OP 4**). East Showcase Plaza renders Top 5 Wins/Kills/Beds champion statues and leaderboards (compatible with `v0.2.x`/`v0.3.0` player records via `#[serde(default)]`).
  - **Two-Level Menus & Bug Report Entry**: Compass → Mode Selector → Map / Room Selector; hotbar bed jumps directly to Map Selector; includes a dedicated **Bug Report** button.

- **Three Built-in Original MIT Maps (No External Downloads)**

| Map ID | Name | Teams & Scale | Size / Voxels | Void Y / Highlights |
| --- | --- | --- | --- | --- |
| `autumn_garden_4x5` *(default)* | Autumn Chinese Garden v3.1 | 4 Teams × up to 5 | `201×201` / `49,002` | `6` emerald gens (2 on 2F) · `304` landscape water · `void_y=-31` · Chests |
| `shattered_glacier_4x5` *(new)* | Shattered Glacier Archipelago v1.0 | 4 Teams × up to 5 | `14,260` RLE / `29,618` | `6` emerald gens (incl. 2 high pedestals) · `0` wool · `void_y=-31` · 4 symmetric chest pairs |
| `twin_castle_2x4` | Medieval Twin Castle | 2 Teams × up to 4 | `64×256` / `12,986` | `void_y=-31` · Team Chest + Ender Chest per island |

  - Custom maps can be dropped under `world/horizon-mod-data/horizon_bedwars/maps/<id>/` (`config.json` + `map.rle`).

- **58 Hot-Reloadable Rules & `server_config.json`**
  - Covers `match` (forced draw timeout, auto bed break, **`6s` countdown + final `3s` lock**, respawn, always noon), `combat` (**`fireball_ignite` default `false`**, cooldown/damage mult/cap/knockback mult, rescue CD, return scroll, FF toggles, lava/water toggles), `economy` (emerald/diamond base rates, kill XP ratio, time scaling), `potion_trap` (costs/durations/CD/queue cap), `room_ai` (`max_rooms`, **`empty_room_reclaim_seconds`**, `auto_rotate_map`, **`start_vote_require_all`**, **`chat_isolation` / `chat_op_bypass`**, default map, AI defaults, **`ai_mine_path_penalty`**, **`ai_defender_start_delay_ticks`**, stuck suicide), and `feedback` (optional server owner contact/URL).
  - Supports **global live edits** (`/bw rule <key> <val>`, persisted to `server_config.json`) and **per-room overrides** (`/bw rule room <key> <val>` / `/bw roomrule`).
  - **Corrupt-Config Safety**: malformed `server_config.json` triggers a single `.corrupt.<tick>.bak` backup and locks config writes to read-only RAM mode without overwriting the damaged file.
  - **Server-Side Tab Completion**: custom Brigadier `CommandArgumentType` providers deliver Tab completion and tooltips for rules, languages, toggles, teams, categories, and live map/room IDs.

- **Auto Client-Locale i18n & Attribution**
  - Uses Horizon `1230` `PlayerRef::locale` for automatic ZH/EN selection, overridable per player via `/bw lang <auto|zh|en>` (persisted in player records).
  - `/bw bug` / `/bw feedback` displays hardcoded author **`zhuimeng1233`**, clickable **GitHub Issues URL**, and copyable diagnostic summary; optional `server_owner_contact` / `server_social_url` stay hidden when empty.

- **New Gameplay & Bug Fixes (`v0.4.0`)**
  - **Potions Shop Tab (tab 7)**: **Speed II (45s / 16 XP)**, **Jump Boost V (45s / 16 XP)**, **Strength I (30s / 32 XP)**. Empty glass bottles are cleared automatically via `living_entity_use_item_finish`. (Invisibility potion is intentionally omitted pending client-side worn-appearance support in Horizon.)
  - **Blindness Trap (Upgrade slot 13)**: triggers **Blindness + Slowness** when enemies approach home base; default queue cap `3`, per-team **`60s` cooldown**, live counter on Sidebar.
  - **Fireball Ignite Off by Default**: `fireball_ignite = false` queues same-tick blast-box fire clearing in `level_tick_post`; extinguishing `fire` / `soul_fire` remains allowed everywhere in the Arena.
  - **Auto Bed Break & Forced Draw**: optional `auto_bed_break_enabled` breaks all remaining beds at the configured minute; `draw_timeout_minutes` (default 60) ends stalled matches in a draw; `auto_rotate_map` rotates maps between matches.
  - **Fix: AI Bed-Mining Through Blocks & Spawn Burying**: exact **3D Amanatides–Woo voxel DDA** + **edge/corner supercover checks** + **sealed-face guard** + live **`level.block()` verification** (fail-closed) and commit-tick re-check; AI spawns and respawns in a true **horizontal row** perpendicular to `spawn -> bed` directly at `bot.pos`; Defender AI waits **`4s`** (`ai_defender_start_delay_ticks = 80`) before wrapping; A\* mining penalty raised to **`260`** (`ai_mine_path_penalty`); removed stale `stuck_ticks = 0` reset in fallback walking and oriented fallback toward `goal_f` to escape 2×2 junctions.
  - **Fix: Shift-Placing Blocks Directly on Beds**: `right_click_block` permits Shift + right-click (`is_shift_key_down`) with an item directly onto `*_bed` and chests/ender chests while keeping lava/water/special-item guards active — no more server rollback.
  - **Fix: Dark First Match / New Room Sky**: moved per-player `PlayerRef::set_time(6000, false)` into each dimension's own in-place `level_tick_post` (including while maps are importing) so `set_time` is never dropped across levels and never touches the Survival Overworld clock.
  - **Staged Event Sidebar**: displays the nearest upcoming match milestone in order (`Gen 1.5x → 2.0x → 2.5x` → `Bed Break` when enabled → `Draw In`), plus `Ready: x/n` during multiplayer waiting.
  - **All `v0.3.0` Core Rules Preserved**: XP + Diamond economy with 4× center emerald rate, unified `0.7×` XP (no floor) + `100%` diamond kill transfer, unattributed death burn, non-replacing swords with Sharpness merging, standalone death-dropping tools (permanent shears), Shift bulk-buy, persistent Ender Chests, Return Scroll (player-only / 5s channel / 60s CD), Rescue Platform (30s CD / blast-proof slime center), explosive FF enabled / arrow & melee FF disabled by default.

- **Multi-Room Performance Optimizations**
  - Single-pass `all_entities()` / `item_entities()` snapshot per room per `level_tick_post`; single `inventory_slots()` read per player tick.
  - Native API calls replace high-frequency commands (AI `teleport_to` with idle skip, `set_hand_item`/`set_equipment`, `EntityRef::remove`, native `spawn_item`, single-snapshot NPC drift check).
  - Compact **`SolidVoxelGrid`** bitset for static map collision, reused **`AstarScratch`** buffers, staggered A* cap (`<=3` repaths/tick/bot, skip unchanged goals), dirty-checked sidebars, and dirty-flagged throttled `placed_blocks.txt` saves (100 ticks).

---

## Commands

### General & Multi-Room

| Command | Permission | Description |
| --- | :---: | --- |
| `/hub` / `/lobby` | Everyone | Return to the Lobby Hub |
| `/survival` / `/bedwars` | Everyone | Enter Survival / auto-match into BedWars |
| `/bw room list` | Everyone | List all rooms and counts |
| `/bw room create [map]` | Everyone | Create a new room (defaults to `default_map_id`) |
| `/bw room join <id>` | Everyone | Join a specific room |
| `/bw room close <id>` | **OP 4** | Close and clean up a dynamic room |
| `/bw lang <auto\|zh\|en>` | Everyone | Set personal language preference |
| `/bw bug` / `/bw feedback` | Everyone | Show author attribution, GitHub Issues link & diagnostics |
| `/bw join <team>` / `/bw start` / `/bw leave` | Everyone | Select team / start / leave to Hub |
| `/bw shop` / `/bw upgrade` | Everyone | Open Item Shop (incl. Potions) / Upgrades (incl. Blindness Trap) |
| `/bw maps` / `/bw status` | Everyone | List maps / view runtime status |

### Admin Rules & Match Control (**OP 4** / Console)

| Command | Description |
| --- | --- |
| `/bw rule list [cat]` | List rules and effective values (`*` marks room overrides) |
| `/bw rule <key> [val]` | Inspect or update global rule (persisted to `server_config.json`) |
| `/bw rule room <key> <val>` / `/bw roomrule <key> <val>` | Override rule for current room only |
| `/bw rule reset [key]` | Reset one or all rules to defaults |
| `/bw map <id>` / `/bw rebuildmap [id]` | Hot-switch or rebuild current room map |
| `/bw teamsize <0-5>` / `/bw ai <on\|off>` / `/bw fillteam <on\|off>` | Configure AI filling |
| `/bw voidy <-64-120>` / `/bw genrate [start step max]` | Adjust void height / generator scaling |
| `/bw forcestart` / `/bw restart` / `/bw reset` / `/bw forceend [team]` | Match lifecycle controls |
| `/bw tpall <hub\|arena\|wait>` / `/bw killbots` / `/bw breakbed <team>` | Utility controls |
| `/hub maps` / `/hub switch <id>` / `/hub rebuild` / `/hub showcase` | Lobby management |

---

## Build & Deploy

Pinned target in [horizon-mod.toml](horizon-mod.toml):
- Minecraft / Horizon: `26.4.1` (`b7fad5b4222906033b3a3621924169e9256b1eee` · `nightly-2026-12-31-b7fad5b`)
- Mixins: `4b21053b491513f3991272cca1898e39889de06c`
- Content API: `0.2`

```bash
horizon-launcher native-lock .
horizon-launcher native-build . --version nightly-2026-12-31-b7fad5b --server-output ./out --trust-native-code
```

Deploy the exported server directory to your Horizon server; vanilla Horizon `26.4.1` clients connect with no client mod required.

---

## Project Layout

```text
horizon-bedwars/
├── horizon-mod.toml          # Horizon mod manifest (v0.4.0)
├── Cargo.toml / Cargo.lock   # Rust dependencies & lockfile
├── LICENSE                   # MIT License
├── README.md / README.en.md  # Bilingual documentation (ZH / EN)
├── hubs/default_hub/         # Embedded default hub reference config & RLE
├── maps/
│   ├── autumn_garden_4x5/    # Autumn Chinese Garden v3.1
│   ├── shattered_glacier_4x5/# Shattered Glacier Archipelago v1.0 (no world/*.mca)
│   ├── twin_castle_2x4/      # Medieval Twin Castle
│   └── generator/            # Reproducible Python map generators
└── src/
    ├── lib.rs                # Hooks, Shift-place bed fix, multi-room tick, commands
    ├── config.rs             # server_config.json, 58 rules, corrupt backup lock
    ├── i18n.rs               # Auto locale (PlayerRef::locale) & ZH/EN strings
    ├── commands.rs           # Brigadier custom argument types & Tab completion
    ├── keys.rs               # Registry cache, SNBT gear & potion factory
    ├── model.rs              # HubState / RoomState / SolidVoxelGrid / AstarScratch
    ├── storage.rs            # Isolated Survival state & leaderboard scan
    ├── hub.rs                # Configurable hub, showcase & single-snapshot NPC guard
    ├── arena.rs              # Multi-map importer, fire sweep & bitset cache
    ├── game.rs               # Multi-room loop, potions/traps/auto-bed/draw/scoreboard
    ├── shop.rs               # Shop (incl. Potions), Upgrades (Blindness Trap), Room GUI
    └── ai.rs                 # 3D DDA bed LOS, native APIs & virtual-economy AI
```

---

## License

All code and built-in original maps/hubs are licensed under the [MIT License](LICENSE) (map pack attributions in root `LICENSE` and [maps/LICENSE](maps/LICENSE)).
