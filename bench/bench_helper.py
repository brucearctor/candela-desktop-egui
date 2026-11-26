#!/usr/bin/env python3
"""Measurement primitives for bench.sh.

Everything that needs the clock, /proc, the Hyprland event socket or /dev/uinput
lives here so the shell script stays readable. Each mode prints exactly one JSON
object on stdout and exits non-zero only when the measurement itself failed.

Modes:
  env                          environment fingerprint
  size <binary>                binary and (Flutter) bundle size
  coldstart <binary> <config> <socket> [-- args...]
  launch <binary> <config> <socket> <pidfile> [-- args...]
  window <pid>                 a window's Hyprland metadata
  render <pid> <png>           capture the window and check it drew content
  rss <pid> <samples> <ms>     VmRSS samples
  idlecpu <pid> <ms> <ms>      CPU over a fixed idle window
  scroll <pid> <notches> <ms> <outdir>
  restore <address|-> <x> <y>
  report <workdir>             merge the JSON files and write results.{json,md}
"""

import glob
import hashlib
import json
import os
import select
import signal
import socket
import statistics
import struct
import subprocess
import sys
import time

# --------------------------------------------------------------------------
# Hyprland helpers. 0.56 moved `hyprctl dispatch` to a Lua API; the legacy
# string form is kept as a fallback for older compositors.

def hypr(*args):
    return subprocess.run(["hyprctl", *args], capture_output=True, text=True)


def hypr_clients():
    r = hypr("clients", "-j")
    if r.returncode != 0:
        return []
    try:
        return json.loads(r.stdout)
    except json.JSONDecodeError:
        return []


def hypr_focus(address):
    expr = 'hl.dsp.focus({window="address:%s"})' % address
    if hypr("dispatch", expr).returncode == 0:
        return True
    return hypr("dispatch", "focuswindow", "address:" + address).returncode == 0


def hypr_cursor(x, y):
    expr = "hl.dsp.cursor.move({x=%d,y=%d})" % (x, y)
    if hypr("dispatch", expr).returncode == 0:
        return True
    return hypr("dispatch", "movecursor", str(x), str(y)).returncode == 0


def hypr_cursorpos():
    r = hypr("cursorpos")
    try:
        x, y = r.stdout.strip().split(",")
        return int(float(x)), int(float(y))
    except ValueError:
        return None


def active_address():
    r = hypr("activewindow", "-j")
    try:
        return json.loads(r.stdout).get("address") or None
    except (json.JSONDecodeError, AttributeError):
        return None


def window_for_pid(pid, timeout=5.0, mapped_only=True):
    deadline = time.time() + timeout
    while time.time() < deadline:
        for c in hypr_clients():
            if c.get("pid") == pid and (not mapped_only or c.get("mapped")):
                return c
        time.sleep(0.02)
    return None


def window_for_address(address, timeout=2.0):
    deadline = time.time() + timeout
    while time.time() < deadline:
        for c in hypr_clients():
            if c.get("address") == address:
                return c
        time.sleep(0.02)
    return None


def norm_address(address):
    # Hyprland's socket2 events print the address without the 0x prefix that
    # `hyprctl clients -j` uses.
    address = address.strip()
    return address if address.startswith("0x") else "0x" + address


def event_socket_path():
    base = os.environ.get("XDG_RUNTIME_DIR") or "/run/user/%d" % os.getuid()
    sig = os.environ.get("HYPRLAND_INSTANCE_SIGNATURE")
    candidates = []
    if sig:
        candidates.append(os.path.join(base, "hypr", sig, ".socket2.sock"))
    candidates += glob.glob(os.path.join(base, "hypr", "*", ".socket2.sock"))
    for path in candidates:
        if os.path.exists(path):
            return path
    return None


# --------------------------------------------------------------------------
# /proc

def cpu_ticks(pid):
    with open("/proc/%d/stat" % pid, "r") as f:
        data = f.read()
    # comm can contain spaces and parentheses; fields resume after the last ')'.
    rest = data[data.rfind(")") + 2:].split()
    return int(rest[11]) + int(rest[12])  # utime + stime


def rss_kib(pid):
    with open("/proc/%d/status" % pid, "r") as f:
        for line in f:
            if line.startswith("VmRSS:"):
                return int(line.split()[1])
    return None


def proc_info(pid):
    info = {"pid": pid, "rss_kib": rss_kib(pid)}
    try:
        with open("/proc/%d/cmdline" % pid, "rb") as f:
            info["cmdline"] = f.read().replace(b"\0", b" ").decode(errors="replace").strip()
    except OSError:
        pass
    return info


# --------------------------------------------------------------------------
# uinput wheel. GPUI ignores low-resolution REL_WHEEL on this stack; the
# high-resolution event (REL_WHEEL_HI_RES, code 11) is what it acts on, so each
# notch sends both, the way a real touchpad/wheel does.

UI_SET_EVBIT = 0x40045564
UI_SET_RELBIT = 0x40045566
UI_SET_KEYBIT = 0x40045565
UI_DEV_SETUP = 0x405C5503
UI_DEV_CREATE = 0x5501
UI_DEV_DESTROY = 0x5502
EV_SYN, EV_KEY, EV_REL = 0x00, 0x01, 0x02
REL_X, REL_Y, REL_WHEEL, REL_WHEEL_HI_RES = 0, 1, 8, 11
BTN_LEFT = 0x110


class Wheel:
    def __init__(self, name="candela-bench-mouse"):
        import fcntl
        self.fd = os.open("/dev/uinput", os.O_WRONLY | os.O_NONBLOCK)
        fcntl.ioctl(self.fd, UI_SET_EVBIT, EV_REL)
        fcntl.ioctl(self.fd, UI_SET_EVBIT, EV_SYN)
        fcntl.ioctl(self.fd, UI_SET_EVBIT, EV_KEY)
        fcntl.ioctl(self.fd, UI_SET_KEYBIT, BTN_LEFT)
        for bit in (REL_X, REL_Y, REL_WHEEL, REL_WHEEL_HI_RES):
            fcntl.ioctl(self.fd, UI_SET_RELBIT, bit)
        setup = struct.pack("HHHH80sI", 3, 0x1234, 0x5678, 1, name.encode()[:79], 0)
        fcntl.ioctl(self.fd, UI_DEV_SETUP, setup)
        fcntl.ioctl(self.fd, UI_DEV_CREATE)
        time.sleep(0.5)  # let libinput/Hyprland enumerate it

    def _write(self, kind, code, value):
        os.write(self.fd, struct.pack("qqHHi", 0, 0, kind, code, value))

    def nudge(self):
        # A programmatic hyprctl cursor warp does not deliver wl_pointer.motion,
        # so the surface under the cursor never becomes the pointer focus and
        # the compositor drops wheel events. Two real one-pixel motions (net
        # zero) fix that without visibly moving the cursor.
        self._write(EV_REL, REL_X, 2)
        self._write(EV_SYN, 0, 0)
        time.sleep(0.03)
        self._write(EV_REL, REL_X, -2)
        self._write(EV_SYN, 0, 0)
        time.sleep(0.03)

    def notch(self, direction=1):
        # Positive REL_WHEEL scrolls up (content moves down), as wl_pointer.axis
        # does; -1 is the "PageDown" direction.
        self._write(EV_REL, REL_WHEEL_HI_RES, 120 * direction)
        self._write(EV_REL, REL_WHEEL, direction)
        self._write(EV_SYN, 0, 0)

    def close(self):
        try:
            import fcntl
            fcntl.ioctl(self.fd, UI_DEV_DESTROY)
        finally:
            os.close(self.fd)


# --------------------------------------------------------------------------
# ImageMagick wrapper

def image_stats(path):
    out = {"path": path}
    try:
        r = subprocess.run(["identify", "-format", "%w %h %[fx:standard_deviation] %[fx:mean]",
                            path], capture_output=True, text=True)
        if r.returncode == 0:
            w, h, sd, mean = r.stdout.split()
            out.update(width=int(w), height=int(h),
                       stddev=float(sd), mean=float(mean))
    except (OSError, ValueError):
        pass
    return out


def image_diff(a, b):
    # `compare -metric AE` writes the count to stderr; the destination file is
    # a throwaway diff image.
    tmp = b + ".diff.png"
    try:
        r = subprocess.run(["compare", "-metric", "AE", a, b, tmp],
                           capture_output=True, text=True)
        raw = (r.stderr or "").strip().split()[0]
        changed = int(float(raw))
    except (OSError, ValueError, IndexError):
        changed = None
    finally:
        if os.path.exists(tmp):
            os.unlink(tmp)
    return changed


# --------------------------------------------------------------------------
# Modes

def cmd_env(argv):
    out = {
        "label": argv[0] if len(argv) > 0 else None,
        "app_source": argv[1] if len(argv) > 1 else None,
        "app_run": argv[2] if len(argv) > 2 else None,
        "date": time.strftime("%Y-%m-%dT%H:%M:%S%z"),
        "uname": " ".join(os.uname()),
        "nproc": os.cpu_count(),
        "loadavg": os.getloadavg(),
        "session": os.environ.get("XDG_SESSION_TYPE"),
        "wayland_display": os.environ.get("WAYLAND_DISPLAY"),
        "xdg_runtime_dir": os.environ.get("XDG_RUNTIME_DIR"),
    }
    try:
        with open("/proc/meminfo") as f:
            for line in f:
                if line.startswith("MemTotal:"):
                    out["mem_total_mib"] = round(int(line.split()[1]) / 1024, 1)
                    break
    except OSError:
        pass
    r = hypr("version")
    out["hyprland"] = r.stdout.splitlines()[0] if r.stdout else None
    try:
        monitors = json.loads(hypr("monitors", "-j").stdout)
        out["monitors"] = [{"name": m["name"], "width": m["width"], "height": m["height"],
                            "scale": m.get("scale"), "refresh": m.get("refreshRate")}
                           for m in monitors]
    except (json.JSONDecodeError, KeyError):
        pass
    es = event_socket_path()
    out["event_socket"] = es
    out["clock_ticks_per_sec"] = os.sysconf("SC_CLK_TCK")
    out["live_instances"] = []
    for entry in os.listdir("/proc"):
        if not entry.isdigit():
            continue
        pid = int(entry)
        try:
            exe = os.path.basename(os.readlink("/proc/%d/exe" % pid))
        except OSError:
            continue
        if exe not in ("candela-desktop", "candela-bench-app"):
            continue
        info = proc_info(pid)
        info["exe"] = exe
        info["mib"] = round(info["rss_kib"] / 1024, 1) if info["rss_kib"] else None
        info.pop("rss_kib", None)
        out["live_instances"].append(info)
    return out


def cmd_size(argv):
    binary = os.path.realpath(argv[0])
    st = os.stat(binary)
    file_desc = ""
    try:
        file_desc = subprocess.run(["file", "-b", binary], capture_output=True,
                                   text=True).stdout.strip()
    except OSError:
        pass
    digest = hashlib.sha256()
    try:
        with open(binary, "rb") as f:
            for chunk in iter(lambda: f.read(8 * 1024 * 1024), b""):
                digest.update(chunk)
    except OSError:
        pass
    out = {
        "path": binary,
        "bytes": st.st_size,
        "mib": round(st.st_size / (1024 * 1024), 1),
        "sha256": digest.hexdigest(),
        "mtime": time.strftime("%Y-%m-%dT%H:%M:%S", time.localtime(st.st_mtime)),
        "file": file_desc,
        "stripped": "not stripped" not in file_desc,
        "debug_info": "debug_info" in file_desc,
        "bundle_bytes": None,
        "bundle_mib": None,
        "bundle_files": None,
    }
    parent = os.path.dirname(binary)
    # A Flutter Linux bundle puts the executable next to data/ and lib/.
    if os.path.isdir(os.path.join(parent, "data")) or os.path.isdir(os.path.join(parent, "lib")):
        total = 0
        count = 0
        for root, _dirs, files in os.walk(parent):
            for name in files:
                try:
                    total += os.path.getsize(os.path.join(root, name))
                    count += 1
                except OSError:
                    pass
        out.update(bundle_bytes=total, bundle_mib=round(total / (1024 * 1024), 1),
                   bundle_files=count)
    return out


def spawn_app(binary, app_args, env):
    log_path = env.get("BENCH_LOG", "/dev/null")
    return subprocess.Popen([binary, *app_args], env=env,
                            stdout=open(log_path, "wb"), stderr=subprocess.STDOUT,
                            start_new_session=True)


def app_env(config, socket_path):
    env = dict(os.environ)
    if config:
        env["CANDELA_CONFIG"] = config
    if socket_path:
        env["CANDELA_INSTANCE_SOCKET"] = socket_path
    return env


def kill_group(proc, grace=3.0):
    if proc.poll() is not None:
        return
    try:
        os.killpg(proc.pid, signal.SIGTERM)
    except ProcessLookupError:
        return
    deadline = time.time() + grace
    while time.time() < deadline:
        if proc.poll() is not None:
            return
        time.sleep(0.02)
    try:
        os.killpg(proc.pid, signal.SIGKILL)
    except ProcessLookupError:
        pass
    try:
        proc.wait(timeout=1.0)
    except subprocess.TimeoutExpired:
        pass


def cmd_coldstart(argv):
    idx = argv.index("--") if "--" in argv else len(argv)
    binary, config, sockpath = argv[0], argv[1], argv[2]
    app_args = argv[idx + 1:] if idx < len(argv) else []
    timeout = 30.0
    env = app_env(config, sockpath)
    env["BENCH_LOG"] = os.path.join(os.path.dirname(sockpath), "coldstart-app.log")
    if sockpath and os.path.exists(sockpath):
        try:
            os.unlink(sockpath)
        except OSError:
            pass

    existing = {c["address"] for c in hypr_clients()}
    listener = None
    es = event_socket_path()
    if es:
        try:
            listener = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
            listener.connect(es)
            listener.setblocking(False)
        except OSError:
            listener = None

    t0 = time.time_ns()
    proc = spawn_app(binary, app_args, env)
    addr, mapped_ns, method, client = None, None, None, None
    buf = b""
    seen = set()
    deadline = time.time() + timeout

    if listener:
        event_deadline = min(deadline, time.time() + 8.0)
        while time.time() < event_deadline and addr is None:
            if proc.poll() is not None:
                break
            try:
                ready, _, _ = select.select([listener], [], [], 0.005)
            except OSError:
                break
            if not ready:
                continue
            try:
                data = listener.recv(65536)
            except (BlockingIOError, InterruptedError):
                continue
            if not data:
                break
            buf += data
            while b"\n" in buf and addr is None:
                line, buf = buf.split(b"\n", 1)
                text = line.decode("utf-8", "replace")
                if not text.startswith("openwindow>>"):
                    continue
                fields = text.split(">>", 1)[1].split(",")
                if not fields or not fields[0]:
                    continue
                address = norm_address(fields[0])
                if address in existing or address in seen:
                    continue
                seen.add(address)
                candidate = window_for_address(address, timeout=1.0)
                if candidate and candidate.get("pid") == proc.pid:
                    addr, mapped_ns, method, client = address, time.time_ns(), \
                        "hyprland-openwindow-event", candidate
        if listener:
            listener.close()

    if addr is None:
        method = "hyprctl-poll-20ms"
        while time.time() < deadline:
            if proc.poll() is not None:
                break
            for c in hypr_clients():
                if c.get("pid") == proc.pid and c.get("mapped"):
                    addr, mapped_ns, client = c["address"], time.time_ns(), c
                    break
            if addr:
                break
            time.sleep(0.02)

    log_tail = ""
    log_path = env["BENCH_LOG"]
    try:
        with open(log_path, "r", errors="replace") as f:
            log_tail = "".join(f.readlines()[-5:]).strip()
    except OSError:
        pass

    out = {
        "ok": bool(addr and mapped_ns),
        "pid": proc.pid,
        "started_ns": t0,
        "mapped_ns": mapped_ns,
        "ms": round((mapped_ns - t0) / 1e6, 1) if mapped_ns else None,
        "method": method,
        "address": addr,
        "title": client.get("title") if client else None,
        "size": client.get("size") if client else None,
        "workspace": client.get("workspace", {}).get("name") if client else None,
        "exit_code": proc.poll(),
        "log_tail": log_tail,
    }
    kill_group(proc)
    return out


def cmd_launch(argv):
    idx = argv.index("--") if "--" in argv else len(argv)
    binary, config, sockpath, pidfile = argv[0], argv[1], argv[2], argv[3]
    app_args = argv[idx + 1:] if idx < len(argv) else []
    env = app_env(config, sockpath)
    env["BENCH_LOG"] = os.path.join(os.path.dirname(sockpath), "bench-app.log")
    if sockpath and os.path.exists(sockpath):
        try:
            os.unlink(sockpath)
        except OSError:
            pass
    existing = {c["address"] for c in hypr_clients()}
    t0 = time.time_ns()
    proc = spawn_app(binary, app_args, env)
    client = None
    deadline = time.time() + 30.0
    while time.time() < deadline:
        if proc.poll() is not None:
            break
        for c in hypr_clients():
            if c.get("pid") == proc.pid and c.get("mapped") and c.get("address") not in existing:
                client = c
                break
        if client:
            break
        time.sleep(0.02)
    if not client:
        kill_group(proc)
        log = ""
        try:
            with open(env["BENCH_LOG"], errors="replace") as f:
                log = f.read()[-800:]
        except OSError:
            pass
        return {"ok": False, "pid": proc.pid, "error": "window never mapped",
                "exit_code": proc.poll(), "log_tail": log}
    with open(pidfile, "w") as f:
        f.write(str(proc.pid))
    return {"ok": True, "pid": proc.pid, "address": client["address"],
            "ms": round((time.time_ns() - t0) / 1e6, 1),
            "title": client.get("title"), "size": client.get("size")}


def grim_geometry(client):
    x, y = client["at"]
    w, h = client["size"]
    return "%d,%d %dx%d" % (x, y, w, h)


def cmd_window(argv):
    client = window_for_pid(int(argv[0]), timeout=5.0)
    return client or {"ok": False, "error": "no mapped window for pid"}


def cmd_render(argv):
    pid, out_png = int(argv[0]), argv[1]
    client = window_for_pid(pid)
    if not client:
        return {"ok": False, "error": "no window"}
    geo = grim_geometry(client)
    r = subprocess.run(["grim", "-g", geo, out_png], capture_output=True, text=True)
    stats = image_stats(out_png)
    stats.update(ok=r.returncode == 0, geometry=geo,
                 drew_content=(stats.get("stddev", 0) > 0.01))
    if r.returncode != 0:
        stats["error"] = r.stderr.strip()
    return stats


def cmd_rss(argv):
    pid, samples, interval_ms = int(argv[0]), int(argv[1]), int(argv[2])
    values = []
    for i in range(samples):
        value = rss_kib(pid)
        if value is not None:
            values.append(value)
        if i + 1 < samples:
            time.sleep(interval_ms / 1000)
    if not values:
        return {"ok": False, "error": "no VmRSS samples"}
    mib = [round(v / 1024, 1) for v in values]
    return {"ok": True, "pid": pid, "n": len(mib), "samples_mib": mib,
            "median_mib": round(statistics.median(mib), 1),
            "min_mib": min(mib), "max_mib": max(mib),
            "interval_ms": interval_ms}


def cmd_idlecpu(argv):
    pid, duration_ms, interval_ms = int(argv[0]), int(argv[1]), int(argv[2])
    hz = os.sysconf("SC_CLK_TCK")
    start_t, start_c = time.monotonic(), cpu_ticks(pid)
    samples = []
    last_t, last_c = start_t, start_c
    while True:
        now = time.monotonic()
        if (now - start_t) * 1000 >= duration_ms:
            break
        time.sleep(min(interval_ms / 1000, max(0.0, duration_ms / 1000 - (now - start_t))))
        now, ticks = time.monotonic(), cpu_ticks(pid)
        samples.append(((ticks - last_c) / hz, now - last_t))
        last_t, last_c = now, ticks
    end_t, end_c = time.monotonic(), cpu_ticks(pid)
    wall = end_t - start_t
    cpu = (end_c - start_c) / hz
    peaks = [(dt / dw * 100) for dt, dw in samples if dw > 0]
    return {
        "ok": True, "pid": pid, "window_s": round(wall, 2),
        "interval_ms": interval_ms, "n": len(samples),
        "cpu_ms": round(cpu * 1000, 1),
        "avg_pct": round(cpu / wall * 100, 2),
        "peak_interval_pct": round(max(peaks), 1) if peaks else None,
        "hz": hz,
        "resolution_ms": round(1000 / hz, 1),
    }


def cmd_scroll(argv):
    pid, notches, interval_ms, outdir = int(argv[0]), int(argv[1]), int(argv[2]), argv[3]
    client = window_for_pid(pid)
    if not client:
        return {"ok": False, "error": "no window"}
    old_cursor = hypr_cursorpos()

    def current_window():
        return window_for_pid(pid, timeout=2.0) or client

    wheel = None
    mode = "none"
    wheel_error = None
    try:
        wheel = Wheel()
        mode = "uinput-highres-wheel"
    except OSError as error:
        wheel_error = str(error)

    def ensure_pointer(force_nudge=False):
        # Focus and pointer can be stolen while the benchmark runs (other agents,
        # other windows), so both are re-asserted before input.
        hypr_focus(client["address"])
        current = current_window()
        cx, cy = current["at"]
        cw, ch = current["size"]
        want = (cx + cw // 2, cy + ch // 2)
        moved = False
        for _ in range(2):
            if hypr_cursorpos() == want:
                break
            hypr_cursor(*want)
            moved = True
            time.sleep(0.1)
        # The compositor only routes wheel events to a surface that has seen a
        # real pointer motion; a hyprctl warp does not count.
        if wheel and (moved or force_nudge):
            wheel.nudge()
        return current

    def shot(name):
        current = current_window()
        path = os.path.join(outdir, name)
        subprocess.run(["grim", "-g", grim_geometry(current), path], capture_output=True)
        return path

    current = ensure_pointer(force_nudge=True)
    time.sleep(0.2)
    geo = grim_geometry(current)

    def notch(direction):
        if wheel:
            wheel.notch(direction)
        else:
            subprocess.run(["wtype", "-k", "Next"], capture_output=True)

    # The app binds ctrl-1..8 to pages. Long pages are the scroll target; try
    # them in order until six notches visibly move the content. This also proves
    # the input path works before the CPU number is trusted.
    pages = [("settings", "8"), ("models", "6"), ("traces", "4"),
             ("dashboard", "3"), ("today", "1")]
    proof = None
    attempts = []
    for name, key in pages:
        hypr_focus(client["address"])
        time.sleep(0.3)
        subprocess.run(["wtype", "-M", "ctrl", "-k", key, "-m", "ctrl"],
                       capture_output=True)
        time.sleep(0.9)
        ensure_pointer(force_nudge=True)
        before = shot("probe-%s-before.png" % name)
        for _ in range(6):
            notch(-1)  # down
            time.sleep(0.05)
        time.sleep(0.5)
        after = shot("probe-%s-after.png" % name)
        changed = image_diff(before, after) or 0
        attempts.append({"page": name, "pixels_changed": changed})
        if changed > 0:
            proof = {"page": name, "before": before, "after": after,
                     "pixels_changed": changed,
                     "stats": image_stats(after)}
            break

    # Alternating scrub keeps GPUI repainting in the same region while the CPU
    # cost is sampled, so the number is not skewed by hitting the end of the page.
    hz = os.sysconf("SC_CLK_TCK")
    start_t, start_c = time.monotonic(), cpu_ticks(pid)
    last_t, last_c = start_t, start_c
    intervals = []
    sent = 0
    pointer_fixes = 0
    focus_fixes = 0
    for i in range(notches):
        target = start_t + (i + 1) * interval_ms / 1000
        delay = target - time.monotonic()
        if delay > 0:
            time.sleep(delay)
        current = current_window()
        cx, cy = current["at"]
        cw, ch = current["size"]
        want = (cx + cw // 2, cy + ch // 2)
        if hypr_cursorpos() != want:
            pointer_fixes += 1
            hypr_cursor(*want)
            time.sleep(0.05)
            if wheel:
                wheel.nudge()
        if i % 8 == 0 and active_address() != client["address"]:
            focus_fixes += 1
            hypr_focus(client["address"])
            time.sleep(0.05)
        notch(-1 if i % 2 == 0 else 1)
        sent += 1
        now, ticks = time.monotonic(), cpu_ticks(pid)
        intervals.append(((ticks - last_c) / hz, now - last_t))
        last_t, last_c = now, ticks
    end_t, end_c = time.monotonic(), cpu_ticks(pid)
    wall = end_t - start_t
    cpu = (end_c - start_c) / hz
    peaks = [dt / dw * 100 for dt, dw in intervals if dw > 0]

    after = shot("scroll-after.png")
    after_diff = image_diff(proof["after"], after) if proof else None

    if wheel:
        wheel.close()

    stats = proof["stats"] if proof else {}
    total_px = (stats.get("width") or 0) * (stats.get("height") or 0)
    changed_proof = proof["pixels_changed"] if proof else 0
    return {
        "ok": True,
        "pid": pid,
        "window": {"address": client["address"], "size": list(current["size"]),
                   "geometry": geo},
        "scroll_page": proof["page"] if proof else None,
        "page_attempts": attempts,
        "input": mode,
        "wheel_error": wheel_error,
        "pointer_fixes": pointer_fixes,
        "focus_fixes": focus_fixes,
        "notches": sent,
        "interval_ms": interval_ms,
        "window_s": round(wall, 2),
        "cpu_ms": round(cpu * 1000, 1),
        "avg_cpu_pct": round(cpu / wall * 100, 2),
        "peak_interval_pct": round(max(peaks), 1) if peaks else None,
        "ms_cpu_per_notch": round(cpu * 1000 / sent, 2) if sent else None,
        "hz": hz,
        "cpu_resolution_ms": round(1000 / hz, 1),
        "pixels_changed": changed_proof,
        "pixels_total": total_px,
        "pixels_changed_pct": round(changed_proof / total_px * 100, 2) if total_px else None,
        "second_diff_pixels": after_diff,
        "scrolled": changed_proof > 0,
        "screenshots": [proof["before"], proof["after"], after] if proof else [],
        "cursor_restored_to": old_cursor,
    }


def cmd_restore(argv):
    address, x, y = argv[0], int(argv[1]), int(argv[2])
    out = {"ok": True}
    if address and address != "-":
        out["focus"] = hypr_focus(address)
    out["cursor"] = hypr_cursor(x, y)
    return out


def cmd_report(argv):
    workdir = argv[0]
    def load(name, default=None):
        path = os.path.join(workdir, name)
        if not os.path.exists(path):
            return default
        with open(path) as f:
            return json.load(f)

    cold = []
    path = os.path.join(workdir, "coldstart.jsonl")
    if os.path.exists(path):
        with open(path) as f:
            for line in f:
                line = line.strip()
                if line:
                    cold.append(json.loads(line))
    size = load("size.json", {})
    env = load("env.json", {})
    rss = load("rss.json", {})
    idle = load("idlecpu.json", {})
    scroll = load("scroll.json", {})
    render = load("render.json", {})
    launch = load("launch.json", {})
    runmeta = load("runmeta.json", {})

    ok_cold = [c for c in cold if c.get("ok") and c.get("ms") is not None]
    samples = [c["ms"] for c in ok_cold]
    cold_summary = {
        "n": len(samples),
        "samples_ms": samples,
        "median_ms": round(statistics.median(samples), 1) if samples else None,
        "min_ms": min(samples) if samples else None,
        "max_ms": max(samples) if samples else None,
        "method": ok_cold[0].get("method") if ok_cold else None,
        "events": [{k: c.get(k) for k in ("ok", "ms", "method", "exit_code", "log_tail")}
                   for c in cold],
    }

    label = env.get("label") or os.path.basename(size.get("path") or "app")
    results = {
        "generated_at": time.strftime("%Y-%m-%dT%H:%M:%S%z"),
        "started_at": env.get("date"),
        "label": label,
        "app": size,
        "environment": env,
        "cold_start": cold_summary,
        "idle_rss": rss,
        "idle_cpu": idle,
        "scroll": scroll,
        "render": render,
        "launch": launch,
        "runmeta": runmeta,
        "notes": [
            "Cold start = exec of the benchmark process to Hyprland's openwindow event for its pid, "
            "measured with time.time_ns() and a 5 ms select() loop; it is a mapped window, not a painted frame.",
            "Runs are sequential, so run 1 pays page-cache misses and runs 2-3 do not; all samples are reported.",
            "RSS is VmRSS from /proc/<pid>/status, sampled after the app settled; it excludes GPU/VRAM allocations.",
            "Idle CPU is process-wide utime+stime over a fixed window at 100 Hz tick resolution; it includes the app's 250 ms UI tick and 3 s local-process poll.",
            "Scroll is a responsiveness proxy, not frame time: alternating high-resolution wheel notches with process CPU sampled per notch, plus a pixel-diff proof that content moved.",
            "The binary measured may be an unstripped debug build; compare like with like (release against release).",
            "Another Candela instance may be running on the machine; only the benchmark pid is sampled, and the real instance's config/socket are untouched.",
        ],
    }

    with open(os.path.join(workdir, "results.json"), "w") as f:
        json.dump(results, f, indent=2)
        f.write("\n")

    def fmt(value, suffix="", digits=1):
        if value is None:
            return "n/a"
        if isinstance(value, float):
            return ("%%.%df%%s" % digits) % (value, suffix)
        return "%s%s" % (value, suffix)

    scroll_line = "n/a"
    if scroll.get("ok"):
        scroll_line = "%s%% CPU, %s ms CPU/notch (%s notches, %s px changed)" % (
            fmt(scroll.get("avg_cpu_pct")), fmt(scroll.get("ms_cpu_per_notch"), digits=2),
            scroll.get("notches"), scroll.get("pixels_changed"))
    if runmeta.get("restarts"):
        results["notes"].append(
            "The steady instance was relaunched %d time(s) because it died mid-run "
            "(external interference); metrics come from a live instance." % runmeta["restarts"])

    lines = [
        "| Metric | %s | Note |" % label,
        "| --- | --- | --- |",
        "| Cold start to first mapped window | %s ms (median, n=%d; %s-%s) | exec -> Hyprland openwindow |" % (
            fmt(cold_summary["median_ms"]), cold_summary["n"],
            fmt(cold_summary["min_ms"]), fmt(cold_summary["max_ms"])),
        "| Idle RSS (settled) | %s MiB (median of %s, max %s) | VmRSS |" % (
            fmt(rss.get("median_mib")), rss.get("n"), fmt(rss.get("max_mib"))),
        "| Idle CPU | %s%% over %s s | %s ms CPU |" % (
            fmt(idle.get("avg_pct"), digits=2), idle.get("window_s"), fmt(idle.get("cpu_ms"))),
        "| Binary size | %s MiB%s | %s |" % (
            fmt(size.get("mib")),
            " (bundle %s MiB)" % fmt(size.get("bundle_mib")) if size.get("bundle_mib") else "",
            "debug info, not stripped" if size.get("debug_info") else "stripped" if size.get("stripped") else ""),
        "| Scroll proxy | %s | %s, page: %s |" % (
            scroll_line,
            "content moved" if scroll.get("scrolled") else "NO pixel change: not trustworthy",
            scroll.get("scroll_page") or "none"),
    ]
    md = "\n".join(lines) + "\n"
    with open(os.path.join(workdir, "results.md"), "w") as f:
        f.write(md)
    print(md, end="")
    return {"ok": True, "results": os.path.join(workdir, "results.json"),
            "markdown": os.path.join(workdir, "results.md")}


MODES = {
    "env": cmd_env,
    "size": cmd_size,
    "coldstart": cmd_coldstart,
    "launch": cmd_launch,
    "window": cmd_window,
    "render": cmd_render,
    "rss": cmd_rss,
    "idlecpu": cmd_idlecpu,
    "scroll": cmd_scroll,
    "restore": cmd_restore,
    "report": cmd_report,
}


def main():
    if len(sys.argv) < 2 or sys.argv[1] not in MODES:
        print("usage: bench_helper.py <%s> ..." % "|".join(MODES), file=sys.stderr)
        return 2
    mode = sys.argv[1]
    try:
        result = MODES[mode](sys.argv[2:])
    except Exception as error:  # keep one JSON object on stdout even on failure
        result = {"ok": False, "error": "%s: %s" % (type(error).__name__, error)}
        print(json.dumps(result))
        return 1
    print(json.dumps(result))
    return 0 if result.get("ok", True) else 1


if __name__ == "__main__":
    sys.exit(main())
