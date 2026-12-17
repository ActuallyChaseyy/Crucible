"""Adapt vanilla 1.21.1 item reports to Pumpkin's staged asset shape.

The vanilla item report intentionally contains only default data components.  It
does not contain display names or the other runtime properties used by the
complete Pumpkin item generator input.  This adapter therefore adds registry
IDs and explicitly extracted runtime properties only; it never fabricates
missing components.
"""

from __future__ import annotations

from collections.abc import Mapping
from copy import deepcopy
import json
from pathlib import Path
from typing import Any


EXPECTED_ITEM_COUNT = 1333

# 1.21.1 components with no counterpart in the generator's component model.
# They are dropped explicitly (and documented) rather than silently inferred.
UNSUPPORTED_COMPONENTS = frozenset({"minecraft:map_color"})


def adapt_item_reports(
    registries: Mapping[str, Any],
    items: Mapping[str, Any],
    *,
    runtime: Mapping[str, Any] | None = None,
    expected_count: int | None = None,
) -> dict[str, dict[str, Any]]:
    """Merge official registry IDs into official default item components.

    The returned keys are the bare Minecraft names used by ``assets/items.json``.
    Every value is limited to ``id`` and the report's ``components`` object; no
    generator-only defaults are inferred.
    """

    registry = registries.get("minecraft:item")
    if not isinstance(registry, Mapping):
        raise ValueError("registries.json is missing minecraft:item")
    entries = registry.get("entries")
    if not isinstance(entries, Mapping):
        raise ValueError("minecraft:item registry is missing entries")
    if not isinstance(items, Mapping):
        raise ValueError("items.json must contain an object")
    if runtime is not None and not isinstance(runtime, Mapping):
        raise ValueError("item_runtime.json must contain an object")
    if expected_count is not None and len(entries) != expected_count:
        raise ValueError(f"Expected {expected_count} item registry entries, got {len(entries)}")
    if set(entries) != set(items):
        missing = sorted(set(entries) - set(items))
        extra = sorted(set(items) - set(entries))
        raise ValueError(f"Item report and registry names differ: missing={missing[:3]}, extra={extra[:3]}")

    result: dict[str, dict[str, Any]] = {}
    seen_ids: set[int] = set()
    for namespaced_name, entry in entries.items():
        if not isinstance(namespaced_name, str) or not namespaced_name.startswith("minecraft:"):
            raise ValueError(f"Invalid item registry name: {namespaced_name!r}")
        if not isinstance(entry, Mapping) or isinstance(entry.get("protocol_id"), bool):
            raise ValueError(f"Invalid registry entry for {namespaced_name}")
        item_id = entry.get("protocol_id")
        if not isinstance(item_id, int) or item_id < 0 or item_id in seen_ids:
            raise ValueError(f"Invalid or duplicate item ID for {namespaced_name}: {item_id!r}")
        report_item = items[namespaced_name]
        if not isinstance(report_item, Mapping) or not isinstance(report_item.get("components"), Mapping):
            raise ValueError(f"Item report entry lacks components: {namespaced_name}")
        bare_name = namespaced_name.removeprefix("minecraft:")
        if bare_name in result:
            raise ValueError(f"Duplicate bare item name: {bare_name}")
        seen_ids.add(item_id)
        adapted = {
            "id": item_id,
            "components": deepcopy(report_item["components"]),
        }
        components = adapted["components"]
        for unsupported in UNSUPPORTED_COMPONENTS:
            components.pop(unsupported, None)
        # 1.21.1 `fire_resistant` is the unit predecessor of `damage_resistant`
        # with the `is_fire` tag (vanilla migrated it in 1.21.2).
        if components.pop("minecraft:fire_resistant", None) is not None:
            components.setdefault(
                "minecraft:damage_resistant", {"types": "#minecraft:is_fire"}
            )
        _migrate_food(components)
        _migrate_pot_decorations(components)
        _migrate_attribute_names(components)
        jukebox = components.get("minecraft:jukebox_playable")
        if isinstance(jukebox, dict) and isinstance(jukebox.get("song"), str):
            components["minecraft:jukebox_playable"] = jukebox["song"]
        if runtime is not None:
            runtime_item = runtime.get(namespaced_name)
            if not isinstance(runtime_item, Mapping):
                raise ValueError(f"Item runtime data is missing {namespaced_name}")
            description_id = runtime_item.get("description_id")
            if not isinstance(description_id, str) or not description_id:
                raise ValueError(f"Invalid description_id for {namespaced_name}")
            adapted["components"].setdefault(
                "minecraft:item_name", {"translate": description_id}
            )
            remainder = runtime_item.get("crafting_remainder")
            if remainder is not None:
                if not isinstance(remainder, str) or not remainder.startswith("minecraft:"):
                    raise ValueError(f"Invalid crafting_remainder for {namespaced_name}")
                adapted["crafting_remainder"] = {"id": remainder, "count": 1}
        result[bare_name] = adapted

    if seen_ids != set(range(len(seen_ids))):
        raise ValueError("Item registry IDs must be unique and contiguous from zero")
    return result


def _migrate_food(components: dict[str, Any]) -> None:
    """Split 1.21.1's all-in-one `food` into the generator's food/consumable/use_remainder.

    Only data present in the report is moved; nothing is invented.  Consume
    animation and sound for drinks are hard-coded in vanilla 1.21.1 Item classes
    and are not in the report, so they remain absent.
    """

    food = components.get("minecraft:food")
    if not isinstance(food, dict):
        return
    consumable: dict[str, Any] = {}
    if "eat_seconds" in food:
        consumable["consume_seconds"] = food.pop("eat_seconds")
    effects = food.pop("effects", None)
    if effects:
        consumable["on_consume_effects"] = [
            {
                "type": "minecraft:apply_effects",
                **({"probability": e["probability"]} if "probability" in e else {}),
                "effects": [e["effect"]],
            }
            for e in effects
        ]
    if consumable:
        components.setdefault("minecraft:consumable", consumable)
    converts = food.pop("using_converts_to", None)
    if converts is not None:
        components.setdefault("minecraft:use_remainder", {"id": converts["id"]})


def _migrate_pot_decorations(components: dict[str, Any]) -> None:
    """1.21.1 reports a [back, left, right, front] list of item IDs."""

    pot = components.get("minecraft:pot_decorations")
    if isinstance(pot, list):
        if len(pot) != 4:
            raise ValueError(f"Expected 4 pot decorations, got {len(pot)}")
        components["minecraft:pot_decorations"] = {
            side: {"id": item} for side, item in zip(("back", "left", "right", "front"), pot)
        }


def _migrate_attribute_names(components: dict[str, Any]) -> None:
    """1.21.1 attribute IDs carry a `generic.`/`player.`/`zombie.` family prefix."""

    wrapped = components.get("minecraft:attribute_modifiers")
    modifiers = wrapped.get("modifiers") if isinstance(wrapped, dict) else wrapped
    for modifier in modifiers or []:
        name = modifier.get("type", "")
        for family in ("generic.", "player.", "zombie."):
            if name.startswith("minecraft:" + family):
                modifier["type"] = "minecraft:" + name[len("minecraft:" + family):]
                break


def adapt_item_report_files(
    reports_dir: Path,
    output: Path,
    *,
    runtime_path: Path | None = None,
    expected_count: int = EXPECTED_ITEM_COUNT,
) -> None:
    """Read official report files and write the staged ``items.json`` artifact."""

    with (reports_dir / "registries.json").open(encoding="utf-8") as stream:
        registries = json.load(stream)
    with (reports_dir / "items.json").open(encoding="utf-8") as stream:
        items = json.load(stream)
    runtime = None
    if runtime_path is not None:
        with runtime_path.open(encoding="utf-8") as stream:
            runtime = json.load(stream)
    adapted = adapt_item_reports(
        registries, items, runtime=runtime, expected_count=expected_count
    )
    output.write_text(json.dumps(adapted, indent=2, sort_keys=True) + "\n", encoding="utf-8")
