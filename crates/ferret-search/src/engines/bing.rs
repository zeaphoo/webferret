//! Bing, via the ordinary web SERP.
//!
//! Bing does not challenge; it serves *unrelated* results when it dislikes the
//! request, which is harder to detect than a 403. This adapter therefore never
//! treats "parsed zero results" as suspicious on its own — it reports what it
//! parsed and lets the orchestrator's off-query guard notice that the results are
//! nonsense.

use std::time::Duration;

use scraper::{Html, Selector};

use super::{is_challenge_html, is_decoy};
use crate::client::{ClientError, EngineClient};
use crate::engine::{
    Engine, EngineFailure, EngineFuture, EngineQuery, PrepareFuture, RawResult, Transport,
};

const SEARCH_URL: &str = "https://www.bing.com/search";

/// The origin a person would visit before searching. Bing needs this more than
/// DuckDuckGo does: measured, a fresh session per request got unrelated pages from
/// the second query onward, while one warmed session answered every probe.
pub const WARMUP: &str = "https://www.bing.com/";

/// Headers the session carries on every request, the warm-up visit included.
///
/// The warm-up must carry the language, and this is the single most expensive thing
/// found in `m1`. A warm-up without it lets Bing infer the market from the IP and
/// write it into a cookie; `setlang=en` on the query does not override that cookie.
/// Measured from this host, one query per fresh session:
///
/// | warm-up | parsed | on-topic |
/// |---|---|---|
/// | no `Accept-Language` | 60 | **10** |
/// | with `Accept-Language` | 60 | **60** |
///
/// The junk was not random either: `postgres logical replication` came back as
/// property listings for Larvotto and a Kee Wah Bakery shop page, which is what a
/// Hong Kong market SERP looks like for an English technical query.
///
/// The reference's `bing.ts` sends the same pair and says so in a comment.
pub const SESSION_HEADERS: &[(&str, &str)] = &[("Accept-Language", "en-US,en;q=0.9")];

#[derive(Debug)]
pub struct BingEngine {
    client: EngineClient,
    timeout: Duration,
}

impl BingEngine {
    pub fn new(client: EngineClient, timeout: Duration) -> Self {
        Self { client, timeout }
    }

    pub fn transport(&self) -> Transport {
        self.client.transport()
    }
}

impl Engine for BingEngine {
    fn name(&self) -> &'static str {
        "bing"
    }

    fn prepare(&self) -> PrepareFuture<'_> {
        Box::pin(async move {
            self.client.prepare().await;
        })
    }

    fn search<'a>(&'a self, query: &'a EngineQuery) -> EngineFuture<'a> {
        Box::pin(async move {
            let url = search_url(&query.query, query.country.as_deref());
            // The session already sends this; a per-query language overrides it.
            let lang = query.language.clone();

            // No `Accept` here on purpose. The profile supplies one that a real Chrome
            // sends, and a hand-written shorter one contradicts the connection's own
            // fingerprint — a browser-shaped TLS handshake announcing a header list no
            // browser produces. The reference sets only `Accept-Language` on the same
            // request and drops browser-naming headers from the session.
            let mut headers: Vec<(&str, &str)> = Vec::new();
            if let Some(lang) = lang.as_deref() {
                headers.push(("Accept-Language", lang));
            }
            // Up to two attempts, and the second one is the point of this loop. Bing
            // sometimes answers with a decoy: a page that parses cleanly and holds ten
            // results about something else entirely (see `is_decoy` for the
            // measurement). Asking again on the same session gets a real answer, so the
            // retry belongs to the engine that can tell, not to the pool.
            //
            // Bounded at two rather than a loop: a decoy is a first-answer behaviour,
            // and an unbounded retry would turn a persistently blocked engine into a
            // self-inflicted rate limit.
            let mut last = Vec::new();
            for attempt in 0..2 {
                let response = match self.client.get(&url, &headers).await {
                    Ok(r) => r,
                    Err(ClientError::Timeout) => {
                        return Err(EngineFailure::Timeout(format!(
                            "bing did not answer within {}ms",
                            self.timeout.as_millis()
                        )));
                    }
                    Err(ClientError::Transport(message)) => {
                        return Err(EngineFailure::Error(format!("bing: {message}")));
                    }
                };

                if response.status == 429 {
                    return Err(EngineFailure::RateLimit {
                        detail: "bing returned 429".to_string(),
                        retry_after_ms: response
                            .header("retry-after")
                            .and_then(|v| v.parse::<u64>().ok())
                            .map(|s| s * 1000),
                    });
                }

                let html = response.body.clone();
                if is_challenge_html(&html) {
                    return Err(EngineFailure::Challenge(
                        "bing returned a challenge page".to_string(),
                    ));
                }
                if !(200..300).contains(&response.status) {
                    return Err(EngineFailure::Error(format!(
                        "bing returned HTTP {}",
                        response.status
                    )));
                }

                // An empty SERP is a legitimate answer, not an error — but it is also
                // what a decoy that failed to parse looks like, so it earns the second
                // attempt before it is believed.
                // Keep the better attempt, not the last one: a decoy on the first try
                // followed by an empty page on the second must not replace ten real
                // results with nothing.
                let parsed = parse_results(&html, query.max_results);
                if !parsed.is_empty() && !is_decoy(&query.query, &parsed) {
                    return Ok(parsed);
                }
                if parsed.len() > last.len() {
                    last = parsed;
                }
                tracing::debug!(
                    attempt,
                    results = last.len(),
                    "bing answered with a decoy; asking again"
                );
            }
            Ok(last)
        })
    }
}

/// The query string Bing is asked with.
///
/// This is the reference's measured on-topic shape, parameter for parameter
/// (`bing.ts`): `setlang=en`, `form=QBRE`, and no market or result-count parameter.
/// `setlang` is not cosmetic. Without it the origin localises the answer from its own
/// cookies and the caller's IP, and this host gets Hong Kong market pages. Measured on
/// one session in one minute, only the URL differing: without these two parameters a
/// `postgres logical replication` search came back as ten results about TikTok in
/// Chinese, three times out of three; with them, ten PostgreSQL pages, three times
/// out of three.
///
/// `cc` is added only for a non-US country: the reference treats the United States as
/// the same shape as the default, so sending it would itself be a difference.
pub fn search_url(query: &str, country: Option<&str>) -> String {
    let mut url = format!("{SEARCH_URL}?q={}&setlang=en&form=QBRE", urlencode(query));
    if let Some(country) = country.filter(|c| !c.eq_ignore_ascii_case("us")) {
        url.push_str(&format!("&cc={}", urlencode(country)));
    }
    url
}

pub fn parse_results(html: &str, max_results: usize) -> Vec<RawResult> {
    let doc = Html::parse_document(html);
    let item_sel = Selector::parse("li.b_algo").expect("static selector");
    let link_sel = Selector::parse("h2 a").expect("static selector");
    let snippet_sel =
        Selector::parse(".b_lineclamp2, .b_lineclamp3, .b_caption p").expect("static selector");
    let date_sel = Selector::parse(".news_dt").expect("static selector");

    let mut out = Vec::new();
    for item in doc.select(&item_sel).take(max_results) {
        let Some(link) = item.select(&link_sel).next() else {
            continue;
        };
        let Some(href) = link.value().attr("href") else {
            continue;
        };
        let title = link.text().collect::<String>().trim().to_string();
        if href.is_empty() || title.is_empty() {
            continue;
        }
        let snippet = item
            .select(&snippet_sel)
            .next()
            .map(|e| e.text().collect::<String>().trim().to_string())
            .unwrap_or_default();
        let date_text = item
            .select(&date_sel)
            .next()
            .map(|e| e.text().collect::<String>());

        out.push(RawResult {
            image_url: None,
            thumbnail_url: None,
            width: None,
            height: None,
            title,
            url: decode_tracker_url(href),
            published_date: date_text
                .as_deref()
                .and_then(parse_date)
                .or_else(|| parse_date(&snippet)),
            snippet,
            rank: (out.len() + 1) as u32,
        });
    }
    out
}

/// Unwrap Bing's `/ck/a?u=a1<base64>` redirector.
///
/// Not decoding it would hand every caller a `bing.com` URL, which then reads as
/// an off-query result and gets dropped — a subtle way to lose a whole engine.
pub fn decode_tracker_url(href: &str) -> String {
    let Ok(parsed) = url::Url::parse(href) else {
        return href.to_string();
    };
    if !parsed.host_str().is_some_and(|h| h.ends_with("bing.com")) || parsed.path() != "/ck/a" {
        return href.to_string();
    }
    let Some(encoded) = parsed
        .query_pairs()
        .find(|(k, _)| k == "u")
        .map(|(_, v)| v.into_owned())
    else {
        return href.to_string();
    };
    if encoded.len() < 4 {
        return href.to_string();
    }
    // Format: 2-char prefix, then URL-safe base64 of the destination.
    let body = encoded[2..].replace('-', "+").replace('_', "/");
    let padded = match body.len() % 4 {
        2 => format!("{body}=="),
        3 => format!("{body}="),
        _ => body,
    };
    let Some(decoded) = base64_decode(&padded) else {
        return href.to_string();
    };
    if decoded.starts_with("http://") || decoded.starts_with("https://") {
        decoded
    } else {
        href.to_string()
    }
}

fn base64_decode(raw: &str) -> Option<String> {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut lookup = [255u8; 256];
    for (i, b) in TABLE.iter().enumerate() {
        lookup[*b as usize] = i as u8;
    }
    let mut out = Vec::with_capacity(raw.len() * 3 / 4);
    let mut acc = 0u32;
    let mut bits = 0u32;
    for byte in raw.bytes() {
        if byte == b'=' {
            break;
        }
        let val = lookup[byte as usize];
        if val == 255 {
            return None;
        }
        acc = (acc << 6) | val as u32;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
        }
    }
    String::from_utf8(out).ok()
}

fn parse_date(raw: &str) -> Option<String> {
    const MONTHS: [&str; 12] = [
        "jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct", "nov", "dec",
    ];
    let raw = raw.trim();
    if raw.len() >= 10 && raw.as_bytes().get(4) == Some(&b'-') {
        return Some(raw[..10].to_string());
    }
    let cleaned = raw.split(" · ").next().unwrap_or(raw);
    let (month_part, rest) = cleaned.split_once(' ')?;
    let month = MONTHS
        .iter()
        .position(|m| month_part.eq_ignore_ascii_case(m))?
        + 1;
    let rest = rest.replace(',', "");
    let (day, year) = rest.split_once(' ')?;
    let day: u32 = day.parse().ok()?;
    let year: u32 = year.parse().ok()?;
    if !(1900..=2200).contains(&year) {
        return None;
    }
    Some(format!("{year:04}-{month:02}-{day:02}"))
}

fn urlencode(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for b in raw.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(b as char)
            }
            b' ' => out.push('+'),
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const FIXTURE: &str = r#"
    <html><body><ol>
      <li class="b_algo">
        <h2><a href="https://example.com/one">First Result</a></h2>
        <div class="b_caption"><p>Jan 15, 2025 · first snippet</p></div>
      </li>
      <li class="b_algo">
        <h2><a href="https://example.com/two">Second Result</a></h2>
        <div class="b_caption"><p>a plain snippet</p></div>
      </li>
    </ol></body></html>
    "#;

    #[test]
    fn parses_items_in_order() {
        let r = parse_results(FIXTURE, 10);
        assert_eq!(r.len(), 2);
        assert_eq!(r[0].title, "First Result");
        assert_eq!(r[0].url, "https://example.com/one");
        assert_eq!(r[0].published_date.as_deref(), Some("2025-01-15"));
        assert_eq!(r[1].rank, 2);
    }

    /// The two parameters the reference measured as decisive. Dropping either one is
    /// the difference between ten PostgreSQL pages and ten TikTok pages, so it is a
    /// test and not a comment.
    #[test]
    fn the_query_carries_the_measured_on_topic_shape() {
        let url = search_url("postgres logical replication", None);
        assert!(url.contains("setlang=en"), "{url}");
        assert!(url.contains("form=QBRE"), "{url}");
        assert!(url.contains("q=postgres+logical+replication"), "{url}");
    }

    #[test]
    fn a_us_country_is_the_default_shape_and_is_not_sent() {
        assert_eq!(
            search_url("tokio", Some("us")),
            search_url("tokio", None),
            "the reference treats US as the default, so `cc=us` would be a difference"
        );
        assert!(search_url("tokio", Some("de")).contains("cc=de"));
    }

    #[test]
    fn an_empty_serp_is_no_results_not_an_error() {
        assert!(parse_results("<html><body></body></html>", 10).is_empty());
    }

    #[test]
    fn decodes_the_ck_redirector() {
        // "a1" + base64("https://example.com/target")
        let encoded = b"https://example.com/target";
        let b64 = base64_encode(encoded);
        let href = format!("https://www.bing.com/ck/a?u=a1{b64}&ntb=1");
        assert_eq!(decode_tracker_url(&href), "https://example.com/target");
    }

    #[test]
    fn leaves_a_direct_url_alone() {
        let href = "https://example.com/direct";
        assert_eq!(decode_tracker_url(href), href);
    }

    #[test]
    fn a_malformed_tracker_url_falls_back_to_the_original() {
        let href = "https://www.bing.com/ck/a?u=a1!!!notbase64";
        assert_eq!(decode_tracker_url(href), href);
    }

    fn base64_encode(input: &[u8]) -> String {
        const TABLE: &[u8; 64] =
            b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
        let mut out = String::new();
        for chunk in input.chunks(3) {
            let b = [
                chunk[0],
                *chunk.get(1).unwrap_or(&0),
                *chunk.get(2).unwrap_or(&0),
            ];
            let n = ((b[0] as u32) << 16) | ((b[1] as u32) << 8) | b[2] as u32;
            out.push(TABLE[(n >> 18) as usize & 63] as char);
            out.push(TABLE[(n >> 12) as usize & 63] as char);
            if chunk.len() > 1 {
                out.push(TABLE[(n >> 6) as usize & 63] as char);
            }
            if chunk.len() > 2 {
                out.push(TABLE[n as usize & 63] as char);
            }
        }
        out
    }
}
