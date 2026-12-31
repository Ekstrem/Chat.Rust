#!/usr/bin/env python3
"""Differential HTTP/gRPC/SSE acceptance for real .NET and Rust Agents processes."""

import argparse
import base64
from concurrent.futures import ThreadPoolExecutor
from contextlib import ExitStack
import hashlib
import hmac
import json
import os
from pathlib import Path
import re
import socket
import subprocess
import sys
from threading import Barrier
import time
import traceback
import urllib.error
import urllib.parse
import urllib.request
import uuid


CLIENT = urllib.request.build_opener(urllib.request.ProxyHandler({}))
KEY = "agents-differential-fixture-key-32-bytes-long"
EXPECTED_COUNTS = "6|3|2|5"
REGISTRY_FIELDS = {
    "eventId", "eventType", "occurredAt", "version", "product", "role",
    "sessionId", "registeredAt", "correlationId",
}


def token(product, role, kind="agent"):
    """Create an HS256 JWT using only the Python standard library."""
    def encode(value):
        raw = json.dumps(value, separators=(",", ":")).encode("utf-8")
        return base64.urlsafe_b64encode(raw).rstrip(b"=").decode("ascii")

    now = int(time.time())
    header = encode({"alg": "HS256", "typ": "JWT"})
    payload = encode({
        "iss": "chat", "aud": "chat", "iat": now, "exp": now + 1800,
        "product": product, "role": role, "kind": kind,
    })
    signing_input = f"{header}.{payload}".encode("ascii")
    signature = hmac.new(KEY.encode("utf-8"), signing_input, hashlib.sha256).digest()
    return f"{header}.{payload}.{base64.urlsafe_b64encode(signature).rstrip(b'=').decode('ascii')}"


def allocate_listeners(count):
    with ExitStack() as stack:
        sockets = [stack.enter_context(socket.socket()) for _ in range(count)]
        for sock in sockets:
            sock.bind(("127.0.0.1", 0))
        return [sock.getsockname()[1] for sock in sockets]


def normalize(value, *, registry_event=False):
    """Keep stable contract fields; drop only known timing/warning differences."""
    if isinstance(value, dict):
        result = {}
        for key, item in value.items():
            if key in {"registeredAt", "occurredAt", "version", "traceId"}:
                continue
            if registry_event and key == "eventId":
                continue
            if key == "reasons" and value.get("success") is True:
                continue
            result[key] = normalize(item, registry_event=registry_event)
        return result
    if isinstance(value, list):
        items = [normalize(item, registry_event=registry_event) for item in value]
        return sorted(items, key=lambda item: json.dumps(
            item, ensure_ascii=False, sort_keys=True, separators=(",", ":")))
    return value


def http_result(base, method, path, jwt=None, payload=None, headers=None):
    request_headers = dict(headers or {})
    if jwt is not None:
        request_headers["Authorization"] = f"Bearer {jwt}"
    data = None
    if payload is not None:
        request_headers["Content-Type"] = "application/json"
        data = json.dumps(payload, ensure_ascii=False).encode("utf-8")
    request = urllib.request.Request(
        base + path, data=data, headers=request_headers, method=method)
    try:
        response = CLIENT.open(request, timeout=15)
    except urllib.error.HTTPError as error:
        response = error
    with response:
        raw = response.read().decode("utf-8", errors="replace")
        if not raw:
            body = None
        else:
            try:
                body = json.loads(raw)
            except json.JSONDecodeError:
                body = raw
        return response.status, body


def open_stream(base, jwt, cursor=None):
    headers = {"Accept": "text/event-stream", "Authorization": f"Bearer {jwt}"}
    if cursor is not None:
        headers["Last-Event-ID"] = cursor
    request = urllib.request.Request(
        base + "/notifications/stream?product=Chat", headers=headers, method="GET")
    try:
        return CLIENT.open(request, timeout=15)
    except urllib.error.HTTPError as error:
        return error


def read_sse(response):
    """Read one complete data frame; heartbeats/comments are not events."""
    deadline = time.monotonic() + 15
    fields = {}
    data = []
    while time.monotonic() < deadline:
        line = response.readline()
        if not line:
            raise AssertionError("SSE disconnected before a data frame")
        text = line.decode("utf-8", errors="strict").rstrip("\r\n")
        if not text:
            if data:
                payload = json.loads("\n".join(data))
                return {
                    "id": fields.get("id"),
                    "event": fields.get("event"),
                    "payload": payload,
                }
            fields = {}
            data = []
            continue
        if text.startswith(":"):
            continue
        name, separator, value = text.partition(":")
        if not separator:
            continue
        if value.startswith(" "):
            value = value[1:]
        if name == "data":
            data.append(value)
        else:
            fields[name] = value
    raise TimeoutError("Timed out waiting for an SSE data frame")


def validate_registry_frame(frame, *, event_id, event_type, role, session_id, correlation_id):
    payload = frame["payload"]
    if not isinstance(payload, dict) or set(payload) != REGISTRY_FIELDS:
        raise AssertionError({"registryFields": sorted(payload) if isinstance(payload, dict) else payload})
    if frame["id"] != event_id or payload["eventId"] != event_id:
        raise AssertionError({"expectedEventId": event_id, "frame": frame})
    if frame["event"] != event_type or payload["eventType"] != event_type:
        raise AssertionError({"expectedEventType": event_type, "frame": frame})
    stable = {
        "product": "Chat", "role": role, "sessionId": session_id,
        "correlationId": correlation_id,
    }
    for key, expected in stable.items():
        if payload[key] != expected:
            raise AssertionError({"field": key, "expected": expected, "frame": frame})
    if event_type == "chat.agent-registered.v1":
        if not isinstance(payload["registeredAt"], int) or payload["registeredAt"] <= 0:
            raise AssertionError({"registeredAt": payload["registeredAt"], "frame": frame})
    elif payload["registeredAt"] is not None or payload["sessionId"] is not None:
        raise AssertionError({"deregisterNullFields": frame})
    return normalize(payload, registry_event=True)


METRIC_IDENTITY = {
    # The .NET service keeps its chat_* metric names; the Rust service is named after its
    # bounded context (docs/service-naming-plan.md). Parity is about the shape, not the label value.
    "dotnet": ("chat_service_info", "chat-agents"),
    "rust": ("agents_service_info", "agents"),
}


def metric_service_label(body, side):
    if not isinstance(body, str):
        raise AssertionError({"metricsBody": body})
    gauge, service = METRIC_IDENTITY[side]
    for line in body.splitlines():
        if line.startswith(gauge + "{"):
            labels = {item.strip() for item in line[len(gauge) + 1:].split("}", 1)[0].split(",")}
            if {f'service="{service}"', f'service_name="{service}"'} <= labels:
                return {"service": service}
    raise AssertionError(f"{gauge} with service and service_name set to {service} is missing")


class Differential:
    def __init__(self, args):
        self.args = args
        self.out = args.out.resolve()
        self.cases = []
        self.processes = []
        self.channels = []
        self.created_databases = []
        self.databases = {}
        self.bases = {}
        self.grpc_ports = {}
        self.stubs = {}
        self.last_counts = {}
        self.grpc = None
        self.pb = None
        self.pb_grpc = None
        self.pg_url = urllib.parse.urlsplit(args.pg_url)
        self.pg_host = self.pg_url.hostname or "127.0.0.1"
        self.pg_port = args.pg_port or self.pg_url.port or 5432
        self.pg_user = args.pg_user or urllib.parse.unquote(self.pg_url.username or "") or "postgres"
        self.pg_password = urllib.parse.unquote(self.pg_url.password or "")
        self.pg_env = {key: value for key, value in os.environ.items()
                       if not key.upper().startswith("PG")}
        if self.pg_password:
            self.pg_env["PGPASSWORD"] = self.pg_password
        self.service = token("Chat", "@Messages", "service")
        self.agent = token("Chat", "@BE")
        self.owner = token("Chat", "@EX")

    def rust_dsn(self, database):
        host = f"[{self.pg_host}]" if ":" in self.pg_host else self.pg_host
        user = urllib.parse.quote(self.pg_user, safe="")
        password = urllib.parse.quote(self.pg_password, safe="")
        credentials = user + (f":{password}" if self.pg_password else "") + "@"
        netloc = f"{credentials}{host}:{self.pg_port}"
        return urllib.parse.urlunsplit((
            self.pg_url.scheme, netloc, "/" + database, self.pg_url.query, ""))

    def dotnet_dsn(self, database):
        fields = [
            f"Host={self.pg_host}", f"Port={self.pg_port}", f"Database={database}",
            f"Username={self.pg_user}", "SSL Mode=Disable",
        ]
        if self.pg_password:
            fields.append(f"Password={self.pg_password}")
        return ";".join(fields)

    def pg_command(self, executable, database=None, extra=()):
        command = [str(self.args.pg_bin / executable), "-h", self.pg_host,
                   "-p", str(self.pg_port), "-U", self.pg_user]
        if database is not None:
            command.extend(["-d", database])
        command.extend(extra)
        return command

    def psql(self, side, sql):
        output = subprocess.check_output(
            self.pg_command("psql", self.databases[side],
                            ("-XqAt", "-w", "-v", "ON_ERROR_STOP=1", "-c", sql)),
            env=self.pg_env, text=True, timeout=15, stderr=subprocess.STDOUT)
        return output.strip()

    def create_database(self, database):
        command = self.pg_command("createdb", extra=("-w", database))
        result = subprocess.run(command, env=self.pg_env, text=True, timeout=30,
                                capture_output=True, check=False)
        if result.returncode:
            raise RuntimeError(f"createdb failed for {database}: {result.stderr.strip()}")
        self.created_databases.append(database)

    @staticmethod
    def service_environment(settings):
        prefixes = ("CHAT_", "ASPNETCORE_", "DOTNET_", "CONNECTIONSTRINGS__",
                    "JWT__", "GRPCPILOT__", "SSE__", "PG")
        exact = {"AUTHMODE", "PORT", "BYPASSAUTH", "DEPLOYMENT_PROFILE"}
        env = {key: value for key, value in os.environ.items()
               if not key.upper().startswith(prefixes) and key.upper() not in exact}
        env.update(settings)
        return env

    def start_process(self, name, command, settings):
        path = self.out / f"{name}.log"
        log = path.open("wb")
        try:
            process = subprocess.Popen(
                command, env=self.service_environment(settings), cwd=self.out,
                stdout=log, stderr=subprocess.STDOUT,
                creationflags=subprocess.CREATE_NEW_PROCESS_GROUP if os.name == "nt" else 0)
        except Exception:
            log.close()
            raise
        self.processes.append({"name": name, "process": process, "log": log, "path": path})

    def prepare(self):
        self.out.mkdir(parents=True, exist_ok=True)
        self.prepare_grpc()
        suffix = uuid.uuid4().hex[:12]
        self.databases = {"dotnet": f"agents_dotnet_{suffix}", "rust": f"agents_rust_{suffix}"}
        for database in self.databases.values():
            self.create_database(database)
        dotnet_http, dotnet_grpc, rust_http, rust_grpc = allocate_listeners(4)
        self.bases = {"dotnet": f"http://127.0.0.1:{dotnet_http}",
                      "rust": f"http://127.0.0.1:{rust_http}"}
        self.grpc_ports = {"dotnet": dotnet_grpc, "rust": rust_grpc}
        dotnet = str(Path(self.args.dotnet).resolve())
        rust = str(Path(self.args.rust).resolve())
        dotnet_command = ["dotnet", dotnet] if dotnet.lower().endswith(".dll") else [dotnet]
        self.start_process("dotnet", dotnet_command, {
            "ASPNETCORE_URLS": self.bases["dotnet"],
            "ASPNETCORE_ENVIRONMENT": "Development", "DOTNET_ENVIRONMENT": "Development",
            "AuthMode": "required", "Jwt__SigningKey": KEY,
            "ConnectionStrings__CommandDb": self.dotnet_dsn(self.databases["dotnet"]),
            "ConnectionStrings__ReadDb": self.dotnet_dsn(self.databases["dotnet"]),
            "GrpcPilot__Enabled": "true", "GrpcPilot__RestPort": str(dotnet_http),
            "GrpcPilot__Port": str(dotnet_grpc), "Sse__HeartbeatMs": "60000",
            "Logging__LogLevel__Default": "Warning",
        })
        self.start_process("rust", [rust], {
            "CHAT_ENVIRONMENT": "Development", "AuthMode": "required",
            "CHAT_JWT_SIGNING_KEY": KEY, "Jwt__SigningKey": KEY,
            "CHAT_POSTGRES_URL": self.rust_dsn(self.databases["rust"]),
            "CHAT_READ_POSTGRES_URL": self.rust_dsn(self.databases["rust"]),
            "PORT": str(rust_http), "GrpcPilot__Enabled": "true",
            "GrpcPilot__Port": str(rust_grpc), "Sse__HeartbeatMs": "60000",
        })
        for side, base in self.bases.items():
            self.wait_ready(side, base)
        for side, port in self.grpc_ports.items():
            channel = self.grpc.insecure_channel(f"127.0.0.1:{port}")
            self.channels.append(channel)
            try:
                self.grpc.channel_ready_future(channel).result(timeout=30)
            except Exception as error:
                raise RuntimeError(f"{side} gRPC listener did not become ready: {error}") from error
            self.stubs[side] = self.pb_grpc.AgentsQueryServiceStub(channel)

    def prepare_grpc(self):
        try:
            import grpc
            from grpc_tools import protoc
        except ImportError as error:
            raise RuntimeError(
                "gRPC differential cases require Python packages grpcio and grpcio-tools; "
                f"import failed: {error}") from error
        proto = (Path(__file__).resolve().parents[1] /
                 "services/agents/crates/agents-api/proto/agents_query_v1.proto")
        if not proto.is_file():
            raise FileNotFoundError(f"Exact Agents gRPC proto is missing: {proto}")
        generated = self.out / "generated"
        generated.mkdir(parents=True, exist_ok=True)
        wire = generated / "agents_query_v1.proto"
        wire.write_bytes(proto.read_bytes())
        rc = protoc.main([
            "grpc_tools.protoc", f"-I{generated}", f"--python_out={generated}",
            f"--grpc_python_out={generated}", str(wire),
        ])
        if rc:
            raise RuntimeError(f"grpc_tools.protoc failed for {proto}: exit {rc}")
        sys.path.insert(0, str(generated))
        import agents_query_v1_pb2 as pb
        import agents_query_v1_pb2_grpc as pb_grpc
        self.grpc = grpc
        self.pb = pb
        self.pb_grpc = pb_grpc

    def wait_ready(self, side, base):
        deadline = time.monotonic() + 60
        while time.monotonic() < deadline:
            process = next(item["process"] for item in self.processes if item["name"] == side)
            if process.poll() is not None:
                raise RuntimeError(f"{side} exited early with code {process.returncode}")
            try:
                if http_result(base, "GET", "/hc") == (200, "ok"):
                    return
            except (urllib.error.URLError, ConnectionError, TimeoutError):
                pass
            time.sleep(0.1)
        raise TimeoutError(f"{side} /hc did not become ready; inspect {side}.log")

    def cleanup(self):
        errors = []
        for channel in self.channels:
            try:
                channel.close()
            except Exception as error:
                errors.append(f"gRPC channel close: {error}")
        for item in self.processes:
            process = item["process"]
            try:
                if process.poll() is None:
                    process.terminate()
                    try:
                        process.wait(timeout=5)
                    except subprocess.TimeoutExpired:
                        process.kill()
                        process.wait(timeout=5)
            except Exception as error:
                errors.append(f"{item['name']} terminate: {error}")
            finally:
                item["log"].close()
        for database in reversed(self.created_databases):
            command = self.pg_command("dropdb", extra=("--if-exists", "--force", "-w", database))
            try:
                result = subprocess.run(command, env=self.pg_env, text=True, timeout=30,
                                        capture_output=True, check=False)
                if result.returncode:
                    errors.append(f"dropdb {database}: {result.stderr.strip()}")
            except Exception as error:
                errors.append(f"dropdb {database}: {error}")
        if errors:
            raise RuntimeError("Cleanup failed: " + "; ".join(errors))

    def print_logs(self):
        for name in ("dotnet", "rust"):
            path = self.out / f"{name}.log"
            print(f"\n--- {name}.log ---", file=sys.stderr)
            try:
                print(path.read_text(encoding="utf-8", errors="replace"), file=sys.stderr)
            except OSError as error:
                print(f"<cannot read log: {error}>", file=sys.stderr)

    def append_case(self, case, match):
        case["match"] = match
        self.cases.append(case)
        if not match:
            raise AssertionError(json.dumps(case, ensure_ascii=False, sort_keys=True))

    def check(self, name, method, path, jwt=None, payload=None, expected=None, compare_body=True):
        left = http_result(self.bases["dotnet"], method, path, jwt, payload)
        right = http_result(self.bases["rust"], method, path, jwt, payload)
        status_match = left[0] == right[0] and (expected is None or left[0] == expected)
        body_match = (not compare_body or
                      normalize(left[1]) == normalize(right[1]))
        case = {"name": name, "method": method, "path": path,
                "dotnetStatus": left[0], "rustStatus": right[0]}
        if not (status_match and body_match):
            case.update({"dotnet": left[1], "rust": right[1],
                         "dotnetNormalized": normalize(left[1]),
                         "rustNormalized": normalize(right[1])})
        self.append_case(case, status_match and body_match)
        return left, right

    @staticmethod
    def current_path(role):
        return "/agents/current-session?" + urllib.parse.urlencode({"product": "Chat", "role": role})

    def wait_current(self, name, role, session_id):
        deadline = time.monotonic() + 15
        while True:
            left = http_result(self.bases["dotnet"], "GET", self.current_path(role), self.service)
            right = http_result(self.bases["rust"], "GET", self.current_path(role), self.service)
            responses = (left, right)
            if session_id is None:
                done = (left[0] == right[0] == 404 and
                        normalize(left[1]) == normalize(right[1]))
            else:
                done = all(
                    status == 200 and isinstance(body, dict) and
                    body.get("sessionId") == session_id and
                    isinstance(body.get("registeredAt"), int) and body["registeredAt"] > 0
                    for status, body in responses)
                done = done and normalize(left[1]) == normalize(right[1])
            if done:
                self.append_case({"name": name, "dotnetStatus": left[0],
                                  "rustStatus": right[0]}, True)
                return responses
            if time.monotonic() >= deadline:
                self.append_case({"name": name, "expectedSession": session_id,
                                  "dotnetStatus": left[0], "rustStatus": right[0],
                                  "dotnet": left[1], "rust": right[1]}, False)
            time.sleep(0.05)

    def correlation_case(self, name, correlation_token, expected):
        token_id = str(uuid.UUID(correlation_token))
        sql = (f'SELECT COUNT(*) FROM "Commands"."DomainEvents" '
               f"WHERE \"CorrelationToken\" = '{token_id}'::uuid")
        left = int(self.psql("dotnet", sql))
        right = int(self.psql("rust", sql))
        self.append_case({"name": name, "correlationToken": correlation_token,
                          "dotnetCount": left, "rustCount": right, "expected": expected},
                         left == right == expected)

    def registry_ids(self):
        deadline = time.monotonic() + 15
        while True:
            ids = {}
            for side in ("dotnet", "rust"):
                raw = self.psql(side, 'SELECT "Id" FROM "ReadModel"."registry_events" ORDER BY "Sequence" ASC')
                ids[side] = raw.splitlines() if raw else []
            if len(ids["dotnet"]) == len(ids["rust"]) == 3:
                self.append_case({"name": "registry-events-before-replay",
                                  "dotnetCount": 3, "rustCount": 3}, True)
                return ids
            if time.monotonic() >= deadline:
                self.append_case({"name": "registry-events-before-replay",
                                  "dotnetIds": ids["dotnet"], "rustIds": ids["rust"]}, False)
            time.sleep(0.05)

    def compare_frames(self, name, frames, ids, *, event_type, role, session_id, correlation_id):
        normalized = []
        for side, frame in zip(("dotnet", "rust"), frames, strict=True):
            normalized.append(validate_registry_frame(
                frame, event_id=ids[side], event_type=event_type, role=role,
                session_id=session_id, correlation_id=correlation_id))
        case = {"name": name, "dotnetStatus": 200, "rustStatus": 200}
        if normalized[0] != normalized[1]:
            case.update({"dotnet": frames[0], "rust": frames[1]})
        self.append_case(case, normalized[0] == normalized[1])

    def replay(self, deregister_token):
        ids = self.registry_ids()
        cursors = {"dotnet": ids["dotnet"][1], "rust": ids["rust"][1]}
        expected = {"dotnet": ids["dotnet"][2], "rust": ids["rust"][2]}
        with ExitStack() as stack:
            responses = [stack.enter_context(open_stream(self.bases[side], self.service, cursors[side]))
                         for side in ("dotnet", "rust")]
            if any(response.status != 200 for response in responses):
                self.append_case({"name": "sse-replay-from-second-event",
                                  "dotnetStatus": responses[0].status,
                                  "rustStatus": responses[1].status}, False)
            frames = [read_sse(response) for response in responses]
        self.compare_frames("sse-replay-from-second-event", frames, expected,
                            event_type="chat.agent-deregistered.v1", role="",
                            session_id=None, correlation_id=deregister_token)

    def live(self, live_body):
        with ExitStack() as stack:
            responses = [stack.enter_context(open_stream(self.bases[side], self.service))
                         for side in ("dotnet", "rust")]
            if any(response.status != 200 for response in responses):
                self.append_case({"name": "sse-live-no-cursor-open",
                                  "dotnetStatus": responses[0].status,
                                  "rustStatus": responses[1].status}, False)
            self.check("live-register", "POST", "/agents/register", payload=live_body, expected=200)
            frames = [read_sse(response) for response in responses]
        expected_ids = [frame["payload"].get("eventId") for frame in frames]
        self.compare_frames("sse-live-no-cursor", frames,
                            {"dotnet": expected_ids[0], "rust": expected_ids[1]},
                            event_type="chat.agent-registered.v1", role="@LIVE",
                            session_id=live_body["sessionId"],
                            correlation_id=live_body["correlationToken"])

    def grpc_call(self, side, role, jwt):
        metadata = () if jwt is None else (("authorization", f"Bearer {jwt}"),)
        try:
            reply = self.stubs[side].CurrentSession(
                self.pb.CurrentSessionRequest(product="Chat", role=role),
                metadata=metadata, timeout=15)
            return {"code": "OK", "product": reply.product, "role": reply.role,
                    "sessionId": reply.session_id, "registeredAt": reply.registered_at}
        except self.grpc.RpcError as error:
            return {"code": error.code().name}

    def grpc_case(self, name, role, jwt, expected, rest=None):
        left = self.grpc_call("dotnet", role, jwt)
        right = self.grpc_call("rust", role, jwt)
        match = left["code"] == right["code"] == expected
        rest_parity = True
        if expected == "OK":
            for response, (_, rest_response) in zip((left, right), rest, strict=True):
                expected_view = {
                    "code": "OK", "product": rest_response["product"],
                    "role": rest_response["role"], "sessionId": rest_response["sessionId"],
                    "registeredAt": rest_response["registeredAt"],
                }
                rest_parity = rest_parity and response == expected_view
            match = match and rest_parity and normalize(left) == normalize(right)
        case = {"name": name, "dotnetCode": left["code"], "rustCode": right["code"]}
        if expected == "OK":
            case["restParity"] = rest_parity
        if not match:
            case.update({"dotnet": left, "rust": right})
        self.append_case(case, match)

    def race(self):
        bodies = [
            {"correlationToken": str(uuid.uuid4()), "product": "Chat",
             "role": role, "sessionId": "session-race"}
            for role in ("@C1", "@C2")
        ]
        summaries = {}
        for side in ("dotnet", "rust"):
            barrier = Barrier(2, timeout=5)

            def invoke(payload):
                barrier.wait()
                return http_result(self.bases[side], "POST", "/agents/register", payload=payload)

            with ThreadPoolExecutor(max_workers=2) as pool:
                responses = list(pool.map(invoke, bodies))
            statuses = sorted(status for status, _ in responses)
            bodies_ok = all(isinstance(body, dict) and
                            body.get("success") is (status == 200)
                            for status, body in responses)
            winner = next((body["role"] for body, (status, _) in zip(bodies, responses, strict=True)
                           if status == 200), None)
            summaries[side] = {"statuses": statuses, "winner": winner}
            self.append_case({"name": f"concurrent-race-{side}", **summaries[side]},
                             statuses == [200, 400] and bodies_ok)

    def rust_health(self):
        status, body = http_result(self.bases["rust"], "GET", "/health")
        case = {"name": "rust-health", "rustStatus": status}
        if status != 200 or body != {"status": "ok"}:
            case["rust"] = body
        self.append_case(case, status == 200 and body == {"status": "ok"})

    def metrics(self):
        responses = [http_result(self.bases[side], "GET", "/metrics")
                     for side in ("dotnet", "rust")]
        labels = [metric_service_label(body, side) if status == 200 else None
                  for side, (status, body) in zip(("dotnet", "rust"), responses)]
        case = {"name": "metrics-agents-label",
                "dotnetStatus": responses[0][0], "rustStatus": responses[1][0],
                "dotnetLabels": labels[0], "rustLabels": labels[1]}
        self.append_case(case, labels[0] == {"service": "chat-agents"} and labels[1] == {"service": "agents"})

    def counts_once(self):
        sql = ('SELECT (SELECT COUNT(*) FROM "Commands"."DomainEvents"),'
               '(SELECT COUNT(*) FROM "ReadModel"."agents"),'
               '(SELECT COUNT(*) FROM "ReadModel"."agent_session_reservations"),'
               '(SELECT COUNT(*) FROM "ReadModel"."registry_events")')
        return {side: self.psql(side, sql) for side in ("dotnet", "rust")}

    def final_counts(self):
        deadline = time.monotonic() + 15
        while True:
            self.last_counts = self.counts_once()
            match = (self.last_counts["dotnet"] == self.last_counts["rust"] == EXPECTED_COUNTS)
            if match:
                self.append_case({"name": "database-counts", **self.last_counts}, True)
                return self.last_counts
            if time.monotonic() >= deadline:
                self.append_case({"name": "database-counts", "expected": EXPECTED_COUNTS,
                                  **self.last_counts}, False)
            time.sleep(0.05)

    def run(self):
        self.check("hc", "GET", "/hc", expected=200)
        register_token = str(uuid.uuid4())
        register = {"correlationToken": register_token, "product": "Chat",
                    "role": "@BE", "sessionId": "session-a"}
        self.check("anonymous-register", "POST", "/agents/register", payload=register, expected=200)
        self.check("anonymous-register-retry", "POST", "/agents/register", payload=register, expected=200)
        self.correlation_case("register-retry-durable-once", register_token, 1)
        self.wait_current("current-after-register", "@BE", "session-a")

        no_op_token = str(uuid.uuid4())
        no_op = {"correlationToken": no_op_token, "product": "Chat",
                 "role": "@BE", "sessionId": "session-a"}
        self.check("same-binding-no-op", "POST", "/agents/register", payload=no_op, expected=200)
        self.correlation_case("same-binding-token-not-durable", no_op_token, 0)
        rebind = dict(no_op, sessionId="session-b")
        self.check("reuse-no-op-token-for-rebind", "POST", "/agents/register", payload=rebind, expected=200)
        self.correlation_case("reused-no-op-token-durable-once", no_op_token, 1)
        current = self.wait_current("current-after-rebind", "@BE", "session-b")

        be_query = "/agents/resolve?product=Chat&role=%40BE"
        self.check("resolve", "GET", be_query, self.service, expected=200)
        self.check("list", "GET", "/agents?product=Chat", self.agent, expected=200)
        self.check("session-bindings", "GET", "/agents/session-bindings?product=Chat",
                   self.service, expected=200)
        self.check("agent-wrong-product-list-403", "GET", "/agents?product=XDiary",
                   self.agent, expected=403, compare_body=False)
        self.check("agent-resolve-403", "GET", be_query, self.agent,
                   expected=403, compare_body=False)
        self.check("agent-current-403", "GET", self.current_path("@BE"), self.agent,
                   expected=403, compare_body=False)
        wrong_service = token("XDiary", "@Messages", "service")
        self.check("wrong-service-product-bindings-403", "GET",
                   "/agents/session-bindings?product=Chat", wrong_service,
                   expected=403, compare_body=False)
        self.check("anonymous-resolve-401", "GET", be_query, expected=401, compare_body=False)

        self.grpc_case("grpc-current-session-parity", "@BE", self.service, "OK", current)
        cross_product = token("XDiary", "@other", "service")
        self.grpc_case("grpc-cross-product-service", "@BE", cross_product, "OK", current)
        self.grpc_case("grpc-missing-not-found", "@NO", self.service, "NOT_FOUND")
        self.grpc_case("grpc-no-token-unauthenticated", "@BE", None, "UNAUTHENTICATED")
        self.grpc_case("grpc-invalid-token-unauthenticated", "@BE", "invalid-token", "UNAUTHENTICATED")
        self.grpc_case("grpc-agent-existing-permission-denied", "@BE", self.agent, "PERMISSION_DENIED")
        self.grpc_case("grpc-agent-missing-permission-denied", "@NO", self.agent, "PERMISSION_DENIED")

        deregister_token = str(uuid.uuid4())
        deregister = {"correlationToken": deregister_token, "product": "Chat", "role": "@BE"}
        self.check("anonymous-deregister", "POST", "/agents/deregister", payload=deregister, expected=200)
        self.wait_current("current-after-deregister", "@BE", None)
        unbound = {"correlationToken": str(uuid.uuid4()), "product": "Chat", "role": "@BE"}
        self.check("existing-unbound-no-op", "POST", "/agents/deregister", payload=unbound, expected=200)
        self.correlation_case("existing-unbound-token-not-durable", unbound["correlationToken"], 0)
        missing = {"correlationToken": str(uuid.uuid4()), "product": "Chat", "role": "@NO"}
        self.check("missing-deregister-400", "POST", "/agents/deregister", payload=missing, expected=400)

        self.replay(deregister_token)
        live_body = {"correlationToken": str(uuid.uuid4()), "product": "Chat",
                     "role": "@LIVE", "sessionId": "session-live"}
        self.live(live_body)
        self.race()

        remove = {"correlationToken": str(uuid.uuid4()), "product": "Chat", "role": "@BE"}
        self.check("owner-remove", "POST", "/agents/remove", self.owner, payload=remove, expected=200)
        self.wait_current("current-after-remove", "@BE", None)
        self.check("resolve-after-remove-404", "GET", be_query, self.service, expected=404)
        self.rust_health()
        self.metrics()
        return self.final_counts()


def ci_failure(error, diff):
    # Only emit code locations and bounded test diagnostics. Error messages,
    # process logs, response bodies and database arguments can contain secrets.
    frames = [f'{f.name}:{f.lineno}' for f in traceback.extract_tb(error.__traceback__)
              if f.filename == __file__ and f.name.isidentifier()]
    case = diff.cases[-1] if diff.cases else {}
    fields = [type(error).__name__, '/'.join(frames[-4:]), f'cases={len(diff.cases)}']
    for key in ('name', 'match', 'dotnetStatus', 'rustStatus', 'dotnetCode', 'rustCode',
                'dotnetCount', 'rustCount', 'restParity'):
        value = str(case.get(key, ''))
        if re.fullmatch('[a-zA-Z0-9_-]{1,80}', value):
            fields.append(f'{key}={value}')
    if 'statuses' in case and all(type(n) is int for n in case['statuses']):
        fields.append('statuses=' + '/'.join(map(str, case['statuses'])))
    for item in diff.processes:
        code = item['process'].poll()
        if code is not None:
            fields.append(f"{item['name']}Exit={code}")
    print('::error title=Agents differential::' + ' '.join(fields), flush=True)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--dotnet", required=True, help="Agents.Api.dll or executable")
    parser.add_argument("--rust", required=True, help="agents-api executable")
    parser.add_argument("--pg-bin", required=True, type=Path)
    parser.add_argument("--pg-url", required=True, help="postgres://user:password@host:port/admin_db")
    parser.add_argument("--pg-port", type=int)
    parser.add_argument("--pg-user")
    parser.add_argument("--out", required=True, type=Path, help="new directory for logs, stubs and receipt")
    args = parser.parse_args()
    diff = Differential(args)
    receipt = {"result": "fail", "cases": diff.cases}
    on_actions = os.environ.get('GITHUB_ACTIONS') == 'true'
    failure = None
    exit_code = 1
    try:
        diff.prepare()
        counts = diff.run()
        receipt = {"result": "pass", "cases": diff.cases, "databaseCounts": counts}
        exit_code = 0
    except Exception as error:
        if on_actions:
            ci_failure(error, diff)
        failure = f"{type(error).__name__}: {error}"
        receipt = {"result": "fail", "error": failure, "cases": diff.cases}
        if diff.last_counts:
            receipt["databaseCounts"] = diff.last_counts
    finally:
        try:
            diff.cleanup()
        except Exception as error:
            if on_actions:
                ci_failure(error, diff)
            cleanup_failure = f"Cleanup failure: {error}"
            failure = f"{failure}; {cleanup_failure}" if failure else cleanup_failure
            receipt["result"] = "fail"
            receipt["error"] = failure
            exit_code = 1
        receipt["cases"] = diff.cases
        args.out.mkdir(parents=True, exist_ok=True)
        (args.out / "agents-differential.json").write_text(
            json.dumps(receipt, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")
    if exit_code:
        if not on_actions:
            print(failure, file=sys.stderr)
            diff.print_logs()
    else:
        if on_actions:
            print(f'::notice title=Agents differential::{len(diff.cases)} cases, counts={EXPECTED_COUNTS}')
        print(f"PASS Agents differential: {EXPECTED_COUNTS}; receipt={args.out / 'agents-differential.json'}")
    return exit_code


if __name__ == "__main__":
    sys.exit(main())
