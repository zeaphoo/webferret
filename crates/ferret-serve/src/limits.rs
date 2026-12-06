//! Serve-mode resource discipline: body caps, route deadlines, concurrency slots, parameter clamps.
//!
//! Everything here is **transport policy, not tool logic** — the tool layer's own defaults and caps
//! are untouched, and a search that asks for 50 results still gets 50. What this adds is the ability
//! to say no to a *request*: a 5 MB body, a crawl that would run for an hour, a seventeenth concurrent
//! call. `docs/spec/serve-limits.md` is the written form.
//!
//! # One clamp table
//!
//! The router enforces [`CLAMP_TABLE`] and the OpenAPI builder documents it. Two tables would
//! eventually disagree, and the disagreement would be a served schema promising a bound the router
//! does not enforce — an SDK that generates a request the server rejects.

use std::sync::atomic::{AtomicUsize, Ordering};

const MIB: usize = 1024 * 1024;
/// A normal request body.
pub const DEFAULT_BODY_CAP: usize = MIB;
/// The tools whose input is a document rather than a query.
pub const LARGE_BODY_CAP: usize = 5 * MIB;
pub const LARGE_BODY_TOOLS: &[&str] = &["diff", "extract"];

/// The body cap for a tool, honouring `FERRET_SERVE_MAX_BODY_BYTES`.
pub fn body_cap_for(tool: &str) -> usize {
    if let Some(cap) = env_usize("FERRET_SERVE_MAX_BODY_BYTES")
        && cap > 0
    {
        return cap;
    }
    if LARGE_BODY_TOOLS.contains(&tool) {
        LARGE_BODY_CAP
    } else {
        DEFAULT_BODY_CAP
    }
}

/// The per-route deadline, base and scaled by `FERRET_SERVE_TIMEOUT_SCALE`.
///
/// Reading one page and one query are quick and a crawl is not, so a single number would either cut
/// off every crawl or let every search hang.
pub fn deadline_ms_for(tool: &str) -> u64 {
    let base = match tool {
        "search" | "cache" | "diff" | "find_similar" => 60_000,
        "crawl" => 300_000,
        _ => 120_000,
    };
    let scale = std::env::var("FERRET_SERVE_TIMEOUT_SCALE")
        .ok()
        .and_then(|scale| scale.parse::<f64>().ok())
        .filter(|scale| *scale > 0.0)
        .unwrap_or(1.0);
    (base as f64 * scale).round() as u64
}

/// The in-flight cap, honouring `FERRET_SERVE_MAX_CONCURRENCY`.
pub fn max_concurrency() -> usize {
    env_usize("FERRET_SERVE_MAX_CONCURRENCY")
        .filter(|cap| *cap > 0)
        .unwrap_or(16)
}

fn env_usize(name: &str) -> Option<usize> {
    std::env::var(name)
        .ok()
        .and_then(|raw| raw.trim().parse().ok())
}

/// A parameter bound enforced only in serve mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Clamp {
    pub tool: &'static str,
    pub field: &'static str,
    /// For a scalar: the maximum value. For an array: the maximum item count.
    pub max: usize,
    pub is_array: bool,
}

/// The serve-mode bounds, read by the router and by the document.
pub const CLAMP_TABLE: &[Clamp] = &[
    Clamp {
        tool: "crawl",
        field: "max_pages",
        max: 200,
        is_array: false,
    },
    Clamp {
        tool: "crawl",
        field: "max_depth",
        max: 5,
        is_array: false,
    },
    Clamp {
        tool: "search",
        field: "query",
        max: 10,
        is_array: true,
    },
];

/// The first violated clamp, if any.
///
/// A scalar clamp fires only on a number and an array clamp only on an array: a `query` that is a
/// string is unbounded by this table, because the bound is about fan-out, not length. A missing field
/// is not a violation — the tool's own default applies.
pub fn find_clamp_violation(tool: &str, body: &serde_json::Value) -> Option<Clamp> {
    let object = body.as_object()?;
    for clamp in CLAMP_TABLE.iter().filter(|clamp| clamp.tool == tool) {
        let Some(value) = object.get(clamp.field) else {
            continue;
        };
        if clamp.is_array {
            if let Some(items) = value.as_array()
                && items.len() > clamp.max
            {
                return Some(*clamp);
            }
        } else if let Some(number) = value.as_u64()
            && number > clamp.max as u64
        {
            return Some(*clamp);
        }
    }
    None
}

/// A counting semaphore for the in-flight cap.
///
/// Acquired before dispatch and released **only when the handler settles** — never when a 504 is
/// written. Releasing at the deadline would let a slow route accumulate work past its cap, which is
/// the failure mode the cap exists to prevent.
#[derive(Debug)]
pub struct ConcurrencySlots {
    active: AtomicUsize,
    cap: usize,
}

/// A held slot. Dropping it releases, so a panicking handler cannot leak capacity forever.
pub struct Slot<'a> {
    slots: &'a ConcurrencySlots,
}

impl ConcurrencySlots {
    pub fn new(cap: usize) -> Self {
        Self {
            active: AtomicUsize::new(0),
            cap,
        }
    }

    pub fn try_acquire(&self) -> Option<Slot<'_>> {
        loop {
            let active = self.active.load(Ordering::Acquire);
            if active >= self.cap {
                return None;
            }
            if self
                .active
                .compare_exchange_weak(active, active + 1, Ordering::AcqRel, Ordering::Acquire)
                .is_ok()
            {
                return Some(Slot { slots: self });
            }
        }
    }

    pub fn active(&self) -> usize {
        self.active.load(Ordering::Acquire)
    }

    pub fn cap(&self) -> usize {
        self.cap
    }
}

impl Drop for Slot<'_> {
    fn drop(&mut self) {
        self.slots.active.fetch_sub(1, Ordering::AcqRel);
    }
}

/// Read a body, refusing one over `cap`.
///
/// **The cap is enforced while reading.** A declared length over the cap is refused before a byte is
/// read; otherwise each frame is counted as it arrives and the read stops the moment the total would
/// pass. Collecting a 2 GB upload and then comparing its length is not a cap — it is a measurement,
/// and the memory has already been spent. Dropping the body also tells the peer to stop sending.
pub async fn read_capped<B>(mut body: B, cap: usize) -> Result<Vec<u8>, BodyError>
where
    B: hyper::body::Body + Unpin,
    B::Error: std::fmt::Display,
{
    use bytes::Buf;
    use http_body_util::BodyExt;

    if body
        .size_hint()
        .upper()
        .is_some_and(|upper| upper > cap as u64)
    {
        return Err(BodyError::TooLarge);
    }

    let mut collected: Vec<u8> = Vec::new();
    while let Some(frame) = body.frame().await {
        let frame = frame.map_err(|error| BodyError::Read(error.to_string()))?;
        // Trailers carry no body bytes and are not part of the payload.
        if let Ok(data) = frame.into_data() {
            if collected.len() + data.remaining() > cap {
                return Err(BodyError::TooLarge);
            }
            collected.extend_from_slice(data.chunk());
        }
    }
    Ok(collected)
}

/// Why a body could not be read.
#[derive(Debug, Clone, PartialEq)]
pub enum BodyError {
    TooLarge,
    Read(String),
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::task::Poll;

    #[test]
    fn a_document_tool_gets_a_bigger_body_cap() {
        assert_eq!(body_cap_for("diff"), LARGE_BODY_CAP);
        assert_eq!(body_cap_for("extract"), LARGE_BODY_CAP);
        assert_eq!(body_cap_for("search"), DEFAULT_BODY_CAP);
    }

    #[test]
    fn the_clamp_table_bites_only_in_the_direction_it_names() {
        assert_eq!(
            find_clamp_violation("crawl", &json!({"max_pages": 201})).map(|clamp| clamp.field),
            Some("max_pages")
        );
        assert!(find_clamp_violation("crawl", &json!({"max_pages": 200})).is_none());
        // A missing field is not a violation.
        assert!(find_clamp_violation("crawl", &json!({})).is_none());
        // An array clamp on an array, and not on a string.
        let eleven: Vec<u8> = (0..11).collect();
        assert!(find_clamp_violation("search", &json!({"query": eleven})).is_some());
        assert!(find_clamp_violation("search", &json!({"query": "one"})).is_none());
        // A clamp for another tool does not apply.
        assert!(find_clamp_violation("search", &json!({"max_pages": 999})).is_none());
    }

    #[test]
    fn the_slot_cap_is_a_cap_and_dropping_releases() {
        let slots = ConcurrencySlots::new(2);
        let first = slots.try_acquire().expect("first");
        let second = slots.try_acquire().expect("second");
        assert!(slots.try_acquire().is_none(), "the third must be refused");
        assert_eq!(slots.active(), 2);
        drop(first);
        assert_eq!(slots.active(), 1);
        let third = slots.try_acquire().expect("room again");
        drop((second, third));
        assert_eq!(slots.active(), 0);
    }

    #[test]
    fn the_deadlines_are_per_route_and_scale() {
        assert_eq!(deadline_ms_for("search"), 60_000);
        assert_eq!(deadline_ms_for("crawl"), 300_000);
        assert_eq!(deadline_ms_for("fetch"), 120_000);
        assert_eq!(deadline_ms_for("something-new"), 120_000);
    }

    /// A body that produces one chunk per poll and counts how many it was asked for.
    struct Chunks {
        remaining: usize,
        polled: std::sync::Arc<AtomicUsize>,
    }

    impl hyper::body::Body for Chunks {
        type Data = bytes::Bytes;
        type Error = std::convert::Infallible;

        fn poll_frame(
            mut self: std::pin::Pin<&mut Self>,
            _cx: &mut std::task::Context<'_>,
        ) -> Poll<Option<Result<hyper::body::Frame<Self::Data>, Self::Error>>> {
            self.polled.fetch_add(1, Ordering::AcqRel);
            if self.remaining == 0 {
                return Poll::Ready(None);
            }
            self.remaining -= 1;
            Poll::Ready(Some(Ok(hyper::body::Frame::data(
                bytes::Bytes::from_static(b"01234567"),
            ))))
        }
    }

    #[tokio::test]
    async fn the_cap_stops_the_read_rather_than_measuring_it() {
        let polled = std::sync::Arc::new(AtomicUsize::new(0));
        let body = Chunks {
            remaining: 1000,
            polled: std::sync::Arc::clone(&polled),
        };
        // Eight bytes per chunk, so nine bytes stops after the second chunk.
        assert_eq!(read_capped(body, 9).await, Err(BodyError::TooLarge));
        assert!(
            polled.load(Ordering::Acquire) <= 2,
            "the body was read {} times, which is draining it before refusing",
            polled.load(Ordering::Acquire)
        );
    }

    #[tokio::test]
    async fn a_body_within_the_cap_is_returned_whole() {
        let body = http_body_util::Full::new(bytes::Bytes::from_static(b"0123456789"));
        assert_eq!(read_capped(body, 10).await, Ok(b"0123456789".to_vec()));
    }

    #[tokio::test]
    async fn a_body_that_errors_is_a_read_failure_not_a_size_failure() {
        struct Broken;
        impl hyper::body::Body for Broken {
            type Data = bytes::Bytes;
            type Error = std::io::Error;

            fn poll_frame(
                self: std::pin::Pin<&mut Self>,
                _cx: &mut std::task::Context<'_>,
            ) -> Poll<Option<Result<hyper::body::Frame<Self::Data>, Self::Error>>> {
                Poll::Ready(Some(Err(std::io::Error::other("connection reset"))))
            }
        }
        match read_capped(Broken, 10).await {
            Err(BodyError::Read(message)) => assert!(message.contains("connection reset")),
            other => panic!("{other:?}"),
        }
    }

    /// A body that declares a large length and refuses to be polled at all.
    struct Declared;

    impl hyper::body::Body for Declared {
        type Data = bytes::Bytes;
        type Error = std::convert::Infallible;

        fn poll_frame(
            self: std::pin::Pin<&mut Self>,
            _cx: &mut std::task::Context<'_>,
        ) -> Poll<Option<Result<hyper::body::Frame<Self::Data>, Self::Error>>> {
            panic!("the size hint should have short-circuited this read");
        }

        fn size_hint(&self) -> hyper::body::SizeHint {
            hyper::body::SizeHint::with_exact(1_000_000)
        }
    }

    #[tokio::test]
    async fn a_declared_length_over_the_cap_is_refused_before_reading() {
        assert_eq!(read_capped(Declared, 10).await, Err(BodyError::TooLarge));
    }
}
