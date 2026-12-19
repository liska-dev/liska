#!/bin/sh
# Run the browser tests. Arguments go to pytest, e.g. `run.sh -k drag` or `run.sh --headed -n 0`.
# The first run installs what is missing, inside this folder.
set -eu
cd "$(dirname "$0")"
PATH=/usr/local/bin:/usr/bin:/bin:$HOME/.local/bin
if [ ! -x .venv/bin/python ]; then
    python3 -m venv --system-site-packages .venv
    .venv/bin/python -m pip install --quiet -r requirements.txt
    .venv/bin/python -m playwright install chromium
fi
[ -d node_modules/@xterm/xterm ] || npm ci --ignore-scripts --no-audit --no-fund
rm -rf results
exec .venv/bin/python -m pytest -n "${LISKA_E2E_WORKERS:-8}" "$@"
