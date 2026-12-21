"""Runs Liska in a terminal inside a browser page, driven by Playwright.

Three parts:
  Bridge    a local web server that joins a pseudo-terminal to a browser page
  Sandbox   a temporary home with its own config, server and sample project
  Terminal  one page showing one Liska client: real keys, mouse and pixels

Nothing here reads or writes the user's own Liska config, sessions or server.
"""
import asyncio, fcntl, json, os, re, secrets, shutil, signal, struct, subprocess, tempfile, termios, threading, time
from pathlib import Path

from aiohttp import WSMsgType, web

HERE = Path(__file__).resolve().parent
REPO = HERE.parent
TIMEOUT = float(os.environ.get("LISKA_E2E_TIMEOUT", "10"))
# Liska holds a lone Esc for 150 ms while it uses the mouse (src/raw_input.rs); a person never types that fast.
ESC_HOLD = 0.2
STATIC = {
    "xterm.js": "@xterm/xterm/lib/xterm.js",
    "xterm.css": "@xterm/xterm/css/xterm.css",
    "addon-unicode11.js": "@xterm/addon-unicode11/lib/addon-unicode11.js",
}


def find_binary(name, variable):
    """The program under test: the variable, else the newest build."""
    if os.environ.get(variable):
        return os.path.abspath(os.environ[variable])
    target = os.environ.get("CARGO_TARGET_DIR")
    places = [REPO / "target", REPO / "tools/target", REPO.parent / "liska-build/linux"]
    places += [Path(target)] if target else []
    found = [p for place in places for p in (place / name, place / "release" / name, place / "debug" / name) if p.is_file()]
    if not found:
        raise SystemExit(f"{name} is not built. Build it, or set {variable} to its path.")
    return str(max(found, key=lambda p: p.stat().st_mtime))


def wait_until(check, what, timeout=TIMEOUT, interval=0.03):
    """Poll `check` until it returns something true; fail with `what` if it never does."""
    end = time.monotonic() + timeout
    while True:
        value = check()
        if value:
            return value
        if time.monotonic() > end:
            raise AssertionError(f"not within {timeout:g} s: {what() if callable(what) else what}")
        time.sleep(interval)


class Pty:
    """A program on a pseudo-terminal. Output is kept until a page connects."""

    def __init__(self, argv, env, cwd, cols, rows):
        self.master, slave = os.openpty()
        self.resize(cols, rows)
        # `setsid --ctty` gives the program this terminal as its controlling terminal.
        self.process = subprocess.Popen(["/usr/bin/setsid", "--ctty", *argv], env=env, cwd=cwd, stdin=slave, stdout=slave, stderr=slave)
        os.close(slave)
        self.sent = 0
        self.last_output = time.monotonic()

    def resize(self, cols, rows):
        fcntl.ioctl(self.master, termios.TIOCSWINSZ, struct.pack("HHHH", rows, cols, 0, 0))

    def close(self):
        if self.process.poll() is None:
            self.process.send_signal(signal.SIGHUP)
            try:
                self.process.wait(5)
            except subprocess.TimeoutExpired:
                self.process.kill()
                self.process.wait()


class Bridge:
    """Serves the page and carries bytes both ways. Local only, and every
    terminal has a secret token: anyone who can connect can type into it."""

    def __init__(self):
        self.ptys = {}
        self.loop = asyncio.new_event_loop()
        ready = threading.Event()
        threading.Thread(target=self._run, args=(ready,), daemon=True).start()
        if not ready.wait(10):
            raise RuntimeError("the local web server did not start")

    def _run(self, ready):
        asyncio.set_event_loop(self.loop)
        app = web.Application()
        app.add_routes([web.get("/", self._page), web.get("/static/{name}", self._static), web.get("/ws", self._socket)])
        self.runner = web.AppRunner(app)
        self.loop.run_until_complete(self.runner.setup())
        site = web.TCPSite(self.runner, "127.0.0.1", 0)
        self.loop.run_until_complete(site.start())
        self.port = site._server.sockets[0].getsockname()[1]
        ready.set()
        self.loop.run_forever()

    async def _page(self, request):
        return web.FileResponse(HERE / "page/index.html")

    async def _static(self, request):
        path = HERE / "node_modules" / STATIC.get(request.match_info["name"], "missing")
        if not path.is_file():
            raise web.HTTPNotFound(text="run `npm ci` in e2e/")
        return web.FileResponse(path)

    async def _socket(self, request):
        pty = self.ptys.get(request.query.get("token", ""))
        if pty is None:
            raise web.HTTPForbidden()
        ws = web.WebSocketResponse(max_msg_size=0)
        await ws.prepare(request)
        output = asyncio.Queue()

        def readable():
            try:
                data = os.read(pty.master, 65536)
            except OSError:  # the program has exited
                data = b""
            if not data:
                self.loop.remove_reader(pty.master)
            output.put_nowait(data)

        async def pump():
            while data := await output.get():
                pty.sent += len(data)
                pty.last_output = time.monotonic()
                await ws.send_bytes(data)
            await ws.close()

        self.loop.add_reader(pty.master, readable)
        pumping = asyncio.ensure_future(pump())
        try:
            async for message in ws:
                if message.type == WSMsgType.BINARY:
                    os.write(pty.master, message.data)
                elif message.type == WSMsgType.TEXT:
                    pty.resize(**json.loads(message.data))
        except OSError:
            pass
        finally:
            self.loop.remove_reader(pty.master)
            pumping.cancel()
        return ws

    def add(self, pty):
        token = secrets.token_urlsafe(24)
        self.ptys[token] = pty
        return token

    def close(self):
        async def stop():
            await self.runner.cleanup()
            self.loop.stop()

        asyncio.run_coroutine_threadsafe(stop(), self.loop)


GIT_ENV = {"GIT_AUTHOR_NAME": "t", "GIT_AUTHOR_EMAIL": "t@example.invalid", "GIT_COMMITTER_NAME": "t",
           "GIT_COMMITTER_EMAIL": "t@example.invalid", "GIT_CONFIG_NOSYSTEM": "1"}
# Looking at the repository must not lock it while Liska's git pane works on it.
LOOK_ONLY = {"GIT_OPTIONAL_LOCKS": "0"}


class Sandbox:
    """A temporary home: config, state, sockets, and a git project to work on."""

    def __init__(self, config="", first_run=False, env=None):
        self.binary = find_binary("liska", "LISKA_BIN")
        self.tools = find_binary("liska-tools", "LISKA_TOOLS_BIN")
        # Short, because a Unix socket path must fit in 108 bytes.
        self.root = Path(tempfile.mkdtemp(prefix="lk-"))
        self.home, self.bin, self.project = self.root / "h", self.root / "bin", self.root / "h/proj"
        self.config = self.home / ".config/liska/config.toml"
        for folder in (self.config.parent, self.bin, self.project / "src", self.root / "run"):
            folder.mkdir(parents=True)
        (self.root / "run").chmod(0o700)
        self.env = {
            "HOME": str(self.home), "PATH": f"{self.bin}:/usr/bin:/bin", "SHELL": "/bin/bash", "LANG": "C.UTF-8",
            "TERM": "xterm-256color", "COLORTERM": "truecolor", "LISKA_TOOLS_PATH": self.tools,
            "XDG_CONFIG_HOME": f"{self.home}/.config", "XDG_STATE_HOME": f"{self.home}/.state",
            "XDG_DATA_HOME": f"{self.home}/.data", "XDG_CACHE_HOME": f"{self.home}/.cache",
            "XDG_RUNTIME_DIR": f"{self.root}/run", **GIT_ENV, **(env or {}),
        }
        (self.home / ".bashrc").write_text("PS1='$ '\n")
        (self.home / ".hushlogin").touch()
        if not first_run:
            self.config.write_text("onboarding = false\n" + config)
        elif config:
            self.config.write_text(config)
        self.write("README.md", "# Sample Heading\n\nSome *body* text.\n\n- item one\n- item two\n\n[other page](docs.md)\n")
        self.write("docs.md", "# Other Page\n\nReached by a link.\n")
        self.write("src/main.rs", 'fn main() {\n    println!("hi");\n}\n')
        self.git("init", "-q", "-b", "main")
        self.git("add", "-A")
        self.git("commit", "-qm", "first")

    def write(self, name, text):
        path = self.project / name
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(text)
        return path

    def read(self, name):
        return (self.project / name).read_text()

    def program(self, name, text):
        """Put a script on the PATH of every pane."""
        path = self.bin / name
        path.write_text(text)
        path.chmod(0o755)
        return path

    def git(self, *args):
        return subprocess.run(["git", *args], cwd=self.project, env={**self.env, **LOOK_ONLY}, check=True, capture_output=True, text=True, timeout=20).stdout

    def run(self, *args, **options):
        """Run the liska command line; returns the finished process."""
        options = {"env": self.env, "cwd": self.project, "capture_output": True, "text": True, "errors": "replace", "timeout": 30, **options}
        return subprocess.run([self.binary, *map(str, args)], **options)

    def cli(self, *args):
        done = self.run(*args)
        assert done.returncode == 0, f"liska {' '.join(map(str, args))}: {done.stdout}{done.stderr}"
        try:
            return json.loads(done.stdout)["result"]
        except (ValueError, KeyError, TypeError):
            return done.stdout

    def panes(self):
        return self.cli("pane", "list")["panes"]

    def focused(self):
        """The focused pane's id."""
        def ask():
            workspace = next((w for w in self.workspaces() if w["focused"]), None)
            return workspace and next((p["pane_id"] for p in self.panes() if p["focused"] and p["tab_id"] == workspace["active_tab_id"]), None)
        # Two questions: the focus may move between them, and then no pane fits.
        return wait_until(ask, "no pane has the focus")

    def wait_panes(self, count):
        return wait_until(lambda: len(found := self.panes()) == count and found, lambda: f"{count} panes, have {self.panes()}")

    def tabs(self):
        return self.cli("tab", "list")["tabs"]

    def workspaces(self):
        return self.cli("workspace", "list")["workspaces"]

    def rects(self, pane=None):
        """Pane id to its rectangle in cells, for the tab that holds `pane`."""
        layout = self.cli("pane", "layout", *(("--pane", pane) if pane else ()))["layout"]
        return {p["pane_id"]: p.get("rect") or p.get("area") for p in layout["panes"]}

    def text(self, pane):
        """What the pane's program shows, without Liska's frame."""
        return self.run("pane", "read", pane, "--source", "visible").stdout

    def processes(self):
        """Everything still running that was started from this sandbox."""
        mark = f"HOME={self.home}".encode()
        found = []
        for entry in Path("/proc").iterdir():
            if entry.name.isdigit():
                try:
                    if mark in (entry / "environ").read_bytes().split(b"\0"):
                        found.append(int(entry.name))
                except OSError:
                    pass
        return found

    def logs(self):
        return {p.name: p.read_text(errors="replace")[-20000:] for p in self.root.rglob("*.log") if p.is_file()}

    def close(self):
        try:
            self.run("server", "stop", timeout=10)
        except subprocess.TimeoutExpired:
            pass
        end = time.monotonic() + 5
        while self.processes() and time.monotonic() < end:
            time.sleep(0.03)
        for pid in self.processes():
            try:
                os.kill(pid, signal.SIGKILL)
            except ProcessLookupError:
                pass
        shutil.rmtree(self.root, ignore_errors=True)


NAMES = {"ctrl": "Control", "alt": "Alt", "shift": "Shift", "enter": "Enter", "esc": "Escape", "tab": "Tab", "space": "Space",
         "backspace": "Backspace", "delete": "Delete", "insert": "Insert", "home": "Home", "end": "End", "up": "ArrowUp",
         "down": "ArrowDown", "left": "ArrowLeft", "right": "ArrowRight", "pageup": "PageUp", "pagedown": "PageDown", "minus": "-"}


def key_name(key):
    """Liska's spelling ("ctrl+b", "shift+v") in Playwright's ("Control+b", "Shift+V")."""
    *held, last = key.split("+") if key != "+" else ["+"]
    last = NAMES.get(last.lower(), last.upper() if re.fullmatch(r"f\d+", last) else last)
    if "shift" in held and len(last) == 1:
        last = last.upper()
    return "+".join([NAMES[name.lower()] for name in held] + [last])


class Terminal:
    """A browser page with one program in it, by default a Liska client."""

    def __init__(self, bridge, context, sandbox, args=(), cols=160, rows=45, argv=None, light=False):
        self.sandbox, self.cols, self.rows = sandbox, cols, rows
        self.pty = Pty(argv or [sandbox.binary, *args], sandbox.env, sandbox.project, cols, rows)
        self.page = context.new_page()
        self.errors = []
        self.esc_until = self.last_input = 0
        self.page.on("pageerror", lambda error: self.errors.append(str(error)))
        self.page.set_viewport_size({"width": cols * 9 + 40, "height": rows * 18 + 40})
        self.url = f"http://127.0.0.1:{bridge.port}/?token={bridge.add(self.pty)}&cols={cols}&rows={rows}" + "&light=1" * light
        self.page.goto(self.url)
        self.page.wait_for_function("window.liska && liska.parsed > 0")

    # Reading

    def lines(self):
        return self.page.evaluate("liska.screen()")

    def screen(self):
        return "\n".join(line.rstrip() for line in self.lines())

    def shows(self, *texts):
        screen = "\n".join(self.lines())
        return all(text in screen for text in texts)

    def find(self, text):
        """Every [column, row] where `text` starts."""
        return self.page.evaluate("text => liska.find(text)", text)

    def at(self, text, nth=0):
        """Wait for `text` and return the cell in its middle."""
        hits = wait_until(lambda: (found := self.find(text)) and len(found) > max(nth, 0) and found, lambda: self._missing(text))
        x, y = hits[nth]
        return x + len(text) // 2, y

    def cell(self, x, y):
        return self.page.evaluate("([x, y]) => liska.cell(x, y)", [x, y])

    def title(self):
        return self.page.evaluate("liska.title")

    def clipboard(self):
        """The last text a program copied through the terminal."""
        return self.page.evaluate("liska.clipboard")

    def closed(self):
        return self.page.evaluate("liska.closed")

    def settle(self, quiet=0.12, timeout=3):
        """Wait until nothing has been sent or drawn for a moment. Gives up quietly: some screens animate."""
        self._after_esc()
        end = time.monotonic() + timeout
        while time.monotonic() < end:
            idle = time.monotonic() - max(self.pty.last_output, self.last_input)
            if idle >= quiet and self.page.evaluate("liska.parsed") >= self.pty.sent:
                return
            time.sleep(max(0.01, quiet - idle))

    def _missing(self, *texts):
        return f"{' and '.join(map(repr, texts))} on screen:\n{self.screen()}"

    def wait_for(self, *texts, timeout=TIMEOUT):
        wait_until(lambda: self.shows(*texts), lambda: self._missing(*texts), timeout)

    def wait_gone(self, text, timeout=TIMEOUT):
        wait_until(lambda: not self.shows(text), lambda: f"still shown: {text!r}\n{self.screen()}", timeout)

    # Acting

    def _after_esc(self):
        """Let a lone Esc through before more input, or the two would arrive as one Alt combination."""
        time.sleep(max(0, self.esc_until - time.monotonic()))

    def _acted(self):
        self.last_input = time.monotonic()

    def keys(self, *keys):
        for key in keys:
            self._after_esc()
            self.page.keyboard.press(key_name(key))
            if key == "esc":
                self.esc_until = time.monotonic() + ESC_HOLD
        self._acted()

    def prefix(self, *keys):
        self.keys("ctrl+b", *keys)

    def type(self, text):
        self._after_esc()
        self.page.keyboard.type(text)
        self._acted()

    def run(self, command, shows=None):
        self.type(command)
        self.keys("enter")
        if shows:
            self.wait_for(shows)

    def _pixel(self, x, y):
        box = self.page.locator(".xterm-screen").bounding_box()
        return box["x"] + (x + 0.5) * box["width"] / self.cols, box["y"] + (y + 0.5) * box["height"] / self.rows

    def move(self, x, y):
        self._after_esc()
        self.page.mouse.move(*self._pixel(x, y))

    def click(self, x, y, button="left", count=1):
        self._after_esc()
        self.page.mouse.click(*self._pixel(x, y), button=button, click_count=count)
        self._acted()

    def click_text(self, text, nth=0, **options):
        self.click(*self.at(text, nth), **options)

    def wheel(self, x, y, notches):
        self.move(x, y)
        for _ in range(abs(notches)):
            self.page.mouse.wheel(0, 100 if notches > 0 else -100)
        self._acted()

    def drag(self, start, *path, hold=None, drop=True):
        """Press at `start`, move through `path`, release. With drop=False the button stays down."""
        if hold:
            self.page.keyboard.down(NAMES[hold])
        self.move(*start)
        self.page.mouse.down()
        for x, y in path:
            self.page.mouse.move(*self._pixel(x, y), steps=8)
        self._acted()
        if drop:
            self.settle(quiet=0.05)
            self.page.mouse.up()
            if hold:
                self.page.keyboard.up(NAMES[hold])
            self._acted()

    def spot(self, pane, across=0.5, down=0.5):
        """The screen cell at a fraction of a pane's width and height."""
        rects = self.sandbox.rects(pane)
        right = max(r["x"] + r["width"] for r in rects.values())
        bottom = max(r["y"] + r["height"] for r in rects.values())
        area = rects[pane]
        # Panes fill the right and bottom of the screen, after the sidebar and the tab row.
        x = self.cols - right + area["x"] + min(int(area["width"] * across), area["width"] - 1)
        return x, self.rows - bottom + area["y"] + min(int(area["height"] * down), area["height"] - 1)

    def release(self, hold=None):
        self.page.mouse.up()
        self._acted()
        if hold:
            self.page.keyboard.up(NAMES[hold])

    def resize(self, cols, rows):
        self.cols, self.rows = cols, rows
        self.page.set_viewport_size({"width": cols * 9 + 40, "height": rows * 18 + 40})
        self.page.evaluate("([cols, rows]) => liska.term.resize(cols, rows)", [cols, rows])
        self._acted()

    def screenshot(self, path):
        Path(path).parent.mkdir(parents=True, exist_ok=True)
        self.page.locator(".xterm-screen").screenshot(path=str(path))

    def close(self):
        self.page.close()
        self.pty.close()
