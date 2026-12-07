//! `use_auth`: borrowing a session the caller already has.
//!
//! Two sources, and no third:
//!
//! - **A storage-state file** (`FERRET_AUTH_STATE_PATH`): the JSON Playwright writes —
//!   `{cookies:[…], origins:[{origin, localStorage:[…]}]}`. Cookies go in with `Network.setCookies`;
//!   localStorage goes in with `DOMStorage.setDOMStorageItem`, which needs no navigation and so
//!   never touches the origin with the stored credentials still in the URL.
//! - **A running Chrome** (`FERRET_CDP_URL`): attach over DevTools and use the human's live context.
//!   Nothing is copied, so the session cannot outlive the browser it belongs to.
//!
//! There is deliberately no "copy my Chrome profile" path. A profile is hundreds of megabytes of
//! unrelated secrets, and copying it is a data-handling decision this tool should not make on a
//! caller's behalf; attaching to a Chrome the human started is the same capability with a smaller
//! blast radius.
//!
//! Neither source configured is a **machine failure**, not a page failure: the same URL is readable
//! once `use_auth` has something to borrow, and caching it as unreadable would hide the fix.

use chromiumoxide::cdp::browser_protocol::dom_storage::{
    self, GetDomStorageItemsParams, StorageId,
};
use chromiumoxide::cdp::browser_protocol::network::{
    CookieParam, CookieSameSite, SetCookiesParams, TimeSinceEpoch,
};
use chromiumoxide::cdp::browser_protocol::storage::GetCookiesParams as GetAllCookiesParams;
use serde::Deserialize;

/// A storage-state file, read.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct AuthState {
    pub cookies: Vec<CookieSeed>,
    pub origins: Vec<OriginStorage>,
}

/// One cookie from the file.
#[derive(Debug, Clone, PartialEq)]
pub struct CookieSeed {
    pub name: String,
    pub value: String,
    pub domain: Option<String>,
    pub path: Option<String>,
    /// Seconds since the epoch; `None` for a session cookie (the file's `-1`).
    pub expires: Option<f64>,
    pub http_only: bool,
    pub secure: bool,
    /// `Strict`, `Lax`, `None`, or absent.
    pub same_site: Option<CookieSameSiteWire>,
}

/// The file's spelling of `sameSite`. Kept as its own enum so a case-insensitive file still parses
/// without leaking the CDP enum into the parser's tests.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CookieSameSiteWire {
    Strict,
    Lax,
    None,
}

impl CookieSameSiteWire {
    fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "strict" => Some(Self::Strict),
            "lax" => Some(Self::Lax),
            "none" => Some(Self::None),
            _ => None,
        }
    }

    fn to_cdp(self) -> CookieSameSite {
        match self {
            Self::Strict => CookieSameSite::Strict,
            Self::Lax => CookieSameSite::Lax,
            Self::None => CookieSameSite::None,
        }
    }
}

/// One origin's local storage.
#[derive(Debug, Clone, PartialEq)]
pub struct OriginStorage {
    pub origin: String,
    pub local_storage: Vec<(String, String)>,
}

impl AuthState {
    /// Whether there is anything to install.
    pub fn is_empty(&self) -> bool {
        self.cookies.is_empty() && self.origins.is_empty()
    }
}

/// What installing a state achieved. Reported rather than assumed: a cookie the browser refused is
/// a session that will look logged-out, and a caller deserves the number.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct AuthApplied {
    pub cookies: usize,
    pub storage_items: usize,
}

// ---- the file ------------------------------------------------------------------------------

#[derive(Debug, Deserialize)]
struct RawState {
    #[serde(default)]
    cookies: Vec<RawCookie>,
    #[serde(default)]
    origins: Vec<RawOrigin>,
}

#[derive(Debug, Deserialize)]
struct RawCookie {
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    value: Option<String>,
    #[serde(default)]
    domain: Option<String>,
    #[serde(default)]
    path: Option<String>,
    #[serde(default)]
    expires: Option<f64>,
    #[serde(default, rename = "httpOnly")]
    http_only: Option<bool>,
    #[serde(default)]
    secure: Option<bool>,
    #[serde(default, rename = "sameSite")]
    same_site: Option<String>,
}

#[derive(Debug, Deserialize)]
struct RawOrigin {
    #[serde(default)]
    origin: Option<String>,
    #[serde(default, rename = "localStorage")]
    local_storage: Vec<RawItem>,
}

#[derive(Debug, Deserialize)]
struct RawItem {
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    value: Option<String>,
}

/// Read a storage-state file.
///
/// A missing file, unreadable bytes, or a shape that cannot be trusted (a cookie with no name, an
/// origin with no origin) is an error naming the file. The alternative — starting a browser with an
/// empty session and letting the caller debug a login wall — is a worse failure with less
/// information.
pub fn read_state(path: &std::path::Path) -> Result<AuthState, String> {
    let text = std::fs::read_to_string(path).map_err(|error| {
        format!(
            "auth state file could not be read at {}: {error}",
            path.display()
        )
    })?;
    let raw: RawState = serde_json::from_str(&text).map_err(|error| {
        format!(
            "auth state file at {} is not Playwright storage-state JSON: {error}",
            path.display()
        )
    })?;
    let mut state = AuthState::default();
    for (index, cookie) in raw.cookies.into_iter().enumerate() {
        let name = cookie
            .name
            .filter(|name| !name.is_empty())
            .ok_or_else(|| format!("auth state cookie {index} has no name"))?;
        let value = cookie
            .value
            .ok_or_else(|| format!("auth state cookie {index} ({name}) has no value"))?;
        state.cookies.push(CookieSeed {
            name,
            value,
            domain: cookie.domain.filter(|domain| !domain.is_empty()),
            path: cookie.path.filter(|path| !path.is_empty()),
            // Playwright writes `-1` for a session cookie; anything at or below zero is "session".
            expires: cookie.expires.filter(|expires| *expires > 0.0),
            http_only: cookie.http_only.unwrap_or(false),
            secure: cookie.secure.unwrap_or(false),
            same_site: cookie
                .same_site
                .as_deref()
                .and_then(CookieSameSiteWire::parse),
        });
    }
    for (index, raw_origin) in raw.origins.into_iter().enumerate() {
        let origin = raw_origin
            .origin
            .filter(|origin| !origin.is_empty())
            .ok_or_else(|| format!("auth state origin {index} has no origin"))?;
        let mut local_storage = Vec::with_capacity(raw_origin.local_storage.len());
        for (item_index, item) in raw_origin.local_storage.into_iter().enumerate() {
            let name = item.name.filter(|name| !name.is_empty()).ok_or_else(|| {
                format!("auth state origin {origin} item {item_index} has no name")
            })?;
            local_storage.push((name, item.value.unwrap_or_default()));
        }
        if !local_storage.is_empty() {
            state.origins.push(OriginStorage {
                origin,
                local_storage,
            });
        }
    }
    Ok(state)
}

// ---- installing it -------------------------------------------------------------------------

/// Install cookies and local storage into the browser context the page belongs to.
///
/// Cookies failing is an error: without them the request is anonymous, and pretending otherwise
/// would hide the reason a login wall appears. A single local-storage item the browser refuses is
/// logged and skipped: app state degrades, a session does not.
pub async fn apply(page: &chromiumoxide::Page, state: &AuthState) -> Result<AuthApplied, String> {
    let mut applied = AuthApplied::default();

    if !state.cookies.is_empty() {
        let mut params = Vec::with_capacity(state.cookies.len());
        for cookie in &state.cookies {
            let mut builder = CookieParam::builder()
                .name(cookie.name.clone())
                .value(cookie.value.clone())
                .http_only(cookie.http_only)
                .secure(cookie.secure);
            if let Some(domain) = &cookie.domain {
                builder = builder.domain(domain.clone());
            }
            if let Some(path) = &cookie.path {
                builder = builder.path(path.clone());
            }
            if let Some(expires) = cookie.expires {
                builder = builder.expires(TimeSinceEpoch::new(expires));
            }
            if let Some(same_site) = cookie.same_site {
                builder = builder.same_site(same_site.to_cdp());
            }
            let param = builder
                .build()
                .map_err(|error| format!("could not build cookie {}: {error}", cookie.name))?;
            params.push(param);
        }
        let count = params.len();
        page.execute(SetCookiesParams::new(params))
            .await
            .map_err(|error| format!("browser refused the auth cookies: {error}"))?;
        applied.cookies = count;
    }

    if !state.origins.is_empty() {
        // Tracking has to be enabled before items can be written; a browser that refuses the enable
        // still often accepts the write, so the result is not treated as fatal here.
        if let Err(error) = page.execute(dom_storage::EnableParams {}).await {
            tracing::debug!(error = %error, "DOMStorage.enable did not take; trying the writes anyway");
        }
        for origin in &state.origins {
            for (name, value) in &origin.local_storage {
                let storage_id = StorageId {
                    security_origin: Some(origin.origin.clone()),
                    storage_key: None,
                    is_local_storage: true,
                };
                match page
                    .execute(dom_storage::SetDomStorageItemParams::new(
                        storage_id,
                        name.clone(),
                        value.clone(),
                    ))
                    .await
                {
                    Ok(_) => applied.storage_items += 1,
                    Err(error) => {
                        tracing::warn!(
                            origin = %origin.origin,
                            key = %name,
                            error = %error,
                            "could not install a local-storage item from the auth state"
                        );
                    }
                }
            }
        }
    }

    Ok(applied)
}

/// Read the live session back into a storage state.
///
/// Cookies come from `Network.getAllCookies` — every cookie in the context, not only the origins the
/// file listed, because a login flow sets cookies on domains the caller never named. Local storage is
/// read only for the origins the existing file named: CDP has no "enumerate every origin" call, and
/// inventing one by navigating would touch each site again.
///
/// A local-storage origin that cannot be read is logged and dropped, not fatal: the cookies are the
/// session.
pub async fn snapshot(page: &chromiumoxide::Page, origins: &[String]) -> Result<AuthState, String> {
    let cookies = page
        .execute(GetAllCookiesParams::default())
        .await
        .map_err(|error| format!("could not read the session cookies: {error}"))?
        .cookies
        .clone();

    let mut state = AuthState::default();
    for cookie in cookies {
        let same_site = match cookie.same_site {
            Some(CookieSameSite::Strict) => Some(CookieSameSiteWire::Strict),
            Some(CookieSameSite::Lax) => Some(CookieSameSiteWire::Lax),
            Some(CookieSameSite::None) => Some(CookieSameSiteWire::None),
            None => None,
        };
        state.cookies.push(CookieSeed {
            name: cookie.name,
            value: cookie.value,
            domain: (!cookie.domain.is_empty()).then_some(cookie.domain),
            path: (!cookie.path.is_empty()).then_some(cookie.path),
            expires: (!cookie.session && cookie.expires > 0.0).then_some(cookie.expires),
            http_only: cookie.http_only,
            secure: cookie.secure,
            same_site,
        });
    }

    for origin in origins {
        let storage_id = StorageId {
            security_origin: Some(origin.clone()),
            storage_key: None,
            is_local_storage: true,
        };
        match page
            .execute(GetDomStorageItemsParams::new(storage_id))
            .await
        {
            Ok(items) => {
                let mut local_storage = Vec::new();
                for item in items.entries.clone() {
                    let pair = item.inner();
                    if let [name, value, ..] = pair.as_slice() {
                        local_storage.push((name.clone(), value.clone()));
                    }
                }
                if !local_storage.is_empty() {
                    state.origins.push(OriginStorage {
                        origin: origin.clone(),
                        local_storage,
                    });
                }
            }
            Err(error) => {
                tracing::warn!(
                    origin = %origin,
                    error = %error,
                    "could not read local storage for the auth state"
                );
            }
        }
    }

    Ok(state)
}

/// Write a storage state in the shape the reader accepts.
///
/// Written to a sibling temp file and renamed, with owner-only permissions: a cookie jar is a
/// credential, and a crash halfway through a write must not leave a truncated one.
pub fn write_state(path: &std::path::Path, state: &AuthState) -> Result<(), String> {
    let cookies: Vec<serde_json::Value> = state
        .cookies
        .iter()
        .map(|cookie| {
            serde_json::json!({
                "name": cookie.name,
                "value": cookie.value,
                "domain": cookie.domain.clone().unwrap_or_default(),
                "path": cookie.path.clone().unwrap_or_else(|| "/".to_string()),
                "expires": cookie.expires.unwrap_or(-1.0),
                "httpOnly": cookie.http_only,
                "secure": cookie.secure,
                "sameSite": match cookie.same_site {
                    Some(CookieSameSiteWire::Strict) => Some("Strict"),
                    Some(CookieSameSiteWire::Lax) => Some("Lax"),
                    Some(CookieSameSiteWire::None) => Some("None"),
                    None => None,
                },
            })
        })
        .collect();
    let origins: Vec<serde_json::Value> = state
        .origins
        .iter()
        .map(|origin| {
            serde_json::json!({
                "origin": origin.origin,
                "localStorage": origin
                    .local_storage
                    .iter()
                    .map(|(name, value)| serde_json::json!({ "name": name, "value": value }))
                    .collect::<Vec<_>>(),
            })
        })
        .collect();
    let body = serde_json::to_vec_pretty(&serde_json::json!({
        "cookies": cookies,
        "origins": origins,
    }))
    .map_err(|error| format!("could not serialize the auth state: {error}"))?;

    let temp = path.with_file_name(format!(
        "{}.tmp",
        path.file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| "auth-state".to_string())
    ));
    std::fs::write(&temp, &body)
        .map_err(|error| format!("could not write {}: {error}", temp.display()))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&temp, std::fs::Permissions::from_mode(0o600));
    }
    std::fs::rename(&temp, path)
        .map_err(|error| format!("could not replace {}: {error}", path.display()))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write as _;

    #[test]
    fn a_written_state_round_trips_through_the_reader() {
        let state = AuthState {
            cookies: vec![CookieSeed {
                name: "sid".into(),
                value: "abc".into(),
                domain: Some(".example.com".into()),
                path: Some("/".into()),
                expires: Some(1_893_456_000.0),
                http_only: true,
                secure: true,
                same_site: Some(CookieSameSiteWire::Lax),
            }],
            origins: vec![OriginStorage {
                origin: "https://example.com".into(),
                local_storage: vec![("theme".into(), "dark".into())],
            }],
        };
        let path = std::env::temp_dir().join(format!(
            "ferret-auth-write-{}-{}.json",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        write_state(&path, &state).expect("write");
        let read = read_state(&path).expect("read");
        assert_eq!(read, state);
        let _ = std::fs::remove_file(&path);
    }

    fn state_file(name: &str, contents: &str) -> std::path::PathBuf {
        let path =
            std::env::temp_dir().join(format!("ferret-auth-{}-{name}.json", std::process::id()));
        let mut file = std::fs::File::create(&path).expect("create");
        file.write_all(contents.as_bytes()).expect("write");
        path
    }

    #[test]
    fn a_playwright_file_parses_cookies_and_origins() {
        let path = state_file(
            "ok",
            r#"{
              "cookies": [
                {"name":"sid","value":"abc","domain":".example.com","path":"/",
                 "expires":1893456000,"httpOnly":true,"secure":true,"sameSite":"Lax"},
                {"name":"pref","value":"dark","expires":-1}
              ],
              "origins": [
                {"origin":"https://example.com","localStorage":[{"name":"theme","value":"dark"}]}
              ]
            }"#,
        );
        let state = read_state(&path).expect("parse");
        assert_eq!(state.cookies.len(), 2);
        assert_eq!(state.cookies[0].name, "sid");
        assert_eq!(state.cookies[0].domain.as_deref(), Some(".example.com"));
        assert_eq!(state.cookies[0].expires, Some(1_893_456_000.0));
        assert!(state.cookies[0].http_only);
        assert_eq!(state.cookies[0].same_site, Some(CookieSameSiteWire::Lax));
        assert_eq!(state.cookies[1].expires, None, "-1 is a session cookie");
        assert_eq!(state.origins.len(), 1);
        assert_eq!(
            state.origins[0].local_storage,
            vec![("theme".to_string(), "dark".to_string())]
        );
        assert!(!state.is_empty());
    }

    #[test]
    fn an_empty_file_is_a_usable_but_empty_state() {
        let state = read_state(&state_file("empty", "{}")).expect("parse");
        assert!(state.is_empty());
    }

    #[test]
    fn a_missing_file_names_the_path() {
        let path = std::env::temp_dir().join("ferret-auth-does-not-exist.json");
        let _ = std::fs::remove_file(&path);
        let error = read_state(&path).unwrap_err();
        assert!(error.contains("could not be read"), "{error}");
        assert!(error.contains("ferret-auth-does-not-exist.json"), "{error}");
    }

    #[test]
    fn a_malformed_file_names_the_file_not_the_json() {
        let error = read_state(&state_file("bad", "not json")).unwrap_err();
        assert!(error.contains("storage-state JSON"), "{error}");
    }

    #[test]
    fn a_cookie_without_a_name_is_refused_by_index() {
        let error =
            read_state(&state_file("noname", r#"{"cookies":[{"value":"x"}]}"#)).unwrap_err();
        assert!(error.contains("cookie 0"), "{error}");
    }

    #[test]
    fn an_origin_without_an_origin_is_refused() {
        let error = read_state(&state_file(
            "noorigin",
            r#"{"origins":[{"localStorage":[]}]}"#,
        ))
        .unwrap_err();
        assert!(error.contains("origin 0"), "{error}");
    }

    /// An unknown `sameSite` spelling is read as absent rather than refused: the cookie is still
    /// usable, and the browser's default is what the file was implicitly asking for.
    #[test]
    fn an_unknown_same_site_is_absent() {
        let state = read_state(&state_file(
            "samesite",
            r#"{"cookies":[{"name":"a","value":"b","sameSite":"weird"}]}"#,
        ))
        .expect("parse");
        assert_eq!(state.cookies[0].same_site, None);
    }
}
