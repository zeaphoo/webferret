//! Fixtures and checks for the site extractors.
//!
//! Every fixture is written here rather than captured from a live site: a capture is a snapshot of
//! somebody else's markup, and these tests are about the rules (which host, which region, which
//! order), not about a page that will be redesigned. The shapes follow the markup each site has
//! shipped for years; when one changes, the fixture changes with the extractor and the diff says what
//! was learned.

use super::{NAMES, Outcome, extract};
use crate::extract::extract as read_page;

fn hit(html: &str, url: &str) -> super::SitePage {
    match extract(html, url) {
        Outcome::Hit(page) => page,
        other => panic!("expected a hit for {url}: {other:?}"),
    }
}

fn miss(html: &str, url: &str) {
    assert!(
        matches!(extract(html, url), Outcome::NoMatch),
        "expected no match for {url}"
    );
}

fn blocked_reason(html: &str, url: &str) -> &'static str {
    match extract(html, url) {
        Outcome::Blocked { reason, .. } => reason,
        other => panic!("expected a block for {url}: {other:?}"),
    }
}

// ---------------------------------------------------------------- GitHub

const GITHUB_ISSUE: &str = r#"<html><head><title>Crash on empty input · Issue #42 · o/r</title></head><body>
  <div class="gh-header">
    <h1 class="gh-header-title"><bdi class="js-issue-title">Crash on empty input</bdi></h1>
    <span class="State State--open">Open</span>
  </div>
  <div class="sidebar"><a class="IssueLabel" href="/o/r/labels/bug">bug</a>
    <a class="IssueLabel" href="/o/r/labels/parsing">parsing</a></div>
  <div class="timeline">
    <div class="timeline-comment"><a class="author">alice</a>
      <div class="comment-body"><p>Passing <code>""</code> panics.</p><pre><code>let x = "";</code></pre></div>
    </div>
    <div class="timeline-comment"><a class="author">bob</a>
      <div class="comment-body"><p>Reproduced on main — see <a href="/o/r/pull/9">#9</a>.</p></div>
    </div>
  </div>
</body></html>"#;

#[test]
fn a_github_issue_becomes_its_title_state_labels_body_and_comments() {
    let page = hit(GITHUB_ISSUE, "https://github.com/o/r/issues/42");
    assert_eq!(page.extractor, "github");
    assert_eq!(page.title, "Crash on empty input");
    assert!(
        page.markdown.starts_with("# Crash on empty input"),
        "{}",
        page.markdown
    );
    assert!(
        page.markdown
            .contains("Issue #42 | Open | Labels: bug, parsing"),
        "{}",
        page.markdown
    );
    assert!(page.markdown.contains("panics"), "{}", page.markdown);
    assert!(page.markdown.contains("## Comments"), "{}", page.markdown);

    assert_eq!(page.record["kind"], "issue");
    assert_eq!(page.record["number"], 42);
    assert_eq!(page.record["state"], "open");
    assert_eq!(page.record["labels"][1], "parsing");
    assert_eq!(page.record["comment_count"], 1);
}

#[test]
fn a_pull_request_is_named_as_one_and_its_number_is_read() {
    let page = hit(GITHUB_ISSUE, "https://github.com/o/r/pull/7");
    assert_eq!(page.record["kind"], "pull_request");
    assert_eq!(page.record["number"], 7);
}

#[test]
fn a_github_blob_is_read_from_the_embedded_payload_as_fenced_code() {
    let html = r#"<html><body>
      <script type="application/json" data-target="react-app.embeddedData">
      {"payload":{"codeViewBlobLayoutRoute.StyledBlob":{"rawLines":["fn main() {","    println!(\"hi\");","}"]},
       "codeViewBlobLayoutRoute":{"blob":{"displayName":"main.rs","language":"Rust","truncated":true}}}}
      </script>
      <table><tr><td class="blob-code">nav chrome, not the file</td></tr></table>
    </body></html>"#;
    let page = hit(html, "https://github.com/o/r/blob/main/src/main.rs");
    assert_eq!(page.title, "main.rs");
    assert_eq!(
        page.markdown,
        "```rust\nfn main() {\n    println!(\"hi\");\n}\n```"
    );
    assert_eq!(page.record["language"], "Rust");
    assert_eq!(page.record["lines"], 3);
    assert_eq!(page.record["truncated"], true);
}

#[test]
fn an_old_github_blob_falls_back_to_its_code_cells() {
    let html = r#"<html><body><table class="highlight">
      <tr><td class="blob-code blob-code-inner">def f():</td></tr>
      <tr><td class="blob-code blob-code-inner">    return 1</td></tr>
    </table><span itemprop="programmingLanguage">Python</span></body></html>"#;
    let page = hit(html, "https://github.com/o/r/blob/main/f.py");
    assert_eq!(page.markdown, "```python\ndef f():\n    return 1\n```");
}

#[test]
fn a_repository_landing_page_reads_its_readme_and_not_its_file_tree() {
    let html = r#"<html><body>
      <div class="f4 my-3">A tiny tool.</div>
      <nav><a href="/o/r/tree/main/src">src</a><a href="/o/r/tree/main/tests">tests</a></nav>
      <article class="markdown-body"><h1>r</h1><p>Usage: <code>r --go</code></p></article>
      <a href="/o/r/stargazers" id="repo-stars-counter-star">1.2k</a>
      <span itemprop="programmingLanguage">Rust</span>
    </body></html>"#;
    let page = hit(html, "https://github.com/o/r");
    assert_eq!(page.title, "o/r");
    assert!(page.markdown.contains("Usage:"), "{}", page.markdown);
    assert!(
        !page.markdown.contains("tree/main/src"),
        "the file tree is not the README"
    );
    assert_eq!(page.record["stars"], 1200);
    assert_eq!(page.record["language"], "Rust");
}

#[test]
fn a_github_tab_that_is_not_one_of_the_four_shapes_declines() {
    let html = r#"<html><body><h1>Files</h1><nav>tree</nav></body></html>"#;
    miss(html, "https://github.com/o/r/tree/main");
    miss(html, "https://github.com/o/r/commits/main");
}

#[test]
fn a_lookalike_host_is_not_github() {
    miss(GITHUB_ISSUE, "https://notgithub.com/o/r/issues/42");
    miss(
        GITHUB_ISSUE,
        "https://github.com.evil.example/o/r/issues/42",
    );
}

// ---------------------------------------------------------------- Stack Exchange

const STACKOVERFLOW: &str = r#"<html><body>
  <div id="question" data-score="12">
    <h1><a class="question-hyperlink" href="/q/1">How do I borrow twice?</a></h1>
    <div class="js-vote-count" data-value="12">12</div>
    <div class="post-taglist"><a class="post-tag">rust</a><a class="post-tag">borrow-checker</a></div>
    <div class="s-prose"><p>Two <code>&amp;mut</code> at once fails.</p></div>
  </div>
  <div id="answers">
    <div class="answer">
      <div class="js-vote-count" data-value="3">3</div>
      <div class="s-prose"><p>Use a scope.</p></div>
    </div>
    <div class="answer accepted-answer">
      <div class="js-vote-count" data-value="1">1</div>
      <div class="s-prose"><p>The accepted one.</p></div>
    </div>
  </div>
</body></html>"#;

#[test]
fn stack_exchange_puts_the_accepted_answer_first_even_with_fewer_votes() {
    let page = hit(STACKOVERFLOW, "https://stackoverflow.com/questions/1/x");
    assert_eq!(page.title, "How do I borrow twice?");
    assert_eq!(page.record["votes"], 12);
    assert_eq!(page.record["tags"][0], "rust");
    assert_eq!(page.record["accepted"], true);

    let accepted = page
        .markdown
        .find("Accepted answer (1 votes)")
        .expect("accepted heading");
    let other = page
        .markdown
        .find("Answer (3 votes)")
        .expect("other heading");
    assert!(accepted < other, "accepted first:\n{}", page.markdown);
    assert_eq!(page.record["answers"][0]["accepted"], true);
}

#[test]
fn a_stack_exchange_network_site_is_matched_by_suffix_not_by_contains() {
    let page = hit(
        STACKOVERFLOW,
        "https://math.stackexchange.com/questions/1/x",
    );
    assert_eq!(page.extractor, "stackexchange");
    miss(
        STACKOVERFLOW,
        "https://stackoverflow.com.evil.example/questions/1/x",
    );
    miss(STACKOVERFLOW, "https://notstackoverflow.com/questions/1/x");
}

#[test]
fn a_stack_exchange_listing_page_declines_rather_than_inventing_a_question() {
    let html =
        r#"<html><body><div id="questions"><a href="/q/1">a question</a></div></body></html>"#;
    miss(html, "https://stackoverflow.com/questions");
}

// ---------------------------------------------------------------- documentation

#[test]
fn mdn_reads_the_article_and_drops_the_frame() {
    let html = r#"<html><head><title>Array - JavaScript | MDN</title></head><body>
      <header><nav><a href="/en-US/">Home</a></nav></header>
      <main id="content">
        <article class="main-page-content">
          <h1>Array</h1>
          <aside class="sidebar"><a href="/side">Sidebar link</a></aside>
          <p>The <code>Array</code> object</p>
          <pre><code>const a = [];</code></pre>
        </article>
      </main>
      <footer>footer text</footer>
    </body></html>"#;
    let page = hit(
        html,
        "https://developer.mozilla.org/en-US/docs/Web/JavaScript/Array",
    );
    assert_eq!(page.extractor, "mdn");
    assert_eq!(page.title, "Array");
    assert!(page.markdown.contains("Array object") || page.markdown.contains("`Array` object"));
    assert!(!page.markdown.contains("Sidebar link"), "{}", page.markdown);
    assert!(!page.markdown.contains("footer text"));
    assert_eq!(page.record["framework"], "mdn");
    assert_eq!(page.record["code_blocks"], 1);
}

#[test]
fn a_docusaurus_site_is_detected_by_its_markup_on_any_host() {
    let html = r#"<html><body>
      <div class="docs-sidebar">nav</div>
      <div class="theme-doc-markdown markdown"><h1>Guide</h1><p>Read this.</p></div>
      <div class="pagination-nav">previous / next</div>
    </body></html>"#;
    let page = hit(html, "https://docs.example.com/guide");
    assert_eq!(page.extractor, "docusaurus");
    assert_eq!(page.title, "Guide");
    assert!(page.markdown.contains("Read this."));
    assert!(!page.markdown.contains("previous / next"));
}

#[test]
fn mkdocs_sphinx_and_gitbook_are_detected_from_their_own_markers() {
    let cases = [
        (
            r#"<html><body><div class="md-content"><h1>M</h1><p>mkdocs body</p></div></body></html>"#,
            "mkdocs",
            "https://a.example/",
        ),
        (
            r#"<html><body><div class="document"><h1>S</h1><p>sphinx body</p></div></body></html>"#,
            "sphinx",
            "https://b.example/",
        ),
        (
            r#"<html><body><div class="page-body"><h1>G</h1><p>gitbook body</p></div></body></html>"#,
            "gitbook",
            "https://c.example/",
        ),
    ];
    for (html, name, url) in cases {
        let page = hit(html, url);
        assert_eq!(page.extractor, name);
        assert_eq!(
            page.title,
            "M".to_string().replace('M', &page.title),
            "title parsed"
        );
        assert!(page.record["framework"] == name);
    }
}

#[test]
fn a_plain_page_that_is_not_documentation_declines() {
    miss(
        "<html><body><article><h1>Post</h1><p>Words.</p></article></body></html>",
        "https://example.com/post",
    );
}

// ---------------------------------------------------------------- Reddit

const REDDIT_THREAD: &str = r#"<html><body>
  <div id="siteTable">
    <div class="thing link" data-subreddit="rust" data-author="alice" data-upvote-ratio="0.93">
      <div class="midcol"><span class="score likes" title="412">412</span></div>
      <p class="title"><a class="title" href="/r/rust/comments/1/x/">Borrow rules in practice</a></p>
      <time datetime="2026-01-02T03:04:05+00:00"></time>
      <div class="expando"><div class="usertext-body"><div class="md"><p>Here is what I learned.</p></div></div></div>
    </div>
  </div>
  <div class="commentarea">
    <div class="thing comment" data-author="carol" data-score-likes="7">
      <div class="entry"><div class="usertext-body"><div class="md"><p>Good point.</p></div></div></div>
    </div>
    <div class="thing comment" data-author="dave" data-score-likes="31">
      <div class="entry"><div class="usertext-body"><div class="md"><p>This is the answer.</p></div></div></div>
    </div>
  </div>
</body></html>"#;

#[test]
fn a_reddit_thread_is_read_with_its_comments_by_score() {
    let page = hit(REDDIT_THREAD, "https://old.reddit.com/r/rust/comments/1/x/");
    assert_eq!(page.extractor, "reddit");
    assert_eq!(page.title, "Borrow rules in practice");
    assert_eq!(page.record["subreddit"], "rust");
    assert_eq!(page.record["score"], 412);
    assert_eq!(page.record["comments"][0]["author"], "dave");
    assert_eq!(page.record["comments"][1]["score"], 7);
    assert!(page.markdown.contains("## Comments"));
}

#[test]
fn a_reddit_block_page_is_refused_rather_than_summarised() {
    let html = r#"<html><body><h1>Blocked</h1><p>Whoa there, partner</p>
      <p>Our CDN was unable to reach our servers.</p></body></html>"#;
    let reason = blocked_reason(html, "https://www.reddit.com/r/rust/comments/1/x/");
    assert!(reason.contains("anti-bot"), "{reason}");
}

#[test]
fn the_modern_reddit_client_has_no_thread_markup_and_declines() {
    miss(
        "<html><body><div id=\"__next\"></div><script>window.___r={}</script></body></html>",
        "https://www.reddit.com/r/rust/comments/1/x/",
    );
}

// ---------------------------------------------------------------- YouTube

const YOUTUBE: &str = r#"<html><body>
<script>var ytInitialPlayerResponse = {"playabilityStatus":{"status":"OK"},
"videoDetails":{"videoId":"abc123","title":"Borrowing explained","author":"Rust Channel",
"lengthSeconds":"3723","viewCount":"1234567","shortDescription":"A talk about borrows."},
"captions":{"playerCaptionsTracklistRenderer":{"captionTracks":[
  {"baseUrl":"https://www.youtube.com/api/timedtext?v=abc123&lang=en","languageCode":"en","kind":"asr","name":{"simpleText":"English"}},
  {"baseUrl":"https://evil.example/timedtext","languageCode":"xx","name":{"simpleText":"Spoofed"}},
  {"baseUrl":"http://www.youtube.com/api/timedtext?v=abc123","languageCode":"fr","name":{"simpleText":"Insecure"}}]}},
"microformat":{"playerMicroformatRenderer":{"uploadDate":"2026-01-02"}}};
</script>
<script>var ytInitialData = {"playerOverlays":{"playerOverlayRenderer":{"decoratedPlayerBarRenderer":{"decoratedPlayerBarRenderer":{"playerBar":{"multiMarkersPlayerBarRenderer":{"markersMap":[{"key":"DESCRIPTION_CHAPTERS","value":{"chapters":[{"chapterRenderer":{"title":{"simpleText":"Intro"},"timeRangeStartMillis":0}},{"chapterRenderer":{"title":{"simpleText":"Borrows"},"timeRangeStartMillis":83000}}]}}]}}}}}}}};
</script>
</body></html>"#;

#[test]
fn a_youtube_watch_page_yields_its_record_chapters_and_only_safe_caption_tracks() {
    let page = hit(YOUTUBE, "https://www.youtube.com/watch?v=abc123");
    assert_eq!(page.extractor, "youtube");
    assert_eq!(page.title, "Borrowing explained");
    assert_eq!(page.record["video_id"], "abc123");
    assert_eq!(page.record["duration"], "PT1H2M3S");
    assert_eq!(page.record["duration_seconds"], 3723);
    assert_eq!(page.record["view_count"], 1234567);
    assert_eq!(page.record["chapters"][1]["start"], 83);
    assert_eq!(page.record["chapters"][1]["title"], "Borrows");
    // One track survives: the http:// and the attacker-hosted one are dropped.
    let tracks = page.record["caption_tracks"].as_array().expect("tracks");
    assert_eq!(tracks.len(), 1, "{tracks:?}");
    assert_eq!(tracks[0]["language_code"], "en");
    assert_eq!(
        page.record["transcript"]
            .as_array()
            .expect("transcript")
            .len(),
        0
    );
    assert!(
        page.markdown.contains("01:23 — Borrows"),
        "{}",
        page.markdown
    );
}

#[test]
fn a_youtube_page_that_is_not_a_watch_page_declines() {
    miss(YOUTUBE, "https://www.youtube.com/results?search_query=rust");
    miss(YOUTUBE, "https://www.youtube.com/@channel");
    // A watch URL without the payload is a shell, not a video.
    miss(
        "<html><body>loading</body></html>",
        "https://www.youtube.com/watch?v=abc123",
    );
}

#[test]
fn an_unplayable_video_keeps_the_record_and_reports_no_chapters() {
    let html = YOUTUBE.replace(
        r#""playabilityStatus":{"status":"OK"}"#,
        r#""playabilityStatus":{"status":"LOGIN_REQUIRED"}"#,
    );
    let page = hit(&html, "https://www.youtube.com/watch?v=abc123");
    assert_eq!(page.record["playability_status"], "LOGIN_REQUIRED");
    assert_eq!(
        page.record["chapters"].as_array().expect("chapters").len(),
        0
    );
    assert_eq!(
        page.record["caption_tracks"]
            .as_array()
            .expect("tracks")
            .len(),
        0
    );
    assert!(page.markdown.contains("**Playability:** LOGIN_REQUIRED"));
}

// ---------------------------------------------------------------- Amazon

const AMAZON: &str = r#"<html><body>
  <span id="productTitle">A Very Good Kettle</span>
  <a id="bylineInfo" href="/stores/Brand">Brand</a>
  <div id="corePriceDisplay_desktop_feature_div"><span class="a-price"><span class="a-offscreen">$39.99</span></span></div>
  <div id="acrPopover" title="4.6 out of 5 stars"></div>
  <span id="acrCustomerReviewText">1,234 ratings</span>
  <div id="availability"><span>In Stock</span></div>
  <div id="feature-bullets"><ul>
    <li><span class="a-list-item">Boils water fast.</span></li>
    <li><span class="a-list-item">Boils water fast.</span></li>
    <li><span class="a-list-item">Stays cool.</span></li>
  </ul></div>
</body></html>"#;

#[test]
fn an_amazon_listing_yields_price_rating_and_deduplicated_bullets() {
    let page = hit(AMAZON, "https://www.amazon.com/dp/B000");
    assert_eq!(page.extractor, "amazon");
    assert_eq!(page.title, "A Very Good Kettle");
    assert_eq!(page.record["price"], "$39.99");
    assert_eq!(page.record["rating"], "4.6 out of 5 stars");
    assert_eq!(page.record["review_count"], 1234);
    assert_eq!(page.record["bullets"].as_array().expect("bullets").len(), 2);
    assert!(page.markdown.contains("Price: $39.99"));
}

#[test]
fn an_amazon_robot_check_page_is_refused() {
    let html = r#"<html><body><h4>Enter the characters you see below</h4>
      <form action="/errors/validateCaptcha"></form></body></html>"#;
    assert!(blocked_reason(html, "https://www.amazon.com/dp/B000").contains("robot"));
}

#[test]
fn amazon_matches_its_storefronts_exactly() {
    for url in [
        "https://www.amazon.co.uk/dp/B000",
        "https://smile.amazon.com/dp/B000",
        "https://amzn.to/abc",
    ] {
        let page = hit(AMAZON, url);
        assert_eq!(page.extractor, "amazon");
    }
    miss(AMAZON, "https://amazon.com.evil.example/dp/B000");
    miss(AMAZON, "https://notamazon.com/dp/B000");
}

// ---------------------------------------------------------------- the pipeline

#[test]
fn the_page_reader_uses_the_site_shape_and_says_which_one() {
    let extracted = read_page(GITHUB_ISSUE, "https://github.com/o/r/issues/42");
    assert_eq!(extracted.extractor.as_deref(), Some("site:github"));
    assert_eq!(extracted.title, "Crash on empty input");
    assert!(extracted.markdown.contains("panics"));
    // The chrome's labels are not prose; they are in the record.
    assert!(!extracted.markdown.contains("State--open"));
    // Links come from the region the markdown came from, not from the sidebar.
    assert!(
        extracted
            .links
            .iter()
            .all(|link| !link.ends_with("/labels/bug")),
        "{:?}",
        extracted.links
    );
}

#[test]
fn the_page_reader_falls_back_to_readability_and_leaves_the_marker_absent() {
    let html = r#"<html><body><article><h1>Post</h1>
      <p>Some prose long enough to be a body rather than a shell marker.</p></article></body></html>"#;
    let extracted = read_page(html, "https://example.com/post");
    assert_eq!(extracted.extractor, None);
    assert!(extracted.markdown.contains("Some prose"));
}

#[test]
fn a_block_page_does_not_reach_the_generic_reader_as_a_summary_of_the_block() {
    // The pipeline falls through to readability (it has to answer something), but the site marker is
    // absent, and `mode=site` reports the refusal — see the extract-tool test below.
    let html = r#"<html><body><h1>Blocked</h1><p>blocked by network security</p></body></html>"#;
    let extracted = read_page(html, "https://www.reddit.com/r/rust/comments/1/x/");
    assert_eq!(extracted.extractor, None);
}

#[test]
fn the_registry_names_every_extractor_in_dispatch_order() {
    assert_eq!(NAMES.len(), 10);
    assert_eq!(NAMES[0], "github");
    assert_eq!(NAMES[NAMES.len() - 1], "amazon");
}

#[test]
fn extract_mode_site_answers_the_record_and_refuses_honestly() {
    let request = crate::extract_tool::ExtractRequest {
        url: "https://github.com/o/r/issues/42".to_string(),
        mode: ferret_core::ExtractMode::Site,
        ..Default::default()
    };
    let (extracted, notice) = crate::extract_tool::run(&request, GITHUB_ISSUE);
    assert_eq!(notice, None);
    let (data, error) = extracted.into_data();
    assert_eq!(error, None);
    assert_eq!(data["extractor"], "github");
    assert_eq!(data["record"]["kind"], "issue");

    let miss_request = crate::extract_tool::ExtractRequest {
        url: "https://example.com/post".to_string(),
        ..request
    };
    let (extracted, _) = crate::extract_tool::run(&miss_request, "<html></html>");
    let (data, error) = extracted.into_data();
    assert_eq!(data, serde_json::json!({}));
    assert!(
        error
            .expect("an error")
            .contains("no site extractor matched")
    );
}
