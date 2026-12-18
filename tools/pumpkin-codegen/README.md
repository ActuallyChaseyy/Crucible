# Staging Minecraft 1.21.1 data

Use Python 3.11 or later, Java 21 and the workspace Rust toolchain. Native asset installation and code generation use the same pinned Minecraft 1.21.1 server bundler. From a clean checkout, run this repeatable sequence from the repository root:

```sh
# Remove only the ignored native datapack and clear the versioned external cache.
rm -rf assets/datapack
rm -rf "${XDG_CACHE_HOME:-$HOME/.cache}/Crucible/vanilla/1.21.1"

# This is the authoritative build entry point. It downloads or verifies the
# pinned 1.21.1 bundler, validates its hashes and version.json, and installs
# assets/datapack/.pumpkin-source.json.
cargo check --locked -p pumpkin-data

# Generate the native data only after the verified marker exists.
cargo run --locked -p pumpkin-codegen
```

On Windows PowerShell, use `Remove-Item -Recurse -Force assets/datapack` and
`Remove-Item -Recurse -Force "$env:LOCALAPPDATA/Crucible/vanilla/1.21.1"` for the
two cleanup commands. The build fails if `PUMPKIN_MINECRAFT_SERVER_JAR` is set
to a missing or non-pinned jar; it never falls back to another version.

To stage isolated 1.21.1 output, choose a new output directory and run:

```sh
python tools/pumpkin-codegen/stage_1_21_1.py target/mc-1.21.1
cargo run --locked -p pumpkin-codegen -- --stage-1.21.1 target/mc-1.21.1
```

The staging command verifies the same official server bundler against its pinned SHA-256 before running Mojang's report generator. It extracts the vanilla datapack and writes the reports and release metadata. For offline use, pass `--server-jar PATH` to the Python command or reuse the verified jar in the user cache under `Crucible/vanilla/1.21.1`. Each extraction needs a fresh output directory so stale files cannot survive a version change.

The second command writes Rust modules for packets, release metadata, synchronised registries, brewing, potions, items, blocks and entity types (`item.rs`, `block.rs`, `entity_type.rs`) inside the chosen directory. Repeat it after generator changes. Protocol 767 uses the shared Rust variant `V_1_21` and the release metadata identifies 1.21.1.

This staging workflow leaves the active server assets and generated crate unchanged. The Java extractor loads the vanilla data pack, encodes registries with no client-known packs, and enumerates brewing results. See [the compatibility notes](../../docs/compatibility/1.21.1-game-data.md). Keep these outputs separate until the Extractor and registry consumers have been ported.

Item staging merges `reports/items.json` (default components), the `minecraft:item` registry IDs and `Item1211.java` output (`item_runtime.json`: description IDs, crafting remainders) in `item_report.py`. The adapter also translates 1.21.1 shapes to the generator's model (`fire_resistant` to `damage_resistant`, food effects/eat time to `consumable`, `using_converts_to` to `use_remainder`, pot decoration lists, `generic.` attribute prefixes) and drops `map_color`. Run `python -m unittest test_item_report` here.

Block staging runs `ExtractBlocks1211.java` against Mojang's official 1.21.1 server mappings. `block_report.acquire_mappings` downloads them, verifies a pinned SHA-256 and caches them under `Crucible/vanilla/1.21.1` in the user cache. They are never committed. `block_report.stage_blocks` writes `block_runtime.json`, `blocks.json` and `properties.json` for `block::build_staged` (1,060 blocks, 26,684 states; Bedrock IDs are `u32::MAX`). `Entity1211.java` writes `entity_runtime.json` (130 entities) for `entity_type::build_staged`, which emits a reduced `EntityType`. Run `python -m unittest test_item_report test_block_report` here.

Staged output is not byte-reproducible yet: the Bedrock item `definition_components` NBT in staged `item.rs` varies between runs because compound order is not stable. This is the pre-existing item.rs nondeterminism of the active generator. All other staged files were identical across two fresh runs.
