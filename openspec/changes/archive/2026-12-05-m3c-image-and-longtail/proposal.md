# The last six engines, and the shape images need

## Why

The engine roster is 15 of the reference's 22, and the six that remain are each absent for
a different reason — which is why they have been deferred twice rather than swept up:

| engine | why it is not there |
|---|---|
| `ddg-image` | its results carry an image URL, a thumbnail and dimensions; the payload has a separate `images[]` array for exactly that, and this port never fills it |
| `brave-image` | same shape, key-gated |
| `mojeek`, `marginalia`, `mwmbl` | `optIn` in the reference, so they never run on a default query — but they *do* run when a caller names them, and today naming them silently dispatches nothing |
| `brave` | key-gated |

Two of those are real gaps in the tool's behaviour rather than in its coverage: an
`category: images` call returns nothing at all today, and `--engines mojeek` silently does
nothing instead of either working or saying why.

## What changes

- **Image results become a second shape.** `RawResult` gains `image_url`, `thumbnail_url`,
  `width` and `height`; the payload's `images[]` is filled from any result that carries an
  `image_url`, always for `category: images` and otherwise when the caller asks. Two
  dimensions travel together or not at all, because one number cannot drive layout.
- **`ddg-image`**: the vqd bootstrap from a DDG search page, then the `i.js` JSON endpoint.
  Deliberately on the **plain** client — measured by the reference from a developer machine,
  a browser-shaped session got a 202 challenge from `i.js` while a plain request answered 4
  of 4.
- **The three long-tail indexes**: `mojeek` (HTML), `marginalia` and `mwmbl` (JSON). All
  three are `optIn`, so a default query is unchanged.
- **Key-gated engines become possible**: `FERRET_BRAVE_API_KEY` and `FERRET_GITHUB_TOKEN`
  join the config, and a pool can declare an entry that only exists when its key is set —
  which is how the reference does it, and why its token-free code pool has five engines and
  not six.
- **`brave` and `brave-image`**, which exist only with a Brave key.

## What is explicitly NOT covered

- **`RssFeedEngine`**, which exists only when the caller configured feeds — a configuration
  surface this port does not have.
- **The image-vertical reading path.** The reference short-circuits `include_content` for
  images because a result's `url` is the *source page*, not the asset; fetching it would
  extract HTML nobody asked for. This port has no page-reading path to short-circuit yet,
  so nothing to do — but the rule is recorded for when it arrives.
- **`brave`'s `extra_snippets`** and the `summarizer` endpoints; only `/res/v1/web/search`
  and `/res/v1/images/search` are used.

## Parity layer this change is accountable for

**Shape parity**, because image results are the one place where two result shapes reach the
same array: `search`'s `images[]` is an object array in the contract, and it has never been
populated by this port. The generator's note in `handwritten.rs` already records why the two
`images` fields are different types in `search` and `fetch` — this change is what makes the
search one real.

Degradation parity is not claimed: the parity harness runs general-vertical fixtures and
none of these engines is in the general pool by default, except the long-tail ones, which
are `optIn` and therefore still not dispatched.
