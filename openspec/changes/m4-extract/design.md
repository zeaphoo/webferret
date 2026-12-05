# Design

## D1 — capture before implement, and capture only what you will build

The baseline capture was of `search` and `fetch`. Everything else in the tool surface has
been a gap with no evidence, and the temptation is to implement from the reference's source
and call it parity. That is how a port acquires a contract nobody measured.

So the order here is: fixture set → 8 captures → derive → generate → implement → compare.
The comparison test at the end is the same shape as `m1a`'s control experiment: not "does
it work", but "does it produce what the other implementation produced".

Capturing only the three implemented modes is deliberate. A golden for `mode: schema` would
add `data.*` paths to `contracts/fields.md`, and the shape check would then demand a type
this port cannot populate — which is a contract obligation invented by evidence for
something nobody built.

## D2 — `data` is a union, and the generator had to learn that

`extract.data` is `string | string[] | TableData[] | MetadataData | StructuredData` — five
shapes chosen by the *sibling* `mode` field. Nothing inside `data` says which one it is.

The generator's first pass produced this, and it is worth keeping as an example of what
"derive mechanically" means when the derivation is naive:

```rust
pub struct ExtractDataRowsChapter 29 {
    pub  Logical Replication: String,   // a JSON key, used as a Rust identifier
}
pub struct ExtractData { headers: …, rows: … }   // declared twice, for two shapes
pub struct FetchOutput { data: Vec<ExtractData>, … }  // the wrong root name
```

Three fixes: the root name comes from a per-tool table rather than `if search { … } else
{ fetch }`; `data` is overridden to `serde_json::Value`; and `PRUNED_SUBTREES` stops the
walker from emitting structs for a pruned path *and its children*, because `data[]` is a
sibling of `data` in the walker rather than a child — which is why the first attempt still
wrote the orphan structs.

`Value` for a union field is not a catch-all in the sense the project's rules forbid. The
rule is about *unknown* fields; this field's shape is known to be one of five, and the
discriminator lives outside it. The typed constructors (`Metadata`, `Table`) live in the
tool and are serialised into it, so the loss is a caller's, not the implementation's.

## D3 — extraction needs markup, and nothing was carrying it

The first working version answered `{}` for every page. The cause: it extracted from
`fetch.payload.markdown`, and metadata lives in `<head>`, which markdown conversion
removes. `selector` and `tables` failed the same way for the same reason.

`FetchOutcome` now carries `raw_html`. It is deliberately **not** on the wire payload — no
other tool wants it, and adding a field to `fetch` for one consumer's need would be a
contract change for an implementation detail. The rung that has it fills it; a cached row
written before this existed leaves it `None`, and the tool falls back to markdown and is
honest about the loss.

The same fix implies storing the markup: `url_cache.raw_html` is a column the reference
writes and this port was leaving empty, so a cache hit could not be extracted. It is
written now.

## D4 — the table rules that are ported, and the one that is not

Ported, because each is a defect the reference fixed:

| rule | what it prevents |
|---|---|
| chrome tables skipped (`navbox`, `infobox`, `sidebar`, `metadata`, role=navigation) | Wikipedia navboxes answering a `tables` call |
| nested tables excluded from a parent's rows and headers | the same grid emitted twice, flattened and structured |
| a row that only wraps a nested table is dropped | a wrapper row becoming a one-cell "table" of the child's text |
| a single-column table of long cells is not data | a layout wrapper becoming `col_1: <the whole page>` |
| headerless tables get `col_N` names | pointing at the capture: x05 has `col_1..col_3` |

**Not ported**: the salvage path for those layout tables (rank-ordinal listing detection,
interleaved multi-row records, sparse-grid gates). The reference turns an HN front page
into one row per story; this port skips such a table. That is a real difference in output
for list-shaped pages, recorded rather than approximated, because the heuristics are
interdependent — the sparse-grid gate exists to protect dense grids from the listing rule,
and porting one without the others produces confidently wrong tables.

## D5 — an unimplemented mode says so

`schema`, `structured` and `brand` return `data: {}` with an `error` naming the mode, plus
a `notice` naming what does work. The alternative — quietly running `metadata` and
returning it under `mode: schema` — is the failure mode the whole project exists to avoid:
a caller cannot tell a wrong answer from a right one.

`ExtractMode` includes all six values even though three are unimplemented, so a caller
naming `brand` gets a typed value that the tool can explain, rather than a string that
fails to deserialise.

## D6 — one redirection bug found on the way

`fetch` reported the URL it was asked for, not the one the page came from. `https://example.com`
and `https://example.com/` are the same page written twice, and the reference reports the
second. Fixed in the HTTP rung, which also fixes `source_url` on every `extract` response.

## Measured

`the_captured_extractions_reproduce`, re-reading every fixture: **7 of 8 byte-for-byte**,
the eighth skipped because the page could not be read on that run. That test is `#[ignore]`d
because it needs the network, and it is the only claim of parity this change makes.

## Risks

| risk | mitigation |
|---|---|
| a captured fixture's page changes and the test fails | it prints which field differs; the golden's `captured_at` says when it was true, and re-capturing is one command |
| `data` as `Value` tempts callers into untyped access | `Metadata` and `Table` are public and document the shapes; the two struct-shaped modes deserialise into them |
| the unported salvage heuristics are mistaken for "not needed" | recorded in D4 with what they do and what happens instead |
| 8 fixtures is a thin contract for a tool with five output shapes | deliberate: the shapes not captured are the modes not implemented, and `D1` says why |
