# Proposal — m15: the fetch view (sections, boundary cuts, cache-only, PDFs)

## Why

`fetch` reads a page and returns all of it. Four things a caller routinely needs are missing:

- **one section** of a long docs page, instead of the whole body;
- a **boundary-respecting cut** rather than a hard character slice that ends mid-sentence;
- **cache-only** reads for a caller that must not dial (tests, offline work, rate limits);
- **PDF text**, which today is served as lossy bytes because `application/pdf` is not HTML.

The reference implements all four; the port's ladder stops at the HTML branches.

## What Changes

- `section` + `section_index` return the section under a markdown heading; a missing section
  empties the body and sets `metadata.section_matched: false` instead of returning the page.
- `max_content_chars` cuts at a paragraph or heading boundary in the last 30% of the head.
- `mode: cache` serves `url_cache` only; a miss is `cache_miss` (a machine failure, never cached
  as a page failure).
- `mode: stealth` is refused with a reason: this build's managed browser has no fingerprint
  hardening.
- A PDF is detected by content type or `%PDF` magic and returned as extracted text; an unreadable
  PDF falls back to bytes rather than failing the read.
- `metadata.section_matched` is a new optional field; absent unless a section was asked for.

## What is NOT covered

- **Browser interaction** (click/type/screenshot) and authenticated sessions.
- **Stealth browser.** Refused, not approximated.
- **OCR for scanned PDFs.** No text layer means the byte fallback.

## Accountability

- **Snapshot regression**: unchanged; `section_matched` is optional and absent in every capture.
- **Unit tests**: section matching/extraction, smart truncation, the view application, and the
  cache-only miss.
- **Integration tests**: a loopback server serving a generated PDF (text and unreadable cases).
