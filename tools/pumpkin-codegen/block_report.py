"""Build Pumpkin-schema ``blocks.json`` and ``properties.json`` for Minecraft 1.21.1.

Mojang's block report supplies state IDs, defaults and property value sets. The runtime
values (shapes, flags, hardness, sounds ...) come from ``ExtractBlocks1211.java``, which reads
the pinned 1.21.1 server through Mojang's official mappings. This module joins and validates
the two. It never invents a value: a mismatch between the sources is an error, and data that
cannot be extracted is listed under ``unsupported`` in the output instead of being defaulted.
"""

from __future__ import annotations

from collections.abc import Mapping, Sequence
import hashlib
import json
from pathlib import Path
import subprocess
import tempfile
from typing import Any
import urllib.request
import zlib

EXPECTED_BLOCK_COUNT = 1060
EXPECTED_STATE_COUNT = 26684

# Official 1.21.1 server mappings (version manifest downloads.server_mappings).
MAPPINGS_URL = "https://piston-data.mojang.com/v1/objects/03f8985492bda0afc0898465341eb0acef35f570/server.txt"
MAPPINGS_SHA1 = "03f8985492bda0afc0898465341eb0acef35f570"
MAPPINGS_SHA256 = "9d0b04bead421c8229aff14b534432bbc927bea642e7c8593d1276b8df8ba53f"
MAPPINGS_SIZE = 7456063

RANDOM_TICKS = 1 << 9

# Fields of Pumpkin's schema that this pipeline cannot supply for 1.21.1. They are named in the
# output so consumers can tell "unsupported" from "zero".
UNSUPPORTED_FIELDS = {
    "bounce_restitution": "Not extracted: vanilla 1.21.1 hard-codes bounce in SlimeBlock/BedBlock; consumers read 0.0.",
    "fall_distance_reduction": "Not extracted: vanilla 1.21.1 hard-codes fall damage scaling in per-block fallOn overrides; consumers read 0.0.",
    "support_shapes": "Not extracted; the generator does not consume it.",
    "occlusion_shapes": "Not extracted; the generator does not consume it.",
    "interaction_shapes": "Not extracted; the generator does not consume it.",
    "face_occlusion_flags": "Not extracted; the generator does not consume it.",
    "translation_key": "Not emitted; the generator does not consume it.",
    "block_set_type": "Not extracted; the generator does not consume it.",
    "wood_type": "Not extracted; the generator does not consume it.",
}


def acquire_mappings(cache: Path) -> Path:
    """Return the verified Mojang server mappings, downloading them once into ``cache``."""

    cache.mkdir(parents=True, exist_ok=True)
    target = cache / f"server_mappings-{MAPPINGS_SHA1}.txt"
    if target.is_file() and _digest_ok(target.read_bytes()):
        return target
    with urllib.request.urlopen(MAPPINGS_URL, timeout=60) as source:
        data = source.read(MAPPINGS_SIZE + 1)
    if not _digest_ok(data):
        raise ValueError("Downloaded Mojang 1.21.1 server mappings failed verification")
    with tempfile.NamedTemporaryFile(dir=cache, delete=False) as stream:
        stream.write(data)
    Path(stream.name).replace(target)
    return target


def _digest_ok(data: bytes) -> bool:
    return (
        len(data) == MAPPINGS_SIZE
        and hashlib.sha1(data).hexdigest() == MAPPINGS_SHA1
        and hashlib.sha256(data).hexdigest() == MAPPINGS_SHA256
    )


def _hash_key(enum_name: str) -> int:
    """Stable signed 32-bit identity for a property; unique per BlockStateProperties name."""

    value = zlib.crc32(enum_name.encode("utf-8"))
    return value - (1 << 32) if value >= 1 << 31 else value


def _property_entry(prop: Mapping[str, Any]) -> dict[str, Any]:
    entry: dict[str, Any] = {
        "hash_key": _hash_key(prop["enum_name"]),
        "enum_name": prop["enum_name"],
        "serialized_name": prop["name"],
        "type": prop["type"],
    }
    kind = prop["type"]
    if kind == "int":
        entry["min"], entry["max"] = prop["min"], prop["max"]
        if prop["values"] != [str(v) for v in range(prop["min"], prop["max"] + 1)]:
            raise ValueError(f"Integer property {prop['enum_name']} is not a dense range")
    elif kind == "enum":
        entry["values"] = list(prop["values"])
    elif kind == "boolean":
        if prop["values"] != ["true", "false"]:
            raise ValueError(f"Boolean property {prop['enum_name']} is not [true, false]")
    else:
        raise ValueError(f"Unsupported property type: {kind}")
    return entry


def _state_index(properties: Sequence[Mapping[str, Any]], assignment: Mapping[str, str]) -> int:
    """Index of a state in the generator's layout: first property most significant.

    Booleans index ``true`` as 0, integers by offset from ``min`` and enums by list position.
    """

    index = 0
    for prop in properties:
        value = assignment[prop["name"]]
        if prop["type"] == "boolean":
            digit, radix = (0 if value == "true" else 1), 2
        elif prop["type"] == "int":
            digit, radix = int(value) - prop["min"], prop["max"] - prop["min"] + 1
        else:
            digit, radix = prop["values"].index(value), len(prop["values"])
        index = index * radix + digit
    return index


def _intern(table: list[Any], lookup: dict[str, int], item: Any) -> int:
    key = json.dumps(item, sort_keys=True)
    if key not in lookup:
        lookup[key] = len(table)
        table.append(item)
    return lookup[key]


def adapt_block_reports(
    report: Mapping[str, Any],
    registries: Mapping[str, Any],
    runtime: Mapping[str, Any],
    *,
    expected_count: int | None = EXPECTED_BLOCK_COUNT,
    expected_states: int | None = EXPECTED_STATE_COUNT,
) -> tuple[dict[str, Any], list[dict[str, Any]]]:
    """Join the official report with the extracted values; returns ``(blocks, properties)``."""

    if expected_count is not None and len(report) != expected_count:
        raise ValueError(f"Expected {expected_count} blocks, got {len(report)}")
    state_count = sum(len(value["states"]) for value in report.values())
    if expected_states is not None and state_count != expected_states:
        raise ValueError(f"Expected {expected_states} states, got {state_count}")
    runtime_blocks = {f"minecraft:{block['name']}": block for block in runtime["blocks"]}
    if len(runtime_blocks) != len(runtime["blocks"]) or set(report) != set(runtime_blocks):
        raise ValueError("block report and runtime extraction names differ")
    registry_ids = {
        name: entry["protocol_id"] for name, entry in registries["minecraft:block"]["entries"].items()
    }

    shapes: list[Any] = []
    shape_lookup: dict[str, int] = {}
    sounds: list[Any] = []
    sound_lookup: dict[str, int] = {}
    properties: dict[str, dict[str, Any]] = {}
    blocks: list[dict[str, Any]] = []
    seen_states: set[int] = set()

    def shape_ids(boxes: Sequence[Sequence[float]]) -> list[int]:
        return [
            _intern(shapes, shape_lookup, {"min": list(box[:3]), "max": list(box[3:])})
            for box in boxes
        ]

    for name, source in report.items():
        block = runtime_blocks[name]
        if registry_ids.get(name) != block["id"]:
            raise ValueError(f"Block ID mismatch for {name}: {registry_ids.get(name)} != {block['id']}")

        # Properties: same names and value sets in both sources, in generator order.
        props = block["properties"]
        if {p["name"] for p in props} != set(source.get("properties", {})):
            raise ValueError(f"Property names differ for {name}")
        for prop in props:
            if sorted(prop["values"]) != sorted(map(str, source.get("properties", {})[prop["name"]])):
                raise ValueError(f"Property values differ for {name}.{prop['name']}")
            entry = _property_entry(prop)
            if properties.setdefault(entry["enum_name"], entry) != entry:
                raise ValueError(f"Property {entry['enum_name']} is defined inconsistently")

        # States: IDs, default and the generator's index layout must match the report exactly.
        report_ids = [state["id"] for state in source["states"]]
        first = min(report_ids)
        if sorted(report_ids) != list(range(first, first + len(report_ids))):
            raise ValueError(f"State IDs of {name} are not contiguous")
        if sorted(s["id"] for s in block["states"]) != sorted(report_ids):
            raise ValueError(f"Runtime and report state IDs differ for {name}")
        defaults = [state["id"] for state in source["states"] if state.get("default")]
        if defaults != [block["default_state_id"]]:
            raise ValueError(f"Default state differs for {name}")
        for state in source["states"]:
            if first + _state_index(props, state.get("properties", {})) != state["id"]:
                raise ValueError(f"State layout differs from the generator's for {name}#{state['id']}")
            if state["id"] in seen_states:
                raise ValueError(f"Duplicate state ID {state['id']}")
            seen_states.add(state["id"])

        by_id = {state["id"]: state for state in block["states"]}
        ordered = [by_id[state_id] for state_id in sorted(report_ids)]
        common = ~(1 << 14)
        for state in ordered:
            common &= state["state_flags"]
        # Random ticking is read from the per-state field by the generator, so keep it there.
        block_flags = common & ~RANDOM_TICKS & 0xFFFF
        states = []
        for state in ordered:
            value = {
                "id": state["id"],
                "state_flags": state["state_flags"] & ~block_flags,
                "side_flags": state["side_flags"],
                "luminance": state["luminance"],
                "opacity": state["opacity"],
                "collision_shapes": shape_ids(state["collision_shapes"]),
                "outline_shapes": shape_ids(state["outline_shapes"]),
                "visual_shapes": shape_ids(state["visual_shapes"]),
            }
            if "sound_type" in state:
                value["sound_type"] = _intern(sounds, sound_lookup, state["sound_type"])
            states.append(value)

        out: dict[str, Any] = {
            "id": block["id"],
            "name": block["name"],
            "slipperiness": block["slipperiness"],
            "velocity_multiplier": block["velocity_multiplier"],
            "jump_velocity_multiplier": block["jump_velocity_multiplier"],
            "hardness": block["hardness"],
            "blast_resistance": block["blast_resistance"],
            "map_color": block["map_color"],
            "item_id": block["item_id"],
            "properties": [_hash_key(prop["enum_name"]) for prop in props],
            "default_state_id": block["default_state_id"],
            "block_flags": block_flags,
            "instrument": block["instrument"],
            "piston_behavior": block["piston_behavior"],
            "states": states,
        }
        for key in (
            "loot_table",
            "flammable",
            "experience",
            "shape_offset",
            "spawn_floor_predicate",
            "suffocation_predicate",
            "block_entity_type",
        ):
            if key in block:
                out[key] = block[key]
        if "sound_type" in block:
            out["sound_type"] = _intern(sounds, sound_lookup, block["sound_type"])
        blocks.append(out)

    blocks.sort(key=lambda b: b["id"])
    if [b["id"] for b in blocks] != list(range(len(blocks))):
        raise ValueError("Block IDs are not dense")
    if len(sounds) >= 255:
        raise ValueError("Too many sound types for the generator's u8 index")
    keys = [entry["hash_key"] for entry in properties.values()]
    if len(set(keys)) != len(keys):
        raise ValueError("Property hash collision")
    if any(
        b["block_entity_type"] >= len(runtime["block_entity_types"])
        for b in blocks
        if "block_entity_type" in b
    ):
        raise ValueError("Block entity type index out of range")

    document = {
        "version": runtime["version"],
        "block_entity_types": list(runtime["block_entity_types"]),
        "shapes": shapes,
        "sound_types": sounds,
        "blocks": blocks,
        "unsupported": {"fields": UNSUPPORTED_FIELDS, "blocks": list(runtime.get("gaps", []))},
    }
    return document, sorted(properties.values(), key=lambda p: p["enum_name"])


def adapt_block_report_files(reports: Path, runtime_path: Path, blocks_out: Path, properties_out: Path) -> None:
    """Read the staged reports and runtime extraction; write ``blocks.json`` and ``properties.json``."""

    report = json.loads((reports / "blocks.json").read_text(encoding="utf-8"))
    registries = json.loads((reports / "registries.json").read_text(encoding="utf-8"))
    runtime = json.loads(runtime_path.read_text(encoding="utf-8"))
    blocks, properties = adapt_block_reports(report, registries, runtime)
    blocks_out.write_text(json.dumps(blocks, separators=(",", ":")) + "\n", encoding="utf-8")
    properties_out.write_text(json.dumps(properties, indent=2) + "\n", encoding="utf-8")


def stage_blocks(classpath: str, work: Path, output: Path, cache: Path) -> None:
    """Run the Java extractor and adapter, writing block_runtime.json, blocks.json and properties.json.

    ``classpath`` and ``work`` are the extracted bundler's server+libraries classpath and working
    directory; ``output`` is the staged directory that already holds ``reports/``.
    """

    mappings = acquire_mappings(cache)
    subprocess.run(
        [
            "java",
            "-cp",
            classpath,
            str(Path(__file__).with_name("ExtractBlocks1211.java")),
            str(mappings),
            str(output / "block_runtime.json"),
        ],
        cwd=work,
        check=True,
    )
    adapt_block_report_files(
        output / "reports",
        output / "block_runtime.json",
        output / "blocks.json",
        output / "properties.json",
    )
