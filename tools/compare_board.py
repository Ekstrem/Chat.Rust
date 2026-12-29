#!/usr/bin/env python3
"""Real two-process Board .NET/Rust differential on one Git fixture and isolated DBs."""
import argparse, base64, hashlib, hmac, json, os, pathlib, shutil, socket, subprocess, time, urllib.error, urllib.request, uuid
from datetime import datetime, timezone
from urllib.parse import urlparse

KEY = "board-fixture-only-signing-key-not-for-production-2026"

def b64(data):
    return base64.urlsafe_b64encode(data).rstrip(b"=").decode()

def token(product, role, kind="agent", key=KEY, seconds=600):
    now = int(time.time())
    header = b64(json.dumps({"alg":"HS256","typ":"JWT"}, separators=(",", ":")).encode())
    payload = b64(json.dumps({"iss":"chat","aud":"chat","exp":now+seconds,"product":product,"role":role,"kind":kind}, separators=(",", ":"), ensure_ascii=False).encode())
    signature = b64(hmac.new(key.encode(), f"{header}.{payload}".encode(), hashlib.sha256).digest())
    return f"{header}.{payload}.{signature}"

def http(port, path, bearer=None, method="GET"):
    request = urllib.request.Request(f"http://127.0.0.1:{port}{path}", method=method)
    if bearer is not None:
        request.add_header("Authorization", f"Bearer {bearer}")
    try:
        with urllib.request.urlopen(request, timeout=3) as response:
            return response.status, response.read().decode(), response.headers.get("Content-Type", "")
    except urllib.error.HTTPError as error:
        return error.code, error.read().decode(), error.headers.get("Content-Type", "")

def json_body(body):
    return json.loads(body) if body else None

def sanitize(value):
    if isinstance(value, dict):
        return {k: sanitize(v) for k, v in value.items() if k not in {"publishedAt", "lastCheckedAt", "traceId"}}
    if isinstance(value, list):
        return [sanitize(item) for item in value]
    return value

def run(command, **kwargs):
    return subprocess.run(command, check=True, capture_output=True, text=True, **kwargs).stdout.strip()

def port():
    with socket.socket() as sock:
        sock.bind(("127.0.0.1", 0))
        return sock.getsockname()[1]

def npgsql(url, database):
    parsed = urlparse(url)
    result = f"Host={parsed.hostname};Port={parsed.port or 5432};Database={database};Username={parsed.username};SSL Mode=Disable"
    if parsed.password:
        result += f";Password={parsed.password}"
    return result

def database_url(admin, name):
    return urlparse(admin)._replace(path=f"/{name}").geturl()

def psql(args, admin, command):
    return run([str(pathlib.Path(args.pg_bin) / ("psql.exe" if os.name == "nt" else "psql")), admin, "-v", "ON_ERROR_STOP=1", "-At", "-c", command])

def wait_ready(port):
    for _ in range(150):
        try:
            if http(port, "/hc")[0] == 200:
                return
        except Exception:
            pass
        time.sleep(0.2)
    raise RuntimeError(f"service on {port} did not become healthy")

def wait_snapshot(port, bearer, generation, sha=None, product="Chat"):
    for _ in range(150):
        status, body, _ = http(port, f"/api/boards/{product}/my-actions", bearer)
        if status == 200:
            data = json_body(body)
            if data["snapshot"]["generation"] == generation and (sha is None or data["snapshot"]["commitSha"] == sha):
                return data
        time.sleep(0.2)
    raise RuntimeError(f"snapshot generation {generation} not published on {port}")

def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--dotnet", required=True)
    parser.add_argument("--rust", required=True)
    parser.add_argument("--pg-bin", required=True)
    parser.add_argument("--pg-url", required=True)
    parser.add_argument("--out", required=True)
    args = parser.parse_args()
    out = pathlib.Path(args.out).resolve()
    if out.exists():
        raise SystemExit(f"output exists: {out}")
    out.mkdir(parents=True)
    repo = out / "git-repo"
    repo.mkdir()
    def git(*command):
        return run(["git", "-C", str(repo), *command])
    git("init", "-b", "main")
    (repo / "cards").mkdir()
    (repo / "diary").mkdir()
    (repo / "cards" / "BE-001.md").write_text("# BE-001 — Работа\n**Статус:** В работе\n**Исполнитель:** @BE\n", encoding="utf-8")
    (repo / "cards" / "BE-002.md").write_text("# BE-002 — Свободна\n**Статус:** ToDo\n", encoding="utf-8")
    (repo / "diary" / "BE-001.md").write_text("# BE-001 — Другой проект\n**Статус:** В работе\n**Исполнитель:** @FE\n", encoding="utf-8")
    git("add", "-A")
    git("-c", "user.name=Board Differential", "-c", "user.email=board@example.test", "commit", "-m", "initial")
    first_sha = git("rev-parse", "HEAD")
    suffix = uuid.uuid4().hex
    dotnet_db, rust_db = f"board_diff_dotnet_{suffix}", f"board_diff_rust_{suffix}"
    psql(args, args.pg_url, f'CREATE DATABASE "{dotnet_db}"')
    psql(args, args.pg_url, f'CREATE DATABASE "{rust_db}"')
    common = {
        "Jwt__SigningKey": KEY,
        "Board__EnablePoller": "true", "Board__PollSeconds": "1", "Board__MaxAgeSeconds": "30",
        "Board__Projects__Chat__RepositoryPath": str(repo), "Board__Projects__Chat__Branch": "main",
        "Board__Projects__Chat__RulesEpoch": "1", "Board__Projects__Chat__KnownRoles__0": "@BE",
        "Board__Projects__Chat__KnownRoles__1": "@AR", "Board__Projects__Chat__KnownRoles__2": "@LM",
        "Board__Projects__Chat__CoordinatorRole": "@LM",
        "Board__Projects__Chat__CardPaths__0": "cards/BE-001.md", "Board__Projects__Chat__CardPaths__1": "cards/BE-002.md",
        "Board__Projects__XDiary__RepositoryPath": str(repo), "Board__Projects__XDiary__Branch": "main",
        "Board__Projects__XDiary__RulesEpoch": "1", "Board__Projects__XDiary__KnownRoles__0": "@FE",
        "Board__Projects__XDiary__CoordinatorRole": "@LM", "Board__Projects__XDiary__CardPaths__0": "diary/BE-001.md",
        "Board__Projects__Broken__RepositoryPath": str(repo), "Board__Projects__Broken__Branch": "main",
        "Board__Projects__Broken__RulesEpoch": "1", "Board__Projects__Broken__KnownRoles__0": "@BE",
        "Board__Projects__Broken__CardPaths__0": "cards/missing.md",
    }
    dotnet_port, rust_port = port(), port()
    processes, logs = [], []
    cases = []
    try:
        dotnet_env = os.environ.copy() | common | {"ASPNETCORE_ENVIRONMENT": "Development", "ConnectionStrings__BoardDb": npgsql(args.pg_url, dotnet_db)}
        rust_env = os.environ.copy() | common | {"CHAT_BIND_ADDR": f"127.0.0.1:{rust_port}", "CHAT_BOARD_POSTGRES_URL": database_url(args.pg_url, rust_db), "CHAT_JWT_SIGNING_KEY": KEY}
        for name, command, env in [
            ("dotnet", ["dotnet", str(pathlib.Path(args.dotnet).resolve()), "--urls", f"http://127.0.0.1:{dotnet_port}"], dotnet_env),
            ("rust", [str(pathlib.Path(args.rust).resolve())], rust_env),
        ]:
            log = (out / f"{name}.log").open("w", encoding="utf-8")
            logs.append(log)
            processes.append(subprocess.Popen(command, env=env, stdout=log, stderr=subprocess.STDOUT))
        wait_ready(dotnet_port)
        wait_ready(rust_port)
        chat = token("Chat", "@BE")
        diary = token("XDiary", "@FE")
        broken = token("Broken", "@BE")
        wait_snapshot(dotnet_port, chat, 1, first_sha)
        wait_snapshot(rust_port, chat, 1, first_sha)
        for product, bearer in [("XDiary", diary)]:
            for side in [dotnet_port, rust_port]:
                for _ in range(100):
                    if http(side, "/api/boards/XDiary/my-actions", bearer)[0] == 200:
                        break
                    time.sleep(0.1)
        def compare(name, path, bearer=None, method="GET", expected=None):
            left = http(dotnet_port, path, bearer, method)
            right = http(rust_port, path, bearer, method)
            left_json, right_json = json_body(left[1]), json_body(right[1])
            match = left[0] == right[0] and sanitize(left_json) == sanitize(right_json)
            if expected is not None:
                match = match and left[0] == expected
            cases.append({"name": name, "path": path, "method": method, "dotnet": {"status": left[0], "body": sanitize(left_json)}, "rust": {"status": right[0], "body": sanitize(right_json)}, "match": match})
        compare("anonymous", "/api/boards/Chat/cards", expected=401)
        compare("unbuilt broken manifest", "/api/boards/Broken/cards", broken, expected=503)
        compare("chat my actions", "/api/boards/Chat/my-actions", chat, expected=200)
        compare("chat detail", "/api/boards/Chat/cards/BE-001", chat, expected=200)
        compare("diary my actions", "/api/boards/XDiary/my-actions", diary, expected=200)
        compare("cross product forbidden", "/api/boards/XDiary/cards/BE-001", chat, expected=403)
        compare("first page", "/api/boards/Chat/cards?limit=1", chat, expected=200)
        page1 = json_body(http(rust_port, "/api/boards/Chat/cards?limit=1", chat)[1])
        cursor = page1["nextCursor"]
        compare("second page", f"/api/boards/Chat/cards?limit=1&cursor={cursor}", chat, expected=200)
        compare("cursor filter mismatch", f"/api/boards/Chat/my-actions?cursor={cursor}", chat, expected=400)
        compare("cursor tamper", f"/api/boards/Chat/cards?cursor={cursor}x", chat, expected=400)
        compare("cursor cross product", f"/api/boards/XDiary/cards?cursor={cursor}", diary, expected=400)
        compare("limit zero", "/api/boards/Chat/cards?limit=0", chat, expected=400)
        compare("limit high", "/api/boards/Chat/cards?limit=101", chat, expected=400)
        compare("bad status", "/api/boards/Chat/cards?status=bad", chat, expected=400)
        compare("unknown card", "/api/boards/Chat/cards/missing", chat, expected=404)
        compare("invalid jwt", "/api/boards/Chat/cards", token("Chat", "@BE", key="wrong-fixture-key-with-at-least-32-bytes"), expected=401)
        compare("expired jwt", "/api/boards/Chat/cards", token("Chat", "@BE", seconds=-120), expected=401)
        compare("no write route", "/api/boards/Chat/cards/BE-001/close", chat, method="POST")
        compare("no metrics route", "/metrics")
        (repo / "cards" / "BE-001.md").write_text("# BE-001 — Новая работа\n**Статус:** В работе\n**Исполнитель:** @BE\n", encoding="utf-8")
        git("add", "-A")
        git("-c", "user.name=Board Differential", "-c", "user.email=board@example.test", "commit", "-m", "second")
        second_sha = git("rev-parse", "HEAD")
        wait_snapshot(dotnet_port, chat, 2, second_sha)
        wait_snapshot(rust_port, chat, 2, second_sha)
        wait_snapshot(dotnet_port, diary, 2, second_sha, product="XDiary")
        wait_snapshot(rust_port, diary, 2, second_sha, product="XDiary")
        compare("old cursor generation conflict", f"/api/boards/Chat/cards?cursor={cursor}", chat, expected=409)
        compare("recovered second snapshot", "/api/boards/Chat/cards", chat, expected=200)
        compare("diary second snapshot", "/api/boards/XDiary/my-actions", diary, expected=200)
        counts = {}
        for name, database in [("dotnet", dotnet_db), ("rust", rust_db)]:
            counts[name] = psql(args, database_url(args.pg_url, database), 'SELECT (SELECT COUNT(*) FROM board.board_generation)||\'|\'||(SELECT COUNT(*) FROM board.board_card)||\'|\'||(SELECT COUNT(*) FROM board.board_sync)')
        if counts["dotnet"] != counts["rust"]:
            cases.append({"name": "database counts", "dotnet": counts["dotnet"], "rust": counts["rust"], "match": False})
        failed = [case for case in cases if not case["match"]]
        receipt = {"result": "pass" if not failed else "fail", "source": "real Board.Api and board-api processes; same Git fixture; separate isolated PostgreSQL DBs", "firstSha": first_sha, "secondSha": second_sha, "dynamicFieldsExcluded": ["snapshot.publishedAt", "snapshot.lastCheckedAt", "traceId"], "databaseCounts": counts, "cases": cases}
        (out / "board-differential.json").write_text(json.dumps(receipt, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")
        if failed:
            print(json.dumps(failed, ensure_ascii=False, indent=2))
            raise SystemExit(f"FAIL Board differential: {len(failed)}/{len(cases)}")
        print(f"PASS Board differential: {len(cases)}/{len(cases)}; counts={counts['dotnet']}; receipt={out / 'board-differential.json'}")
    finally:
        for process in processes:
            if process.poll() is None:
                process.kill()
        for process in processes:
            process.wait()
        for log in logs:
            log.close()
        for database in [dotnet_db, rust_db]:
            psql(args, args.pg_url, f'DROP DATABASE IF EXISTS "{database}" WITH (FORCE)')

if __name__ == "__main__":
    main()
