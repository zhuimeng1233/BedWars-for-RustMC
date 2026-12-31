<div align="center">

# 起床战争 · Horizon BedWars & Hub

<p>
  <a href="https://github.com/zhuimeng1233/BedWars-for-RustMC">GitHub 仓库</a>
  ·
  <a href="https://github.com/zhuimeng1233/BedWars-for-RustMC/releases">发布下载</a>
  ·
  <a href="https://github.com/zhuimeng1233/BedWars-for-RustMC/issues">问题反馈</a>
  ·
  <a href="README.en.md"><strong>English</strong></a>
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
  <strong>开箱即玩，原版客户端零安装直连。</strong><br />
  专为 <strong>Horizon (Minecraft 26.4.1 · nightly-2026-12-31-b7fad5b)</strong> 打造的纯服务端原生起床战争与大厅跳转模组。<br />
  多房间并发 · 58 项可热更规则 · 按房间聊天隔离 · 全员准备投票开局 · 中英双语自动识别 · 三张内置 MIT 原创地图 · 药水商店与失明陷阱 · 升级版 3D A* AI。
</p>

</div>

---

## 核心特性（`v0.4.0`）

- **三域隔离与多房间并发大厅**
  - 通过独立虚空 `RuntimeLevel` 隔离 **正常生存（`minecraft:overworld` 等）**、**大厅 Hub（`horizon_bedwars:lobby`）** 与 **多间起床战争竞技场（`horizon_bedwars:arena`、`horizon_bedwars:arena/r2`…）**。
  - **多房间系统**：支持 `/bw room list | create [map] | join <id> | close <id>` 以及大厅房间列表 GUI；空闲动态房间自动回收（`empty_room_reclaim_seconds` 默认 `60s`，`0` 为禁用），默认并发上限 `max_rooms = 4`（可调 `1..=16`，实测 Horizon `1230` 至少可同时稳定承载 14 间并发竞技场 + 1 座大厅共 15 个运行时维度，并优雅处理 `CapReached`；`1231` 与 `1230` 所用 898 项 API 零变化）。
  - **准备投票开局（默认 `6s` 倒计时 / 最后 `3s` 锁定）**：单人右键下界之星或 `/bw start` 直接开始倒计时；多人模式下切换准备状态并播报 `x/n`（侧边栏显示 `准备就绪: x/n`），全员准备才触发倒计时（新玩家加入自动暂停倒计时）；内置 `0.4s` 防抖防止双钩子连击，前 `3s` 可取消（含单人）、最后 `3s` 锁定（`countdown_lock_seconds` 可配）；OP 4 仍保留 `/bw forcestart` 强开。
  - **按分区/房间聊天隔离**：挂载 `server_chat` 与 `chat_recipient` 按 **生存 / 大厅 / 房间 ID** 隔离公屏与 `/say`、`/me`，并附加 `[前缀][名字] 消息` 颜色格式（`chat_isolation` 默认 `true`）；`chat_op_bypass`（默认 `true`）下 OP 4 跨房收发不受限制。
  - **可配置大厅 & 玩家展示台**：支持 `hubs/<id>/` 自定义大厅热切换（**OP 4**），东侧展示广场自动扫描历史战绩（兼容 `v0.2.x`/`v0.3.0` 存档 `#[serde(default)]`）并渲染 Top 5 冠军雕像与悬浮榜单；登录缓存签名皮肤仅存于本地存档，不随 `.hmod` / Git 分发。
  - **二级菜单跳转**：指南针 → 模式选择（生存 / 起床战争）→ 地图与房间选择；快捷栏红床直达地图选择；大厅导航面板内置 **Bug 反馈** 入口。

- **内置三张原创 MIT 地图（零外部下载）**

| 地图 ID | 名称 | 队伍与规模 | 尺寸 / 方块数 | 虚空高度 / 关键特性 |
| --- | --- | --- | --- | --- |
| `autumn_garden_4x5` *(默认)* | 秋韵御苑 · Autumn Chinese Garden v3.1 | 4 队 × 最多 5 人 | `201×201` / `49,002` | `6` 绿宝石点（二楼 2 个）· `304` 景观水 · `void_y=-31` · 对称箱子+末影箱 |
| `shattered_glacier_4x5` *(新增)* | 极渊浮冰裂谷 · Shattered Glacier Archipelago | 4 队 × 最多 5 人 | `14,260` RLE / `29,618` | `6` 绿宝石点（含高台 2 个）· `0` 羊毛 · `void_y=-31` · 4 组对称箱子+末影箱 |
| `twin_castle_2x4` | 双堡走廊 · Medieval Twin Castle | 2 队 × 最多 4 人 | `64×256` / `12,986` | `void_y=-31` · 每队队伍箱子 + 末影箱 |

  - 支持在 `world/horizon-mod-data/horizon_bedwars/maps/<id>/` 放置自定义 `config.json` + `map.rle` 热加载扩展。

- **58 项服务端热更规则 & `server_config.json`**
  - 涵盖 `match`（强制平局超时、自动毁床时间、**`6s` 开局倒计时与最后 `3s` 锁定**、复活秒数、常驻正午）、`combat`（**烈焰弹引燃开关 `fireball_ignite` 默认 `false`**、冷却/伤害倍率/封顶/击退倍率、自救冷却、回城卷轴、友伤开关、岩浆/水桶限制）、`economy`（绿宝石/钻石基础速率、击杀经验转移比、时间增产节点）、`potion_trap`（药水与陷阱价格/时长/冷却/队列上限）、`room_ai`（最大房间数、**空房回收秒数**、自动轮换地图、**全员准备投票开局**、**聊天隔离与 OP 4 豁免**、AI 默认配置、**寻路拆块惩罚 `ai_mine_path_penalty`** 与 **守家开局延迟包床 `ai_defender_start_delay_ticks`**）、`feedback`（可选服主联系方式/社区链接）。
  - 支持 **全局热更（`/bw rule <key> <val>`，持久化至 `server_config.json`）** 与 **单房间临时覆写（`/bw rule room <key> <val>` / `/bw roomrule`）**。
  - **损坏保护**：若 `server_config.json` 解析损坏，仅生成一次 `.corrupt.<tick>.bak` 备份并自动锁定为只读内存模式，绝不静默覆写原损坏文件。
  - 全量指令接入服务端 Brigadier 自定义参数（`CommandArgumentType`）支持 **Tab 补全与参数提示**（动态同步可用地图与房间 ID）。

- **中英双语自动识别 & 硬编码版权归属反馈**
  - 利用 Horizon `1230` 原生 `PlayerRef::locale` 自动匹配 `zh` / `en`，支持玩家随时 `/bw lang <auto|zh|en>` 切换并独立持久化（侧边栏、标题、聊天播报、商店、升级、提示全量双语）。
  - `/bw bug` / `/bw feedback` 固定展示作者 **`zhuimeng1233`** 与 **GitHub Issues 链接**（支持点击打开与一键复制诊断摘要）；可选 `server_owner_contact` / `server_social_url` 默认空串且为空时自动隐藏。

- **新增玩法与核心修复（`v0.4.0`）**
  - **药水商店页（第 7 页签）**：新增 **速度 II（45s / 16 XP）**、**跳跃提升 V（45s / 16 XP）**、**力量 I（30s / 32 XP）**；通过 `living_entity_use_item_finish` 喝完自动清理空玻璃瓶。（注：因当前 Horizon 客户端尚未支持服务端控制隐身护甲/手持外观隐藏，暂不上线隐身药水。）
  - **失明陷阱（团队升级槽 13）**：敌方靠近己方基地触发 **失明 + 缓慢**，默认队列上限 `3` 个、每队 **`60s` 冷却**，并在侧边栏实时显示剩余陷阱数量。
  - **烈焰弹默认禁引燃**：`fireball_ignite` 默认 `false`，在 `level_tick_post` 同 tick 清扫爆炸周边火焰；仍支持玩家直接打灭火焰（`fire` / `soul_fire`）。
  - **自动毁床 & 强制平局**：可选 `auto_bed_break_enabled` 到点全图毁床（不依赖玩家原版命令）及 `draw_timeout_minutes`（默认 60 分钟）超时平局结算；支持 `auto_rotate_map` 赛后自动轮换地图。
  - **修复 AI 隔墙/隔方块挖床与同队开局互埋**：重写为精确 **3D Amanatides–Woo 体素 DDA 射线** + **棱角 supercover 检测** + **全朝向密封面拦截** + 真实世界 `level.block()` 核验（缺失区块 fail-closed）与摧毁前最终 tick 二次复核；AI 出生与复活改按 `spawn -> bed` 垂直方向**横向一字排开**直接召唤于 `bot.pos`，守家 AI 开局延迟 **`4s`**（`ai_defender_start_delay_ticks = 80`）再包床；A\* 拆块惩罚提高至 **`260`**（`ai_mine_path_penalty`）；修复回退步行误清 `stuck_ticks` 导致的 2×2 十字路循环。
  - **修复按住 Shift 直接在床上放方块回退**：`right_click_block` 在玩家存活、按住 Shift（`is_shift_key_down`）且手持物品时放行床与箱子/末影箱顶部的方块放置，不再误发 `Fail` 回滚包。
  - **修复首局与新房间天黑**：将按玩家 `PlayerRef::set_time(6000, false)` 迁入目标维度自己的 in-place `level_tick_post`（包括加载地图期间），不再被切维度清掉或因跨维度返回 `false`，且完全不碰生存主世界时钟。
  - **侧边栏阶段事件倒计时**：按时间最近优先展示 `增产 1.5x → 2.0x → 2.5x` → `破床倒计时`（开启时）→ `强平倒计时`，等待阶段多人时同步显示 `准备就绪: x/n`。
  - **保留 `v0.3.0` 全部经典规则**：经验+钻石双货币与 4× 中岛绿宝石、统一 `0.7×` 经验（无保底）+ `100%` 钻石击杀转移、无归属死亡销毁资源、剑不替换且锋利合并附魔、独立工具死亡掉落（剪刀永久）、Shift 一键买整组、末影箱死亡保留、回城卷轴（仅玩家 / 5s 引导 / 60s CD）、自救平台（30s CD / 中心防爆粘液块）、爆炸物不免友伤 / 弓箭近战保留防友伤。

- **多房间性能优化**
  - **单次快照复用**：每房间 `level_tick_post` 仅扫描一次 `all_entities()` / `item_entities()` 供刷怪/拾取/投射物/AI 共享；玩家 `server_tick` 合并为单次 `inventory_slots()`。
  - **原生 API 替代命令风暴**：AI 移动（空闲跳过）、装备手持/盔甲切换、实体清理、资源掉落与大厅/商店 NPC 归位均改用原生 API 或单快照对比。
  - **3D 体素位图 & A\* 复用**：静态地图碰撞改为 `SolidVoxelGrid` 紧凑位图；A\* 复用 `AstarScratch` 缓冲并错峰限流（每 tick 每 AI 最多 3 次寻路、目标未变跳过重算）。
  - **脏检查降频**：侧边栏仅在内容签名变更时推送；`placed_blocks.txt` 仅在 `placed_dirty` 置位时按 100 ticks 节流落盘。

---

## 指令一览

### 常用与多房间指令

| 指令 | 权限 | 说明 |
| --- | :---: | --- |
| `/hub` / `/lobby` | 全体 | 返回大厅 Hub |
| `/survival` / `/bedwars` | 全体 | 进入正常生存 / 快速匹配进入起床战争 |
| `/bw room list` | 全体 | 查看所有房间状态与人数 |
| `/bw room create [map]` | 全体 | 创建新房间（默认 `default_map_id`） |
| `/bw room join <id>` | 全体 | 加入指定房间 |
| `/bw room close <id>` | **OP 4** | 关闭并清理动态房间 |
| `/bw lang <auto\|zh\|en>` | 全体 | 切换个人语言偏好（自动跟随客户端或强制中/英） |
| `/bw bug` / `/bw feedback` | 全体 | 查看作者归属、GitHub Issues 链接与诊断摘要 |
| `/bw join <team>` / `/bw start` / `/bw leave` | 全体 | 选队 / 开局 / 返回大厅 |
| `/bw shop` / `/bw upgrade` | 全体 | 打开道具商店（含药水页） / 队伍升级（含失明陷阱） |
| `/bw maps` / `/bw status` | 全体 | 查看可用地图 / 当前服务器与房间运行状态 |

### 管理员规则与控场指令（**OP 4** / 控制台）

| 指令 | 说明 |
| --- | --- |
| `/bw rule list [cat]` | 分组查看规则与当前生效值（`*` 表示本房间覆写） |
| `/bw rule <key> [val]` | 查看或热更新全局规则并写入 `server_config.json` |
| `/bw rule room <key> <val>` / `/bw roomrule <key> <val>` | 仅覆写当前房间规则（不写入全局文件） |
| `/bw rule reset [key]` | 重置单项或全部规则至默认值 |
| `/bw map <id>` / `/bw rebuildmap [id]` | 热切换或重建当前房间地图 |
| `/bw teamsize <0-5>` / `/bw ai <on\|off>` / `/bw fillteam <on\|off>` | 调整 AI 补位参数 |
| `/bw voidy <-64-120>` / `/bw genrate [起分 间隔分 止分]` | 热调虚空高度 / 时间增产倍率 |
| `/bw forcestart` / `/bw restart` / `/bw reset` / `/bw forceend [team]` | 强制开局 / 重开 / 重置 / 结束 |
| `/bw tpall <hub\|arena\|wait>` / `/bw killbots` / `/bw breakbed <team>` | 传送 / 清 AI / 强制毁床 |
| `/hub maps` / `/hub switch <id>` / `/hub rebuild` / `/hub showcase` | 大厅管理与展示台刷新 |

---

## 构建与部署

当前 [horizon-mod.toml](horizon-mod.toml) 固定目标版本：
- Minecraft / Horizon：`26.4.1`（`b7fad5b4222906033b3a3621924169e9256b1eee` · `nightly-2026-12-31-b7fad5b`）
- Mixins：`4b21053b491513f3991272cca1898e39889de06c`
- Content API：`0.2`

```bash
horizon-launcher native-lock .
horizon-launcher native-build . --version nightly-2026-12-31-b7fad5b --server-output ./out --trust-native-code
```

将输出目录中的服务端文件部署至独立 Horizon 服务端即可，客户端使用原版 Horizon `26.4.1` 直连。

---

## 目录结构

```text
horizon-bedwars/
├── horizon-mod.toml          # Horizon 模组清单（v0.4.0）
├── Cargo.toml / Cargo.lock   # Rust 依赖与锁文件
├── LICENSE                   # MIT 许可证
├── README.md / README.en.md  # 中 / 英双语说明
├── hubs/default_hub/         # 内置默认大厅参考配置与 RLE
├── maps/
│   ├── autumn_garden_4x5/    # 秋韵御苑 v3.1
│   ├── shattered_glacier_4x5/# 极渊浮冰裂谷 v1.0（不含 world/*.mca）
│   ├── twin_castle_2x4/      # 双堡走廊
│   └── generator/            # 可复现地图生成脚本
└── src/
    ├── lib.rs                # 钩子、Shift 放床放行、多房间调度、指令分发
    ├── config.rs             # server_config.json、58 项规则表、损坏单次备份锁
    ├── i18n.rs               # 自动语言识别（PlayerRef::locale）与双语文案
    ├── commands.rs           # Brigadier 自定义参数与 Tab 补全
    ├── keys.rs               # 注册表缓存、SNBT 装备与药水工厂
    ├── model.rs              # HubState / RoomState / SolidVoxelGrid / AstarScratch
    ├── storage.rs            # 生存隔离存档与战绩扫描
    ├── hub.rs                # 可配置大厅、展示台与单快照 NPC 自愈
    ├── arena.rs              # 多地图导入、火焰清扫与位图碰撞缓存
    ├── game.rs               # 多房间生命周期、药水/陷阱/自动毁床/平局/计分板
    ├── shop.rs               # 商店（含药水页）、升级（含失明陷阱）与房间列表 GUI
    └── ai.rs                 # 3D DDA 防隔墙挖床、原生 API 优化与轻量虚拟经济 AI
```

---

## 开源协议

本项目代码与内置原创地图/大厅均采用 [MIT License](LICENSE)（地图致谢与归属详见根 `LICENSE` 与 [maps/LICENSE](maps/LICENSE)）。
