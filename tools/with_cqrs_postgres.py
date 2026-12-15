#!/usr/bin/env python3
"""Run a test command against three fresh, loopback-only PostgreSQL clusters."""

import argparse
from contextlib import ExitStack
import os
from pathlib import Path
import socket
import subprocess
import sys
import time


HOST = "127.0.0.1"
USER = "postgres"
SLOT = "cqrs_read_standby"
STARTUP_SECONDS = 60


def port_number(text):
    try:
        value = int(text)
    except ValueError:
        value = 0
    if not 1 <= value <= 65535:
        raise argparse.ArgumentTypeError("expected a TCP port in 1..65535")
    return value


def parse_args(argv):
    parser = argparse.ArgumentParser(
        description=__doc__,
        usage=("%(prog)s --pg-bin DIR --work-dir NEW_DIR --command-port PORT "
               "--read-port PORT --query-port PORT -- COMMAND [ARG ...]"),
        epilog=("The child receives CHAT_POSTGRES_URL (command), CHAT_READ_POSTGRES_URL "
                "(read primary) and CHAT_QUERY_POSTGRES_URL (read standby). "
                "Local TCP connections use trust authentication. Data and logs are retained."),
    )
    parser.add_argument("--pg-bin", type=Path, required=True, help="PostgreSQL binaries directory")
    parser.add_argument("--work-dir", type=Path, required=True, help="new directory for PGDATA and logs")
    parser.add_argument("--command-port", type=port_number, required=True, help="command primary port")
    parser.add_argument("--read-port", type=port_number, required=True, help="read primary port")
    parser.add_argument("--query-port", type=port_number, required=True, help="read standby port")
    boundary = argv.index("--") if "--" in argv else len(argv)
    args = parser.parse_args(argv[:boundary])
    child = argv[boundary + 1:]
    if not child:
        parser.error("a child command is required after --")
    ports = (args.command_port, args.read_port, args.query_port)
    if len(set(ports)) != len(ports):
        parser.error("the three TCP ports must be different")
    return args, child, ports


def check_free_ports(ports):
    # Preflight only: PostgreSQL still does the authoritative bind at startup.
    with ExitStack() as stack:
        for port in ports:
            probe = stack.enter_context(socket.socket(socket.AF_INET, socket.SOCK_STREAM))
            if os.name == "nt":
                probe.setsockopt(socket.SOL_SOCKET, socket.SO_EXCLUSIVEADDRUSE, 1)
            try:
                probe.bind((HOST, port))
            except OSError as error:
                raise RuntimeError(f"cannot bind fixture port {HOST}:{port}: {error}") from error


def resolve_tools(pg_bin):
    root = pg_bin.resolve(strict=True)
    suffix = ".exe" if os.name == "nt" else ""
    tools = {}
    for name in ("initdb", "postgres", "pg_ctl", "createdb", "pg_basebackup", "psql"):
        path = root / (name + suffix)
        if not path.is_file() or not os.access(path, os.X_OK):
            raise RuntimeError(f"PostgreSQL executable missing or not executable: {path}")
        tools[name] = str(path)
    return tools


def connection_url(port, database):
    return f"postgresql://{USER}@{HOST}:{port}/{database}?sslmode=disable"


class Fixture:
    def __init__(self, tools, root):
        self.tools = tools
        self.root = root
        self.started = []
        # Do not let ambient libpq/PGDATA settings redirect fixture commands.
        self.pg_env = {key: value for key, value in os.environ.items()
                       if not key.upper().startswith("PG")}
        self.pg_env.update(PGCONNECT_TIMEOUT="5", PGSSLMODE="disable")

    def run(self, tool, *args, **kwargs):
        return subprocess.run([self.tools[tool], *map(str, args)],
                              env=self.pg_env, check=True, **kwargs)

    def configure(self, data, port, allow_replication=False):
        (data / "cqrs_fixture.conf").write_text(
            f"listen_addresses = '{HOST}'\n"
            f"port = {port}\n"
            "unix_socket_directories = ''\n"
            "ssl = off\n"
            "wal_level = replica\n"
            "max_wal_senders = 4\n"
            "max_replication_slots = 4\n"
            "synchronous_standby_names = ''\n"
            "hot_standby = on\n",
            encoding="ascii",
        )
        rules = f"host all {USER} {HOST}/32 trust\n"
        if allow_replication:
            rules += f"host replication {USER} {HOST}/32 trust\n"
        (data / "pg_hba.conf").write_text(rules, encoding="ascii")

    def init_primary(self, data, port, database, allow_replication=False):
        self.run("initdb", "-D", data, "-U", USER, "--auth=trust", "--encoding=UTF8",
                 "--locale=C", "--no-clean")
        with (data / "postgresql.conf").open("a", encoding="ascii") as config:
            config.write("\ninclude 'cqrs_fixture.conf'\n")
        self.configure(data, port, allow_replication)
        self.start(data, port)
        self.run("createdb", "--no-password", "--maintenance-db=postgres",
                 "-h", HOST, "-p", port, "-U", USER, database)

    def start(self, data, port):
        check_free_ports((port,))
        logfile = self.root / f"{data.name}.log"
        print(f"Starting {data.name} on {HOST}:{port}; log: {logfile}", flush=True)
        # Track the attempt as pg_ctl can time out while the postmaster is still alive.
        self.started.append(data)
        self.run("pg_ctl", "start", "-D", data, "-l", logfile, "-w", "-t", STARTUP_SECONDS)

    def sql(self, port, database, statement):
        result = self.run("psql", "-X", "-w", "-qAt", "-v", "ON_ERROR_STOP=1",
                          "-d", connection_url(port, database), "-c", statement,
                          stdout=subprocess.PIPE, text=True, timeout=10)
        return result.stdout.strip()

    def prepare(self, command_port, read_port, query_port):
        self.init_primary(self.root / "command", command_port, "command")
        self.init_primary(self.root / "read-primary", read_port, "read", allow_replication=True)

        standby = self.root / "read-standby"
        conninfo = (f"host={HOST} port={read_port} user={USER} sslmode=disable "
                    "connect_timeout=5 application_name=cqrs_read_standby")
        self.run("pg_basebackup", "-D", standby, "-d", conninfo, "-R", "-X", "stream",
                 "--checkpoint=fast", "--no-password", "--no-clean", "--create-slot", "--slot", SLOT)
        # The backup included read-primary's config; change the port and remove its replication HBA entry.
        self.configure(standby, query_port)
        self.start(standby, query_port)
        if self.sql(query_port, "read", "SELECT pg_is_in_recovery()") != "t":
            raise RuntimeError("read standby is not in recovery")

        deadline = time.monotonic() + STARTUP_SECONDS
        while time.monotonic() < deadline:
            streaming = self.sql(
                read_port, "read",
                "SELECT EXISTS (SELECT FROM pg_stat_replication "
                "WHERE application_name = 'cqrs_read_standby' "
                "AND state = 'streaming' AND sync_state = 'async')",
            )
            if streaming == "t":
                return
            time.sleep(0.1)
        raise RuntimeError("read standby did not start asynchronous streaming")

    def stop(self):
        ok = True
        for data in reversed(self.started):
            try:
                if (data / "postmaster.pid").exists():
                    self.run("pg_ctl", "stop", "-D", data, "-m", "fast", "-w", "-t", STARTUP_SECONDS)
            except (OSError, subprocess.SubprocessError, KeyboardInterrupt) as error:
                print(f"Could not stop {data}: {error}", file=sys.stderr)
                ok = False
        return ok


def main(argv):
    args, child, ports = parse_args(argv)
    fixture = None
    result = 1
    stopped = True
    try:
        tools = resolve_tools(args.pg_bin)
        check_free_ports(ports)
        # Reserve the leaf before resolving it; an existing directory or symlink is never reused.
        root = args.work_dir.absolute()
        root.mkdir(parents=True, exist_ok=False)
        fixture = Fixture(tools, root.resolve(strict=True))
        fixture.prepare(*ports)
        env = os.environ.copy()
        env.update(CHAT_CQRS_REPLICA_FIXTURE="true",
                   CHAT_POSTGRES_URL=connection_url(ports[0], "command"),
                   CHAT_READ_POSTGRES_URL=connection_url(ports[1], "read"),
                   CHAT_QUERY_POSTGRES_URL=connection_url(ports[2], "read"))
        result = subprocess.run(child, env=env).returncode
        if result < 0 and os.name != "nt":
            result = 128 - result
    except KeyboardInterrupt:
        result = 130
    except (OSError, RuntimeError, subprocess.SubprocessError) as error:
        print(f"PostgreSQL fixture: {error}", file=sys.stderr)
    finally:
        if fixture is not None:
            stopped = fixture.stop()
    return result or int(not stopped)


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
