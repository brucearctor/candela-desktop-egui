#!/usr/bin/env python3
"""A stand-in for the candela proxy's local trace endpoint.

Serves `GET /_local/api/traces?limit=N` with a realistic span mix so the UI can
be built and screenshotted without a running proxy or real LLM traffic. The
shape mirrors cmd/candela/traces_handler.go exactly: the same envelope, the same
snake_case keys, cache token fields included.

    ./scripts/fake-proxy.py --port 8181
"""

import argparse
import json
import random
from datetime import datetime, timedelta, timezone
from http.server import BaseHTTPRequestHandler, HTTPServer

MODELS = [
    ("claude-opus-4", "anthropic", 0.000_018_0, 900),
    ("claude-sonnet-4", "anthropic", 0.000_004_2, 620),
    ("gemini-2.5-pro", "google", 0.000_002_1, 1_180),
    ("gpt-5-codex", "openai", 0.000_003_5, 740),
    ("llama3.3:70b", "ollama", 0.0, 2_400),
]

NAMES = ["chat.completions", "messages.create", "generateContent", "responses.create"]


def span(index: int, now: datetime, rng: random.Random) -> dict:
    model, provider, cost_per_token, base_latency = rng.choice(MODELS)
    input_tokens = rng.randint(180, 4_200)
    output_tokens = rng.randint(40, 1_600)
    cached = rng.choice([0, 0, 0, input_tokens // 2, input_tokens // 3])
    status = "error" if rng.random() < 0.04 else "ok"

    return {
        "span_id": f"span-{index:04d}",
        "trace_id": f"trace-{index // 3:04d}",
        "model": model,
        "provider": provider,
        "input_tokens": input_tokens,
        "output_tokens": output_tokens,
        "total_tokens": input_tokens + output_tokens,
        "cost_usd": round((input_tokens + output_tokens) * cost_per_token, 8),
        "duration_ms": float(base_latency + rng.randint(-200, 900)),
        "status": status,
        "timestamp": (now - timedelta(minutes=rng.randint(1, 60 * 20))).strftime(
            "%Y-%m-%dT%H:%M:%SZ"
        ),
        "name": rng.choice(NAMES),
        "cache_read_tokens": cached,
        "cache_creation_tokens": rng.randint(0, 400) if cached else 0,
    }


class Handler(BaseHTTPRequestHandler):
    def do_GET(self) -> None:  # noqa: N802 - stdlib naming
        if not self.path.startswith("/_local/api/traces"):
            self.send_error(404)
            return

        rng = random.Random(7)
        now = datetime.now(timezone.utc)
        count = 143
        spans = sorted(
            (span(i, now, rng) for i in range(count)),
            key=lambda s: s["timestamp"],
            reverse=True,
        )

        body = json.dumps({"spans": spans, "count": len(spans)}).encode()
        self.send_response(200)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def log_message(self, *_args) -> None:
        pass


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--port", type=int, default=8181)
    args = parser.parse_args()

    server = HTTPServer(("127.0.0.1", args.port), Handler)
    print(f"fake candela proxy on http://127.0.0.1:{args.port}/_local/api/traces")
    server.serve_forever()


if __name__ == "__main__":
    main()
