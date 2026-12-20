#!/usr/bin/env python3
"""End-to-end check of shell profiles and tool panes against a real server.

usage: tool_panes.py <liska> <liska-tools> [<console_harness>]

Runs the real programs with an isolated home. Under WSL it can also drive
Windows builds: put all three .exe files in one folder on a Windows drive and
pass them; console_harness (examples/console_harness.rs) then holds the client.
"""
import fcntl, json, os, pty, re, shutil, struct, subprocess, sys, tempfile, termios, threading, time

B, T = (os.path.abspath(p) for p in sys.argv[1:3])
WIN = B.endswith(".exe")
HARNESS = os.path.abspath(sys.argv[3]) if WIN else None
root = tempfile.mkdtemp(prefix="lk", dir=os.path.dirname(B) if WIN else None)
home, repo = root + "/h", root + "/h/proj"
for d in (home, home + "/run", home + "/.config/liska", repo + "/src"):
    os.makedirs(d, exist_ok=True)
os.chmod(home + "/run", 0o700)


def native(path):
    """The path as the program under test writes it."""
    if not WIN:
        return path
    drive, rest = re.match(r"/mnt/(\w)/(.*)", path).groups()
    return drive.upper() + ":\\" + rest.replace("/", "\\")


git_env = {"GIT_AUTHOR_NAME": "t", "GIT_AUTHOR_EMAIL": "t@t", "GIT_COMMITTER_NAME": "t", "GIT_COMMITTER_EMAIL": "t@t"}
if WIN:
    passed = {"APPDATA": native(home) + "\\Roaming", "LOCALAPPDATA": native(home) + "\\Local", "LISKA_TOOLS_PATH": native(T)}
    env = dict(os.environ, WSLENV=":".join(passed), **passed)
    config = home + "/Roaming/liska/config.toml"
else:
    env = {"HOME": home, "PATH": "/usr/bin:/bin", "SHELL": "/bin/bash", "TERM": "xterm-256color", "LANG": "C.UTF-8",
           "LISKA_TOOLS_PATH": T, "XDG_CONFIG_HOME": home + "/.config", "XDG_STATE_HOME": home + "/.state",
           "XDG_DATA_HOME": home + "/.data", "XDG_RUNTIME_DIR": home + "/run", **git_env}
    config = home + "/.config/liska/config.toml"

README, MAIN = native(repo + "/README.md"), native(repo + "/src/main.rs")
open(repo + "/README.md", "w").write("# Sample Heading\n\nSome *body* text.\n")
open(repo + "/src/main.rs", "w").write('fn main() {\n    println!("hi");\n}\n')
for a in (["init", "-q"], ["add", "-A"], ["commit", "-qm", "x"]):
    subprocess.run(["git", *a], cwd=repo, env={"PATH": "/usr/bin:/bin", "HOME": home, **git_env}, check=True)
open(repo + "/src/main.rs", "a").write("// changed line\n")
if WIN:
    # A program new to this computer can take half a minute to start, once.
    for program in (B, T, HARNESS):
        subprocess.run([program, "--version"], env=env, stdin=subprocess.DEVNULL, capture_output=True, timeout=120)
failures = 0


def report(name, good, detail=""):
    global failures
    failures += not good
    print(("PASS " if good else "FAIL ") + name, "" if good else detail, flush=True)


def raw(*args):
    return subprocess.run([B, *args], env=env, cwd=repo, capture_output=True, text=True, errors="replace", timeout=30)


def cli(*args):
    result = raw(*args)
    if result.returncode:
        raise SystemExit(f"FAILED {args}: {result.stdout} {result.stderr}")
    return result.stdout


def panes():
    return json.loads(cli("pane", "list"))["result"]["panes"]


def ids():
    return {p["pane_id"] for p in panes()}


def tabs():
    return {p["tab_id"] for p in panes()}


def text(pane):
    return raw("pane", "read", pane, "--source", "visible").stdout


def wait(check, seconds=15):
    end = time.time() + seconds
    while time.time() < end:
        value = check()
        if value:
            return value
        time.sleep(0.15)
    return None


def shows(name, pane, *needles):
    good = wait(lambda: all(n in text(pane) for n in needles))
    report(name, good, "" if good else f"wanted {needles}, got:\n{text(pane)}")


def new_pane(*args):
    """Run a command that opens a pane and return the pane's id."""
    before = ids()
    cli(*args)
    opened = wait(lambda: ids() - before)
    if not opened:
        raise SystemExit(f"FAILED no pane opened by {args}")
    return opened.pop()


def attach():
    if WIN:
        # The output must be a file: programs started through WSL keep a pipe open.
        log = open(root + "/client.log", "w")
        client = subprocess.Popen([HARNESS, "--hold", "600", "--", native(B)], env=env, cwd=repo, stdin=subprocess.DEVNULL, stdout=log, stderr=log)
    else:
        client, fd = pty.fork()
        if client == 0:
            os.chdir(repo)
            os.execve(B, [B], env)
        fcntl.ioctl(fd, termios.TIOCSWINSZ, struct.pack("HHHH", 50, 200, 0, 0))

        def pump():
            while True:
                try:
                    data = os.read(fd, 65536)
                except OSError:
                    return
                if b"\x1b[c" in data:
                    os.write(fd, b"\x1b[?62;c")

        threading.Thread(target=pump, daemon=True).start()
    up = wait(lambda: raw("pane", "list").returncode == 0 and panes(), 30)
    if not up:
        raise SystemExit("FAILED the server did not start")
    # The first start writes the detected profiles a moment after the server is
    # up; a new program file on Windows can take seconds for that.
    if not wait(lambda: os.path.exists(config) and "[[profiles]]" in open(config).read(), 30):
        raise SystemExit("FAILED no profiles were written to the config file")


def check_profiles():
    names = re.findall(r'(?m)^name = "(.*)"', open(config).read())
    print("profiles:", ", ".join(names))
    cases = {"PowerShell 7": ("echo ps-$(40+2)", "ps-42"), "Windows PowerShell": ("echo wp-$(40+2)", "wp-42"),
             "Command Prompt": ("echo cmd-%OS%", "cmd-Windows_NT"), "Git Bash": ("echo gb-$((40+2))-$(uname -o)", "gb-42-Msys"),
             "(WSL)": ("echo wsl-$((40+2))-$(uname -s)", "wsl-42-Linux")} if WIN else {"bash": ("echo b-$((40+2))", "b-42")}
    for wanted, (command, output) in cases.items():
        name = next((n for n in names if wanted in n), None)
        report(f"profile {wanted} detected", name, str(names))
        if name:
            pane = new_pane("tab", "create", "--profile", name)
            wait(lambda: text(pane).strip(), 20)
            time.sleep(1.5 if WIN else 0.3)
            cli("pane", "run", pane, command)
            shows(f"{name} runs a command", pane, output)
            cli("pane", "close", pane)


def check_tools(shell):
    files = new_pane("files", "--new-pane", "--from-pane", shell, native(repo))
    shows("files pane lists the folder", files, "README.md", "src")
    editor = new_pane("open", "--from-pane", files, MAIN)
    shows("open starts the editor", editor, "println!", "changed line")
    layout = json.loads(cli("pane", "layout", "--pane", files))["result"]["layout"]["panes"]
    width = {p["pane_id"]: (p.get("rect") or p.get("area"))["width"] for p in layout}
    report("the files pane and the editor both get room", width[files] >= 32 and width[editor] >= 40, str(width))
    count = len(ids())
    cli("open", "--from-pane", files, "--kind", "preview", README)
    shows("preview reuses that pane", editor, "Sample Heading")
    report("no extra pane", len(ids()) == count)
    cli("open", "--from-pane", files, MAIN)
    shows("back to the editor", editor, "println!")
    cli("pane", "send-text", editor, "ZZ")
    shows("typing reaches the editor", editor, "ZZfn main")
    time.sleep(2 if WIN else 1)
    count = len(tabs())
    cli("open", "--from-pane", files, README)
    report("a file opened over unsaved changes gets a new tab", wait(lambda: len(tabs()) == count + 1) and "ZZfn main" in text(editor), text(editor))
    report("the file on disk is untouched", "ZZ" not in open(repo + "/src/main.rs").read())

    status = new_pane("git", "--new-pane", "--from-pane", shell, native(repo))
    shows("git pane lists the change", status, "main.rs")
    diff = new_pane("open", "--from-pane", status, "--kind", "diff", MAIN)
    shows("diff pane shows the change", diff, "+// changed")

    files = new_pane("files", "--new-pane", "--from-pane", shell, native(repo))
    shows("second files pane", files, "README.md")
    before = ids()
    for key in ("down", "down", "down", "enter"):  # "..", ".git", "src", "README.md"
        cli("pane", "send-keys", files, key)
    opened = wait(lambda: ids() - before)
    report("Enter in the file manager opens a pane", opened, text(files))
    if opened:
        shows("it shows the chosen file", opened.pop(), "README.md", "Heading")


def check_theme():
    """Another theme reaches the tools that are open, as choosing one in the settings does."""
    old, new = "48;2;24;24;24", "48;2;239;241;245"  # behind the text: liska, catppuccin-latte
    colours = lambda pane: raw("pane", "read", pane, "--source", "visible", "--ansi").stdout
    tools = [p for p in ids() if old in colours(p)]
    report("the open tools have the theme's colours", len(tools) >= 5, str(len(tools)))
    settings = open(config, newline="").read()
    with open(config + ".new", "w", newline="") as file:
        file.write(settings + '\n[theme]\nname = "catppuccin-latte"\n')
    os.replace(config + ".new", config)
    cli("server", "reload-config")
    stale = lambda: [p for p in tools if old in colours(p) or new not in colours(p)]
    good = wait(lambda: not stale())
    report(f"all {len(tools)} take another theme while open", good, "" if good else f"{len(stale())} did not")


def check_wsl_folder():
    """SPEC 6.4: tools opened from a WSL pane work on the pane's Linux folder."""
    name = next((n for n in re.findall(r'(?m)^name = "(.*)"', open(config).read()) if n.endswith("(WSL)")), None)
    linux = tempfile.mkdtemp(prefix="lk-wsl-", dir=os.path.expanduser("~"))
    try:
        os.makedirs(linux + "/inner dir")
        open(linux + "/inner dir/wsl.txt", "w").write("first line\n")
        for a in (["init", "-q"], ["add", "-A"], ["commit", "-qm", "x"]):
            subprocess.run(["git", *a], cwd=linux, env={"PATH": "/usr/bin:/bin", "HOME": home, **git_env}, check=True)
        open(linux + "/inner dir/wsl.txt", "a").write("second line\n")
        shell = new_pane("tab", "create", "--profile", name)
        wait(lambda: text(shell).strip(), 20)
        time.sleep(2)
        cli("pane", "run", shell, f"cd '{linux}' && echo moved-$((40+2))")
        shows("the WSL pane changes folder", shell, "moved-42")
        files = new_pane("files", "--new-pane", "--from-pane", shell)
        shows("files opens in the WSL pane's folder", files, "inner dir")
        status = new_pane("git", "--new-pane", "--from-pane", shell)
        started = time.time()
        good = wait(lambda: "wsl.txt" in text(status), 40)
        report(f"git lists the change in the WSL folder ({time.time() - started:.1f} s)", good, text(status))
        unc = "\\\\wsl$\\" + name.removesuffix(" (WSL)") + linux.replace("/", "\\") + "\\inner dir\\wsl.txt"
        diff = new_pane("open", "--from-pane", status, "--kind", "diff", unc)
        good = wait(lambda: "+second line" in text(diff), 40)
        report("diff works in the WSL folder", good, text(diff))
        for pane in (diff, status, files, shell):
            cli("pane", "close", pane)
    finally:
        shutil.rmtree(linux, ignore_errors=True)


def check_restore():
    cli("server", "stop")
    time.sleep(3 if WIN else 1.5)
    attach()
    shown = lambda *needles: any(all(n in text(p) for n in needles) for p in ids())
    report("tool panes run again after a restart", wait(lambda: shown("README.md", "src") and shown("main.rs")), "\n".join(map(text, ids())))


try:
    attach()
    shell = panes()[0]["pane_id"]
    check_profiles()
    check_tools(shell)
    check_theme()
    if WIN:
        check_wsl_folder()
    check_restore()
finally:
    raw("server", "stop")
    time.sleep(2)
    shutil.rmtree(root, ignore_errors=True)
print("failures:", failures)
sys.exit(bool(failures))
