#!/usr/bin/env python3
"""Smoke-test an already running Chat.Rust Cqrs fixture (Python stdlib + psql)."""

import argparse
import http.client
import ipaddress
import json
import math
import os
import subprocess
import sys
import time
import uuid
from urllib.parse import parse_qsl, unquote, urlencode, urlsplit


EVENTS = '"Commands"."DomainEvents"'
EVENT_COUNT = f"SELECT to_json(count(*)) FROM {EVENTS}"
MESSAGES = '"ReadModel"."messages"'
SSE_JOURNAL = '"ReadModel"."integration_events"'
OUTBOX = 'public.domain_events_outbox'  # DTF default; it must not exist.
TOPOLOGY = f"""SELECT json_build_object(
    'standby', pg_is_in_recovery(),
    'database', current_database(),
    'events', to_regclass('{EVENTS}') IS NOT NULL,
    'messages', to_regclass('{MESSAGES}') IS NOT NULL,
    'outbox', to_regclass('{OUTBOX}') IS NOT NULL
)"""
WAL_STATE = """SELECT to_json(CASE WHEN pg_is_in_recovery()
    THEN pg_get_wal_replay_pause_state() END)"""


class SmokeFailure(Exception):
    pass


def require(condition, message):
    if not condition:
        raise SmokeFailure(message)


def passed(message):
    print(f"PASS {message}", flush=True)


def loopback_endpoint(value, schemes, default_port):
    # Pin localhost to IPv4; use an explicit [::1] URL for IPv6 fixtures.
    if any(ord(char) <= 32 or ord(char) == 127 for char in value):
        raise ValueError("use URL-encoding for spaces and control characters")
    url = urlsplit(value)
    if url.scheme not in schemes or not url.hostname or "#" in value:
        raise ValueError("expected a loopback URL without a fragment")
    host = url.hostname
    addr = ipaddress.ip_address("127.0.0.1" if host == "localhost" else host)
    if not addr.is_loopback or "%" in str(addr):
        raise ValueError("host must be localhost or an explicit loopback address")
    port = default_port if url.port is None else url.port
    if port == 0:
        raise ValueError("port must not be zero")
    return url, str(addr), port


def http_origin(value):
    try:
        url, addr, port = loopback_endpoint(value, {"http"}, 80)
        if url.username is not None or url.path not in ("", "/") or "?" in value:
            raise ValueError("use an HTTP origin without credentials, path or query")
        return addr, port
    except ValueError as error:
        raise argparse.ArgumentTypeError("expected http://localhost:PORT or a loopback IP origin") from error


def pg_uri(value):
    try:
        url, addr, port = loopback_endpoint(value, {"postgres", "postgresql"}, 5432)
        if not url.path.startswith("/") or len(url.path) < 2 or "/" in url.path[1:]:
            raise ValueError("an explicit database name is required")
        options = parse_qsl(url.query, keep_blank_values=True, strict_parsing=True)
        sslmode = dict(options).get("sslmode", "prefer")
        if len(options) > 1 or any(key != "sslmode" for key, _ in options) or sslmode not in {
            "disable", "allow", "prefer", "require", "verify-ca", "verify-full"
        }:
            raise ValueError("only the sslmode query option is supported")
        env = {"PGHOST": url.hostname, "PGHOSTADDR": addr, "PGPORT": str(port),
               "PGDATABASE": unquote(url.path[1:], errors="strict"), "PGSSLMODE": sslmode}
        if url.username is not None:
            env["PGUSER"] = unquote(url.username, errors="strict")
        if url.password is not None:
            env["PGPASSWORD"] = unquote(url.password, errors="strict")
        if any("\0" in item for item in env.values()):
            raise ValueError("NUL is not allowed in a connection parameter")
        return env
    except ValueError as error:
        # Do not echo the original argument: it may contain a password.
        raise argparse.ArgumentTypeError(
            "expected a loopback postgresql://[user[:password]@]host[:port]/database[?sslmode=...] URI"
        ) from error


def positive_seconds(value):
    try:
        result = float(value)
    except ValueError as error:
        raise argparse.ArgumentTypeError("expected positive seconds") from error
    if not math.isfinite(result) or not 0 < result <= 3600:
        raise argparse.ArgumentTypeError("expected seconds in (0, 3600]")
    return result


class Database:
    def __init__(self, psql, label, params, timeout):
        self.psql, self.label, self.params, self.timeout = psql, label, params, timeout

    def execute(self, sql, remaining=None):
        timeout = self.timeout if remaining is None else min(self.timeout, remaining)
        # Isolate this subprocess from inherited libpq routing/options. Keep the
        # user's normal pgpass lookup; never put the password in the child argv.
        env = {key: value for key, value in os.environ.items() if not key.upper().startswith("PG")}
        env.update(self.params, PGCLIENTENCODING="UTF8", PGCONNECT_TIMEOUT=str(max(2, math.ceil(timeout))),
                   PGOPTIONS=f"-c search_path=pg_catalog -c statement_timeout={max(1, int(timeout * 1000))}")
        try:
            result = subprocess.run(
                [self.psql, "-X", "-w", "-qAt", "-v", "ON_ERROR_STOP=1", "-c", sql],
                env=env, encoding="utf-8", errors="replace", capture_output=True, timeout=timeout,
                check=False,
            )
        except subprocess.TimeoutExpired as error:
            raise SmokeFailure(f"{self.label}: psql timed out after {timeout:.2f}s") from error
        except OSError as error:
            raise SmokeFailure(f"{self.label}: could not run psql: {error}") from error
        require(result.returncode == 0,
                f"{self.label}: psql exit {result.returncode}: {result.stderr.strip()[:500]}")
        return result.stdout.strip()

    def select(self, sql, remaining=None):
        output = self.execute(sql, remaining)
        try:
            return json.loads(output) if output else None
        except ValueError as error:
            raise SmokeFailure(f"{self.label}: expected one JSON value from psql") from error


def request_http(origin, label, method, path, status, timeout, payload=None):
    # http.client connects directly and never follows redirects or uses proxies.
    conn = http.client.HTTPConnection(*origin, timeout=timeout)
    headers = {"Accept": "application/json"}
    body = None if payload is None else json.dumps(payload).encode("utf-8")
    if body is not None:
        headers["Content-Type"] = "application/json"
    route = f"{label} {method} {path}"
    try:
        conn.request(method, path, body=body, headers=headers)
        with conn.getresponse() as response:
            require(response.status == status, f"{route}: expected HTTP {status}, got {response.status}")
            if path in ("/hc", "/health") or status == 404:
                return None
            raw = response.read(1024 * 1024 + 1)
            require(len(raw) <= 1024 * 1024, f"{route}: response exceeds 1 MiB")
            return json.loads(raw)
    except (OSError, http.client.HTTPException, ValueError) as error:
        raise SmokeFailure(f"{route}: {error}") from error
    finally:
        conn.close()


def wait_for(label, timeout, probe):
    deadline = time.monotonic() + timeout
    while (remaining := deadline - time.monotonic()) > 0:
        if probe(remaining):
            return
        time.sleep(max(0, min(0.25, deadline - time.monotonic())))
    raise SmokeFailure(f"timed out after {timeout:g}s waiting for {label}")


def check_topology(command, primary, replica):
    write, read, standby = (db.select(TOPOLOGY) for db in (command, primary, replica))
    require(not any(node["outbox"] for node in (write, read, standby)),
            f"DTF Outbox table {OUTBOX} must not exist on any fixture database")
    require(write["standby"] is False and write["events"] and not write["messages"],
            f"Command store must be writable and contain {EVENTS}, not {MESSAGES}")
    for node, in_recovery, label in ((read, False, "Read primary"), (standby, True, "Read replica")):
        require(node["standby"] is in_recovery and node["messages"] and not node["events"],
                f"{label}: expected recovery={str(in_recovery).lower()}, {MESSAGES}, and no {EVENTS}")
    require(read["database"] == standby["database"], "Read primary and replica must use the same database name")
    system_id = "SELECT to_json(system_identifier::text) FROM pg_control_system()"
    require(primary.select(system_id) == replica.select(system_id), "Read primary and replica differ in system identifier")
    receiver = replica.select("""SELECT json_build_object('status', status, 'slot', slot_name)
                                 FROM pg_stat_wal_receiver""")
    require(receiver is not None and receiver["status"] == "streaming", "Read replica WAL receiver must be streaming")
    senders = primary.select("""SELECT coalesce(json_agg(json_build_object(
        'state', r.state, 'sync', r.sync_state, 'slot', s.slot_name)), '[]'::json)
        FROM pg_stat_replication r LEFT JOIN pg_replication_slots s ON s.active_pid = r.pid""")
    if receiver["slot"]:
        senders = [sender for sender in senders if sender["slot"] == receiver["slot"]]
    require(len(senders) == 1 and senders[0]["state"] == "streaming" and senders[0]["sync"] == "async",
            "Read primary must show the streaming async WAL sender (one sender if no slot; psql role needs stats access)")
    # DTF dtf-commandrepo-postgres/migrations/0001_init.sql declares this jsonb.
    require(command.select(f"""SELECT to_json(atttypid = 'pg_catalog.jsonb'::regtype)
        FROM pg_attribute WHERE attrelid = '{EVENTS}'::regclass
        AND attname = 'ChangedValueObjectsJson' AND NOT attisdropped""") is True,
        f'{EVENTS}."ChangedValueObjectsJson" must be jsonb')
    passed("split stores, streaming async WAL, DTF JSONB schema; no DTF Outbox")


def resume_wal(replica, timeout):
    last_error = None

    def resumed(remaining):
        nonlocal last_error
        deadline = time.monotonic() + remaining
        try:
            replica.select("""SELECT to_json(true) FROM (
                SELECT pg_wal_replay_resume() WHERE pg_is_in_recovery()
            ) AS resume""", remaining)
            # Resume is safe to retry if psql lost the first response.
            remaining = deadline - time.monotonic()
            return remaining > 0 and replica.select(WAL_STATE, remaining) == "not paused"
        except SmokeFailure as error:
            last_error = error
            return False

    try:
        wait_for("WAL replay to resume", timeout, resumed)
    except SmokeFailure as error:
        raise SmokeFailure(f"WAL RESUME NOT VERIFIED; check the fixture standby manually: {last_error or error}") from error
    passed("WAL replay resumed on fixture standby")


def send(origin, payload, timeout):
    response = request_http(origin, "Command", "POST", "/messages/send", 200, timeout, payload)
    require(isinstance(response, dict) and response.get("success") is True,
            "Command POST /messages/send: missing success=true")
    try:
        message_id = uuid.UUID(response.get("messageId", ""))
    except (ValueError, AttributeError, TypeError) as error:
        raise SmokeFailure("Command POST /messages/send: invalid messageId") from error
    require(message_id.int != 0, "Command POST /messages/send: nil messageId")
    return message_id


class SendCase:
    def __init__(self, scenario, io_timeout):
        self.token = uuid.uuid4()
        self.product = f"CqrsSmoke{self.token.hex}"
        self.text = f"CQRS {scenario} {self.token}"
        self.payload = {"correlationToken": str(self.token), "product": self.product,
                        "role": "@BE", "to": "@DO", "text": self.text}
        self.recent_path = "/messages/recent?" + urlencode({"since": 0, "limit": 5, "product": self.product})
        self.io_timeout = io_timeout

    def send(self, origin):
        return send(origin, self.payload, self.io_timeout)

    def projection(self, database, message_id, remaining=None):
        row = database.select(f"""SELECT json_build_array("Product", "Text")
            FROM {MESSAGES} WHERE "Id" = '{message_id}'""", remaining)
        require(row is None or row == [self.product, self.text],
                f"{database.label}: message projection has wrong product/text")
        return row is not None

    def recent_has(self, origin, message_id, remaining=None):
        timeout = self.io_timeout if remaining is None else min(self.io_timeout, remaining)
        result = request_http(origin, "Query", "GET", self.recent_path, 200, timeout)
        require(isinstance(result, dict) and isinstance(result.get("messages"), list)
                and all(isinstance(item, dict) for item in result["messages"]),
                "Query recent: expected an object with a messages array")
        messages = result["messages"]
        if messages:
            require(len(messages) == 1 and messages[0].get("messageId") == str(message_id)
                    and messages[0].get("product") == self.product and messages[0].get("text") == self.text,
                    "Query recent: unexpected message, duplicate or wrong product/text")
        return bool(messages)

    def require_committed(self, command, primary, message_id, expected_total):
        # Only a locally generated token/product and the validated UUID reach SQL.
        event = command.select(f"""SELECT json_build_array(count(*), count(*) FILTER (WHERE
            "Id" = '{message_id}' AND "CorrelationToken" = '{self.token}' AND "BoundedContext" = 'Chat'
            AND "CommandName" = 'SendMessage' AND jsonb_typeof("ChangedValueObjectsJson") = 'array'))
            FROM {EVENTS} WHERE "Id" = '{message_id}' OR "CorrelationToken" = '{self.token}'""")
        require(event == [1, 1] and command.select(EVENT_COUNT) == expected_total,
                "expected exactly one committed SendMessage event with a JSONB envelope for the send")
        # This is the existing addressed-notification read model for SSE, not a
        # transport or projection replay source. One recipient gives one row.
        journal = primary.select(f"""SELECT json_build_array(count(*), count(*) FILTER (WHERE
            "Payload"->>'messageId' = '{message_id}' AND "Payload"->>'correlationId' = '{self.token}'
            AND "Payload"->>'product' = '{self.product}' AND "Payload"->>'eventType' = 'chat.message-addressed.v1'))
            FROM {SSE_JOURNAL} WHERE "Payload"->>'messageId' = '{message_id}'
            OR "Payload"->>'correlationId' = '{self.token}' OR "Payload"->>'product' = '{self.product}'""")
        require(journal == [1, 1], "expected exactly one committed SSE read-model entry for the send")

    def require_exact_retry(self, origin, command, primary, message_id, expected_total):
        require(self.send(origin) == message_id, "exact retry returned a different messageId")
        self.require_committed(command, primary, message_id, expected_total)


def fixture_databases(args):
    return tuple(Database(args.psql, label, dsn, args.io_timeout) for label, dsn in
                 (("Command store", args.command_dsn), ("Read primary", args.read_primary_dsn),
                  ("Read replica admin", args.replica_admin_dsn)))


def run(args):
    require(args.confirm_fixture, "--confirm-fixture is required; WAL replay may only be paused on a dedicated fixture")
    command, primary, replica = fixture_databases(args)
    case = SendCase("WAL smoke", args.io_timeout)

    require(args.command_url != args.query_url, "Command and Query HTTP origins must differ")
    request_http(args.command_url, "Command", "GET", "/hc", 200, args.io_timeout)
    request_http(args.query_url, "Query", "GET", "/hc", 200, args.io_timeout)
    request_http(args.query_url, "Query", "GET", "/health", 200, args.io_timeout)
    request_http(args.query_url, "Query", "POST", "/messages/send", 404, args.io_timeout, {})
    inbox_path = "/messages/inbox?" + urlencode({"role": "@DO", "product": case.product})
    request_http(args.query_url, "Query", "GET", inbox_path, 404, args.io_timeout)
    request_http(args.command_url, "Command", "GET", case.recent_path, 404, args.io_timeout)
    passed("both /hc and Query /health return 200; crossed routes (including Query inbox) return 404")
    check_topology(command, primary, replica)

    committed_total = command.select(EVENT_COUNT) + 1
    require(replica.select(WAL_STATE) == "not paused", "standby replay is not running; refusing to take over")
    resume_needed = True  # An ambiguous psql failure must still trigger cleanup.
    try:
        # Guard server-side at the point of mutation. Enter finally before the
        # request: psql could time out after the server accepted the pause.
        requested = replica.select("""SELECT to_json(true) FROM (
            SELECT pg_wal_replay_pause() WHERE pg_is_in_recovery()
            AND pg_get_wal_replay_pause_state() = 'not paused'
        ) AS pause""")
        if requested is None:
            resume_needed = False  # The guard returned no rows, so pause did not run.
        require(requested is True, "standby was not in a state that permits a fixture pause")
        wait_for("WAL replay to pause", args.wait_timeout,
                 lambda left: replica.select(WAL_STATE, left) == "paused")
        passed("WAL replay paused on confirmed fixture standby")

        message_id = case.send(args.command_url)
        case.require_committed(command, primary, message_id, committed_total)
        passed(f"bypass send HTTP 200; messageId={message_id}; Event Store=1; SSE read-model entry=1")

        wait_for("message projection on Read primary", args.wait_timeout,
                 lambda left: case.projection(primary, message_id, left))
        require(not case.projection(replica, message_id) and not case.recent_has(args.query_url, message_id)
                and replica.select(WAL_STATE) == "paused",
                "while WAL was paused, the fixture replica or Query recent exposed the new message, or replay resumed")
        passed("Read primary projected; standby and Query recent still stale")
    finally:
        if resume_needed:
            resume_wal(replica, args.wait_timeout)

    wait_for("message projection on Read replica", args.wait_timeout,
             lambda left: case.projection(replica, message_id, left))
    wait_for("message in Query recent", args.wait_timeout,
             lambda left: case.recent_has(args.query_url, message_id, left))
    passed("standby caught up and Query recent returned the same message")

    case.require_exact_retry(args.command_url, command, primary, message_id, committed_total)
    require(case.recent_has(args.query_url, message_id), "Query lost the message after exact retry")
    passed("exact retry returned the same messageId without adding an event or SSE read-model entry")


def main():
    parser = argparse.ArgumentParser(
        description=__doc__,
        epilog="Use dedicated local fixture databases without concurrent writers or replay controls. "
               "Start both HTTP hosts in bypass mode before running. The read DSNs need access to "
               "pg_control_system() and replication statistics; replica admin must be allowed to pause/resume WAL. "
               "PostgreSQL 14+ is required for pg_get_wal_replay_pause_state(). "
               "The synthetic send remains in the fixture; the script does not reset databases.",
        allow_abbrev=False,
    )
    parser.add_argument("--command-url", type=http_origin, required=True, metavar="HTTP_ORIGIN")
    parser.add_argument("--query-url", type=http_origin, required=True, metavar="HTTP_ORIGIN")
    parser.add_argument("--command-dsn", type=pg_uri, required=True, metavar="PG_URI")
    parser.add_argument("--read-primary-dsn", type=pg_uri, required=True, metavar="PG_URI")
    parser.add_argument("--replica-admin-dsn", type=pg_uri, required=True, metavar="PG_URI")
    parser.add_argument("--psql", required=True, help="psql executable name or path")
    parser.add_argument("--confirm-fixture", action="store_true", required=True,
                        help="confirm these are dedicated local fixtures and allow a temporary WAL replay pause")
    parser.add_argument("--io-timeout", type=positive_seconds, default=5.0, metavar="SECONDS",
                        help="per HTTP or psql operation (default: 5)")
    parser.add_argument("--wait-timeout", type=positive_seconds, default=30.0, metavar="SECONDS",
                        help="per pause, resume, projection or catch-up wait (default: 30)")
    args = parser.parse_args()
    try:
        run(args)
    except SmokeFailure as error:
        print(f"FAIL Cqrs smoke: {error}", file=sys.stderr, flush=True)
        return 1
    except KeyboardInterrupt:
        print("FAIL Cqrs smoke: interrupted", file=sys.stderr, flush=True)
        return 130
    passed("Cqrs smoke")
    return 0


if __name__ == "__main__":
    sys.exit(main())
