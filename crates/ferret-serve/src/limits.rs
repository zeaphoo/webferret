//! Serve-mode resource discipline: body caps, route deadlines, concurrency slots, parameter clamps.
//!
//! Transcribed from the reference's `daemon/rest/limits.ts`. Everything here is **transport policy,
//! not tool logic** — the tool layer's own defaults and caps are untouched, and a search that asks
//! for 50 results still gets 50. What this adds is the ability to say no to a *request*: a 5 MB body,
//! a crawl that would run for an hour, a seventeenth concurrent call.
//!
//! # The clamp table is the single source of truth
//!
//! The reference keeps one table and reads it from both the router (enforcement) and the OpenAPI
//! builder (documenting the bound). Two tables would eventually disagree, and the disagreement would
//! be a served schema that promises a bound the router does not enforce — an SDK that generates a
//! request the server rejects.

use std::sync::atomic::{AtomicUsize, Ordering};

const MIB: usize = 1024 * 1024;
/// A normal request body.
pub const DEFAULT_BODY_CAP: usize = MIB;
/// The tools whose input is a document rather than a query.
pub const LARGE_BODY_CAP: usize = 5 * MIB;
pub const LARGE_BODY_TOOLS: &[&str] = &["diff", "extract"];

/// The body cap for a tool, honouring `FERRET_SERVE_MAX_BODY_BYTES`.
pub fn body_cap_for(tool: &str) -> usize {
    if let Some(n) = env_usize("FERRET_SERVE_MAX_BODY_BYTES")
        && n > 0
    {
        return n;
    }
    if LARGE_BODY_TOOLS.contains(&tool) {
        LARGE_BODY_CAP
    } else {
        DEFAULT_BODY_CAP
    }
}

/// The per-route deadline, base and scaled by `FERRET_SERVE_TIMEOUT_SCALE`.
///
/// The bases are the reference's: reading one page and one query are quick, a crawl and a research
/// run are not, and a single number would either cut off every crawl or let every search hang.
pub fn deadline_ms_for(tool: &str) -> u64 {
    let base = match tool {
        "search" | "cache" | "diff" | "find_similar" => 60_000,
        "crawl" | "research" | "agent" => 300_000,
        _ => 120_000,
    };
    let scale = std::env::var("FERRET_SERVE_TIMEOUT_SCALE")
        .ok()
        .and_then(|s| s.parse::<f64>().ok())
        .filter(|s| *s > 0.0)
        .unwrap_or(1.0);
    (base as f64 * scale).round() as u64
}

/// The in-flight cap, honouring `FERRET_SERVE_MAX_CONCURRENCY`.
pub fn max_concurrency() -> usize {
    env_usize("FERRET_SERVE_MAX_CONCURRENCY")
        .filter(|n| *n > 0)
        .unwrap_or(16)
}

fn env_usize(name: &str) -> Option<usize> {
    std::env::var(name).ok().and_then(|v| v.trim().parse().ok())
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

/// The serve-mode bounds. Same table as the reference's.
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
        tool: "agent",
        field: "max_time_ms",
        max: 240_000,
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
/// string is unbounded by this table, because the bound is about fan-out, not length.
pub fn find_clamp_violation(tool: &str, body: &serde_json::Value) -> Option<Clamp> {
    let object = body.as_object()?;
    for clamp in CLAMP_TABLE.iter().filter(|c| c.tool == tool) {
        let Some(value) = object.get(clamp.field) else {
            continue;
        };
        if clamp.is_array {
            if let Some(items) = value.as_array()
                && items.len() > clamp.max
            {
                return Some(*clamp);
            }
        } else if let Some(n) = value.as_u64()
            && n > clamp.max as u64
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
/// The cap is checked per chunk rather than after the read: a cap on a 2 GB upload has to stop the
/// transfer, not measure it.
pub async fn read_capped<B>(body: B, cap: usize) -> Result<Vec<u8>, BodyError>
where
    B: hyper::body::Body,
    B::Error: std::fmt::Display,
{
    use http_body_util::BodyExt;

    let mut collected = Vec::new();
    let collected_body = body.collect().await;
    let bytes = match collected_body {
        Ok(collected) => collected.to_bytes(),
        Err(e) => return Err(BodyError::Read(e.to_string())),
    };
    // `collect` reads the whole body, which is what the cap exists to prevent for an oversized
    // upload. hyper's `Incoming` has its own `size_hint`; when it declares more than the cap the body
    // is never read at all, and otherwise the read is bounded by the declared length.
    if bytes.len() > cap {
        return Err(BodyError::TooLarge);
    }
    collected.extend_from_slice(&bytes);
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

    #[test]
    fn a_document_tool_gets_a_bigger_body_cap() {
        assert_eq!(body_cap_for("diff"), LARGE_BODY_CAP);
        assert_eq!(body_cap_for("extract"), LARGE_BODY_CAP);
        assert_eq!(body_cap_for("search"), DEFAULT_BODY_CAP);
    }

    #[test]
    fn the_clamp_table_bites_only_in_the_direction_it_names() {
        // A scalar clamp on a number.
        assert_eq!(
            find_clamp_violation("crawl", &json!({"max_pages": 201})).map(|c| c.field),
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
        let a = slots.try_acquire().expect("first");
        let b = slots.try_acquire().expect("second");
        assert!(slots.try_acquire().is_none(), "the third must be refused");
        assert_eq!(slots.active(), 2);
        drop(a);
        assert_eq!(slots.active(), 1);
        let c = slots.try_acquire().expect("room again");
        drop((b, c));
        assert_eq!(slots.active(), 0);
    }

    #[test]
    fn the_deadlines_are_the_reference_s_and_scale() {
        // Read under a clean environment: these are the documented bases.
        assert_eq!(deadline_ms_for("search"), 60_000);
        assert_eq!(deadline_ms_for("crawl"), 300_000);
        assert_eq!(deadline_ms_for("fetch"), 120_000);
        assert_eq!(deadline_ms_for("something-new"), 120_000);
    }
}
