"""Headless Minecraft Java 1.21.1 boot, status and ping smoke test (CRU-7).

Starts a server in a fresh scratch directory OUTSIDE the repository, bound to loopback, waits for
the port, performs a real Java status exchange (Handshake 767 -> Status Request -> Status Response,
then Ping Request -> Pong Response), stops the server and reports each phase separately.

    # Mojang's pinned 1.21.1 server, through the CRU-5 runner's jar pins and cache
    python tools/baseline/smoke_status_1_21_1.py
    # A locally built Crucible binary
    python tools/baseline/smoke_status_1_21_1.py --server crucible --binary target/debug/pumpkin.exe
    # Any other command (started in the scratch directory; `--config-style` picks what is written there)
    python tools/baseline/smoke_status_1_21_1.py --server custom --config-style crucible -- <cmd> [args]

Scope: this observes boot, the status JSON and ping/pong only. It does not prove native data
provenance, login, registry synchronisation or gameplay.
"""

import argparse
import json
import os
from pathlib import Path
import random
import shutil
import socket
import struct
import subprocess
import sys
import tempfile
import time

HERE = Path(__file__).resolve().parent
REPO = HERE.parents[1]
FIXTURES = REPO / "crates" / "pumpkin-protocol" / "tests" / "fixtures" / "mc-1.21.1"

PROTOCOL = 767
VERSION_NAME = "1.21.1"
SCOPE = (
    "Observes only: server boot (port opens), the status JSON (version.name/protocol) and "
    "ping/pong over one loopback connection, plus process shutdown. It does NOT observe native "
    "data provenance, login, registry synchronisation, configuration, or any gameplay."
)
READY_MARKERS = {"vanilla": "Done (", "crucible": "Started server", "custom": None}  # log lines that follow the port opening

MAX_VARINT_BYTES = 5
MAX_FRAME = 1 << 20  # status packets are far smaller; the vanilla limit is 2 MiB
MAX_STRING_CHARS = 32767
MAX_STRING_BYTES = MAX_STRING_CHARS * 3
HANDSHAKE_ID, STATUS_REQUEST_ID, STATUS_RESPONSE_ID = 0x00, 0x00, 0x00
PING_REQUEST_ID, PONG_RESPONSE_ID = 0x01, 0x01
NEXT_STATE_STATUS = 1


class ProtocolError(Exception):
    pass


# ---------------------------------------------------------------- Java protocol framing

def encode_varint(value):
    value &= 0xFFFFFFFF
    out = bytearray()
    while True:
        if value & ~0x7F == 0:
            out.append(value)
            return bytes(out)
        out.append((value & 0x7F) | 0x80)
        value >>= 7


def encode_string(text):
    raw = text.encode("utf-8")
    if len(text) > MAX_STRING_CHARS or len(raw) > MAX_STRING_BYTES:
        raise ValueError("string too long")
    return encode_varint(len(raw)) + raw


def frame(packet_id, body=b""):
    payload = encode_varint(packet_id) + body
    return encode_varint(len(payload)) + payload


def handshake_body(host, port, protocol=PROTOCOL, next_state=NEXT_STATE_STATUS):
    return encode_varint(protocol) + encode_string(host) + struct.pack(">H", port) + encode_varint(next_state)


def recv_exact(sock, count, deadline):
    chunks, remaining = [], count
    while remaining:
        left = deadline - time.monotonic()
        if left <= 0:
            raise TimeoutError(f"timed out reading {count} bytes ({count - remaining} received)")
        sock.settimeout(left)
        data = sock.recv(remaining)
        if not data:
            raise ProtocolError(f"connection closed after {count - remaining} of {count} bytes")
        chunks.append(data)
        remaining -= len(data)
    return b"".join(chunks)


def read_varint_stream(sock, deadline):
    result = 0
    for shift in range(MAX_VARINT_BYTES):
        byte = recv_exact(sock, 1, deadline)[0]
        result |= (byte & 0x7F) << (7 * shift)
        if not byte & 0x80:
            return result
    raise ProtocolError("VarInt longer than 5 bytes")


def read_varint_bytes(data, pos):
    result = 0
    for shift in range(MAX_VARINT_BYTES):
        if pos >= len(data):
            raise ProtocolError("truncated VarInt")
        byte = data[pos]
        pos += 1
        result |= (byte & 0x7F) << (7 * shift)
        if not byte & 0x80:
            return result, pos
    raise ProtocolError("VarInt longer than 5 bytes")


def read_packet(sock, deadline):
    """Read one uncompressed frame; returns (packet_id, body)."""
    length = read_varint_stream(sock, deadline)
    if not 0 < length <= MAX_FRAME:
        raise ProtocolError(f"frame length {length} outside 1..{MAX_FRAME}")
    data = recv_exact(sock, length, deadline)
    packet_id, pos = read_varint_bytes(data, 0)
    return packet_id, data[pos:]


def read_string(body):
    length, pos = read_varint_bytes(body, 0)
    if length > MAX_STRING_BYTES or pos + length != len(body):
        raise ProtocolError(f"string length {length} does not match body ({len(body) - pos} bytes)")
    text = body[pos:].decode("utf-8")
    if len(text) > MAX_STRING_CHARS:
        raise ProtocolError("string exceeds 32767 characters")
    return text


def status_exchange(host, port, timeout, expect_name, expect_protocol, ping_after=None):
    """Handshake + status request on one connection. Returns (status result, connection state)."""
    deadline = time.monotonic() + timeout
    sock = socket.create_connection((host, port), timeout=timeout)
    try:
        sock.sendall(frame(HANDSHAKE_ID, handshake_body(host, port)) + frame(STATUS_REQUEST_ID))
        packet_id, body = read_packet(sock, deadline)
        if packet_id != STATUS_RESPONSE_ID:
            raise ProtocolError(f"expected status response id 0, got {packet_id}")
        raw = read_string(body)
        status = json.loads(raw)
        version = status.get("version") or {}
        observed = {
            "version_name": version.get("name"), "version_protocol": version.get("protocol"),
            "json_bytes": len(raw.encode("utf-8")), "json_keys": sorted(status),
            "players": status.get("players"),
            "description": status.get("description"),
        }
        problems = []
        if version.get("name") != expect_name:
            problems.append(f"version.name {version.get('name')!r} != {expect_name!r}")
        if version.get("protocol") != expect_protocol:
            problems.append(f"version.protocol {version.get('protocol')!r} != {expect_protocol!r}")
        ping = None
        if ping_after is not None:
            ping = ping_after(sock, deadline)
        return observed, problems, ping
    finally:
        sock.close()


def ping_exchange(sock, deadline):
    payload = random.SystemRandom().randint(-(1 << 63), (1 << 63) - 1)
    sock.sendall(frame(PING_REQUEST_ID, struct.pack(">q", payload)))
    packet_id, body = read_packet(sock, deadline)
    if packet_id != PONG_RESPONSE_ID or len(body) != 8:
        raise ProtocolError(f"expected pong id 1 with 8-byte body, got id {packet_id}, {len(body)} bytes")
    echoed = struct.unpack(">q", body)[0]
    return {"sent": payload, "received": echoed, "match": echoed == payload}


# ---------------------------------------------------------------- phases

class Report:
    def __init__(self):
        self.phases = {}

    def record(self, name, status, detail, started, ended=None, **extra):
        seconds = round((ended or time.monotonic()) - started, 3)
        self.phases[name] = {"status": status, "detail": detail, "seconds": seconds, **extra}
        print(f"[{status:7}] {name:16} {detail} ({self.phases[name]['seconds']}s)", flush=True)

    def skip(self, name, why):
        self.phases[name] = {"status": "SKIPPED", "detail": why, "seconds": 0.0}
        print(f"[SKIPPED] {name:16} {why}", flush=True)

    def failed(self):
        return any(p["status"] == "FAIL" for p in self.phases.values())


def free_port():
    with socket.socket() as s:
        s.bind(("127.0.0.1", 0))
        return s.getsockname()[1]


def kill_tree(proc):
    if proc.poll() is not None:
        return
    if os.name == "nt":
        subprocess.run(["taskkill", "/PID", str(proc.pid), "/T", "/F"], capture_output=True, timeout=30)
    else:
        import signal
        try:
            os.killpg(proc.pid, signal.SIGKILL)
        except ProcessLookupError:
            pass
    try:
        proc.wait(timeout=15)
    except subprocess.TimeoutExpired:
        proc.kill()


def java_version():
    try:
        out = subprocess.run(["java", "-version"], capture_output=True, text=True, timeout=30)
        return (out.stderr or out.stdout).strip().splitlines()[0]
    except (OSError, subprocess.SubprocessError, IndexError) as error:
        return f"unavailable ({error})"


def vanilla_properties(port, overrides):
    sys.path.insert(0, str(HERE))
    import run_vanilla_1_21_1 as runner
    props = dict(runner.PROPERTIES)
    props.update({
        "server-ip": "127.0.0.1", "server-port": str(port), "view-distance": "4",
        "simulation-distance": "4", "motd": "Crucible 1.21.1 smoke test", "enable-status": "true",
    })
    props.update(overrides)
    return "".join(f"{k}={v}\n" for k, v in props.items())


def crucible_config(port):
    # Keys follow crates/pumpkin-config (flattened `networking` tables). Unknown keys are ignored
    # by the server, so a wrong key shows up as a startup failure (port never opens), not silently.
    return (
        "[networking.java]\n"
        f'address = "127.0.0.1:{port}"\nonline_mode = false\nencryption = false\n\n'
        "[networking.query]\nenabled = false\n\n"
        "[networking.lan_broadcast]\nenabled = false\n\n"
        "[networking.bedrock]\nenabled = false\n"
    )


def check_encoder_fixture(report):
    started = time.monotonic()
    path = FIXTURES / "handshake_status.hex"
    if not path.is_file():
        return report.skip("encoder_fixture", f"{path.name} not present")
    # vanilla fixture: protocol 767, "localhost", port 25565, next state 1 (unframed: id + body)
    ours = (encode_varint(HANDSHAKE_ID) + handshake_body("localhost", 25565)).hex()
    want = path.read_text().strip()
    if ours == want:
        report.record("encoder_fixture", "PASS", f"handshake bytes equal Mojang-codec fixture ({want})", started)
    else:
        report.record("encoder_fixture", "FAIL", f"handshake {ours} != fixture {want}", started)


def wait_for_ready(proc, host, port, timeout, log_path, marker):
    """Port accepts connections and, when the server has one, its ready log line was printed.

    Vanilla opens the port before `Done`, and answers a status request in that window by closing
    the connection, so the port alone is not readiness.
    """
    deadline = time.monotonic() + timeout
    port_open = False
    while time.monotonic() < deadline:
        code = proc.poll()
        if code is not None:
            raise RuntimeError(f"server exited with code {code} before it was ready")
        if not port_open:
            try:
                with socket.create_connection((host, port), timeout=1):
                    port_open = True
            except OSError:
                pass
        if port_open:
            line = _find_line(log_path, marker) if marker else None
            if line or not marker:
                return line
        time.sleep(0.25)
    if not port_open:
        raise TimeoutError(f"port {host}:{port} did not accept connections within {timeout}s")
    raise TimeoutError(f"port open but ready line {marker!r} not logged within {timeout}s")


def _find_line(log_path, marker):
    try:
        for line in log_path.read_text(encoding="utf-8", errors="replace").splitlines():
            if marker in line:
                return line.strip()
    except OSError:
        pass
    return None


def log_error_lines(log_path):
    try:
        lines = log_path.read_text(encoding="utf-8", errors="replace").splitlines()
    except OSError:
        return []
    return [l.strip() for l in lines if any(t in l for t in ("ERROR", "FATAL", "Exception", "panicked"))][:20]


def stop_server(proc, timeout, stop_input="stop"):
    """Returns (status, detail). Always leaves no process behind."""
    if proc.poll() is not None:
        return "SKIPPED", f"process had already exited with code {proc.returncode}"
    started = time.monotonic()
    try:
        proc.stdin.write(f"{stop_input}\n".encode())
        proc.stdin.flush()
    except OSError as error:
        kill_tree(proc)
        return "FAIL", f"could not send '{stop_input}' on stdin ({error}); process tree killed"
    try:
        code = proc.wait(timeout=timeout)
    except subprocess.TimeoutExpired:
        kill_tree(proc)
        return "FAIL", f"did not exit within {timeout}s of '{stop_input}'; process tree force-killed"
    took = time.monotonic() - started
    if code == 0:
        return "PASS", f"exited with code 0 {took:.2f}s after '{stop_input}' on stdin"
    return "FAIL", f"exited with code {code} {took:.2f}s after '{stop_input}' on stdin"


def run(args):
    report = Report()
    root = Path(args.root).resolve()
    if root == REPO or REPO in root.parents:
        sys.exit("Refusing to use a scratch root inside the repository")
    root.mkdir(parents=True, exist_ok=True)
    scratch = Path(tempfile.mkdtemp(prefix=f"smoke-{int(time.time())}-", dir=root))
    log_path = scratch / "server.log"
    port = args.port or free_port()
    host = "127.0.0.1"
    info = {"server": args.server, "scratch": str(scratch), "port": port, "host": host,
            "java": java_version(), "expected": {"name": args.expect_name, "protocol": args.expect_protocol}}
    print(f"scratch: {scratch}\nport: {host}:{port}\njava: {info['java']}", flush=True)

    check_encoder_fixture(report)

    proc, log_handle, cmd = None, None, None
    try:
        started = time.monotonic()
        try:
            if args.server == "vanilla":
                sys.path.insert(0, str(HERE))
                import run_vanilla_1_21_1 as runner
                jarpins = runner.jarpins
                cache = jarpins.CACHE / jarpins.VERSION
                cache.mkdir(parents=True, exist_ok=True)
                jar = runner.verify_pins(cache)[0] if args.verify_remote_pins else jarpins.acquire(cache, None)
                info["jar_pin_check"] = "runner.verify_pins (remote)" if args.verify_remote_pins else "jar SHA-256 and size (local cache)"
                (scratch / "eula.txt").write_text("eula=true\n")
                (scratch / "server.properties").write_text(vanilla_properties(port, {}))
                cmd = ["java", "-Xmx2G", "-jar", str(jar), "nogui"]
                info["jar"] = str(jar)
            elif args.server == "crucible":
                binary = Path(args.binary or "")
                if not binary.is_file():
                    raise FileNotFoundError(f"--binary {args.binary!r} is not a file")
                (scratch / "pumpkin.toml").write_text(crucible_config(port))
                cmd = [str(binary.resolve())]
            else:
                if not args.command:
                    raise ValueError("custom mode needs a command after `--`")
                cmd = list(args.command)
                if args.config_style == "vanilla":
                    (scratch / "eula.txt").write_text("eula=true\n")
                    (scratch / "server.properties").write_text(vanilla_properties(port, {}))
                elif args.config_style == "crucible":
                    (scratch / "pumpkin.toml").write_text(crucible_config(port))
            info["command"] = cmd
            report.record("setup", "PASS", f"scratch prepared for {args.server}", started)
        except Exception as error:  # setup problems are reported, never raised past the report
            report.record("setup", "FAIL", f"{type(error).__name__}: {error}", started)
            cmd = None

        if cmd is None:
            for name in ("startup", "status", "ping"):
                report.skip(name, "setup failed")
        else:
            started = time.monotonic()
            log_handle = log_path.open("wb")
            popen_kwargs = {"creationflags": subprocess.CREATE_NEW_PROCESS_GROUP} if os.name == "nt" else {"start_new_session": True}
            try:
                proc = subprocess.Popen(cmd, cwd=scratch, stdin=subprocess.PIPE, stdout=log_handle,
                                        stderr=subprocess.STDOUT, **popen_kwargs)
                ready = wait_for_ready(proc, host, port, args.startup_timeout, log_path,
                                       args.ready_marker or READY_MARKERS[args.server])
                report.record("startup", "PASS", f"port open; ready line: {ready}" if ready else "port open (no ready marker configured)",
                              started, log_ready_line=ready)
                started_ok = True
            except Exception as error:
                report.record("startup", "FAIL", f"{type(error).__name__}: {error}", started)
                started_ok = False

            if not started_ok:
                report.skip("status", "startup failed")
                report.skip("ping", "startup failed")
            else:
                started = time.monotonic()
                holder = {}

                def ping_after(sock, deadline):
                    holder["status_done"] = time.monotonic()
                    return ping_exchange(sock, deadline)

                try:
                    observed, problems, ping = status_exchange(
                        host, port, args.io_timeout, args.expect_name, args.expect_protocol, ping_after)
                    status_end = holder["status_done"]
                    desc = (f"version.name={observed['version_name']!r} "
                            f"version.protocol={observed['version_protocol']!r}")
                    if problems:
                        report.record("status", "FAIL", "; ".join(problems) + f" ({desc})", started, status_end, observed=observed)
                    else:
                        report.record("status", "PASS", desc, started, status_end, observed=observed)
                    pstart = status_end
                    if ping["match"]:
                        report.record("ping", "PASS", f"pong echoed payload {ping['sent']}", pstart, **ping)
                    else:
                        report.record("ping", "FAIL", f"sent {ping['sent']} but pong carried {ping['received']}", pstart, **ping)
                except Exception as error:
                    detail = f"{type(error).__name__}: {error}"
                    if "status" not in report.phases:
                        report.record("status", "FAIL", detail, started)
                        report.skip("ping", "status exchange failed")
                    else:
                        report.record("ping", "FAIL", detail, started)
    finally:
        started = time.monotonic()
        if proc is None:
            report.skip("shutdown", "server was never started")
        else:
            try:
                status, detail = stop_server(proc, args.shutdown_timeout)
            finally:
                kill_tree(proc)
            report.record("shutdown", status, detail, started, exit_code=proc.returncode)
        if log_handle:
            log_handle.close()

    errors = log_error_lines(log_path)
    failed = report.failed()
    result = {
        "result": "FAIL" if failed else "PASS",
        "scope": SCOPE,
        "info": info,
        "phases": report.phases,
        "log_error_lines": errors,
        "log": str(log_path),
    }
    scratch_kept = failed or args.keep
    result["scratch_kept"] = scratch_kept
    report_path = Path(args.report) if args.report else root / "last-smoke-report.json"
    report_path.parent.mkdir(parents=True, exist_ok=True)
    report_path.write_text(json.dumps(result, indent=2, default=str), encoding="utf-8")
    print(f"\nRESULT: {result['result']}\nscope: {SCOPE}\nreport: {report_path}")
    if errors:
        print(f"{len(errors)} ERROR/Exception log line(s) (informational), first: {errors[0]}")
    if scratch_kept:
        print(f"scratch and logs kept: {scratch}")
    else:
        shutil.rmtree(scratch, ignore_errors=True)
    return 1 if failed else 0


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--server", choices=("vanilla", "crucible", "custom"), default="vanilla")
    ap.add_argument("--binary", help="Crucible binary for --server crucible")
    ap.add_argument("--config-style", choices=("vanilla", "crucible", "none"), default="none",
                    help="config written into the scratch dir for --server custom")
    ap.add_argument("--port", type=int, default=0, help="loopback port (default: a free one)")
    ap.add_argument("--startup-timeout", type=float, default=120.0)
    ap.add_argument("--shutdown-timeout", type=float, default=60.0)
    ap.add_argument("--io-timeout", type=float, default=10.0, help="whole status+ping exchange")
    ap.add_argument("--ready-marker", help="log substring that signals readiness (custom mode; defaults per server)")
    ap.add_argument("--expect-name", default=VERSION_NAME)
    ap.add_argument("--expect-protocol", type=int, default=PROTOCOL)
    ap.add_argument("--verify-remote-pins", action="store_true",
                    help="vanilla: also run the CRU-5 runner's full pin check against Mojang's manifest and mappings "
                         "(default: verify the cached jar's SHA-256 and size only)")
    ap.add_argument("--root", default=str(Path(os.environ.get("LOCALAPPDATA", Path.home() / ".cache")) / "Crucible" / "smoke"))
    ap.add_argument("--report", help="JSON report path (default: <root>/last-smoke-report.json)")
    ap.add_argument("--keep", action="store_true", help="keep the scratch dir after a passing run")
    ap.add_argument("command", nargs="*", help="server command for --server custom (after `--`)")
    sys.exit(run(ap.parse_args()))


if __name__ == "__main__":
    main()
