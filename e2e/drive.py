#!/usr/bin/env python3
"""Drive a live Liska in a browser from the command line, one step at a time.

    drive.py start                 start a throwaway Liska and print its screen
    drive.py keys ctrl+b v         press keys; also `type`, `click`, `drag`, `wheel`
    drive.py shot /tmp/x.png       take a picture
    drive.py stop                  stop it and delete its temporary home

Every acting command waits for the screen to settle and prints it.
"""
import argparse, json, os, socket, subprocess, sys, time
from pathlib import Path

IDLE_SECONDS = 30 * 60


def state_folder():
    folder = Path(f"/tmp/liska-e2e-{os.getuid()}")
    folder.mkdir(mode=0o700, exist_ok=True)
    info = folder.lstat()
    if folder.is_symlink() or info.st_uid != os.getuid() or info.st_mode & 0o077:
        raise SystemExit(f"{folder} is not a private folder of yours")
    return folder


def parser():
    top = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    top.add_argument("--name", default="default", help="which live Liska, when running several")
    sub = top.add_subparsers(dest="command", required=True, metavar="command")

    def command(name, text, *arguments):
        one = sub.add_parser(name, help=text, description=text)
        for flags, options in arguments:
            one.add_argument(*flags, **options)
        return one

    x, y = (("x",), {"type": int}), (("y",), {"type": int})
    start = command("start", "start a throwaway Liska (its own home, config, server and sample git project)")
    start.add_argument("--cols", type=int, default=160)
    start.add_argument("--rows", type=int, default=45)
    start.add_argument("--config", help="a file with extra Liska config")
    start.add_argument("--first-run", action="store_true", help="keep the first-run screens")
    start.add_argument("--headed", action="store_true", help="show the browser window")
    command("stop", "stop it and delete its temporary home")
    command("info", "print its folders, page address and panes")
    command("screen", "print the screen")
    command("shot", "save a picture of the screen", (("path",), {}))
    command("keys", "press keys in turn, e.g. `keys ctrl+b shift+v down enter`", (("keys",), {"nargs": "+"}))
    command("type", "type text", (("text",), {}))
    command("wait", "wait for text to appear, or with --gone to disappear", (("text",), {}), (("--gone",), {"action": "store_true"}),
            (("--timeout",), {"type": float, "default": 10}))
    command("find", "print every [column, row] where text starts", (("text",), {}))
    command("cell", "print one cell's character, colours and style", x, y)
    command("click", "click text, or a cell given as `click X Y`", (("target",), {"nargs": "+", "metavar": "TEXT | X Y"}),
            (("--button",), {"choices": ["left", "right", "middle"], "default": "left"}), (("--count",), {"type": int, "default": 1}))
    command("drag", "drag from one cell to another", *((((n,), {"type": int}) for n in ("x1", "y1", "x2", "y2"))),
            (("--hold",), {"choices": ["alt", "ctrl", "shift"]}), (("--no-drop",), {"action": "store_true", "help": "keep the button down"}))
    command("drop", "release the button after `drag --no-drop`", (("--hold",), {"choices": ["alt", "ctrl", "shift"]}))
    command("wheel", "turn the wheel over a cell; positive is down", x, y, (("notches",), {"type": int}))
    command("resize", "change the terminal's size", (("cols",), {"type": int}), (("rows",), {"type": int}))
    command("reattach", "start the client again after a detach")
    command("clipboard", "print what was last copied through the terminal")
    command("cli", "run `liska ...` against this server, e.g. `cli pane list`", (("args",), {"nargs": argparse.REMAINDER}))
    command("sh", "run a shell command in the sample project", (("line",), {}))
    return top


def serve(path, options):
    from playwright.sync_api import sync_playwright

    from liska_e2e import Bridge, Sandbox, Terminal

    listener = socket.socket(socket.AF_UNIX)
    with sync_playwright() as playwright:
        browser = playwright.chromium.launch(headless=not options["headed"])
        context, bridge = browser.new_context(), Bridge()
        config = Path(options["config"]).read_text() if options["config"] else ""
        sandbox = Sandbox(config=config, first_run=options["first_run"])
        try:
            live = {"t": Terminal(bridge, context, sandbox, cols=options["cols"], rows=options["rows"])}
            listener.bind(str(path))
            listener.listen()
            listener.settimeout(IDLE_SECONDS)
            while True:
                try:
                    connection, _ = listener.accept()
                except socket.timeout:
                    return
                with connection, connection.makefile("rw") as stream:
                    request = json.loads(stream.readline())
                    try:
                        reply = {"ok": True, "text": perform(request, live, bridge, context, sandbox)}
                    except (Exception, AssertionError) as error:
                        reply = {"ok": False, "text": f"{type(error).__name__}: {error}"}
                    if request["command"] == "stop":
                        live["t"].close()
                        sandbox.close()
                    stream.write(json.dumps(reply) + "\n")
                if request["command"] == "stop":
                    return
        finally:
            path.unlink(missing_ok=True)
            sandbox.close()
            browser.close()
            bridge.close()


def perform(r, live, bridge, context, sandbox):
    t, name = live["t"], r["command"]
    if name == "stop":
        return "stopped"
    if name == "info":
        return json.dumps({"project": str(sandbox.project), "config": str(sandbox.config), "home": str(sandbox.home), "liska": sandbox.binary,
                           "tools": sandbox.tools, "page": t.url, "client_closed": t.closed(), "panes": sandbox.panes()}, indent=1)
    if name == "cli":
        done = sandbox.run(*r["args"])
        return f"{done.stdout}{done.stderr}[exit {done.returncode}]"
    if name == "sh":
        done = subprocess.run(["/bin/bash", "-c", r["line"]], cwd=sandbox.project, env=sandbox.env, capture_output=True, text=True, timeout=60)
        return f"{done.stdout}{done.stderr}[exit {done.returncode}]"
    if name == "find":
        return json.dumps(t.find(r["text"]))
    if name == "cell":
        return json.dumps(t.cell(r["x"], r["y"]))
    if name == "clipboard":
        return json.dumps(t.clipboard())
    if name == "shot":
        t.settle()
        t.screenshot(r["path"])
        return r["path"]
    if name == "keys":
        t.keys(*r["keys"])
    elif name == "type":
        t.type(r["text"])
    elif name == "wait":
        (t.wait_gone if r["gone"] else t.wait_for)(r["text"], timeout=r["timeout"])
    elif name == "click":
        cell = [int(v) for v in r["target"]] if len(r["target"]) == 2 and all(v.isdigit() for v in r["target"]) else t.at(" ".join(r["target"]))
        t.click(*cell, button=r["button"], count=r["count"])
    elif name == "drag":
        t.drag((r["x1"], r["y1"]), (r["x2"], r["y2"]), hold=r["hold"], drop=not r["no_drop"])
    elif name == "drop":
        t.release(hold=r["hold"])
    elif name == "wheel":
        t.wheel(r["x"], r["y"], r["notches"])
    elif name == "resize":
        t.resize(r["cols"], r["rows"])
    elif name == "reattach":
        live["t"] = Terminal(bridge, context, sandbox, cols=t.cols, rows=t.rows)
        t.close()
        t = live["t"]
    t.settle()
    return t.screen()


def ask(path, request):
    with socket.socket(socket.AF_UNIX) as connection:
        connection.connect(str(path))
        with connection.makefile("rw") as stream:
            stream.write(json.dumps(request) + "\n")
            stream.flush()
            return json.loads(stream.readline())


def main():
    request = vars(parser().parse_args())
    name = request.pop("name")
    path = state_folder() / f"{name}.sock"
    if request["command"] == "start":
        if path.exists():
            try:
                ask(path, {"command": "screen"})
                raise SystemExit(f"'{name}' is already running; `stop` it first or pick another --name")
            except (ConnectionRefusedError, ValueError):
                path.unlink()
        log = path.with_suffix(".log")
        with open(log, "w") as output:
            server = subprocess.Popen([sys.executable, __file__, "_serve", str(path), json.dumps(request)], stdin=subprocess.DEVNULL,
                                      stdout=output, stderr=output, start_new_session=True, cwd=Path(__file__).parent)
        while not path.exists():
            if server.poll() is not None:
                raise SystemExit(f"did not start:\n{log.read_text()}")
            time.sleep(0.05)
        request = {"command": "screen"}
    try:
        reply = ask(path, request)
    except (FileNotFoundError, ConnectionRefusedError):
        raise SystemExit("no live Liska; run `drive.py start` first")
    print(reply["text"])
    raise SystemExit(not reply["ok"])


if __name__ == "__main__":
    if sys.argv[1:2] == ["_serve"]:
        serve(Path(sys.argv[2]), json.loads(sys.argv[3]))
    else:
        main()
