#!/usr/bin/env python3
"""Launch and test the split Chat.Rust Cqrs hosts under with_cqrs_postgres.py."""

import argparse
from contextlib import ExitStack
import os
from pathlib import Path
import shutil
import socket
import subprocess
import sys

import smoke_cqrs as smoke


HOST = "127.0.0.1"
DSN_NAMES = ("CHAT_POSTGRES_URL", "CHAT_READ_POSTGRES_URL", "CHAT_QUERY_POSTGRES_URL")
READ_SCHEMA = """SELECT json_build_array(pg_is_in_recovery(),
    to_regclass('"ReadModel"."messages"') IS NOT NULL
    AND to_regclass('"ReadModel"."last_read"') IS NOT NULL
    AND to_regclass('"ReadModel"."integration_events"') IS NOT NULL)"""


def fixture_dsns(args):
    smoke.require(os.environ.get("CHAT_CQRS_REPLICA_FIXTURE") == "true",
                  "run under with_cqrs_postgres.py (CHAT_CQRS_REPLICA_FIXTURE=true required)")
    urls = {}
    for key, dest in zip(DSN_NAMES, ("command_dsn", "read_primary_dsn", "replica_admin_dsn")):
        value = os.environ.get(key)
        smoke.require(value, f"missing fixture environment variable {key}")
        try:
            setattr(args, dest, smoke.pg_uri(value))
        except argparse.ArgumentTypeError as error:
            raise smoke.SmokeFailure(f"{key}: {error}") from error
        urls[key] = value
    args.confirm_fixture = True  # The wrapper marker authorizes the smoke's WAL pause.
    return urls


def ephemeral_origins():
    # Hold both sockets until they have distinct assigned ports. Rust binds the
    # real listeners after release; a competing bind is reported in the host log.
    with ExitStack() as stack:
        origins = []
        for _ in range(2):
            sock = stack.enter_context(socket.socket(socket.AF_INET, socket.SOCK_STREAM))
            if os.name == "nt":
                sock.setsockopt(socket.SOL_SOCKET, socket.SO_EXCLUSIVEADDRUSE, 1)
            sock.bind((HOST, 0))
            origins.append(sock.getsockname())
    return origins


def role_environment(role, origin, urls):
    env = {key: value for key, value in os.environ.items()
           if key.upper() not in (*DSN_NAMES, "AUTHMODE")}
    env.update(DEPLOYMENT_PROFILE="Cqrs", CHAT_CQRS_ROLE=role,
               CHAT_LISTEN_ADDR=f"{origin[0]}:{origin[1]}", CHAT_ALLOW_ANONYMOUS="true",
               AuthMode="bypass",
               RUST_LOG="messages_api=info,dtf_eventbus_inmemory=error")
    allowed = DSN_NAMES[:2] if role == "command" else DSN_NAMES[2:]
    env.update((key, urls[key]) for key in allowed)
    return env


class Host:
    def __init__(self, binary, role, origin, urls, logfile):
        self.role, self.origin, self.logfile = role, origin, logfile
        with logfile.open("xb") as log:
            self.process = subprocess.Popen([binary], env=role_environment(role, origin, urls),
                                            stdin=subprocess.DEVNULL, stdout=log, stderr=subprocess.STDOUT)
        print(f"Started {role} on {origin[0]}:{origin[1]} (PID {self.process.pid}); log: {logfile}", flush=True)

    def require_running(self):
        status = self.process.poll()
        smoke.require(status is None, f"{self.role} exited ({status}); see {self.logfile}")

    def stop(self):
        # Popen.kill is SIGKILL on Unix and TerminateProcess on Windows. The
        # crash case must not trigger the Rust host's graceful projection drain.
        if self.process.poll() is None:
            self.process.kill()
        self.process.wait(timeout=10)

    def wait_http(self, path, args):
        last_error = None

        def ready(remaining):
            nonlocal last_error
            self.require_running()
            try:
                smoke.request_http(self.origin, self.role, "GET", path, 200, min(remaining, args.io_timeout))
                return True
            except smoke.SmokeFailure as error:
                last_error = error
                return False

        try:
            smoke.wait_for(f"{self.role} {path}", args.startup_timeout, ready)
        except smoke.SmokeFailure as error:
            raise smoke.SmokeFailure(f"{error}; last HTTP check: {last_error or 'none'}; see {self.logfile}") from error

    def saw_rejection(self, constraint, message_id):
        self.require_running()
        markers = (constraint.encode("ascii"), str(message_id).encode("ascii"))
        with self.logfile.open("rb") as log:
            return any(all(marker in line for marker in markers) for line in log)


def crash_recovery(args, old_host, query_host, start_command):
    command, primary, replica = smoke.fixture_databases(args)
    case = smoke.SendCase("crash recovery", args.io_timeout)
    expected_total = command.select(smoke.EVENT_COUNT) + 1
    constraint = f"cqrs_reject_messages_{case.token.hex}"
    table = smoke.MESSAGES
    try:
        # NOT VALID leaves existing rows alone but blocks all new projection
        # writes, even for the superuser used by the local PostgreSQL wrapper.
        primary.execute(f'ALTER TABLE {table} ADD CONSTRAINT "{constraint}" CHECK (false) NOT VALID')
        message_id = case.send(args.command_url)
        case.require_committed(command, primary, message_id, expected_total)
        smoke.wait_for(f"injected projection rejection in {old_host.logfile}", args.wait_timeout,
                       lambda _: old_host.saw_rejection(constraint, message_id))
        smoke.require(not case.projection(primary, message_id) and not case.projection(replica, message_id)
                      and not case.recent_has(args.query_url, message_id),
                      "rejected projection should be absent on Read primary, standby and Query")
        smoke.passed(f"send returned HTTP 200 and committed event + SSE entry; projection rejected; messageId={message_id}")
        old_host.require_running()
        old_host.stop()
        smoke.require(not case.projection(primary, message_id), "projection appeared before crash recovery")
    finally:
        # Never unblock a live old command process. DROP IF EXISTS also cleans
        # up when psql timed out after the server committed ADD CONSTRAINT.
        old_host.stop()
        primary.execute(f'ALTER TABLE {table} DROP CONSTRAINT IF EXISTS "{constraint}"')
    smoke.passed("Command hard-killed before removing the Read primary constraint")

    restarted = start_command("command-restarted.log")
    restarted.wait_http("/hc", args)
    query_host.require_running()
    # Do not retry the POST until recovery is visible all the way through Query.
    smoke.wait_for("startup replay from Event Store on Read primary", args.wait_timeout,
                   lambda left: case.projection(primary, message_id, left))
    smoke.wait_for("recovered projection on standby", args.wait_timeout,
                   lambda left: case.projection(replica, message_id, left))
    smoke.wait_for("recovered projection in Query", args.wait_timeout,
                   lambda left: case.recent_has(args.query_url, message_id, left))
    case.require_committed(command, primary, message_id, expected_total)
    smoke.passed("restarted Command recovered from Event Store and Query caught up before any POST retry")
    case.require_exact_retry(args.command_url, command, primary, message_id, expected_total)
    smoke.require(case.recent_has(args.query_url, message_id), "Query lost the recovered message after exact retry")
    smoke.passed("post-recovery exact retry returned the same messageId without duplicates")


def run(args):
    urls = fixture_dsns(args)
    args.binary, args.psql = (shutil.which(value) for value in (args.binary, args.psql))
    smoke.require(args.binary, "Rust executable not found or not executable (--binary)")
    smoke.require(args.psql, "psql not found or not executable (--psql)")
    args.out.mkdir(parents=True, exist_ok=False)
    args.out = args.out.resolve(strict=True)
    args.command_url, args.query_url = ephemeral_origins()
    _, _, replica = smoke.fixture_databases(args)

    with ExitStack() as processes:
        def start(role, origin, logfile):
            host = Host(args.binary, role, origin, urls, args.out / logfile)
            processes.callback(host.stop)
            return host

        def start_command(logfile):
            return start("command", args.command_url, logfile)

        command = start_command("command.log")
        command.wait_http("/hc", args)

        def read_schema_ready(remaining):
            command.require_running()
            standby, ready = replica.select(READ_SCHEMA, remaining)
            smoke.require(standby, "Query DSN must point to a PostgreSQL standby")
            return ready

        smoke.wait_for("ReadModel schema to reach the standby", args.startup_timeout, read_schema_ready)
        query = start("query", args.query_url, "query.log")
        query.wait_http("/hc", args)
        query.wait_http("/health", args)
        smoke.run(args)
        crash_recovery(args, command, query, start_command)


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__, allow_abbrev=False,
        epilog="The wrapper supplies the three loopback PostgreSQL DSNs and fixture marker. "
               "Example child command after --: python tools/run_cqrs_fixture.py "
               "--binary target/debug/messages-api --psql /path/to/psql --out new-host-logs")
    parser.add_argument("--binary", required=True, help="built Rust messages-api executable path or name")
    parser.add_argument("--psql", required=True, help="psql executable path or name")
    parser.add_argument("--out", type=Path, required=True, help="new directory for host logs (must not exist)")
    parser.add_argument("--startup-timeout", type=smoke.positive_seconds, default=60.0, metavar="SECONDS",
                        help="per host readiness or schema replay wait (default: 60)")
    parser.add_argument("--io-timeout", type=smoke.positive_seconds, default=5.0, metavar="SECONDS",
                        help="per HTTP or psql operation (default: 5)")
    parser.add_argument("--wait-timeout", type=smoke.positive_seconds, default=30.0, metavar="SECONDS",
                        help="per projection, catch-up or injected rejection wait (default: 30)")
    args = parser.parse_args(argv)
    try:
        run(args)
    except (OSError, subprocess.SubprocessError, smoke.SmokeFailure) as error:
        print(f"FAIL Cqrs fixture: {error}", file=sys.stderr, flush=True)
        return 1
    except KeyboardInterrupt:
        print("FAIL Cqrs fixture: interrupted", file=sys.stderr, flush=True)
        return 130
    smoke.passed("Cqrs fixture smoke and crash recovery")
    return 0


if __name__ == "__main__":
    sys.exit(main())
