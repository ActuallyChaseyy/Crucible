# Minecraft 1.21.1 (protocol 767) packet fixtures

Byte-for-byte output of Mojang's own 1.21.1 packet codecs for the handshake, status and
login phases. They are the reference for `tests/login_767_fixtures.rs`.

- **Source jar:** Mojang's 1.21.1 server bundler, SHA-256
  `e3bc55693e93cda0188f2e60aea28113fc647c5e85a15fa3d1b347349231b4bb`, with the inner
  `META-INF/versions/1.21.1/server-1.21.1.jar` and the bundler libraries on the classpath.
- **Generator:** `tools/protocol-fixtures/Fixtures1211.java`. It contains no Mojang code, only
  calls into the pinned jar by obfuscated name (resolved with the official 1.21.1 server
  mappings). The output is deterministic; regenerate with
  `java -cp <server-1.21.1.jar;libraries...> tools/protocol-fixtures/Fixtures1211.java <this dir>`.
- **Format:** one lowercase hex line per file.
  - Unframed fixtures are the packet id `VarInt` followed by the body, as the
    bound `ProtocolInfo` codec writes them (so the ids are vanilla's, not ours).
  - `framed_*` fixtures include the length prefix, produced by vanilla's
    `CompressionEncoder` and `Varint21LengthFieldPrepender` at the stated threshold
    (`-1` means no compression handler).
- The files are our own byte outputs. Do not add decompiled Mojang source or jars here.

The status JSON uses vanilla's key order; Crucible serialises the same keys in a different
order, so tests compare it as JSON rather than as bytes.
