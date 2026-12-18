"""M3 check: agent panes under the new name, against a real server, isolated home.
usage: agents.py <liska binary>"""
import json, os, pty, select, shutil, subprocess, sys, tempfile, threading, time, fcntl, termios, struct
B = os.path.abspath(sys.argv[1]); root = tempfile.mkdtemp(prefix="lk", dir="/dev/shm")
home = root + "/h"; bind = root + "/bin"
for d in (home, bind, home+"/run", home+"/.config/liska", home+"/.claude", home+"/.codex"): os.makedirs(d, exist_ok=True)
os.chmod(home+"/run", 0o700)
env = {"HOME": home, "PATH": bind+":/usr/bin:/bin", "SHELL": "/bin/bash", "TERM": "xterm-256color", "LANG": "C.UTF-8",
       "XDG_CONFIG_HOME": home+"/.config", "XDG_STATE_HOME": home+"/.state", "XDG_DATA_HOME": home+"/.data", "XDG_RUNTIME_DIR": home+"/run"}
# Fake agent: shows Claude Code's busy title, then its idle prompt.
open(bind+"/claude", "w").write("""#!/usr/bin/env python3
import sys,time
w=sys.stdout.write
w("\\x1b]0;\\u280b task\\x07\\r\\n* Thinking\\u2026 (3s \\u00b7 esc to interrupt)\\r\\n"); sys.stdout.flush()
sys.stdin.readline()
w("\\x1b[2J\\x1b[H\\x1b]0;\\u2733 Claude Code\\x07"+"\\u2500"*60+"\\r\\n\\u276f \\r\\n"+"\\u2500"*60+"\\r\\n  ? for shortcuts\\r\\n"); sys.stdout.flush()
sys.stdin.readline()
"""); os.chmod(bind+"/claude", 0o755)
def cli(*a, check=True):
    r = subprocess.run([B, *a], env=env, cwd=home, capture_output=True, text=True, timeout=20)
    if check and r.returncode: raise SystemExit(f"FAILED {a}: {r.stdout} {r.stderr}")
    return r.stdout
def panes(): return json.loads(cli("pane", "list"))["result"]["panes"]
ok = True
def report(name, good, extra=""):
    global ok; ok &= bool(good); print(("PASS " if good else "FAIL ")+name, extra, flush=True)
def wait(pred, t=12):
    end = time.time()+t
    while time.time() < end:
        v = pred()
        if v: return v
        time.sleep(.15)
    return None
pid, fd = pty.fork()
if pid == 0: os.chdir(home); os.execve(B, [B], env)
fcntl.ioctl(fd, termios.TIOCSWINSZ, struct.pack("HHHH", 45, 160, 0, 0)); screen = bytearray()
def pump():
    while True:
        try: d = os.read(fd, 65536)
        except OSError: return
        if b"\x1b[c" in d: os.write(fd, b"\x1b[?62;c")
        screen.extend(d)
threading.Thread(target=pump, daemon=True).start()
try:
    wait(lambda: subprocess.run([B,"pane","list"],env=env,capture_output=True).returncode == 0)
    p = panes()[0]["pane_id"]
    cli("pane", "run", p, "claude")
    s = lambda: next(x for x in panes() if x["pane_id"] == p)
    report("working status", wait(lambda: s()["agent_status"] == "working"), s()["agent_status"])
    report("agent identified", "claude" in json.dumps(s()))
    cli("pane", "send-keys", p, "enter")
    report("idle/done after the turn", wait(lambda: s()["agent_status"] in ("idle", "done")), s()["agent_status"])
    report("sidebar shows the agent", wait(lambda: b"claude" in bytes(screen)))
    print(cli("integration", "install", "claude").strip()[:300]); print(cli("integration", "install", "codex").strip()[:300])
    st = open(home+"/.claude/settings.json").read()
    report("claude hook uses the new name", "liska" in st and "herdr" not in st)
    report("integration status", "claude: current" in cli("integration", "status"), cli("integration", "status").replace("\n", " | ")[:200])
    hook = [os.path.join(d, f) for d, _, fs in os.walk(home+"/.claude") for f in fs if f.startswith("liska-agent")][0]
    senv = dict(env, LISKA_ENV="1", LISKA_PANE_ID=p)
    sock = [os.path.join(d, f) for d, _, fs in os.walk(root) for f in fs if f.endswith(".sock") and "client" not in f]
    senv["LISKA_SOCKET_PATH"] = sock[0]
    subprocess.run(["sh", hook, "session"], env=senv, input=json.dumps({"hook_event_name":"SessionStart","session_id":"abc-123","source":"startup"}), text=True, timeout=10)
    report("hook reaches the server", wait(lambda: "abc-123" in json.dumps(s()), 4), json.dumps(s().get("agent_session", ""))[:160])
    cli("integration", "uninstall", "claude"); report("uninstall removes the hook", "liska" not in open(home+"/.claude/settings.json").read())
    leak = [os.path.join(d, f) for d, ds, fs in os.walk(home) for f in fs+ds if "herdr" in f]; report("no herdr-named files", not leak, str(leak))
finally:
    subprocess.run([B, "server", "stop"], env=env, capture_output=True)
    time.sleep(.5); os.close(fd); shutil.rmtree(root, ignore_errors=True)
sys.exit(0 if ok else 1)
