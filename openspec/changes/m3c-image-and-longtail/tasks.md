# Tasks

## 1. A second result shape

- [x] 1.1 `RawResult` gains `image_url`, `thumbnail_url`, `width` and `height`
      — `cargo test -p ferret-search`
- [x] 1.2 The wire type gains the same fields plus `image_alt`, from the generator's
      `EXTRA_FIELDS` table rather than by hand
      — `cargo run -p xtask --bin gen-types`, then `parity check` stays green
- [x] 1.3 A dimension pair is all-or-nothing, enforced at parse and tested
      — `a_half_dimension_pair_is_dropped`
- [x] 1.4 `images[]` is built from results carrying an asset, always for an
      images-category call
      — `an_images_call_builds_the_array_from_the_asset_url`
- [x] 1.5 A general call does not carry images it was not asked for
      — `a_general_call_does_not_carry_images_it_was_not_asked_for`
- [x] 1.6 The result keeps its own image fields, with `url` still the source page
      — `the_result_keeps_its_own_image_fields`

## 2. Image engines

- [x] 2.1 `ddg-image`: vqd bootstrap from a search page, then `i.js`, with the referer
      that endpoint requires — `both_vqd_shapes_are_read`,
      `a_ddg_image_carries_the_asset_and_the_source_page`
- [x] 2.2 A missing vqd is a hard error naming the bootstrap, not an empty result
      — code path in `DdgImageEngine::search`
- [x] 2.3 `ddg-image` asks for the plain client, with the measurement in a comment
      — `ferret search "red panda" --category images --json` returns 10 images with
      dimensions, thumbnails and source pages
- [x] 2.4 `brave-image` — `a_brave_image_reads_the_nested_asset_url`

## 3. Long-tail engines

- [x] 3.1 `mojeek` (HTML, two result containers) — `mojeek_reads_its_two_result_containers`
- [x] 3.2 `marginalia` (JSON, own key optional)
      — `a_marginalia_result_maps_by_url_and_title`
- [x] 3.3 `mwmbl` (JSON, segment arrays joined)
      — `mwmbl_segments_are_joined_not_dropped`, `a_mwmbl_item_without_a_host_is_skipped`
- [x] 3.4 All three stay opt-in, and naming one dispatches it
      — `the_long_tail_is_opt_in_and_reachable`; live: `--engines mwmbl` dispatches mwmbl
- [x] 3.5 `brave` — `a_brave_web_result_is_a_page_not_an_image`

## 4. Key-gated engines

- [x] 4.1 `FERRET_BRAVE_API_KEY`, `FERRET_GITHUB_TOKEN`, `FERRET_MARGINALIA_API_KEY`
      — `cargo test -p ferret-config`
- [x] 4.2 A pool entry can be keyed, and only appears when its key is set
      — `a_key_gated_engine_appears_only_with_its_key`
- [x] 4.3 The default pools match the reference's token-free pools
      — live: general is `bing, duckduckgo, wikipedia`; code is the five token-free engines
- [x] 4.4 `DECLARED_NOT_BUILT` now lists only what genuinely does not exist
      — `no_pool_names_an_engine_that_is_not_built`, `every_declared_gap_has_a_reason`

## 5. Close-out

- [x] 5.1 `cargo test --workspace` — 363 tests
- [x] 5.2 `RUSTFLAGS="-D warnings" cargo clippy --workspace --all-targets`
- [x] 5.3 `cargo run -q -p ferret-parity -- check`
- [x] 5.4 `node parity/derive-contract.mjs --check`
- [x] 5.5 `openspec validate m3c-image-and-longtail`

## Outcome

The roster is complete. Twenty-two engines, and the count means what it should: a default
install dispatches the same subset the reference does — three general, five token-free code,
four docs, five papers, one image — and the rest exist when named or when a key is set.

`category: images` works end to end for the first time: ten images with asset URLs,
thumbnails, dimensions and source pages, all over the plain client because a browser-shaped
session is what `i.js` refuses.

One environment limitation is recorded rather than hidden: `duckduckgo.com` is unreachable
from this host at times (`curl` gets no response at all), so `ddg-image` intermittently
reports a bootstrap transport failure. The successful run is above; the parser and the
aggregation are both tested offline so the shape is not resting on the network.
