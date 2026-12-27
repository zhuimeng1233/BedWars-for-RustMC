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
  <img src="https://img.shields.io/badge/Maps-2%20Built--in%20MIT-7c3aed?style=flat-square" alt="2 Built-in MIT Maps" />
  <img src="https://img.shields.io/badge/Rust-2024-e34c26?style=flat-square" alt="Rust 2024" />
</p>

<p>
  <strong>开箱即玩，原版客户端零安装直连。</strong><br />
  专为 <strong>Horizon (Minecraft 26.4.1)</strong> 打造的纯服务端原生起床战争与大厅跳转模组。<br />
  正常生存 ↔ 大厅 Hub ↔ 起床战争（内置 4 队 / 2 队原创 MIT 双图 · 经验货币 · 搭桥蛋 · 自救平台 · 3D A* Steve AI）。
</p>

</div>

---

## 核心特性

- **三域隔离，一档多玩**
  - 通过独立的虚空 `RuntimeLevel` 维度将 **正常生存（`minecraft:overworld` 等）**、**大厅 Hub（`horizon_bedwars:lobby`）** 与 **起床战争竞技场（`horizon_bedwars:arena`）** 彻底隔离。
  - 生存模式的背包、末影箱、坐标、血量、经验与床/重生锚重生点自动独立保存；在生存直接下线会完整保留原版 `playerdata`，重进或卸载模组均不丢物品。
  - 大厅快捷栏物品（指南针 / 红床 / 草方块）防丢弃并每秒自动补齐，模式选择器一键进入 **正常生存**、**4队伍起床战争** 或 **2队伍起床战争**。

- **内置两张原创 MIT 地图（零外部下载）**

| 地图 ID | 名称 | 队伍与规模 | 尺寸 / 方块数 | 特色 |
| --- | --- | --- | --- | --- |
| `autumn_garden_4x5` *(默认)* | 秋韵园林 · Autumn Chinese Garden | 4 队 × 最多 5 人 | `201×201` / `29,385` | 严格 90° 四向对称、中式歇山亭、杨木斑驳林、0 羊毛 |
| `twin_castle_2x4` | 双堡走廊 · Medieval Twin Castle | 2 队 × 最多 4 人 | `64×256` / `12,986` | 180° 对称走廊、双层古堡要塞、高架马道、错位钻石岛、0 羊毛 |

  - 切换地图时自动清空**新旧边界并集**防浮岛残留，导入的 1～2 秒内玩家自动切为观战模式防掉虚空。
  - 亦支持在 `world/horizon-mod-data/horizon_bedwars/maps/<id>/` 放置自定义 `config.json` + `map.rle` 扩展覆盖。

- **快节奏起床战争玩法**
  - **经验 + 钻石双货币**：拾取铁锭（`+1` 级）、金锭（`+4` 级）、绿宝石（`+16` 级）自动换算经验等级；仅保留实体钻石用于队伍升级。
  - **经典慢速自然回血**：饱食度固定 `20`、`saturation = 0.0`（满格鸡腿条、无限疾跑、关闭 `0.5s` 饱和快回，保留温和的 `4s / 0.5❤` 自然回血与金苹果/治愈光环）。
  - **特色道具**：
    - **搭桥蛋（`minecraft:egg`，32 经验）**：`0.25` 格步进射线插值，铺设连续 2 格宽队伍羊毛桥，自动补齐斜向与竖向衔接块。
    - **自救平台（`minecraft:blaze_rod`，20 经验）**：右键在脚下生成 `5×5` 圆角队伍染色玻璃 + 中心粘液块平台，清零坠落速度并赋予短暂高阶抗性，8 秒自动消失。
  - **防残留重置**：原子 `fill` 清床（零床掉落物）、`placed_blocks.txt` 持久化追踪、结算期立刻清空背包并切回冒险模式、最后一名玩家断线自动重置场地、全图四队羊毛兜底清扫。

- **可配置 3D A* Steve AI**
  - 采用 `minecraft:mannequin` 默认史蒂夫玩家模型（无日晒烧伤，`hide_description:1b` 隐藏多余副标题）。
  - 基于内存 3D 盒状 RLE 碰撞网格做四向受限 3D A* 寻路，遇新墙动态重规划，不穿墙。
  - 支持 **Bot-vs-Bot 混战**（原生 `/damage` 真实红闪、击退、音效与死亡掉落）。
  - 选队菜单底部内置 **AI 开关 / 每队数量（`0–3`）/ AI 队友开关**（**需 OP 4 级权限**）；关闭 AI 后可直接在 4 队图进行 **2 人纯玩家 1v1 单挑**。

---

## 指令一览

| 指令 | 权限 | 说明 |
| --- | :---: | --- |
| `/hub` / `/lobby` | 全体 | 返回大厅 Hub |
| `/survival` | 全体 | 进入正常生存（自动恢复独立进度） |
| `/bedwars` | 全体 | 进入起床战争等待室 |
| `/bw join <red\|blue\|green\|yellow>` | 全体 | 选择队伍（支持中文 `红/蓝/绿/黄`） |
| `/bw start` | 全体 | 开始对局 |
| `/bw shop` / `/bw upgrade` | 全体 | 打开道具商店 / 队伍升级 |
| `/bw maps` / `/bw status` | 全体 | 查看地图列表 / 当前对局状态 |
| `/bw ai <on\|off>` | **OP 4** | 开关 AI（关闭后为纯玩家模式） |
| `/bw bots <0-3>` | **OP 4** | 设置每队 AI 数量（`0` = 全场无 AI） |
| `/bw aiteammates <on\|off>` | **OP 4** | 开关 AI 队友（给有玩家的队伍也补充 AI） |
| `/bw map <id>` | **OP 4** | 在线切换内置或自定义地图 |
| `/bw end` / `/bw reset` | **OP 4** | 结束 / 重置当前场地 |
| `/bw rebuildmap` | **OP 4** | 清空并重新导入当前地图 |
| `/bw breakbed <team>` | **OP 4** | 强制摧毁指定队伍床位 |

> 注：所有配置指令与选队菜单中的 AI 配置按钮均校验 `OP 4` 级管理员权限（服务端控制台不受限制）。

---

## 构建与部署

当前 [horizon-mod.toml](horizon-mod.toml) 固定目标版本：
- Minecraft / Horizon：`26.4.1`（`0342a42bd8279d6d5ba4b06ef6f3271b797f5667`）
- Mixins：`4b21053b491513f3991272cca1898e39889de06c`
- Content API：`0.2`

```bash
horizon-launcher native-lock .
horizon-launcher native-build . --version nightly-2026-12-25-0342a42 --server-output ./out --trust-native-code
```

将输出目录中的服务端文件部署到独立 Horizon 服务端即可，客户端使用原版 Horizon `26.4.1` 直连。

---

## 目录结构

```text
horizon-bedwars/
├── horizon-mod.toml          # Horizon 模组清单
├── Cargo.toml / Cargo.lock   # Rust 依赖与锁文件
├── LICENSE                   # MIT 许可证
├── README.md / README.en.md  # 中 / 英双语说明
├── maps/
│   ├── LICENSE               # 内置原创地图 MIT 许可证
│   ├── autumn_garden_4x5/    # 秋韵园林（config.json + map.rle）
│   ├── twin_castle_2x4/      # 双堡走廊（config.json + map.rle）
│   └── generator/            # 可复现地图生成脚本
└── src/
    ├── lib.rs                # 事件钩子、权限校验与指令入口
    ├── keys.rs               # 方块/物品/药水注册表缓存
    ├── model.rs              # MapConfig、队伍与状态结构
    ├── storage.rs            # 生存模式隔离存档
    ├── hub.rs                # 大厅构建与跳转
    ├── arena.rs              # 多地图导入、3D 碰撞缓存与重置清扫
    ├── builtin_maps.rs       # 内嵌双地图纯 Rust 数据模块
    ├── game.rs               # 对局循环、搭桥蛋与自救平台
    ├── shop.rs               # 双语 GUI 菜单与 AI 配置面板
    └── ai.rs                 # 3D A* 寻路与 Bot-vs-Bot 战斗
```

---

## 开源协议

本项目全部代码与内置地图均采用 [MIT License](LICENSE)（地图许可另见 [maps/LICENSE](maps/LICENSE)）。
