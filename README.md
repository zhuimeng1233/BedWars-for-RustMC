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
  <img src="https://img.shields.io/badge/Version-0.2.1-7c3aed?style=flat-square" alt="Version 0.2.1" />
  <img src="https://img.shields.io/badge/Rust-2024-e34c26?style=flat-square" alt="Rust 2024" />
</p>

<p>
  <strong>开箱即玩，原版客户端零安装直连。</strong><br />
  专为 <strong>Horizon (Minecraft 26.4.1)</strong> 打造的纯服务端原生起床战争与大厅跳转模组。<br />
  可配置大厅与玩家展示台 ↔ 正常生存 ↔ 起床战争（内置 MIT 双图 · 真实附魔 · 下界合金装备 · 时间增产 · 升级版 3D A* AI）。
</p>

</div>

---

## 核心特性

- **三域隔离与可配置大厅 Hub**
  - 通过独立虚空 `RuntimeLevel` 维度隔离 **正常生存（`minecraft:overworld` 等）**、**大厅 Hub（`horizon_bedwars:lobby`）** 与 **起床战争竞技场（`horizon_bedwars:arena`）**。
  - **可配置大厅**：内置经典浮空大厅（含东侧 **玩家展示广场**），支持在 `world/horizon-mod-data/horizon_bedwars/hubs/<id>/` 放入自定义 `config.json` + `hub.rle` 并用 `/hub switch <id>` 热切换（**OP 4**）。
  - **玩家展示台与悬浮排行榜**：自动扫描全服历史战绩（含离线玩家），用 `minecraft:mannequin` 冠军雕像 + `minecraft:text_display` 悬浮榜单展示 **胜场 / 击杀 / 挖床 Top 5**。
  - **二级菜单跳转**：指南针 → 一级模式选择（生存 / 起床战争）→ 二级地图选择（自动发现内置与自定义地图）；快捷栏红床直接打开地图选择菜单。
  - **NPC 防误拉自愈**：定期检查大厅与商店村民坐标，若被意外 `/tp @e` 移位会自动归位；生存模式独立保存背包/末影箱/坐标/经验/重生点，下线完整保留原版 `playerdata`。

- **内置两张原创 MIT 地图（零外部下载）**

| 地图 ID | 名称 | 队伍与规模 | 尺寸 / 方块数 | 虚空高度 / 箱子 |
| --- | --- | --- | --- | --- |
| `autumn_garden_4x5` *(默认)* | 秋韵御苑 · Autumn Chinese Garden v3.1 | 4 队 × 最多 5 人 | `201×201` / `49,360` | `61×61` 三层八角阁 · `6` 绿宝石点（二楼 2 个）· `void_y=-31` · 箱子+末影箱 |
| `twin_castle_2x4` | 双堡走廊 · Medieval Twin Castle | 2 队 × 最多 4 人 | `64×256` / `12,986` | `void_y=-31` · 每队队伍箱子 + 末影箱 |

  - 敌方队伍箱子自动上锁防偷窃，开局/重置自动清空箱内物品；切换地图清空**新旧边界并集**并在导入期间自动切观战保护。
  - 亦支持在 `world/horizon-mod-data/horizon_bedwars/maps/<id>/` 放置自定义 `config.json` + `map.rle` 扩展覆盖。

- **快节奏起床战争玩法（`v0.2.0`）**
  - **经验 + 钻石双货币**：铁（`+1`）、金（`+4`）、绿宝石（`+16`）自动换算经验等级；钻石用于队伍升级。
  - **时间阶梯基础增产（可配置）**：默认从 **10 分钟**起每 **5 分钟**提升一次基础产出速率至 **20 分钟封顶**（`1.0x → 1.5x → 2.0x → 2.5x`），**与钻石熔炉升级速率相乘**，并支持 `/bw genrate` 与地图配置调整。
  - **真实附魔 + 不可损坏 + 队伍染色 + 下界合金装备**：
    - 全部战斗武器、护甲、工具、剪刀与弓均带有 **`minecraft:unbreakable`**（无耐久损耗）。
    - 玩家皮革护甲自动按队伍色染色。
    - 道具商店新增 **下界合金剑（96 经验）** 与 **永久下界合金护甲（128 经验，护腿 + 靴子）**。
    - 队伍升级改为真实物品附魔：**锋利 I / II（4 / 8 钻）** 与 **保护 I–IV（2 / 4 / 8 / 16 钻）**，购买立即刷新全队玩家及 AI 队友装备。
  - **贴身搭桥蛋 & 自救平台**：
    - **搭桥蛋（32 经验）**：从脚前边缘即刻铺出第 1 块羊毛（无 1 格断层），`0.25` 格步进射线插值生成 2 格宽连续桥。
    - **自救平台（20 经验）**：脚下生成 `5×5` 圆角队伍染色玻璃 + 中心粘液块平台，8 秒自动消失。
  - **经典慢速自然回血**：饱食度固定 `20`、`saturation = 0.0`（无限疾跑、关闭饱和快回、保留温和自然回血）。

- **按目标人数补位的 3D A* Steve AI**
  - **队伍人数语义清晰**：设置 **每队目标人数（`1–5`，不够自动补 AI）** 与 **己方队伍补 AI 开关**（例：设 `2` 人且有 `1` 名真人时，己方只补 `1` 个 AI 凑满 `2` 人）。
  - **零掉落 + 准确计分**：`drop_chances` 全归零（不掉任何剑/护甲），击杀 AI 立即增加右侧 **击杀数 / 终极击杀** 与持久战绩，并直接奖励击杀者经验；禁止误伤同队 AI。
  - **AI 守床巡逻与更丰富战斗**：分角色（突击 / 防守 / 采集 / 均衡；守床角色在床前 3 格巡逻不踩床）、侧翼 3D A* 路径偏置、拆玩家羊毛墙、左右 `strafe`、跳劈暴击、中距离弓箭骚扰、随时间升级剑甲、Bot-vs-Bot 真实 `/damage` 混战；内部指令全部静默执行，零 OP 聊天框刷屏。

---

## 指令一览

### 大厅与常用指令

| 指令 | 权限 | 说明 |
| --- | :---: | --- |
| `/hub` / `/lobby` | 全体 | 返回大厅 Hub |
| `/hub help` | 全体 | 查看大厅与通用指令帮助 |
| `/hub maps` | 全体 | 查看可用大厅配置 |
| `/hub switch <id>` | **OP 4** | 在线切换大厅配置 |
| `/hub rebuild` | **OP 4** | 清空并重建当前大厅、NPC 与展示台 |
| `/hub showcase` | **OP 4** | 手动刷新大厅玩家展示台与排行榜 |
| `/survival` | 全体 | 进入正常生存（自动恢复独立进度） |
| `/bedwars` | 全体 | 进入起床战争等待室 |
| `/bw help` | 全体 | 查看起床战争指令帮助（按权限分组） |
| `/bw join <红\|蓝\|绿\|黄>` | 全体 | 选择队伍 |
| `/bw start` / `/bw leave` | 全体 | 开始对局 / 返回大厅 |
| `/bw shop` / `/bw upgrade` | 全体 | 打开道具商店 / 队伍升级 |
| `/bw maps` / `/bw status` | 全体 | 查看可用地图 / 当前运行状态 |

### 起床战争管理员指令

| 指令 | 权限 | 说明 |
| --- | :---: | --- |
| `/bw teamsize <1-5>` | **OP 4** | 设置每队目标人数（真人不够补 AI；兼容 `/bw bots`） |
| `/bw ai <on\|off>` | **OP 4** | 开关 AI 补位（关闭为纯玩家模式） |
| `/bw fillteam <on\|off>` | **OP 4** | 开关己方队伍补 AI（兼容 `/bw aiteammates`） |
| `/bw map <id>` | **OP 4** | 在线切换内置或自定义地图 |
| `/bw rebuildmap [id]` | **OP 4** | 清空并重新导入当前或指定地图 |
| `/bw voidy <-64-120>` | **OP 4** | 热调当前地图虚空判定高度（默认 `-31`，即出生平面下 96 格） |
| `/bw genrate [起分 间隔分 止分]` | **OP 4** | 查看或调整时间基础产量增产节点 |
| `/bw forcestart` / `/bw restart` | **OP 4** | 立即强制开局 / 重置并重开一局 |
| `/bw reset` / `/bw forceend [队]` | **OP 4** | 重置场地 / 强行结束（可选指定胜方） |
| `/bw tpall <hub\|arena\|wait>` | **OP 4** | 安全传送全体玩家（绝不拉动 NPC） |
| `/bw killbots` / `/bw breakbed <队>` | **OP 4** | 清理残留 AI / 强制摧毁指定队伍床位 |

> 注：所有配置指令与选队菜单中的 AI 配置按钮均校验 `OP 4` 级管理员权限（服务端控制台不受限制）。

---

## 构建与部署

当前 [horizon-mod.toml](horizon-mod.toml) 固定目标版本：
- Minecraft / Horizon：`26.4.1`（`32847fd831fbc510add5a2596e3350a8df2d0790`）
- Mixins：`4b21053b491513f3991272cca1898e39889de06c`
- Content API：`0.2`

```bash
horizon-launcher native-lock .
horizon-launcher native-build . --version nightly-2026-12-27-32847fd --server-output ./out --trust-native-code
```

将输出目录中的服务端文件部署到独立 Horizon 服务端即可，客户端使用原版 Horizon `26.4.1` 直连。

---

## 目录结构

```text
horizon-bedwars/
├── horizon-mod.toml          # Horizon 模组清单（v0.2.1）
├── Cargo.toml / Cargo.lock   # Rust 依赖与锁文件
├── LICENSE                   # MIT 许可证
├── README.md / README.en.md  # 中 / 英双语说明
├── hubs/
│   └── default_hub/          # 内置默认大厅参考配置与 RLE（含展示广场）
├── maps/
│   ├── LICENSE               # 内置原创地图 MIT 许可证
│   ├── autumn_garden_4x5/    # 秋韵园林（config.json + map.rle）
│   ├── twin_castle_2x4/      # 双堡走廊（config.json + map.rle）
│   └── generator/            # 可复现地图生成脚本
└── src/
    ├── lib.rs                # 事件钩子、箱子锁、AI 击杀归因与指令入口
    ├── keys.rs               # 注册表缓存与 SNBT 装备工厂（染色/不可损坏/附魔）
    ├── model.rs              # HubConfig、MapConfig、GenScaleConfig 与状态结构
    ├── storage.rs            # 生存隔离存档与全服战绩扫描
    ├── hub.rs                # 可配置大厅导入、展示台排行榜与 NPC 归位
    ├── builtin_hub.rs        # 内嵌默认大厅纯 Rust 数据模块
    ├── arena.rs              # 多地图导入、箱子重置、3D 碰撞缓存
    ├── builtin_maps.rs       # 内嵌双地图纯 Rust 数据模块
    ├── game.rs               # 对局循环、时间增产、贴身搭桥蛋与自救平台
    ├── shop.rs               # 二级大厅菜单、商店（含下界合金）与升级 GUI
    └── ai.rs                 # 按目标人数补位与角色化 3D A* AI
```

---

## 开源协议

本项目全部代码与内置地图/大厅均采用 [MIT License](LICENSE)（地图许可另见 [maps/LICENSE](maps/LICENSE)）。
