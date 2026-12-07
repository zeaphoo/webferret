# Tasks

Detailed task list for `clone` / `pack` / `open`. The work is ordered as three apply-able slices; each
slice ends with a command that works and a review gate. `plan.md` has the module-level design these
tasks implement.

Estimates are orientation, not commitments: A ≈ 3,800 lines with tests, B ≈ 3,300, C ≈ 2,500.

---

## 0. Shared prerequisites

These are small changes to existing crates that more than one slice needs. Do them first; each has a
test that proves it independent of the new features.

- [x] 0.1 `ferret-config`: add `mirror_dir` (default `$FERRET_DATA_DIR/mirrors`), `clone_reserved`
      (`_ferret`), `clone_page_workers` (2), `clone_asset_workers` (4),
      `clone_max_asset_bytes` (25 MiB) to `Config`, `PartialConfig`, `overlay`, `Default`, and the
      `FERRET_*` mapping.
      — `cargo test -p ferret-config`; a test asserts each default and each env override.
- [x] 0.2 `ferret-http`: add `get_with_cap(url, headers, cap)` and keep `get` delegating to it with
      the page cap.
      — `cargo test -p ferret-http`; tests: a body under the cap is read whole, a body over it is
      `TooLarge`, `Content-Length` over the cap is refused before reading.
- [x] 0.3 `ferret-fetch::robots`: store `Sitemap:` lines and expose `pub fn sitemaps(&self)`.
      — `cargo test -p ferret-fetch robots`; tests: one sitemap, several, none, a malformed line.
- [ ] 0.4 Add `ferret-zim`, `ferret-clone`, `ferret-pack` to the workspace members and to
      `[workspace.dependencies]` with path dependencies; add `lol_html`, `publicsuffix`, `md-5`,
      `zstd`, `quick-xml`, `walkdir`, `mime_guess`, `tempfile`, `percent-encoding` to the workspace
      dependency table.
      — `cargo metadata --no-deps` succeeds offline; `cargo build --workspace` compiles the empty
      crates.

**Gate 0:** `cargo test --workspace` green with no behaviour change.

---

## Slice A — an offline archive exists (`ferret-zim`, `ferret-pack`, `ferret open`)

### A1. ZIM format

- [x] A1.1 `ferret-zim/src/format.rs`: magic, major/minor, 80-byte header, namespace bytes,
      compression codes (`None=1`, `Xz=4`, `Zstd=5`), sentinels (`0xFFFF`, `0xFFFE`, `0xFFFD`),
      `0xFFFFFFFF` for "no main page", little-endian read/write helpers.
      — `the_header_has_the_documented_offsets` and `a_bad_magic_is_rejected`
- [x] A1.2 `ferret-zim/src/codec.rs`: process-wide zstd encode/decode at a fixed level; XZ read
      support for older writers; a named error for an unknown code.
      — `zstd_round_trips` and `an_xz_cluster_decodes`
- [x] A1.3 `Source` trait with `read_at`/`len`; implementations for `File`, `&[u8]`, and a
      `Section` (for the later embedded archive).
      — `a_section_reads_the_same_bytes_as_its_parent`

### A2. ZIM writer

- [x] A2.1 Entry model: content, metadata, redirect; a later add with the same key replaces the
      earlier in place; empty title → URL, empty MIME → `application/octet-stream`.
      — `a_duplicate_key_replaces_not_appends`
- [x] A2.2 Plan step 1–3: sort by `[namespace] || url`, assign URL indices, resolve redirect
      targets; a missing target is an error naming both keys.
      — `entries_are_sorted_by_namespace_then_url` and `a_dangling_redirect_is_refused`
- [x] A2.3 Plan step 4: MIME list in first-seen order over non-redirect entries; terminator byte.
      — `the_mime_list_keeps_first_seen_order`
- [x] A2.4 Plan step 5: text MIME types into zstd clusters, everything else stored; 2 MiB cap; a
      single oversize blob gets its own cluster; blob offset table with `(N+1)` uint32 values.
      — `clusters_split_on_type_and_size` and `an_oversize_blob_is_alone`
- [x] A2.5 Plan step 6: directory entry bytes, 16-byte content form and 12-byte redirect form.
      — `a_content_dirent_has_the_documented_bytes` and
      `a_redirect_dirent_has_the_documented_bytes`
- [x] A2.6 Plan step 7–8: absolute positions and the three pointer lists; title order with URL-index
      tie-break.
      — `positions_are_monotonic` and `title_pointers_break_ties_by_url_index`
- [x] A2.7 Plan step 9–10: header, `main_page`/`layout_page`, `W/mainPage`; write through MD5 and
      append the digest.
      — `the_checksum_covers_every_preceding_byte`
- [x] A2.8 Deterministic UUID from entry keys, lengths and bytes; no clock, no random.
      — `two_writes_of_one_input_are_byte_identical` and `one_changed_byte_changes_the_uuid`
- [x] A2.9 `no_compress` stores every cluster raw and still round-trips.
      — `a_no_compress_archive_reads_back`

### A3. ZIM reader

- [x] A3.1 Header validation: magic, version, offset order, checksum position inside the file, MIME
      list bounds.
      — `a_truncated_header_is_rejected` and `inconsistent_offsets_are_rejected`
- [x] A3.2 MIME list parse; `count`, `mime_types`, `main_page_ref`.
      — `the_mime_list_reads_back`
- [x] A3.3 `dirent_at(index)` with a growable window for long URL/title strings.
      — `a_long_url_is_read` and `an_unterminated_url_is_an_error`
- [x] A3.4 `get(ns, url)` binary search following redirects up to 16 hops.
      — `every_written_entry_reads_back` and `a_redirect_chain_resolves` and
      `a_redirect_loop_is_refused`
- [x] A3.5 Cluster bounds, info-byte compression and extended flag, blob offsets, cluster cache.
      — `a_blob_inside_a_cluster_is_sliced_correctly` and `the_cluster_cache_is_reused`
- [x] A3.6 `entry_at` iteration exposing redirects without following them.
      — `iteration_preserves_redirect_entries`

### A4. Pack walker

- [x] A4.1 `ferret-pack/src/mime.rs`: a table for HTML/CSS/JS/JSON/XML/SVG/images/fonts/PDF plus
      `mime_guess` fallback and `application/octet-stream`.
      — `the_common_web_types_are_mapped` and `an_unknown_extension_is_octet_stream`
- [x] A4.2 `walk`: skip directories, symlinks, `<reserved>/state.json` and its temp; read every
      file; count by MIME.
      — `every_mirror_file_becomes_a_content_entry` and `the_state_file_is_not_published`
- [x] A4.3 HTML title extraction with `scraper`; whitespace collapsed; missing title → URL.
      — `a_page_title_becomes_the_entry_title`
- [x] A4.4 A read error names the path and aborts the pack; no partial archive is written.
      — `an_unreadable_file_names_itself`

### A5. Main page and metadata

- [x] A5.1 Main page: `index.html`, else shallowest HTML with a lexical tie-break; none when there
      is no HTML.
      — `the_root_index_is_the_main_page` and `the_shallowest_page_wins_a_tie`
- [x] A5.2 Synthetic index when the main page is not `index.html` and there is more than one HTML
      page: title-sorted, 500-link cap, escaped, script-free, `<title>` from `--title` or the host.
      — `a_mirror_without_one_gets_a_synthetic_index` and
      `the_synthetic_index_escapes_its_links`
- [x] A5.3 `W/mainPage` redirect and header `main_page`; unset when there is no HTML.
      — `the_archive_has_a_main_page_redirect`
- [x] A5.4 Metadata: `Title`, `Name`, `Language`, `Description`, `Creator`, `Publisher`, `Date`,
      `Source`, `Scraper`, `Counter`; `Date` comes from the caller.
      — `the_mandatory_metadata_is_present` and `the_counter_is_sorted`

### A6. Pack output and CLI

- [x] A6.1 Default output `<mirror-base>.zim`; `--out` overrides; a bare host resolves against
      `mirror_dir`; a missing/non-directory path is a named error.
      — `a_bare_host_finds_its_mirror` and `a_file_is_not_a_mirror`
- [x] A6.2 Atomic write: temp in the destination directory, fsync, rename; failure removes the temp.
      — `a_failed_pack_leaves_no_partial_archive`
- [x] A6.3 `pack_bytes` for the future binary format; `pack` writes the same bytes to a file.
      — `the_file_and_the_bytes_are_identical`
- [x] A6.4 `ferret pack` CLI flags (`--out`, `--title`, `--description`, `--language`, `--date`,
      `--no-compress`), human summary on stderr, stdout empty.
      — `cargo run -q -p ferret-cli -- pack --help`;

### A7. Archive and directory handlers

- [x] A7.1 `Response`/`Request` types shared by both handlers; percent-decode a path exactly once;
      strip query and fragment.
      — `a_percent_encoded_path_is_decoded_once`
- [x] A7.2 Archive handler: `/` → 302 to the main page's content path when it is `C/`; otherwise
      main bytes; direct `C/<path>` lookup; recorded MIME; 404 on a miss.
      — `the_root_redirects_to_the_main_page`, `an_asset_is_served_with_its_type`,
      `an_unknown_path_is_a_404`
- [x] A7.3 Directory handler: reject `..`, canonicalise and require the root prefix, directory →
      `index.html`, reserved state 404, MIME by extension.
      — `a_directory_serves_its_index`, `a_traversal_is_refused`,
      `the_state_file_is_a_404`
- [x] A7.4 Both handlers return 403 on permission errors and 500 on other I/O errors, with no path
      leaked in the body.
      — `a_permission_error_is_a_403`

### A8. Open runtime and CLI

- [x] A8.1 Path classification: `.zim` → reader; directory → static handler; anything else a named
      error before a socket is bound.
      — `a_missing_path_is_refused_before_listening`
- [x] A8.2 Bind `127.0.0.1:0` by default, `--addr` overrides, print the URL to stderr.
      — `the_url_is_printed_to_stderr` (formatting test)
- [x] A8.3 Browser launch (`open`/`xdg-open`/`cmd /C start`), `--no-open`, a failed launch is a
      warning.
      — a unit test over the command selection per OS, without launching
- [x] A8.4 Ctrl-C shuts the listener down; `/v1/*` is a 404; `ferret serve` is untouched.
      — `the_tool_routes_are_absent`
- [x] A8.5 `ferret open` CLI wiring; `cargo run -q -p ferret-cli -- open --help`

### A9. Fixture mirror and slice-A proof

- [x] A9.1 Check in `testdata/mirrors/mini/`: root page, nested page, CSS with a font, PNG, query
      variant, a `.pdf` that was left remote, and a reserved state file.
- [x] A9.2 Pack the fixture and assert entry set, main page, metadata, and double-pack determinism.
      — `ferret-pack/tests/pack_fixture.rs`
- [x] A9.3 Serve the fixture archive and directory; replay requests through both handlers and
      compare status, headers and bytes.
      — `ferret-pack/tests/serve_fixture.rs`
- [x] A9.4 `cargo test -p ferret-zim -p ferret-pack`
- [ ] A9.5 Manual: `ferret pack testdata/mirrors/mini`, then `ferret open <zim>`, then open the same
      file in a Kiwix-class reader; record the result in the change outcome.

**Gate A:** archive format reviewed; fixture packs and serves; determinism proven; `ferret pack` and
`ferret open` work end to end without a browser or network.

**Status:** A1–A8 and A9.1–A9.4 are implemented. A9.5 (a Kiwix-class reader) is still a manual
check; the archive has been read back by kage's Go ZIM reader as an independent implementation.

---

## Slice B — one page becomes a safe local page (`ferret clone`, single-threaded)

### B1. URL map

- [x] B1.1 `parse_seed`: bare host → `https://`; empty/hostless → error; canonical form
      (lowercase, default port, fragment, path cleaning, query re-encoding).
      — the `parse_seed` table test
- [x] B1.2 `normalize(base, raw)`: fragment-only, non-http scheme, unparseable reference → error;
      resolve and canonicalise otherwise.
      — the `normalize` table test
- [x] B1.3 `page_path`: index collapse, query hash before the extension, subdomain host prefix.
      — `a_directory_and_its_index_are_one_page`,
      `query_variants_get_distinct_files`, `a_subdomain_page_has_a_host_prefix`
- [x] B1.4 `asset_path`: reserved/host/path, directory-like → `index`, query hash.
      — `an_asset_lives_under_the_reserved_directory`
- [x] B1.5 `relative(from_file, to_file)` always slash-separated and correct for nested pages.
      — `a_nested_page_links_to_a_root_asset`
- [x] B1.6 Path safety: decode each segment once, reject `.`/`..`, verify the root prefix, truncate
      a >200-byte segment with a stable hash, encode illegal filename characters, and give uppercase
      segments a stable case suffix.
      — `no_mapped_path_escapes_the_root`, `a_long_segment_keeps_a_stable_suffix`,
      `an_illegal_filename_character_is_encoded`, `case_variants_do_not_collide_on_a_case_insensitive_filesystem`
- [x] B1.7 `in_scope`: same host, `--subdomains`, `--scope-prefix`, `--exclude`; asset
      registrable-domain test with `publicsuffix`.
      — `scope_matches_the_seed_site`, `a_prefix_does_not_match_a_longer_word`,
      `an_unrelated_cdn_is_not_the_same_domain`
- [x] B1.8 `cargo test -p ferret-clone urlmap`

### B2. HTML rewrite

- [x] B2.1 `rewrite` entry point and `Sink`: page in scope → enqueue + relative path; asset wanted →
      enqueue + relative path; otherwise absolute URL.
      — `an_in_scope_link_becomes_a_relative_path` and `an_external_link_stays_absolute`
- [x] B2.2 `<base href>` capture and removal; references resolve against it; the element is gone from
      the output.
      — `a_base_href_changes_resolution_and_is_removed`
- [x] B2.3 The element reference sets: `a`/`area`, `iframe`/`frame`, `link` rel tokens, `img`/`source`
      `src` + `srcset`, `video` `src`/`poster`, `audio`/`track`/`embed`, `object` `data`.
      — one test per set, asserting the rewritten attribute
- [x] B2.4 `srcset` candidates keep their descriptors; malformed candidates are left alone.
      — `srcset_keeps_its_descriptors`
- [x] B2.5 Inline `style` and `<style>` text use the CSS rewriter; a stylesheet split across
      `lol_html` text chunks still rewrites.
      — `a_stylesheet_split_across_text_chunks_still_rewrites`
- [x] B2.6 CSS rewriter: `url(...)` and `@import` forms, quote preservation, `data:` and fragments
      untouched, `url(...)` inside `@import` covered once.
      — `css_urls_are_rewritten` and `a_data_url_is_left_alone`

### B3. Sanitize

- [x] B3.1 Remove `<script>` (inline, `src`, SVG `<script>`), `<noscript>` by default, meta refresh
      (including a `javascript:` target), dead preconnect/dns-prefetch/modulepreload and script
      preloads, conditional comments.
      — `no_script_survives`, `a_meta_refresh_is_removed`, `a_dead_hint_is_removed`,
      `a_conditional_comment_is_removed`
- [x] B3.2 Remove every `on*` attribute; neutralise every `javascript:` carrier (`href` → `#`,
      others dropped), including `xlink:href`.
      — `no_event_handler_survives`, `a_javascript_href_is_neutralised`,
      `an_svg_javascript_href_is_dropped`
- [x] B3.3 Preserve the document's doctype if present; do not invent one.
      — `a_doctype_is_kept`
- [x] B3.4 Inject the CSP meta and remove an existing CSP meta, so the saved page has one policy.
      — `the_saved_page_carries_a_csp` and `an_old_csp_is_replaced`
- [x] B3.5 `SanitizeReport` counts each removal; the summary and tests read it.
      — `the_report_counts_each_removal`
- [x] B3.6 Security fixture set: a page with five different script carriers must produce zero
      executable nodes. Reviewed as a security surface.
      — `no_carrier_survives_the_fixture`

### B4. Asset policy and downloader

- [x] B4.1 `AssetPolicy::want` and `reason`: same registrable domain, extension skip set,
      `data:`/fragment, `--keep-media`, `--skip-ext`, `--all-asset-hosts`.
      — `a_third_party_image_is_left_remote`, `a_pdf_is_not_downloaded`,
      `keep_media_downloads_the_pdf`
- [x] B4.2 Downloader with `get_with_cap`: `Content-Length` pre-check, over-cap body discarded,
      no partial file.
      — `an_over_cap_asset_is_not_written` and `a_lying_content_length_is_still_capped`
- [x] B4.3 Retry classification: 403/408/425/429/5xx/transport retried; 404/401/410 and a cancelled
      context not; backoff 500 ms/1 s/2 s.
      — `a_404_is_not_retried` and `a_429_is_retried`
- [x] B4.4 Send `User-Agent` and `Referer`; the fixture server asserts both.
      — `the_referer_and_user_agent_are_sent`
- [x] B4.5 CSS-as-asset: detect by type or `.css`, rewrite, enqueue discovered fonts.
      — `a_stylesheet_enqueues_its_font`

### B5. Frontier and state

- [x] B5.1 Seen/visited/pending sets; page and asset pending items; `offer_page`, `offer_asset`,
      `mark_*`, `take_*`, `pending_count`.
      — `a_page_is_offered_once` and `an_asset_is_offered_once`
- [x] B5.2 A failed page stays pending; a robots-skipped page is marked done.
      — `a_failed_page_is_retried` and `a_robots_skipped_page_is_done`
- [x] B5.3 `state.json` round-trip with pages and assets; atomic temp+rename; missing = fresh;
      corrupt = warning; version > 1 = warning + fresh.
      — `state_round_trips`, `a_corrupt_state_file_is_not_fatal`,
      `a_future_version_does_not_resume`
- [x] B5.4 `--force` deletes the host tree; `--refresh` ignores visited but keeps files;
      `--no-resume` neither loads nor saves.
      — `force_starts_clean` and `refresh_keeps_unrelated_files`

### B6. Render options and page sources

- [x] B6.1 `ferret-fetch::browser::session`: add `RenderOptions { timeout, settle, scroll,
      allow_downloads }` and a richer `PageContent { final_url, html, status, content_type,
      doctype }`.
      — `cargo test -p ferret-fetch`; `a_render_options_default_is_unchanged`
- [x] B6.2 Restore the doctype: read `document.doctype` parts and rebuild the source form; reject a
      name/identifier that could break the token.
      — `a_doctype_is_restored` (unit over the builder)
- [x] B6.3 Non-HTML detection: watch the first `Document` response's MIME; return
      `RenderError::NotHtml` for a non-HTML main document.
      — `a_pdf_navigation_is_not_html` (unit over the classifier; live path manual)
- [x] B6.4 Deny downloads once per session (`Browser.setDownloadBehavior(Deny)`), best effort.
      — `the_deny_downloads_call_is_made` (fake/compiled guard)
- [x] B6.5 Optional auto-scroll script, budgeted from the render timeout, with the
      "real scroller + stall limit" rule.
      — `the_scroll_budget_is_bounded`
- [x] B6.6 Fill `raw_html` in `ferret-fetch`'s browser rung; the HTTP rung already does.
      — `a_browser_fetch_exposes_raw_html` (unit path or existing live test)
- [x] B6.7 `ferret-clone/src/render.rs`: `PageSource` trait, `BrowserPageSource` (one shared session,
      pooled pages, `HttpPageSource`, `FixturePageSource`.
      — `the_fixture_source_feeds_the_same_rewrite_pipeline`
- [x] B6.8 `--no-render` selects HTTP; the default selects browser and fails before the first page
      when no managed browser is installed.
      — `a_missing_browser_fails_before_the_first_page`

### B7. Sitemap

- [x] B7.1 `quick-xml` parse of `urlset` and `sitemapindex`; collect `<loc>`.
      — `a_urlset_is_read` and `a_sitemap_index_is_read`
- [x] B7.2 One level of index recursion, seen set, 20-second deadline, 1 MiB cap; a malformed
      sitemap is a log line.
      — `a_sitemap_index_is_followed_once` and `a_malformed_sitemap_is_harmless`
- [x] B7.3 Seed from robots `Sitemap:` plus `/sitemap.xml`; normalise, scope-check, offer at depth 1.
      — `a_sitemap_seeds_only_in_scope_pages`

### B8. Single-threaded cloner

- [x] B8.1 `CloneConfig` and defaults; `RunResult` with counters and failures.
      — `the_defaults_match_the_spec`
- [x] B8.2 Sequential loop: seed, take page, robots, crawl delay, render, rewrite, write, mark
      visited, process its assets, offer its pages, save state.
      — `a_fixture_site_clones_in_order`
- [x] B8.3 Page budget and depth are checked at offer time, not after render.
      — `the_page_budget_stops_enqueuing` and `depth_is_measured_from_the_seed`
- [x] B8.4 `NotHtml` reroutes to the asset policy; a wanted asset is downloaded, an unwanted one is
      left remote.
      — `a_pdf_link_is_left_on_the_live_web`
- [x] B8.5 Resolve base: `<base>`, else final URL when in scope, else enqueued URL; write under the
      enqueued URL's path.
      — `an_apex_to_www_redirect_does_not_end_the_crawl`
- [x] B8.6 Write pages with content-hash dedup (hard link, fallback write); a write error is
      recorded and the page stays pending.
      — `identical_pages_share_an_inode`
- [x] B8.7 SSRF literal guard at offer and resolved guard before the request; a private address is
      refused.
      — `a_private_address_is_refused`
- [x] B8.8 `ferret clone` CLI flags and stderr progress/summary; stdout stays empty.
      — `cargo run -q -p ferret-cli -- clone --help`

### B9. Slice-B proof

- [x] B9.1 Local fixture site: root page with a script, a stylesheet, a font, an image, a query
      variant, an out-of-scope link, a `.pdf` link, and a 404 asset.
- [x] B9.2 Clone it with `--no-render`; assert written pages, assets, rewrites, skip counts, state
      file, and no script.
      — `ferret-clone/tests/clone_fixture.rs::clone_the_fixture_site`
- [x] B9.3 Clone it twice: the second run skips visited pages; a corrupt state file does not abort.
      — `clone_fixture.rs::a_second_run_skips_visited_pages`
- [x] B9.4 `cargo test -p ferret-clone`

**Gate B:** security review of `urlmap` and `sanitize`; fixture site clones correctly; no script or
path escape survives; assets follow policy; `--no-render` is proven offline.

**Status:** B1–B9 are implemented and pass offline, including the browser session's render options,
doctype restoration, non-HTML detection, download denial and bounded scroll. The browser path still
needs a live run to confirm the CDP events behave as expected; the HTTP source and the fixture source
prove the post-render pipeline offline.

---

## Slice C — it scales (`ferret clone` on a real site)

### C1. Coordinator

- [x] C1.1 Replace the sequential loop with the two-`JoinSet` coordinator; page and asset worker
      limits; deterministic counter updates.
      — `the_coordinator_drains_both_sets`
- [x] C1.2 Discovery from a completed page is applied to the frontier immediately; a completed asset
      can enqueue a CSS font.
      — `a_css_font_is_discovered_from_a_completed_asset`
- [x] C1.3 `max_pages` stops taking pages but keeps draining assets; a page budget already spent is
      not refunded.
      — `the_budget_stops_pages_not_assets`
- [x] C1.4 Cancellation: stop taking work, abort in-flight tasks, save state, report unfinished work.
      — `an_interrupted_run_saves_pending_work`
- [x] C1.5 Worker failure isolation: one page/asset error never aborts the run.
      — `a_broken_asset_does_not_abort_the_page`
- [x] C1.6 Counters: pages, page paths, linked pages, assets, skipped, page errors, asset errors,
      robots skipped; failures capped at 100 with kind/url/referer/reason.
      — `the_counters_match_the_written_files`

### C2. Resume, refresh, force

- [x] C2.1 Resume from `state.json`: skip visited pages, re-queue pending pages and assets.
      — `an_interrupted_run_resumes_without_refetching`
- [x] C2.2 `--refresh` re-renders every page in place, keeps unrelated files.
      — `refresh_overwrites_in_place`
- [x] C2.3 `--force` deletes the host tree first; the state file is not read.
      — `force_starts_clean`
- [x] C2.4 `--no-resume` does not read or write state; a second run repeats the work.
      — `no_resume_starts_from_the_seed`

### C3. End-to-end offline loop

- [x] C3.1 `ferret-pack/tests/offline_loop.rs`: fixture site → clone (`--no-render`) → pack → open
      archive handler → assert `/` redirect, every page and asset, the query variant, and a 404.
      — `clone_pack_open_round_trip`
- [x] C3.2 Pack the clone twice; assert byte-identical archives.
      — `pack_is_deterministic`
- [x] C3.3 Serve the mirror directory through the directory handler; same paths plus state 404.
      — `serve_the_directory`
- [x] C3.4 `cargo test -p ferret-pack --test offline_loop`

### C4. Docs

- [x] C4.1 `docs/spec/clone.md`: scope, render, rewrite, sanitize, asset policy, path map, resume,
      failures, case-safe paths, the page pool, and the redirect-hop SSRF limitation.
- [x] C4.2 `docs/spec/pack.md`: layout, determinism, metadata, main page, compression, refusals,
      favicon, incremental cache, the binary format and the private Tantivy index.
- [x] C4.3 `docs/spec/open.md`: archive vs directory, main-page redirect, reserved state, loopback,
      difference from `ferret serve`.
- [x] C4.4 `docs/spec/README.md` table and `openspec/config.yaml` stage ledger.
      — README table and ledger updated.
- [x] C4.5 `docs/protocol.md` unchanged: the eight tools did not move.

### C5. Close-out

- [x] C5.1 `cargo test --workspace` — snapshot regression stays green.
- [x] C5.2 `RUSTFLAGS="-D warnings" cargo clippy --workspace --all-targets`
- [x] C5.3 `openspec validate m11-clone-pack-open --strict`
- [x] C5.4 Manual, live: clone one real static site with the managed browser, inspect a few pages,
      pack it, open it, and record page/asset/error counts and any visual differences.
- [x] C5.5 Manual: open the packed archive in a Kiwix-class reader and record the result.
- [x] C5.6 Fill in the change's `Outcome`: what shipped, what was measured, what remains.

**Gate C:** live crawl recorded; workspace tests and clippy clean; specs match the code; limitations
written down.

**Status:** all C tasks are implemented. The coordinator runs page and asset jobs concurrently through
two `JoinSet`s, and cancellation aborts in-flight jobs before the state save. C5.4: `example.com` was
cloned with the system Chromium (via `FERRET_BROWSER_PATH`) and `--max-pages 1`; the saved page has
one doctype and no script. C5.5: the resulting ZIM was read back by kage's Go ZIM reader, by `ferret open`, and by
`kiwix-serve` 3.5.0 (libzim 8.2.1) extracted into `/tmp/kiwix-root`; `/content/example/index.html`
returned 200.

---

## D. Self-contained binary

- [x] D1 `ferret-pack/src/binary.rs`: `FERROFF1` + length + magic trailer, `assemble`, atomic build,
      0755 on Unix, `embedded_from` for a file and `embedded` for the running executable.
      — `an_archive_can_be_found_at_the_tail`, `a_plain_executable_is_not_packed`,
      `a_zero_length_archive_is_refused`, `a_trailer_inside_the_base_is_not_mistaken_for_the_real_one`
- [x] D2 `ferret pack --format zim|binary`, `--base`, default output name, unknown-format refusal.
      — `pack_binary_appends_the_archive_and_the_viewer_can_find_it`
- [x] D3 startup hook before clap: a packed binary serves its archive and ignores CLI arguments.
      — manual `timeout 4 <packed>/viewer` prints the embedded viewer URL; documented in `open.md`
- [x] D4 docs: `pack.md` trailer section, `open.md` embedded section, README example.
- [x] D5 `cargo test -p ferret-pack`, `cargo test -p ferret-cli --test offline_commands`
- [x] D9 `Writer::set_compress` plus a content-addressed `<out>.ferretcache`; `--incremental`; stats.
      — `an_incremental_pack_reuses_compressed_clusters`
- [x] D10 docs for the cache sidecar and its failure semantics.
- [x] D11 XZ cluster read support (`xz2`), with a codec round-trip.
      — `an_xz_cluster_decodes`
- [x] D12 Private Tantivy index (route C): build over HTML titles/body, zip to `X/ferret/tantivy`,
      `ferret pack --index`, `/search?q=` in `ferret open`, 404/400 refusals.
      — `an_index_round_trips_through_zip`, `the_search_route_returns_json_when_an_index_exists`,
      `pack_index_builds_a_searchable_private_index`
- [x] D13 Docs: private index vs Kiwix Xapian, `--index`, `/search`, determinism trade-off.
- [x] D14 Page pool: reuse up to eight pages, reset each to `about:blank`, close the pool at session
      end; a page that cannot reset is dropped.
      — browser-session pins and a live clone run
- [x] D15 Charset normalisation: rewrite stale `<meta charset>` / `Content-Type` declarations to
      UTF-8 and insert one when missing.
      — `a_source_charset_is_rewritten_to_utf8`, `a_page_without_a_charset_gets_one`
- [x] D16 Render options: `--settle`, `--render-timeout`, `--scroll`; browser options
      `--chrome`, `--headful`, `--control-url`, `--browser-pages`.
      — live Chromium clone with `--chrome`, `--scroll`, `--settle`, `--render-timeout`
- [x] D17 Legacy-page options: `--keep-noscript` unwraps fallback content, `--mobile` adds a viewport
      and a small readable-layout stylesheet.
      — `keep_noscript_unwraps_its_content`, `mobile_readable_adds_a_viewport_and_stylesheet`
- [x] D18 CSP allows rewritten local frames and objects (`frame-src 'self'`, `object-src 'self'`).
      — `the_saved_page_carries_a_csp_that_allows_local_frames`
- [x] D19 Config correctness and reporting: `--max-asset-mb` falls back to
      `clone_max_asset_bytes`; stats carry `page_paths` and `pages_linked`; pages discovered over the
      page budget are pending in `state.json`.
      — `a_page_over_the_budget_is_kept_for_the_next_run`
- [x] D20 `--reserved` on clone/pack/open; PE binary output gets an `.exe` suffix.
      — `a_windows_image_gets_one_exe_suffix`
- [x] D21 Obstruction overlays: render-time `#ferret-overlays` CSS plus a curated sanitizer list for
      consent, age-gate, newsletter, chat and smart-banner markup; body/html scroll lock released;
      `--keep-overlays` opts out.
      — `a_known_consent_overlay_is_removed_and_scroll_is_released`,
      `a_functional_dialog_is_kept_when_overlays_are_removed`, `keep_overlays_preserves_the_markup`,
      `a_caller_selector_is_hidden_but_not_removed`

## Not in this change

- The standard Xapian ZIM index. The private Tantivy index is included; no desktop bundles.
- A `clone` MCP tool or REST route; the eight-tool contract is untouched.

## Outcome

`ferret clone`, `ferret pack` and `ferret open` ship on the CLI. The clone writes a script-free mirror
with local assets, a typed resume frontier, concurrent page/asset jobs, case-safe paths, pooled browser
pages, known consent/obstruction overlay removal (with a summary count) and Ctrl-C state saving. Pack writes a deterministic ZIM, optionally with a self-contained
binary trailer, a mirror favicon, an incremental compression cache and a private Tantivy index. Open
serves an archive or a directory, redirects `/` to the main page, and answers `/search?q=` when the
private index is present.

Measured on this host:

- `example.com` cloned with system Chromium 157 (`--chrome` / `--scroll` / `--settle` /
  `--render-timeout`) and `--mobile`: 1 page, 0 assets, 0 errors, one doctype, no `<script>`, a UTF-8
  charset declaration, a viewport, and `frame-src 'self'`.
- A local fixture cloned with the browser source rendered JavaScript before stripping it; page reuse
  was exercised by a second navigation.
- A local browser probe confirmed the render-time `#ferret-overlays` style exists before the snapshot;
  the saved MkDocs-style consent markup and its `body` scroll lock were removed end to end.
- The live ZIM packed to 12 entries / 2,542 bytes and was read by kage's Go ZIM reader, by `ferret
  open` (`/` → 302), and by `kiwix-serve` 3.5.0 / libzim 8.2.1 (`/content/example/index.html` → 200).
- `ferret pack --format binary` produced a runnable artifact that printed its embedded-viewer URL.
- `--index` produced `X/ferret/tantivy`; `ferret open` returned JSON results for `/search?q=mini`.
- `--incremental` reported reused clusters on the second pack and kept the archive byte-identical.
- `cargo test --workspace`, clippy with `-D warnings`, `cargo fmt --check` and
  `openspec validate --strict` pass.

Not covered: the standard Xapian ZIM index, desktop app bundles (deliberately dropped), `appimagetool`,
and ZIM full-text search in Kiwix. The browser page pool is configurable with `--browser-pages`.
`ferret serve` remains the REST daemon; the mirror preview is `ferret open`.
