# Degradation parity — live run

Generated: 1796358269

- reference: `/home/ubuntu/.npm/_npx/6301df25ace19226/node_modules/wigolo/dist/index.js`
- port: `/home/ubuntu/workspace/agent-webtools/webferret/target/debug/ferret`
- fixtures: 19
- agreed: 7
- disagreed: 12

## Asserted

| id | status | reason | engines | verdict |
|---|---|---|---|---|
| g01 | `partial` / `failed` | `some_engines_failed` / `off_query` | 3 / 3 | **differs** |
| g02 | `partial` / `failed` | `some_engines_failed` / `off_query` | 3 / 3 | **differs** |
| g03 | `failed` / `partial` | `off_query` / `some_engines_failed` | 3 / 3 | **differs** |
| g04 | `failed` / `failed` | `off_query` / `off_query` | 3 / 3 | ok |
| g05 | `failed` / `failed` | `off_query` / `off_query` | 3 / 3 | ok |
| g06 | `partial` / `partial` | `some_engines_failed` / `some_engines_failed` | 3 / 3 | ok |
| g07 | `partial` / `partial` | `some_engines_failed` / `some_engines_failed` | 3 / 3 | ok |
| g08 | `failed` / `partial` | `off_query` / `some_engines_failed` | 3 / 3 | **differs** |
| e01 | `failed` / `failed` | `off_query` / `off_query` | 3 / 3 | ok |
| e02 | `failed` / `failed` | `off_query` / `off_query` | 3 / 3 | ok |
| e03 | `partial` / `failed` | `some_engines_failed` / `off_query` | 3 / 3 | **differs** |
| r01 | `partial` / `failed` | `some_engines_failed` / `some_engines_failed` | 3 / 3 | **differs** |
| r02 | `partial` / `failed` | `some_engines_failed` / `off_query` | 3 / 3 | **differs** |
| t01 | `partial` / `partial` | `some_engines_failed` / `some_engines_failed` | 4 / 3 | **differs** |
| m01 | `partial` / `failed` | `some_engines_failed` / `off_query` | 5 / 3 | **differs** |
| m02 | `failed` / `failed` | `off_query` / `off_query` | 3 / 3 | ok |
| z01 | `partial` / `failed` | `some_engines_failed` / `off_query` | 3 / 3 | **differs** |
| u01 | `failed` / `partial` | `some_engines_failed` / `some_engines_failed` | 3 / 3 | **differs** |
| u02 | `partial` / `failed` | `some_engines_failed` / `off_query` | 3 / 3 | **differs** |

## Reported, not asserted

Result counts and URL overlap are informational: on a degraded egress both sides
are measuring the wall, not the port.

| id | results ref/port | url overlap | warning codes ref | warning codes port |
|---|---|---|---|---|
| g01 | 7 / 0 | 0% | error | off_query |
| g02 | 8 / 0 | 0% | error | off_query |
| g03 | 0 / 10 | 0% | error, off_query | - |
| g04 | 0 / 0 | 100% | error, off_query | off_query |
| g05 | 0 / 0 | 100% | error, off_query | off_query |
| g06 | 10 / 10 | 100% | error, off_query | off_query |
| g07 | 10 / 10 | 5% | error, off_query | - |
| g08 | 0 / 6 | 0% | error, off_query | - |
| e01 | 0 / 0 | 100% | error, off_query | error, off_query |
| e02 | 0 / 0 | 100% | error, off_query | off_query |
| e03 | 10 / 0 | 0% | error, off_query | off_query |
| r01 | 10 / 0 | 0% | error | - |
| r02 | 10 / 0 | 0% | error, off_query | off_query |
| t01 | 1 / 5 | 0% | error, off_query, timeout | - |
| m01 | 10 / 0 | 0% | error | off_query |
| m02 | 0 / 0 | 100% | error, off_query | off_query |
| z01 | 8 / 0 | 0% | error | off_query |
| u01 | 0 / 1 | 0% | error, off_query | - |
| u02 | 8 / 0 | 0% | error | off_query |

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

### g08 — `Phoenix framework deployment`

- status differs: reference=Some("failed") port=Some("partial")
- reason differs: reference=Some("off_query") port=Some("some_engines_failed")

### e03 — `SQLSTATE 23505 duplicate key`

- status differs: reference=Some("partial") port=Some("failed")
- reason differs: reference=Some("some_engines_failed") port=Some("off_query")

### r01 — `sqlite-vec kNN`

- status differs: reference=Some("partial") port=Some("failed")

### r02 — `rrf_k reciprocal rank fusion`

- status differs: reference=Some("partial") port=Some("failed")
- reason differs: reference=Some("some_engines_failed") port=Some("off_query")

### t01 — `latest rust release notes`

- port dispatched engines the reference does not have: ["bing", "wikipedia"]

### m01 — `rust error handling`

- status differs: reference=Some("partial") port=Some("failed")
- reason differs: reference=Some("some_engines_failed") port=Some("off_query")
- port dispatched engines the reference does not have: ["bing", "wikipedia"]

### z01 — `Rust 所有权 借用检查`

- status differs: reference=Some("partial") port=Some("failed")
- reason differs: reference=Some("some_engines_failed") port=Some("off_query")

### u01 — `aaaaaaaaaaaaaaaaaaaaaaa`

- status differs: reference=Some("failed") port=Some("partial")

### u02 — `site:nonexistent-domain-xyz.example rust`

- status differs: reference=Some("partial") port=Some("failed")
- reason differs: reference=Some("some_engines_failed") port=Some("off_query")

