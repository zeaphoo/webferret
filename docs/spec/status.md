# `status`: what this install can do, in one bag

```
{ status, version, searxng, reranker, embeddings, cache: {pages, bytes}, agents[] }
```

`status` is always `ok` — it is a report about an installation, not a check that can fail. `doctor`
answers "is it broken"; this answers "what is here".

## The subsystem states are honest about absence

The reference's subsystems each get their own vocabulary rather than the reference's success value:

| field | here | why |
|---|---|---|
| `searxng` | `pending` | no sidecar and no plan for one; the reference also reports `pending` until its warmup installs it, which is the closest honest value |
| `reranker` | `missing` / `remote` | `remote` when `FERRET_RERANK_API_BASE` names a service; `missing` otherwise, because ranking is then fusion and lexical |
| `embeddings` | `missing` / `remote` | `remote` when `FERRET_EMBED_API_BASE` names a service; `missing` otherwise, so `find-similar` reports `embedding_available: false` |

`remote` is not `ok`: this build did not install the service and cannot check it. The reference
reports `ok` on a machine where its own model is installed; reporting `ok` here for a service that is
not configured would produce a status bag that reads better than the install, which is the one thing
a status command must not do.

## Cache totals

`pages` is rows; `bytes` is the database file's size on disk.

**Asking must not write.** A missing database file is `{pages: 0, bytes: 0}` — not an error, and not an
empty database created as a side effect of asking how big it is. When the file does exist it is opened,
which applies migrations; that is acceptable, because a status call on an installed system is reading a
live cache and a half-migrated one is exactly what a status command should be willing to touch. The
existence check is what keeps a *fresh* install from being handed a database.

## The human rendering

Goes to **stderr**, because stdout is the machine channel under `--json` and a status that interleaved
prose with JSON would break the one caller that pipes it.

The rendering names what is missing rather than omitting it, and a subsystem this build cannot have is
rendered with `⊘` and the reason, not as a failure. An agent with no configuration is not a problem to
report as one: the line says where to point it and admits that `init` is not implemented.

## Acceptance

| pin | means |
|---|---|
| a fresh install reports `ok`, `pending`, `missing`, `missing`, `{0,0}` | the absent-subsystem vocabulary |
| asking does not create a database | the no-write rule |
| the rendering names the missing reranker as `⊘ … not installed` | the human form |
| the rendering names where to point a client when none is wired | no silent blank |
| sizes read as `512 B`, `2.0 KB`, `5.0 MB` | the byte formatting |
