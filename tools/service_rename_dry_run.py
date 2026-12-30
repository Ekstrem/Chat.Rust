#!/usr/bin/env python3
"""Preview the Rust identifier migration without modifying the scanned files.

Use --root on an exported pre-rename tree, or run on the current checkout to
check for leftovers. Comparison fixtures and historical evidence intentionally
retain legacy identities and are reviewed separately. Only --report writes output.
"""
from __future__ import annotations

import argparse
import os
import re
from collections import Counter
from pathlib import Path


ROOT = Path(__file__).resolve().parents[1]
SKIP_DIRS = {".git", ".tools", "target", "node_modules", ".venv", "__pycache__", "TestResults", "golden"}
SKIP_FILES = {
    "docs/Discovery/legacy-consumer-inventory.md", "tools/service_rename_dry_run.py",
    "tools/compare_agents.py", "tools/compare_messages.py", "tools/test_service_metrics.py",
}
LAYERS = ("domain", "domain-services", "internal-contracts", "application", "storage", "api", "tests")
SERVICES = {
    "chat-messages": "messages", "chat-agents": "agents", "chat-accesscontrol": "access-control",
    "chat-access": "access-control", "chat-board": "board",
}
CRATES = {f"chat-{layer}": f"messages-{layer}" for layer in LAYERS}
CRATES.update({old.replace("-", "_"): new.replace("-", "_") for old, new in CRATES.items()})


def replacements(path: str) -> dict[str, str]:
    if path.endswith("/exinfra.yaml"):
        # Never suggest changing a database role or Secret derived from the old name.
        rules = {"http://chat-accesscontrol:8092/": "http://access-control:8092/"}
        for old, new in SERVICES.items():
            rules[f"name: {old}"] = f"name: {new}"
            rules[f"service: {old}, job: chat"] = f"service: {new}, job: agents-communication"
        return rules
    rules = CRATES.copy()
    if path.endswith("/implementation-status.md"):
        return rules  # historical CI receipts
    rules.update(SERVICES)
    if path.startswith(("services/agents/", "docs/Discovery/Agents/")):
        rules["chat_service_info"] = "agents_service_info"
    elif path.startswith(("services/access-control/", "docs/Discovery/AccessControl/")):
        rules["chat_service_info"] = "access_control_service_info"
    else:
        for suffix in ("service_info", "sse_events_sent_total", "process_cpu_time_seconds_total",
                       "process_memory_working_set_bytes"):
            rules[f"chat_{suffix}"] = f"messages_{suffix}"
    return rules


def sources(root: Path):
    for base, dirs, names in os.walk(root):
        dirs[:] = sorted(d for d in dirs if d not in SKIP_DIRS)
        for name in sorted(names):
            path = Path(base) / name
            rel = path.relative_to(root).as_posix()
            if rel in SKIP_FILES or rel.startswith(("docs/service-naming-", "deploy/", "docker-compose.")):
                continue
            if path.suffix in {".rs", ".toml", ".lock", ".yml", ".yaml", ".py", ".md"} or name == "Dockerfile":
                yield rel, path


def report(root: Path) -> str:
    totals = Counter()
    changes = {}
    for rel, path in sources(root):
        rules = replacements(rel)
        alternatives = "|".join(map(re.escape, sorted(rules, key=len, reverse=True)))
        # Skip examples of retained DB roles and the local deploy/cqrs image.
        pattern = re.compile(rf"(?<!role: )(?<![\w-])(?:{alternatives})(?![\w-]|:cqrs-local)")
        lines = []
        for number, line in enumerate(path.read_text(encoding="utf-8-sig").splitlines(), 1):
            matches = pattern.findall(line)
            if matches:
                lines.append(number)
                totals.update((token, rules[token]) for token in matches)
        if lines:
            changes[rel] = lines
    moves = [layer for layer in LAYERS if (root / "crates" / f"chat-{layer}").is_dir()]
    out = ["# Dry-run: Rust service names", "",
           "Identifier candidates only. No source files were changed by this scan.",
           "Historical receipts, legacy comparisons and local deployment image tags are outside the automatic rules.",
           "", "| Before | After | Occurrences |", "|---|---|---:|"]
    for (old, new), count in sorted(totals.items()):
        out.append(f"| `{old}` | `{new}` | {count} |")
    out.extend(["", f"## Directory renames ({len(moves)})", ""])
    for layer in moves:
        out.append(f"- `crates/chat-{layer}` -> `crates/messages-{layer}`")
    out.extend(["", f"## Files with candidate replacements ({len(changes)})", ""])
    for rel, lines in sorted(changes.items()):
        out.append(f"- `{rel}`: {', '.join(map(str, lines))}")
    return "\n".join(out).rstrip() + "\n"


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--root", type=Path, default=ROOT, help="Chat.Rust checkout or exported source tree")
    parser.add_argument("--report", type=Path, help="optional Markdown output, relative to the current working directory")
    args = parser.parse_args()
    if not (args.root / "Cargo.toml").is_file() or not (args.root / "crates").is_dir():
        parser.error("--root must contain Cargo.toml and crates/")
    text = report(args.root)
    if args.report:
        args.report.write_text(text, encoding="utf-8", newline="\n")
    else:
        print(text, end="")


if __name__ == "__main__":
    main()
