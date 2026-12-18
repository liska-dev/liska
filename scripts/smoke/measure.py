#!/usr/bin/env python3
"""Measure the limits of SPEC 2.1 and 2.2 with console_harness.

usage: measure.py <liska> <liska-tools> <console_harness> [runs]

Run it with nothing else going on. Under WSL it also measures Windows builds:
put the three .exe files in one folder on a Windows drive and pass them.
"""
import json, os, re, shutil, statistics, subprocess, sys, tempfile, time

B, T, HARNESS = (os.path.abspath(p) for p in sys.argv[1:4])
RUNS = int(sys.argv[4]) if len(sys.argv) > 4 else 5
WIN = B.endswith(".exe")
root = tempfile.mkdtemp(prefix="lm", dir=os.path.dirname(B) if WIN else None)
work = root + "/work"
os.makedirs(work)


def native(path):
    if not WIN:
        return path
    drive, rest = re.match(r"/mnt/(\w)/(.*)", path).groups()
    return drive.upper() + ":\\" + rest.replace("/", "\\")


def environment(home):
    """An isolated home. PATH stays the user's: its length is part of a cold start."""
    for folder in ("run", "config", "state", "data"):
        os.makedirs(f"{home}/{folder}", exist_ok=True)
    os.chmod(home + "/run", 0o700)
    if WIN:
        passed = {"APPDATA": native(home) + "\\config", "LOCALAPPDATA": native(home) + "\\state"}
        return dict(os.environ, WSLENV=":".join(passed), **passed)
    return dict(os.environ, HOME=home, SHELL="/bin/bash", TERM="xterm-256color", XDG_CONFIG_HOME=home + "/config",
                XDG_STATE_HOME=home + "/state", XDG_DATA_HOME=home + "/data", XDG_RUNTIME_DIR=home + "/run")


def timed(env, *command, until=None, key="complete_ms"):
    args = [HARNESS, *(["--until", until] if until else []), "--", *command]
    out = subprocess.run(args, env=env, cwd=work, stdin=subprocess.DEVNULL, capture_output=True, text=True, timeout=60).stdout
    if "text_not_found" in out or key not in out:
        raise SystemExit(f"{command}: {out!r}")
    return int(re.search(key + r"=(-?\d+)", out)[1])


def cli(env, *args, check=True):
    result = subprocess.run([B, *args], env=env, cwd=work, capture_output=True, text=True, timeout=30)
    if check and result.returncode:
        raise SystemExit(f"{args}: {result.stdout}{result.stderr}")
    return result.stdout


def show(name, values, unit="ms"):
    print(f"{name:44} median {statistics.median(values):g} {unit}   {sorted(values)}", flush=True)


def memory(name_part):
    """(command line, MB) of each running process of this binary."""
    if WIN:
        script = ("Get-CimInstance Win32_Process | Where-Object { $_.ExecutablePath -eq '" + native(B) + "' } | ForEach-Object "
                  "{ $p = Get-Process -Id $_.ProcessId; \"$($p.WorkingSet64)|$($p.PrivateMemorySize64)|$($_.CommandLine)\" }")
        shell = "/mnt/c/Windows/System32/WindowsPowerShell/v1.0/powershell.exe"
        lines = subprocess.run([shell, "-NoProfile", "-Command", script], capture_output=True, text=True, stdin=subprocess.DEVNULL).stdout.split("\n")
        rows = [line.strip().split("|", 2) for line in lines if "|" in line]
        return [("server" if row[2].rstrip().endswith(" server") else "client", int(row[0]) / 1e6, int(row[1]) / 1e6) for row in rows]
    rows = []
    for pid in filter(str.isdigit, os.listdir("/proc")):
        try:
            if os.readlink(f"/proc/{pid}/exe") != B or root not in open(f"/proc/{pid}/environ").read():
                continue
            status = open(f"/proc/{pid}/status").read()
            args = open(f"/proc/{pid}/cmdline").read().split("\0")
        except OSError:
            continue
        resident, private = (int(re.search(field + r":\s+(\d+)", status)[1]) * 1024 / 1e6 for field in ("VmRSS", "RssAnon"))
        rows.append(("server" if "server" in args else "client", resident, private))
    return rows


try:
    print(f"binary sizes: liska {os.path.getsize(B) / 1e6:.1f} MB, liska-tools {os.path.getsize(T) / 1e6:.1f} MB")
    # Cold start: until the interface, with the new workspace in its sidebar, is drawn.
    cold = []
    for run in range(RUNS):
        env = environment(f"{root}/cold{run}")
        cli(env, "profiles", "detect")  # first-start detection happens once, not on every start
        cold.append(timed(env, native(B), until="work"))
        cli(env, "server", "stop", check=False)
        time.sleep(1)
    show("cold start, interface drawn", cold)

    env = environment(root + "/warm")
    cli(env, "profiles", "detect")
    timed(env, native(B), until="work")
    time.sleep(4)
    show("reattach, one pane, screen complete", [timed(env, native(B)) for _ in range(RUNS)])
    pane = json.loads(cli(env, "pane", "list"))["result"]["panes"][0]["pane_id"]
    for n in range(9):
        cli(env, "pane", "split", pane, "--direction", "down" if n % 2 else "right")
    time.sleep(15 if WIN else 4)
    show("reattach, ten panes, screen complete", [timed(env, native(B)) for _ in range(RUNS)])
    client = subprocess.Popen([HARNESS, "--hold", "14", "--", native(B)], env=env, cwd=work, stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    time.sleep(6)
    rows = memory("liska")
    for name, resident, private in rows:
        print(f"memory, ten panes, {name}: {resident:.1f} MB resident, {private:.1f} MB private")
    print(f"memory, ten panes, total: {sum(r[1] for r in rows):.1f} MB resident ({len(rows)} processes)")
    client.wait(timeout=60)
    cli(env, "server", "stop", check=False)

    source = work + "/sample.rs"
    open(source, "w").write("".join(f"fn item_{n}() -> usize {{\n    {n} // a comment\n}}\n\n" for n in range(500)))
    page = work + "/page.md"
    open(page, "w").write("# Sample page\n\nText.\n\n```rust\nfn main() { println!(\"last words\"); }\n```\n")
    many = work + "/many"
    os.makedirs(many)
    for n in range(2000):
        open(f"{many}/file{n:04}.txt", "w").close()
    subprocess.run(["git", "init", "-q", work + "/repo"], check=True)
    for n in range(200):
        open(f"{work}/repo/new{n:03}.txt", "w").write("x\n")
    tool = native(T)
    for name, args, until in (("view, page with code", ["view", native(page)], "last words"), ("edit, 2,000-line source", ["edit", native(source)], "item_5"),
                              ("files, 2,000 entries", ["files", native(many)], "file0010"), ("git, 200 new files", ["git", native(work + "/repo")], "new010")):
        show(f"tool start, {name}", [timed(env, tool, *args, until=until) for _ in range(RUNS)])
finally:
    time.sleep(1)
    shutil.rmtree(root, ignore_errors=True)
