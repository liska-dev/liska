#!/usr/bin/env python3
"""Stands in for Claude Code: the busy screen, then after Enter the idle prompt."""
import sys

BUSY = "\x1b]0;\u280b task\x07\r\n* Thinking\u2026 (3s \u00b7 esc to interrupt)\r\n"
RULE = "\u2500" * 60
IDLE = f"\x1b[2J\x1b[H\x1b]0;\u2733 Claude Code\x07{RULE}\r\n\u276f \r\n{RULE}\r\n  ? for shortcuts\r\n"
for screen in (BUSY, IDLE):
    print(screen, end="", flush=True)
    sys.stdin.readline()
