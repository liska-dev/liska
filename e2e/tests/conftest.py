import sys
from pathlib import Path

import pytest
from playwright.sync_api import sync_playwright

sys.path.insert(0, str(Path(__file__).resolve().parent.parent))
from liska_e2e import Bridge, Sandbox, Terminal  # noqa: E402

RESULTS = Path(__file__).resolve().parent.parent / "results"


def pytest_addoption(parser):
    parser.addoption("--headed", action="store_true", help="show the browser")


@pytest.hookimpl(hookwrapper=True)
def pytest_runtest_makereport(item, call):
    report = (yield).get_result()
    if report.when == "call":
        item.failed = report.failed


@pytest.fixture(scope="session")
def browser(request):
    with sync_playwright() as playwright:
        browser = playwright.chromium.launch(headless=not request.config.getoption("--headed"))
        yield browser
        browser.close()


@pytest.fixture(scope="session")
def bridge():
    bridge = Bridge()
    yield bridge
    bridge.close()


@pytest.fixture
def start(browser, bridge, request):
    """start(config=..., first_run=..., cols=..., rows=...) runs a fresh Liska.
    start(sandbox=t.sandbox, args=[...]) adds a client to one that is running."""
    context = browser.new_context()
    terminals, sandboxes = [], []

    def make(sandbox=None, config="", first_run=False, env=None, **options):
        if sandbox is None:
            sandbox = Sandbox(config=config, first_run=first_run, env=env)
            sandboxes.append(sandbox)
        terminal = Terminal(bridge, context, sandbox, **options)
        terminals.append(terminal)
        if not first_run and "argv" not in options:
            terminal.wait_for("spaces")
            terminal.settle()
        return terminal

    yield make
    if getattr(request.node, "failed", False):
        folder = RESULTS / request.node.name.replace("/", "_")
        folder.mkdir(parents=True, exist_ok=True)
        for number, terminal in enumerate(terminals, 1):
            if not terminal.page.is_closed():
                terminal.screenshot(folder / f"terminal-{number}.png")
                (folder / f"terminal-{number}.txt").write_text(terminal.screen())
        for number, sandbox in enumerate(sandboxes, 1):
            for name, text in sandbox.logs().items():
                (folder / (name if len(sandboxes) == 1 else f"{number}-{name}")).write_text(text)
        print(f"pictures and logs: {folder}")
    errors = [error for terminal in terminals for error in terminal.errors]
    for terminal in terminals:
        terminal.close()
    for sandbox in sandboxes:
        sandbox.close()
    context.close()
    assert not errors, f"errors in the terminal page: {errors}"


@pytest.fixture
def t(start):
    """One Liska with the default config and one shell pane."""
    terminal = start()
    terminal.wait_for("$ ")
    return terminal


@pytest.fixture
def s(t):
    return t.sandbox
