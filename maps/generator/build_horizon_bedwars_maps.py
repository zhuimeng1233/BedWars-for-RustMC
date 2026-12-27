#!/usr/bin/env python3
"""
Horizon BedWars Map Generator for Minecraft Java Edition 26.4.1 (DataVersion 5141)
Original architectural design — MIT License.

Generates two pure-competitive Bed Wars maps:
  1. autumn_garden_4x5 : Chinese Autumn Garden (4 teams x max 5 players, 90° 4-way symmetry)
  2. twin_castle_2x4   : Medieval Twin Castle Corridor (2 teams x max 4 players, 64x256)

Exports for each map:
  - map.rle      : 3D box RLE lines: x0 y0 z0 x1 y1 z1 minecraft:block_id[block_states]
  - config.json  : Complete team/generator/shop/bed/bounds coordinates for horizon_bedwars
  - world/       : Valid Minecraft Java 26.4.1 Anvil void world (level.dat + region/*.mca)
"""

from __future__ import annotations

import gzip
import json
import math
import os
import shutil
import struct
import time
import zipfile
import zlib
from collections import defaultdict
from pathlib import Path
from typing import Dict, Iterable, List, Optional, Tuple

DATA_VERSION = 5141  # Minecraft Java Edition 26.4.1

# ---------------------------------------------------------------------------
# Blockstate parsing & rotation helpers
# ---------------------------------------------------------------------------

FACING_CW = {"north": "east", "east": "south", "south": "west", "west": "north"}
AXIS_CW = {"x": "z", "z": "x", "y": "y"}


def parse_block(spec: str) -> Tuple[str, Dict[str, str]]:
    if "[" not in spec:
        return spec, {}
    name, rest = spec.split("[", 1)
    props_str = rest.rstrip("]")
    props: Dict[str, str] = {}
    if props_str:
        for item in props_str.split(","):
            k, v = item.split("=", 1)
            props[k.strip()] = v.strip()
    return name, props


def format_block(name: str, props: Dict[str, str]) -> str:
    if not props:
        return name
    inner = ",".join(f"{k}={props[k]}" for k in sorted(props.keys()))
    return f"{name}[{inner}]"


def rotate_block_cw(spec: str, steps: int = 1) -> str:
    """Rotate blockstate clockwise (looking down from +Y: N->E->S->W, i.e., (x, z) -> (-z, x))."""
    steps %= 4
    if steps == 0 or "[" not in spec:
        return spec
    name, props = parse_block(spec)
    for _ in range(steps):
        new_props: Dict[str, str] = {}
        # Handle directional boolean properties (fences, walls, iron_bars)
        dir_keys = ("north", "east", "south", "west")
        if any(k in props for k in dir_keys):
            for k, v in props.items():
                if k in FACING_CW:
                    new_props[FACING_CW[k]] = v
                else:
                    new_props[k] = v
        else:
            new_props = dict(props)
        if "facing" in new_props and new_props["facing"] in FACING_CW:
            new_props["facing"] = FACING_CW[new_props["facing"]]
        if "axis" in new_props and new_props["axis"] in AXIS_CW:
            new_props["axis"] = AXIS_CW[new_props["axis"]]
        props = new_props
    return format_block(name, props)


def rotate_xz_cw(x: int, z: int, steps: int = 1) -> Tuple[int, int]:
    """Rotate (x, z) clockwise around (0, 0): +X -> +Z -> -X -> -Z."""
    steps %= 4
    for _ in range(steps):
        x, z = -z, x
    return x, z


def rotate_yaw_cw(yaw: float, steps: int = 1) -> float:
    """Minecraft yaw: 0=+Z(S), 90=-X(W), 180=-Z(N), -90=+X(E). CW adds +90 deg."""
    y = (yaw + 90.0 * (steps % 4)) % 360.0
    if y > 180.0:
        y -= 360.0
    if y == -180.0:
        y = 180.0
    return y


# ---------------------------------------------------------------------------
# Voxel Canvas with RLE & Symmetry support
# ---------------------------------------------------------------------------

class BlockCanvas:
    def __init__(self) -> None:
        self.blocks: Dict[Tuple[int, int, int], str] = {}

    def set(self, x: int, y: int, z: int, block: str) -> None:
        if block == "minecraft:air":
            self.blocks.pop((x, y, z), None)
        else:
            self.blocks[(x, y, z)] = block

    def get(self, x: int, y: int, z: int) -> str:
        return self.blocks.get((x, y, z), "minecraft:air")

    def fill(self, x0: int, y0: int, z0: int, x1: int, y1: int, z1: int, block: str) -> None:
        xa, xb = min(x0, x1), max(x0, x1)
        ya, yb = min(y0, y1), max(y0, y1)
        za, zb = min(z0, z1), max(z0, z1)
        for y in range(ya, yb + 1):
            for z in range(za, zb + 1):
                for x in range(xa, xb + 1):
                    self.set(x, y, z, block)

    def clear_box(self, x0: int, y0: int, z0: int, x1: int, y1: int, z1: int) -> None:
        self.fill(x0, y0, z0, x1, y1, z1, "minecraft:air")

    def stamp_rotated(
        self,
        sub: "BlockCanvas",
        steps: int,
        color_map: Optional[Dict[str, str]] = None,
    ) -> None:
        for (x, y, z), blk in sub.blocks.items():
            if color_map:
                for src, dst in color_map.items():
                    if src in blk:
                        blk = blk.replace(src, dst)
                        break
            rx, rz = rotate_xz_cw(x, z, steps)
            rblk = rotate_block_cw(blk, steps)
            self.set(rx, y, rz, rblk)

    def to_rle_boxes(self) -> List[Tuple[int, int, int, int, int, int, str]]:
        """Greedy 3D box compression (100% lossless)."""
        if not self.blocks:
            return []
        by_y: Dict[int, Dict[Tuple[int, int], str]] = defaultdict(dict)
        for (x, y, z), blk in self.blocks.items():
            by_y[y][(x, z)] = blk

        ys = sorted(by_y.keys())
        # First compress each Y layer into 2D rectangles
        layer_rects: Dict[int, List[Tuple[int, int, int, int, str]]] = {}
        for y in ys:
            grid = by_y[y]
            visited = set()
            rects: List[Tuple[int, int, int, int, str]] = []
            for (x, z) in sorted(grid.keys(), key=lambda p: (p[1], p[0])):
                if (x, z) in visited:
                    continue
                blk = grid[(x, z)]
                # Expand X
                x1 = x
                while (x1 + 1, z) in grid and (x1 + 1, z) not in visited and grid[(x1 + 1, z)] == blk:
                    x1 += 1
                # Expand Z
                z1 = z
                while True:
                    nz = z1 + 1
                    if all(
                        (cx, nz) in grid and (cx, nz) not in visited and grid[(cx, nz)] == blk
                        for cx in range(x, x1 + 1)
                    ):
                        z1 = nz
                    else:
                        break
                for cz in range(z, z1 + 1):
                    for cx in range(x, x1 + 1):
                        visited.add((cx, cz))
                rects.append((x, z, x1, z1, blk))
            layer_rects[y] = rects

        # Merge identical 2D rectangles across consecutive Y layers
        active: Dict[Tuple[int, int, int, int, str], Tuple[int, int]] = {}
        boxes: List[Tuple[int, int, int, int, int, int, str]] = []
        for y in ys:
            current_set = set(layer_rects[y])
            # Flush boxes that do not continue into y
            for key in list(active.keys()):
                if key not in current_set or active[key][1] != y - 1:
                    y0, y1 = active.pop(key)
                    x0, z0, x1, z1, blk = key
                    boxes.append((x0, y0, z0, x1, y1, z1, blk))
            for key in layer_rects[y]:
                if key in active:
                    active[key] = (active[key][0], y)
                else:
                    active[key] = (y, y)
        for key, (y0, y1) in active.items():
            x0, z0, x1, z1, blk = key
            boxes.append((x0, y0, z0, x1, y1, z1, blk))

        boxes.sort(key=lambda b: (b[1], b[2], b[0], b[6]))
        return boxes

    def write_rle(self, path: Path) -> int:
        boxes = self.to_rle_boxes()
        # Verify lossless round-trip
        decoded_count = 0
        for x0, y0, z0, x1, y1, z1, blk in boxes:
            decoded_count += (x1 - x0 + 1) * (y1 - y0 + 1) * (z1 - z0 + 1)
        assert decoded_count == len(self.blocks), f"RLE count mismatch: {decoded_count} vs {len(self.blocks)}"
        with path.open("w", encoding="utf-8", newline="\n") as f:
            for x0, y0, z0, x1, y1, z1, blk in boxes:
                f.write(f"{x0} {y0} {z0} {x1} {y1} {z1} {blk}\n")
        return len(boxes)


# ---------------------------------------------------------------------------
# Minimal NBT & Anvil (.mca + level.dat) writer for Java 26.4.1
# ---------------------------------------------------------------------------

TAG_END = 0
TAG_BYTE = 1
TAG_SHORT = 2
TAG_INT = 3
TAG_LONG = 4
TAG_FLOAT = 5
TAG_DOUBLE = 6
TAG_BYTE_ARRAY = 7
TAG_STRING = 8
TAG_LIST = 9
TAG_COMPOUND = 10
TAG_INT_ARRAY = 11
TAG_LONG_ARRAY = 12


def _nbt_str(s: str) -> bytes:
    b = s.encode("utf-8")
    return struct.pack(">H", len(b)) + b


def _nbt_payload(tag_type: int, value) -> bytes:
    if tag_type == TAG_BYTE:
        return struct.pack(">b", value)
    if tag_type == TAG_SHORT:
        return struct.pack(">h", value)
    if tag_type == TAG_INT:
        return struct.pack(">i", value)
    if tag_type == TAG_LONG:
        return struct.pack(">q", value)
    if tag_type == TAG_FLOAT:
        return struct.pack(">f", value)
    if tag_type == TAG_DOUBLE:
        return struct.pack(">d", value)
    if tag_type == TAG_STRING:
        return _nbt_str(value)
    if tag_type == TAG_BYTE_ARRAY:
        return struct.pack(">i", len(value)) + bytes(value)
    if tag_type == TAG_INT_ARRAY:
        return struct.pack(">i", len(value)) + b"".join(struct.pack(">i", v) for v in value)
    if tag_type == TAG_LONG_ARRAY:
        return struct.pack(">i", len(value)) + b"".join(struct.pack(">q", v) for v in value)
    if tag_type == TAG_LIST:
        elem_type, elems = value
        out = bytearray(struct.pack(">bi", elem_type, len(elems)))
        for e in elems:
            out.extend(_nbt_payload(elem_type, e))
        return bytes(out)
    if tag_type == TAG_COMPOUND:
        out = bytearray()
        for k, (t, v) in value.items():
            out.append(t)
            out.extend(_nbt_str(k))
            out.extend(_nbt_payload(t, v))
        out.append(TAG_END)
        return bytes(out)
    raise ValueError(f"Unsupported NBT tag type: {tag_type}")


def nbt_root(name: str, compound: dict) -> bytes:
    return bytes([TAG_COMPOUND]) + _nbt_str(name) + _nbt_payload(TAG_COMPOUND, compound)


def pack_block_indices(indices: List[int], bits: int) -> List[int]:
    """Pack 4096 palette indices into Java 1.16+ non-spanning 64-bit signed longs."""
    per_long = 64 // bits
    mask = (1 << bits) - 1
    out: List[int] = []
    for i in range(0, 4096, per_long):
        val = 0
        for j in range(per_long):
            idx = i + j
            if idx >= 4096:
                break
            val |= (indices[idx] & mask) << (j * bits)
        if val >= (1 << 63):
            val -= 1 << 64
        out.append(val)
    return out


def build_chunk_nbt(cx: int, cz: int, chunk_blocks: Dict[Tuple[int, int, int], str]) -> bytes:
    sections_by_sy: Dict[int, Dict[Tuple[int, int, int], str]] = defaultdict(dict)
    for (x, y, z), blk in chunk_blocks.items():
        sy = y >> 4
        sections_by_sy[sy][(x & 15, y & 15, z & 15)] = blk

    section_list = []
    # Overworld sections from Y=-4 (-64) to Y=19 (+319)
    for sy in range(-4, 20):
        sblocks = sections_by_sy.get(sy)
        if not sblocks:
            palette = [
                {"Name": (TAG_STRING, "minecraft:air")}
            ]
            block_states = {
                "palette": (TAG_LIST, (TAG_COMPOUND, palette)),
            }
        else:
            palette_map: Dict[str, int] = {"minecraft:air": 0}
            palette_order: List[str] = ["minecraft:air"]
            indices = [0] * 4096
            for (lx, ly, lz), blk in sblocks.items():
                if blk not in palette_map:
                    palette_map[blk] = len(palette_order)
                    palette_order.append(blk)
                indices[(ly << 8) | (lz << 4) | lx] = palette_map[blk]
            palette_nbt = []
            for spec in palette_order:
                bname, bprops = parse_block(spec)
                entry = {"Name": (TAG_STRING, bname)}
                if bprops:
                    entry["Properties"] = (
                        TAG_COMPOUND,
                        {k: (TAG_STRING, v) for k, v in sorted(bprops.items())},
                    )
                palette_nbt.append(entry)
            bits = max(4, (len(palette_order) - 1).bit_length())
            packed = pack_block_indices(indices, bits)
            block_states = {
                "palette": (TAG_LIST, (TAG_COMPOUND, palette_nbt)),
                "data": (TAG_LONG_ARRAY, packed),
            }

        biomes = {
            "palette": (TAG_LIST, (TAG_STRING, ["minecraft:the_void"])),
        }
        section_list.append(
            {
                "Y": (TAG_BYTE, sy),
                "block_states": (TAG_COMPOUND, block_states),
                "biomes": (TAG_COMPOUND, biomes),
            }
        )

    chunk_compound = {
        "DataVersion": (TAG_INT, DATA_VERSION),
        "xPos": (TAG_INT, cx),
        "yPos": (TAG_INT, -4),
        "zPos": (TAG_INT, cz),
        "Status": (TAG_STRING, "minecraft:full"),
        "LastUpdate": (TAG_LONG, 0),
        "InhabitedTime": (TAG_LONG, 0),
        "sections": (TAG_LIST, (TAG_COMPOUND, section_list)),
        "block_entities": (TAG_LIST, (TAG_COMPOUND, [])),
        "block_ticks": (TAG_LIST, (TAG_COMPOUND, [])),
        "fluid_ticks": (TAG_LIST, (TAG_COMPOUND, [])),
        "isLightOn": (TAG_BYTE, 1),
    }
    return nbt_root("", chunk_compound)


def write_anvil_world(
    world_dir: Path,
    level_name: str,
    canvas: BlockCanvas,
    spawn_xyz: Tuple[int, int, int],
) -> None:
    region_dir = world_dir / "region"
    region_dir.mkdir(parents=True, exist_ok=True)

    # Group blocks by chunk and region
    chunks_by_region: Dict[Tuple[int, int], Dict[Tuple[int, int], Dict[Tuple[int, int, int], str]]] = defaultdict(
        lambda: defaultdict(dict)
    )
    for (x, y, z), blk in canvas.blocks.items():
        cx, cz = x >> 4, z >> 4
        rx, rz = cx >> 5, cz >> 5
        chunks_by_region[(rx, rz)][(cx, cz)][(x, y, z)] = blk

    now_sec = int(time.time())
    for (rx, rz), region_chunks in chunks_by_region.items():
        locations = bytearray(4096)
        timestamps = bytearray(4096)
        body = bytearray()
        next_sector = 2  # Sectors 0 and 1 are header

        for (cx, cz), cblocks in region_chunks.items():
            raw_nbt = build_chunk_nbt(cx, cz, cblocks)
            compressed = zlib.compress(raw_nbt, level=6)
            payload = struct.pack(">IB", len(compressed) + 1, 2) + compressed
            sector_count = (len(payload) + 4095) // 4096
            padded = payload + bytes(sector_count * 4096 - len(payload))

            idx = ((cx & 31) + (cz & 31) * 32) * 4
            locations[idx : idx + 3] = next_sector.to_bytes(3, "big")
            locations[idx + 3] = sector_count
            struct.pack_into(">I", timestamps, idx, now_sec)

            body.extend(padded)
            next_sector += sector_count

        mca_path = region_dir / f"r.{rx}.{rz}.mca"
        with mca_path.open("wb") as f:
            f.write(locations)
            f.write(timestamps)
            f.write(body)

    # Write level.dat (Java 26.4.1 void flat world)
    sx, sy, sz = spawn_xyz
    overworld_gen = {
        "type": (TAG_STRING, "minecraft:flat"),
        "settings": (
            TAG_COMPOUND,
            {
                "biome": (TAG_STRING, "minecraft:the_void"),
                "features": (TAG_BYTE, 0),
                "lakes": (TAG_BYTE, 0),
                "layers": (TAG_LIST, (TAG_COMPOUND, [])),
                "structure_overrides": (TAG_LIST, (TAG_STRING, [])),
            },
        ),
    }
    level_data = {
        "Data": (
            TAG_COMPOUND,
            {
                "DataVersion": (TAG_INT, DATA_VERSION),
                "version": (TAG_INT, 19133),
                "Version": (
                    TAG_COMPOUND,
                    {
                        "Id": (TAG_INT, DATA_VERSION),
                        "Name": (TAG_STRING, "26.4.1"),
                        "Series": (TAG_STRING, "main"),
                        "Snapshot": (TAG_BYTE, 0),
                    },
                ),
                "LevelName": (TAG_STRING, level_name),
                "LastPlayed": (TAG_LONG, int(time.time() * 1000)),
                "GameType": (TAG_INT, 1),
                "Difficulty": (TAG_BYTE, 2),
                "allowCommands": (TAG_BYTE, 1),
                "initialized": (TAG_BYTE, 1),
                "SpawnX": (TAG_INT, sx),
                "SpawnY": (TAG_INT, sy),
                "SpawnZ": (TAG_INT, sz),
                "SpawnAngle": (TAG_FLOAT, 0.0),
                "DayTime": (TAG_LONG, 6000),
                "Time": (TAG_LONG, 6000),
                "raining": (TAG_BYTE, 0),
                "thundering": (TAG_BYTE, 0),
                "GameRules": (
                    TAG_COMPOUND,
                    {
                        "doDaylightCycle": (TAG_STRING, "false"),
                        "doWeatherCycle": (TAG_STRING, "false"),
                        "doMobSpawning": (TAG_STRING, "false"),
                        "doFireTick": (TAG_STRING, "false"),
                    },
                ),
                "WorldGenSettings": (
                    TAG_COMPOUND,
                    {
                        "bonus_chest": (TAG_BYTE, 0),
                        "generate_features": (TAG_BYTE, 0),
                        "seed": (TAG_LONG, 20260401),
                        "dimensions": (
                            TAG_COMPOUND,
                            {
                                "minecraft:overworld": (
                                    TAG_COMPOUND,
                                    {
                                        "type": (TAG_STRING, "minecraft:overworld"),
                                        "generator": (TAG_COMPOUND, overworld_gen),
                                    },
                                )
                            },
                        ),
                    },
                ),
            },
        )
    }
    with gzip.open(world_dir / "level.dat", "wb") as f:
        f.write(nbt_root("", level_data))


# ---------------------------------------------------------------------------
# Architectural primitives
# ---------------------------------------------------------------------------

def add_floating_island_underside(
    canvas: BlockCanvas,
    cx: int,
    cz: int,
    rx: float,
    rz: float,
    top_y: int,
    depth: int,
    rim_block: str,
    body_blocks: Tuple[str, str, str],
) -> None:
    """Sculpt a tapered rocky/organic underside below top_y down to top_y - depth."""
    for dy in range(1, depth + 1):
        t = dy / depth
        scale = max(0.15, (1.0 - t ** 1.45))
        y = top_y - dy
        for dz in range(-int(rz) - 1, int(rz) + 2):
            for dx in range(-int(rx) - 1, int(rx) + 2):
                nx = dx / (rx * scale)
                nz = dz / (rz * scale)
                # Subtle deterministic organic wobble
                wobble = 0.08 * math.sin(dx * 0.7 + dy * 0.9) * math.cos(dz * 0.7 - dy * 0.6)
                dist2 = nx * nx + nz * nz + wobble
                if dist2 <= 1.0:
                    if dy == 1:
                        blk = rim_block
                    elif (dx * 7 + dz * 13 + dy * 5) % 7 == 0:
                        blk = body_blocks[2]
                    elif (dx + dz + dy) % 3 == 0:
                        blk = body_blocks[1]
                    else:
                        blk = body_blocks[0]
                    canvas.set(cx + dx, y, cz + dz, blk)


def add_autumn_poplar_tree(canvas: BlockCanvas, tx: int, base_y: int, tz: int, height: int, leaf_palette: Tuple[str, str, str]) -> None:
    """Build a sculpted Chinese-garden autumn poplar tree (26.3 poplar wood + 3-color leaves, persistent=true)."""
    # Trunk
    for y in range(base_y, base_y + height):
        canvas.set(tx, y, tz, "minecraft:poplar_log[axis=y]")
    # Roots / base accent
    for dx, dz in ((1, 0), (-1, 0), (0, 1), (0, -1)):
        if canvas.get(tx + dx, base_y - 1, tz + dz) != "minecraft:air":
            canvas.set(tx + dx, base_y, tz + dz, "minecraft:poplar_slab[type=bottom]")

    # Layered canopy (starts at base_y + 3 so head clearance is >= 3 blocks underneath!)
    top = base_y + height
    layers = [
        (top - 3, 2.6, leaf_palette[0]),
        (top - 2, 3.1, leaf_palette[1]),
        (top - 1, 2.7, leaf_palette[0]),
        (top, 2.1, leaf_palette[2]),
        (top + 1, 1.3, leaf_palette[1]),
        (top + 2, 0.5, leaf_palette[2]),
    ]
    for ly, rad, primary_leaf in layers:
        ir = int(math.ceil(rad))
        for dz in range(-ir, ir + 1):
            for dx in range(-ir, ir + 1):
                if dx == 0 and dz == 0 and ly < top:
                    continue
                d = math.hypot(dx, dz)
                if d <= rad + 0.15:
                    # Mix warm autumn leaves deterministically
                    h = (dx * 11 + dz * 17 + ly * 7) % 10
                    if h < 6:
                        leaf = primary_leaf
                    elif h < 8:
                        leaf = leaf_palette[1]
                    else:
                        leaf = leaf_palette[2]
                    canvas.set(tx + dx, ly, tz + dz, f"{leaf}[persistent=true]")


# ---------------------------------------------------------------------------
# MAP 1: Autumn Chinese Garden (4 teams x max 5 players, 90° 4-way symmetry)
# ---------------------------------------------------------------------------

def build_autumn_garden_4x5() -> Tuple[BlockCanvas, dict]:
    canvas = BlockCanvas()
    Y0 = 64  # Main playable deck Y

    # 1. CENTRAL ISLAND: Autumn Dappled-Forest Chinese Garden (radius 21, diameter 43x43)
    add_floating_island_underside(
        canvas,
        0,
        0,
        21.0,
        21.0,
        Y0,
        12,
        rim_block="minecraft:dirt",
        body_blocks=("minecraft:stone", "minecraft:andesite", "minecraft:polished_calcite"),
    )

    # Top deck: grass + cobbled calcite/stone garden walkways + shallow lotus ponds
    for dz in range(-21, 22):
        for dx in range(-21, 22):
            d = math.hypot(dx, dz)
            if d > 21.3:
                continue
            # Outer rim stone border
            if d >= 19.6:
                blk = "minecraft:polished_calcite_bricks" if (dx + dz) % 2 == 0 else "minecraft:stone_bricks"
            # Main cardinal walkways (5 wide)
            elif abs(dx) <= 2 or abs(dz) <= 2:
                if abs(dx) == 2 or abs(dz) == 2:
                    blk = "minecraft:polished_calcite_bricks"
                else:
                    blk = "minecraft:smooth_quartz" if (dx + dz) % 3 == 0 else "minecraft:polished_calcite"
            # Inner octagon pavilion plaza (radius <= 9)
            elif d <= 9.2:
                blk = "minecraft:polished_calcite_bricks" if (dx + dz) % 2 == 0 else "minecraft:polished_calcite"
            # 4 diagonal lotus ponds (shallow 1-block water at Y0-1, stone floor at Y0-2, easy step-out)
            elif 10.2 <= d <= 14.5 and abs(dx) >= 4 and abs(dz) >= 4:
                canvas.set(dx, Y0 - 1, dz, "minecraft:stone_bricks")
                canvas.set(dx, Y0, dz, "minecraft:water[level=0]")
                continue
            else:
                blk = "minecraft:grass_block" if (dx * 3 + dz * 5) % 5 != 0 else "minecraft:moss_block"
            canvas.set(dx, Y0, dz, blk)

    # Central two-tier Chinese Octagonal Pavilion (歇山八角亭, Y0..Y0+20)
    # 8 crimson/poplar pillars at radius ~7, open cardinal entrances (5 wide x 6 high!)
    pavilion_pillars = [
        (6, 3), (6, -3), (-6, 3), (-6, -3),
        (3, 6), (-3, 6), (3, -6), (-3, -6),
    ]
    for px, pz in pavilion_pillars:
        canvas.set(px, Y0 + 1, pz, "minecraft:polished_calcite")
        for y in range(Y0 + 2, Y0 + 8):
            canvas.set(px, y, pz, "minecraft:red_terracotta")
        canvas.set(px, Y0 + 8, pz, "minecraft:poplar_planks")

    # First-tier eaves & 2nd floor gallery (Y0 + 7)
    for dz in range(-8, 9):
        for dx in range(-8, 9):
            d = math.hypot(dx, dz)
            if 3.2 <= d <= 7.8:
                canvas.set(dx, Y0 + 7, dz, "minecraft:poplar_planks")
            elif 7.8 < d <= 9.4:
                # Sweeping dark tile eaves
                canvas.set(dx, Y0 + 7, dz, "minecraft:deepslate_tile_slab[type=bottom]")
    # Upturned eave corners (飞檐翘角)
    for sx in (-1, 1):
        for sz in (-1, 1):
            canvas.set(sx * 7, Y0 + 8, sz * 7, "minecraft:deepslate_tile_slab[type=bottom]")
            canvas.set(sx * 8, Y0 + 8, sz * 4, "minecraft:deepslate_tile_slab[type=bottom]")
            canvas.set(sx * 4, Y0 + 8, sz * 8, "minecraft:deepslate_tile_slab[type=bottom]")

    # Upper tier pillars & pagoda roof (Y0+8..Y0+19)
    for sx in (-4, 4):
        for sz in (-4, 4):
            for y in range(Y0 + 8, Y0 + 13):
                canvas.set(sx, y, sz, "minecraft:red_terracotta")
    for layer, rad in enumerate([6.4, 5.2, 4.0, 2.8, 1.6, 0.6]):
        ry = Y0 + 13 + layer
        ir = int(math.ceil(rad))
        for dz in range(-ir, ir + 1):
            for dx in range(-ir, ir + 1):
                d = math.hypot(dx, dz)
                if d <= rad:
                    blk = "minecraft:deepslate_tiles" if d <= rad - 0.9 else "minecraft:deepslate_tile_slab[type=bottom]"
                    canvas.set(dx, ry, dz, blk)
    # Golden finial spire
    canvas.set(0, Y0 + 19, 0, "minecraft:gold_block")
    canvas.set(0, Y0 + 20, 0, "minecraft:lantern[hanging=false]")

    # Hanging lanterns inside pavilion
    for sx, sz in ((4, 0), (-4, 0), (0, 4), (0, -4)):
        canvas.set(sx, Y0 + 6, sz, "minecraft:lantern[hanging=true]")

    # 4 smooth staircases from ground (Y0) up to 2nd floor gallery (Y0+7) along diagonals?
    # Better: gentle 2-wide staircases along the 4 inner diagonal corners, clear of cardinal roads
    for steps in range(4):
        # Build one stair in +X/+Z quadrant and rotate 4x
        sub_stair = BlockCanvas()
        for i in range(7):
            # Goes from (6, Y0+1, 2) -> (6, Y0+7, 2)? Let's run tangentially outside pillar ring
            sx = 8
            sz = -3 + i
            sy = Y0 + 1 + i
            sub_stair.set(sx, sy, sz, "minecraft:poplar_stairs[facing=south,half=bottom]")
            sub_stair.set(sx + 1, sy, sz, "minecraft:poplar_stairs[facing=south,half=bottom]")
            # Support underneath
            sub_stair.set(sx, sy - 1, sz, "minecraft:polished_calcite_bricks")
            sub_stair.set(sx + 1, sy - 1, sz, "minecraft:polished_calcite_bricks")
        # Connect top of stair (8..9, Y0+7, 4) into gallery
        sub_stair.fill(7, Y0 + 7, 3, 9, Y0 + 7, 4, "minecraft:poplar_planks")
        canvas.stamp_rotated(sub_stair, steps)

    # 4 Autumn Poplar Trees on Mid Island (orange/yellow/red dappled forest vibe!)
    tree_spots = [
        (13, 13, ("minecraft:orange_poplar_leaves", "minecraft:yellow_poplar_leaves", "minecraft:red_poplar_leaves")),
        (-13, 13, ("minecraft:yellow_poplar_leaves", "minecraft:orange_poplar_leaves", "minecraft:red_poplar_leaves")),
        (-13, -13, ("minecraft:orange_poplar_leaves", "minecraft:red_poplar_leaves", "minecraft:yellow_poplar_leaves")),
        (13, -13, ("minecraft:yellow_poplar_leaves", "minecraft:red_poplar_leaves", "minecraft:orange_poplar_leaves")),
    ]
    for tx, tz, pal in tree_spots:
        # Solid grass pad around trunk
        canvas.fill(tx - 1, Y0, tz - 1, tx + 1, Y0, tz + 1, "minecraft:grass_block")
        add_autumn_poplar_tree(canvas, tx, Y0 + 1, tz, 6, pal)

    # 4 Emerald Generator pedestals on Mid Island at (±14, Y0+1, 0) and (0, Y0+1, ±14)
    emerald_gens = []
    for ex, ez in ((14, 0), (0, 14), (-14, 0), (0, -14)):
        canvas.fill(ex - 1, Y0, ez - 1, ex + 1, Y0, ez + 1, "minecraft:polished_calcite_bricks")
        canvas.set(ex, Y0, ez, "minecraft:emerald_block")
        # Low decorative stone lanterns flanking off-axis so walkway stays wide open
        emerald_gens.append([ex, Y0 + 1, ez])

    # 2. QUARTZ GARDEN OUTPOST ISLANDS (4x at ±44, 0 and 0, ±44; 9x9 each)
    # Build +X outpost template then stamp 4x
    outpost = BlockCanvas()
    ox = 44
    add_floating_island_underside(
        outpost,
        ox,
        0,
        4.6,
        4.6,
        Y0,
        6,
        rim_block="minecraft:quartz_bricks",
        body_blocks=("minecraft:smooth_quartz", "minecraft:polished_calcite", "minecraft:calcite"),
    )
    outpost.fill(ox - 4, Y0, -4, ox + 4, Y0, 4, "minecraft:smooth_quartz")
    # Decorative quartz garden border (slabs on N/S flanks, open E/W bridge lips)
    for dx in range(ox - 3, ox + 4):
        outpost.set(dx, Y0, -4, "minecraft:quartz_bricks")
        outpost.set(dx, Y0, 4, "minecraft:quartz_bricks")
    # 4 delicate quartz pavilion corner pillars + light airy roof (headroom 4 blocks!)
    for px in (ox - 3, ox + 3):
        for pz in (-3, 3):
            outpost.set(px, Y0 + 1, pz, "minecraft:chiseled_quartz_block")
            outpost.set(px, Y0 + 2, pz, "minecraft:quartz_pillar[axis=y]")
            outpost.set(px, Y0 + 3, pz, "minecraft:quartz_pillar[axis=y]")
            outpost.set(px, Y0 + 4, pz, "minecraft:quartz_pillar[axis=y]")
    outpost.fill(ox - 3, Y0 + 5, -3, ox + 3, Y0 + 5, 3, "minecraft:smooth_quartz_slab[type=bottom]")
    outpost.fill(ox - 2, Y0 + 5, -2, ox + 2, Y0 + 5, 2, "minecraft:smooth_quartz")
    outpost.fill(ox - 1, Y0 + 6, -1, ox + 1, Y0 + 6, 1, "minecraft:smooth_quartz_slab[type=bottom]")
    outpost.set(ox, Y0 + 4, 0, "minecraft:lantern[hanging=true]")
    # Central inlaid quartz garden motif on floor
    outpost.set(ox, Y0, 0, "minecraft:chiseled_quartz_block")
    for steps in range(4):
        canvas.stamp_rotated(outpost, steps)

    # 3. 4 DIAGONAL DIAMOND ISLANDS at (±52, 64, ±52), 13x13 each
    dia_tpl = BlockCanvas()
    dx0, dz0 = 52, 52
    add_floating_island_underside(
        dia_tpl,
        dx0,
        dz0,
        6.8,
        6.8,
        Y0,
        8,
        rim_block="minecraft:polished_calcite_bricks",
        body_blocks=("minecraft:stone", "minecraft:polished_calcite", "minecraft:packed_ice_bricks"),
    )
    for dz in range(-6, 7):
        for dx in range(-6, 7):
            if math.hypot(dx, dz) <= 6.6:
                blk = "minecraft:polished_calcite_bricks" if (dx + dz) % 2 == 0 else "minecraft:packed_ice_bricks"
                dia_tpl.set(dx0 + dx, Y0, dz0 + dz, blk)
    dia_tpl.set(dx0, Y0, dz0, "minecraft:diamond_block")
    # 4 corner calcite pillars + lantern arches (open walkways all around)
    for sx in (-4, 4):
        for sz in (-4, 4):
            dia_tpl.set(dx0 + sx, Y0 + 1, dz0 + sz, "minecraft:calcite_pillar[axis=y]")
            dia_tpl.set(dx0 + sx, Y0 + 2, dz0 + sz, "minecraft:calcite_pillar[axis=y]")
            dia_tpl.set(dx0 + sx, Y0 + 3, dz0 + sz, "minecraft:calcite_pillar[axis=y]")
            dia_tpl.set(dx0 + sx, Y0 + 4, dz0 + sz, "minecraft:polished_calcite_brick_slab[type=bottom]")
            dia_tpl.set(dx0 + sx, Y0 + 5, dz0 + sz, "minecraft:lantern[hanging=false]")
    diamond_islands = []
    for steps in range(4):
        canvas.stamp_rotated(dia_tpl, steps)
        rx, rz = rotate_xz_cw(dx0, dz0, steps)
        diamond_islands.append([rx, Y0 + 1, rz])

    # 4. 4 CHINESE COURTYARD TEAM BASES (center at (±80, 64, 0) & (0, 64, ±80), 27x27 each)
    # Build canonical RED team base at +X (center x=80, z=0), facing West (-X) toward Mid!
    base_tpl = BlockCanvas()
    bx = 80
    # Underside
    add_floating_island_underside(
        base_tpl,
        bx,
        0,
        13.5,
        13.5,
        Y0,
        11,
        rim_block="minecraft:polished_calcite_bricks",
        body_blocks=("minecraft:stone", "minecraft:andesite", "minecraft:polished_calcite"),
    )
    # Main flat courtyard deck: X in [67..93] (27 blocks), Z in [-13..13] (27 blocks)
    for z in range(-13, 14):
        for x in range(bx - 13, bx + 14):
            # Chamfer outer corners slightly for graceful Chinese courtyard silhouette
            if abs(x - bx) + abs(z) > 23:
                continue
            if abs(x - bx) == 13 or abs(z) == 13:
                blk = "minecraft:polished_calcite_bricks"
            elif abs(z) <= 2 or abs(x - bx) <= 2:
                blk = "minecraft:smooth_quartz" if (x + z) % 2 == 0 else "minecraft:polished_calcite"
            else:
                blk = "minecraft:polished_calcite" if (x + z) % 2 == 0 else "minecraft:stone_bricks"
            base_tpl.set(x, Y0, z, blk)

    # Team-color concrete trim along front bridge lip & courtyard rim (NO WOOL!)
    for z in range(-4, 5):
        base_tpl.set(bx - 13, Y0, z, "minecraft:red_concrete")
    for x in range(bx - 4, bx + 5):
        base_tpl.set(x, Y0, -13, "minecraft:red_concrete")
        base_tpl.set(x, Y0, 13, "minecraft:red_concrete")

    # Courtyard perimeter walls with WIDE open gates (5 wide x 4+ high for 3D A* AI!)
    # Front wall (x = bx - 12): open for z in [-3..3] (7 wide!)
    for z in range(-11, 12):
        if -3 <= z <= 3:
            continue
        base_tpl.set(bx - 12, Y0 + 1, z, "minecraft:polished_calcite_bricks")
        base_tpl.set(bx - 12, Y0 + 2, z, "minecraft:polished_calcite_brick_wall")
        if abs(z) in (4, 8, 11):
            base_tpl.set(bx - 12, Y0 + 2, z, "minecraft:calcite_pillar[axis=y]")
            base_tpl.set(bx - 12, Y0 + 3, z, "minecraft:red_concrete_slab[type=bottom]")

    # Front Moon-Gate Pavilion Arch over z in [-4..4] (clearance Y0+1..Y0+4 = 4 blocks high!)
    for sz in (-4, 4):
        for y in range(Y0 + 1, Y0 + 6):
            base_tpl.set(bx - 12, y, sz, "minecraft:red_terracotta")
    base_tpl.fill(bx - 12, Y0 + 5, -4, bx - 12, Y0 + 5, 4, "minecraft:poplar_planks")
    base_tpl.fill(bx - 13, Y0 + 6, -5, bx - 11, Y0 + 6, 5, "minecraft:deepslate_tile_slab[type=bottom]")
    base_tpl.fill(bx - 12, Y0 + 6, -4, bx - 12, Y0 + 6, 4, "minecraft:deepslate_tiles")
    base_tpl.fill(bx - 12, Y0 + 7, -3, bx - 12, Y0 + 7, 3, "minecraft:red_concrete_slab[type=bottom]")
    base_tpl.set(bx - 12, Y0 + 4, 0, "minecraft:lantern[hanging=true]")

    # Side walls (z = ±12): open for x in [bx-3..bx+3] (7 wide!)
    for sz in (-12, 12):
        for x in range(bx - 11, bx + 12):
            if bx - 3 <= x <= bx + 3:
                continue
            base_tpl.set(x, Y0 + 1, sz, "minecraft:polished_calcite_bricks")
            base_tpl.set(x, Y0 + 2, sz, "minecraft:polished_calcite_brick_wall")
            if x in (bx - 4, bx + 4):
                base_tpl.set(x, Y0 + 2, sz, "minecraft:red_terracotta")
                base_tpl.set(x, Y0 + 3, sz, "minecraft:lantern[hanging=false]")

    # Back Pavilion Hall (for 5-player Iron/Gold Generator + Spawn, x in [bx+4..bx+12], z in [-8..8])
    # Solid back wall at x = bx + 12
    for z in range(-9, 10):
        for y in range(Y0 + 1, Y0 + 6):
            blk = "minecraft:polished_calcite_bricks" if y <= Y0 + 2 else "minecraft:polished_calcite"
            if abs(z) in (0, 4, 8):
                blk = "minecraft:red_terracotta"
            base_tpl.set(bx + 12, y, z, blk)

    # Pavilion roof over back hall (x in [bx+4..bx+13], z in [-9..9], headroom 5 blocks!)
    for sz in (-8, -4, 4, 8):
        for y in range(Y0 + 1, Y0 + 6):
            base_tpl.set(bx + 5, y, sz, "minecraft:red_terracotta")
    # Sloped Chinese gable roof (Y0+6 .. Y0+10)
    for dy, z_pad in enumerate([10, 9, 8, 7, 6]):
        ry = Y0 + 6 + dy
        x_lo = bx + 3 + dy
        x_hi = bx + 13 - dy
        if x_lo > x_hi:
            break
        for z in range(-z_pad, z_pad + 1):
            for x in range(x_lo, x_hi + 1):
                if x == x_lo or x == x_hi or abs(z) == z_pad:
                    blk = "minecraft:deepslate_tile_slab[type=bottom]" if dy == 0 else "minecraft:deepslate_tiles"
                else:
                    blk = "minecraft:poplar_planks"
                base_tpl.set(x, ry, z, blk)
    # Ridge beam in team concrete
    for z in range(-6, 7):
        base_tpl.set(bx + 8, Y0 + 11, z, "minecraft:red_concrete_slab[type=bottom]")

    # Wide 5-player Resource Forge Pad at (bx+9, Y0, 0) — flat, flush, zero tripping!
    base_tpl.fill(bx + 8, Y0, -1, bx + 10, Y0, 1, "minecraft:iron_block")
    base_tpl.set(bx + 9, Y0, 0, "minecraft:gold_block")
    # Hanging lanterns inside back hall
    base_tpl.set(bx + 8, Y0 + 5, -2, "minecraft:lantern[hanging=true]")
    base_tpl.set(bx + 8, Y0 + 5, 2, "minecraft:lantern[hanging=true]")

    # Bed Deck (flat 7x7 platform centered at (bx-5, Y0, 0), NO bed placed!)
    base_tpl.fill(bx - 8, Y0, -3, bx - 2, Y0, 3, "minecraft:polished_calcite")
    for z in range(-3, 4):
        base_tpl.set(bx - 8, Y0, z, "minecraft:red_concrete")
        base_tpl.set(bx - 2, Y0, z, "minecraft:red_concrete")
    for x in range(bx - 8, bx - 1):
        base_tpl.set(x, Y0, -3, "minecraft:red_concrete")
        base_tpl.set(x, Y0, 3, "minecraft:red_concrete")
    # Mark exact bed_foot / bed_head pad flush on floor
    base_tpl.set(bx - 6, Y0, 0, "minecraft:smooth_quartz")
    base_tpl.set(bx - 5, Y0, 0, "minecraft:smooth_quartz")

    # Shop NPC Pads:
    # item_shop at (bx+1, Y0+1, -7), upgrade_shop at (bx+1, Y0+1, +7)
    # Guarantee 5x5x3 open air around both shops!
    for sz in (-7, 7):
        base_tpl.fill(bx - 1, Y0, sz - 2, bx + 3, Y0, sz + 2, "minecraft:polished_calcite_bricks")
        base_tpl.set(bx + 1, Y0, sz, "minecraft:red_terracotta")
        base_tpl.clear_box(bx - 1, Y0 + 1, sz - 2, bx + 3, Y0 + 4, sz + 2)

    # Team definitions & 90° stamping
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

        # Compute exact rotated team coordinates
        sx, sz = rotate_xz_cw(bx + 7, 0, steps)
        bfx, bfz = rotate_xz_cw(bx - 6, 0, steps)
        bhx, bhz = rotate_xz_cw(bx - 5, 0, steps)
        igx, igz = rotate_xz_cw(bx + 9, 0, steps)
        ggx, ggz = rotate_xz_cw(bx + 10, 0, steps)
        isx, isz = rotate_xz_cw(bx + 1, -7, steps)
        usx, usz = rotate_xz_cw(bx + 1, 7, steps)
        icx, icz = rotate_xz_cw(bx, 0, steps)

        # Bed facing points from foot -> head (+X in canonical red -> east)
        bed_facing = "east"
        for _ in range(steps):
            bed_facing = FACING_CW[bed_facing]

        teams_json[team_name] = {
            "spawn": {"pos": [sx, Y0 + 1, sz], "yaw": rotate_yaw_cw(90.0, steps)},
            "bed_foot": {"pos": [bfx, Y0 + 1, bfz], "facing": bed_facing},
            "bed_head": {"pos": [bhx, Y0 + 1, bhz], "facing": bed_facing},
            "iron_gen": [igx, Y0 + 1, igz],
            "gold_gen": [ggx, Y0 + 1, ggz],
            "item_shop": {"pos": [isx, Y0 + 1, isz], "yaw": rotate_yaw_cw(0.0, steps)},
            "upgrade_shop": {"pos": [usx, Y0 + 1, usz], "yaw": rotate_yaw_cw(180.0, steps)},
            "island_center": [icx, Y0 + 1, icz],
        }

    config = {
        "map_id": "autumn_garden_4x5",
        "display_name": "秋韵园林 · Autumn Chinese Garden",
        "mc_version": "26.4.1",
        "data_version": DATA_VERSION,
        "license": "MIT",
        "original_design": True,
        "mode": "4_teams_max_5",
        "team_count": 4,
        "max_players_per_team": 5,
        "center": [0, Y0, 0],
        "void_y": 40,
        "waiting_box": {"pos": [0, 114, 0], "note": "Left empty for horizon_bedwars auto-generated glass lobby"},
        "spectator_pos": {"pos": [0, 92, 0], "yaw": 0.0, "pitch": 35.0},
        "build_bounds": {"min": [-100, 50, -100], "max": [100, 100, 100]},
        "island_heal_radius": 18,
        "teams": teams_json,
        "emerald_gens": emerald_gens,
        "diamond_islands": diamond_islands,
    }
    return canvas, config


# ---------------------------------------------------------------------------
# MAP 2: Medieval Twin Castle Corridor (2 teams x max 4 players, 64x256)
# ---------------------------------------------------------------------------

def build_twin_castle_2x4() -> Tuple[BlockCanvas, dict]:
    canvas = BlockCanvas()
    Y0 = 64

    # 1. CENTRAL CASTLE KEEP (center (0, 64, 0), 23(X) x 29(Z): X in [-11..11], Z in [-14..14])
    add_floating_island_underside(
        canvas,
        0,
        0,
        12.0,
        15.0,
        Y0,
        12,
        rim_block="minecraft:stone_bricks",
        body_blocks=("minecraft:stone", "minecraft:cobblestone", "minecraft:deepslate_bricks"),
    )

    # Lower courtyard floor (Y0)
    for z in range(-14, 15):
        for x in range(-11, 12):
            if abs(x) == 11 and abs(z) == 14:
                continue
            if abs(x) <= 2:
                blk = "minecraft:polished_calcite_bricks" if (x + z) % 2 == 0 else "minecraft:stone_bricks"
            elif (x + z) % 5 == 0:
                blk = "minecraft:cracked_stone_bricks"
            elif (x * 3 + z * 7) % 11 == 0:
                blk = "minecraft:mossy_stone_bricks"
            else:
                blk = "minecraft:stone_bricks"
            canvas.set(x, Y0, z, blk)

    # Four corner Keep Turrets (at (±9, ±12)) + Upper Battlement Walkways (Y0+6)
    for sx in (-1, 1):
        for sz in (-1, 1):
            tx, tz = sx * 9, sz * 12
            canvas.fill(tx - 2, Y0 + 1, tz - 2, tx + 2, Y0 + 10, tz + 2, "minecraft:stone_bricks")
            # Hollow interior not needed, keep clean solid turret with crenellated crown
            for dx in range(-2, 3):
                for dz in range(-2, 3):
                    if abs(dx) == 2 or abs(dz) == 2:
                        if (dx + dz) % 2 == 0:
                            canvas.set(tx + dx, Y0 + 11, tz + dz, "minecraft:polished_calcite_bricks")
                        else:
                            canvas.set(tx + dx, Y0 + 11, tz + dz, "minecraft:stone_brick_slab[type=bottom]")
                    else:
                        canvas.set(tx + dx, Y0 + 11, tz + dz, "minecraft:deepslate_tiles")
            canvas.set(tx, Y0 + 12, tz, "minecraft:lantern[hanging=false]")

    # Upper East/West Castle Battlement Walkways (Y0+6, x in [-10..-8] and [8..10], z in [-9..9])
    for sx in (-1, 1):
        x_lo, x_hi = (8, 10) if sx > 0 else (-10, -8)
        canvas.fill(x_lo, Y0 + 6, -9, x_hi, Y0 + 6, 9, "minecraft:stone_bricks")
        # Outer crenellation wall
        ox = 10 if sx > 0 else -10
        for z in range(-9, 10):
            canvas.set(ox, Y0 + 7, z, "minecraft:stone_brick_wall")
            if z % 2 == 0:
                canvas.set(ox, Y0 + 8, z, "minecraft:stone_brick_slab[type=bottom]")
        # Arch supports underneath walkway (leaving wide open arches!)
        for z in (-5, 0, 5):
            canvas.fill(x_lo, Y0 + 1, z, x_hi, Y0 + 5, z, "minecraft:deepslate_bricks")

    # Central elevated stone bridge connecting E & W battlements across Z=0 (headroom 5 blocks!)
    canvas.fill(-7, Y0 + 6, -2, 7, Y0 + 6, 2, "minecraft:polished_calcite_bricks")
    for x in range(-6, 7):
        canvas.set(x, Y0 + 7, -2, "minecraft:stone_brick_wall")
        canvas.set(x, Y0 + 7, 2, "minecraft:stone_brick_wall")
    canvas.set(0, Y0 + 5, 0, "minecraft:lantern[hanging=true]")

    # 2 wide staircases from Y0 courtyard up to Y0+6 battlements (3 wide, smooth 1-block steps)
    for steps in (0, 2):
        st = BlockCanvas()
        for i in range(6):
            sy = Y0 + 1 + i
            sz = -8 + i
            st.fill(6, sy, sz, 7, sy, sz, "minecraft:stone_brick_stairs[facing=south,half=bottom]")
            st.fill(6, sy - 1, sz, 7, sy - 1, sz, "minecraft:stone_bricks")
        st.fill(6, Y0 + 6, -2, 7, Y0 + 6, -1, "minecraft:stone_bricks")
        canvas.stamp_rotated(st, steps)

    # 2 Emerald Generators on Mid Keep at (0, Y0+1, -8) and (0, Y0+1, +8)
    emerald_gens = []
    for ez in (-8, 8):
        canvas.fill(-1, Y0, ez - 1, 1, Y0, ez + 1, "minecraft:polished_calcite_bricks")
        canvas.set(0, Y0, ez, "minecraft:emerald_block")
        emerald_gens.append([0, Y0 + 1, ez])

    # 2. MID-CORRIDOR BROKEN BRIDGE PIERS at (0, 64, ±40), 9x9 each
    pier_tpl = BlockCanvas()
    pz0 = -40
    add_floating_island_underside(
        pier_tpl,
        0,
        pz0,
        4.6,
        4.6,
        Y0,
        7,
        rim_block="minecraft:stone_bricks",
        body_blocks=("minecraft:stone", "minecraft:cobblestone", "minecraft:deepslate_bricks"),
    )
    pier_tpl.fill(-4, Y0, pz0 - 4, 4, Y0, pz0 + 4, "minecraft:stone_bricks")
    pier_tpl.fill(-2, Y0, pz0 - 4, 2, Y0, pz0 + 4, "minecraft:polished_calcite_bricks")
    # Flanking broken arch pillars on E/W edges (wide 5-block clear central path!)
    for sx in (-4, 4):
        for y in range(Y0 + 1, Y0 + 5):
            pier_tpl.set(sx, y, pz0 - 2, "minecraft:stone_bricks")
            pier_tpl.set(sx, y, pz0 + 2, "minecraft:stone_bricks")
        pier_tpl.set(sx, Y0 + 5, pz0 - 2, "minecraft:lantern[hanging=false]")
        pier_tpl.set(sx, Y0 + 5, pz0 + 2, "minecraft:lantern[hanging=false]")
        pier_tpl.set(sx, Y0 + 1, pz0, "minecraft:stone_brick_wall")
    for steps in (0, 2):
        canvas.stamp_rotated(pier_tpl, steps)

    # 3. 2 STAGGERED FLANK DIAMOND WATCHTOWERS at (-20, 64, -38) & (+20, 64, +38), 11x11 each
    dia_tpl = BlockCanvas()
    dx0, dz0 = -20, -38
    add_floating_island_underside(
        dia_tpl,
        dx0,
        dz0,
        5.6,
        5.6,
        Y0,
        8,
        rim_block="minecraft:stone_bricks",
        body_blocks=("minecraft:stone", "minecraft:deepslate_bricks", "minecraft:cobblestone"),
    )
    for dz in range(-5, 6):
        for dx in range(-5, 6):
            if abs(dx) == 5 and abs(dz) == 5:
                continue
            blk = "minecraft:polished_calcite_bricks" if (dx + dz) % 2 == 0 else "minecraft:stone_bricks"
            dia_tpl.set(dx0 + dx, Y0, dz0 + dz, blk)
    dia_tpl.set(dx0, Y0, dz0, "minecraft:diamond_block")
    # Corner watchtower pillars
    for sx in (-4, 4):
        for sz in (-4, 4):
            for y in range(Y0 + 1, Y0 + 5):
                dia_tpl.set(dx0 + sx, y, dz0 + sz, "minecraft:deepslate_bricks")
            dia_tpl.set(dx0 + sx, Y0 + 5, dz0 + sz, "minecraft:lantern[hanging=false]")
    diamond_islands = []
    for steps in (0, 2):
        canvas.stamp_rotated(dia_tpl, steps)
        rx, rz = rotate_xz_cw(dx0, dz0, steps)
        diamond_islands.append([rx, Y0 + 1, rz])

    # 4. 2 MEDIEVAL CASTLE TEAM BASES at (0, 64, -76) [RED] and (0, 64, +76) [BLUE]
    # Canonical RED base at Z = -76, facing South (+Z, yaw=0) toward Mid!
    # Dimensions: 23(X) x 21(Z) -> X in [-11..11], Z in [-86..-66]
    base_tpl = BlockCanvas()
    bz = -76
    add_floating_island_underside(
        base_tpl,
        0,
        bz,
        12.0,
        11.0,
        Y0,
        11,
        rim_block="minecraft:stone_bricks",
        body_blocks=("minecraft:stone", "minecraft:cobblestone", "minecraft:deepslate_bricks"),
    )
    # Flat castle courtyard deck
    for z in range(bz - 10, bz + 11):
        for x in range(-11, 12):
            if abs(x) == 11 and abs(z - bz) == 10:
                continue
            if abs(x) <= 2 or abs(z - bz) <= 1:
                blk = "minecraft:polished_calcite_bricks" if (x + z) % 2 == 0 else "minecraft:stone_bricks"
            else:
                blk = "minecraft:stone_bricks" if (x + z) % 3 != 0 else "minecraft:andesite"
            base_tpl.set(x, Y0, z, blk)

    # Team-color concrete front gate lip & flank trims (NO WOOL!)
    for x in range(-3, 4):
        base_tpl.set(x, Y0, bz + 10, "minecraft:red_concrete")
    for z in range(bz - 2, bz + 3):
        base_tpl.set(-11, Y0, z, "minecraft:red_concrete")
        base_tpl.set(11, Y0, z, "minecraft:red_concrete")

    # Front Castle Gatehouse Wall (z = bz + 9, wide open gate x in [-3..3], 7 wide x 5 high!)
    for x in range(-10, 11):
        if -3 <= x <= 3:
            continue
        for y in range(Y0 + 1, Y0 + 6):
            base_tpl.set(x, y, bz + 9, "minecraft:stone_bricks")
        if x % 2 == 0:
            base_tpl.set(x, Y0 + 6, bz + 9, "minecraft:red_concrete_slab[type=bottom]")
        else:
            base_tpl.set(x, Y0 + 6, bz + 9, "minecraft:stone_brick_wall")

    # Twin Front Castle Towers flanking gatehouse at (±8, bz + 9)
    for sx in (-1, 1):
        tx = sx * 8
        base_tpl.fill(tx - 2, Y0 + 1, bz + 7, tx + 2, Y0 + 11, bz + 10, "minecraft:stone_bricks")
        # Team concrete banner stripes on tower front face
        for y in range(Y0 + 5, Y0 + 10):
            base_tpl.set(tx, y, bz + 10, "minecraft:red_concrete")
        # Pointed deepslate spire roof
        for dy, r in enumerate([2, 2, 1, 1, 0]):
            ry = Y0 + 12 + dy
            base_tpl.fill(tx - r, ry, bz + 8 - min(r, 1), tx + r, ry, bz + 9 + min(r, 1), "minecraft:deepslate_tiles")
        base_tpl.set(tx, Y0 + 17, bz + 9, "minecraft:red_concrete")

    # Gatehouse arch lintel over x in [-3..3] at Y0+6..Y0+8 (clearance 5 blocks high!)
    base_tpl.fill(-4, Y0 + 6, bz + 9, 4, Y0 + 7, bz + 9, "minecraft:deepslate_bricks")
    base_tpl.fill(-4, Y0 + 8, bz + 9, 4, Y0 + 8, bz + 9, "minecraft:red_concrete_slab[type=bottom]")
    base_tpl.set(0, Y0 + 5, bz + 9, "minecraft:lantern[hanging=true]")

    # Side Curtain Walls (x = ±10) with wide side gates (z in [bz-2..bz+2], 5 wide x 4 high!)
    for sx in (-10, 10):
        for z in range(bz - 9, bz + 7):
            if bz - 2 <= z <= bz + 2:
                continue
            for y in range(Y0 + 1, Y0 + 5):
                base_tpl.set(sx, y, z, "minecraft:stone_bricks")
            if z % 2 == 0:
                base_tpl.set(sx, Y0 + 5, z, "minecraft:stone_brick_slab[type=bottom]")

    # Back Keep Hall (z in [bz-10..bz-5], x in [-9..9]) housing Forge + Spawn
    for x in range(-9, 10):
        for y in range(Y0 + 1, Y0 + 7):
            blk = "minecraft:deepslate_bricks" if abs(x) in (0, 4, 8) else "minecraft:stone_bricks"
            base_tpl.set(x, y, bz - 10, blk)
    # Vaulted ceiling over back hall (Y0+6..Y0+9, headroom 5 blocks!)
    base_tpl.fill(-9, Y0 + 6, bz - 10, 9, Y0 + 6, bz - 5, "minecraft:dark_oak_planks")
    base_tpl.fill(-9, Y0 + 7, bz - 10, 9, Y0 + 7, bz - 5, "minecraft:deepslate_tile_slab[type=bottom]")
    for x in range(-8, 9, 2):
        base_tpl.set(x, Y0 + 7, bz - 5, "minecraft:red_concrete_slab[type=bottom]")

    # Resource Forge Pad (iron_gen at (0, Y0+1, bz-8), gold_gen at (0, Y0+1, bz-9))
    base_tpl.fill(-1, Y0, bz - 9, 1, Y0, bz - 7, "minecraft:iron_block")
    base_tpl.set(0, Y0, bz - 8, "minecraft:gold_block")
    base_tpl.set(-2, Y0 + 5, bz - 7, "minecraft:lantern[hanging=true]")
    base_tpl.set(2, Y0 + 5, bz - 7, "minecraft:lantern[hanging=true]")

    # Bed Deck (flat 7x7 platform centered at (0, Y0, bz+4), NO bed placed!)
    base_tpl.fill(-3, Y0, bz + 1, 3, Y0, bz + 7, "minecraft:polished_calcite")
    for x in range(-3, 4):
        base_tpl.set(x, Y0, bz + 1, "minecraft:red_concrete")
        base_tpl.set(x, Y0, bz + 7, "minecraft:red_concrete")
    for z in range(bz + 1, bz + 8):
        base_tpl.set(-3, Y0, z, "minecraft:red_concrete")
        base_tpl.set(3, Y0, z, "minecraft:red_concrete")
    base_tpl.set(0, Y0, bz + 4, "minecraft:smooth_quartz")
    base_tpl.set(0, Y0, bz + 3, "minecraft:smooth_quartz")

    # Shop NPC Pads: item_shop at (-6, Y0+1, bz-1), upgrade_shop at (+6, Y0+1, bz-1)
    # Guarantee 5x5x3 open air around both shops!
    for sx in (-6, 6):
        base_tpl.fill(sx - 2, Y0, bz - 3, sx + 2, Y0, bz + 1, "minecraft:polished_calcite_bricks")
        base_tpl.set(sx, Y0, bz - 1, "minecraft:red_terracotta")
        base_tpl.clear_box(sx - 2, Y0 + 1, bz - 3, sx + 2, Y0 + 4, bz + 1)

    teams_spec = [
        ("red", 0, "red"),
        ("blue", 2, "blue"),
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

        sx, sz = rotate_xz_cw(0, bz - 6, steps)
        bfx, bfz = rotate_xz_cw(0, bz + 4, steps)
        bhx, bhz = rotate_xz_cw(0, bz + 3, steps)
        igx, igz = rotate_xz_cw(0, bz - 8, steps)
        ggx, ggz = rotate_xz_cw(0, bz - 9, steps)
        isx, isz = rotate_xz_cw(-6, bz - 1, steps)
        usx, usz = rotate_xz_cw(6, bz - 1, steps)
        icx, icz = rotate_xz_cw(0, bz, steps)

        bed_facing = "north"  # foot(bz+4) -> head(bz+3) is -Z = north
        for _ in range(steps):
            bed_facing = FACING_CW[bed_facing]

        teams_json[team_name] = {
            "spawn": {"pos": [sx, Y0 + 1, sz], "yaw": rotate_yaw_cw(0.0, steps)},
            "bed_foot": {"pos": [bfx, Y0 + 1, bfz], "facing": bed_facing},
            "bed_head": {"pos": [bhx, Y0 + 1, bhz], "facing": bed_facing},
            "iron_gen": [igx, Y0 + 1, igz],
            "gold_gen": [ggx, Y0 + 1, ggz],
            "item_shop": {"pos": [isx, Y0 + 1, isz], "yaw": rotate_yaw_cw(-90.0, steps)},
            "upgrade_shop": {"pos": [usx, Y0 + 1, usz], "yaw": rotate_yaw_cw(90.0, steps)},
            "island_center": [icx, Y0 + 1, icz],
        }

    config = {
        "map_id": "twin_castle_2x4",
        "display_name": "双堡走廊 · Medieval Twin Castle",
        "mc_version": "26.4.1",
        "data_version": DATA_VERSION,
        "license": "MIT",
        "original_design": True,
        "mode": "2_teams_max_4",
        "team_count": 2,
        "max_players_per_team": 4,
        "center": [0, Y0, 0],
        "void_y": 40,
        "waiting_box": {"pos": [0, 114, 0], "note": "Left empty for horizon_bedwars auto-generated glass lobby"},
        "spectator_pos": {"pos": [0, 92, 0], "yaw": 0.0, "pitch": 35.0},
        "build_bounds": {"min": [-32, 50, -128], "max": [31, 100, 127]},
        "island_heal_radius": 16,
        "teams": teams_json,
        "emerald_gens": emerald_gens,
        "diamond_islands": diamond_islands,
    }
    return canvas, config


# ---------------------------------------------------------------------------
# Strict Validation & Visual Preview
# ---------------------------------------------------------------------------

def validate_map(name: str, canvas: BlockCanvas, cfg: dict) -> dict:
    bmin = cfg["build_bounds"]["min"]
    bmax = cfg["build_bounds"]["max"]

    forbidden_substrings = ("wool", "_bed", "sign", "head", "skull")
    used_blocks = set()
    min_xyz = [10**9, 10**9, 10**9]
    max_xyz = [-10**9, -10**9, -10**9]

    for (x, y, z), blk in canvas.blocks.items():
        bname, _ = parse_block(blk)
        used_blocks.add(bname)
        for bad in forbidden_substrings:
            assert bad not in bname, f"[{name}] Forbidden block found: {blk} at {(x, y, z)}"
        assert bmin[0] <= x <= bmax[0], f"[{name}] X out of bounds: {x} not in [{bmin[0]}, {bmax[0]}]"
        assert bmin[1] <= y <= bmax[1], f"[{name}] Y out of bounds: {y} not in [{bmin[1]}, {bmax[1]}]"
        assert bmin[2] <= z <= bmax[2], f"[{name}] Z out of bounds: {z} not in [{bmin[2]}, {bmax[2]}]"
        min_xyz[0] = min(min_xyz[0], x)
        min_xyz[1] = min(min_xyz[1], y)
        min_xyz[2] = min(min_xyz[2], z)
        max_xyz[0] = max(max_xyz[0], x)
        max_xyz[1] = max(max_xyz[1], y)
        max_xyz[2] = max(max_xyz[2], z)

    # Check waiting_box (0, 114, 0) +/- 10 is empty
    wx, wy, wz = cfg["waiting_box"]["pos"]
    for y in range(wy - 6, wy + 10):
        for z in range(wz - 10, wz + 11):
            for x in range(wx - 10, wx + 11):
                assert canvas.get(x, y, z) == "minecraft:air", f"[{name}] Waiting box occupied at {(x, y, z)}"

    # Check every team's spawn, bed, gens, and shop 5x5x3 clearance
    for tname, t in cfg["teams"].items():
        for key in ("spawn", "bed_foot", "bed_head"):
            x, y, z = t[key]["pos"]
            assert canvas.get(x, y - 1, z) != "minecraft:air", f"[{name}.{tname}.{key}] missing floor"
            assert canvas.get(x, y, z) == "minecraft:air", f"[{name}.{tname}.{key}] blocked at foot"
            assert canvas.get(x, y + 1, z) == "minecraft:air", f"[{name}.{tname}.{key}] blocked at head"
        for key in ("iron_gen", "gold_gen"):
            x, y, z = t[key]
            assert canvas.get(x, y - 1, z) != "minecraft:air", f"[{name}.{tname}.{key}] missing floor"
            assert canvas.get(x, y, z) == "minecraft:air", f"[{name}.{tname}.{key}] blocked"
        for key in ("item_shop", "upgrade_shop"):
            x, y, z = t[key]["pos"]
            assert canvas.get(x, y - 1, z) != "minecraft:air", f"[{name}.{tname}.{key}] missing floor"
            for dy in range(0, 3):
                for dz in range(-2, 3):
                    for dx in range(-2, 3):
                        assert canvas.get(x + dx, y + dy, z + dz) == "minecraft:air", (
                            f"[{name}.{tname}.{key}] clearance violation at {(x+dx, y+dy, z+dz)}: "
                            f"{canvas.get(x+dx, y+dy, z+dz)}"
                        )

    # Check emerald & diamond gens
    for key in ("emerald_gens", "diamond_islands"):
        for x, y, z in cfg[key]:
            assert canvas.get(x, y - 1, z) != "minecraft:air", f"[{name}.{key}] missing floor at {(x,y,z)}"
            assert canvas.get(x, y, z) == "minecraft:air", f"[{name}.{key}] blocked at {(x,y,z)}"

    return {
        "block_count": len(canvas.blocks),
        "unique_block_types": len(used_blocks),
        "actual_min": min_xyz,
        "actual_max": max_xyz,
    }


def render_topdown_preview(canvas: BlockCanvas, cfg: dict, out_png: Path) -> None:
    try:
        from PIL import Image
    except ImportError:
        return
    bmin = cfg["build_bounds"]["min"]
    bmax = cfg["build_bounds"]["max"]
    w = bmax[0] - bmin[0] + 1
    h = bmax[2] - bmin[2] + 1

    # Highest non-air block per (x, z)
    top: Dict[Tuple[int, int], Tuple[int, str]] = {}
    for (x, y, z), blk in canvas.blocks.items():
        prev = top.get((x, z))
        if prev is None or y > prev[0]:
            top[(x, z)] = (y, blk)

    def color_for(blk: str, y: int) -> Tuple[int, int, int]:
        if "red_concrete" in blk or "red_terracotta" in blk:
            return (210, 62, 58)
        if "blue_concrete" in blk or "blue_terracotta" in blk:
            return (58, 118, 212)
        if "green_concrete" in blk or "green_terracotta" in blk:
            return (54, 158, 88)
        if "yellow_concrete" in blk or "yellow_terracotta" in blk:
            return (230, 186, 52)
        if "orange_poplar_leaves" in blk:
            return (232, 128, 42)
        if "yellow_poplar_leaves" in blk:
            return (238, 198, 64)
        if "red_poplar_leaves" in blk:
            return (196, 68, 52)
        if "water" in blk:
            return (64, 146, 214)
        if "grass" in blk or "moss" in blk:
            return (104, 158, 76)
        if "quartz" in blk:
            return (242, 238, 230)
        if "calcite" in blk:
            return (226, 224, 218)
        if "packed_ice" in blk:
            return (132, 184, 236)
        if "deepslate" in blk:
            return (78, 82, 92)
        if "poplar" in blk or "dark_oak" in blk:
            return (176, 124, 72)
        if "emerald" in blk:
            return (36, 206, 112)
        if "diamond" in blk:
            return (72, 224, 232)
        if "gold" in blk:
            return (246, 212, 68)
        if "iron" in blk:
            return (214, 218, 222)
        if "lantern" in blk:
            return (255, 226, 120)
        shade = max(-25, min(25, (y - 64) * 2))
        return (148 + shade, 150 + shade, 154 + shade)

    img = Image.new("RGB", (w, h), (18, 22, 30))
    px = img.load()
    for (x, z), (y, blk) in top.items():
        px[x - bmin[0], z - bmin[2]] = color_for(blk, y)
    # Upscale cleanly for inspection
    scale = 4 if max(w, h) <= 260 else 2
    img = img.resize((w * scale, h * scale), Image.NEAREST)
    img.save(out_png)


def main() -> None:
    base_dir = Path("/working_dir/c_4cebd60a80b568a3/artifacts/file_generation/ttl=63d")
    inter_dir = base_dir / "intermediate" / "horizon_bedwars_maps_26_4_1"
    out_dir = base_dir / "output"
    if inter_dir.exists():
        shutil.rmtree(inter_dir)
    inter_dir.mkdir(parents=True, exist_ok=True)
    out_dir.mkdir(parents=True, exist_ok=True)

    maps = [
        ("autumn_garden_4x5", build_autumn_garden_4x5),
        ("twin_castle_2x4", build_twin_castle_2x4),
    ]

    summary = {}
    for map_id, builder in maps:
        canvas, cfg = builder()
        stats = validate_map(map_id, canvas, cfg)
        mdir = inter_dir / map_id
        mdir.mkdir(parents=True, exist_ok=True)

        rle_lines = canvas.write_rle(mdir / "map.rle")
        with (mdir / "config.json").open("w", encoding="utf-8", newline="\n") as f:
            json.dump(cfg, f, ensure_ascii=False, indent=2)
            f.write("\n")

        write_anvil_world(mdir / "world", map_id, canvas, (0, 114, 0))
        render_topdown_preview(canvas, cfg, base_dir / "intermediate" / f"preview_{map_id}.png")

        stats["rle_lines"] = rle_lines
        summary[map_id] = stats
        print(f"[OK] {map_id}: {stats}")

    # Copy this generator script into the bundle
    gen_dst = inter_dir / "generator"
    gen_dst.mkdir(parents=True, exist_ok=True)
    shutil.copy2(Path(__file__), gen_dst / "build_horizon_bedwars_maps.py")

    # MIT LICENSE
    license_text = """MIT License

Copyright (c) 2026 Original BedWars Map Pack (autumn_garden_4x5 & twin_castle_2x4)

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.
"""
    (inter_dir / "LICENSE").write_text(license_text, encoding="utf-8", newline="\n")

    readme_text = f"""# Horizon BedWars Maps (Minecraft Java 26.4.1 / DataVersion 5141)

原创起床战争双图数据包，按 MIT 协议开源，专为 **Minecraft Java Edition 26.4.1** 与 `horizon_bedwars` (Rust) 原生模组设计。

## 包含地图

1. **`autumn_garden_4x5`**（中式秋韵园林 · 4 队 × 最大 5 人）
   - 严格 90° 四向对称：`red=+X (东)`、`blue=+Z (南)`、`green=-X (西)`、`yellow=-Z (北)`
   - 主岛：26.3 斑驳林橘黄/金黄/红叶杨树 + 中式双层八角歇山亭 + 4 绿宝石花坛 + 浅水荷塘
   - 前哨浮礁：石英园林小亭（基地→前哨 ~19 格，前哨→中岛 ~19 格，总距 46 格）
   - 队伍基地：中式庭院（27×27，三向 7 格宽月洞门、5 人宽体资源台、左右开阔游廊商店）
   - 方块数：{summary['autumn_garden_4x5']['block_count']}，RLE 行数：{summary['autumn_garden_4x5']['rle_lines']}

2. **`twin_castle_2x4`**（中世纪双堡走廊 · 2 队 × 最大 4 人）
   - 64×256 狭长走廊布局，严格 180° 中心对称：`red=-Z (北)`、`blue=+Z (南)`
   - 中岛：双层石砖古堡要塞 + 2 绿宝石点 + 东西高架城墙马道
   - 中路跳板：残破石桥城门墩（单段搭桥 ~21 格）
   - 侧翼钻石岛：180° 错位双翼哨塔（距己方基地 ~22 格）
   - 方块数：{summary['twin_castle_2x4']['block_count']}，RLE 行数：{summary['twin_castle_2x4']['rle_lines']}

## 目录结构

- `<map_id>/map.rle`：3D 盒状 RLE 文本（每行 `x0 y0 z0 x1 y1 z1 minecraft:block_id[block_states]`）
- `<map_id>/config.json`：完整队伍出生点、床位、资源点、商店 NPC、绿宝石/钻石岛、边界与虚空配置
- `<map_id>/world/`：标准 Java 26.4.1 虚空世界存档（`level.dat` + `region/r.*.mca`）
- `generator/build_horizon_bedwars_maps.py`：完整可复现 Python 生成与校验脚本

## 合规与 AI 寻路保证

- 0 个 `*_wool` 羊毛方块（全部使用混凝土/陶瓦/磨制方解石/石英/石砖/杨木）
- 0 个预摆床与村民实体（已留出平坦底座与 5×5×3 商店净空）
- 0 个旧版数字 ID、告示牌或头颅占位符；全树叶带 `persistent=true` 防凋谢
- `(0, 114, 0)` 等待大厅区域完全留空，`void_y = 40`，建筑 Y 严格在 `50..100` 内
"""
    (inter_dir / "README.md").write_text(readme_text, encoding="utf-8", newline="\n")

    zip_path = out_dir / "horizon_bedwars_maps_26_4_1.zip"
    with zipfile.ZipFile(zip_path, "w", compression=zipfile.ZIP_DEFLATED, compresslevel=9) as zf:
        for fp in sorted(inter_dir.rglob("*")):
            if fp.is_file():
                zf.write(fp, fp.relative_to(inter_dir))

    print(f"[ZIP] Wrote {zip_path} ({zip_path.stat().st_size:,} bytes)")


if __name__ == "__main__":
    main()
