# Staging Minecraft 1.21.1 data

Use Python 3.11 or later, Java 21 and the workspace Rust toolchain. From the repository root, choose a new output directory and run

```sh
python tools/pumpkin-codegen/stage_1_21_1.py target/mc-1.21.1
cargo run --locked -p pumpkin-codegen -- --stage-1.21.1 target/mc-1.21.1
```

The first command verifies the official server bundler against a pinned SHA-256 before running Mojang's report generator. It extracts the vanilla datapack and writes the reports and release metadata. For offline use, pass `--server-jar PATH` to the Python command or reuse the verified jar in `target/vanilla/1.21.1`. Each extraction needs a fresh output directory so stale files cannot survive a version change.

The second command writes `generated/packet.rs` and `generated/game_version.rs` inside the chosen directory. Repeat it after generator changes. Protocol 767 uses the shared Rust variant `V_1_21` and the release metadata identifies 1.21.1.

This staging workflow leaves the active server assets and generated crate unchanged. The vanilla reports alone do not contain all runtime properties used by Pumpkin. Keep these outputs separate until the Extractor and registry consumers have been ported.
