"""Prepare verified Minecraft 1.21.1 inputs without replacing the active assets."""

import argparse
import hashlib
import io
import json
import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import urllib.request
import zipfile

from block_report import stage_blocks
from item_report import adapt_item_report_files

VERSION = "1.21.1"
URL = "https://piston-data.mojang.com/v1/objects/59353fb40c36d304f2035d51e7d6e6baa98dc05c/server.jar"
SHA256 = "e3bc55693e93cda0188f2e60aea28113fc647c5e85a15fa3d1b347349231b4bb"
SIZE = 51627615
CACHE = Path(os.environ.get("LOCALAPPDATA") or os.environ.get("XDG_CACHE_HOME") or Path.home() / ".cache") / "Crucible" / "vanilla"


def acquire(cache, local):
    jar = cache / f"{SHA256}.jar"
    if local is None and jar.is_file():
        with jar.open("rb") as stream:
            if hashlib.file_digest(stream, "sha256").hexdigest() == SHA256:
                return jar
    with tempfile.TemporaryDirectory(dir=cache) as temp:
        candidate = Path(temp) / "server.jar"
        with local.open("rb") if local else urllib.request.urlopen(URL, timeout=60) as src:
            data = src.read(SIZE + 1)
        if len(data) != SIZE or hashlib.sha256(data).hexdigest() != SHA256:
            raise ValueError(f"Expected Mojang's Minecraft {VERSION} server bundler")
        candidate.write_bytes(data)
        candidate.replace(jar)
    return jar


def stage(jar, output, cache):
    # Only the verified jar is cached. Never merge data from two extractions.
    with zipfile.ZipFile(jar) as bundler:
        inner = bundler.read(f"META-INF/versions/{VERSION}/server-{VERSION}.jar")
    with zipfile.ZipFile(io.BytesIO(inner)) as server:
        version = json.loads(server.read("version.json"))
        files = (name for name in server.namelist() if name.startswith("data/"))
        server.extractall(output / "datapack", files)
    packs = version.pop("pack_version")
    version["series"] = version.pop("series_id")
    for kind in ("data", "resource"):
        version[f"{kind}_pack_major"] = packs[kind]
        version[f"{kind}_pack_minor"] = 0
    (output / "game_version.json").write_text(
        json.dumps(version, sort_keys=True), encoding="utf-8"
    )
    with tempfile.TemporaryDirectory() as work:
        subprocess.run(
            ["java", "-DbundlerMainClass=net.minecraft.data.Main", "-jar", jar, "--reports"],
            cwd=work, check=True,
        )
        shutil.move(Path(work) / "generated/reports", output / "reports")
        server = Path(work) / "versions" / VERSION / f"server-{VERSION}.jar"
        libraries = sorted((Path(work) / "libraries").rglob("*.jar"))
        classpath = os.pathsep.join(map(str, [server, *libraries]))
        subprocess.run(
            ["java", "-cp", classpath, Path(__file__).with_name("Item1211.java"), output],
            cwd=work, check=True,
        )
        adapt_item_report_files(
            output / "reports",
            output / "items.json",
            runtime_path=output / "item_runtime.json",
        )
        subprocess.run(
            ["java", "-cp", classpath, Path(__file__).with_name("Extract1211.java"), output],
            cwd=work, check=True,
        )
        stage_blocks(classpath, Path(work), output, cache)
        subprocess.run(
            ["java", "-cp", classpath, Path(__file__).with_name("Entity1211.java"), output],
            cwd=work, check=True,
        )


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("output", type=Path, help="New directory for the staged assets")
    parser.add_argument("--server-jar", type=Path, help="Local Mojang bundler for offline use")
    args = parser.parse_args()
    output = args.output.absolute()
    if output.exists() or output.is_symlink():
        parser.error("Choose a new output directory to avoid mixing existing assets")
    cache = CACHE / VERSION
    cache.mkdir(parents=True, exist_ok=True)
    jar = acquire(cache, args.server_jar)
    output.parent.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(dir=output.parent) as temp:
        staged = Path(temp) / "assets"
        staged.mkdir()
        stage(jar, staged, cache)
        staged.rename(output)


if __name__ == "__main__":
    main()
