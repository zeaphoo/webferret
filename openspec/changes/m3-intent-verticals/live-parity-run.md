# Degradation parity — live run

Generated: 1796435582

- reference: `/home/ubuntu/.npm/_npx/6301df25ace19226/node_modules/wigolo/dist/index.js`
- port: `/home/ubuntu/workspace/agent-webtools/webferret/target/debug/ferret`
- both sides run with `--force-refresh`: a cache hit is not a degradation result, and this port caches where the reference's one-shot
  CLI does not (divergence D-4).
- fixtures: 19
- agreed: 10
- disagreed: 9

## Asserted

| id | status | reason | engines | ref stable | port stable | verdict |
|---|---|---|---|---|---|---|
| g01 | `failed` / `failed` | `off_query` / `some_engines_failed` | 3 / 3 | 2/3 | 2/3 | **differs** |
| g02 | `failed` / `failed` | `off_query` / `off_query` | 3 / 3 | 3/3 | 2/3 | ok |
| g03 | `failed` / `partial` | `off_query` / `some_engines_failed` | 3 / 3 | 3/3 | 3/3 | **differs** |
| g04 | `failed` / `failed` | `off_query` / `off_query` | 3 / 3 | 2/3 | 2/3 | ok |
| g05 | `failed` / `failed` | `off_query` / `off_query` | 3 / 3 | 3/3 | 2/3 | ok |
| g06 | `partial` / `partial` | `some_engines_failed` / `some_engines_failed` | 3 / 3 | 3/3 | 3/3 | ok |
| g07 | `partial` / `partial` | `some_engines_failed` / `some_engines_failed` | 3 / 3 | 3/3 | 3/3 | ok |
| g08 | `failed` / `failed` | `off_query` / `off_query` | 3 / 3 | 3/3 | 3/3 | ok |
| e01 | `failed` / `failed` | `off_query` / `off_query` | 3 / 3 | 2/3 | 2/3 | ok |
| e02 | `partial` / `failed` | `some_engines_failed` / `off_query` | 3 / 3 | 2/3 | 3/3 | **differs** |
| e03 | `partial` / `failed` | `some_engines_failed` / `off_query` | 3 / 3 | 3/3 | 2/3 | **differs** |
| r01 | `failed` / `failed` | `off_query` / `some_engines_failed` | 3 / 3 | 3/3 | 2/3 | **differs** |
| r02 | `failed` / `partial` | `off_query` / `some_engines_failed` | 3 / 3 | 3/3 | 3/3 | **differs** |
| t01 | `partial` / `partial` | `some_engines_failed` / `some_engines_failed` | 4 / 4 | 2/3 | 3/3 | ok |
| m01 | `partial` / `partial` | `some_engines_failed` / `some_engines_failed` | 5 / 5 | 3/3 | 3/3 | ok |
| m02 | `failed` / `failed` | `off_query` / `some_engines_failed` | 3 / 3 | 2/3 | 2/3 | **differs** |
| z01 | `failed` / `failed` | `off_query` / `some_engines_failed` | 3 / 3 | 2/3 | 2/3 | **differs** |
| u01 | `failed` / `partial` | `some_engines_failed` / `some_engines_failed` | 3 / 3 | 3/3 | 3/3 | **differs** |
| u02 | `failed` / `failed` | `off_query` / `off_query` | 3 / 3 | 3/3 | 2/3 | ok |

## Reported, not asserted

Result counts and URL overlap are informational: on a degraded egress both sides
are measuring the wall, not the port.

| id | results ref/port | url overlap | warning codes ref | warning codes port |
|---|---|---|---|---|
| g01 | 0 / 0 | 100% | error, off_query | error |
| g02 | 0 / 0 | 100% | error, off_query | off_query |
| g03 | 0 / 10 | 0% | error, off_query | - |
| g04 | 0 / 0 | 100% | error, off_query | off_query |
| g05 | 0 / 0 | 100% | error, off_query | off_query |
| g06 | 10 / 10 | 0% | error, off_query | - |
| g07 | 11 / 10 | 62% | error | - |
| g08 | 0 / 0 | 100% | error, timeout | off_query, timeout |
| e01 | 0 / 0 | 100% | error, off_query | off_query |
| e02 | 10 / 0 | 0% | error, off_query, timeout | off_query |
| e03 | 20 / 0 | 0% | error, off_query | off_query |
| r01 | 0 / 0 | 100% | off_query, timeout | - |
| r02 | 0 / 3 | 0% | error, off_query | - |
| t01 | 1 / 4 | 25% | error, off_query, timeout | off_query, timeout |
| m01 | 10 / 10 | 33% | error | - |
| m02 | 0 / 0 | 100% | error, off_query | - |
| z01 | 0 / 0 | 100% | error, off_query | - |
| u01 | 0 / 1 | 0% | off_query, timeout | - |
| u02 | 0 / 0 | 100% | error, off_query | off_query |

## Differences

### g01 — `rust async runtime tokio`

- reason differs: reference=Some("off_query") port=Some("some_engines_failed")

### g03 — `zig comptime`

- status differs: reference=Some("failed") port=Some("partial")
- reason differs: reference=Some("off_query") port=Some("some_engines_failed")

### e02 — `error[E0499] cannot borrow as mutable`

- status differs: reference=Some("partial") port=Some("failed")
- reason differs: reference=Some("some_engines_failed") port=Some("off_query")

### e03 — `SQLSTATE 23505 duplicate key`

- status differs: reference=Some("partial") port=Some("failed")
- reason differs: reference=Some("some_engines_failed") port=Some("off_query")

### r01 — `sqlite-vec kNN`

- reason differs: reference=Some("off_query") port=Some("some_engines_failed")

### r02 — `rrf_k reciprocal rank fusion`

- status differs: reference=Some("failed") port=Some("partial")
- reason differs: reference=Some("off_query") port=Some("some_engines_failed")

### m02 — `tokio spawn blocking`

- reason differs: reference=Some("off_query") port=Some("some_engines_failed")

### z01 — `Rust 所有权 借用检查`

- reason differs: reference=Some("off_query") port=Some("some_engines_failed")

### u01 — `aaaaaaaaaaaaaaaaaaaaaaa`

- status differs: reference=Some("failed") port=Some("partial")

