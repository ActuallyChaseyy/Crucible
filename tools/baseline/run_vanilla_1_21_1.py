"""Reproduce the CRU-5 vanilla Minecraft 1.21.1 reference run.

Pins (jar, mappings, version JSON) are verified, version constants are read from the inner
server jar, then a dedicated server is started in a fresh directory OUTSIDE the repository,
stopped through stdin, and restarted on the same world. Mojang artifacts are cached under
%LOCALAPPDATA%/Crucible and never written into the repository.

    python tools/baseline/run_vanilla_1_21_1.py [--runs 2] [--root DIR]
"""

import argparse
import gzip
import hashlib
import io
import json
import os
from pathlib import Path
import re
import shutil
import struct
import subprocess
import sys
import threading
import time
import urllib.request
import zipfile

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "pumpkin-codegen"))
import stage_1_21_1 as jarpins  # noqa: E402  (reuses the server jar URL, SHA-256, size and cache)
from block_report import (  # noqa: E402
    MAPPINGS_SHA1, MAPPINGS_SHA256, MAPPINGS_SIZE, acquire_mappings,
)

SEED = "1211001"
MANIFEST_URL = "https://piston-meta.mojang.com/mc/game/version_manifest_v2.json"
VERSION_JSON_SHA1 = "eafaa9495030e6a333c5e815cd0973fefc9fd849"
SERVER_JAR_SHA1 = "59353fb40c36d304f2035d51e7d6e6baa98dc05c"
EXPECTED_VERSION = {
    "id": "1.21.1", "world_version": 3955, "protocol_version": 767,
    "pack_version": {"resource": 34, "data": 48}, "java_version": 21,
}
# Everything that influences generation or reload is fixed here; recorded in the doc.
PROPERTIES = {
    "level-seed": SEED, "level-name": "world", "level-type": "minecraft:normal",
    "generate-structures": "true", "gamemode": "survival", "difficulty": "normal",
    "online-mode": "false", "server-port": "25599", "max-players": "2",
    "view-distance": "10", "simulation-distance": "10", "spawn-protection": "16",
    "enable-rcon": "false", "enable-query": "false", "enable-command-block": "false",
    "motd": "Crucible vanilla 1.21.1 reference", "white-list": "false",
}
DONE = re.compile(r"Done \(([\d.]+)s\)! For help")


def sha(data, algo):
    return hashlib.new(algo, data).hexdigest()


def verify_pins(cache):
    jar = jarpins.acquire(cache, None)
    data = jar.read_bytes()
    assert len(data) == jarpins.SIZE and sha(data, "sha256") == jarpins.SHA256
    assert sha(data, "sha1") == SERVER_JAR_SHA1
    mappings = acquire_mappings(cache)
    m = mappings.read_bytes()
    assert (len(m), sha(m, "sha1"), sha(m, "sha256")) == (MAPPINGS_SIZE, MAPPINGS_SHA1, MAPPINGS_SHA256)
    with urllib.request.urlopen(MANIFEST_URL, timeout=60) as r:
        entry = next(v for v in json.load(r)["versions"] if v["id"] == "1.21.1")
    assert entry["sha1"] == VERSION_JSON_SHA1, entry
    with urllib.request.urlopen(entry["url"], timeout=60) as r:
        vj = r.read()
    assert sha(vj, "sha1") == VERSION_JSON_SHA1
    dl = json.loads(vj)["downloads"]
    assert dl["server"]["sha1"] == SERVER_JAR_SHA1 and dl["server"]["size"] == jarpins.SIZE
    assert dl["server_mappings"]["sha1"] == MAPPINGS_SHA1 and dl["server_mappings"]["size"] == MAPPINGS_SIZE
    with zipfile.ZipFile(jar) as bundler:
        inner = bundler.read("META-INF/versions/1.21.1/server-1.21.1.jar")
    with zipfile.ZipFile(io.BytesIO(inner)) as server:
        version = json.loads(server.read("version.json"))
    for key, want in EXPECTED_VERSION.items():
        assert version[key] == want, (key, version[key], want)
    print("pins ok; version.json:", json.dumps(version))
    return jar, version


def read_nbt(raw):
    """Minimal NBT reader (enough for level.dat); returns the root compound."""
    buf, pos = io.BytesIO(raw), 0

    def take(n):
        b = buf.read(n)
        if len(b) != n:
            raise ValueError("truncated NBT")
        return b

    def string():
        return take(struct.unpack(">H", take(2))[0]).decode("utf-8", "replace")

    def payload(t):
        if t == 1: return struct.unpack(">b", take(1))[0]
        if t == 2: return struct.unpack(">h", take(2))[0]
        if t == 3: return struct.unpack(">i", take(4))[0]
        if t == 4: return struct.unpack(">q", take(8))[0]
        if t == 5: return struct.unpack(">f", take(4))[0]
        if t == 6: return struct.unpack(">d", take(8))[0]
        if t == 7: return list(take(struct.unpack(">i", take(4))[0]))
        if t == 8: return string()
        if t == 9:
            et, n = take(1)[0], struct.unpack(">i", take(4))[0]
            return [payload(et) for _ in range(n)]
        if t == 10:
            out = {}
            while (ct := take(1)[0]) != 0:
                name = string()
                out[name] = payload(ct)
            return out
        if t == 11: return list(struct.unpack(f">{(n := struct.unpack('>i', take(4))[0])}i", take(4 * n)))
        if t == 12: return list(struct.unpack(f">{(n := struct.unpack('>i', take(4))[0])}q", take(8 * n)))
        raise ValueError(f"bad tag {t}")

    assert take(1)[0] == 10
    string()
    return payload(10)


def level_summary(world):
    raw = gzip.decompress((world / "level.dat").read_bytes())
    data = read_nbt(raw)["Data"]
    gen = data["WorldGenSettings"]
    regions = {}
    for p in sorted(world.rglob("r.*.mca")):
        regions[p.relative_to(world).as_posix()] = [p.stat().st_size, sha(p.read_bytes(), "sha256")[:16]]
    return {
        "spawn": [data["SpawnX"], data["SpawnY"], data["SpawnZ"]], "seed": gen["seed"],
        "DataVersion": data["DataVersion"], "Version": data["Version"]["Name"],
        "Time": data["Time"], "DayTime": data["DayTime"], "regions": regions,
    }


def run_server(jar, root, name, timeout=300):
    """Start, wait for Done, send stop, return (log lines, done seconds, exit code)."""
    cmd = ["java", "-Xmx2G", "-jar", str(jar), "nogui"]
    proc = subprocess.Popen(cmd, cwd=root, stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                            stderr=subprocess.STDOUT, text=True, encoding="utf-8", errors="replace")
    lines, done = [], threading.Event()

    def pump():
        for line in proc.stdout:
            lines.append(line.rstrip())
            if DONE.search(line):
                done.set()

    threading.Thread(target=pump, daemon=True).start()
    try:
        if not done.wait(timeout):
            raise TimeoutError(f"{name}: no Done line within {timeout}s")
        proc.stdin.write("stop\n")
        proc.stdin.flush()
        code = proc.wait(timeout=120)
    finally:
        if proc.poll() is None:
            proc.kill()
            proc.wait()
    (root / f"{name}.log").write_text("\n".join(lines) + "\n", encoding="utf-8")
    secs = next(float(m.group(1)) for l in lines if (m := DONE.search(l)))
    return lines, secs, code


def main():
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument("--runs", type=int, default=2, help="clean runs; each does start, stop, restart")
    ap.add_argument("--root", type=Path, default=Path(os.environ.get("LOCALAPPDATA", Path.home() / ".cache")) / "Crucible" / "baseline")
    args = ap.parse_args()
    cache = jarpins.CACHE / jarpins.VERSION
    cache.mkdir(parents=True, exist_ok=True)
    jar, _ = verify_pins(cache)
    repo = Path(__file__).resolve().parents[2]
    summaries = []
    for n in range(1, args.runs + 1):
        root = args.root / f"run-{int(time.time())}-{n}"
        if repo in root.resolve().parents:
            sys.exit("Refusing to run inside the repository")
        root.mkdir(parents=True)
        (root / "eula.txt").write_text("eula=true\n")
        (root / "server.properties").write_text("".join(f"{k}={v}\n" for k, v in PROPERTIES.items()))
        shutil.copy(jar, root / "server.jar")
        result = {"dir": str(root)}
        for phase in ("first", "restart"):
            lines, secs, code = run_server(root / "server.jar", root, phase)
            result[phase] = {
                "done_seconds": secs, "exit": code,
                "errors": [l for l in lines if re.search(r"\b(ERROR|FATAL|Exception)\b", l)],
                "level": level_summary(root / "world"),
            }
            print(f"run {n} {phase}: Done in {secs}s exit {code} spawn {result[phase]['level']['spawn']}")
        first, again = result["first"]["level"], result["restart"]["level"]
        result["restart_reloaded"] = (
            first["spawn"] == again["spawn"] and first["seed"] == again["seed"]
            and again["Time"] > first["Time"]
        )
        summaries.append(result)
    a, b = (s["first"]["level"] for s in summaries[:2]) if len(summaries) > 1 else (None, None)
    if a:
        print("repeatable spawn/seed:", a["spawn"] == b["spawn"] and a["seed"] == b["seed"])
        print("repeatable region set:", sorted(a["regions"]) == sorted(b["regions"]))
        print("identical region bytes:", a["regions"] == b["regions"])
    out = args.root / "last-summary.json"
    out.write_text(json.dumps(summaries, indent=2))
    print("summary:", out)


if __name__ == "__main__":
    main()
