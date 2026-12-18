#!/usr/bin/env python3
"""Start-up and memory benchmark for liska-tools, through a pseudo-terminal.

    measure.py [--expect TEXT] [--keys KEYS] [--quit KEYS] [--raw FILE] [--runs N] -- <cmd...>

Runs <cmd> in a 50x200 pty with a fresh, empty HOME and XDG directories and
reports, as the median of N runs (default 5):

  first_ms   exec to the first byte of output
  screen_ms  exec to the last byte of the first screen: the output up to the
             first 150 ms of silence. With --expect the silence only counts
             once TEXT has been drawn, and the run fails if it never is, so
             the screen is known to be complete.
  rss_mb     resident memory after 2 s idle (VmRSS), and the peak (VmHWM)

--keys sends key strings (python escapes, separated by |) after the idle
period; --raw saves the last run's first screen for inspection. The program
is then asked to quit with `q` (or the --quit keys, for a tool that takes
typed text: '\x11' is Ctrl+Q) and must exit by itself.
"""
import argparse, fcntl, os, pty, re, select, shutil, signal, statistics, struct, sys, tempfile, termios, time

ROWS, COLS = 50, 200


def run_once(cmd, expect, keys, raw, quit="q"):
    home = tempfile.mkdtemp(prefix="liska-measure-")
    for d in (".config", ".cache", ".local/share", ".local/state"):
        os.makedirs(os.path.join(home, d))
    env = {
        "HOME": home,
        "XDG_CONFIG_HOME": home + "/.config",
        "XDG_CACHE_HOME": home + "/.cache",
        "XDG_DATA_HOME": home + "/.local/share",
        "XDG_STATE_HOME": home + "/.local/state",
        "TERM": "xterm-256color",
        "COLORTERM": "truecolor",
        "PATH": "/usr/bin:/bin",
        "LANG": "C.UTF-8",
    }
    # The window size is set before exec, so the first frame is full size.
    master, slave = pty.openpty()
    fcntl.ioctl(slave, termios.TIOCSWINSZ, struct.pack("HHHH", ROWS, COLS, 0, 0))
    t0 = time.perf_counter()
    pid = os.fork()
    if pid == 0:
        os.setsid()
        fcntl.ioctl(slave, termios.TIOCSCTTY, 0)
        for fd in (0, 1, 2):
            os.dup2(slave, fd)
        os.close(master)
        os.close(slave)
        os.execve(cmd[0], cmd, env)
    os.close(slave)
    out = bytearray()
    stamps = []

    def pump(seconds, quiet=None, until=None):
        """Read for `seconds`; with `quiet`, stop after that much silence,
        but not before `until` has been seen in the output."""
        end = time.perf_counter() + seconds
        seen = until is None
        while time.perf_counter() < end:
            ready, _, _ = select.select([master], [], [], 0.01)
            if ready:
                try:
                    data = os.read(master, 65536)
                except OSError:
                    return
                if not data:
                    return
                out.extend(data)
                stamps.append((time.perf_counter() - t0, len(out)))
                seen = seen or until in strip_escapes(bytes(out))
            elif quiet and seen and stamps and time.perf_counter() - t0 - stamps[-1][0] > quiet:
                return

    result = {}
    try:
        pump(10, quiet=0.15, until=expect.encode() if expect else None)
        if not stamps:
            raise SystemExit("no output from " + " ".join(cmd))
        first_screen = bytes(out)
        result["first_ms"] = stamps[0][0] * 1000
        result["screen_ms"] = stamps[-1][0] * 1000
        result["screen_bytes"] = len(first_screen)
        if expect and expect.encode() not in strip_escapes(first_screen):
            if raw:
                open(raw, "wb").write(first_screen)
            raise SystemExit(f"first screen does not contain {expect!r}")
        pump(2.0)
        status = open(f"/proc/{pid}/status").read()
        for key in ("VmRSS", "VmHWM", "RssAnon"):
            result[key] = int(re.search(key + r":\s+(\d+)", status).group(1)) / 1024
        result["threads"] = int(re.search(r"Threads:\s+(\d+)", status).group(1))
        result["idle_bytes"] = len(out) - len(first_screen)
        if keys:
            mark = len(out)
            for k in keys.encode().decode("unicode_escape").split("|"):
                os.write(master, k.encode("latin1"))
                pump(0.4)
            result["bytes_after_keys"] = len(out) - mark
        if raw:
            open(raw, "wb").write(first_screen)
        os.write(master, quit.encode().decode("unicode_escape").encode("latin1"))
        deadline = time.time() + 3
        while time.time() < deadline:
            done, status = os.waitpid(pid, os.WNOHANG)
            if done:
                result["exit"] = os.waitstatus_to_exitcode(status)
                pid = 0
                break
            pump(0.05)
        else:
            result["exit"] = "did not quit"
    finally:
        if pid:
            os.kill(pid, signal.SIGKILL)
            os.waitpid(pid, 0)
        os.close(master)
        result["home_files"] = sorted(
            os.path.relpath(os.path.join(d, f), home) for d, _, fs in os.walk(home) for f in fs
        )
        shutil.rmtree(home, ignore_errors=True)
    return result


def strip_escapes(data):
    """The text of a frame: escape sequences removed."""
    return re.sub(rb"\x1b\[[0-9;?]*[ -/]*[@-~]|\x1b[()][A-Z0-9]|\x1b[=>78]", b"", data)


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--expect")
    ap.add_argument("--keys")
    ap.add_argument("--raw")
    ap.add_argument("--quit", default="q")
    ap.add_argument("--runs", type=int, default=5)
    ap.add_argument("cmd", nargs="+")
    args = ap.parse_args()
    runs = [run_once(args.cmd, args.expect, args.keys, args.raw, args.quit) for _ in range(args.runs)]
    med = lambda key: statistics.median(r[key] for r in runs)
    print(
        f"first_ms={med('first_ms'):.1f} screen_ms={med('screen_ms'):.1f} "
        f"(min {min(r['screen_ms'] for r in runs):.1f}, max {max(r['screen_ms'] for r in runs):.1f}) "
        f"rss_mb={med('VmRSS'):.1f} peak_mb={med('VmHWM'):.1f} anon_mb={med('RssAnon'):.1f} "
        f"threads={runs[-1]['threads']} screen_bytes={runs[-1]['screen_bytes']} "
        f"idle_bytes={runs[-1]['idle_bytes']} exit={[r['exit'] for r in runs]} "
        f"home_files={runs[-1]['home_files']}"
        + (f" bytes_after_keys={runs[-1]['bytes_after_keys']}" if args.keys else "")
    )
    if any(r["exit"] != 0 for r in runs):
        sys.exit(1)


if __name__ == "__main__":
    main()
