#!/usr/bin/env python3
"""Dry-run of the Rust service renaming plan (docs/service-naming-plan.md).

Reads the repository, applies the planned identifier renames IN MEMORY and reports
which files and lines would change, per rule, plus every remaining `chat-`/`chat_`
occurrence that no rule covers (so the plan can be checked for completeness).
It never writes to the working tree. Exit code 0 when the scan completed.
"""
from __future__ import annotations

import argparse
import os
import re
import sys
from collections import defaultdict
from dataclasses import dataclass, field

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
SKIP_DIRS = {".git", ".tools", "target", "node_modules", ".venv", "TestResults"}
TEXT_EXT = {".rs", ".toml", ".lock", ".yml", ".yaml", ".py", ".md", ".dockerfile", ".json", ".proto"}
# Files whose bare service tokens are NOT renamed: exinfra keeps db roles/secrets, deploy/compose keep local
# image and container tags, the plan/report describe the old names, compare_agents compares both stacks.
BARE_IDENTITY_SKIP = (
    "exinfra.yaml", "deploy/cqrs/", "docker-compose.", "docs/service-naming-plan.md",
    "docs/service-naming-dry-run-report.md", "docs/Discovery/legacy-consumer-inventory.md",
    "tools/compare_agents.py", "tools/service_rename_dry_run.py",
)
BARE_IDENTITY = [
    ("messages", "messages"),
    ("agents", "agents"),
    ("chat-accesscontrol", "access-control"),
    ("access-control", "access-control"),
    ("board", "board"),
]

# Ordered: longest snake tokens first so chat_domain_services is not split into chat_domain.
CRATE_TOKENS = [
    ("chat_domain_services", "messages_domain_services"),
    ("chat_domain", "messages_domain"),
    ("chat_internal_contracts", "messages_internal_contracts"),
    ("chat_application", "messages_application"),
    ("chat_storage", "messages_storage"),
    ("chat_api", "messages_api"),
    ("chat_tests", "messages_tests"),
]
CRATE_HYPHEN = [
    ("chat-domain-services", "messages-domain-services"),
    ("chat-domain", "messages-domain"),
    ("chat-internal-contracts", "messages-internal-contracts"),
    ("chat-application", "messages-application"),
    ("chat-storage", "messages-storage"),
    ("chat-api", "messages-api"),
    ("chat-tests", "messages-tests"),
]


@dataclass
class Rule:
    name: str
    pattern: re.Pattern[str]
    replacement: str
    files: dict[str, int] = field(default_factory=lambda: defaultdict(int))
    lines: int = 0


def snake(token: str) -> re.Pattern[str]:
    return re.compile(rf"(?<![A-Za-z0-9_]){re.escape(token)}(?![A-Za-z0-9_])")


def hyphen(token: str) -> re.Pattern[str]:
    return re.compile(rf"(?<![A-Za-z0-9_-]){re.escape(token)}(?![A-Za-z0-9_-])")


def build_rules() -> list[Rule]:
    rules = [Rule(f"crate snake {a} -> {b}", snake(a), b) for a, b in CRATE_TOKENS]
    rules += [Rule(f"crate kebab {a} -> {b}", hyphen(a), b) for a, b in CRATE_HYPHEN]

    # Service identity strings: only the quoted / labelled forms, never bare `Chat` types.
    identity = [
        (r'"messages"', '"messages"'),
        (r'"agents"', '"agents"'),
        (r'"access-control"', '"access-control"'),
        (r'"board"', '"board"'),
        (r"(?m)^name:\s*chat-messages\s*$", "name: messages"),
        (r"(?m)^name:\s*chat-agents\s*$", "name: agents"),
        (r"(?m)^name:\s*chat-accesscontrol\s*$", "name: access-control"),
        (r"(?m)^name:\s*chat-board\s*$", "name: board"),
        (r"service:\s*chat-messages,\s*job:\s*chat\b", "service: messages, job: agents-communication"),
        (r"service:\s*chat-agents,\s*job:\s*chat\b", "service: agents, job: agents-communication"),
        (r"service:\s*chat-accesscontrol,\s*job:\s*chat\b", "service: access-control, job: agents-communication"),
        (r"service:\s*chat-board,\s*job:\s*chat\b", "service: board, job: agents-communication"),
        (r"http://access-control:8092/", "http://access-control:8092/"),
    ]
    for pattern, replacement in identity:
        rules.append(Rule(f"identity {pattern}", re.compile(pattern), replacement))

    # Metric families. The identity gauge is renamed per service by file location.
    rules.append(Rule("metric messages_sse_events_sent_total", snake("messages_sse_events_sent_total"), "messages_sse_events_sent_total"))
    rules.append(Rule("metric messages_process_cpu_time_seconds_total", snake("messages_process_cpu_time_seconds_total"), "messages_process_cpu_time_seconds_total"))
    rules.append(Rule("metric messages_process_memory_working_set_bytes", snake("messages_process_memory_working_set_bytes"), "messages_process_memory_working_set_bytes"))
    return rules


# The identity gauge is renamed per owning service; golden result files (*.json) are historic and stay.
SERVICE_INFO = {
    "crates/chat-api": "messages_service_info",
    "services/agents": "agents_service_info",
    "services/access-control": "access_control_service_info",
    "tools/compare_messages.py": "messages_service_info",
    "docs/Discovery/Agents": "agents_service_info",
    "docs/Discovery/AccessControl": "access_control_service_info",
    "docs/Discovery/Messages": "messages_service_info",
    "README.md": "messages_service_info",
}
BARE_IDENTITY_SKIP_PREFIXES = tuple(p.replace("\\", "/") for p in BARE_IDENTITY_SKIP)
BARE_PATTERNS = [(re.compile(rf"(?<![A-Za-z0-9_-]){re.escape(old)}(?![a-z-])"), new) for old, new in BARE_IDENTITY]


def iter_files() -> list[str]:
    found: list[str] = []
    for base, dirs, files in os.walk(ROOT):
        dirs[:] = sorted(d for d in dirs if d not in SKIP_DIRS)
        for name in sorted(files):
            path = os.path.join(base, name)
            if name == "service_rename_dry_run.py" or name.startswith("service-naming-"):
                continue  # the tool itself and the plan/report describe the old names
            ext = os.path.splitext(name)[1].lower()
            if ext in TEXT_EXT or name.startswith("Dockerfile") or name == "Cargo.lock":
                found.append(path)
    return found


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--report", help="write a markdown report to this path (relative to repo root)")
    parser.add_argument("--apply", action="store_true", help="write the renamed content back (the directory moves are done with git mv)")
    args = parser.parse_args()

    rules = build_rules()
    changed_files: dict[str, list[tuple[int, str, str]]] = {}
    leftovers: dict[str, list[tuple[int, str]]] = defaultdict(list)
    leftover_re = re.compile(r"(?<![A-Za-z0-9_])chat[-_](?!kebab)[a-z][a-z0-9_-]*")
    per_service: dict[str, int] = defaultdict(int)
    per_service_lines = 0
    bare: dict[str, int] = defaultdict(int)
    bare_lines = 0

    for path in iter_files():
        rel = os.path.relpath(path, ROOT).replace("\\", "/")
        try:
            with open(path, encoding="utf-8") as handle:
                lines = handle.read().splitlines()
        except (UnicodeDecodeError, OSError):
            continue
        hits: list[tuple[int, str, str]] = []
        new_lines: list[str] = []
        for number, line in enumerate(lines, start=1):
            new_line = line
            for rule in rules:
                new_line, count = rule.pattern.subn(rule.replacement, new_line)
                if count:
                    rule.files[rel] += count
                    rule.lines += count
            service = next((prefix for prefix in SERVICE_INFO if rel.startswith(prefix)), None)
            if service and not rel.endswith(".json"):
                gauge = snake("chat_service_info")
                new_line, count = gauge.subn(SERVICE_INFO[service], new_line)
                if count:
                    per_service[rel] += count
                    per_service_lines += count
            # Docs, tools and Rust integration tests spell the service identity without quotes too
            # (e.g. service=\"chat-agents\" inside a Rust string literal).
            identity_scope = rel.endswith(".md") or rel.startswith("tools/") or (rel.endswith(".rs") and "/tests/" in rel)
            if not rel.startswith(BARE_IDENTITY_SKIP_PREFIXES) and identity_scope:
                for pattern, replacement in BARE_PATTERNS:
                    new_line, count = pattern.subn(replacement, new_line)
                    if count:
                        bare[rel] += count
                        bare_lines += count
            new_lines.append(new_line)
            if new_line != line:
                hits.append((number, line, new_line))
            for match in leftover_re.finditer(new_line):
                token = match.group(0)
                if token in {"chat-", "chat_"}:
                    continue
                leftovers[rel].append((number, token))
        if hits:
            changed_files[rel] = hits
            if args.apply:
                with open(path, "w", encoding="utf-8", newline="\n") as handle:
                    handle.write("\n".join(new_lines) + ("\n" if lines else ""))

    # Report
    out: list[str] = []
    out.append("# Dry-run: service renaming (docs/service-naming-plan.md)")
    out.append("")
    out.append("The working tree was modified." if args.apply else "Nothing in the working tree was modified. Counts are in-memory replacements.")
    out.append("")
    out.append("## Rules")
    out.append("")
    out.append("| Rule | Files | Replacements |")
    out.append("|---|---|---|")
    for rule in rules:
        out.append(f"| `{rule.name}` | {len(rule.files)} | {rule.lines} |")
    per_rule_extra = [
        ("metric chat_service_info (per service: messages/agents/access_control)", per_service, per_service_lines),
        ("bare service names in docs and tools (exinfra roles, deploy, compose, plan excluded)", bare, bare_lines),
    ]
    for name, files, count in per_rule_extra:
        out.append(f"| `{name}` | {len(files)} | {count} |")
    out.append("")
    out.append(f"## Files that would change ({len(changed_files)})")
    out.append("")
    for rel in sorted(changed_files):
        out.append(f"- `{rel}` — {len(changed_files[rel])} line(s)")
    out.append("")
    out.append("## Directory renames (manual, 7)")
    out.append("")
    for old, new in [("chat-domain", "messages-domain"), ("chat-domain-services", "messages-domain-services"),
                     ("chat-internal-contracts", "messages-internal-contracts"), ("chat-application", "messages-application"),
                     ("chat-storage", "messages-storage"), ("chat-api", "messages-api"), ("chat-tests", "messages-tests")]:
        out.append(f"- `crates/{old}` -> `crates/{new}`")
    out.append("")
    out.append("## Remaining `chat-`/`chat_` tokens not covered by rules (stay unchanged by decision)")
    out.append("")
    if not leftovers:
        out.append("none")
    for rel in sorted(leftovers):
        tokens = sorted({token for _, token in leftovers[rel]})
        out.append(f"- `{rel}`: {', '.join(f'`{t}`' for t in tokens)}")
    out.append("")
    report = "\n".join(out)
    print(report)
    if args.report:
        with open(os.path.join(ROOT, args.report), "w", encoding="utf-8", newline="\n") as handle:
            handle.write(report + "\n")
    return 0


if __name__ == "__main__":
    sys.exit(main())
