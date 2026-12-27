# Horizon BedWars & Hub

纯服务端 **Horizon** 原生模组（`horizon_bedwars`，Minecraft `26.4.1`），客户端无需安装任何模组即可直连。

在同一个存档内通过独立运行时维度隔离三大区域：**正常生存（`minecraft:overworld` 等） ↔ 大厅 Hub（`horizon_bedwars:lobby`） ↔ 起床战争竞技场（`horizon_bedwars:arena`）**。

> Server-side native Horizon mod (`side = "server"`, `api = "0.2"`) providing an isolated Lobby Hub and 4-team BedWars mini-game with XP + Diamond economy, Bridge Eggs, Rescue Platforms, and 3D A* Steve AI bots.

## 核心特性

- **内置原创 MIT 双地图，开箱即玩（零外部下载）**：
  - **`autumn_garden_4x5`（秋韵园林）**：4 队 × 最多 5 人，严格 90° 四向对称（中式歇山亭、杨木斑驳林、石英小亭前哨、0 羊毛）。
  - **`twin_castle_2x4`（双堡走廊）**：2 队 × 最多 4 人，64×256 狭长 180° 对称走廊（双层古堡要塞、高架马道、错位钻石哨塔、0 羊毛）。
  - 支持 `/bw maps`、`/bw map <id>` 在线热切换，自动清空并集边界防残留浮岛；亦支持在 `world/horizon-mod-data/horizon_bedwars/maps/<id>/` 挂载自定义 `config.json` + `map.rle` 覆盖。
- **大厅 Hub 跳转与隔离存档**
  - 正常生存的背包、末影箱、坐标、血量、经验与重生点自动独立保存，进出大厅/床战互不覆盖。
  - 大厅 NPC 与快捷栏指南针（`compass` / `red_bed` / `grass_block`）防丢弃并每秒自动补齐。
  - 共享 `world` 存档，但大厅与竞技场均为独立的虚空 `RuntimeLevel` 维度。
- **四队起床战争（BedWars）**
  - **经验 + 钻石双货币**：拾取铁锭（`+1` 级）、金锭（`+4` 级）、绿宝石（`+16` 级）自动换算为经验等级；仅保留实体钻石用于购买队伍升级。
  - **道具商店（经验购买）**：方块、武器、永久护甲、工具、弓箭，以及实用道具（金苹果、烈焰弹、自动点燃 TNT、末影珍珠、水桶、**搭桥蛋**、**自救平台**）。
    - **搭桥蛋（`minecraft:egg`，32 经验）**：`0.25` 格步进射线插值，铺设连续 2 格宽队伍羊毛桥并自动补齐斜向与竖向衔接块，不覆盖原有地图。
    - **自救平台（`minecraft:blaze_rod`，20 经验）**：右键在脚下生成 `5×5` 圆角队伍染色玻璃 + 中心粘液块平台，清零坠落速度并赋予短暂高阶抗性，8 秒后自动消失。
  - **经典慢速自然回血**：饱食度固定 `20` 且 `saturation = 0.0`（满格鸡腿条、无限疾跑、关闭 `0.5s` 饱和快回，保留温和的 `4s / 0.5❤` 原版自然回血与金苹果/治愈光环）。
  - **3D A* Steve AI 对手**：使用 `minecraft:mannequin`（默认史蒂夫玩家模型，无日晒烧伤），基于内存碰撞网格做四向受限 3D A* 寻路与动态重规划，不穿墙；AI 之间会互相攻击、争夺最近敌方目标与拆床。
  - **防残留重置**：原子 `fill` 清床防床物品掉落；`placed_blocks.txt` 持久化追踪放置方块；结算期 `Ending` 立即清空背包并切回冒险模式；最后一名玩家断线自动重置场地；导入与碰撞表跳过 `*_wool` 并附带四队羊毛兜底清扫。

## 指令一览

| 指令 | 说明 |
| --- | --- |
| `/hub` / `/lobby` | 返回大厅 Hub |
| `/survival` | 进入正常生存（自动恢复独立进度） |
| `/bedwars` | 进入起床战争等待室 |
| `/bw join <red\|blue\|green\|yellow>` | 选择队伍（支持中文 `红/蓝/绿/黄`） |
| `/bw start` | 开始对局（支持单人 + AI 对战） |
| `/bw ai <on\|off>` | 开关 AI 对战（关闭后可 2 人在 4 队图纯玩家单挑） **[需 OP 4]** |
| `/bw bots <0-3>` | 设置每队 AI 数量（`0` = 全场无 AI） **[需 OP 4]** |
| `/bw aiteammates <on\|off>` | 开关 AI 队友（给有玩家的队伍也补充 AI） **[需 OP 4]** |
| `/bw maps` / `/bw map <id>` | 查看地图 / 在线切换地图 **[切图需 OP 4]** |
| `/bw shop` / `/bw upgrade` | 打开道具商店 / 队伍升级 |
| `/bw end` / `/bw reset` | 结束 / 重置当前场地 **[需 OP 4]** |
| `/bw rebuildmap` | 清空并重新导入竞技场地图 **[需 OP 4]** |
| `/bw breakbed <team>` | 强制摧毁指定队伍床位 **[需 OP 4]** |
| `/bw status` | 查看人数、阶段与放置方块统计 |

## 内置地图与自定义扩展

本仓库内嵌两张原创 **MIT** 协议起床战争地图（原始文件位于 `maps/`，由生成脚本与 `src/builtin_maps.rs` 打包进 `.hmod`，零外部下载）：

| 地图 ID | 名称 | 队伍与规模 | 尺寸 / 方块 |
| --- | --- | --- | --- |
| `autumn_garden_4x5` *(默认)* | 秋韵园林 · Autumn Chinese Garden | 4 队 × 最大 5 人 | `201×201` / `29,385` 块 |
| `twin_castle_2x4` | 双堡走廊 · Medieval Twin Castle | 2 队 × 最大 4 人 | `64×256` / `12,986` 块 |

亦支持放置自定义地图到 `world/horizon-mod-data/horizon_bedwars/maps/<id>/config.json` 和 `map.rle`，然后执行 `/bw map <id>` 动态加载。

## 环境与构建

当前 `horizon-mod.toml` 固定目标版本：
- Minecraft / Horizon：`26.4.1`（`0342a42bd8279d6d5ba4b06ef6f3271b797f5667`）
- Mixins：`4b21053b491513f3991272cca1898e39889de06c`
- Content API：`0.2`

使用 Horizon Launcher 构建服务端输出目录：

```bash
horizon-launcher native-lock .
horizon-launcher native-build . --version nightly-2026-12-25-0342a42 --server-output ./out --trust-native-code
```

将输出目录中的 `horizon_bedwars.dll`、`horizon_patch.dll`、`horizon-engine.exe` 与 `native-mods.json` 部署到你的独立 Horizon 服务端目录即可。客户端使用原版 Horizon `26.4.1` 直连。

## 目录结构

```text
horizon-bedwars/
├── horizon-mod.toml          # Horizon 模组清单
├── Cargo.toml / Cargo.lock   # Rust 依赖与锁文件
├── LICENSE                   # MIT 许可证
├── maps/
│   ├── LICENSE               # 内置原创地图 MIT 许可证
│   ├── autumn_garden_4x5/    # 秋韵园林（4 队，config.json + map.rle）
│   ├── twin_castle_2x4/      # 双堡走廊（2 队，config.json + map.rle）
│   └── generator/            # 可复现地图生成脚本
└── src/
    ├── lib.rs                # 事件钩子与指令入口
    ├── keys.rs               # 方块/物品/药水注册表缓存
    ├── model.rs              # 状态结构、队伍坐标与常量
    ├── storage.rs            # 生存模式隔离存档
    ├── hub.rs                # 大厅构建与跳转
    ├── arena.rs              # 地图导入、碰撞缓存与重置清扫
    ├── game.rs               # 对局循环、搭桥蛋与自救平台
    ├── shop.rs               # GUI 菜单（选模式/选队/商店/升级）
    └── ai.rs                 # 3D A* 寻路与 Bot-vs-Bot 战斗
```

## 开源协议

- 本项目全部代码与内置地图采用 [MIT License](LICENSE)（地图许可另见 `maps/LICENSE`）。

## English Overview

**Horizon BedWars & Hub** is a pure server-side native mod (`side = "server"`, `api = "0.2"`) for **Horizon** (Minecraft `26.4.1`). Vanilla Horizon clients connect with zero client-side mods required.

- **Three isolated zones** in one save via separate void `RuntimeLevel` dimensions:
  - **Survival** (`minecraft:overworld`, `the_nether`, `the_end`) — persistent progress (inventory, ender chest, position, health, XP, respawn) saved independently.
  - **Lobby Hub** (`horizon_bedwars:lobby`) — floating hub with bilingual Mode Selector (`Survival`, `4-Team BedWars`, `2-Team BedWars`), NPCs, and anti-drop compass.
  - **BedWars Arena** (`horizon_bedwars:arena`) — instant reset, atomic bed removal, team wool sweep, and persistent `placed_blocks.txt` tracking.
- **Two embedded original MIT maps** (zero external downloads, hot-switchable from the Lobby Mode Selector or `/bw map <id>`):
  - `autumn_garden_4x5` — **Autumn Chinese Garden** (4 teams × up to 5 players, strict 90° symmetry, 0 wool blocks).
  - `twin_castle_2x4` — **Medieval Twin Castle** (2 teams × up to 4 players, 64×256 corridor, 0 wool blocks).
- **Gameplay highlights**:
  - **XP + Diamond economy**: iron (`+1` lvl), gold (`+4` lvl), emerald (`+16` lvl) convert to XP levels on pickup; diamonds buy team upgrades.
  - **Bridge Egg** (`minecraft:egg`, 32 XP): 0.25-block raymarched 2-wide continuous wool bridges with diagonal/vertical link blocks.
  - **Rescue Platform** (`minecraft:blaze_rod`, 20 XP): spawns a temporary 5×5 rounded team stained-glass + slime-block platform under your feet (8s lifetime).
  - **Food & Regen**: food pinned at `20` with `0.0` saturation (full bar, infinite sprint, slow `4s / 0.5❤` vanilla regen only, no fast saturation regen).
  - **3D A* Steve AI bots**: `minecraft:mannequin` models with collision-grid pathfinding (no phasing through walls) and bot-vs-bot combat via `/damage`.
- **Commands**: `/hub`, `/survival`, `/bedwars`, `/bw maps`, `/bw join <team>`, `/bw start`, `/bw shop`, `/bw upgrade`, `/bw status`. **OP level 4 required for configuration commands**: `/bw ai <on|off>`, `/bw bots <0-3>`, `/bw aiteammates <on|off>`, `/bw map <id>`, `/bw end`, `/bw reset`, `/bw rebuildmap`, `/bw breakbed <team>` (plus Team Selector AI toggles).
- **Note**: Disabling AI (`ai off` or `bots 0`) allows pure PvP matches, including 2-player 1v1 duels on the 4-team map (`autumn_garden_4x5`). Enabling `aiteammates on` also spawns AI teammates on human teams.
- **Build**: `horizon-launcher native-lock . && horizon-launcher native-build . --version nightly-2026-12-25-0342a42 --server-output ./out --trust-native-code`.
- **License**: [MIT](LICENSE).
