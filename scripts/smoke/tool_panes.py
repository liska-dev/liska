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
DRAWN = root + "/drawn"  # everything the window has drawn
KEYS = root + "/keys"  # what is typed into it, on Windows
terminal = None  # the window's end to type into, elsewhere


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


def press(keys):
    if WIN:
        with open(KEYS, "ab") as file:
            file.write(keys)
    else:
        os.write(terminal, keys)


def typed(keys, shows):
    """Type `keys`, and wait until the window has drawn `shows` after that."""
    start = os.path.getsize(DRAWN)
    press(keys)

    def text():
        data = open(DRAWN, "rb").read()[start:].decode("utf-8", "replace")
        return re.sub(r"\x1b\[[0-9;:?<=>]*[ -/]*[@-~]|\x1b[\]PX^_].*?(?:\x07|\x1b\\)|[\x00-\x1f]", "", data, flags=re.S)

    if not wait(lambda: shows in text(), 10):
        raise SystemExit(f"FAILED {keys} did not bring up {shows!r}, but {text()[-400:]!r}")


def attach():
    global terminal
    if WIN:
        open(KEYS, "wb").close()
        # The output must be a file: programs started through WSL keep a pipe open.
        log = open(root + "/client.log", "w")
        client = subprocess.Popen([HARNESS, "--hold", "600", "--record", native(DRAWN), "--input", native(KEYS), "--", native(B)], env=env, cwd=repo, stdin=subprocess.DEVNULL, stdout=log, stderr=log)
    else:
        client, terminal = pty.fork()
        fd = terminal
        if client == 0:
            os.chdir(repo)
            os.execve(B, [B], env)
        fcntl.ioctl(fd, termios.TIOCSWINSZ, struct.pack("HHHH", 50, 200, 0, 0))

        def pump():
            record = open(DRAWN, "wb", buffering=0)
            while True:
                try:
                    data = os.read(fd, 65536)
                except OSError:
                    return
                record.write(data)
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


def backgrounds(data, width=200, height=50):
    """What is behind each cell of the window after it has drawn `data`: the
    parameters of the colour, or None for the terminal's own background."""
    screen = [[None] * width for _ in range(height)]
    x = y = 0
    behind = None
    unknown = set()
    token = r"\x1b\[([0-9;:?<=>]*)([ -/]*[@-~])|\x1b[\]PX^_].*?(?:\x07|\x1b\\)|\x1b[ -/]*[0-~]|([^\x00-\x1f\x7f]+)|[\x00-\x1f\x7f]"
    for match in re.finditer(token, data.decode("utf-8", "replace"), re.S):
        values, end, text = match.groups()
        if text:
            for _ in text:
                if x == width:
                    x, y = 0, min(y + 1, height - 1)
                screen[y][x] = behind
                x += 1
            continue
        if end is None:
            if match[0] == "\r":
                x = 0
            elif match[0] == "\b":
                x = max(x - 1, 0)
            elif match[0] == "\n":
                if y == height - 1:
                    screen = screen[1:] + [[behind] * width]
                y = min(y + 1, height - 1)
            continue
        if values[:1] in ("?", ">", "<", "="):
            continue
        numbers = [int(n or 0) for n in values.replace(":", ";").split(";")]
        count = max(numbers[0], 1)
        if end == "m":
            while numbers:
                n = numbers.pop(0)
                if n in (38, 48):
                    size = 4 if numbers[:1] == [2] else 2
                    colour, numbers = numbers[:size], numbers[size:]
                    behind = tuple(colour) if n == 48 else behind
                elif n in (0, 49):
                    behind = None
                elif 40 <= n <= 47 or 100 <= n <= 107:
                    behind = (n,)
        elif end in "Hf":
            y, x = min(count, height) - 1, min(max((numbers + [1])[1], 1), width) - 1
        elif end in "AB":
            y = min(max(y + (count if end == "B" else -count), 0), height - 1)
        elif end in "CD":
            x = min(max(x + (count if end == "C" else -count), 0), width - 1)
        elif end == "G":
            x = min(count, width) - 1
        elif end == "d":
            y = min(count, height) - 1
        elif end == "X":
            screen[y][x:min(x + count, width)] = [behind] * (min(x + count, width) - x)
        elif end in "JK":
            here = y * width + min(x, width - 1)
            first, last = (y * width, (y + 1) * width) if end == "K" else (0, width * height)
            if numbers[0] == 0:
                first = here
            elif numbers[0] == 1:
                last = here + 1
            for cell in range(first, last):
                screen[cell // width][cell % width] = behind
        elif end not in ("h", "l", "n", "c", "t", "r", "u", " q", "$p", "!p"):
            unknown.add(values + end)
    return screen, unknown


def check_window():
    """The light theme of `check_theme` is behind every cell of the window."""
    paper, dark = (2, 239, 241, 245), (2, 24, 24, 24)
    look = lambda: backgrounds(open(DRAWN, "rb").read())
    count = lambda colour: sum(row.count(colour) for row in look()[0])
    good = wait(lambda: count(None) == 0 and count(paper) > 5000)
    screen, unknown = look()
    bare = [(x, y) for y, row in enumerate(screen) for x, colour in enumerate(row) if colour is None]
    report("a light theme is behind every cell of the window", good, f"{len(bare)} of 10000 bare, such as {bare[:5]}; {count(paper)} painted; not understood: {unknown}")
    report("and nothing of the dark theme is left", not count(dark), str(count(dark)))
    here = next(p["pane_id"] for p in panes() if p["focused"])
    for _ in range(3):
        cli("pane", "send-keys", here, "enter")
    time.sleep(2 if WIN else 1)
    report("also where a program writes afterwards", not count(None), str(count(None)))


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


def check_preview():
    """Going through the themes in the settings: each shows at once, escape goes back."""
    latte, tokyo = (2, 239, 241, 245), (2, 26, 27, 38)  # chosen in `check_theme`; two further down
    written = lambda colour: "48;" + ";".join(map(str, colour))
    colours = lambda pane: raw("pane", "read", pane, "--source", "visible", "--ansi").stdout
    tools = [p for p in ids() if written(latte) in colours(p)]
    shown = lambda colour: all(written(colour) in colours(p) for p in tools)
    window = lambda colour: sum(row.count(colour) for row in backgrounds(open(DRAWN, "rb").read())[0])
    typed(b"\r", "integrations")  # the welcome of a first start, and its second page
    press(b"\x1b")
    time.sleep(0.5)  # an escape is one only when nothing follows it
    settings = open(config, "rb").read()
    typed(b"\x02s", "tokyo-night")
    for _ in range(2):
        press(b"\x1b[B")
        time.sleep(0.1)
    good = wait(lambda: shown(tokyo) and window(tokyo) > 1500, 5)
    report(f"a theme that is only looked at shows in the window and {len(tools)} tools", good and len(tools) >= 5, f"window {window(tokyo)}, tools {sum(written(tokyo) in colours(p) for p in tools)}")
    report("and nothing is saved", open(config, "rb").read() == settings)
    press(b"\x1b")
    good = wait(lambda: shown(latte) and not window(tokyo) and not window(None), 5)
    report("escape goes back everywhere", good, f"window {window(tokyo)}, tools {sum(written(latte) in colours(p) for p in tools)}")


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
    check_window()
    check_preview()
    if WIN:
        check_wsl_folder()
    check_restore()
finally:
    raw("server", "stop")
    time.sleep(2)
    shutil.rmtree(root, ignore_errors=True)
print("failures:", failures)
sys.exit(bool(failures))
