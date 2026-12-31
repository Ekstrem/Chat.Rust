#!/usr/bin/env python3
"""Agents CI: single-writer .NET -> Rust -> .NET -> Rust, sharing one fresh PostgreSQL DB.

Run only on an isolated runner: the Rust binary listens on all interfaces. No live
service URLs or existing application databases are accepted. Unlike the two-DB
differential, this checks the actual persisted payloads, not just HTTP wire parity.
--check-restart checks lagging projections and live recovery after rejected writes.
--check-registry-failure checks live bindings on notification and reservation failures.
--check-history checks cold starts, drain after disconnect and authenticated v1 subjects.
--check-startup16 runs the same .NET history against either bc74fd7c or the candidate on PG16.
--legacy-rust seeds mixed history with the pinned pre-change writer and the .NET reference.
"""

import argparse
from contextlib import contextmanager, nullcontext
import http.client
import json
import os
from pathlib import Path
import re
import secrets
import subprocess
import sys
import tempfile
import time
import urllib.parse
import urllib.request
import uuid

import compare_agents as api


class Rejected(Exception):
    pass


class NoRedirect(urllib.request.HTTPRedirectHandler):
    def redirect_request(self, *args, **kwargs):
        return None


def require(condition, reason):
    if not condition:
        raise Rejected(reason)


class Occupied(Rejected):
    pass


def require_idle(db, database, timeout=0):
    # A snapshot of our disposable DB, NOT a fence against future connections.
    # Only this harness starts writers, serially, and waits for each child to exit.
    require_fixture(db, database)
    deadline = time.monotonic() + timeout
    while db.psql('shared', '''SELECT NOT EXISTS (SELECT FROM pg_catalog.pg_stat_activity
        WHERE datname=current_database() AND pid<>pg_backend_pid())
        AND NOT EXISTS (SELECT FROM pg_catalog.pg_prepared_xacts WHERE database=current_database())''') != 't':
        if not timeout:
            raise Occupied('fixture still has a connection or prepared transaction')
        require(time.monotonic() < deadline, 'fixture not idle after writer shutdown')
        time.sleep(0.05)


@contextmanager
def writer(db, database, side):
    require_idle(db, database)
    args = db.args
    # This Differential owns only its process. The outer one owns the database.
    instance = api.Differential(args)
    port, = api.allocate_listeners(1)
    base = f"http://127.0.0.1:{port}"
    common = {"AuthMode": "required", "Sse__HeartbeatMs": "500", "GrpcPilot__Enabled": "false"}
    try:
        if side == "dotnet":
            dsn = instance.dotnet_dsn(database)
            instance.start_process(side, ["dotnet", str(args.dotnet), "--urls", base], {
                **common, "DOTNET_ENVIRONMENT": "Production", "Jwt__SigningKey": api.KEY,
                "ConnectionStrings__CommandDb": dsn, "ConnectionStrings__ReadDb": dsn,
                "Logging__LogLevel__Default": "Warning",
            })
        else:
            require(side in ('rust', 'legacy'), 'unexpected replay writer')
            executable = args.legacy_rust if side == 'legacy' else args.rust
            dsn = instance.rust_dsn(database)
            instance.start_process(side, [str(executable)], {
                **common, "CHAT_ENVIRONMENT": "Production", "CHAT_JWT_SIGNING_KEY": api.KEY,
                "CHAT_POSTGRES_URL": dsn, "CHAT_READ_POSTGRES_URL": dsn, "PORT": str(port),
            })
        instance.wait_ready(side, base)
        api.metric_service_label(api.http_result(base, "GET", "/metrics")[1], 'rust' if side == 'legacy' else side)
        if side == 'rust':
            # Test the executable, not just the router used by the self-hosted tests.
            require(api.http_result(base, 'GET', '/health')[0] == 200, 'Rust liveness failed')
            status, health = api.http_result(base, 'GET', '/health/deep')
            if args.check_startup16 == 'baseline':
                require(status == 404, 'expected bc74fd7c without deep health')
            else:
                require(status == 200 and health['status'] == 'ok' and
                        {k: v['status'] for k, v in health['checks'].items()} ==
                        {'postgres_command': 'ok', 'postgres_read': 'ok'}, 'Rust deep health check failed')
        yield base
    finally:
        instance.cleanup()
        require_idle(db, database, timeout=5)


def replay(base, service, cursor):
    # Both servers emit their first heartbeat *after* draining historical events.
    # A 200 followed by heartbeat alone is NOT a successful non-empty replay.
    events = []
    with api.open_stream(base, service, cursor) as response:
        require(response.status == 200, f"SSE HTTP {response.status}")
        require(response.headers.get_content_type() == "text/event-stream", "not SSE")
        frame = {}
        for _ in range(256):  # 39 four-line frames plus the terminating heartbeat
            raw = response.readline(65537)
            require(raw and len(raw) <= 65536, "truncated or oversized frame")
            line = raw.decode().rstrip("\r\n")
            if line == ": heartbeat" and not frame:
                return events
            if not line and frame:
                data = json.loads(frame["data"])
                require(set(data) == api.REGISTRY_FIELDS and frame["id"] == data["eventId"] and
                        frame["event"] == data["eventType"], "v1 envelope mismatch")
                events.append(data)
                frame = {}
            elif line and not line.startswith(":"):
                key, sep, value = line.partition(":")
                require(sep and key not in frame, "malformed SSE field")
                frame[key] = value.lstrip()
    raise Rejected("missing end of replay")


def snapshot(db):
    # Compare complete old rows, including IDs, sequence numbers and original JSONB.
    return json.loads(db.psql("shared", '''SELECT jsonb_build_array(
        coalesce((SELECT jsonb_agg(r ORDER BY "Sequence") FROM "ReadModel"."registry_events" r), '[]'),
        coalesce((SELECT jsonb_object_agg("CorrelationToken", d) FROM "Commands"."DomainEvents" d), '{}'))'''))


def check_bindings(db, base, expected):
    # Reservations are durable at command completion. Only projections may lag.
    reserved = json.loads(db.psql("shared", '''SELECT coalesce(jsonb_agg(
        jsonb_build_array("Product", "Role", "SessionId")), '[]')
        FROM "ReadModel"."agent_session_reservations"'''))
    require(sorted(reserved) == sorted([p, r, s] for p, roles in expected.items() for r, s in roles.items()),
            "session reservations do not match writer history")
    for product, roles in expected.items():
        deadline = time.monotonic() + 10
        service = api.token(product, "@Messages", "service")
        while True:
            status, rows = api.http_result(base, "GET", f"/agents/session-bindings?product={product}", service)
            require(status == 200, f"bindings HTTP {status}")
            if len(rows) == len(roles) and all(r["product"] == product for r in rows) and (
                    {r["role"]: r["sessionId"] for r in rows} == roles):
                break
            require(time.monotonic() < deadline, "bindings do not match writer history")
            time.sleep(0.1)


def exercise(db):
    database = "agents_replay_" + uuid.uuid4().hex
    db.create_database(database)
    db.databases["shared"] = database
    journal, commands = [], {}
    bindings, history, failed = {"Chat": {}, "Other": {}}, [], []

    def write(product, role, session):
        nonlocal journal, commands
        token = str(uuid.uuid4())
        body = {"correlationToken": token, "product": product, "role": role}
        if session:
            body["sessionId"] = session
        action = "register" if session else "deregister"
        for _ in range(2):
            status, reply = api.http_result(base, "POST", f"/agents/{action}", api.token(product, role), body)
            require(status == 200 and reply["success"] is True, f"{side} {action} HTTP {status}")
        if session:
            bindings[product][role] = session
        else:
            del bindings[product][role]
        check_bindings(db, base, bindings)
        entries, log = snapshot(db)
        require(entries[:-1] == journal and len(entries) == len(journal) + 1 and
                {k: v for k, v in log.items() if k != token} == commands and token in log,
                f"{side}: lost, changed or duplicated durable row")
        journal, commands = entries, log
        version = log[token]["Version"]
        stored = entries[-1]["Payload"]
        require(stored.get("Product", stored.get("product")) == product and
                stored.get("EventId", stored.get("eventId")) == entries[-1]["Id"] and
                stored.get("CorrelationId", stored.get("correlationId")) == token,
                f"{side}: wrong registry event identity")
        event_type = "chat.agent-registered.v1" if session else "chat.agent-deregistered.v1"
        history.append(dict(eventId=entries[-1]["Id"], eventType=event_type,
                            version=version, occurredAt=version, product=product,
                            role=stored.get("Role", stored.get("role")), sessionId=session,
                            registeredAt=version if session else None, correlationId=token))

    def verify(position):
        expected = [e for e in history[position + 1:] if e["product"] == "Chat"]
        label = f"{side} after #{position + 1}, journal length {len(history)}"
        try:
            actual = replay(base, db.service, history[position]["eventId"])
            require(actual == expected, f"replay mismatch: received {len(actual)}, expected {len(expected)}")
        except Rejected as error:
            failed.append(f"{label}: {error}")
        else:
            print(f"PASS {label}: {len(expected)} frames")

    for step, side in enumerate(("dotnet", "rust", "dotnet", "rust")):
        with writer(db, database, side) as base:
            require(snapshot(db) == [journal, commands], f"{side}: startup changed history")
            check_bindings(db, base, bindings)
            if step == 0:
                write("Chat", "@TestA", "a")
                write("Chat", "@TestA", "b")
                write("Other", "@TestA", "other-a")
                verify(0)
            elif step == 1:
                verify(0)  # .NET cursor, .NET rows
                write("Chat", "@TestA", "c")
                write("Chat", "@TestB", "b")
                write("Chat", "@TestA", None)
                write("Other", "@TestB", "other-b")
                verify(0)  # .NET cursor, both writers, both products
                verify(3)
            elif step == 2:
                verify(0)
                verify(1)  # rollback must see every new Rust event
                verify(3)  # rollback with a Rust cursor
                write("Chat", "@TestA", "d")
                write("Chat", "@TestB", None)
                verify(7)
            else:
                verify(3)  # Rust cursor, both writers
                verify(5)  # only .NET rows remain for Chat
                verify(8)  # end-of-log cursor: no duplicates
    require(snapshot(db) == [journal, commands], "final history changed")
    require(not failed, "\n".join(failed))


def projection(db):
    return json.loads(db.psql("shared", '''SELECT coalesce(jsonb_agg(a ORDER BY "Id"), '[]')
        FROM "ReadModel"."agents" a'''))


def wait_projection(db, expected):
    # Do not assume the API uses this table, or that background recovery is instantaneous.
    deadline = time.monotonic() + 10
    while True:
        rows = projection(db)
        if (len(rows) == len(expected) and all(r["Product"] == "Chat" for r in rows) and
                {r["Role"]: (r["State"], r["SessionId"]) for r in rows} == expected):
            return rows
        require(time.monotonic() < deadline, "projection did not converge to committed bindings")
        time.sleep(0.1)


def durable(db):
    return snapshot(db), db.psql("shared", '''SELECT jsonb_agg(r ORDER BY "Product", "Role")
        FROM "ReadModel"."agent_session_reservations" r''')


def require_fixture(db, database):
    require(db.args.isolated_runner and db.pg_host == "127.0.0.1" and
            re.fullmatch(r"agents_replay_[0-9a-f]{32}", database) and
            db.databases == {"shared": database} and db.created_databases == [database],
            "expected a fresh database owned by this test")
    require(db.psql("shared", "SELECT current_database()") == database, "wrong fixture database")


def restore_early_projection(db, database):
    # The writer is stopped. Reproduce the persisted cut between command acknowledgement
    # and projection commit, without relying on process timing or a particular queue/lock.
    require_fixture(db, database)
    db.psql("shared", '''BEGIN;
        SET LOCAL lock_timeout = '2s';
        UPDATE "ReadModel"."agents" a
        SET ("State", "SessionId", "RegisteredAt", "Version") =
            (b."State", b."SessionId", b."RegisteredAt", b."Version")
        FROM public.fixture_before b
        WHERE a."Id" = b."Id" AND a."Product" = 'Chat' AND a."Role" IN ('@TestA','@TestB');
        DELETE FROM "ReadModel"."agents" WHERE "Product" = 'Chat' AND "Role" = '@TestC';
        DROP TABLE public.fixture_before;
        COMMIT;''')


def ready_bindings(db, base, expected, previous):
    # A temporarily closed endpoint is not a stale success, nor is it acceptance.
    deadline = time.monotonic() + 10
    while True:
        status, rows = api.http_result(base, "GET", "/agents/session-bindings?product=Chat", db.service)
        if status != 503:
            break
        require(time.monotonic() < deadline, "bindings stayed unavailable after restart")
        time.sleep(0.1)
    require(status == 200 and isinstance(rows, list), f"restart bindings HTTP {status}")
    actual = {(r["product"], r["role"], r["sessionId"]) for r in rows}
    require(len(actual) == len(rows), "duplicate binding after restart")
    if actual != expected:
        reason = (f"bindings HTTP 200 after /hc: former={len(actual & (previous - expected))}, "
                  f"missing={len(expected - actual)}, unexpected={len(actual - expected)}")
        if os.environ.get("GITHUB_ACTIONS") == "true":
            print(f"::error title=Agents restart::{reason}")
        raise Rejected(reason)


def exercise_restart(db):
    database = "agents_replay_" + uuid.uuid4().hex
    db.create_database(database)
    db.databases["shared"] = database
    require_fixture(db, database)
    prior = {"@TestA": "old-a", "@TestB": "old-b"}
    final = {"@TestA": "new-a", "@TestC": "first-c"}
    projected = {role: ("Bound", session) for role, session in final.items()}
    projected["@TestB"] = ("Unbound", None)
    expected = {("Chat", role, session) for role, session in final.items()}
    previous = {("Chat", role, session) for role, session in prior.items()}

    def submit(base, role, session, token):
        action = "register" if session else "deregister"
        body = {"product": "Chat", "role": role, "correlationToken": token}
        if session:
            body["sessionId"] = session
        status, reply = api.http_result(base, "POST", f"/agents/{action}", api.token("Chat", role), body)
        require(status == 200 and reply["success"] is True, f"restart {action} HTTP {status}")

    changes = [(role, final.get(role), str(uuid.uuid4())) for role in ("@TestA", "@TestB", "@TestC")]
    with writer(db, database, "rust") as base:
        for role, session in prior.items():
            submit(base, role, session, str(uuid.uuid4()))
        check_bindings(db, base, {"Chat": prior})
        before = wait_projection(db, {role: ("Bound", session) for role, session in prior.items()})
        db.psql("shared", 'CREATE TABLE public.fixture_before AS TABLE "ReadModel"."agents"')
        for change in changes:
            submit(base, *change)
        check_bindings(db, base, {"Chat": final})
        after = wait_projection(db, projected)
        saved = durable(db)
        (events, commands), _ = saved
        versions = {row["Role"]: (row["Id"], row["Version"]) for row in after}
        require(len(events) == len(commands) == 5 and all(
            token in commands and versions[role] == (commands[token]["Id"], commands[token]["Version"])
            for role, _, token in changes), "incomplete restart fixture")
        frames = replay(base, db.service, events[1]["Id"])
        require([(f["correlationId"], f["sessionId"]) for f in frames] ==
                [(token, session) for _, session, token in changes], "incorrect registry baseline")

    for interrupted in (False, True):
        if interrupted:
            restore_early_projection(db, database)
        require(projection(db) == (before if interrupted else after) and durable(db) == saved,
                "incorrect pre-restart fixture")
        with writer(db, database, "rust") as base:
            ready_bindings(db, base, expected, previous)
            require(wait_projection(db, projected) == after and durable(db) == saved,
                    "restart diverged from committed state")
            for change in changes:
                submit(base, *change)
            ready_bindings(db, base, expected, previous)
            require(replay(base, db.service, events[1]["Id"]) == frames, "restart changed registry replay")
        require(projection(db) == after and durable(db) == saved, "retry changed committed state")
        print("PASS restart with", "interrupted" if interrupted else "complete", "projection")


def exercise_projection_failure(db):
    # Unlike restoring a stale row, this tests the next delta after the first
    # projection never committed. The service alone writes all application data.
    database = 'agents_replay_' + uuid.uuid4().hex
    db.create_database(database)
    db.databases['shared'] = database
    require_fixture(db, database)
    commands = []

    def post(role, session, token):
        action = 'register' if session else 'deregister'
        body = dict(product='Chat', role=role, correlationToken=token)
        if session:
            body['sessionId'] = session
        status, reply = api.http_result(base, 'POST', '/agents/' + action, api.token('Chat', role), body)
        require(status == 200 and reply['success'] is True, f'projection fixture {action} HTTP {status}')

    def submit(role, session):
        commands.append((role, session, str(uuid.uuid4())))
        post(*commands[-1])

    def interrupted(changes):
        require_fixture(db, database)
        db.psql('shared', '''BEGIN; SET LOCAL lock_timeout = '2s';
            CREATE SEQUENCE public.fixture_attempt;
            CREATE FUNCTION public.fixture_reject() RETURNS trigger LANGUAGE plpgsql AS $$
            BEGIN PERFORM nextval('public.fixture_attempt'); RAISE EXCEPTION 'fixture failure'; END; $$;
            CREATE TRIGGER fixture_refusal BEFORE INSERT OR UPDATE ON "ReadModel"."agents"
                FOR EACH ROW EXECUTE FUNCTION public.fixture_reject(); COMMIT;''')
        before = projection(db)
        for attempt, change in enumerate(changes, 1):
            submit(*change)
            deadline = time.monotonic() + 10
            while int(db.psql('shared', '''SELECT CASE WHEN is_called THEN last_value ELSE 0 END
                         FROM public.fixture_attempt''')) < attempt:
                require(time.monotonic() < deadline, 'projection rejection not exercised')
                time.sleep(0.05)
        db.psql('shared', '''BEGIN; SET LOCAL lock_timeout = '2s';
            DROP TRIGGER fixture_refusal ON "ReadModel"."agents";
            DROP FUNCTION public.fixture_reject(); DROP SEQUENCE public.fixture_attempt; COMMIT;''')
        require(projection(db) == before, 'failed projection changed a row')
        require(api.http_result(base, 'GET', '/agents/session-bindings?product=Chat', db.service) == (503, None),
                'partial or former bindings served after a rejected projection')
        for command in commands[-len(changes):]:
            post(*command)
        require(api.http_result(base, 'GET', '/agents/session-bindings?product=Chat', db.service) == (503, None),
                'retry certified an incomplete projection')
        (events, stored), _ = durable(db)
        require(set(stored) == {token for _, _, token in commands} and
                [e['Payload']['CorrelationId'] for e in events] == [token for _, _, token in commands],
                'projection failure or retry lost or duplicated a durable event')
        return events

    with writer(db, database, 'rust') as base:
        submit('@Control', 'control')
        check_bindings(db, base, {'Chat': {'@Control': 'control'}})
        events = interrupted([('@First', 'original'), ('@Second', 'second')])
        cursor = events[0]['Id']
        submit('@First', 'replacement')
        submit('@Second', None)
        model = {'@Control': ('Bound', 'control'), '@First': ('Bound', 'replacement'), '@Second': ('Unbound', None)}
        wait_projection(db, model)
        check_bindings(db, base, {'Chat': {'@Control': 'control', '@First': 'replacement'}})
        # This time the lost projection is the final command; no later write can help.
        events = interrupted([('@Control', None)])
        saved = durable(db)
        frames = replay(base, db.service, cursor)
        require([f['eventId'] for f in frames] == [e['Id'] for e in events[1:]], 'live replay changed order')
        # Legacy lookups are eventually consistent, not a fallback for a closed snapshot.
        query = '?product=Chat&role=%40Control'
        status, row = api.http_result(base, 'GET', '/agents/current-session' + query, db.service)
        former = status == 200 and isinstance(row, dict) and row.get('sessionId') == 'control'
        require(former or status in (404, 503), 'unexpected legacy session response during projection outage')
    model['@Control'] = ('Unbound', None)
    with writer(db, database, 'rust') as base:
        ready_bindings(db, base, {('Chat', '@First', 'replacement')}, {('Chat', '@Control', 'control')})
        require(api.http_result(base, 'GET', '/agents/current-session' + query, db.service)[0] == 404,
                'former session after restart')
        wait_projection(db, model)
        require(replay(base, db.service, cursor) == frames, 'restart changed replay after failed projection')
    require(durable(db) == saved, 'restart changed durable rows after failed projection')
    summary = f'first writes recovered live, final release on restart, 503 during gaps, legacy former={int(former)}'
    if os.environ.get('GITHUB_ACTIONS') == 'true':
        print('::notice title=Agents projection::' + summary)
    print('PASS Agents projection: ' + summary)


@contextmanager
def hold_write(db, database, *, registry=False):
    # Both locks allow reads. Block either a notification insert or the asynchronous
    # replacement of an existing projection, without changing application data.
    require_fixture(db, database)
    lock = (b'LOCK TABLE "ReadModel"."registry_events" IN SHARE MODE;' if registry else
            b'SELECT 1 FROM "ReadModel"."agents" FOR UPDATE;')
    cmd = db.pg_command("psql", database, ("-XqAt", "-w", "-v", "ON_ERROR_STOP=1"))
    with subprocess.Popen(cmd, stdin=subprocess.PIPE, stdout=subprocess.DEVNULL,
                          stderr=subprocess.DEVNULL, env=db.pg_env) as client:
        try:
            client.stdin.write(b'''BEGIN;
                SET LOCAL lock_timeout = '3s'; SET LOCAL idle_in_transaction_session_timeout = '60s';
                ''' + lock + b'''
                SET LOCAL application_name = 'fixture_write_held';
            ''')
            client.stdin.flush()
            deadline = time.monotonic() + 8
            while db.psql("shared", """SELECT count(*) FROM pg_stat_activity WHERE datname=current_database()
                    AND application_name='fixture_write_held' AND state='idle in transaction'""") != "1":
                require(client.poll() is None and time.monotonic() < deadline, "fixture lock failed")
                time.sleep(0.05)
            yield
            require(client.poll() is None, "fixture lock expired")
        finally:
            # EOF closes the transaction even if a test assertion failed.
            client.stdin.close()
            try:
                require(client.wait(timeout=5) == 0, "fixture lock client failed")
            except subprocess.TimeoutExpired:
                client.kill()
                raise


def subject_form(event, command, frame, role):
    # These requests are signed by the target role itself. For rebind (no Root)
    # and release, v1 takes Role from the command subject. Never normalize it.
    subject = command['SubjectName']
    require(frame['eventId'] == event['Id'] and frame['correlationId'] == command['CorrelationToken'] and
            frame['role'] == event['Payload']['Role'] == subject, 'command, journal and SSE disagree on actor')
    return {role: 'short', role + '@Chat': 'qualified'}.get(subject, 'other')


def check_subjects(seed, forms, disconnected):
    require(len(forms) == 1, 'inconsistent authenticated subjects across fixtures')
    (rebind, release), = forms
    # Match the .NET v1 reference, independently of whatever the writer stored.
    summary = f'seed={seed} rebind={rebind} release={release} rust-disconnect={disconnected}'
    matched = rebind == release == disconnected == 'short'
    if os.environ.get('GITHUB_ACTIONS') == 'true':
        level = 'notice' if matched else 'error'
        print(f'::{level} title=Agents v1 subjects::{summary}')
    require(matched, 'expected short authenticated v1 subjects: ' + summary)


def exercise_mixed(db):
    # Create both v1 spellings through real API calls, never by editing a row.
    # A new writer must not change previously issued payloads or reinterpret a retry.
    database = 'agents_replay_' + uuid.uuid4().hex
    db.create_database(database)
    db.databases['shared'] = database
    role = '@FixtureA'
    actor = api.token('Chat', role)
    requests, journal, commands, frames = [], [], {}, []
    saved = session = agent_id = None

    def submit(request):
        path = '/agents/register' if 'sessionId' in request else '/agents/deregister'
        status, reply = api.http_result(base, 'POST', path, actor, request)
        require(status == 200 and reply['success'] is True, 'mixed history command failed')
        return reply['agentId']

    def confirm():
        expected = {('Chat', role, session)} if session else set()
        previous = {('Chat', role, r['sessionId']) for r in requests if 'sessionId' in r}
        ready_bindings(db, base, expected, previous)
        require((projection(db), durable(db)) == saved, 'mixed history changed on start or retry')
        # The command snapshot is keyed by token; a repeated key must not hide another row.
        require(db.psql('shared', 'SELECT count(*) FROM "Commands"."DomainEvents"') == str(len(requests)),
                'duplicate command in mixed history')

    # .NET writes short roles. e33ee754 writes qualified roles on the same stream.
    # End the candidate phase bound, so retrying any old release must not unbind it.
    for side, changes in [('dotnet', ('a', 'b', None)), ('legacy', ('c', 'd', None, 'e')),
                          ('rust', ('f', None, 'g')), ('dotnet', ()), ('legacy', ()), ('rust', ())]:
        with writer(db, database, side) as base:
            if saved is not None:
                confirm()
                for request in requests:
                    require(submit(request) == agent_id, 'mixed retry returned a different identity')
                    check_bindings(db, base, {'Chat': {role: session} if session else {}})
                confirm()
            for session in changes:
                token = str(uuid.uuid4())
                request = dict(product='Chat', role=role, correlationToken=token)
                if session:
                    request['sessionId'] = session
                identity = submit(request)
                if not requests:
                    agent_id = identity
                require(identity == agent_id, 'mixed command changed aggregate identity')
                requests.append(request)
                check_bindings(db, base, {'Chat': {role: session} if session else {}})
                rows = wait_projection(db, {role: ('Bound' if session else 'Unbound', session)})
                saved = rows, durable(db)
                (events, log), _ = saved[1]
                require(len(events) == len(requests) == len(log) and events[:-1] == journal and
                        token in log and {k: v for k, v in log.items() if k != token} == commands,
                        'mixed append changed previous rows or duplicated a command')
                journal, commands = events, log
                command, event = log[token], events[-1]
                subject = role + '@Chat' if side == 'legacy' else role
                version = command['Version']
                require(event['Sequence'] == len(events) and event['Payload']['EventId'] == event['Id'] and
                        event['Payload']['Product'] == 'Chat' and command['Id'] == rows[0]['Id'] == agent_id and
                        rows[0]['Version'] == version and
                        command['CommandName'] == ('RegisterSession' if session else 'DeregisterSession') and
                        command['SubjectName'] == event['Payload']['Role'] == subject and
                        event['Payload']['CorrelationId'] == token, f'{side}: wrong mixed command or v1 subject')
                frames.append(dict(eventId=event['Id'], product='Chat', role=subject, correlationId=token,
                                   version=version, occurredAt=version, sessionId=session,
                                   registeredAt=version if session else None,
                                   eventType='chat.agent-registered.v1' if session else 'chat.agent-deregistered.v1'))
            if changes:
                confirm()
            for index, frame in enumerate(frames):
                require(replay(base, db.service, frame['eventId']) == frames[index + 1:],
                        f'{side}: mixed replay mismatch after cursor {index + 1} of {len(frames)}')
        require((projection(db), durable(db)) == saved, 'mixed writer changed rows on shutdown')


def exercise_drain(db):
    database = 'agents_replay_' + uuid.uuid4().hex
    db.create_database(database)
    db.databases['shared'] = database
    role, session = '@TestA', 'old-a'
    actor = api.token('Chat', role)
    token = str(uuid.uuid4())
    release = dict(product='Chat', role=role, correlationToken=token)
    register = dict(release, sessionId=session, correlationToken=str(uuid.uuid4()))
    previous = {('Chat', role, session)}

    with writer(db, database, 'rust') as base:
        status, reply = api.http_result(base, 'POST', '/agents/register', actor, register)
        require(status == 200 and reply['success'] is True, 'drain registration failed')
        check_bindings(db, base, {'Chat': {role: session}})
        (events, commands), reserved = durable(db)
        require(len(events) == 1 and set(commands) == {register['correlationToken']} and reserved,
                'drain registration not durable')
        cursor = events[0]['Id']
        with hold_write(db, database, registry=True):
            client = http.client.HTTPConnection('127.0.0.1', urllib.parse.urlsplit(base).port, timeout=10)
            try:
                client.request('POST', '/agents/deregister', json.dumps(release).encode(),
                               {'Authorization': 'Bearer ' + actor, 'Content-Type': 'application/json'})
                deadline = time.monotonic() + 8
                while db.psql('shared', '''SELECT EXISTS (SELECT FROM pg_catalog.pg_locks
                        WHERE database=(SELECT oid FROM pg_catalog.pg_database WHERE datname=current_database())
                        AND relation='"ReadModel"."registry_events"'::regclass
                        AND mode='RowExclusiveLock' AND NOT granted)''') != 't':
                    require(time.monotonic() < deadline, 'release did not block on notification insert')
                    time.sleep(0.05)
                (pending, log), held = durable(db)
                require(pending == events and held == reserved and
                        {k: v for k, v in log.items() if k != token} == commands and
                        log.get(token, {}).get('CommandName') == 'DeregisterSession' and
                        log[token]['Id'] == reply['agentId'], 'missing durable release before disconnect')
            finally:
                client.close()  # No response consumed; the notification is still blocked.
            require(api.http_result(base, 'GET', '/health')[0] == 200, 'liveness failed during drain')
            require(api.http_result(base, 'GET', '/agents/session-bindings?product=Chat', db.service) == (503, None),
                    'bindings not closed during disconnected release')

        # No retry or restart may help the disconnected request finish.
        rows = wait_projection(db, {role: ('Unbound', None)})
        ready_bindings(db, base, set(), previous)
        saved = durable(db)
        (journal, final), reserved = saved
        require(final == log and not reserved and journal[:-1] == events and
                journal[-1]['Payload']['CorrelationId'] == token and rows[0]['Version'] == log[token]['Version'],
                'release did not drain before shutdown')
        frames = replay(base, db.service, cursor)
        version = log[token]['Version']
        require(frames == [dict(eventId=journal[-1]['Id'], eventType='chat.agent-deregistered.v1',
                                occurredAt=version, version=version, product='Chat', role=log[token]['SubjectName'],
                                sessionId=None, registeredAt=None, correlationId=token)], 'wrong drained event')
        form = subject_form(journal[-1], log[token], frames[0], role)

    # With the first writer stopped, even a leftover test connection must prevent start.
    with hold_write(db, database):
        try:
            with writer(db, database, 'rust'):
                raise Rejected('started on an occupied database')
        except Occupied:
            pass
    require((projection(db), durable(db)) == (rows, saved), 'shutdown changed drained data')
    with writer(db, database, 'rust') as base:
        ready_bindings(db, base, set(), previous)
        status, retry = api.http_result(base, 'POST', '/agents/deregister', actor, release)
        require(status == 200 and retry['success'] is True and retry['agentId'] == reply['agentId'],
                'release retry failed')
        check_bindings(db, base, {'Chat': {}})
        require(replay(base, db.service, cursor) == frames and not replay(base, db.service, journal[-1]['Id']),
                'restart or retry changed drained replay')
    require((projection(db), durable(db)) == (rows, saved) and
            db.psql('shared', 'SELECT count(*) FROM "Commands"."DomainEvents"') == '2', 'drained rows changed')
    return form


def exercise_registry_failure(db, fault):
    database = "agents_replay_" + uuid.uuid4().hex
    db.create_database(database)
    db.databases["shared"] = database
    require_fixture(db, database)
    role, session = "@TestA", "old-a"
    actor = api.token("Chat", role)
    token = str(uuid.uuid4())
    release = {"product": "Chat", "role": role, "correlationToken": token}
    register = dict(release, correlationToken=str(uuid.uuid4()), sessionId=session)

    def deregister():
        status, reply = api.http_result(base, "POST", "/agents/deregister", actor, release)
        require(status in (500, 503) or (status == 200 and reply["success"] is True),
                f"unexpected deregister HTTP {status}")
        return status

    def bindings():
        return api.http_result(base, "GET", "/agents/session-bindings?product=Chat", db.service)

    with writer(db, database, "rust") as base:
        status, reply = api.http_result(base, "POST", "/agents/register", actor, register)
        require(status == 200 and reply["success"] is True, "initial register failed")
        check_bindings(db, base, {"Chat": {role: session}})
        before = durable(db)
        (events, commands), _ = before
        require(len(events) == len(commands) == 1 and register["correlationToken"] in commands,
                "incomplete registration fixture")
        # A sequence proves that the operation was attempted even though it rolled back.
        # These are fixed test-only identifiers, not command-line or service inputs.
        require_fixture(db, database)
        operation, table = {"registry": ("INSERT", "registry_events"),
                            "reservation": ("DELETE", "agent_session_reservations")}[fault]
        db.psql("shared", f'''BEGIN; SET LOCAL lock_timeout = '2s';
            CREATE SEQUENCE public.fixture_attempt;
            CREATE FUNCTION public.fixture_reject() RETURNS trigger LANGUAGE plpgsql AS $$
            BEGIN PERFORM nextval('public.fixture_attempt'); RAISE EXCEPTION 'fixture failure'; END; $$;
            CREATE TRIGGER fixture_refusal BEFORE {operation} ON "ReadModel"."{table}"
                FOR EACH ROW EXECUTE FUNCTION public.fixture_reject();
            COMMIT;''')
        with hold_write(db, database) if fault == "reservation" else nullcontext():
            first = deregister()
            samples = [bindings()]
            require(db.psql("shared", "SELECT is_called FROM public.fixture_attempt") == "t",
                    f"{fault} fault was not exercised")
            saved = durable(db)
            (journal, log), reservations = saved
            db.psql("shared", f'''BEGIN; SET LOCAL lock_timeout = '2s';
                DROP TRIGGER fixture_refusal ON "ReadModel"."{table}";
                COMMIT;''')
            samples.append(bindings())
            retry = deregister()  # same command, same token; no new registration
            samples.append(bindings())
        if token not in log:
            # Atomic rollback is also safe, but must not acknowledge an uncommitted command.
            require(first != 200 and saved == before and retry == 200, "unexpected rollback or retry")
            require(samples[-1] in ((503, None), (200, [])), "former binding after successful retry")
            check_bindings(db, base, {"Chat": {}})
            journal, log = snapshot(db)
        else:
            if fault == "registry":
                require(journal == events, "failed append changed registry history")
            else:
                require(reservations == before[1], "failed release changed reservation")
            # Both the reservation and the projection can still name the same former
            # owner. They are NOT evidence of a valid snapshot once release is durable.
            if any(sample != (503, None) for sample in samples):
                statuses = "/".join(str(status) for status, _ in samples)
                former = sum(isinstance(rows, list) and any(row.get("sessionId") == session for row in rows)
                             for _, rows in samples)
                reason = (f"{fault}: deregister={first}, retry={retry}, commands={len(log)}, registry={len(journal)}, "
                          f"bindings={statuses}, former={former}; expected empty HTTP 503 throughout gap")
                if os.environ.get("GITHUB_ACTIONS") == "true":
                    print(f"::error title=Agents registry failure::{reason}")
                raise Rejected(reason)
            current, reserved = durable(db)
            require(current == saved[0] and (reserved == reservations or
                    (fault == "reservation" and not reserved)), "retry changed history or assigned a session")
        if fault == "reservation" or token not in saved[0][1]:
            require(journal[:-1] == events and journal[-1]["Payload"]["CorrelationId"] == token,
                    "missing or duplicate deregistration notification")
        require({k: v for k, v in log.items() if k != token} == commands and
                log.get(token, {}).get("CommandName") == "DeregisterSession" and
                log[token]["Id"] == reply["agentId"], "lost, replaced or duplicated deregistration")


# Only this new fixture is known to have dense sequence positions. C remains bound,
# D and E are released; F and G bind again. Three releases have no actor.
ROLES = ['@Fixture' + chr(65 + i) for i in range(26)]
WRITES = ([(role, 'initial-' + role[-1]) for role in ROLES] +
          [(role, None) for role in ROLES[3:7]] +
          [(ROLES[i], f'new-{n}') for n, i in enumerate((5, 6, 7, 8, 9, 10, 11, 7, 8, 9))])
MISSING_16 = (3, 4, *range(27, 41))
HISTORY_GAPS = {'initial': (3,), 'rebind': (31,), 'release': (27,), 'signed-release': (30,),
                'gap': MISSING_16, 'combined': MISSING_16, 'empty-gap': (3, 31, 27)}


def history_watermark(db):
    # nextval is not transactional. Comparing just the rows would miss attempted appends.
    return db.psql('shared', '''SELECT last_value, is_called, (SELECT count(*) FROM "Commands"."DomainEvents")
        FROM "ReadModel"."registry_events_Sequence_seq"''')


def exercise_history(db, case):
    # Each fault gets a new database. Never reconstruct events or fix a failed case.
    database = 'agents_replay_' + uuid.uuid4().hex
    db.create_database(database)
    db.databases['shared'] = database
    require_fixture(db, database)
    if db.args.check_startup16:
        require(db.psql('shared', 'SHOW server_version_num').startswith('16'), 'expected PostgreSQL 16')
    current, tokens, requests = {}, [], []
    with writer(db, database, db.args.check_history) as base:
        for role, session in WRITES:
            tokens.append(str(uuid.uuid4()))
            body = dict(product='Chat', role=role, correlationToken=tokens[-1])
            path = '/agents/register' if session else '/agents/deregister'
            actor = api.token('Chat', role) if session or role == ROLES[6] else None
            if session:
                body['sessionId'] = session
                current[role] = session
            else:
                del current[role]
            status, result = api.http_result(base, 'POST', path, actor, body)
            require(status == 200 and result['success'] is True, 'failed to seed history')
            requests.append((path, actor, body, result['agentId']))
            check_bindings(db, base, {'Chat': current})
        model = {role: ('Bound', session) for role, session in current.items()}
        model.update({role: ('Unbound', None) for role in ROLES[3:5]})
        rows = wait_projection(db, model)
        saved = durable(db)
        (events, commands), _ = saved
        require(len(current) == 24 and set(commands) == set(tokens) and
                [e['Sequence'] for e in events] == list(range(1, 41)) and
                [e['Payload']['CorrelationId'] for e in events] == tokens,
                'unexpected fixture history')
        cursor = events[0]['Id']
        frames = replay(base, db.service, cursor)
        require([e['correlationId'] for e in frames] == tokens[1:], 'incorrect seed replay')
        require(all(commands[tokens[i]]['SubjectName'] == events[i]['Payload']['Role'] == frames[i - 1]['role'] == ''
                    for i in (26, 27, 28)), 'anonymous release actor was substituted')
        forms = tuple(subject_form(events[i], commands[tokens[i]], frames[i - 1], WRITES[i][0])
                      for i in (32, 29))  # signed rebind H, signed release G

    require_fixture(db, database)
    require((projection(db), durable(db)) == (rows, saved), 'writer changed the baseline on exit')
    watermark = history_watermark(db)
    if case in ('missing', 'combined'):
        db.psql('shared', '''DELETE FROM "ReadModel"."agents" WHERE "Role" IN ('@FixtureC','@FixtureD','@FixtureE')''')
    if case in ('empty', 'empty-gap'):
        db.psql('shared', 'DELETE FROM "ReadModel"."agents"')
    if case in ('root', 'combined'):
        db.psql('shared', '''UPDATE "ReadModel"."agents" SET "Role"='@FixtureB:wrong' WHERE "Role"='@FixtureB' ''')
    gaps = HISTORY_GAPS.get(case, ())
    if gaps:
        positions = ','.join(map(str, gaps))
        db.psql('shared', f'DELETE FROM "ReadModel"."registry_events" WHERE "Sequence" IN ({positions})')
    before = projection(db), durable(db)
    require(len(before[0]) == {'missing': 23, 'combined': 23, 'empty': 0, 'empty-gap': 0}.get(case, 26) and
            any(row['Role'] == '@FixtureB:wrong' for row in before[0]) == (case in ('root', 'combined')) and
            before[1][0][0] == [e for e in events if e['Sequence'] not in gaps] and
            before[1][0][1] == commands and before[1][1] == saved[1] and history_watermark(db) == watermark,
            'fault injection did not match case')
    counts = {'registry_missing_initial': sum(i <= 26 for i in gaps),
              'registry_missing_deregister': sum(27 <= i <= 30 for i in gaps),
              'registry_missing_rebind': sum(i >= 31 for i in gaps),
              'projection_root_mismatch': int(case in ('root', 'combined'))}
    summary = ' '.join(f'{key}={n}' for key, n in sorted(counts.items()) if n)
    refusal = f'Agents startup: inconsistent history; {summary}; offline audit required'
    if db.args.check_startup16 == 'baseline':
        refusal = 'Agents startup: inconsistent history, registry, reservation or projection; offline audit required'
    for _ in range(2):
        if case in ('missing', 'empty'):
            with writer(db, database, 'rust') as base:
                ready_bindings(db, base, {('Chat', r, s) for r, s in current.items()}, set())
                require(replay(base, db.service, cursor) == frames, 'changed replay after projection recovery')
                with api.open_stream(base, db.service, str(uuid.uuid4())) as response:
                    require(response.status == 409, 'unknown cursor accepted after projection recovery')
                for path, actor, body, identity in requests:
                    status, reply = api.http_result(base, 'POST', path, actor, body)
                    require(status == 200 and reply['success'] and reply['agentId'] == identity, 'retry mismatch')
                check_bindings(db, base, {'Chat': current})
            require((projection(db), durable(db)) == (rows, saved), 'recovered data differ from seed')
        else:
            try:
                with writer(db, database, 'rust'):
                    raise Rejected('inconsistent fixture became ready')
            except RuntimeError as error:
                require(str(error) == 'rust exited early with code 1' and
                        (db.out / 'rust.log').read_bytes().strip() == f'Error: Failure("{refusal}")'.encode(),
                        f'unexpected startup error for {case}')
            require((projection(db), durable(db)) == before, 'failed start changed data')
        require(history_watermark(db) == watermark, 'startup changed sequence or command count')
    if case in ('missing', 'empty') and db.args.check_history == 'dotnet':
        with writer(db, database, 'dotnet') as base:
            check_bindings(db, base, {'Chat': current})
            require(replay(base, db.service, cursor) == frames, 'rollback lost the original SSE suffix')
        require((projection(db), durable(db), history_watermark(db)) == (rows, saved, watermark),
                'rollback changed projection, history or sequence')
    return forms


def main():
    parser = argparse.ArgumentParser(description=__doc__, allow_abbrev=False)
    parser.add_argument("--isolated-runner", action="store_true", required=True)
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--check-restart", action="store_true")
    mode.add_argument("--check-registry-failure", action="store_true")
    mode.add_argument("--check-history", choices=('rust', 'dotnet'), help='seed writer for disposable startup cases')
    mode.add_argument('--check-startup16', choices=('baseline', 'candidate'), help='PG16 .NET seed, separate binary expectations')
    mode.add_argument('--legacy-rust', type=lambda s: Path(s).resolve(strict=True),
                      help='previous Rust executable for the mixed-history check only')
    for key in ("dotnet", "rust", "pg-bin"):
        parser.add_argument("--" + key, type=lambda s: Path(s).resolve(strict=True), required=key != "dotnet")
    args = parser.parse_args()
    if args.check_startup16:
        args.check_history = 'dotnet'
    rust_only = args.check_restart or args.check_registry_failure or args.check_history == 'rust'
    require(not (rust_only and args.dotnet), "recovery checks require only the Rust build")
    require(rust_only or (args.dotnet and args.dotnet.is_file() and args.dotnet.name == "Agents.Api.dll"),
            "expected .NET reference build for cutover")
    require(args.rust.is_file() and args.pg_bin.is_dir(), "expected Rust build and PostgreSQL tools")
    if args.legacy_rust:
        require(args.legacy_rust.is_file() and not args.legacy_rust.samefile(args.rust),
                'expected separate old and candidate executables')
    args.pg_url = os.environ.get("DTF_TEST_POSTGRES", "")
    require(re.fullmatch(r"postgres(?:ql)?://[A-Za-z0-9_]+:[A-Za-z0-9_-]+@127\.0\.0\.1:[1-9][0-9]{0,4}"
                         r"/postgres(?:\?sslmode=disable)?", args.pg_url), "expected loopback CI PostgreSQL")
    args.pg_port = args.pg_user = None
    api.KEY = secrets.token_hex(32)
    api.CLIENT = urllib.request.build_opener(urllib.request.ProxyHandler({}), NoRedirect())
    with tempfile.TemporaryDirectory(prefix="agents-replay-") as temp:
        args.out = Path(temp)
        failures = []
        forms, disconnected = set(), None
        cases = ("registry", "reservation") if args.check_registry_failure else (None,)
        if args.check_history:
            cases = ('missing', 'empty', 'root', *HISTORY_GAPS, 'drain')
        elif args.check_restart:
            cases = (None, 'projection')
        for fault in cases:
            db = api.Differential(args)
            try:
                if args.legacy_rust:
                    exercise_mixed(db)
                elif fault == 'drain':
                    disconnected = exercise_drain(db)
                elif args.check_history:
                    forms.add(exercise_history(db, fault))
                elif fault == 'projection':
                    exercise_projection_failure(db)
                elif fault:
                    exercise_registry_failure(db, fault)
                elif args.check_restart:
                    exercise_restart(db)
                else:
                    exercise(db)
            except Rejected as error:
                if args.legacy_rust and os.environ.get('GITHUB_ACTIONS') == 'true':
                    print(f'::error title=Agents mixed history::rejected at line {error.__traceback__.tb_next.tb_lineno}')
                if args.check_history and os.environ.get('GITHUB_ACTIONS') == 'true':
                    print(f'::error title=Agents history::rejected case={fault} line={error.__traceback__.tb_next.tb_lineno}')
                failures.append(str(error))
            finally:
                db.cleanup()
        require(not failures, "\n".join(failures))
    if args.legacy_rust:
        summary = 'short and qualified subjects preserved, two rollback readers, candidate restart, no duplicate writes'
        if os.environ.get('GITHUB_ACTIONS') == 'true':
            print('::notice title=Agents mixed history::' + summary)
        print('PASS Agents mixed history: ' + summary)
    elif args.check_history:
        refusals = 2 * (1 + len(HISTORY_GAPS))  # invalid Root alone, plus the gap cases
        summary = (f'target={args.check_startup16 or "candidate"}, seed={args.check_history}, '
                   '4 recoveries with 39 identical frames after cursor #1, '
                   f'{refusals} refusals without partial changes')
        if os.environ.get('GITHUB_ACTIONS') == 'true':
            print('::notice title=Agents history::' + summary)
            print('::notice title=Agents drain::disconnect after commit: health=200, bindings=503, '
                  'drained before stop, occupied start refused, replay=1, retry duplicates=0')
        check_subjects(args.check_history, forms, disconnected)
        print('PASS Agents history: ' + summary)
    elif args.check_restart:
        print("PASS Rust Agents: restart, bindings, reservations, registry, idempotency and cleanup")
    elif args.check_registry_failure:
        print("PASS Rust Agents: failed notification and reservation release, live bindings, retry and cleanup")
    else:
        print("PASS Agents shared PostgreSQL: cutover, rollback, replay, product isolation and cleanup")


if __name__ == "__main__":
    try:
        main()
    except Exception as error:
        # Never echo application logs, DSNs, JWTs or payloads into the build log.
        sys.exit("FAIL: " + (str(error) if isinstance(error, Rejected) else type(error).__name__))
