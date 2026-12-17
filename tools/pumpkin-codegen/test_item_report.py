import unittest
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).parent))

from item_report import adapt_item_reports


class ItemReportAdapterTests(unittest.TestCase):
    def test_ids_and_components_are_preserved_without_invented_defaults(self):
        registries = {
            "minecraft:item": {
                "entries": {
                    "minecraft:air": {"protocol_id": 0},
                    "minecraft:apple": {"protocol_id": 1},
                }
            }
        }
        components = {
            "minecraft:max_stack_size": 64,
            "minecraft:food": {"nutrition": 4, "saturation": 2.4},
        }
        adapted = adapt_item_reports(
            registries,
            {
                "minecraft:air": {"components": {}},
                "minecraft:apple": {"components": components},
            },
        )

        self.assertEqual(adapted["apple"]["id"], 1)
        self.assertEqual(adapted["apple"]["components"], components)
        self.assertNotIn("minecraft:item_name", adapted["apple"]["components"])

    def test_fire_resistant_maps_to_damage_resistant_and_map_color_dropped(self):
        adapted = adapt_item_reports(
            {"minecraft:item": {"entries": {"minecraft:a": {"protocol_id": 0}}}},
            {"minecraft:a": {"components": {
                "minecraft:fire_resistant": {},
                "minecraft:map_color": 1,
            }}},
        )
        self.assertEqual(
            adapted["a"]["components"],
            {"minecraft:damage_resistant": {"types": "#minecraft:is_fire"}},
        )

    def test_food_extras_migrate_to_consumable_and_use_remainder(self):
        adapted = adapt_item_reports(
            {"minecraft:item": {"entries": {"minecraft:a": {"protocol_id": 0}}}},
            {"minecraft:a": {"components": {"minecraft:food": {
                "nutrition": 1, "saturation": 1.0, "eat_seconds": 0.8,
                "using_converts_to": {"id": "minecraft:bowl"},
                "effects": [{"effect": {"id": "minecraft:hunger", "duration": 5}, "probability": 0.3}],
            }}}},
        )
        c = adapted["a"]["components"]
        self.assertEqual(c["minecraft:food"], {"nutrition": 1, "saturation": 1.0})
        self.assertEqual(c["minecraft:use_remainder"], {"id": "minecraft:bowl"})
        self.assertEqual(c["minecraft:consumable"]["consume_seconds"], 0.8)
        self.assertEqual(
            c["minecraft:consumable"]["on_consume_effects"],
            [{"type": "minecraft:apply_effects", "probability": 0.3,
              "effects": [{"id": "minecraft:hunger", "duration": 5}]}],
        )

    def test_name_mismatch_is_rejected(self):
        with self.assertRaisesRegex(ValueError, "names differ"):
            adapt_item_reports(
                {"minecraft:item": {"entries": {"minecraft:air": {"protocol_id": 0}}}},
                {"minecraft:stone": {"components": {}}},
            )

    def test_runtime_properties_are_required_and_preserved(self):
        registries = {
            "minecraft:item": {
                "entries": {"minecraft:air": {"protocol_id": 0}}
            }
        }
        items = {"minecraft:air": {"components": {"minecraft:max_stack_size": 64}}}
        runtime = {
            "minecraft:air": {
                "description_id": "block.minecraft.air",
                "crafting_remainder": None,
            }
        }
        adapted = adapt_item_reports(registries, items, runtime=runtime)
        self.assertEqual(
            adapted["air"]["components"]["minecraft:item_name"],
            {"translate": "block.minecraft.air"},
        )

    def test_missing_runtime_item_is_rejected(self):
        with self.assertRaisesRegex(ValueError, "runtime data is missing"):
            adapt_item_reports(
                {"minecraft:item": {"entries": {"minecraft:air": {"protocol_id": 0}}}},
                {"minecraft:air": {"components": {}}},
                runtime={},
            )


if __name__ == "__main__":
    unittest.main()
