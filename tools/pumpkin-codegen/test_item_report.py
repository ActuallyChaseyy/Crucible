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

    def test_name_mismatch_is_rejected(self):
        with self.assertRaisesRegex(ValueError, "names differ"):
            adapt_item_reports(
                {"minecraft:item": {"entries": {"minecraft:air": {"protocol_id": 0}}}},
                {"minecraft:stone": {"components": {}}},
            )


if __name__ == "__main__":
    unittest.main()
