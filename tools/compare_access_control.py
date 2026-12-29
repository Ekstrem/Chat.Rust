#!/usr/bin/env python3
"""Differential HTTP acceptance for real .NET and Rust AccessControl processes."""

import argparse
import json
import os
from pathlib import Path
import subprocess
import sys
import time
import urllib.error
import urllib.request
import uuid

KEY = "access-control-differential-fixture-key-32-bytes"
EXPIRES = 9_000_000_000_000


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
        with urllib.request.urlopen(req, timeout=15) as response:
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
                "-U", self.args.pg_user, database,
            ], check=True)
        dotnet_dsn = npgsql_dsn(self.args.pg_url, self.db_dotnet)
        rust_dsn = dsn_for(self.args.pg_url, self.db_rust)
        dotnet_port, rust_port = self.args.dotnet_port, self.args.rust_port
        env = os.environ.copy()
        env.update({
            "ASPNETCORE_URLS": f"http://127.0.0.1:{dotnet_port}",
            "DOTNET_ENVIRONMENT": "Production",
            "AuthMode": "required",
            "Jwt__SigningKey": KEY,
            "ConnectionStrings__CommandDb": dotnet_dsn,
            "ConnectionStrings__ReadDb": dotnet_dsn,
        })
        dotnet_command = ["dotnet", self.args.dotnet] if self.args.dotnet.lower().endswith(".dll") else [self.args.dotnet]
        self.start_process("dotnet", dotnet_command, env, self.out / "dotnet.log")
        env = os.environ.copy()
        env.update({
            "AuthMode": "required",
            "CHAT_JWT_SIGNING_KEY": KEY,
            "CHAT_POSTGRES_URL": rust_dsn,
            "CHAT_READ_POSTGRES_URL": rust_dsn,
            "PORT": str(rust_port),
        })
        self.start_process("rust", [self.args.rust], env, self.out / "rust.log")
        self.dotnet = f"http://127.0.0.1:{dotnet_port}"
        self.rust = f"http://127.0.0.1:{rust_port}"
        for base in (self.dotnet, self.rust):
            self.wait_ready(base)

    def start_process(self, name, command, env, log_path):
        log = log_path.open("w", encoding="utf-8")
        process = subprocess.Popen(command, env=env, stdout=log, stderr=subprocess.STDOUT,
                                   creationflags=subprocess.CREATE_NEW_PROCESS_GROUP if os.name == "nt" else 0)
        self.processes.append((process, log))

    def wait_ready(self, base):
        deadline = time.monotonic() + self.args.timeout
        while time.monotonic() < deadline:
            try:
                status, _ = request(base, "GET", "/hc")
                if status == 200:
                    return
            except Exception:
                pass
            for process, _ in self.processes:
                if process.poll() is not None:
                    raise RuntimeError(f"Process exited early: {process.returncode}")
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
            log.close()

    def check(self, name, method, path, token=None, body=None):
        left = request(self.dotnet, method, path, token, body)
        right = request(self.rust, method, path, token, body)
        normalized = [normalize(json_body(item[1]), success=json_body(item[1]).get("success") is True
                                if isinstance(json_body(item[1]), dict) else False)
                      for item in (left, right)]
        case = {"name": name, "method": method, "path": path,
                "dotnetStatus": left[0], "rustStatus": right[0],
                "match": left[0] == right[0] and normalized[0] == normalized[1]}
        if not case["match"]:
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
            dsn = dsn_for(self.args.pg_url, database)
            sql = ('SELECT (SELECT COUNT(*) FROM "Commands"."DomainEvents"),'
                   '(SELECT COUNT(*) FROM "ReadModel"."agent_access"),'
                   '(SELECT COUNT(*) FROM "ReadModel"."delegation_audit")')
            output = subprocess.check_output([
                str(self.args.pg_bin / "psql"), dsn, "-Atc", sql,
            ], text=True).strip()
            result[name] = output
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
    args = parser.parse_args()
    diff = Differential(args)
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
        receipt = {"result": "pass", "scope": "real .NET and Rust AccessControl HTTP on isolated PostgreSQL; no gRPC server exists in .NET baseline",
                   "cases": diff.cases, "databaseCounts": counts}
        exit_code = 0
    except Exception as error:
        receipt = {"result": "fail", "error": str(error), "cases": diff.cases}
        print(error, file=sys.stderr)
    finally:
        diff.stop()
        args.out.mkdir(parents=True, exist_ok=True)
        (args.out / "access-control-differential.json").write_text(json.dumps(receipt, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")
    return exit_code


if __name__ == "__main__":
    sys.exit(main())
