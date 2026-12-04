# Degradation parity — live run

Generated: 1796360834

- reference: `/home/ubuntu/.npm/_npx/6301df25ace19226/node_modules/wigolo/dist/index.js`
- port: `/home/ubuntu/workspace/agent-webtools/webferret/target/debug/ferret`
- fixtures: 6
- agreed: 1
- disagreed: 5

## Asserted

| id | status | reason | engines | ref stable | port stable | verdict |
|---|---|---|---|---|---|---|
| g01 | `partial` / `failed` | `some_engines_failed` / `off_query` | 3 / 3 | 3/3 | 3/3 | **differs** |
| g02 | `partial` / `failed` | `some_engines_failed` / `off_query` | 3 / 3 | 3/3 | 2/3 | **differs** |
| g03 | `failed` / `partial` | `off_query` / `some_engines_failed` | 3 / 3 | 3/3 | 3/3 | **differs** |
| g06 | `partial` / `partial` | `some_engines_failed` / `some_engines_failed` | 3 / 3 | 3/3 | 3/3 | ok |
| e03 | `partial` / `failed` | `some_engines_failed` / `off_query` | 3 / 3 | 3/3 | 3/3 | **differs** |
| z01 | `partial` / `failed` | `some_engines_failed` / `off_query` | 3 / 3 | 3/3 | 3/3 | **differs** |

## Reported, not asserted

Result counts and URL overlap are informational: on a degraded egress both sides
are measuring the wall, not the port.

| id | results ref/port | url overlap | warning codes ref | warning codes port |
|---|---|---|---|---|
| g01 | 7 / 0 | 0% | timeout | off_query, timeout |
| g02 | 8 / 0 | 0% | timeout | off_query |
| g03 | 0 / 10 | 0% | off_query, timeout | - |
| g06 | 10 / 10 | 100% | off_query, timeout | off_query |
| e03 | 10 / 0 | 0% | off_query, timeout | off_query |
| z01 | 8 / 0 | 0% | timeout | off_query |

## Differences

### g01 — `rust async runtime tokio`

- status differs: reference=Some("partial") port=Some("failed")
- reason differs: reference=Some("some_engines_failed") port=Some("off_query")

### g02 — `postgres logical replication`

- status differs: reference=Some("partial") port=Some("failed")
- reason differs: reference=Some("some_engines_failed") port=Some("off_query")

### g03 — `zig comptime`

- status differs: reference=Some("failed") port=Some("partial")
- reason differs: reference=Some("off_query") port=Some("some_engines_failed")

### e03 — `SQLSTATE 23505 duplicate key`

- status differs: reference=Some("partial") port=Some("failed")
- reason differs: reference=Some("some_engines_failed") port=Some("off_query")

### z01 — `Rust 所有权 借用检查`

- status differs: reference=Some("partial") port=Some("failed")
- reason differs: reference=Some("some_engines_failed") port=Some("off_query")

