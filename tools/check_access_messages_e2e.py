#!/usr/bin/env python3
"""Real Rust Messages + Rust AccessControl, isolated PostgreSQL, no dev/prod changes."""

import argparse
from contextlib import ExitStack
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import json
import os
from pathlib import Path
import subprocess
import sys
import threading
import uuid

import compare_messages as compare


def run(args):
    if os.environ.get("CHAT_CQRS_REPLICA_FIXTURE") != "true":
        raise ValueError("run under tools/with_cqrs_postgres.py with fresh loopback databases")
    messages_dsn = os.environ["CHAT_POSTGRES_URL"]
    access_dsn = os.environ["CHAT_READ_POSTGRES_URL"]
    output = args.out.resolve()
    output.mkdir(exist_ok=False, parents=True)
    source_sha = subprocess.check_output(["git", "rev-parse", "HEAD"], cwd=Path(__file__).resolve().parents[1], text=True).strip()
    machine = compare.token("Chat", "@Messages", "service")
    owner = compare.token("Chat", "@EX")
    author = compare.token("Chat", "@BE")
    fallback_calls = []

    class Fallback(BaseHTTPRequestHandler):
        def do_GET(self):
            fallback_calls.append(True)
            body = b'{"allowed":true,"reason":"HTTP control intentionally grants"}'
            self.send_response(200)
            self.send_header("Content-Type", "application/json")
            self.send_header("Content-Length", str(len(body)))
            self.end_headers()
            self.wfile.write(body)

        def log_message(self, *_):
            pass

    def rows(token):
        statement = f'''SELECT (SELECT count(*) FROM "Commands"."DomainEvents"
                                  WHERE "CorrelationToken" = '{token}'),
                               (SELECT count(*) FROM "ReadModel"."integration_events"
                                  WHERE "Payload"->>'correlationId' = '{token}')'''
        env = {key: value for key, value in os.environ.items() if not key.upper().startswith("PG")}
        raw = subprocess.check_output([args.psql, "-XqAt", "-w", "-v", "ON_ERROR_STOP=1", "-d", messages_dsn,
                                       "-c", statement], env=env, text=True, timeout=10).strip()
        return [int(value) for value in raw.split("|")]

    def send(base, target):
        token = uuid.uuid4()
        assert rows(token) == [0, 0]
        status, body = compare.result(base, "/messages/send", author, dict(
            correlationToken=str(token), product="Chat", role="@BE", to=target,
            text="Synthetic real AccessControl E2E"))
        return status, body, rows(token)

    evidence = {
        "scope": "real Rust Messages and Rust AccessControl on isolated PostgreSQL; not dev",
        "sourceSha": source_sha,
        "cases": {},
    }
    with ExitStack() as stack:
        fallback = stack.enter_context(ThreadingHTTPServer(("127.0.0.1", 0), Fallback))
        fallback_thread = threading.Thread(target=fallback.serve_forever, daemon=True)
        fallback_thread.start()
        stack.callback(fallback.shutdown)
        access_stack = ExitStack()
        stack.callback(access_stack.close)
        access_port, grpc_port = compare.allocate_listeners(2)
        access_settings = dict(
            AuthMode="required", CHAT_JWT_SIGNING_KEY=compare.KEY,
            CHAT_POSTGRES_URL=access_dsn, CHAT_READ_POSTGRES_URL=access_dsn,
            PORT=str(access_port), CHAT_ACCESS_CONTROL_GRPC_PORT=str(grpc_port),
        )
        access_base = access_stack.enter_context(compare.service(
            "access-control", [args.access_binary.resolve()], access_port, access_settings, output))
        compare.grant(access_base, owner, "write", "grant", "Chat", "@BE", "@TE@XDiary")
        compare.grant(access_base, owner, "read", "grant", "Chat", "@BE", "XDiary")

        def messages_run(name, transport, action):
            messages_port = compare.allocate_listeners(1)[0]
            settings = dict(
                DEPLOYMENT_PROFILE="BudgetCqrs", AuthMode="required",
                CHAT_POSTGRES_URL=messages_dsn, CHAT_READ_POSTGRES_URL=messages_dsn,
                CHAT_LISTEN_ADDR=f"127.0.0.1:{messages_port}",
                CHAT_JWT_SIGNING_KEY=compare.KEY,
                CHAT_ACCESS_CONTROL_TOKEN=machine,
                CHAT_ACCESS_CONTROL_TRANSPORT=transport,
                CHAT_ACCESS_CONTROL_URL=f"http://127.0.0.1:{fallback.server_port}",
            )
            if transport == "grpc":
                settings["CHAT_ACCESS_CONTROL_GRPC_URL"] = f"http://127.0.0.1:{grpc_port}"
            else:
                settings["CHAT_ACCESS_CONTROL_URL"] = access_base
            messages_stack = ExitStack()
            stack.callback(messages_stack.close)
            base = messages_stack.enter_context(compare.service(
                f"messages-{name}", [args.messages_binary.resolve()], messages_port, settings, output))
            assert compare.result(base, "/messages/recent")[0] == 401
            return action(base)

        def record_allow(name, base):
            status, _, committed = send(base, "@TE@XDiary")
            assert status == 200 and committed == [1, 1], (name, status, committed)
            evidence["cases"][name] = dict(send=status, eventStoreRows=committed[0], journalRows=committed[1])

        def record_deny(name, base):
            status, _, committed = send(base, "@AR@XDiary")
            assert status == 403 and committed == [0, 0], (name, status, committed)
            evidence["cases"][name] = dict(send=status, eventStoreRows=committed[0], journalRows=committed[1])

        messages_run("http", "http", lambda base: (record_allow("httpAllow", base), record_deny("httpDeny", base)))
        messages_run("grpc", "grpc", lambda base: (record_allow("grpcAllow", base), record_deny("grpcDeny", base)))
        access_stack.close()
        messages_run("grpc-stopped", "grpc", lambda base: record_deny("stopped", base))
        assert not fallback_calls, "Messages called HTTP after selecting gRPC"
    evidence["httpFallbackCalls"] = len(fallback_calls)
    receipt = json.dumps(evidence, ensure_ascii=False, indent=2)
    (output / "access-messages-e2e.json").write_text(receipt + "\n", encoding="utf-8")
    print(receipt)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--messages-binary", type=Path, required=True)
    parser.add_argument("--access-binary", type=Path, required=True)
    parser.add_argument("--psql", required=True)
    parser.add_argument("--out", type=Path, required=True, help="new directory for logs and receipt")
    run(parser.parse_args())


if __name__ == "__main__":
    main()
