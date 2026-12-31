#!/usr/bin/env python3
"""
Horizon BedWars Map Generator — Shattered Glacier Archipelago (极渊浮冰裂谷 4x5)
Target: Minecraft Java Edition 26.4.1 (DataVersion 5141)
Original architectural design — MIT License.

Design highlights:
  - 217x217 actual footprint (X/Z in [-108..108], build_bounds [-120..120, 50..108, -120..120])
  - Pure 26.4 Deep Freeze aesthetic: non-slippery packed_ice_bricks, chiseled_packed_ice,
    polished_calcite_bricks, calcite_pillar, snow_bricks, ice_crystal (light 4), soul_lantern.
  - Pure competitive & open-edge: ZERO fences, ZERO walls, ZERO brittle_ice, ZERO icicle,
    ZERO *_wool, ZERO pre-placed beds/NPCs — every island edge is clean & open for bridging!
  - Multi-elevation 3D shattered islands (all separated by pure void):
      * 1 Central Crown Shard at (0, 71, 0) [19x19, +7 high]
      * 4 Emerald Shards at (±28, 64, 0) & (0, 64, ±28) [17x17, Y=64]
      * 4 Low Stealth Reefs at (±54, 58, -18) rotated 4x [9x9, Y=58, -6 low]
      * 4 High Sky-Drop Shards at (±54, 73, +18) rotated 4x [9x9, Y=73, +9 high]
      * 4 Dual-Tier Diamond Shards: Main (±62, 64, ±62) [13x13] + High Perch (±73, 71, ±51) [7x7]
      * 4 Glacial Sanctum Team Bases at (±94, 64, 0) & (0, 64, ±94) [27x27, Y=64]
"""

from __future__ import annotations

import json
import math
import shutil
import sys
import zipfile
from pathlib import Path
from typing import Dict, Tuple

from PIL import Image, ImageDraw

INTER_DIR = Path("/working_dir/c_4cebd60a80b568a3/artifacts/file_generation/ttl=63d/intermediate")
OUT_DIR = Path("/working_dir/c_4cebd60a80b568a3/artifacts/file_generation/ttl=63d/output")
sys.path.insert(0, str(INTER_DIR))
import build_horizon_bedwars_maps as core  # noqa: E402

DATA_VERSION = core.DATA_VERSION
BlockCanvas = core.BlockCanvas


def add_shattered_shard_body(
    canvas: BlockCanvas,
    cx: int,
    cz: int,
    top_y: int,
    rx: float,
    rz: float,
    depth: int,
    seed_offset: int = 0,
    top_palette: Tuple[str, str, str] = (
        "minecraft:packed_ice_bricks",
        "minecraft:polished_calcite_bricks",
        "minecraft:snow_bricks",
    ),
    rim_block: str = "minecraft:polished_calcite",
    body_blocks: Tuple[str, str, str] = (
        "minecraft:stone",
        "minecraft:deepslate_bricks",
        "minecraft:packed_ice_bricks",
    ),
) -> None:
    """Sculpt a jagged floating glacial shard with a flat, open-edge playable top at top_y."""
    irx, irz = int(math.ceil(rx)) + 1, int(math.ceil(rz)) + 1
    for dz in range(-irz, irz + 1):
        for dx in range(-irx, irx + 1):
            ang = math.atan2(dz, dx)
            wobble = 0.14 * math.sin(ang * 3.0 + seed_offset) + 0.08 * math.cos(ang * 5.0 - seed_offset)
            dist = math.hypot(dx / rx, dz / rz)
            if dist <= 1.0 + wobble:
                if dist >= 0.84 + wobble * 0.7:
                    blk = rim_block
                else:
                    h = (dx * 7 + dz * 13 + seed_offset) % 10
                    if h < 5:
                        blk = top_palette[0]
                    elif h < 8:
                        blk = top_palette[1]
                    else:
                        blk = top_palette[2]
                canvas.set(cx + dx, top_y, cz + dz, blk)

    for dy in range(1, depth + 1):
        y = top_y - dy
        if y < 50:
            break
        t = dy / depth
        scale = max(0.10, (1.0 - t ** 1.25))
        for dz in range(-irz, irz + 1):
            for dx in range(-irx, irx + 1):
                ang = math.atan2(dz, dx)
                wobble = 0.15 * math.sin(ang * 3.0 + seed_offset + dy * 0.25)
                dist = math.hypot(dx / (rx * scale), dz / (rz * scale))
                if dist <= 1.0 + wobble:
                    if dy == 1:
                        blk = rim_block
                    elif (dx * 5 + dz * 11 + dy * 7) % 5 == 0:
                        blk = body_blocks[2]
                    elif (dx + dz + dy) % 3 == 0:
                        blk = body_blocks[1]
                    else:
                        blk = body_blocks[0]
                    canvas.set(cx + dx, y, cz + dz, blk)


def build_shattered_glacier_4x5() -> Tuple[BlockCanvas, dict]:
    canvas = BlockCanvas()
    Y0 = 64

    # =========================================================================
    # 1. CENTRAL CROWN SHARD (中央制高点地标碎岛 at (0, 71, 0), 19x19, +7 high!)
    # =========================================================================
    YC = 71
    add_shattered_shard_body(
        canvas,
        0,
        0,
        YC,
        rx=9.4,
        rz=9.4,
        depth=16,
        seed_offset=1,
        top_palette=(
            "minecraft:polished_calcite_bricks",
            "minecraft:packed_ice_bricks",
            "minecraft:snow_bricks",
        ),
        rim_block="minecraft:chiseled_packed_ice",
    )
    for d in range(-8, 9):
        for w in (-1, 0, 1):
            canvas.set(d, YC, w, "minecraft:polished_calcite_bricks" if abs(w) == 1 else "minecraft:smooth_quartz")
            canvas.set(w, YC, d, "minecraft:polished_calcite_bricks" if abs(w) == 1 else "minecraft:smooth_quartz")
    canvas.fill(-2, YC, -2, 2, YC, 2, "minecraft:chiseled_packed_ice")
    canvas.set(0, YC, 0, "minecraft:sea_lantern")

    # 4 Broken Glacial Triumphal Arches (set cleanly inward from island edges, zero walls/fences!)
    for steps in range(4):
        arch = BlockCanvas()
        arch.set(5, YC + 1, 5, "minecraft:chiseled_packed_ice")
        for y in range(YC + 2, YC + 12):
            arch.set(5, y, 5, "minecraft:calcite_pillar[axis=y]")
        arch.set(5, YC + 12, 5, "minecraft:packed_ice_bricks")
        arch.set(5, YC + 13, 5, "minecraft:ice_crystal")
        for i in range(3):
            arch.set(4 - i, YC + 11 + i, 4 - i, "minecraft:packed_ice_bricks")
            arch.set(4 - i, YC + 12 + i, 4 - i, "minecraft:polished_calcite_brick_slab[type=bottom]")
        canvas.stamp_rotated(arch, steps)

    # Hovering Glacial Core Crystal suspended high above center (YC+13..YC+17 = Y=84..88)
    canvas.fill(-1, YC + 14, -1, 1, YC + 16, 1, "minecraft:packed_ice_bricks")
    canvas.set(0, YC + 15, 0, "minecraft:sea_lantern")
    for dx, dy, dz in ((2, 15, 0), (-2, 15, 0), (0, 15, 2), (0, 15, -2), (0, 17, 0), (0, 13, 0)):
        canvas.set(dx, YC + dy, dz, "minecraft:ice_crystal")
    canvas.set(0, YC + 12, 0, "minecraft:soul_lantern[hanging=true]")

    # =========================================================================
    # 2. 4 SURROUNDING EMERALD SHARDS (at (±28, 64, 0) & (0, 64, ±28), 17x17)
    # =========================================================================
    em_tpl = BlockCanvas()
    ex0 = 28
    add_shattered_shard_body(
        em_tpl,
        ex0,
        0,
        Y0,
        rx=8.4,
        rz=8.4,
        depth=12,
        seed_offset=3,
        top_palette=(
            "minecraft:packed_ice_bricks",
            "minecraft:polished_calcite_bricks",
            "minecraft:snow_bricks",
        ),
        rim_block="minecraft:polished_calcite",
    )
    em_tpl.fill(ex0 - 2, Y0, -2, ex0 + 2, Y0, 2, "minecraft:polished_calcite_bricks")
    em_tpl.fill(ex0 - 1, Y0, -1, ex0 + 1, Y0, 1, "minecraft:chiseled_packed_ice")
    em_tpl.set(ex0, Y0, 0, "minecraft:emerald_block")
    # Clean inset glacial obelisks (set back from island edges, zero fences/walls!)
    for sz in (-5, 5):
        em_tpl.set(ex0, Y0 + 1, sz, "minecraft:chiseled_packed_ice")
        em_tpl.set(ex0, Y0 + 2, sz, "minecraft:calcite_pillar[axis=y]")
        em_tpl.set(ex0, Y0 + 3, sz, "minecraft:calcite_pillar[axis=y]")
        em_tpl.set(ex0, Y0 + 4, sz, "minecraft:packed_ice_bricks")
        em_tpl.set(ex0, Y0 + 5, sz, "minecraft:ice_crystal")

    emerald_gens = []
    for steps in range(4):
        canvas.stamp_rotated(em_tpl, steps)
        rx, rz = core.rotate_xz_cw(ex0, 0, steps)
        emerald_gens.append([rx, Y0 + 1, rz])

    # =========================================================================
    # 3. 4 LOW STEALTH REEFS (Y=58, -6 low) & 4 HIGH SKY-DROP SHARDS (Y=73, +9 high)
    #    100% open flat top edges for seamless bridging & clutching!
    # =========================================================================
    low_tpl = BlockCanvas()
    add_shattered_shard_body(
        low_tpl,
        54,
        -18,
        58,
        rx=4.6,
        rz=4.6,
        depth=7,
        seed_offset=7,
        top_palette=("minecraft:snow_bricks", "minecraft:polished_calcite", "minecraft:packed_ice_bricks"),
        rim_block="minecraft:deepslate_bricks",
    )
    low_tpl.fill(52, 58, -20, 56, 58, -16, "minecraft:polished_calcite_bricks")
    low_tpl.set(54, 58, -18, "minecraft:sea_lantern")

    high_tpl = BlockCanvas()
    add_shattered_shard_body(
        high_tpl,
        54,
        18,
        73,
        rx=4.6,
        rz=4.6,
        depth=9,
        seed_offset=11,
        top_palette=("minecraft:packed_ice_bricks", "minecraft:snow_bricks", "minecraft:polished_calcite_bricks"),
        rim_block="minecraft:chiseled_packed_ice",
    )
    high_tpl.fill(52, 73, 16, 56, 73, 20, "minecraft:packed_ice_bricks")
    high_tpl.set(54, 73, 18, "minecraft:sea_lantern")

    for steps in range(4):
        canvas.stamp_rotated(low_tpl, steps)
        canvas.stamp_rotated(high_tpl, steps)

    # =========================================================================
    # 4. 4 DUAL-TIER DIAMOND SHARDS: Main (±62, 64, ±62) + High Perch (±73, 71, ±51)
    # =========================================================================
    dia_tpl = BlockCanvas()
    dx0, dz0 = 62, 62
    add_shattered_shard_body(
        dia_tpl,
        dx0,
        dz0,
        Y0,
        rx=6.8,
        rz=6.8,
        depth=11,
        seed_offset=15,
        top_palette=("minecraft:packed_ice_bricks", "minecraft:polished_calcite_bricks", "minecraft:snow_bricks"),
        rim_block="minecraft:chiseled_packed_ice",
    )
    dia_tpl.fill(dx0 - 1, Y0, dz0 - 1, dx0 + 1, Y0, dz0 + 1, "minecraft:chiseled_packed_ice")
    dia_tpl.set(dx0, Y0, dz0, "minecraft:diamond_block")
    # 4 inset corner crystal spires (open rim all around!)
    for sx in (-4, 4):
        for sz in (-4, 4):
            dia_tpl.set(dx0 + sx, Y0 + 1, dz0 + sz, "minecraft:calcite_pillar[axis=y]")
            dia_tpl.set(dx0 + sx, Y0 + 2, dz0 + sz, "minecraft:calcite_pillar[axis=y]")
            dia_tpl.set(dx0 + sx, Y0 + 3, dz0 + sz, "minecraft:packed_ice_bricks")
            dia_tpl.set(dx0 + sx, Y0 + 4, dz0 + sz, "minecraft:ice_crystal")

    # Companion High Perch Shard at (73, 71, 51), 7x7 (+7 higher, 100% open edges)
    px0, pz0 = 73, 51
    add_shattered_shard_body(
        dia_tpl,
        px0,
        pz0,
        71,
        rx=3.6,
        rz=3.6,
        depth=7,
        seed_offset=19,
        top_palette=("minecraft:snow_bricks", "minecraft:packed_ice_bricks", "minecraft:polished_calcite"),
        rim_block="minecraft:polished_calcite_bricks",
    )
    dia_tpl.set(px0, 71, pz0, "minecraft:sea_lantern")

    diamond_islands = []
    for steps in range(4):
        canvas.stamp_rotated(dia_tpl, steps)
        rx, rz = core.rotate_xz_cw(dx0, dz0, steps)
        diamond_islands.append([rx, Y0 + 1, rz])

    # =========================================================================
    # 5. 4 GLACIAL SANCTUM TEAM BASES (at (±94, 64, 0) & (0, 64, ±94), 27x27)
    #    Completely open island edges (ZERO fences/walls along perimeter!)
    # =========================================================================
    base_tpl = BlockCanvas()
    bx = 94
    add_shattered_shard_body(
        base_tpl,
        bx,
        0,
        Y0,
        rx=13.8,
        rz=13.8,
        depth=13,
        seed_offset=23,
        top_palette=("minecraft:polished_calcite_bricks", "minecraft:packed_ice_bricks", "minecraft:snow_bricks"),
        rim_block="minecraft:polished_calcite_bricks",
    )
    for z in range(-13, 14):
        for x in range(bx - 13, bx + 14):
            if abs(x - bx) + abs(z) > 24:
                continue
            if abs(x - bx) == 13 or abs(z) == 13:
                blk = "minecraft:polished_calcite_bricks"
            elif abs(z) <= 2 or abs(x - bx) <= 2:
                blk = "minecraft:snow_bricks" if (x + z) % 2 == 0 else "minecraft:polished_calcite"
            else:
                blk = "minecraft:packed_ice_bricks" if (x + z) % 2 == 0 else "minecraft:polished_calcite_bricks"
            base_tpl.set(x, Y0, z, blk)

    # Flush team-color concrete bridge lips & trims (ZERO fences, ZERO walls, ZERO wool!)
    for z in range(-4, 5):
        base_tpl.set(bx - 13, Y0, z, "minecraft:red_concrete")
    for x in range(bx - 4, bx + 5):
        base_tpl.set(x, Y0, -13, "minecraft:red_concrete")
        base_tpl.set(x, Y0, 13, "minecraft:red_concrete")

    # Open Front Ceremonial Archway Pillars ONLY (no low perimeter walls/fences!)
    for sz in (-4, 4):
        base_tpl.set(bx - 11, Y0 + 1, sz, "minecraft:chiseled_packed_ice")
        for y in range(Y0 + 2, Y0 + 7):
            base_tpl.set(bx - 11, y, sz, "minecraft:calcite_pillar[axis=y]")
        base_tpl.set(bx - 11, Y0 + 7, sz, "minecraft:red_concrete")
        base_tpl.set(bx - 11, Y0 + 8, sz, "minecraft:ice_crystal")
    base_tpl.fill(bx - 11, Y0 + 6, -4, bx - 11, Y0 + 6, 4, "minecraft:packed_ice_bricks")
    base_tpl.fill(bx - 11, Y0 + 7, -3, bx - 11, Y0 + 7, 3, "minecraft:red_concrete_slab[type=bottom]")
    base_tpl.set(bx - 11, Y0 + 5, 0, "minecraft:soul_lantern[hanging=true]")

    # Back Vaulted Glacial Forge Hall (x in [bx+5..bx+12], z in [-9..9], headroom 6 blocks!)
    for z in range(-9, 10):
        for y in range(Y0 + 1, Y0 + 7):
            if abs(z) in (0, 4, 8):
                blk = "minecraft:calcite_pillar[axis=y]"
            elif y == Y0 + 1:
                blk = "minecraft:chiseled_packed_ice"
            else:
                blk = "minecraft:polished_calcite_bricks" if (y + z) % 2 == 0 else "minecraft:packed_ice_bricks"
            base_tpl.set(bx + 12, y, z, blk)

    for sz in (-8, -4, 4, 8):
        for y in range(Y0 + 1, Y0 + 7):
            base_tpl.set(bx + 5, y, sz, "minecraft:calcite_pillar[axis=y]")
    base_tpl.fill(bx + 5, Y0 + 6, -8, bx + 5, Y0 + 6, 8, "minecraft:packed_ice_bricks")
    base_tpl.set(bx + 5, Y0 + 6, 0, "minecraft:red_concrete")

    # Stepped crystalline vaulted roof (Y0+7..Y0+12)
    for dy, z_pad in enumerate([10, 9, 8, 7, 6]):
        ry = Y0 + 7 + dy
        x_lo = bx + 4 + dy
        x_hi = bx + 13 - dy
        if x_lo > x_hi:
            break
        for z in range(-z_pad, z_pad + 1):
            for x in range(x_lo, x_hi + 1):
                if x == x_lo or x == x_hi or abs(z) == z_pad:
                    blk = "minecraft:packed_ice_brick_slab[type=bottom]" if dy == 0 else "minecraft:packed_ice_bricks"
                else:
                    blk = "minecraft:snow_bricks"
                base_tpl.set(x, ry, z, blk)
    for z in range(-6, 7):
        base_tpl.set(bx + 8, Y0 + 12, z, "minecraft:red_concrete_slab[type=bottom]")
    base_tpl.set(bx + 8, Y0 + 13, -6, "minecraft:ice_crystal")
    base_tpl.set(bx + 8, Y0 + 13, 6, "minecraft:ice_crystal")

    # 5-Player Forge Pad
    base_tpl.fill(bx + 8, Y0, -1, bx + 10, Y0, 1, "minecraft:iron_block")
    base_tpl.set(bx + 9, Y0, 0, "minecraft:gold_block")
    base_tpl.set(bx + 8, Y0 + 5, -3, "minecraft:soul_lantern[hanging=true]")
    base_tpl.set(bx + 8, Y0 + 5, 3, "minecraft:soul_lantern[hanging=true]")

    # Flat 7x7 Bed Deck (centered at (bx-5, Y0, 0), NO bed placed!)
    base_tpl.fill(bx - 8, Y0, -3, bx - 2, Y0, 3, "minecraft:snow_bricks")
    for z in range(-3, 4):
        base_tpl.set(bx - 8, Y0, z, "minecraft:red_concrete")
        base_tpl.set(bx - 2, Y0, z, "minecraft:red_concrete")
    for x in range(bx - 8, bx - 1):
        base_tpl.set(x, Y0, -3, "minecraft:red_concrete")
        base_tpl.set(x, Y0, 3, "minecraft:red_concrete")
    base_tpl.set(bx - 6, Y0, 0, "minecraft:polished_calcite")
    base_tpl.set(bx - 5, Y0, 0, "minecraft:polished_calcite")

    # Shop NPC Pads at (bx+1, Y0+1, ±7) with guaranteed 5x5x4 open air clearance!
    for sz in (-7, 7):
        base_tpl.fill(bx - 1, Y0, sz - 2, bx + 3, Y0, sz + 2, "minecraft:polished_calcite_bricks")
        base_tpl.set(bx + 1, Y0, sz, "minecraft:red_terracotta")
        for cx in (bx - 1, bx + 3):
            for cz in (sz - 2, sz + 2):
                base_tpl.set(cx, Y0, cz, "minecraft:sea_lantern")
        base_tpl.clear_box(bx - 1, Y0 + 1, sz - 2, bx + 3, Y0 + 4, sz + 2)
        base_tpl.fill(bx, Y0 + 5, sz - 1, bx + 2, Y0 + 5, sz + 1, "minecraft:packed_ice_brick_slab[type=bottom]")

    teams_spec = [
        ("red", 0, "red"),
        ("blue", 1, "blue"),
        ("green", 2, "green"),
        ("yellow", 3, "yellow"),
    ]
    teams_json = {}
    for team_name, steps, color in teams_spec:
        cmap = None
        if color != "red":
            cmap = {
                "minecraft:red_concrete": f"minecraft:{color}_concrete",
                "minecraft:red_terracotta": f"minecraft:{color}_terracotta",
            }
        canvas.stamp_rotated(base_tpl, steps, cmap)

        sx, sz = core.rotate_xz_cw(bx + 7, 0, steps)
        bfx, bfz = core.rotate_xz_cw(bx - 6, 0, steps)
        bhx, bhz = core.rotate_xz_cw(bx - 5, 0, steps)
        igx, igz = core.rotate_xz_cw(bx + 9, 0, steps)
        ggx, ggz = core.rotate_xz_cw(bx + 10, 0, steps)
        isx, isz = core.rotate_xz_cw(bx + 1, -7, steps)
        usx, usz = core.rotate_xz_cw(bx + 1, 7, steps)
        icx, icz = core.rotate_xz_cw(bx, 0, steps)

        bed_facing = "east"
        for _ in range(steps):
            bed_facing = core.FACING_CW[bed_facing]

        teams_json[team_name] = {
            "spawn": {"pos": [sx, Y0 + 1, sz], "yaw": core.rotate_yaw_cw(90.0, steps)},
            "bed_foot": {"pos": [bfx, Y0 + 1, bfz], "facing": bed_facing},
            "bed_head": {"pos": [bhx, Y0 + 1, bhz], "facing": bed_facing},
            "iron_gen": [igx, Y0 + 1, igz],
            "gold_gen": [ggx, Y0 + 1, ggz],
            "item_shop": {"pos": [isx, Y0 + 1, isz], "yaw": core.rotate_yaw_cw(0.0, steps)},
            "upgrade_shop": {"pos": [usx, Y0 + 1, usz], "yaw": core.rotate_yaw_cw(180.0, steps)},
            "island_center": [icx, Y0 + 1, icz],
        }

    config = {
        "map_id": "shattered_glacier_4x5",
        "display_name": "极渊浮冰裂谷 · Shattered Glacier Archipelago",
        "mc_version": "26.4.1",
        "data_version": DATA_VERSION,
        "license": "MIT",
        "original_design": True,
        "mode": "4_teams_max_5",
        "team_count": 4,
        "max_players_per_team": 5,
        "center": [0, YC, 0],
        "void_y": 40,
        "waiting_box": {"pos": [0, 114, 0], "note": "Left empty for horizon_bedwars auto-generated glass lobby"},
        "spectator_pos": {"pos": [0, 98, 0], "yaw": 0.0, "pitch": 35.0},
        "build_bounds": {"min": [-120, 50, -120], "max": [120, 108, 120]},
        "island_heal_radius": 18,
        "teams": teams_json,
        "emerald_gens": emerald_gens,
        "diamond_islands": diamond_islands,
    }
    return canvas, config


def color_glacier(blk: str) -> Tuple[int, int, int]:
    if "red_concrete" in blk or "red_terracotta" in blk:
        return (212, 62, 58)
    if "blue_concrete" in blk or "blue_terracotta" in blk:
        return (56, 118, 218)
    if "green_concrete" in blk or "green_terracotta" in blk:
        return (54, 166, 92)
    if "yellow_concrete" in blk or "yellow_terracotta" in blk:
        return (236, 190, 54)
    if "emerald" in blk:
        return (36, 214, 116)
    if "diamond" in blk:
        return (72, 232, 240)
    if "gold" in blk:
        return (248, 210, 66)
    if "iron" in blk:
        return (216, 222, 228)
    if "ice_crystal" in blk or "soul_lantern" in blk:
        return (116, 234, 255)
    if "sea_lantern" in blk:
        return (206, 246, 255)
    if "chiseled_packed_ice" in blk or "packed_ice" in blk:
        return (132, 188, 242)
    if "snow" in blk:
        return (242, 247, 252)
    if "calcite" in blk or "quartz" in blk:
        return (222, 228, 234)
    if "deepslate" in blk:
        return (68, 76, 92)
    return (130, 140, 152)


def render_preview_board(canvas: BlockCanvas, cfg: dict, out_png: Path) -> None:
    import render_v2_preview as prev

    orig_fn = prev.base_color
    prev.base_color = color_glacier
    try:
        iso_mid = prev.render_isometric(canvas.blocks, (-38, 38), (-38, 38), 760, 560, tile=4)
        iso_base = prev.render_isometric(canvas.blocks, (44, 108), (-26, 26), 760, 560, tile=5)
    finally:
        prev.base_color = orig_fn

    bmin, bmax = cfg["build_bounds"]["min"], cfg["build_bounds"]["max"]
    w = bmax[0] - bmin[0] + 1
    h = bmax[2] - bmin[2] + 1
    top: Dict[Tuple[int, int], Tuple[int, str]] = {}
    for (x, y, z), blk in canvas.blocks.items():
        cur = top.get((x, z))
        if cur is None or y > cur[0]:
            top[(x, z)] = (y, blk)
    top_img = Image.new("RGB", (w, h), (16, 21, 32))
    tpx = top_img.load()
    for (x, z), (y, blk) in top.items():
        c = color_glacier(blk)
        boost = max(-24, min(28, (y - 64) * 3))
        tpx[x - bmin[0], z - bmin[2]] = (
            max(0, min(255, c[0] + boost)),
            max(0, min(255, c[1] + boost)),
            max(0, min(255, c[2] + boost)),
        )

    x_min, x_max, y_min, y_max = -112, 112, 48, 96
    sw, sh = x_max - x_min + 1, y_max - y_min + 1
    proj: Dict[Tuple[int, int], Tuple[int, str]] = {}
    for (x, y, z), blk in canvas.blocks.items():
        if -28 <= z <= 28 and x_min <= x <= x_max and y_min <= y <= y_max:
            cur = proj.get((x, y))
            if cur is None or z > cur[0]:
                proj[(x, y)] = (z, blk)
    side_img = Image.new("RGB", (sw, sh), (18, 24, 36))
    spx = side_img.load()
    for (x, y), (_, blk) in proj.items():
        spx[x - x_min, y_max - y] = color_glacier(blk)

    board = Image.new("RGB", (1560, 1180), (12, 16, 24))
    draw = ImageDraw.Draw(board)
    board.paste(iso_mid, (20, 44))
    board.paste(iso_base, (780, 44))
    board.paste(top_img.resize((500, 500), Image.NEAREST), (40, 646))
    board.paste(side_img.resize((960, 250), Image.NEAREST), (570, 760))

    labels = [
        (26, 16, "1. Central 5-Shard Cluster 3D Isometric (Crown Shard Y=71 + 4 Emerald Shards Y=64, Open Edges)"),
        (786, 16, "2. Red Glacial Base (Y=64, Zero Fences/Walls) + Low Reef (Y=58) + High Sky-Drop Shard (Y=73)"),
        (40, 620, "3. Full Map Top-Down (217x217, 90 deg 4-Way Symmetry, X/Z in [-108..108])"),
        (570, 730, "4. Multi-Elevation Side Profile (Y=58 Low Reefs / Y=64 Base & Mid Ring / Y=71 Crown / Y=73 Sky Shards)"),
    ]
    for lx, ly, text in labels:
        draw.text((lx, ly), text, fill=(220, 234, 248))

    board.save(out_png)


def main() -> None:
    base_dir = Path("/working_dir/c_4cebd60a80b568a3/artifacts/file_generation/ttl=63d")
    inter_dir = base_dir / "intermediate" / "shattered_glacier_4x5"
    if inter_dir.exists():
        shutil.rmtree(inter_dir)
    inter_dir.mkdir(parents=True, exist_ok=True)
    OUT_DIR.mkdir(parents=True, exist_ok=True)

    canvas, cfg = build_shattered_glacier_4x5()
    # Hard assertions: ZERO brittle_ice, ZERO icicle, ZERO fences, ZERO walls!
    for (x, y, z), blk in canvas.blocks.items():
        for bad in ("brittle_ice", "icicle", "fence", "wall"):
            assert bad not in blk, f"Disallowed block {blk} at {(x,y,z)}"
    stats = core.validate_map("shattered_glacier_4x5", canvas, cfg)

    mdir = inter_dir / "shattered_glacier_4x5"
    mdir.mkdir(parents=True, exist_ok=True)
    rle_lines = canvas.write_rle(mdir / "map.rle")
    with (mdir / "config.json").open("w", encoding="utf-8", newline="\n") as f:
        json.dump(cfg, f, ensure_ascii=False, indent=2)
        f.write("\n")
    core.write_anvil_world(mdir / "world", "shattered_glacier_4x5", canvas, (0, 114, 0))

    preview_png = OUT_DIR / "shattered_glacier_preview.png"
    render_preview_board(canvas, cfg, preview_png)

    gen_dst = inter_dir / "generator"
    gen_dst.mkdir(parents=True, exist_ok=True)
    shutil.copy2(Path(__file__), gen_dst / "build_shattered_glacier_4x5.py")
    shutil.copy2(base_dir / "intermediate" / "build_horizon_bedwars_maps.py", gen_dst / "build_horizon_bedwars_maps.py")

    (inter_dir / "LICENSE").write_text(
        (base_dir / "intermediate" / "horizon_bedwars_maps_26_4_1" / "LICENSE").read_text(encoding="utf-8"),
        encoding="utf-8",
        newline="\n",
    )
    readme = f"""# Shattered Glacier Archipelago (`shattered_glacier_4x5`)

Minecraft Java 26.4.1 (DataVersion `5141`) · MIT Original Design · Pure Competitive 4×5 BedWars Map.

- 实际建筑范围：`{stats['actual_min']}` → `{stats['actual_max']}`（217×217，略大于园林）
- 立体碎岛群：中央制高点碎岛（`Y=71`）+ 4 座绿宝石碎岛环（`Y=64`）+ 4 座低空潜行碎礁（`Y=58`）+ 4 座高空跳板浮岩（`Y=73`）+ 4 组双层钻石碎岛（`Y=64` + `Y=71`）+ 4 座极渊冰殿基地（`Y=64`）
- 全部碎岛之间保留纯虚空，且**所有岛屿边缘零栅栏、零围栏**，搭桥与击退手感完全通透
- 26.4 纯竞技合规：仅使用不打滑浮冰砖、方解石套件、雪砖与冰晶；0 脆冰、0 冰锥、0 栅栏/围墙、0 羊毛、0 预摆床/村民/告示牌/头颅
- 方块总数：{stats['block_count']}（{stats['unique_block_types']} 种 26.4.1 合法方块），RLE 行数：{rle_lines}
"""
    (inter_dir / "README.md").write_text(readme, encoding="utf-8", newline="\n")

    zip_path = OUT_DIR / "shattered_glacier_4x5.zip"
    with zipfile.ZipFile(zip_path, "w", compression=zipfile.ZIP_DEFLATED, compresslevel=9) as zf:
        for fp in sorted(inter_dir.rglob("*")):
            if fp.is_file():
                zf.write(fp, fp.relative_to(inter_dir))

    print(f"[OK] shattered_glacier_4x5 (no fences/walls): {stats}, rle_lines={rle_lines}")
    print(f"[ZIP] {zip_path} ({zip_path.stat().st_size:,} bytes)")
    print(f"[PNG] {preview_png} ({preview_png.stat().st_size:,} bytes)")


if __name__ == "__main__":
    main()
