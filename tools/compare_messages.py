#!/usr/bin/env python3
"""Compare Rust Messages and the original .NET services on disposable loopback DBs.

Requires .NET Release builds of Messages.Api and AccessControl.Api and a Rust
release binary. Creates new PostgreSQL databases with createdb, never touches
an existing database other than connecting to create them. Leaves the new DBs
and service logs for inspection; destroy the disposable cluster after use.
--check-handoff is a separate, authenticated single-writer CI scenario. Use only
with an isolated runner, its disposable PostgreSQL and a synthetic PGPASSWORD.
"""

import argparse
import base64
from concurrent.futures import ThreadPoolExecutor
import hashlib
import hmac
import json
import os
import re
import secrets
import socket
import subprocess
from threading import Barrier
import time
import urllib.error
import urllib.parse
import urllib.request
import uuid
from contextlib import ExitStack, contextmanager
from pathlib import Path


class NoRedirect(urllib.request.HTTPRedirectHandler):
    def redirect_request(self, *args, **kwargs):
        return None


CLIENT = urllib.request.build_opener(urllib.request.ProxyHandler({}), NoRedirect())
KEY = secrets.token_hex(32)


def token(product, role, kind="agent"):
    def b64(data):
        return base64.urlsafe_b64encode(data).rstrip(b"=")

    now = int(time.time())
    claims = dict(iss="chat", aud="chat", iat=now, exp=now + 1800,
                  product=product, role=role, kind=kind)
    payload = b64(b'{"alg":"HS256","typ":"JWT"}') + b"." + b64(json.dumps(claims).encode())
    signature = hmac.new(KEY.encode(), payload, hashlib.sha256).digest()
    return (payload + b"." + b64(signature)).decode()


def request(base, path, jwt=None, payload=None, headers=None):
    headers = dict(headers or {})
    if jwt:
        headers["Authorization"] = f"Bearer {jwt}"
    data = None
    if payload is not None:
        headers["Content-Type"] = "application/json"
        data = json.dumps(payload).encode()
    return CLIENT.open(urllib.request.Request(base + path, data=data, headers=headers), timeout=12)


def result(base, path, jwt=None, payload=None, headers=None):
    try:
        response = request(base, path, jwt, payload, headers)
    except urllib.error.HTTPError as error:
        response = error
    with response:
        body = response.read().decode()
        if "json" in response.headers.get("Content-Type", "") and body:
            body = json.loads(body)
        return response.status, body


def until(check, label, timeout=15):
    end = time.monotonic() + timeout
    while time.monotonic() < end:
        value = check()
        if value:
            return value
        time.sleep(0.08)
    raise AssertionError(f"Timed out: {label}")


def allocate_listeners(count):
    with ExitStack() as stack:
        sockets = [stack.enter_context(socket.socket()) for _ in range(count)]
        for sock in sockets:
            sock.bind(("127.0.0.1", 0))
        return [sock.getsockname()[1] for sock in sockets]


@contextmanager
def service(name, argv, port, settings, log_dir, crash_on_exit=False, *, child_env=None):
    # Strip inherited service settings to avoid connecting to a non-fixture DB.
    inherited = ("CHAT_", "ASPNETCORE_", "DOTNET_", "ConnectionStrings__", "Services__", "Jwt__",
                 "Sse__", "ReadStore__", "EventStore__", "PG", "AuthMode", "BypassAuth", "DEPLOYMENT_PROFILE")
    env = (dict(child_env) if child_env is not None else
           {k: v for k, v in os.environ.items() if not k.startswith(inherited)})
    env.update(settings)
    base = f"http://127.0.0.1:{port}"
    logfile = log_dir / f"{name}.log"
    with logfile.open("wb") as log, subprocess.Popen(argv, env=env, cwd=log_dir, stdout=log, stderr=subprocess.STDOUT) as proc:
        try:
            def ready():
                assert proc.poll() is None, f"{name} exited; inspect {logfile}"
                try:
                    return result(base, "/hc") == (200, "ok")
                except urllib.error.URLError:
                    return False

            until(ready, f"{name} /hc; inspect {logfile}", timeout=45 if child_env is not None else 15)
            yield base
        finally:
            if proc.poll() is None:
                if crash_on_exit:
                    proc.kill()
                else:
                    proc.terminate()
                try:
                    proc.wait(5)
                except subprocess.TimeoutExpired:
                    proc.kill()
                    proc.wait()


def dotnet_settings(port, db_port, db_user, database, read_database=None, **extra):
    def dsn(db):
        return f"Host=127.0.0.1;Port={db_port};Database={db};Username={db_user};SSL Mode=Disable"

    return dict(ASPNETCORE_URLS=f"http://127.0.0.1:{port}", ASPNETCORE_ENVIRONMENT="Production",
                AuthMode="required", Jwt__SigningKey=KEY, ConnectionStrings__CommandDb=dsn(database),
                ConnectionStrings__ReadDb=dsn(read_database or database), Logging__LogLevel__Default="Warning", **extra)


def grant(access, owner, mode, action, product, role, target):
    res = result(access, f"/access/{mode}/{action}", owner, dict(
        correlationToken=str(uuid.uuid4()), subjectProduct=product, subjectRole=role,
        target=target, expiresAt=int(time.time() * 1000) + 3600000))
    assert res[0] == 200 and res[1]["success"], res


def verdict(access, jwt, mode, product, role, target):
    query = urllib.parse.urlencode(dict(product=product, role=role, target=target))
    code, body = result(access, f"/access/can-{mode}?{query}", jwt)
    assert code == 200, (code, body)
    return body["allowed"]


def event(response):
    fields = {}
    end = time.monotonic() + 8
    while time.monotonic() < end:
        line = response.readline()
        assert line, "SSE disconnected"
        if line == b"\n" and fields:
            data = json.loads(fields["data"])
            assert data["eventId"] == fields["id"] and data["eventType"] == fields["event"]
            return data
        if b": " in line and not line.startswith(b":"):
            name, value = line.decode().rstrip("\r\n").split(": ", 1)
            fields[name] = value
    raise AssertionError("SSE event missing")


METRICS = {
    # .NET keeps its chat_* metric names; the Rust service is named after its bounded context
    # (docs/service-naming-plan.md). The journal below uses logical names for both stacks.
    "dotnet": {"service_info": "chat_service_info", "sse_events_sent_total": "chat_sse_events_sent_total"},
    "rust": {"service_info": "messages_service_info", "sse_events_sent_total": "messages_sse_events_sent_total"},
}
SERVICE_IDENTITY = {"dotnet": "chat-messages", "rust": "messages"}


def messages_metrics(base, side):
    with request(base, "/metrics", headers={"Accept": "text/plain; version=0.0.4"}) as response:
        content_type = response.headers.get("Content-Type")
        samples = response.read().decode().splitlines()
        code = response.status
    schema = {}
    for logical, name in METRICS[side].items():
        metric_type = next(line.rsplit(" ", 1)[-1] for line in samples if line.startswith(f"# TYPE {name} "))
        sample = next(line for line in samples if line.startswith(f"{name}{{"))
        raw_labels, values = sample[len(name) + 1:].split("}", 1)
        labels = dict((key, value.strip('"')) for key, value in (pair.split("=", 1) for pair in raw_labels.split(",")))
        if logical == "service_info":
            # Validate the actual sample before normalizing the two intentional differences.
            for key in ("service", "service_name"):
                if labels.get(key) != SERVICE_IDENTITY[side]:
                    raise AssertionError(f"{side} {name}: unexpected {key}={labels.get(key)!r}")
                labels[key] = "messages"
        schema[logical] = dict(type=metric_type, labels=labels, value=int(values.split()[0]))
    return code, dict(contentType=content_type, metrics=schema)


JOURNAL = '"ReadModel"."integration_events"'


EVENT_STORE = '"Commands"."DomainEvents"'


@contextmanager
def reject_inserts(execute, table):
    """Fault applied only to a newly created fixture database for this run."""
    constraint = '"mrd_fixture_reject_append"'
    execute(f"ALTER TABLE {table} ADD CONSTRAINT {constraint} CHECK (false) NOT VALID")
    try:
        yield
    finally:
        execute(f"ALTER TABLE {table} DROP CONSTRAINT {constraint}")


def failing_journal(read_db):
    return reject_inserts(read_db, JOURNAL)


def journal_ids(read_db, token_id):
    return read_db(f'''SELECT "Id" FROM {JOURNAL}
                       WHERE COALESCE("Payload"->>'correlationId', "Payload"->>'CorrelationId') = '{uuid.UUID(token_id)}' ''').splitlines()


def committed_ids(command_db, token_id):
    return command_db(f'''SELECT "Id" FROM {EVENT_STORE}
                          WHERE "CorrelationToken" = '{uuid.UUID(token_id)}' ''').splitlines()


def send_with_journal_failure(connections, base, jwt, payload):
    command_db, read_db = connections
    token_id = payload["correlationToken"]
    code, reply = result(base, "/messages/send", jwt, payload)
    retry_code, retry = result(base, "/messages/send", jwt, payload)
    durable = committed_ids(command_db, token_id)
    assert code == retry_code == 200 and reply["success"] and retry == reply, (code, reply, retry_code, retry)
    assert durable == [reply["messageId"]] and not journal_ids(read_db, token_id), (durable, token_id)
    return reply


def reject_journal_append(connections, base, jwt, payload):
    with failing_journal(connections[1]):
        send_with_journal_failure(connections, base, jwt, payload)
    return 200, dict(success=True, retryStatus=200, committedDomainEvents=1, journalRows=0)


def event_store_failure(connections, base, jwt, payload):
    command_db, read_db = connections
    token_id = payload["correlationToken"]
    send = "/messages/send"
    with reject_inserts(command_db, EVENT_STORE):
        try:
            reply = request(base, send, jwt, payload)
        except urllib.error.HTTPError as error:
            reply = error
        with reply:
            status, correlation = reply.status, reply.headers.get("X-Correlation-Id")
        assert status == 500, status
        assert not committed_ids(command_db, token_id) and not journal_ids(read_db, token_id)
    code, recovered = result(base, send, jwt, payload)
    assert code == 200 and recovered["success"]
    assert committed_ids(command_db, token_id) == [recovered["messageId"]]
    assert len(journal_ids(read_db, token_id)) == 1
    return status, dict(correlationHeaderPresent=correlation is not None, correlationHeaderMatches=correlation == token_id,
                        domainEventsBeforeRetry=0, journalRowsBeforeRetry=0, retryStatus=code)


def concurrent_retry(connections, base, jwt, payload, stream):
    command_db, read_db = connections
    requests = 8
    ready = Barrier(requests, timeout=5)

    def send(_):
        ready.wait()
        return result(base, "/messages/send", jwt, payload)

    with request(base, stream, jwt) as notifications:
        with ThreadPoolExecutor(max_workers=requests) as pool:
            responses = list(pool.map(send, range(requests)))
        statuses = sorted(code for code, _ in responses)
        ids = {body["messageId"] for code, body in responses if code == 200 and body["success"]}
        assert statuses == [200] * requests and len(ids) == 1, responses
        [message_id] = ids
        durable = committed_ids(command_db, payload["correlationToken"])
        assert durable == [message_id], (durable, message_id)
        pointer = event(notifications)
        assert pointer["messageId"] == message_id and pointer["correlationId"] == payload["correlationToken"]
        assert journal_ids(read_db, payload["correlationToken"]) == [pointer["eventId"]]
    return 200, dict(requests=requests, successResponses=len(statuses), uniqueMessageIds=len(ids), domainEvents=1, journalRows=1)


def verify_addressed_pointers(read_db, base, jwt, payload, stream, expected):
    with request(base, stream, jwt) as notifications:
        code, reply = result(base, "/messages/send", jwt, payload)
        assert code == 200 and reply["success"], (code, reply)
        pointers = [event(notifications) for _ in expected]
    actual = sorted(pointer["to"] for pointer in pointers)
    assert actual == sorted(expected), (actual, expected)
    ids = {pointer["eventId"] for pointer in pointers}
    assert len(ids) == len(expected)
    assert sorted(ids) == sorted(journal_ids(read_db, payload["correlationToken"]))
    for pointer in pointers:
        assert pointer["messageId"] == reply["messageId"]
        assert pointer["correlationId"] == payload["correlationToken"]
        assert pointer["product"] == payload["product"]
        assert "text" not in pointer
    return code, dict(journalRows=len(ids), destinations=actual, senderProduct=payload["product"])


def compare(access, dotnet, rust, machine, fault_connections=None):
    source, peer, role = "Chat", "Peer", "@BE"
    target = f"@DO@{peer}"
    owner, author, reader = token(source, "@EX"), token(source, role), token(peer, "@DO")
    endpoints = [dotnet, rust]
    cases = {}

    def record(name, original, candidate):
        cases[name] = dict(dotnet=original, rust=candidate, equal=original == candidate)

    def compare_case(name, path, jwt=None, payload=None, headers=None):
        record(name, *(result(base, path, jwt, payload, headers) for base in endpoints))

    def command(to=target, **overrides):
        return dict(correlationToken=str(uuid.uuid4()), product=source, role=role,
                    to=to, text="Эталон: UTF-8") | overrides

    stream = f"/notifications/stream?product={source}"
    recent = f"/messages/recent?limit=5&product={peer}"
    compare_case("anonymous_send", "/messages/send", payload=command())
    compare_case("forged_header", "/messages/recent", headers={"x-chat-product": source, "x-chat-role": role})
    compare_case("role_mismatch", "/messages/send", author, command(role="@EX"))
    compare_case("replacement_character_before_acl", "/messages/send", author, command(text="bad\ufffd"))
    compare_case("control_character_before_acl", "/messages/send", author, command(text="bad\x00"))
    compare_case("replacement_priority_over_role_and_control", "/messages/send", author,
                 command(role="@EX", text="bad\x00\ufffd"))
    compare_case("invalid_correlation_before_text", "/messages/send", author,
                 command(correlationToken=str(uuid.UUID(int=0)), text="bad\ufffd"))
    compare_case("deny_write", "/messages/send", author, command())
    compare_case("deny_read", recent, author)
    compare_case("deny_cross_product_sse", stream, reader)
    compare_case("unknown_sse_cursor", stream, author, headers={"Last-Event-ID": str(uuid.uuid4())})
    compare_case("malformed_sse_cursor", stream, author, headers={"Last-Event-ID": "invalid"})
    compare_case("inbox_without_product", "/messages/inbox?role=%40DO", reader)
    read_receipt = dict(correlationToken=str(uuid.uuid4()), addressee="@DO")
    compare_case("unknown_guid_route", "/messages/not-a-uuid/read", reader, read_receipt)
    compare_case("anonymous_unknown_guid_route", "/messages/not-a-uuid/read", payload=read_receipt)
    compare_case("invalid_json_fields", "/messages/send", author, {"role": role})
    compare_case("scan_secrets", "/messages/scan-secrets", author)

    # The original AccessControl updates one asynchronously projected record.
    # Wait for each fixture command before issuing another for that subject.
    grant(access, owner, "write", "grant", source, role, target)
    until(lambda: verdict(access, machine, "write", source, role, target), "write grant projected by .NET AccessControl")
    grant(access, owner, "read", "grant", source, role, peer)
    until(lambda: verdict(access, machine, "read", source, role, peer), "read grant projected by .NET AccessControl")
    compare_case("allow_cross_product_read", recent, author)

    sent = command(text="Эталон: UTF-8 😀\n\tстрока", extendedFields={"fixture": "lifecycle"})
    published = []
    lifecycle_views = []
    attach = dict(correlationToken=str(uuid.uuid4()), attachmentId=str(uuid.uuid4()), role=role)
    read = dict(correlationToken=str(uuid.uuid4()), addressee=target)
    for base in endpoints:
        with request(base, stream, author) as notifications:
            assert notifications.headers.get("Content-Type") == "text/event-stream; charset=utf-8"
            status, response = result(base, "/messages/send", author, sent)
            assert status == 200 and response["success"], (status, response)
            pointer = event(notifications)
            assert pointer["messageId"] == response["messageId"]
            assert pointer["correlationId"] == sent["correlationToken"]
            assert result(base, "/messages/send", author, sent) == (status, response)
        message_id = response["messageId"]
        query = urllib.parse.urlencode({"role": "@DO", "product": peer})
        cursor_path = f"/messages/read-cursor?{query}"
        assert result(base, cursor_path, reader) == (200, dict(role="@DO", product=peer, lastReadAt=None))
        def populated_inbox():
            status, body = result(base, f"/messages/inbox?{query}", reader)
            assert status == 200, (status, body)
            return body if body["messages"] else None
        inbox = until(populated_inbox, "inbox projection")
        assert inbox["messages"][0]["messageId"] == message_id
        assert inbox["messages"][0]["text"] == sent["text"] and inbox["messages"][0]["product"] == source
        assert result(base, cursor_path, reader)[1]["lastReadAt"] == inbox["readUpTo"]
        empty = result(base, f"/messages/inbox?{query}", reader)
        assert empty[0] == 200 and empty[1]["messages"] == [] and empty[1]["readUpTo"] == inbox["readUpTo"]
        # The .NET handler queries MAX and rows separately; an event may
        # project between those queries. Check the stable watermark after read.
        assert empty[1]["storeVersion"] >= inbox["storeVersion"]
        assert empty[1]["storeVersion"] >= pointer["version"]
        for action, jwt, payload in (("attachments", author, attach), ("read", reader, read)):
            action_path = f"/messages/{message_id}/{action}"
            changed = result(base, action_path, jwt, payload)
            assert changed[0] == 200 and changed[1]["success"] and changed[1]["messageId"] == message_id, (action, changed)
            retried = result(base, action_path, jwt, payload)
            assert retried[0] == 200 and retried[1]["success"] and retried[1]["messageId"] == message_id, (action, retried)
        search_path = "/messages/search?" + urllib.parse.urlencode(dict(product=source, **{"from": role, "to": target}, text=sent["text"]))
        def projected_changes():
            status, rows = result(base, search_path, author)
            assert status == 200, (status, rows)
            return rows[0] if rows and rows[0]["attachments"] and rows[0]["readReceipts"] else None
        view = until(projected_changes, "attachment and receipt projection")
        assert view["id"] == message_id and view["attachments"] == [attach["attachmentId"]]
        assert view["extendedFields"] == sent["extendedFields"] and view["replyTo"] is None
        assert view["readReceipts"] == [dict(role="@DO", product=peer, moment=view["readReceipts"][0]["moment"])]
        assert view["readReceipts"][0]["moment"] >= view["timestamp"]
        # Only nondeterministic identity/time fields are normalized for comparison.
        view = dict(view, id="<id>", timestamp="<timestamp>", readReceipts=[dict(role="@DO", product=peer, moment="<moment>")])
        next_sent = command(text="Replay fixture")
        code, next_response = result(base, "/messages/send", author, next_sent)
        assert code == 200 and next_response["success"], (code, next_response)
        with request(base, stream, author, headers={"Last-Event-ID": pointer["eventId"]}) as resumed:
            replayed = event(resumed)
            assert replayed["messageId"] == next_response["messageId"]
            assert replayed["correlationId"] == next_sent["correlationToken"]
        published.append((set(response), set(pointer), {k: pointer[k] for k in ("eventType", "product", "from", "to")}))
        def newest():
            status, body = result(base, "/messages/recent?limit=1", author)
            assert status == 200 and body["product"] == source, (status, body)
            return body["messages"][0] if body["messages"] and body["messages"][0]["messageId"] == next_response["messageId"] else None
        last = until(newest, "latest Recent row")
        assert last["text"] == next_sent["text"]
        assert result(base, "/messages/last-timestamp", author) == (200, last["timestamp"])
        status, all_products = result(base, "/messages/recent?product=%20&limit=1", machine)
        fields = {key: value for key, value in all_products.items() if key != "messages"}
        fields["messages"] = [row["text"] for row in all_products["messages"]]
        lifecycle_views.append((view, (status, fields)))
    record("search_with_attachment_and_receipt", (200, lifecycle_views[0][0]), (200, lifecycle_views[1][0]))
    record("recent_blank_service_product", lifecycle_views[0][1], lifecycle_views[1][1])
    assert published[0] == published[1], published
    assert published[0][2] == dict(eventType="chat.message-addressed.v1", product=source, **{"from": role, "to": target})
    samples = [messages_metrics(base, side) for side, base in zip(("dotnet", "rust"), endpoints)]
    for code, sample in samples:
        assert code == 200 and sample["metrics"]["service_info"]["value"] == 1
        assert sample["metrics"]["sse_events_sent_total"]["value"] == 2, sample
    record("anonymous_metrics_service_info_and_sse_counter", *samples)
    print("MATCH authenticated send/retry, SSE live/replay and cross-product inbox with original AccessControl")
    if fault_connections:
        repeated = command(text="Fixture: concurrent retries share one token")
        record("concurrent_send_same_token", *(
            concurrent_retry(connections, base, author, repeated, stream)
            for connections, base in zip(fault_connections, endpoints, strict=True)
        ))
        failed_commit = command(text="Fixture: Event Store insert rejected")
        record("event_store_failure_correlation", *(
            event_store_failure(connections, base, author, failed_commit)
            for connections, base in zip(fault_connections, endpoints, strict=True)
        ))
        assert cases["event_store_failure_correlation"]["rust"][1]["correlationHeaderMatches"], cases["event_store_failure_correlation"]
        fixture = command(text="Fixture: journal append rejected")
        record("success_after_domain_commit_despite_journal_failure", *(
            reject_journal_append(psql, base, author, fixture)
            for psql, base in zip(fault_connections, endpoints, strict=True)
        ))

    if fault_connections:
        second_target = "@TE@Third"
        for destination in (second_target, peer):
            grant(access, owner, "write", "grant", source, role, destination)
            until(lambda: verdict(access, machine, "write", source, role, destination),
                  f"write grant projected for {destination}")
        multiple = command(to=f"{target} + {second_target} + {target}", text="Fixture: multiple recipients")
        broadcast = command(to=f"ALL@{peer}", text="Fixture: product broadcast")
        for name, payload, expected in (
            ("multi_recipient_pointer_dedup", multiple, [target, second_target]),
            ("all_product_marker", broadcast, [f"ALL@{peer}"]),
        ):
            record(name, *(verify_addressed_pointers(connections[1], base, author, payload, stream, expected)
                           for connections, base in zip(fault_connections, endpoints, strict=True)))
        # The product grant also permits its individual roles. Remove it first
        # so the explicit role-revoke check below remains meaningful.
        grant(access, owner, "write", "revoke", source, role, peer)
        until(lambda: not verdict(access, machine, "write", source, role, peer), "product write revoke projected")

    grant(access, owner, "write", "revoke", source, role, target)
    until(lambda: not verdict(access, machine, "write", source, role, target), "write revoke projected")
    grant(access, owner, "read", "revoke", source, role, peer)
    until(lambda: not verdict(access, machine, "read", source, role, peer), "read revoke projected")
    compare_case("deny_after_write_revoke", "/messages/send", author, sent)
    compare_case("deny_after_read_revoke", recent, author)
    for name in ("anonymous_send", "forged_header", "role_mismatch", "deny_write", "deny_read", "deny_after_write_revoke", "deny_after_read_revoke"):
        expected = 401 if name in ("anonymous_send", "forged_header") else 403
        assert cases[name]["dotnet"][0] == expected == cases[name]["rust"][0], (name, cases[name])
    return cases


def verify_restart_repair(start, connections):
    """Stop a live process while the partial failure still exists, then restart it."""
    product = f"Restart{uuid.uuid4().hex[:12]}"
    stream = f"/notifications/stream?product={product}"
    send = "/messages/send"
    anchor = dict(correlationToken=str(uuid.uuid4()), product=product, role="@BE", to="@DO", text="Before restart")
    missed = dict(anchor, correlationToken=str(uuid.uuid4()), text="Event Store committed, journal rejected")
    with ExitStack() as running:
        base = running.enter_context(start("before"))
        with request(base, stream) as live:
            code, reply = result(base, send, payload=anchor)
            assert code == 200 and reply["success"]
            previous = event(live)
            assert previous["messageId"] == reply["messageId"]
        with failing_journal(connections[1]):
            acknowledged = send_with_journal_failure(connections, base, None, missed)
            running.close()  # No repair can succeed before the old process has stopped.
    read_db = connections[1]
    assert journal_ids(read_db, missed["correlationToken"]) == []
    with start("after") as base:
        # Observe autonomous startup recovery, before opening SSE or retrying HTTP.
        ids = until(lambda: journal_ids(read_db, missed["correlationToken"]), "startup journal repair")
        with request(base, stream, headers={"Last-Event-ID": previous["eventId"]}) as resumed:
            recovered = event(resumed)
        status, retry = result(base, send, payload=missed)
        assert status == 200 and retry == acknowledged
        assert recovered["eventId"] == ids[0]
        assert recovered["messageId"] == acknowledged["messageId"]
        assert recovered["correlationId"] == missed["correlationToken"]
        assert journal_ids(read_db, anchor["correlationToken"]) == [previous["eventId"]]
        assert journal_ids(read_db, missed["correlationToken"]) == [recovered["eventId"]]
    return 200, dict(startupRepaired=True, resumeFromOriginalCursor=True, recoveredMessages=1, retryMessageIdStable=True)


def verify_store_placement(stores, split):
    probe = '''SELECT current_database(),
                      to_regclass('"Commands"."DomainEvents"') IS NOT NULL,
                      to_regclass('"ReadModel"."messages"') IS NOT NULL,
                      to_regclass('"ReadModel"."integration_events"') IS NOT NULL'''
    result = {}
    for host, (command, read) in zip(("dotnet", "rust"), stores, strict=True):
        command_db, *command_flags = command(probe).split("|")
        read_db, *read_flags = read(probe).split("|")
        assert (command_db != read_db) == split, (host, command_db, read_db)
        assert command_flags == (["t", "f", "f"] if split else ["t"] * 3), (host, command_flags)
        assert read_flags == (["f", "t", "t"] if split else ["t"] * 3), (host, read_flags)
        def tables(flags):
            return [table for table, exists in zip(("DomainEvents", "messages", "integration_events"), flags, strict=True)
                    if exists == "t"]
        result[host] = dict(separateDatabases=split, commandTables=tables(command_flags), readTables=tables(read_flags))
    print("MATCH Command/Read placement in " + ("separate databases" if split else "separate schemas of one database per host"))
    return result


def handoff_snapshot(query):
    # One statement, including the complete durable rows, not just row counts.
    return json.loads(query('''SELECT jsonb_build_array(
        (SELECT coalesce(jsonb_agg(d ORDER BY "Id", "Version"), '[]') FROM "Commands"."DomainEvents" d),
        (SELECT coalesce(jsonb_agg(e ORDER BY "Sequence"), '[]') FROM "ReadModel"."integration_events" e),
        (SELECT coalesce(jsonb_agg(m ORDER BY "Id"), '[]') FROM "ReadModel"."messages" m),
        (SELECT coalesce(jsonb_agg(i ORDER BY "Id"), '[]') FROM "ReadModel"."inbox" i),
        (SELECT coalesce(jsonb_agg(c ORDER BY "Id"), '[]') FROM "ReadModel"."last_read" c))'''))


def handoff_retry_ok(status, reply, expected_id, unchanged):
    return (unchanged and status == 200 and isinstance(reply, dict)
            and reply.get("success") is True and reply.get("messageId") == expected_id)


def handoff(args, chat, rust, out, password):
    """Use the production API for both writers. No rebuild or live DB option."""
    keep = {"PATH", "LANG", "LC_ALL", "TMPDIR", "TMP", "TEMP", "SYSTEMROOT", "DOTNET_ROOT"}
    child_env = {k: v for k, v in os.environ.items() if k.upper() in keep}
    child_env.update(HOME=str(out), USERPROFILE=str(out), DOTNET_CLI_HOME=str(out),
                     DOTNET_CLI_TELEMETRY_OPTOUT="1", NO_PROXY="127.0.0.1,localhost")
    pg_env = dict(child_env, PGPASSWORD=password, PGCLIENTENCODING="UTF8", PGCONNECT_TIMEOUT="5")
    pg = ["-w", "-h", "127.0.0.1", "-p", str(args.pg_port), "-U", args.pg_user]
    names = {key: f"messages_ci_{key}_{uuid.uuid4().hex}" for key in ("acl", "native", "legacy", "imported")}
    created = set()

    def sql(key, statement, data=None):
        db = names[key]
        assert db in created
        return subprocess.run([args.psql, *pg, "-XqAt", "-v", "ON_ERROR_STOP=1", "-d", db, "-c", statement],
                              input=data, capture_output=True, timeout=15, check=True, env=pg_env).stdout

    def snapshot(key):
        return handoff_snapshot(lambda statement: sql(key, statement))

    for key, db in names.items():
        subprocess.run([args.createdb, *pg, "--maintenance-db=postgres", "--template=template0", db],
                       env=pg_env, capture_output=True, check=True, timeout=30)
        created.add(db)
        assert sql(key, 'SELECT current_database()').decode().strip() == db

    author, reader = token("Chat", "@TestSender"), token("Peer", "@TestReader")
    machine, target = token("Chat", "@Messages", "service"), "@TestReader@Peer"
    inbox = "/messages/inbox?product=Peer&role=%40TestReader"
    cursor = "/messages/read-cursor?product=Peer&role=%40TestReader"
    stream = "/notifications/stream?product=Chat"
    send = "/messages/send"

    @contextmanager
    def start(key, stage, *, reference=False):
        db, port = names[key], allocate_listeners(1)[0]
        assert db in created
        if reference:
            component = "AccessControl" if key == "acl" else "Messages"
            dll = chat / f"src/{component}.Api/bin/Release/net8.0/{component}.Api.dll"
            argv = ["dotnet", dll]
            settings = dotnet_settings(port, args.pg_port, args.pg_user, db, Sse__HeartbeatMs="500")
            for field in ("ConnectionStrings__CommandDb", "ConnectionStrings__ReadDb"):
                settings[field] += ";Password=" + password
            if key != "acl":
                settings.update(Services__AccessControl=access + "/", Services__AccessControlToken=machine)
        else:
            argv = [rust]
            dsn = f"postgres://{args.pg_user}:{password}@127.0.0.1:{args.pg_port}/{db}?sslmode=disable"
            settings = dict(DEPLOYMENT_PROFILE="BudgetCqrs", AuthMode="required", CHAT_ENVIRONMENT="Production",
                            CHAT_POSTGRES_URL=dsn, CHAT_READ_POSTGRES_URL=dsn, CHAT_LISTEN_ADDR=f"127.0.0.1:{port}",
                            CHAT_JWT_SIGNING_KEY=KEY, CHAT_ACCESS_CONTROL_TRANSPORT="http", CHAT_SSE_HEARTBEAT_MS="500",
                            CHAT_ACCESS_CONTROL_URL=access + "/", CHAT_ACCESS_CONTROL_TOKEN=machine)
        with service(f"{key}-{stage}", argv, port, settings, out, child_env=child_env) as base:
            yield base
        until(lambda: sql(key, 'SELECT count(*) FROM pg_stat_activity WHERE datname=current_database() '
                               'AND pid<>pg_backend_pid()').strip() == b'0', 'previous writer stopped')

    def ok(base, path, jwt, payload=None):
        status, response = result(base, path, jwt, payload)
        assert status == 200 and (payload is None or response["success"] is True)
        return response

    def seed(key):
        items = []
        attachment = str(uuid.uuid4())
        with start(key, "writer", reference=key == "legacy") as base:
            for index in (1, 2):
                body = dict(product="Chat", role="@TestSender", to=target, text=f"Проверка {index} 🟣",
                            correlationToken=str(uuid.uuid4()))
                with request(base, stream, author) as live:
                    reply = ok(base, send, author, body)
                    pointer = event(live)
                mid = reply["messageId"]
                assert pointer["messageId"] == mid and pointer["correlationId"] == body["correlationToken"]
                assert pointer["to"] == target and "text" not in pointer and ok(base, send, author, body) == reply
                until(lambda: len(snapshot(key)[3]) == index, "initial inbox row")
                if index == 1:
                    ok(base, f"/messages/{mid}/read", reader, dict(correlationToken=str(uuid.uuid4()), addressee=target))
                    until(lambda: snapshot(key)[4], "initial read cursor")
                else:
                    ok(base, f"/messages/{mid}/attachments", author,
                       dict(correlationToken=str(uuid.uuid4()), role=body["role"], attachmentId=attachment))
                    until(lambda: any(m["Id"] == mid and m["Attachments"] == [attachment] for m in snapshot(key)[2]),
                          "attachment projection")
                items.append((body, pointer))
        rows = snapshot(key)
        assert list(map(len, rows)) == [4, 2, 2, 2, 1]
        assert {e["BoundedContext"] for e in rows[0]} == {"IMessages" if key == "legacy" else "Chat"}
        assert [e["Id"] for e in rows[1]] == [p["eventId"] for _, p in items]
        return items, attachment

    def check(key, items, attachment):
        print("Checking", key, "handoff", flush=True)
        original = snapshot(key)
        previous = original[4][0]["LastReadAt"]
        (first, anchor), (body, pointer) = items
        expected = {anchor["messageId"]: first["text"], pointer["messageId"]: body["text"]}
        with start(key, "candidate") as base:
            assert snapshot(key) == original
            assert result(base, inbox)[0] == 401 and result(base, inbox, author)[0] == 403
            recent = ok(base, "/messages/recent?product=Chat", author)["messages"]
            assert len(recent) == 2 and {m["messageId"]: m["text"] for m in recent} == expected
            assert all(m["to"] == [dict(product="Peer", role="@TestReader")] for m in recent)
            found = ok(base, "/messages/search?product=Chat", author)
            assert len(found) == 2 and {m["id"]: m["text"] for m in found} == expected
            indexed = {m["id"]: m for m in found}
            receipt = dict(product="Peer", role="@TestReader", moment=previous)
            assert indexed[anchor["messageId"]]["readReceipts"] == [receipt]
            assert indexed[pointer["messageId"]]["attachments"] == [attachment]
            try:
                with request(base, stream, author, headers={"Last-Event-ID": anchor["eventId"]}) as resumed:
                    assert key != "imported" and event(resumed) == pointer
            except urllib.error.HTTPError as error:
                with error:
                    assert key == "imported" and error.code in (400, 409)
            assert ok(base, cursor, reader)["lastReadAt"] == previous and snapshot(key) == original
            unread = ok(base, inbox, reader)
            assert unread["since"] == previous and len(unread["messages"]) == 1
            row = unread["messages"][0]
            assert (row["messageId"], row["text"]) == (pointer["messageId"], body["text"])
            last = unread["readUpTo"]
            assert last == row["timestamp"] > previous and ok(base, cursor, reader)["lastReadAt"] == last
        saved = snapshot(key)
        assert saved[:4] == original[:4] and len(saved[4]) == 1 and saved[4][0]["LastReadAt"] == last
        with start(key, "restart") as base:
            assert ok(base, inbox, reader)["messages"] == [] and snapshot(key) == saved
            status, reply = result(base, send, author, body)
        after = snapshot(key)
        if not handoff_retry_ok(status, reply, pointer["messageId"], after == saved):
            same_id = isinstance(reply, dict) and reply.get("messageId") == pointer["messageId"]
            reason = (f"{key}: original send HTTP {status}, changed={int(after != saved)}, "
                      f"events_delta={len(after[0])-len(saved[0])}, notifications_delta={len(after[1])-len(saved[1])}, "
                      f"same_id={int(same_id)}")
            if os.environ.get("GITHUB_ACTIONS") == "true":
                print(f"::error title=Messages PostgreSQL handoff::{reason}")
            print("FAIL", reason)
            return False
        if os.environ.get("GITHUB_ACTIONS") == "true":
            print(f"::notice title=Messages PostgreSQL handoff::{key}: preserved original ID, cursor and history")
        print("PASS", key, "authenticated restart, cursor, unread, original ID and exact persisted history")
        return True

    with start("acl", "reference", reference=True) as access:
        scope = ("Chat", "@TestSender", target)
        assert not verdict(access, machine, "write", *scope)
        grant(access, token("Chat", "@EX"), "write", "grant", *scope)
        until(lambda: verdict(access, machine, "write", *scope), "synthetic cross-product grant")
        native = seed("native")
        legacy = seed("legacy")
        with start("imported", "schema", reference=True):
            pass
        # Copy only the three materialized tables between this run's fresh DBs.
        # The source has no writer. Never delete or rewrite historical events.
        assert snapshot("imported") == [[], [], [], [], []]
        archive = snapshot("legacy")
        for table in ("messages", "inbox", "last_read"):
            copy = f'COPY "ReadModel"."{table}" '
            sql("imported", copy + "FROM STDIN BINARY", sql("legacy", copy + "TO STDOUT BINARY"))
        assert snapshot("legacy") == archive and snapshot("imported") == [[], [], *archive[2:]]
        outcomes = [check("native", *native), check("legacy", *legacy), check("imported", *legacy)]
        return int(not all(outcomes))


def main():
    parser = argparse.ArgumentParser(description=__doc__, allow_abbrev=False)
    parser.add_argument("--chat", required=True, type=Path, help="original .NET checkout")
    parser.add_argument("--rust", required=True, type=Path, help="Rust release binary")
    parser.add_argument("--createdb", default="createdb")
    parser.add_argument("--psql", help="also test a journal append failure using this psql executable (new fixture DBs only)")
    parser.add_argument("--split-stores", action="store_true", help="use distinct Command and Read databases for both hosts; requires --psql to verify table placement")
    parser.add_argument("--restart-repair", action="store_true", help="also stop both hosts after a journal failure and audit automatic startup repair (requires --psql)")
    parser.add_argument("--pg-port", required=True, type=int)
    parser.add_argument("--pg-user", required=True)
    parser.add_argument("--out", required=True, type=Path, help="new directory, outside source control")
    parser.add_argument("--strict", action="store_true", help="exit 1 for any wire difference")
    parser.add_argument("--isolated-runner", action="store_true")
    parser.add_argument("--check-handoff", action="store_true", help="only test authenticated, sequential handoff on fresh loopback databases")
    args = parser.parse_args()
    if not re.fullmatch(r"[A-Za-z_][A-Za-z0-9_]{0,62}", args.pg_user):
        parser.error("--pg-user must be a PostgreSQL identifier")
    if (args.split_stores or args.restart_repair) and not args.psql:
        parser.error("--split-stores and --restart-repair require --psql to verify persisted state")
    chat, rust, out = args.chat.resolve(), args.rust.resolve(), args.out.resolve()
    if args.check_handoff or args.isolated_runner:
        password = os.environ.get("PGPASSWORD", "")
        if (not __debug__ or not args.check_handoff or not args.isolated_runner or not args.psql or
                args.split_stores or args.restart_repair or args.strict or not 1024 <= args.pg_port <= 65535 or
                not re.fullmatch(r"[A-Za-z0-9._-]{1,128}", password) or not rust.is_file() or
                not all((chat / f"src/{name}.Api/bin/Release/net8.0/{name}.Api.dll").is_file()
                        for name in ("AccessControl", "Messages"))):
            parser.error("handoff needs assertions, isolated runner, psql, synthetic PGPASSWORD and built services")
        out.mkdir(parents=True, exist_ok=False)
        try:
            return handoff(args, chat, rust, out, password)
        except Exception as error:
            # Never include response bodies, SQL output, service logs or credentials in CI.
            import traceback
            lines = [str(f.lineno) for f in traceback.extract_tb(error.__traceback__) if f.filename == __file__]
            reason = f"{type(error).__name__} at compare_messages lines {','.join(lines)}"
            if os.environ.get("GITHUB_ACTIONS") == "true":
                print(f"::error title=Messages handoff fixture::{reason}")
            print("FAIL Messages handoff:", reason)
            return 1
    suffix = uuid.uuid4().hex[:12]
    names = ["access", "net", "rust"]
    if args.split_stores:
        names += ["net_read", "rust_read"]
    database = {name: f"messages_compare_{name}_{suffix}" for name in names}
    out.mkdir(parents=True, exist_ok=False)
    pg_connection = ["-h", "127.0.0.1", "-p", str(args.pg_port), "-U", args.pg_user, "-w"]
    for db in database.values():
        subprocess.run([args.createdb, *pg_connection, db], check=True)
    if not args.split_stores:
        database.update(net_read=database["net"], rust_read=database["rust"])

    def psql_on(db):
        def execute(statement):
            return subprocess.check_output([
                args.psql, *pg_connection, "-d", db, "-XqAt", "-v", "ON_ERROR_STOP=1", "-c", statement,
            ], timeout=12, text=True).strip()
        return execute
    fault_connections = [(psql_on(database[name]), psql_on(database[f"{name}_read"]))
                         for name in ("net", "rust")] if args.psql else None
    net_dll = chat / "src/Messages.Api/bin/Release/net8.0/Messages.Api.dll"
    access_dll = chat / "src/AccessControl.Api/bin/Release/net8.0/AccessControl.Api.dll"
    ports = allocate_listeners(3)
    machine = token("Chat", "@Messages", "service")
    with ExitStack() as services:
        access = services.enter_context(service("access", ["dotnet", access_dll], ports[0],
            dotnet_settings(ports[0], args.pg_port, args.pg_user, database["access"]), out))
        net_settings = dotnet_settings(ports[1], args.pg_port, args.pg_user, database["net"], database["net_read"],
            Services__AccessControl=f"{access}/", Services__AccessControlToken=machine, Sse__HeartbeatMs="250")
        original = services.enter_context(service("net", ["dotnet", net_dll], ports[1], net_settings, out))
        def dsn(name):
            return f"postgres://{args.pg_user}@127.0.0.1:{args.pg_port}/{database[name]}?sslmode=disable"

        rust_settings = dict(
            DEPLOYMENT_PROFILE="BudgetCqrs", AuthMode="required", CHAT_POSTGRES_URL=dsn("rust"),
            CHAT_READ_POSTGRES_URL=dsn("rust_read"), CHAT_LISTEN_ADDR=f"127.0.0.1:{ports[2]}", CHAT_JWT_SIGNING_KEY=KEY,
            CHAT_ACCESS_CONTROL_URL=f"{access}/", CHAT_ACCESS_CONTROL_TOKEN=machine, CHAT_SSE_HEARTBEAT_MS="250")
        candidate = services.enter_context(service("rust", [rust], ports[2], rust_settings, out))
        topology = verify_store_placement(fault_connections, args.split_stores) if fault_connections else None
        cases = compare(access, original, candidate, machine, fault_connections)
    if args.restart_repair:
        def start_net(stage):
            port = allocate_listeners(1)[0]
            return service(f"restart-net-{stage}", ["dotnet", net_dll], port,
                           dict(net_settings, AuthMode="bypass", ASPNETCORE_URLS=f"http://127.0.0.1:{port}"),
                           out, crash_on_exit=stage == "before")

        def start_rust(stage):
            port = allocate_listeners(1)[0]
            return service(f"restart-rust-{stage}", [rust], port,
                           dict(rust_settings, AuthMode="bypass", CHAT_LISTEN_ADDR=f"127.0.0.1:{port}"),
                           out, crash_on_exit=stage == "before")

        net_result = verify_restart_repair(start_net, fault_connections[0])
        rust_result = verify_restart_repair(start_rust, fault_connections[1])
        cases["startup_repair_after_process_death"] = dict(dotnet=net_result, rust=rust_result, equal=net_result == rust_result)
    (out / "wire.json").write_text(json.dumps(cases, indent=2, ensure_ascii=False) + "\n", encoding="utf-8")
    if topology:
        (out / "topology.json").write_text(json.dumps(topology, indent=2) + "\n", encoding="utf-8")
    for name, result_pair in cases.items():
        print(f"{'MATCH' if result_pair['equal'] else 'DIFF'}: {name} (.NET {result_pair['dotnet'][0]}, Rust {result_pair['rust'][0]})")
    return int(any(not pair["equal"] and (args.strict or not accepted_canvas_difference(name, pair))
                   for name, pair in cases.items()))


def accepted_canvas_difference(name, pair):
    if name == "scan_secrets":
        # The accepted Query API excludes this diagnostic endpoint.
        return pair["dotnet"][0] == 200 and pair["rust"][0] == 404
    if name == "event_store_failure_correlation":
        # Command API trace_rule [7] requires X-Correlation-Id for a 5xx.
        # The original split Messages host does not currently return it.
        dotnet, rust = pair["dotnet"], pair["rust"]
        return (dotnet[0] == rust[0] == 500 and not dotnet[1]["correlationHeaderPresent"]
                and rust[1]["correlationHeaderMatches"]
                and dict(dotnet[1], correlationHeaderPresent=True, correlationHeaderMatches=True) == rust[1])
    return False


if __name__ == "__main__":
    raise SystemExit(main())
