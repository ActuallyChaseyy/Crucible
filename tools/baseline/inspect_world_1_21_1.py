"""Minimal, dependency-free NBT / Anvil inspector for Java 1.21.1 (DataVersion 3955) worlds (CRU-10).

    python -I tools/baseline/inspect_world_1_21_1.py level  <world>/level.dat
    python -I tools/baseline/inspect_world_1_21_1.py diff   <a/level.dat> <b/level.dat>
    python -I tools/baseline/inspect_world_1_21_1.py chunk  <world>/region/r.0.0.mca <chunkX> <chunkZ> [--block x y z]
    python -I tools/baseline/inspect_world_1_21_1.py region <world>/region/r.0.0.mca
    python -I tools/baseline/inspect_world_1_21_1.py block  <world> <x> <y> <z> [--dimension overworld]

Read-only. Never writes to the inspected world. Bounds every length it reads from the file.
"""

import gzip
import json
import struct
import sys
import zlib
from pathlib import Path

MAX_DEPTH = 512
SECTOR = 4096

TAG_NAMES = {1: "byte", 2: "short", 3: "int", 4: "long", 5: "float", 6: "double", 7: "byte_array",
             8: "string", 9: "list", 10: "compound", 11: "int_array", 12: "long_array"}


class NbtError(Exception):
    pass


class Reader:
    def __init__(self, data):
        self.d, self.p = data, 0

    def take(self, n):
        if n < 0 or self.p + n > len(self.d):
            raise NbtError(f"truncated NBT at {self.p} (+{n} of {len(self.d)})")
        out = self.d[self.p:self.p + n]
        self.p += n
        return out

    def u(self, fmt):
        return struct.unpack(fmt, self.take(struct.calcsize(fmt)))[0]

    def string(self):
        return self.take(self.u(">H")).decode("utf-8", "surrogatepass")

    def payload(self, tag, depth):
        if depth > MAX_DEPTH:
            raise NbtError("NBT nesting too deep")
        if tag == 1: return ("byte", self.u(">b"))
        if tag == 2: return ("short", self.u(">h"))
        if tag == 3: return ("int", self.u(">i"))
        if tag == 4: return ("long", self.u(">q"))
        if tag == 5: return ("float", self.u(">f"))
        if tag == 6: return ("double", self.u(">d"))
        if tag == 7:
            n = self.u(">i"); return ("byte_array", list(self.take(n)))
        if tag == 8: return ("string", self.string())
        if tag == 9:
            et, n = self.u(">b"), self.u(">i")
            if n < 0 or (et == 0 and n > 0):
                raise NbtError("bad list header")
            return ("list", [self.payload(et, depth + 1) for _ in range(n)], et)
        if tag == 10:
            out = {}
            while True:
                t = self.u(">b")
                if t == 0:
                    return ("compound", out)
                name = self.string()
                out[name] = self.payload(t, depth + 1)
        if tag == 11:
            n = self.u(">i")
            if n < 0 or n * 4 > len(self.d): raise NbtError("bad int array")
            return ("int_array", list(struct.unpack(f">{n}i", self.take(n * 4))))
        if tag == 12:
            n = self.u(">i")
            if n < 0 or n * 8 > len(self.d): raise NbtError("bad long array")
            return ("long_array", list(struct.unpack(f">{n}q", self.take(n * 8))))
        raise NbtError(f"unknown tag {tag}")


def parse_nbt(data):
    r = Reader(data)
    t = r.u(">b")
    if t != 10:
        raise NbtError(f"root tag {t} is not a compound")
    name = r.string()
    return name, r.payload(10, 0)


def plain(tag):
    """Typed tag -> plain python (types dropped)."""
    k = tag[0]
    if k == "compound": return {a: plain(b) for a, b in tag[1].items()}
    if k == "list": return [plain(x) for x in tag[1]]
    return tag[1]


def flat(tag, prefix="", out=None, arrays=True):
    """Flatten to {path: 'type:value'} for diffing."""
    out = {} if out is None else out
    k = tag[0]
    if k == "compound":
        for a, b in tag[1].items():
            flat(b, f"{prefix}.{a}" if prefix else a, out, arrays)
    elif k == "list":
        out[prefix] = f"list<{TAG_NAMES.get(tag[2], tag[2])}>[{len(tag[1])}]"
        for i, x in enumerate(tag[1]):
            flat(x, f"{prefix}[{i}]", out, arrays)
    elif k in ("byte_array", "int_array", "long_array"):
        out[prefix] = f"{k}[{len(tag[1])}]" + ("" if len(tag[1]) > 8 else f"={tag[1]}")
    else:
        out[prefix] = f"{k}:{tag[1]}"
    return out


def read_dat(path):
    raw = Path(path).read_bytes()
    try:
        raw = gzip.decompress(raw)
    except OSError:
        pass
    return parse_nbt(raw)


# ----------------------------------------------------------------------------- Anvil

def region_header(path):
    raw = Path(path).read_bytes()
    if len(raw) < 2 * SECTOR:
        raise NbtError(f"region file {len(raw)} bytes < 8192 header")
    return raw


def chunk_entries(raw):
    ents = []
    for i in range(1024):
        loc = struct.unpack(">I", raw[i * 4:i * 4 + 4])[0]
        ts = struct.unpack(">I", raw[SECTOR + i * 4:SECTOR + i * 4 + 4])[0]
        if loc:
            ents.append({"x": i % 32, "z": i // 32, "offset_sector": loc >> 8, "sectors": loc & 0xFF, "timestamp": ts})
    return ents


def lz4_block(src, size):
    """Decompress one raw LZ4 block."""
    out, i = bytearray(), 0
    while i < len(src):
        token = src[i]; i += 1
        lit = token >> 4
        if lit == 15:
            while True:
                b = src[i]; i += 1; lit += b
                if b != 255: break
        out += src[i:i + lit]; i += lit
        if i >= len(src): break
        off = src[i] | (src[i + 1] << 8); i += 2
        ml = token & 15
        if ml == 15:
            while True:
                b = src[i]; i += 1; ml += b
                if b != 255: break
        ml += 4
        if off == 0 or off > len(out): raise NbtError("bad LZ4 offset")
        for _ in range(ml): out.append(out[-off])
        if len(out) > size + 8: raise NbtError("LZ4 overrun")
    if len(out) != size: raise NbtError(f"LZ4 size {len(out)} != {size}")
    return bytes(out)


def lz4_java_stream(body):
    """lz4-java LZ4BlockOutputStream framing used by region compression type 4."""
    out, p = bytearray(), 0
    while p < len(body):
        if body[p:p + 8] != b"LZ4Block": raise NbtError("bad LZ4Block magic")
        token = body[p + 8]
        clen, dlen = struct.unpack("<ii", body[p + 9:p + 17])
        data = body[p + 21:p + 21 + clen]
        method = token & 0xF0
        if method == 0x10: out += data
        elif method == 0x20: out += lz4_block(data, dlen)
        else: raise NbtError("bad LZ4 method")
        p += 21 + clen
        if clen == 0 and dlen == 0: break  # end-of-stream block
    return bytes(out)


def read_chunk(raw, cx, cz):
    i = (cx & 31) + (cz & 31) * 32
    loc = struct.unpack(">I", raw[i * 4:i * 4 + 4])[0]
    if not loc:
        return None, None
    off, secs = (loc >> 8) * SECTOR, (loc & 0xFF) * SECTOR
    if off + 5 > len(raw):
        raise NbtError("chunk offset beyond file")
    length, comp = struct.unpack(">IB", raw[off:off + 5])
    if length < 1 or length - 1 > secs:
        raise NbtError(f"chunk length {length} exceeds {secs} byte allocation")
    body = raw[off + 5:off + 4 + length]
    if comp == 1: data = gzip.decompress(body)
    elif comp == 2: data = zlib.decompress(body)
    elif comp == 3: data = body
    elif comp == 4: data = lz4_java_stream(body)
    else: raise NbtError(f"unsupported compression type {comp}")
    return comp, parse_nbt(data)[1]


def unpack_indices(longs, bits, count):
    """1.16+ packing: entries never span longs."""
    per = 64 // bits
    out = []
    mask = (1 << bits) - 1
    for lv in longs:
        v = lv & 0xFFFFFFFFFFFFFFFF
        for _ in range(per):
            if len(out) == count:
                return out
            out.append(v & mask)
            v >>= bits
    return out


def block_at(chunk, x, y, z):
    sections = chunk[1]["sections"][1]
    sy = y >> 4
    for s in sections:
        sd = s[1]
        if sd["Y"][1] != sy:
            continue
        bs = sd.get("block_states")
        if bs is None:
            return None
        palette = [(p[1]["Name"][1], {k: v[1] for k, v in p[1].get("Properties", ("c", {}))[1].items()}) for p in bs[1]["palette"][1]]
        if len(palette) == 1 or "data" not in bs[1]:
            return palette[0]
        bits = max(4, (len(palette) - 1).bit_length())
        idx = unpack_indices(bs[1]["data"][1], bits, 4096)
        return palette[idx[((y & 15) << 8) | ((z & 15) << 4) | (x & 15)]]
    return None


def chunk_summary(chunk):
    c = chunk[1]
    summary = {k: plain(v) for k, v in c.items() if k not in ("sections", "Heightmaps", "block_entities", "structures", "blending_data", "Lights", "PostProcessing", "fluid_ticks", "block_ticks")}
    summary["_keys"] = sorted(c.keys())
    secs = c["sections"][1]
    summary["_sections"] = [
        {"Y": s[1]["Y"][1],
         "palette": [p[1]["Name"][1] for p in s[1]["block_states"][1]["palette"][1]] if "block_states" in s[1] else None,
         "has_data": "data" in s[1].get("block_states", ("", {}))[1],
         "biome_palette_len": len(s[1]["biomes"][1]["palette"][1]) if "biomes" in s[1] else None,
         "keys": sorted(s[1].keys())}
        for s in secs]
    if "Heightmaps" in c:
        summary["_heightmaps"] = {k: f"long_array[{len(v[1])}]" for k, v in c["Heightmaps"][1].items()}
    summary["_block_entities"] = len(c["block_entities"][1]) if "block_entities" in c else None
    return summary


def main(argv):
    if len(argv) < 3:
        print(__doc__); return 2
    cmd = argv[1]
    if cmd == "level":
        name, root = read_dat(argv[2])
        print(json.dumps(plain(root), indent=1, default=str))
    elif cmd == "diff":
        fa, fb = flat(read_dat(argv[2])[1]), flat(read_dat(argv[3])[1])
        for k in sorted(set(fa) | set(fb)):
            if fa.get(k) != fb.get(k):
                print(f"{k:60} A={fa.get(k, '<absent>')}   B={fb.get(k, '<absent>')}")
    elif cmd == "region":
        raw = region_header(argv[2])
        ents = chunk_entries(raw)
        print(f"file bytes={len(raw)} sectors={len(raw)/SECTOR} chunks={len(ents)}")
        for e in ents[:20]:
            comp, ch = read_chunk(raw, e["x"], e["z"])
            print(e, "compression", comp, "DataVersion", ch[1].get("DataVersion", (0, None))[1], "Status", ch[1].get("Status", (0, None))[1])
    elif cmd == "chunk":
        raw = region_header(argv[2])
        cx, cz = int(argv[3]), int(argv[4])
        comp, ch = read_chunk(raw, cx, cz)
        if ch is None:
            print("chunk absent"); return 1
        print("compression type", comp)
        print(json.dumps(chunk_summary(ch), indent=1, default=str))
        if "--block" in argv:
            i = argv.index("--block")
            x, y, z = map(int, argv[i + 1:i + 4])
            print("block", (x, y, z), block_at(ch, x, y, z))
    elif cmd == "block":
        world, x, y, z = Path(argv[2]), int(argv[3]), int(argv[4]), int(argv[5])
        dim = argv[argv.index("--dimension") + 1] if "--dimension" in argv else "overworld"
        sub = {"overworld": "region", "nether": "DIM-1/region", "end": "DIM1/region"}[dim]
        cx, cz = x >> 4, z >> 4
        rf = world / sub / f"r.{cx >> 5}.{cz >> 5}.mca"
        comp, ch = read_chunk(region_header(rf), cx, cz)
        print(block_at(ch, x, y, z) if ch else "chunk absent")
    else:
        print(__doc__); return 2
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv))
