# Team mode against the real backend

The plan carried one unproven claim for a long time: team mode had only been
exercised against a fake endpoint. On 2026-11-25 it was run against the Azra
deployment, through the real `candela` CLI proxy with IAP impersonation, and both
the dashboard and the trace table showed the backend's own data.

## Inputs

- Config: `/home/kesa/Work/azra/.config/candela/config.yaml` — `remote:
  https://candela.azratransfer.com`, an `audience`, and an `iap_service_account`,
  which is the dual-token shape.
- Credentials: `/home/kesa/Work/azra/.config/gcloud/application_default_credentials.json`.

Two different variables are needed, which is the one gotcha worth recording:

- `candela auth status` reads ADC from `CLOUDSDK_CONFIG` (or `~/.config/gcloud`).
- the proxy's auth strategy uses `google.FindDefaultCredentials`, which reads
  `GOOGLE_APPLICATION_CREDENTIALS` and does **not** honour `CLOUDSDK_CONFIG`.

Set both, or the proxy logs `failed to resolve auth strategy`.

## Running it

```
go build -o /tmp/candela ./cmd/candela

export CANDELA_CONFIG=/home/kesa/Work/azra/.config/candela/config.yaml
export CLOUDSDK_CONFIG=/home/kesa/Work/azra/.config/gcloud
export GOOGLE_APPLICATION_CREDENTIALS=$CLOUDSDK_CONFIG/application_default_credentials.json

/tmp/candela run
```

```
level=INFO msg="resolved auth strategy" strategy=iap-impersonation
level=INFO msg="candela proxy started" local=http://127.0.0.1:8181 remote=https://candela.azratransfer.com
level=INFO msg="lm handler: remote model cache refreshed" models=35
```

The two calls the app makes, answered by the proxy rather than by the app:

```
POST /candela.v1.DashboardService/GetDashboardData  -> 200
{"summary":{"totalTraces":"19","totalSpans":"529","totalLlmCalls":"529",
 "totalInputTokens":"12770106","totalOutputTokens":"68096","totalCostUsd":9.83,...},
 "models":[{"model":"gemini-3.8-flash","provider":"gemini-oai","callCount":"529",...}]}

POST /candela.v1.TraceService/SearchSpans            -> 200
{"spans":[{"spanId":"ecd2929d6ca0bd0e","name":"gemini-oai.chat.stream",
 "kind":"SPAN_KIND_LLM","status":"SPAN_STATUS_OK",...}]}
```

## The app

```
CANDELA_CONFIG=... GOOGLE_APPLICATION_CREDENTIALS=... PATH=/tmp:$PATH \
  ./target/debug/candela-desktop --page dashboard
```

The Dashboard shows the `Team` badge, the team budget (`$0.00 of $20.00`, 0 active
grants), total cost, LLM calls, input and output tokens, with the cache toggles from
the config. The numbers differ from the curl above because the page was on `7d`,
scope `Mine`; the curl used the service defaults. Both are the backend's answer.

Traces shows `50 of 50 spans` of `gemini-3.8-flash` with per-span cost and latency,
which is `TraceService.SearchSpans` through the same proxy.

## Launch starts the proxy by itself

The config does not set `auto_start_proxy`, so the parser's default (true) applies.
With the proxy stopped and the app launched, no click was needed:

```
proxy up after 2s
$ pgrep -af 'candela run'
830282 /tmp/candela run
tray: 🕯️ Candela Proxy ● Running :8181

POST /candela.v1.DashboardService/GetDashboardData -> 200, same 19 traces / 529 calls
```

The rule lives next to the detection that justifies it: only a `Stopped` and
installed proxy is started, so a proxy someone else is running is never doubled.

## The app manages the real proxy

With the CLI binary reachable as `candela` on `PATH`, the tray's Start All and Stop All
operate on the real proxy, not a fake one:

```
Start All -> /tmp/candela run spawned, :8181 listening, health 200,
             menu shows ● Running :8181
Stop All  -> port closed, menu shows ○ Stopped
```

That also confirms the child inherits the app's environment, so the credentials set
for the app reach the proxy it spawns.

## What this does not prove

- A fresh machine with no ADC still has to run `candela auth login --provider gcp`;
  the app does not mint tokens and, by design, does not own this step.
- The numbers above are a snapshot of a live dataset on 2026-11-25.
