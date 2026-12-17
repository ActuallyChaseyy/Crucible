"""Adapt vanilla 1.21.1 item reports to Pumpkin's staged asset shape.

The vanilla item report intentionally contains only default data components.  It
does not contain display names or the other runtime properties used by the
complete Pumpkin item generator input.  This adapter therefore adds registry
IDs only and never fabricates missing components.
"""

from __future__ import annotations

from collections.abc import Mapping
from copy import deepcopy
import json
from pathlib import Path
from typing import Any


EXPECTED_ITEM_COUNT = 1333


def adapt_item_reports(
    registries: Mapping[str, Any],
    items: Mapping[str, Any],
    *,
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
        result[bare_name] = {
            "id": item_id,
            "components": deepcopy(report_item["components"]),
        }

    if seen_ids != set(range(len(seen_ids))):
        raise ValueError("Item registry IDs must be unique and contiguous from zero")
    return result


def adapt_item_report_files(reports_dir: Path, output: Path, *, expected_count: int = EXPECTED_ITEM_COUNT) -> None:
    """Read official report files and write the staged ``items.json`` artifact."""

    with (reports_dir / "registries.json").open(encoding="utf-8") as stream:
        registries = json.load(stream)
    with (reports_dir / "items.json").open(encoding="utf-8") as stream:
        items = json.load(stream)
    adapted = adapt_item_reports(registries, items, expected_count=expected_count)
    output.write_text(json.dumps(adapted, indent=2, sort_keys=True) + "\n", encoding="utf-8")
