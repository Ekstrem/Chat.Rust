#!/usr/bin/env python3
"""MRD-001: write one synthetic message and verify the same pod's HTTP histogram."""

import argparse
import http.client
import ipaddress
import json
import math
import os
import re
import sys
import uuid
from urllib.parse import urlsplit


METRIC = "http_server_request_duration_seconds"
LABELS = {"http_route": "messages/send", "http_request_method": "POST", "http_response_status_code": "200"}
SAMPLE = re.compile(r'^([a-zA-Z_:][a-zA-Z0-9_:]*)\{([^{}]*)\}\s+(\S+)$')
LABEL = re.compile(r'([a-zA-Z_][a-zA-Z0-9_]*)="([^"\\]*)"')
MAX_BODY = 2 * 1024 * 1024


class SmokeError(Exception):
    pass


def require(condition, message):
    if not condition:
        raise SmokeError(message)


def origin(value):
    try:
        url = urlsplit(value)
        if (url.scheme not in ("http", "https") or not url.hostname or url.username is not None
                or url.path not in ("", "/") or "?" in value or "#" in value
                or any(ord(char) <= 32 or ord(char) == 127 for char in value)
                or url.port == 0):
            raise ValueError()
        host = url.hostname
        # Never send a JWT over cleartext to a non-loopback origin.
        if url.scheme == "http":
            host = "127.0.0.1" if host == "localhost" else str(ipaddress.ip_address(host))
            if not ipaddress.ip_address(host).is_loopback:
                raise ValueError()
        return url.scheme, host, url.port
    except ValueError as error:
        raise argparse.ArgumentTypeError("use a single pod HTTPS origin or loopback HTTP port-forward") from error


def exchange(base, method, path, *, expected=200, token=None, data=None):
    scheme, host, port = base
    conn = (http.client.HTTPSConnection if scheme == "https" else http.client.HTTPConnection)(host, port, timeout=15)
    headers = {}
    if token:
        headers["Authorization"] = f"Bearer {token}"
    if data is not None:
        headers["Content-Type"] = "application/json"
    try:
        # Do not follow redirects, retry writes, or use ambient proxy settings.
        conn.request(method, path, body=data, headers=headers)
        with conn.getresponse() as response:
            require(response.status == expected, f"{method} {path}: expected HTTP {expected}, got {response.status}")
            body = response.read(MAX_BODY + 1)
            require(len(body) <= MAX_BODY, f"{method} {path}: response exceeds limit")
            return body.decode("utf-8")
    except (OSError, UnicodeError, http.client.HTTPException, ValueError) as error:
        raise SmokeError(f"{method} {path}: {type(error).__name__}") from error
    finally:
        conn.close()


def histogram(text):
    result = {}
    for line in text.splitlines():
        match = SAMPLE.fullmatch(line)
        if not match or match[1] not in {f"{METRIC}_{suffix}" for suffix in ("count", "sum", "bucket")}:
            continue
        # The target is a Rust pod's direct exposition, not the relabelled
        # Prometheus API. Labels for this series are literal HTTP templates.
        pairs = LABEL.findall(match[2])
        if len(pairs) != len(dict(pairs)) or ",".join(f'{key}="{value}"' for key, value in pairs) != match[2]:
            continue
        labels = dict(pairs)
        suffix = match[1][len(METRIC) + 1:]
        if suffix == "bucket":
            suffix = labels.pop("le", "")
            if suffix not in ("0.1", "0.5", "+Inf"):
                continue
        if not all(labels.get(key) == value for key, value in LABELS.items()):
            continue
        require(labels == LABELS and suffix not in result, "unexpected labels or duplicate Rust histogram series")
        try:
            sample = float(match[3])
        except ValueError as error:
            raise SmokeError("invalid histogram sample") from error
        require(math.isfinite(sample) and sample >= 0, "histogram sample must be finite and non-negative")
        result[suffix] = sample
    require(not result or set(result) == {"count", "sum", "0.1", "0.5", "+Inf"}, "incomplete Rust histogram")
    if result:
        require(result["count"].is_integer() and result["count"] == result["+Inf"], "invalid histogram count")
        require(0 <= result["0.1"] <= result["0.5"] <= result["count"], "invalid cumulative buckets")
    return result


def smoke(args, token):
    exchange(args.origin, "GET", "/messages/recent", expected=401)
    before = histogram(exchange(args.origin, "GET", "/metrics"))
    correlation = uuid.uuid4()
    print(f"Sending one synthetic message: correlationToken={correlation}", file=sys.stderr, flush=True)
    payload = dict(correlationToken=str(correlation), product=args.product, role=args.role,
                   to=args.recipient, text=f"MRD-001 synthetic metrics smoke {correlation}")
    reply_text = exchange(args.origin, "POST", "/messages/send", token=token,
                          data=json.dumps(payload).encode("utf-8"))
    try:
        reply = json.loads(reply_text)
        require(isinstance(reply, dict) and reply.get("success") is True, "HTTP 200 without success=true")
        message = uuid.UUID(reply.get("messageId", ""))
    except (TypeError, ValueError, AttributeError) as error:
        raise SmokeError("invalid send response; check synthetic write by correlationToken before a new run") from error
    require(message.int != 0, "send returned nil messageId")
    # With a successful send, any scrape failure does not roll back the message.
    print(f"Confirmed synthetic send: correlationToken={correlation}; messageId={message}", file=sys.stderr, flush=True)
    after = histogram(exchange(args.origin, "GET", "/metrics"))
    require(after and after["count"] > before.get("count", 0), "expected the Rust POST counter to increase on the same pod")
    require(all(after[key] >= value for key, value in before.items()), "histogram regressed; check for pod restarts")
    return {"result": "pass", "scope": "direct HTTP exposition only", "metric": METRIC,
            "labels": LABELS, "before": before, "after": after,
            "countDelta": int(after["count"] - before.get("count", 0)),
            "correlationToken": str(correlation), "messageId": str(message)}


def main():
    parser = argparse.ArgumentParser(description=__doc__, allow_abbrev=False)
    parser.add_argument("--origin", required=True, type=origin, help="single Rust pod (not ingress/LB)")
    parser.add_argument("--product", required=True, help="dedicated synthetic product")
    parser.add_argument("--role", required=True, help="role of the synthetic JWT subject")
    parser.add_argument("--recipient", required=True, help="synthetic recipient with an actual write grant")
    parser.add_argument("--confirm-fixture", required=True, action="store_true", help="consent to one synthetic write on this isolated target")
    args = parser.parse_args()
    try:
        token = os.environ.get("CHAT_METRICS_SMOKE_JWT", "")
        require(re.fullmatch(r"[A-Za-z0-9_.-]+", token), "set CHAT_METRICS_SMOKE_JWT to the synthetic agent JWT")
        print(json.dumps(smoke(args, token), indent=2))
    except SmokeError as error:
        print(f"FAIL: {error}", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
