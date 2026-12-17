# ADR-0001: Native Minecraft 1.21.1 single-version target

- Status: Accepted
- Date: 2026-12-17
- Decided by: project owner
- Related Jira: CRU-4, CRU-6, CRU-7, CRU-8, CRU-18

## Context

Crucible inherited Pumpkin, which targets Minecraft 26.4 (protocol 778, data version 5136) and supports older clients through an external multiversion plugin path. Crucible targets Minecraft 1.21.1 (protocol 767, data version 3955, data pack format 48) for NeoForge 1.21.1 compatibility.

A staged 1.21.1 data pipeline exists (`tools/pumpkin-codegen/stage_1_21_1.py`, `--stage-1.21.1`; see [1.21.1 game data](../compatibility/1.21.1-game-data.md)). Investigation found at least 557 compile errors when the staged modules are swapped into `pumpkin-data`, and about 45 packets in `pumpkin-protocol` that exist only in 26.4.

## Decision

1. **Replace the 26.4 target outright** on the migration branch. `assets/` and the generated `pumpkin-data` crate move to 1.21.1. There is no dual-version cargo feature. 26.4 remains available in git history.
2. **Single Java protocol version, 767.** Remove the multiversion plugin support and the older/newer-client negotiation paths. The handshake follows vanilla 1.21.1 and accepts only protocol 767.
3. **Bedrock is unsupported for now.** Bedrock ID tables are not regenerated (staged IDs are `u32::MAX`). Bedrock code is not required to work and may be disabled at startup. Removing it is out of scope unless needed to compile.

## Consequences

- Intermediate branch states may compile with mixed data. They must not be claimed as working 1.21.1.
- Upstream Pumpkin syncs become harder for version-dependent code.
- Inherited native and Wasm plugin APIs must not be broken incidentally.
- Protocol-dependent WIT and plugin packet bindings will change.

## Alternatives considered

- **Cargo feature dual-target:** rejected; doubles generated data, packets and tests for a version Crucible does not need.
- **Protocol translation:** rejected; adds a translation layer and its fidelity risk without serving the NeoForge 1.21.1 goal.
- **Restoring historical Pumpkin 1.21.1 (commit `91ae85efa`):** rejected; discards all later upstream work and diverges from the current architecture.
