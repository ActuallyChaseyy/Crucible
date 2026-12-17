import copy
import sys
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).parent))

from block_report import adapt_block_reports


def fixture():
    report = {
        "minecraft:air": {"states": [{"id": 0, "default": True}]},
        "minecraft:lever": {
            "properties": {"facing": ["north", "south"], "powered": ["true", "false"]},
            "states": [
                {"id": 10, "default": True, "properties": {"facing": "north", "powered": "true"}},
                {"id": 11, "properties": {"facing": "north", "powered": "false"}},
                {"id": 12, "properties": {"facing": "south", "powered": "true"}},
                {"id": 13, "properties": {"facing": "south", "powered": "false"}},
            ],
        },
    }
    registries = {
        "minecraft:block": {
            "entries": {"minecraft:air": {"protocol_id": 0}, "minecraft:lever": {"protocol_id": 1}}
        }
    }

    def state(state_id, flags, shape):
        return {
            "id": state_id,
            "state_flags": flags,
            "side_flags": 0,
            "luminance": 0,
            "opacity": 0,
            "collision_shapes": shape,
            "outline_shapes": shape,
            "visual_shapes": shape,
        }

    def block(name, block_id, default, states, properties):
        return {
            "name": name,
            "id": block_id,
            "item_id": 0,
            "hardness": 1.5,
            "blast_resistance": 6.0,
            "slipperiness": 0.6,
            "velocity_multiplier": 1.0,
            "jump_velocity_multiplier": 1.0,
            "map_color": 0,
            "instrument": "harp",
            "piston_behavior": "NORMAL",
            "sound_type": {"name": "minecraft:stone", "volume": 1.0, "pitch": 1.0},
            "properties": properties,
            "default_state_id": default,
            "states": states,
        }

    box = [[0.0, 0.0, 0.0, 1.0, 1.0, 1.0]]
    runtime = {
        "version": "1.21.1",
        "block_entity_types": [],
        "gaps": [],
        "blocks": [
            block("air", 0, 0, [state(0, 1, [])], []),
            block(
                "lever",
                1,
                10,
                [state(10, 0b1001000000, box), state(11, 0b1000000, box), state(12, 0b1000000, box), state(13, 0b1000000, box)],
                [
                    {"enum_name": "facing_two", "name": "facing", "type": "enum", "values": ["north", "south"]},
                    {"enum_name": "powered", "name": "powered", "type": "boolean", "values": ["true", "false"]},
                ],
            ),
        ],
    }
    return report, registries, runtime


def adapt(report, registries, runtime):
    return adapt_block_reports(report, registries, runtime, expected_count=2, expected_states=5)


class BlockReportAdapterTests(unittest.TestCase):
    def test_joins_ids_properties_and_deduplicates_shapes(self):
        blocks, properties = adapt(*fixture())
        lever = blocks["blocks"][1]
        self.assertEqual([state["id"] for state in lever["states"]], [10, 11, 12, 13])
        self.assertEqual(lever["default_state_id"], 10)
        self.assertEqual(len(blocks["shapes"]), 1)
        self.assertEqual({tuple(state["collision_shapes"]) for state in lever["states"]}, {(0,)})
        self.assertEqual([p["enum_name"] for p in properties], ["facing_two", "powered"])
        self.assertEqual(lever["properties"], [p["hash_key"] for p in properties])

    def test_random_ticks_stay_per_state_and_common_flags_move_to_the_block(self):
        blocks, _ = adapt(*fixture())
        lever = blocks["blocks"][1]
        self.assertEqual(lever["block_flags"], 0b1000000)
        self.assertEqual([state["state_flags"] for state in lever["states"]], [0b1000000000, 0, 0, 0])

    def test_unextracted_fields_are_declared_not_defaulted(self):
        blocks, _ = adapt(*fixture())
        self.assertNotIn("bounce_restitution", blocks["blocks"][1])
        self.assertIn("bounce_restitution", blocks["unsupported"]["fields"])

    def test_rejects_block_id_that_disagrees_with_the_registry(self):
        report, registries, runtime = fixture()
        registries["minecraft:block"]["entries"]["minecraft:lever"]["protocol_id"] = 9
        with self.assertRaisesRegex(ValueError, "Block ID mismatch"):
            adapt(report, registries, runtime)

    def test_rejects_state_layout_that_differs_from_the_generators(self):
        report, registries, runtime = fixture()
        report["minecraft:lever"]["states"][1], report["minecraft:lever"]["states"][2] = (
            report["minecraft:lever"]["states"][2],
            report["minecraft:lever"]["states"][1],
        )
        for index, state in enumerate(report["minecraft:lever"]["states"]):
            state["id"] = 10 + index
        report["minecraft:lever"]["states"][0]["default"] = True
        with self.assertRaisesRegex(ValueError, "State layout differs"):
            adapt(report, registries, runtime)

    def test_rejects_missing_runtime_block_and_wrong_default(self):
        report, registries, runtime = fixture()
        short = copy.deepcopy(runtime)
        short["blocks"].pop()
        with self.assertRaisesRegex(ValueError, "names differ"):
            adapt(report, registries, short)
        runtime["blocks"][1]["default_state_id"] = 11
        with self.assertRaisesRegex(ValueError, "Default state differs"):
            adapt(report, registries, runtime)

    def test_rejects_unexpected_counts(self):
        with self.assertRaisesRegex(ValueError, "Expected 1060 blocks"):
            adapt_block_reports(*fixture())


if __name__ == "__main__":
    unittest.main()
