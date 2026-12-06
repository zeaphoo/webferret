# Serve-mode resource limits

Everything here is **transport policy, not tool logic**. A search that asks for 50 results still gets
50: the tool layer's own defaults and caps are untouched. What this adds is the ability to say no to a
*request* — a 5 MB body, a crawl that would run for an hour, a seventeenth concurrent call.

## Body caps

| route | cap |
|---|---|
| `diff`, `extract` | 5 MiB — their input is a document, not a question |
| everything else | 1 MiB |
| `FERRET_SERVE_MAX_BODY_BYTES` | overrides both, when it is a positive number |

**The cap is enforced while reading, not after.** A declared length over the cap is refused before a
byte is read; otherwise every chunk is counted as it arrives and the read stops the moment the total
would pass the cap. Reading a 2 GB upload to completion and then comparing its length is not a cap —
it is a measurement, and the memory was already spent. Stopping early also stops the transfer, since
dropping the body tells the peer to stop sending.

A body that cannot be read at all is a different outcome from one that is too large: `TooLarge`
becomes a `413`, a read error becomes the `400` an unparseable request gets.

## Deadlines

One deadline per route, because reading a page and crawling a site are not the same request:

| route | base |
|---|---|
| `search`, `cache`, `diff`, `find_similar` | 60 s |
| `crawl` | 300 s |
| everything else | 120 s |

`FERRET_SERVE_TIMEOUT_SCALE` multiplies the base, rounded to whole milliseconds and ignored unless it
is positive. A single global number would either cut off every crawl or let every search hang.

## Concurrency

An in-flight cap, `FERRET_SERVE_MAX_CONCURRENCY` or 16.

A slot is **acquired before dispatch and released when the handler settles** — never when a 504 is
written. Releasing at the deadline would let a slow route accumulate work past its cap, which is the
failure the cap exists to prevent. The slot is released by `Drop`, so a panicking handler cannot leak
capacity forever.

## Parameter clamps

A small table of serve-mode bounds, and it is the **single source of truth**: the router enforces it
and the OpenAPI builder documents it. Two tables would eventually disagree, and the disagreement would
be a served schema promising a bound the router does not enforce — an SDK generating requests the
server rejects.

| tool | field | bound | kind |
|---|---|---|---|
| `crawl` | `max_pages` | 200 | scalar maximum |
| `crawl` | `max_depth` | 5 | scalar maximum |
| `search` | `query` | 10 | maximum item count |

A clamp fires only in the direction it names: a scalar clamp on a number, an array clamp on an array.
A `query` that is a string is unbounded by this table, because the bound is about fan-out, not length —
a string query is one dispatch however long it is. A missing field is not a violation; the tool's own
default applies.

## Acceptance

| pin | means |
|---|---|
| `diff` and `extract` get 5 MiB, `search` gets 1 MiB | the large-body set |
| a body over the cap is refused **while** reading | the streaming check |
| a declared length over the cap is refused before reading | the size hint |
| a body that errors is `Read`, not `TooLarge` | the two failures are distinct |
| 201 pages violates the crawl clamp, 200 does not | the scalar bound |
| eleven queries violate the `search` clamp, a string does not | the array bound |
| another tool's clamp does not apply | the table is keyed by tool |
| a held slot counts against the cap and releasing it frees one | the semaphore |
| a slot released by `Drop` | no leak on a panic |
