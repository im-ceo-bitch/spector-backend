#!/usr/bin/env python3
"""Measure actual local HTTP round-trips; no retries, real rides or writes."""
import argparse
import concurrent.futures
import http.client
import ipaddress
import json
import math
import os
import platform
import sys
import time
from collections import Counter
from urllib.parse import urlsplit

PROFILES = {
    "operator-info": ("GET", "/v1/info", None),
    "operator-events": ("GET", "/v1/events?limit=1", None),
    "passenger-route": ("POST", "/v1/mobile/route", {
        "pickup": {"lon": 46.6705, "lat": 24.7},
        "dropoff": {"lon": 46.6718, "lat": 24.7},
    }),
}
MAX_RESPONSE = 16 * 1024 * 1024


def origin(value):
    try:
        url = urlsplit(value)
        if (url.scheme != "http" or url.username or url.password or
                url.path not in ("", "/") or url.query or url.fragment or
                not ipaddress.ip_address(url.hostname).is_loopback or not url.port):
            raise ValueError()
        return url.hostname, url.port
    except (ValueError, TypeError):
        raise argparse.ArgumentTypeError("use a literal loopback HTTP origin with explicit port")


def quantiles(samples):
    ordered = sorted(samples)
    if not ordered:
        return None
    return {
        key: round(ordered[max(0, math.ceil(q * len(ordered)) - 1)], 3)
        for key, q in (("p50", .50), ("p95", .95), ("p99", .99), ("max", 1))
    }


def worker(host, port, profile, token, count, timeout):
    method, path, payload = PROFILES[profile]
    body = json.dumps(payload).encode() if payload is not None else None
    headers = {"Authorization": "Bearer " + token, "Accept": "application/json"}
    if body is not None:
        headers["Content-Type"] = "application/json"
    conn = http.client.HTTPConnection(host, port, timeout=timeout)
    result, good, all_ms = Counter(), [], []
    try:
        for _ in range(count):
            start = time.perf_counter()
            try:
                conn.request(method, path, body=body, headers=headers)
                response = conn.getresponse()
                data = response.read(MAX_RESPONSE + 1)
                if len(data) > MAX_RESPONSE:
                    key = "response_too_large"
                    conn.close()
                else:
                    key = str(response.status)
            except (OSError, http.client.HTTPException):
                key = "transport_error"
                conn.close()
            elapsed = (time.perf_counter() - start) * 1000
            result[key] += 1
            all_ms.append(elapsed)
            if key == "200":
                good.append(elapsed)
    finally:
        conn.close()
    return result, good, all_ms


def run(args, token):
    host, port = args.origin
    count = Counter()
    good, all_ms = [], []
    start = time.perf_counter()
    workers = min(args.concurrency, args.requests)
    with concurrent.futures.ThreadPoolExecutor(max_workers=workers) as pool:
        tasks = [
            pool.submit(worker, host, port, args.profile, token,
                        args.requests // workers + (i < args.requests % workers), args.timeout)
            for i in range(workers)
        ]
        for task in tasks:
            outcomes, successful, attempted = task.result()
            count.update(outcomes)
            good.extend(successful)
            all_ms.extend(attempted)
    duration = time.perf_counter() - start
    return {
        "schema_version": 1,
        "measurement": "actual_local_http_round_trips",
        "profile": args.profile,
        "platform": platform.system() + " " + platform.machine(),
        "concurrency": workers,
        "attempted": args.requests,
        "statuses": dict(sorted(count.items())),
        "elapsed_seconds": round(duration, 6),
        "attempts_per_second": round(args.requests / max(duration, 1e-9), 2),
        "successful_per_second": round(count["200"] / max(duration, 1e-9), 2),
        "successful_latency_ms": quantiles(good),
        "all_attempt_latency_ms": quantiles(all_ms),
        "automatic_retries": 0,
    }


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--origin", type=origin, default=origin("http://127.0.0.1:8080"))
    parser.add_argument("--profile", choices=PROFILES, default="operator-events")
    parser.add_argument("--requests", type=int, default=1000)
    parser.add_argument("--concurrency", type=int, default=8)
    parser.add_argument("--timeout", type=float, default=15)
    parser.add_argument("--max-unavailable-fraction", type=float, default=0.0)
    parser.add_argument("--max-p95-ms", type=float)
    args = parser.parse_args()
    if not (1 <= args.requests <= 100000 and 1 <= args.concurrency <= 128 and
            0.1 <= args.timeout <= 125 and 0 <= args.max_unavailable_fraction <= 1 and
            (args.max_p95_ms is None or 0 < args.max_p95_ms < math.inf)):
        parser.error("invalid load or threshold")
    token = os.environ.get("SPECTOR_BENCH_TOKEN", "")
    if not token or len(token) > 4096 or any(ord(c) < 33 or ord(c) > 126 for c in token):
        parser.error("set SPECTOR_BENCH_TOKEN to a local sandbox credential")
    report = run(args, token)
    count = report["statuses"]
    success = count.get("200", 0)
    unavailable = count.get("503", 0)
    passed = (
        success > 0 and success + unavailable == args.requests and
        unavailable / args.requests <= args.max_unavailable_fraction and
        (args.max_p95_ms is None or report["successful_latency_ms"]["p95"] <= args.max_p95_ms)
    )
    report["thresholds_passed"] = passed
    print(json.dumps(report, indent=2))
    return 0 if passed else 1


if __name__ == "__main__":
    sys.exit(main())
