#!/usr/bin/env python3
"""Local MRD-001 check: real Rust host + gRPC fixture + PostgreSQL, never a dev receipt."""

import argparse
import concurrent.futures
from contextlib import ExitStack
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import json
import os
from pathlib import Path
import subprocess
import sys
import threading
from urllib.parse import urlsplit
import uuid

import compare_messages as compare


def run(args):
    if os.environ.get("CHAT_CQRS_REPLICA_FIXTURE") != "true":
        raise ValueError("run under tools/with_cqrs_postgres.py with fresh loopback databases")
    dsn = os.environ.get("CHAT_POSTGRES_URL", "")
    endpoint = urlsplit(dsn)
    if endpoint.hostname != "127.0.0.1" or endpoint.username != "postgres" or endpoint.path != "/command" or not endpoint.port:
        raise ValueError("unexpected PostgreSQL fixture DSN")

    import grpc
    from grpc_tools import protoc

    binary = args.binary.resolve(strict=True)
    output = args.out.resolve()
    output.mkdir(exist_ok=False, parents=True)
    generated = output / "generated"
    generated.mkdir()
    proto = Path(__file__).resolve().parents[1] / "crates/messages-storage/proto/access-verdict-v1.proto"
    # Python generator requires an identifier-safe basename. Copy unchanged bytes.
    wire = generated / "access_verdict_v1.proto"
    wire.write_bytes(proto.read_bytes())
    rc = protoc.main(["grpc_tools.protoc", f"-I{generated}", f"--python_out={generated}",
                      f"--grpc_python_out={generated}", str(wire)])
    if rc:
        raise RuntimeError(f"fixture protoc failed: {rc}")
    sys.path.insert(0, str(generated))
    import access_verdict_v1_pb2 as pb
    import access_verdict_v1_pb2_grpc as services

    machine = compare.token("Chat", "@Messages", "service")
    author = compare.token("GrpcSmoke", "@BE")
    calls = []
    fallback_calls = []
    statuses = {
        "unavailable": grpc.StatusCode.UNAVAILABLE,
        "unauthenticated": grpc.StatusCode.UNAUTHENTICATED,
        "permission_denied": grpc.StatusCode.PERMISSION_DENIED,
        "deadline": grpc.StatusCode.DEADLINE_EXCEEDED,
    }

    class Fixture(services.AccessVerdictsServicer):
        def ask(self, operation, request, context):
            md = dict(context.invocation_metadata())
            if md.get("authorization") != f"Bearer {machine}":
                context.abort(grpc.StatusCode.UNAUTHENTICATED, "bad fixture machine identity")
            if (request.product != "GrpcSmoke" or request.role != "@BE" or request.current_hour_count
                    or request.current_window_count or request.now or any(request.HasField(name) for name in
                        ("topic_kind", "topic_id", "topic_product"))):
                context.abort(grpc.StatusCode.INVALID_ARGUMENT, "unexpected Messages verdict request")
            target = request.target.removeprefix("@DO@")
            calls.append((operation, request.target))
            if target == "allow":
                return pb.VerdictReply(allowed=True, reason="fixture grant")
            if target == "denied":
                return pb.VerdictReply(allowed=False, reason="fixture policy denial", escalation_role="@LM")
            if target == "missing":
                return pb.VerdictReply(reason="malformed fixture reply, no allowed")
            if target in statuses:
                context.abort(statuses[target], "remote error details must not reach Messages clients")
            context.abort(grpc.StatusCode.INVALID_ARGUMENT, "unexpected fixture target")

        def CanRead(self, request, context):
            return self.ask("CanRead", request, context)

        def CanWrite(self, request, context):
            return self.ask("CanWrite", request, context)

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
        # Only a locally generated UUID enters this SQL string.
        statement = f'''SELECT (SELECT count(*) FROM "Commands"."DomainEvents"
                                  WHERE "CorrelationToken" = '{token}'),
                               (SELECT count(*) FROM "ReadModel"."integration_events"
                                  WHERE "Payload"->>'correlationId' = '{token}')'''
        env = {key: value for key, value in os.environ.items() if not key.upper().startswith("PG")}
        raw = subprocess.check_output([args.psql, "-XqAt", "-w", "-v", "ON_ERROR_STOP=1", "-d", dsn,
                                       "-c", statement], env=env, text=True, timeout=10).strip()
        return [int(value) for value in raw.split("|")]

    evidence = {"scope": "local generated gRPC fixture, not .NET gRPC or dev", "cases": {}}
    with ExitStack() as stack:
        http = stack.enter_context(ThreadingHTTPServer(("127.0.0.1", 0), Fallback))
        http_thread = threading.Thread(target=http.serve_forever, daemon=True)
        http_thread.start()
        stack.callback(http.shutdown)
        grpc_server = grpc.server(stack.enter_context(concurrent.futures.ThreadPoolExecutor(max_workers=2)))
        grpc_port = grpc_server.add_insecure_port("127.0.0.1:0")
        if not grpc_port:
            raise RuntimeError("could not bind gRPC fixture")
        services.add_AccessVerdictsServicer_to_server(Fixture(), grpc_server)
        grpc_server.start()
        stack.callback(lambda: grpc_server.stop(0).wait())
        messages_port = compare.allocate_listeners(1)[0]
        settings = dict(DEPLOYMENT_PROFILE="BudgetCqrs", AuthMode="required", CHAT_POSTGRES_URL=dsn,
                        CHAT_READ_POSTGRES_URL=dsn, CHAT_LISTEN_ADDR=f"127.0.0.1:{messages_port}",
                        CHAT_JWT_SIGNING_KEY=compare.KEY, CHAT_ACCESS_CONTROL_TRANSPORT="grpc",
                        CHAT_ACCESS_CONTROL_TOKEN=machine, CHAT_ACCESS_CONTROL_GRPC_URL=f"http://127.0.0.1:{grpc_port}",
                        CHAT_ACCESS_CONTROL_URL=f"http://127.0.0.1:{http.server_port}")
        base = stack.enter_context(compare.service("messages", [binary], messages_port, settings, output))
        assert compare.result(base, "/messages/recent")[0] == 401
        for name in ("allow", "denied", "missing", *statuses, "stopped"):
            if name == "stopped":
                grpc_server.stop(0).wait()
            token = uuid.uuid4()
            assert rows(token) == [0, 0]
            status, body = compare.result(base, "/messages/send", author, dict(correlationToken=str(token),
                product="GrpcSmoke", role="@BE", to=f"@DO@{name}", text=f"Synthetic gRPC acceptance: {name}"))
            read_status, _ = compare.result(base, f"/messages/recent?product={name}", author)
            committed = rows(token)
            if name == "allow":
                assert status == read_status == 200 and body["success"] is True and committed == [1, 1]
            else:
                assert status == read_status == 403 and committed == [0, 0], (name, status, read_status, committed)
                if name == "denied":
                    assert body == {"reasons": ["fixture policy denial"], "escalationRole": "@LM"}
                else:
                    assert body["reasons"][0].startswith("access-control: ") and body["escalationRole"] is None
                    assert "remote error details" not in str(body) and "malformed fixture reply" not in str(body)
            assert not fallback_calls, "Messages called HTTP after selecting gRPC"
            evidence["cases"][name] = dict(send=status, recent=read_status, eventStoreRows=committed[0], journalRows=committed[1])
        assert calls == [(method, f"@DO@{name}" if method == "CanWrite" else name)
                         for name in ("allow", "denied", "missing", *statuses) for method in ("CanWrite", "CanRead")], calls
    evidence["httpFallbackCalls"] = len(fallback_calls)
    receipt = json.dumps(evidence, indent=2)
    (output / "local-grpc-acceptance.json").write_text(receipt + "\n", encoding="utf-8")
    print(receipt)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--binary", type=Path, required=True)
    parser.add_argument("--psql", required=True)
    parser.add_argument("--out", type=Path, required=True, help="new directory for generated fixture files and results")
    run(parser.parse_args())


if __name__ == "__main__":
    main()
