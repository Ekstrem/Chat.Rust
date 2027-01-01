#!/usr/bin/env python3
"""Differential HTTP acceptance; optional sequential DB handoff on an isolated runner."""

import argparse
import json
import os
from pathlib import Path
import re
import secrets
import subprocess
import sys
import time
import urllib.error
import urllib.parse
import urllib.request
import uuid

KEY = secrets.token_hex(32)
EXPIRES = 9_000_000_000_000
LIMITS = {"maxPerHour": 7, "maxPerWindow": 3, "windowMs": 60000, "escalationRole": "@LM"}


class NoRedirect(urllib.request.HTTPRedirectHandler):
    def redirect_request(self, *args, **kwargs):
        return None


CLIENT = urllib.request.build_opener(urllib.request.ProxyHandler({}), NoRedirect())


def validate_handoff(args):
    # Both processes must address the same disposable local PostgreSQL. Do not
    # allow a URL query, secondary host or .NET/psql connection-string override.
    if not args.isolated_runner or not re.fullmatch(
        r"postgres(?:ql)?://[a-zA-Z0-9_]+:[a-zA-Z0-9._-]+@127\.0\.0\.1:[0-9]{1,5}/postgres",
        args.pg_url,
    ):
        raise ValueError("handoff needs --isolated-runner and an explicit loopback postgres fixture")
    url = urllib.parse.urlsplit(args.pg_url)
    ports = {args.pg_port, args.rust_port, args.dotnet_port}
    if (url.port != args.pg_port or url.username != args.pg_user or len(ports) != 3
            or min(ports) < 1024 or max(ports) > 65535 or not 0 < args.timeout <= 300):
        raise ValueError("inconsistent handoff fixture or ports")


def dsn_for(base_url, database):
    base, current = base_url.rsplit("/", 1)
    query = current.split("?", 1)[1] if "?" in current else ""
    return f"{base}/{database}?{query}"


def npgsql_dsn(base_url, database):
    from urllib.parse import unquote, urlsplit
    parsed = urlsplit(base_url)
    fields = [f"Host={parsed.hostname}", f"Port={parsed.port or 5432}", f"Database={database}",
              f"Username={unquote(parsed.username or '')}", "SSL Mode=Disable"]
    if parsed.password:
        fields.append(f"Password={unquote(parsed.password)}")
    return ";".join(fields)


def request(base, method, path, token=None, body=None):
    data = None if body is None else json.dumps(body).encode()
    headers = {"Content-Type": "application/json"} if data is not None else {}
    if token:
        headers["Authorization"] = f"Bearer {token}"
    req = urllib.request.Request(base + path, data=data, headers=headers, method=method)
    try:
        with CLIENT.open(req, timeout=15) as response:
            return response.status, response.read().decode("utf-8")
    except urllib.error.HTTPError as error:
        return error.code, error.read().decode("utf-8", errors="replace")


def json_body(text):
    if not text:
        return None
    try:
        return json.loads(text)
    except json.JSONDecodeError:
        return text


def normalize(value, *, success=False):
    if isinstance(value, dict):
        result = {}
        for key, item in value.items():
            if key in {"grantedAt", "createdAt", "updatedAt", "storeVersion", "traceId"}:
                continue
            if key == "reasons" and success:
                continue
            result[key] = normalize(item, success=success)
        return result
    if isinstance(value, list):
        return [normalize(item, success=success) for item in value]
    return value


class Differential:
    def __init__(self, args):
        self.args = args
        self.out = args.out
        self.processes = []
        self.created = []
        self.child_env = os.environ.copy()
        self.pg_env = None
        if args.check_handoff:
            validate_handoff(args)
            # Do not inherit caller connection overrides, listener settings or CI tokens.
            keep = {"PATH", "HOME", "LANG", "LC_ALL", "TMPDIR", "TEMP", "TMP", "DOTNET_ROOT",
                    "DOTNET_CLI_HOME", "SYSTEMROOT", "USERPROFILE", "APPDATA", "LOCALAPPDATA"}
            self.child_env = {k: v for k, v in os.environ.items() if k.upper() in keep}
            self.pg_env = dict(self.child_env, PGPASSWORD=urllib.parse.urlsplit(args.pg_url).password,
                               PGCLIENTENCODING="UTF8", PGCONNECT_TIMEOUT="5")
        self.cases = []
        self.owner = self.token("Chat", "@EX")
        self.lm = self.token("Chat", "@LM")
        self.actor = self.token("Chat", "@AR")
        self.reader = self.token("Chat", "@BE")

    def token(self, product, role, kind="agent"):
        # HS256 test token with the same claims as the .NET and Rust verifiers.
        import base64
        now = int(time.time())
        def encode(part):
            return base64.urlsafe_b64encode(json.dumps(part, separators=(",", ":")).encode()).rstrip(b"=").decode()
        signing = __import__("hmac").new(KEY.encode(), digestmod="sha256")
        header = encode({"alg": "HS256", "typ": "JWT"})
        payload = encode({"iss": "chat", "aud": "chat", "exp": now + 600,
                          "product": product, "role": role, "kind": kind})
        signing.update(f"{header}.{payload}".encode())
        signature = base64.urlsafe_b64encode(signing.digest()).rstrip(b"=").decode()
        return f"{header}.{payload}.{signature}"

    def start(self):
        self.out.mkdir(parents=True, exist_ok=True)
        suffix = uuid.uuid4().hex[:12]
        self.db_dotnet = f"ac_dotnet_{suffix}"
        self.db_rust = f"ac_rust_{suffix}"
        for database in (self.db_dotnet, self.db_rust):
            subprocess.run([
                str(self.args.pg_bin / "createdb"), "-h", "127.0.0.1", "-p", str(self.args.pg_port),
                "-U", self.args.pg_user, "-w", database,
            ], check=True, timeout=30, env=self.pg_env)
            self.created.append(database)
        self.dotnet = f"http://127.0.0.1:{self.args.dotnet_port}"
        self.rust = f"http://127.0.0.1:{self.args.rust_port}"
        self.start_reference("dotnet")
        self.start_rust(self.db_rust, "rust")
        for base in (self.dotnet, self.rust):
            self.wait_ready(base)

    def start_reference(self, name):
        dotnet_dsn = npgsql_dsn(self.args.pg_url, self.db_dotnet)
        env = self.child_env.copy()
        env.update({
            "ASPNETCORE_URLS": self.dotnet,
            "DOTNET_ENVIRONMENT": "Production",
            "AuthMode": "required",
            "Jwt__SigningKey": KEY,
            "ConnectionStrings__CommandDb": dotnet_dsn,
            "ConnectionStrings__ReadDb": dotnet_dsn,
        })
        dotnet_command = ["dotnet", self.args.dotnet] if self.args.dotnet.lower().endswith(".dll") else [self.args.dotnet]
        self.start_process(name, dotnet_command, env, self.out / f"{name}.log")

    def start_rust(self, database, name):
        rust_dsn = dsn_for(self.args.pg_url, database)
        env = self.child_env.copy()
        env.update({
            "AuthMode": "required",
            "CHAT_JWT_SIGNING_KEY": KEY,
            "CHAT_POSTGRES_URL": rust_dsn,
            "CHAT_READ_POSTGRES_URL": rust_dsn,
            "PORT": str(self.args.rust_port),
        })
        self.start_process(name, [self.args.rust], env, self.out / f"{name}.log")

    def start_process(self, name, command, env, log_path):
        log = log_path.open("w", encoding="utf-8")
        try:
            process = subprocess.Popen(command, env=env, stdout=log, stderr=subprocess.STDOUT,
                                       creationflags=subprocess.CREATE_NEW_PROCESS_GROUP if os.name == "nt" else 0)
        except Exception:
            log.close()
            raise
        self.processes.append((process, log))

    def wait_ready(self, base):
        deadline = time.monotonic() + self.args.timeout
        while time.monotonic() < deadline:
            for process, _ in self.processes:
                if process.poll() is not None:
                    raise RuntimeError(f"Process exited early: {process.returncode}")
            try:
                status, _ = request(base, "GET", "/hc")
                if status == 200:
                    return
            except Exception:
                pass
            time.sleep(0.1)
        raise TimeoutError(f"Service did not become ready: {base}")

    def stop(self):
        for process, log in self.processes:
            if process.poll() is None:
                process.terminate()
                try:
                    process.wait(timeout=5)
                except subprocess.TimeoutExpired:
                    process.kill()
                    process.wait(timeout=5)
            log.close()
        self.processes.clear()

    def cleanup_handoff(self):
        # Never drop a caller-supplied DB, or force-close another connection.
        for database in self.created.copy():
            try:
                subprocess.run([str(self.args.pg_bin / "dropdb"), "-h", "127.0.0.1", "-p", str(self.args.pg_port),
                                "-U", self.args.pg_user, "-w", database], env=self.pg_env, timeout=30, check=True)
                self.created.remove(database)
            except (OSError, subprocess.SubprocessError):
                continue
        if self.created:
            raise RuntimeError("could not remove all handoff fixtures")

    def query(self, database, sql):
        if database not in self.created:
            raise RuntimeError("not a generated fixture")
        if not self.args.check_handoff:
            return subprocess.check_output([str(self.args.pg_bin / "psql"), dsn_for(self.args.pg_url, database),
                                            "-Atc", sql], text=True).strip()
        return subprocess.check_output([
            str(self.args.pg_bin / "psql"), "-XqAt", "-w", "-h", "127.0.0.1", "-p", str(self.args.pg_port),
            "-U", self.args.pg_user, "-d", database, "-v", "ON_ERROR_STOP=1", "-c", sql,
        ], env=self.pg_env, encoding="utf-8", timeout=15).strip()

    def snapshot(self, database):
        if self.processes or database not in self.created:
            raise RuntimeError("handoff requires a stopped writer and a fresh fixture")
        sql = '''SELECT jsonb_build_array(
            (SELECT jsonb_agg(e ORDER BY "Id", "Version") FROM "Commands"."DomainEvents" e),
            (SELECT jsonb_agg(m ORDER BY "Id") FROM "ReadModel"."agent_access" m),
            (SELECT jsonb_agg(a ORDER BY "Id") FROM "ReadModel"."delegation_audit" a))'''
        return json.loads(self.query(database, sql))

    @staticmethod
    def check_reference(rows):
        # A future change of baseline must not silently stop testing PascalCase JSONB.
        probe, = [r for r in rows if r["Product"] == "Chat" and r["Role"] == "@Probe"]
        write, = probe["WriteTargets"]
        reads = probe["ReadTargets"]
        limits = {k[0].upper() + k[1:]: v for k, v in LIMITS.items()}
        if (write.get("Target") != "@Sink@Peer" or write.get("Throttle") != limits or write.get("RevokedAt")
                or len(reads) != 2 or {t.get("Target") for t in reads} != {"Peer", "Closed"}
                or any(bool(t.get("RevokedAt")) != (t["Target"] == "Closed") for t in reads)
                or any(t.get("ExpiresAt") != EXPIRES or "expiresAt" in t for t in [write, *reads])):
            raise AssertionError("reference is not the expected persisted grant and revocation fixture")

    def handoff_fixture(self, base):
        subject = {"subjectProduct": "Chat", "subjectRole": "@Probe"}
        for action, target, limits in (("write/grant", "@Sink@Peer", LIMITS), ("read/grant", "Peer", None),
                                       ("read/grant", "Closed", None), ("read/revoke", "Closed", None)):
            payload = dict(subject, correlationToken=str(uuid.uuid4()), target=target)
            if action.endswith("grant"):
                payload["expiresAt"] = EXPIRES
            if limits:
                payload["throttle"] = limits
            status, text = request(base, "POST", f"/access/{action}", self.lm, payload)
            if status != 200 or json_body(text).get("success") is not True:
                raise AssertionError(f"handoff fixture {action} HTTP {status}")
            # Do not let a stale grant/revoke pair look like a correct denial.
            deadline = time.monotonic() + 10
            while True:
                url = f"/access/can-{action.split('/')[0]}?product=Chat&role=%40Probe&target={urllib.parse.quote(target)}"
                status, text = request(base, "GET", url, self.token("Chat", "@Probe"))
                if status == 200 and json_body(text).get("allowed") is action.endswith("grant"):
                    break
                if time.monotonic() >= deadline:
                    raise TimeoutError(f"handoff projection did not converge: {action}")
                time.sleep(0.05)
        return self.read_handoff(base, "writer")

    def read_handoff(self, base, phase):
        token = self.token("Chat", "@Probe")
        service = self.token("Chat", "@Messages", "service")
        query = "?product=Chat&role=%40Probe"
        write = "/access/can-write" + query + "&target=%40Sink%40Peer"
        read = "/access/can-read" + query
        rights = "/access/rights" + query
        for auth, expected in ((None, 401), (self.reader, 403)):
            if request(base, "GET", rights, auth)[0] != expected:
                raise AssertionError(f"{phase}: wrong authorization status")
        views = {}
        for label, path, auth, allowed in (
            ("rights", rights, token, None), ("write", write, service, True),
            ("before-expiry", write + f"&now={EXPIRES - 1}", service, True),
            ("expired", write + f"&now={EXPIRES}", service, False),
            ("below-limits", write + "&currentWindowCount=2&currentHourCount=6", service, True),
            ("throttle", write + "&currentWindowCount=3", service, False),
            ("hour-limit", write + "&currentHourCount=7", service, False),
            ("read", read + "&target=Peer", service, True),
            ("revoked", read + "&target=Closed", service, False),
            ("wrong-direction", read + "&target=%40Sink%40Peer", service, False),
        ):
            status, raw = request(base, "GET", path, auth)
            view = json_body(raw)
            if status != 200:
                reason = f"{phase}: {label} HTTP {status} after successful /hc"
                if os.environ.get("GITHUB_ACTIONS") == "true":
                    print(f"::error title=AccessControl PostgreSQL handoff::{reason}", flush=True)
                raise AssertionError(reason)
            if not isinstance(view, dict) or (allowed is not None and view.get("allowed") is not allowed):
                raise AssertionError(f"{phase}: {label} incorrect verdict")
            views[label] = view
        w, = views["rights"]["writeTargets"]
        r, = views["rights"]["readTargets"]
        if (w["target"] != "@Sink@Peer" or r["target"] != "Peer" or w["throttle"] != LIMITS
                or w["expiresAt"] != EXPIRES or r["expiresAt"] != EXPIRES
                or not w.get("grantedAt") or not r.get("grantedAt")
                or any(views[k].get("escalationRole") != "@LM" for k in ("throttle", "hour-limit"))
                or views["revoked"].get("reason") != "право чтения отозвано"
                or views["expired"].get("reason") != "право истекло"):
            raise AssertionError(f"{phase}: wrong grants, denial reasons or limits")
        return views

    def handoff(self):
        # The original differential uses *two* databases. Stop both processes,
        # then compare each persisted fixture to its own writer's exact responses.
        reference = self.handoff_fixture(self.dotnet)
        native = self.handoff_fixture(self.rust)
        self.stop()
        if normalize(reference) != normalize(native):
            raise AssertionError("fresh writer responses differ before handoff")
        for phase, database, expected in (("rust-control", self.db_rust, native),
                                          ("dotnet-to-rust", self.db_dotnet, reference),
                                          ("rust-restart", self.db_dotnet, reference),
                                          ("reference-return", self.db_dotnet, reference)):
            before = self.snapshot(database)
            if phase == "dotnet-to-rust":
                self.check_reference(before[1])
            try:
                if phase == "reference-return":
                    self.start_reference(phase)
                    base = self.dotnet
                else:
                    self.start_rust(database, phase)
                    base = self.rust
                self.wait_ready(base)
                if self.read_handoff(base, phase) != expected:
                    raise AssertionError(f"{phase}: persisted response changed, including dates, denial reason or limits")
            finally:
                self.stop()
                if self.snapshot(database) != before:
                    raise AssertionError(f"{phase}: startup or reads changed grants, history or audit")
            self.cases.append({"name": phase, "match": True, "sameDatabase": True})
            print(f"PASS {phase}: persisted rights, verdicts and unchanged rows", flush=True)

    def check(self, name, method, path, token=None, body=None):
        left = request(self.dotnet, method, path, token, body)
        right = request(self.rust, method, path, token, body)
        normalized = [normalize(json_body(item[1]), success=json_body(item[1]).get("success") is True
                                if isinstance(json_body(item[1]), dict) else False)
                      for item in (left, right)]
        case = {"name": name, "method": method, "path": path,
                "dotnetStatus": left[0], "rustStatus": right[0],
                "match": left[0] == right[0] and normalized[0] == normalized[1]}
        if not case["match"] and not self.args.check_handoff:
            case["dotnet"] = left[1]
            case["rust"] = right[1]
        self.cases.append(case)
        if not case["match"]:
            raise AssertionError(case)

    def wait_denied(self, name, path, token, reason):
        deadline = time.monotonic() + 10
        while time.monotonic() < deadline:
            left = request(self.dotnet, "GET", path, token)
            right = request(self.rust, "GET", path, token)
            lval, rval = json_body(left[1]), json_body(right[1])
            if lval.get("allowed") is False and rval.get("allowed") is False:
                if lval.get("reason") == rval.get("reason") == reason:
                    self.cases.append({"name": name, "match": True})
                    return
            time.sleep(0.05)
        raise TimeoutError(f"Verdict did not become denied: {name}")

    def wait_delegations(self, name, path, token):
        deadline = time.monotonic() + 10
        while time.monotonic() < deadline:
            left = request(self.dotnet, "GET", path, token)
            right = request(self.rust, "GET", path, token)
            lval, rval = json_body(left[1]), json_body(right[1])
            if isinstance(lval, list) and isinstance(rval, list) and lval and rval:
                if normalize(lval) == normalize(rval):
                    self.cases.append({"name": name, "dotnetStatus": left[0], "rustStatus": right[0], "match": True})
                    return
            time.sleep(0.05)
        raise TimeoutError(f"Delegation projection did not become visible: {name}")

    def counts(self):
        result = {}
        for name, database in (("dotnet", self.db_dotnet), ("rust", self.db_rust)):
            sql = ('SELECT (SELECT COUNT(*) FROM "Commands"."DomainEvents"),'
                   '(SELECT COUNT(*) FROM "ReadModel"."agent_access"),'
                   '(SELECT COUNT(*) FROM "ReadModel"."delegation_audit")')
            result[name] = self.query(database, sql)
        if result["dotnet"] != result["rust"]:
            raise AssertionError({"databaseCounts": result})
        return result


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--dotnet", required=True, help="AccessControl.Api.dll")
    parser.add_argument("--rust", required=True, help="access-control-api executable")
    parser.add_argument("--pg-bin", required=True, type=Path)
    parser.add_argument("--pg-url", required=True, help="postgres://user@host:port/database (admin fixture)")
    parser.add_argument("--pg-port", type=int, default=56438)
    parser.add_argument("--pg-user", default="mrd_local")
    parser.add_argument("--dotnet-port", type=int, default=58102)
    parser.add_argument("--rust-port", type=int, default=58103)
    parser.add_argument("--timeout", type=int, default=60)
    parser.add_argument("--out", required=True, type=Path)
    parser.add_argument("--check-handoff", action="store_true", help="Reuse only generated fixtures, one writer at a time")
    parser.add_argument("--isolated-runner", action="store_true", help="No external access to the runner's HTTP ports")
    args = parser.parse_args()
    if args.check_handoff != args.isolated_runner:
        parser.error("--check-handoff and --isolated-runner must be used together")
    try:
        diff = Differential(args)
    except ValueError as error:
        parser.error(str(error))
    exit_code = 1
    try:
        diff.start()
        diff.check("health", "GET", "/hc")
        diff.check("anonymous-rights-401", "GET", "/access/rights?product=Chat&role=%40BE")
        diff.check("wrong-role-403", "GET", "/access/rights?product=Chat&role=%40BE", diff.token("Chat", "@TE"))
        diff.check("service-missing-404", "GET", "/access/rights?product=Chat&role=%40BE", diff.token("Other", "@svc", "service"))
        token = str(uuid.uuid4())
        grant = {"correlationToken": token, "subjectProduct": "Chat", "subjectRole": "@BE",
                 "target": "@TE@XDiary", "expiresAt": EXPIRES,
                 "throttle": {"maxPerHour": 10, "maxPerWindow": 2, "windowMs": 60000, "escalationRole": "@LM"}}
        diff.check("grant-write", "POST", "/access/write/grant", diff.lm, grant)
        diff.check("grant-write-correlation-retry", "POST", "/access/write/grant", diff.lm, grant)
        diff.check("grant-forbidden", "POST", "/access/write/grant", diff.reader,
                   {**grant, "correlationToken": str(uuid.uuid4())})
        diff.check("rights", "GET", "/access/rights?product=Chat&role=%40BE", diff.reader)
        diff.check("can-write-allow", "GET", "/access/can-write?product=Chat&role=%40BE&target=%40TE%40XDiary", diff.reader)
        diff.check("can-write-throttle", "GET", "/access/can-write?product=Chat&role=%40BE&target=%40TE%40XDiary&currentWindowCount=2&now=2000", diff.reader)
        diff.check("revoke-write", "POST", "/access/write/revoke", diff.lm,
                   {"correlationToken": str(uuid.uuid4()), "subjectProduct": "Chat", "subjectRole": "@BE", "target": "@TE@XDiary"})
        diff.wait_denied("revoke-write-async", "/access/can-write?product=Chat&role=%40BE&target=%40TE%40XDiary", diff.reader, "право записи отозвано")
        diff.check("grant-read", "POST", "/access/read/grant", diff.lm,
                   {"correlationToken": str(uuid.uuid4()), "subjectProduct": "Chat", "subjectRole": "@BE", "target": "XDiary", "expiresAt": EXPIRES})
        diff.check("can-read-allow", "GET", "/access/can-read?product=Chat&role=%40BE&target=XDiary", diff.reader)
        diff.check("revoke-read", "POST", "/access/read/revoke", diff.lm,
                   {"correlationToken": str(uuid.uuid4()), "subjectProduct": "Chat", "subjectRole": "@BE", "target": "XDiary"})
        diff.wait_denied("revoke-read-async", "/access/can-read?product=Chat&role=%40BE&target=XDiary", diff.reader, "право чтения отозвано")
        denied = {"correlationToken": str(uuid.uuid4()), "delegate": "@BE@Chat", "topicKind": 1,
                  "topicId": "A-1", "topicProduct": "XDiary", "expiresAt": EXPIRES}
        diff.check("delegate-ac2-denied", "POST", "/access/delegations", diff.actor, denied)
        delegated = {**denied, "correlationToken": str(uuid.uuid4()), "topicProduct": "Chat"}
        diff.check("delegate", "POST", "/access/delegations", diff.actor, delegated)
        diff.wait_delegations("delegations-async", "/access/delegations?product=Chat&role=%40BE", diff.reader)
        diff.check("can-write-delegation", "GET", "/access/can-write?product=Chat&role=%40BE&target=%40AR%40Chat&topicKind=1&topicId=A-1&topicProduct=Chat&now=2000", diff.reader)
        revoked = {"correlationToken": str(uuid.uuid4()), "delegate": "@BE@Chat", "topicKind": 1,
                   "topicId": "A-1", "topicProduct": "Chat"}
        diff.check("revoke-delegation", "POST", "/access/delegations/revoke", diff.actor, revoked)
        diff.check("revoke-delegation-missing", "POST", "/access/delegations/revoke", diff.actor,
                   {**revoked, "correlationToken": str(uuid.uuid4())})
        managers = {"correlationToken": str(uuid.uuid4()), "subjectProduct": "Chat", "subjectRole": "@BE", "managers": ["@AR"]}
        diff.check("managers-forbidden", "POST", "/access/managers", diff.lm, managers)
        diff.check("managers-owner", "POST", "/access/managers", diff.owner, managers)
        diff.check("grant-by-explicit-manager", "POST", "/access/write/grant", diff.actor,
                   {"correlationToken": str(uuid.uuid4()), "subjectProduct": "Chat", "subjectRole": "@BE", "target": "@TE@XDiary", "expiresAt": EXPIRES})
        diff.check("audit-route-absent", "GET", "/access/audit?product=Chat&role=%40BE", diff.reader)
        counts = diff.counts()
        if args.check_handoff:
            print(f"PASS two-database differential: {len(diff.cases)} cases; checking persisted handoff", flush=True)
            diff.handoff()
        receipt = {"result": "pass", "scope": "real .NET and Rust AccessControl HTTP on isolated PostgreSQL; no gRPC server exists in .NET baseline",
                   "cases": diff.cases, "databaseCounts": counts}
        exit_code = 0
    except Exception as error:
        message = str(error) if not args.check_handoff or isinstance(error, (AssertionError, TimeoutError, RuntimeError)) else type(error).__name__
        receipt = {"result": "fail", "error": message, "cases": diff.cases}
        print(message, file=sys.stderr)
    finally:
        try:
            diff.stop()
            if args.check_handoff:
                diff.cleanup_handoff()
        except (RuntimeError, OSError, subprocess.SubprocessError):
            exit_code = 1
            receipt.update(result="fail", cleanup="failed")
            print("Process or fixture cleanup failed", file=sys.stderr)
        args.out.mkdir(parents=True, exist_ok=True)
        (args.out / "access-control-differential.json").write_text(json.dumps(receipt, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")
    return exit_code


if __name__ == "__main__":
    sys.exit(main())
