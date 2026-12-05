# Degradation parity — live run

Generated: 1796368541

- reference: `/home/ubuntu/.npm/_npx/6301df25ace19226/node_modules/wigolo/dist/index.js`
- port: `/home/ubuntu/workspace/agent-webtools/webferret/target/debug/ferret`
- fixtures: 19
- agreed: 7
- disagreed: 12

## Asserted

| id | status | reason | engines | ref stable | port stable | verdict |
|---|---|---|---|---|---|---|
| g01 | `partial` / `partial` | `some_engines_failed` / `some_engines_failed` | 3 / 3 | 3/3 | 3/3 | ok |
| g02 | `partial` / `partial` | `some_engines_failed` / `some_engines_failed` | 3 / 3 | 3/3 | 3/3 | ok |
| g03 | `failed` / `partial` | `off_query` / `some_engines_failed` | 3 / 3 | 3/3 | 3/3 | **differs** |
| g04 | `failed` / `partial` | `off_query` / `some_engines_failed` | 3 / 3 | 3/3 | 3/3 | **differs** |
| g05 | `failed` / `partial` | `off_query` / `some_engines_failed` | 3 / 3 | 3/3 | 3/3 | **differs** |
| g06 | `partial` / `partial` | `some_engines_failed` / `some_engines_failed` | 3 / 3 | 3/3 | 3/3 | ok |
| g07 | `partial` / `partial` | `some_engines_failed` / `some_engines_failed` | 3 / 3 | 3/3 | 3/3 | ok |
| g08 | `failed` / `partial` | `off_query` / `some_engines_failed` | 3 / 3 | 3/3 | 3/3 | **differs** |
| e01 | `failed` / `partial` | `off_query` / `some_engines_failed` | 3 / 3 | 2/3 | 3/3 | **differs** |
| e02 | `failed` / `partial` | `off_query` / `some_engines_failed` | 3 / 3 | 3/3 | 3/3 | **differs** |
| e03 | `partial` / `partial` | `some_engines_failed` / `some_engines_failed` | 3 / 3 | 3/3 | 3/3 | ok |
| r01 | `partial` / `partial` | `some_engines_failed` / `some_engines_failed` | 3 / 3 | 3/3 | 2/3 | ok |
| r02 | `failed` / `partial` | `off_query` / `some_engines_failed` | 3 / 3 | 3/3 | 3/3 | **differs** |
| t01 | `partial` / `partial` | `some_engines_failed` / `some_engines_failed` | 4 / 3 | 3/3 | 3/3 | **differs** |
| m01 | `partial` / `partial` | `some_engines_failed` / `some_engines_failed` | 5 / 3 | 3/3 | 3/3 | **differs** |
| m02 | `failed` / `partial` | `off_query` / `some_engines_failed` | 3 / 3 | 3/3 | 3/3 | **differs** |
| z01 | `partial` / `partial` | `some_engines_failed` / `some_engines_failed` | 3 / 3 | 3/3 | 3/3 | ok |
| u01 | `failed` / `partial` | `some_engines_failed` / `some_engines_failed` | 3 / 3 | 3/3 | 3/3 | **differs** |
| u02 | `partial` / `failed` | `some_engines_failed` / `off_query` | 3 / 3 | 3/3 | 2/3 | **differs** |

## Reported, not asserted

Result counts and URL overlap are informational: on a degraded egress both sides
are measuring the wall, not the port.

| id | results ref/port | url overlap | warning codes ref | warning codes port |
|---|---|---|---|---|
| g01 | 7 / 10 | 0% | timeout | - |
| g02 | 8 / 10 | 0% | timeout | - |
| g03 | 0 / 10 | 0% | off_query, timeout | - |
| g04 | 0 / 10 | 0% | off_query, timeout | - |
| g05 | 0 / 10 | 0% | off_query, timeout | - |
| g06 | 10 / 10 | 5% | off_query, timeout | - |
| g07 | 10 / 10 | 18% | off_query, timeout | - |
| g08 | 0 / 10 | 0% | off_query, timeout | - |
| e01 | 0 / 10 | 0% | off_query, timeout | - |
| e02 | 0 / 10 | 0% | off_query, timeout | - |
| e03 | 10 / 9 | 0% | off_query, timeout | - |
| r01 | 10 / 10 | 0% | timeout | - |
| r02 | 0 / 10 | 0% | off_query, timeout | - |
| t01 | 1 / 10 | 0% | off_query, timeout | - |
| m01 | 10 / 10 | 0% | timeout | - |
| m02 | 0 / 10 | 0% | off_query, timeout | - |
| z01 | 8 / 10 | 0% | timeout | - |
| u01 | 0 / 5 | 0% | off_query, timeout | - |
| u02 | 8 / 0 | 0% | timeout | off_query |

## Differences

### g03 — `zig comptime`

- status differs: reference=Some("failed") port=Some("partial")
- reason differs: reference=Some("off_query") port=Some("some_engines_failed")

### g04 — `how does TLS 1.3 handshake work`

- status differs: reference=Some("failed") port=Some("partial")
- reason differs: reference=Some("off_query") port=Some("some_engines_failed")

### g05 — `kubernetes pod eviction memory pressure`

- status differs: reference=Some("failed") port=Some("partial")
- reason differs: reference=Some("off_query") port=Some("some_engines_failed")

### g08 — `Phoenix framework deployment`

- status differs: reference=Some("failed") port=Some("partial")
- reason differs: reference=Some("off_query") port=Some("some_engines_failed")

### e01 — `ERR_MODULE_NOT_FOUND node esm`

- status differs: reference=Some("failed") port=Some("partial")
- reason differs: reference=Some("off_query") port=Some("some_engines_failed")

### e02 — `error[E0499] cannot borrow as mutable`

- status differs: reference=Some("failed") port=Some("partial")
- reason differs: reference=Some("off_query") port=Some("some_engines_failed")

### r02 — `rrf_k reciprocal rank fusion`

- status differs: reference=Some("failed") port=Some("partial")
- reason differs: reference=Some("off_query") port=Some("some_engines_failed")

### t01 — `latest rust release notes`

- port dispatched engines the reference does not have: ["bing", "wikipedia"]

### m01 — `rust error handling`

- port dispatched engines the reference does not have: ["bing", "wikipedia"]

### m02 — `tokio spawn blocking`

- status differs: reference=Some("failed") port=Some("partial")
- reason differs: reference=Some("off_query") port=Some("some_engines_failed")

### u01 — `aaaaaaaaaaaaaaaaaaaaaaa`

- status differs: reference=Some("failed") port=Some("partial")

### u02 — `site:nonexistent-domain-xyz.example rust`

- status differs: reference=Some("partial") port=Some("failed")
- reason differs: reference=Some("some_engines_failed") port=Some("off_query")

