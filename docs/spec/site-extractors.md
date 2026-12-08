# Site extractors

Some pages are not articles. A GitHub blob is a file, a Stack Exchange question is an accepted answer
and a vote-ordered remainder, a watch page is a player whose record lives in inline JSON. Readability
finds the largest text block, which on those pages is the frame around the content.

A site extractor is a **scoped replacement for the body pass**, chosen by host, path and markup
together. It never adds a tool, never calls a model, never issues a second request, and never invents a
field. This document is the contract; the code is `crates/ferret-fetch/src/site/`.

## 1. Where it runs

```
fetch / extract / crawl  →  extract::extract(html, url)
                              ├─ site::extract(html, url)        ← hit: title, markdown, links, images
                              └─ readability → markdown          ← miss: unchanged from before
```

* A **hit** replaces the page's `title`, `markdown`, and the region `links` and `images` are collected
  from. Nothing else: `metadata` still comes from the document's own `<meta>`/JSON-LD, because a site
  shape is about the body and the head is not shaped by the site.
* A **miss** leaves the generic path exactly as it was. That is the answer for a redesign, a login
  wall, a 404, or a host this build does not know.
* A **block** (a challenge or robot-check body on a known site) is reported by `extract mode=site` as
  an `error` sentence naming the site. The body pipeline still falls through to readability — a fetch
  has to answer something — but `extractor` is absent, so no caller can mistake the result for the
  site's shape.

`extractor` on `fetch`'s payload names the pass that produced `markdown`: absent for readability,
`site:<name>` for a hit. It is an optional field and adding it is a compatible protocol change.

## 2. The registry

First match wins, in this order:

| # | extractor | matches | reads |
|---|---|---|---|
| 1 | `github` | `github.com` (exact), path `/o/r/issues/N`, `/o/r/pull/N`, `/o/r/blob/…`, `/o/r` | title, state, labels, issue body and comments; a blob as fenced code; a repository landing page's README |
| 2 | `stackexchange` | `stackoverflow.com`, `stackexchange.com`, `askubuntu.com`, `superuser.com`, `serverfault.com`, `mathoverflow.net`, `stackapps.com`, or a subdomain of one | question, votes, tags, answers accepted-first then by votes |
| 3 | `mdn` | `developer.mozilla.org` (exact) | the article, with the nav, sidebar, breadcrumbs, TOC and footer dropped |
| 4 | `docusaurus` | markup: `docs-sidebar`, `data-docusaurus-page`, `docusaurus` | `.markdown`, `article`, `main` |
| 5 | `mkdocs` | markup: `md-content` | `.md-content`, `article[role=main]` |
| 6 | `sphinx` | markup: `class="document"`, `sphinxsidebar`, `rst-content` | `.document`, `.body`, `div[role=main]` |
| 7 | `gitbook` | markup: `page-body`, `gitbook` | `.page-body`, `article`, `main` |
| 8 | `reddit` | `reddit.com`, `redd.it`, or a subdomain | the server-rendered thread: post body, score, ratio, comments by score |
| 9 | `youtube` | `youtube.com`/`m.`/`music.` with `/watch?v=`, or `youtu.be/<id>` | `ytInitialPlayerResponse` / `ytInitialData`: title, channel, duration, views, description, chapters, caption tracks |
| 10 | `amazon` | the storefront list (`amazon.com`, `amazon.co.uk`, …), `amzn.to`, `a.co` | title, byline, price, rating, review count, availability, bullets |

The documentation profiles come after GitHub because a project's documentation can be any of them and
GitHub's shapes are path-scoped: a `github.com` page that is not one of the four declines and falls
through, which is what makes the order safe.

## 3. Host matching

* **Exact** where the site is one host: `github.com`, `developer.mozilla.org`.
* **Exact-or-subdomain** on the *parsed host*: `math.stackexchange.com` matches `stackexchange.com`;
  `stackoverflow.com.evil.example` and `notstackoverflow.com` do not.
* **Explicit list** where the site is many domains: Amazon's storefronts, with an optional `www.` or
  `smile.` prefix. A `contains("amazon")` test would match `amazon.com.example.net`.
* **Markup-only** for the documentation generators, because they are deployed on thousands of hosts.

A substring test over the whole URL is never used. `https://github.com.o.example/…` is a different
site from `https://github.com/…`, and an extractor that cannot tell them apart is a phishing aid.

## 4. Shapes

Each hit carries `title`, `markdown`, `content_html` and a `record`. `record` is the site's own
structured answer, surfaced by `extract mode=site` as `data.record`:

| extractor | record |
|---|---|
| github | `{kind: issue\|pull_request\|blob\|repository, number?, state?, labels?, comment_count?, body?, filename?, language?, lines?, truncated?, repository?, description?, stars?}` |
| stackexchange | `{kind: "question", votes, tags[], answer_count, accepted, answers[{accepted, votes, body}]}` |
| docs | `{kind: "documentation", framework, headings, code_blocks}` |
| reddit | `{kind: "thread", subreddit, author, score, upvote_ratio, posted_at, comments[{author, score, body}]}` |
| youtube | `{kind: "video", video_id, channel, duration, duration_seconds, view_count, posted_at, playability_status, chapters[{start, title}], caption_tracks[{language_code, kind, name, base_url}], transcript: []}` |
| amazon | `{kind: "product", title, byline, price, rating, review_count, availability, bullets[]}` |

Markdown conventions, shared so two extractors cannot disagree about the same tool's output:

* the body starts with `# <title>`;
* one metadata line follows — `Issue #42 | Open | Labels: bug` — because a reader needs the state
  before the prose;
* comment-style bodies add `## Comments` / `### …` per item, ordered as the site orders them;
* code is always fenced with its language: a bare fence reads to a model as prose.

`content_html` is the region the markdown came from, and the **only** source of `links` and `images`
for a hit. A blob or a video has no region and therefore no links, rather than the document's header
navigation — a caller following 40 chrome links is worse off than one following none.

## 5. Block detection

Reddit and Amazon answer a flagged client with a small page and a 200. Reading it as content produces
a confident summary of a block page, so both match a short list of phrases against the **top** of the
body (10 KB for Reddit, 20 KB for Amazon — block bodies are banners, and scanning megabytes of
legitimate HTML is waste):

| site | phrases |
|---|---|
| reddit | `blocked by network security`, `whoa there, partner`, `our cdn was unable to reach our servers`, `access to this page has been denied`, `you've been blocked` |
| amazon | `enter the characters you see below`, `sorry, we just need to make sure you're not a robot`, `to discuss automated access to amazon data` |

GitHub, Stack Exchange and YouTube use their own markers instead (`#captcha`, `form[action*=validateCaptcha]`,
a consent wall without a player payload) and produce the same `Blocked` outcome.

A block is not a miss. The two say different things to a caller: a miss means "not a site I know, read
it generically", a block means "the site refused, and the same request will be refused again".

## 6. What this does not do

* **No second request.** The GitHub raw-file fallback the reference performs is absent: a fetch that
  quietly issues another request to another host is a fetch whose egress, cache and SSRF story the
  caller can no longer reason about. A truncated blob says `truncated: true` and stops.
* **No transcript.** `caption_tracks` names the tracks and their URLs; fetching `timedtext` is a
  separate request and this layer makes none. `transcript` is present and empty, so a caller reading
  the shape does not conclude the video has none.
* **No comment trees.** Reddit replies are flattened and ordered by score; depth is not carried.
* **No modern-Reddit JSON API.** The rendered client is a JavaScript application whose HTML has no
  thread; on `www.reddit.com` this extractor usually declines, and the browser rung is the way to get
  the body.
* **No model, no heuristics over prose.** Every field comes from an element or a JSON key. A page
  without the element yields a record without the field.
* **No plugin registration.** The list is compiled in. A runtime registry is a different feature
  (plugins), with its own trust story.

## 7. Acceptance

Pinned by the 28 tests in `crates/ferret-fetch/src/site/tests.rs`:

| rule | test |
|---|---|
| a GitHub issue becomes title, state, labels, body, comments | `a_github_issue_becomes_its_title_state_labels_body_and_comments` |
| a blob prefers the embedded payload, then the cells | `a_github_blob_is_read_from_the_embedded_payload_as_fenced_code`, `an_old_github_blob_falls_back_to_its_code_cells` |
| a repository page reads its README, not its file tree | `a_repository_landing_page_reads_its_readme_and_not_its_file_tree` |
| other GitHub tabs decline | `a_github_tab_that_is_not_one_of_the_four_shapes_declines` |
| lookalike hosts never match | `a_lookalike_host_is_not_github`, `a_stack_exchange_network_site_is_matched_by_suffix_not_by_contains`, `amazon_matches_its_storefronts_exactly` |
| the accepted answer is first even with fewer votes | `stack_exchange_puts_the_accepted_answer_first_even_with_fewer_votes` |
| MDN and the four generators scope to the article | `mdn_reads_the_article_and_drops_the_frame`, `a_docusaurus_site_is_detected_by_its_markup_on_any_host`, `mkdocs_sphinx_and_gitbook_are_detected_from_their_own_markers` |
| a block page is refused, not summarised | `a_reddit_block_page_is_refused_rather_than_summarised`, `an_amazon_robot_check_page_is_refused` |
| comments are ordered by score | `a_reddit_thread_is_read_with_its_comments_by_score` |
| only safe caption URLs survive; no transcript is fetched | `a_youtube_watch_page_yields_its_record_chapters_and_only_safe_caption_tracks` |
| an unplayable video reports its status and no chapters | `an_unplayable_video_keeps_the_record_and_reports_no_chapters` |
| the page reader sets `site:<name>` and scopes links | `the_page_reader_uses_the_site_shape_and_says_which_one` |
| a miss leaves the general path untouched | `the_page_reader_falls_back_to_readability_and_leaves_the_marker_absent` |
| `mode=site` answers the record and refuses by name | `extract_mode_site_answers_the_record_and_refuses_honestly` |
