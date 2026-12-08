//! YouTube watch pages: the video's own record, read out of the JSON the page ships inline.
//!
//! A watch page's body is the player. What a reader wants — title, channel, duration, views, upload
//! date, description, chapters, which caption tracks exist — is in `ytInitialPlayerResponse` (and
//! `ytInitialData` for chapters), which YouTube emits on every watch page. Reading those is one scan
//! of the page's own data; reading the rendered DOM instead means racing the player's JavaScript.
//!
//! # The scanner is bounded
//!
//! The blob is extracted by anchoring on the marker and matching braces, skipping strings and escapes.
//! Both the scan distance and the blob size are capped: a page with a never-closing `{` must not walk
//! megabytes, and a 5 MB prefix is not a payload this build is willing to allocate. A blob that
//! exceeds either cap is treated as absent, and the extractor declines.
//!
//! # Captions are described, not fetched
//!
//! `caption_tracks` names the tracks and their URLs; no transcript is fetched here, because that is a
//! second network request and this layer makes none. A transcript field exists and is empty, so a
//! caller reading the shape does not conclude the video has no captions. The URLs are also filtered:
//! inline JSON is page-controlled, and a `file://` or attacker-hosted `base_url` emitted to a caller
//! that later fetches it is an SSRF primitive with extra steps.

use serde_json::{Value, json};

use super::{Extractor, Outcome, SitePage, is_host, parse_int};

pub(crate) static YOUTUBE: Youtube = Youtube;

pub(crate) struct Youtube;

/// The most bytes a JSON blob may occupy before it is treated as malformed.
const MAX_BLOB_BYTES: usize = 5_000_000;
/// The furthest the brace matcher will walk from the opening brace.
const MAX_SCAN_BYTES: usize = 10_000_000;

impl Extractor for Youtube {
    fn read(&self, html: &str, url: &url::Url) -> Outcome {
        if !is_watch_url(url) {
            return Outcome::NoMatch;
        }
        if consent_wall(html) {
            return Outcome::Blocked {
                extractor: "youtube",
                reason: "YouTube answered with a consent wall instead of the watch page",
            };
        }

        let Some(player) = json_blob(html, "ytInitialPlayerResponse") else {
            return Outcome::NoMatch;
        };
        let details = &player["videoDetails"];
        let micro = &player["microformat"]["playerMicroformatRenderer"];

        let video_id = details["videoId"].as_str().unwrap_or_default().to_string();
        let title = details["title"]
            .as_str()
            .or_else(|| micro["title"]["simpleText"].as_str())
            .unwrap_or_default()
            .to_string();
        if video_id.is_empty() && title.is_empty() {
            return Outcome::NoMatch;
        }

        let status = player["playabilityStatus"]["status"]
            .as_str()
            .unwrap_or("OK")
            .to_string();
        let playable = status == "OK";

        let duration_seconds = details["lengthSeconds"]
            .as_str()
            .and_then(parse_int)
            .or_else(|| micro["lengthSeconds"].as_str().and_then(parse_int))
            .unwrap_or(0);
        let channel = details["author"]
            .as_str()
            .or_else(|| micro["ownerChannelName"].as_str())
            .unwrap_or_default()
            .to_string();
        let description = details["shortDescription"]
            .as_str()
            .or_else(|| micro["description"]["simpleText"].as_str())
            .unwrap_or_default()
            .to_string();
        let view_count = details["viewCount"]
            .as_str()
            .and_then(parse_int)
            .or_else(|| micro["viewCount"].as_str().and_then(parse_int))
            .unwrap_or(0);
        let posted_at = micro["uploadDate"]
            .as_str()
            .or_else(|| micro["publishDate"].as_str())
            .unwrap_or_default()
            .to_string();

        // Chapters and captions describe a playable video; on a members-only or age-gated page the
        // fields exist but describe nothing, and reporting them would be inventing detail.
        let chapters = if playable {
            chapters(&json_blob(html, "ytInitialData"))
        } else {
            Vec::new()
        };
        let captions = if playable {
            caption_tracks(&player)
        } else {
            Vec::new()
        };

        let resolved_title = if title.is_empty() {
            video_id.clone()
        } else {
            title
        };
        let mut out = vec![format!("# {resolved_title}"), String::new()];
        if !channel.is_empty() {
            out.push(format!("**Channel:** {channel}"));
        }
        if duration_seconds > 0 {
            out.push(format!(
                "**Duration:** {} ({}s)",
                iso_duration(duration_seconds),
                duration_seconds
            ));
        }
        if view_count > 0 {
            out.push(format!("**Views:** {view_count}"));
        }
        if !posted_at.is_empty() {
            out.push(format!("**Posted:** {posted_at}"));
        }
        if !video_id.is_empty() {
            out.push(format!("**Video ID:** {video_id}"));
        }
        if !playable {
            out.push(format!("**Playability:** {status}"));
        }
        out.push(String::new());
        if !description.trim().is_empty() {
            out.push("## Description".to_string());
            out.push(String::new());
            out.push(description.trim().to_string());
            out.push(String::new());
        }
        if !chapters.is_empty() {
            out.push("## Chapters".to_string());
            for chapter in &chapters {
                out.push(format!(
                    "- {} — {}",
                    timestamp(chapter.start_seconds),
                    chapter.title
                ));
            }
            out.push(String::new());
        }
        if !captions.is_empty() {
            out.push("## Captions".to_string());
            out.push(String::new());
            let names: Vec<&str> = captions
                .iter()
                .map(|track| {
                    if track.name.is_empty() {
                        track.language_code.as_str()
                    } else {
                        track.name.as_str()
                    }
                })
                .collect();
            out.push(format!("Available caption tracks: {}", names.join(", ")));
            out.push(String::new());
        }

        let record = json!({
            "kind": "video",
            "video_id": video_id,
            "channel": channel,
            "duration": iso_duration(duration_seconds),
            "duration_seconds": duration_seconds,
            "view_count": view_count,
            "posted_at": posted_at,
            "playability_status": status,
            "chapters": chapters.iter().map(|chapter| json!({
                "start": chapter.start_seconds,
                "title": chapter.title,
            })).collect::<Vec<_>>(),
            "caption_tracks": captions.iter().map(|track| json!({
                "language_code": track.language_code,
                "kind": track.kind,
                "name": track.name,
                "base_url": track.base_url,
            })).collect::<Vec<_>>(),
            // Always empty: see the module docs. Present so the shape is complete.
            "transcript": [],
        });

        Outcome::Hit(SitePage {
            extractor: "youtube",
            title: resolved_title,
            markdown: out.join("\n").trim().to_string(),
            content_html: String::new(),
            record,
        })
    }
}

struct Chapter {
    start_seconds: i64,
    title: String,
}

struct CaptionTrack {
    language_code: String,
    kind: String,
    name: String,
    base_url: String,
}

/// `/watch?v=…`, plus the `youtu.be/<id>` short form.
fn is_watch_url(url: &url::Url) -> bool {
    if is_host(url, "youtu.be") {
        return !url.path().trim_matches('/').is_empty();
    }
    let watch_host = [
        "youtube.com",
        "www.youtube.com",
        "m.youtube.com",
        "music.youtube.com",
    ]
    .iter()
    .any(|host| is_host(url, host));
    watch_host && url.path() == "/watch" && url.query_pairs().any(|(key, _)| key == "v")
}

/// A consent interstitial has no player payload; it is a page on the same host that is not the video.
fn consent_wall(html: &str) -> bool {
    html.contains("consent.youtube.com") && !html.contains("ytInitialPlayerResponse")
}

/// The JSON object that follows `marker`, matched by braces with strings and escapes skipped.
fn json_blob(html: &str, marker: &str) -> Option<Value> {
    let start = html.find(marker)?;
    let open = html[start..].find('{')? + start;
    let limit = html.len().min(open + MAX_SCAN_BYTES);
    let bytes = html.as_bytes();

    let mut depth = 0usize;
    let mut in_string = false;
    let mut escaped = false;
    let mut end = None;
    for (offset, byte) in bytes[open..limit].iter().enumerate() {
        if escaped {
            escaped = false;
            continue;
        }
        match byte {
            b'\\' if in_string => escaped = true,
            b'"' => in_string = !in_string,
            b'{' if !in_string => depth += 1,
            b'}' if !in_string => {
                depth -= 1;
                if depth == 0 {
                    end = Some(open + offset);
                    break;
                }
            }
            _ => {}
        }
    }
    let end = end?;
    if end - open > MAX_BLOB_BYTES {
        return None;
    }
    serde_json::from_str(html.get(open..=end)?).ok()
}

/// Chapters, when the page carries the description-chapters marker.
fn chapters(data: &Option<Value>) -> Vec<Chapter> {
    let Some(data) = data else {
        return Vec::new();
    };
    let Some(markers) = data
        .pointer(
            "/playerOverlays/playerOverlayRenderer/decoratedPlayerBarRenderer/\
             decoratedPlayerBarRenderer/playerBar/multiMarkersPlayerBarRenderer/markersMap",
        )
        .and_then(Value::as_array)
    else {
        return Vec::new();
    };
    for entry in markers {
        if entry["key"] != "DESCRIPTION_CHAPTERS" {
            continue;
        }
        let Some(list) = entry["value"]["chapters"].as_array() else {
            continue;
        };
        return list
            .iter()
            .filter_map(|raw| {
                let renderer = &raw["chapterRenderer"];
                let title = renderer["title"]["simpleText"].as_str()?.to_string();
                let millis = renderer["timeRangeStartMillis"].as_i64().unwrap_or(0);
                Some(Chapter {
                    start_seconds: millis / 1000,
                    title,
                })
            })
            .collect();
    }
    Vec::new()
}

fn caption_tracks(player: &Value) -> Vec<CaptionTrack> {
    let Some(tracks) = player
        .pointer("/captions/playerCaptionsTracklistRenderer/captionTracks")
        .and_then(Value::as_array)
    else {
        return Vec::new();
    };
    tracks
        .iter()
        .filter_map(|track| {
            let base_url = track["baseUrl"].as_str()?;
            // The URL comes from page-controlled JSON and is handed to a caller that may fetch it.
            // Only HTTPS on YouTube's own media hosts is emitted.
            if !safe_caption_url(base_url) {
                return None;
            }
            Some(CaptionTrack {
                language_code: track["languageCode"]
                    .as_str()
                    .unwrap_or_default()
                    .to_string(),
                kind: track["kind"].as_str().unwrap_or_default().to_string(),
                name: track["name"]["simpleText"]
                    .as_str()
                    .unwrap_or_default()
                    .to_string(),
                base_url: base_url.to_string(),
            })
        })
        .collect()
}

fn safe_caption_url(raw: &str) -> bool {
    let Ok(url) = url::Url::parse(raw) else {
        return false;
    };
    if url.scheme() != "https" {
        return false;
    }
    let Some(host) = url.host_str() else {
        return false;
    };
    let host = host.to_ascii_lowercase();
    host == "youtube.com"
        || host.ends_with(".youtube.com")
        || host == "googlevideo.com"
        || host.ends_with(".googlevideo.com")
}

/// `PT1H2M3S`, the ISO-8601 duration the reference reports.
fn iso_duration(seconds: i64) -> String {
    if seconds <= 0 {
        return "PT0S".to_string();
    }
    let (hours, minutes, seconds) = (seconds / 3600, (seconds % 3600) / 60, seconds % 60);
    let mut out = String::from("PT");
    if hours > 0 {
        out.push_str(&format!("{hours}H"));
    }
    if minutes > 0 {
        out.push_str(&format!("{minutes}M"));
    }
    if seconds > 0 || (hours == 0 && minutes == 0) {
        out.push_str(&format!("{seconds}S"));
    }
    out
}

/// `83` → `01:23`, `3723` → `01:02:03`.
fn timestamp(seconds: i64) -> String {
    if seconds < 0 {
        return "00:00".to_string();
    }
    let (hours, minutes, seconds) = (seconds / 3600, (seconds % 3600) / 60, seconds % 60);
    if hours > 0 {
        format!("{hours:02}:{minutes:02}:{seconds:02}")
    } else {
        format!("{minutes:02}:{seconds:02}")
    }
}
