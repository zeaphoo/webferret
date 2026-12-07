//! URL canonicalisation, crawl scope, and the deterministic URL ↔ mirror-path contract.
//!
//! The mapping is pure. A page worker can rewrite a link to an asset's local path before the asset is
//! downloaded because both sides agree where the bytes will live. Two spellings of one resource — a
//! directory and its `index.html`, `http` and `https`, a query variant — collapse or separate here,
//! and nowhere else.
//!
//! The registrable-domain test uses a curated multi-part-suffix table rather than the full Public
//! Suffix List. It covers the suffixes a web mirror actually meets and falls back to the last two
//! labels; a wrong answer makes an asset policy conservative (leaves an asset remote), never unsafe.

use std::path::{Component, Path, PathBuf};

use percent_encoding::{AsciiSet, CONTROLS, percent_decode_str, utf8_percent_encode};
use sha2::{Digest, Sha256};
use url::Url;

/// Reserved directory name used when the caller does not supply one.
pub const DEFAULT_RESERVED: &str = "_ferret";

/// Characters that must be percent-encoded in a mirror filename.
///
/// The set is the union of URL path delimiters and Windows' illegal filename characters, plus `%`
/// itself so a name cannot be read as an existing escape by a second decode.
const FILENAME_SET: &AsciiSet = &CONTROLS
    .add(b'/')
    .add(b'\\')
    .add(b':')
    .add(b'*')
    .add(b'?')
    .add(b'"')
    .add(b'<')
    .add(b'>')
    .add(b'|')
    .add(b'%')
    .add(b' ');

/// The extension set that marks a link as a file rather than a page.
const BINARY_EXTENSIONS: &[&str] = &[
    ".pdf", ".zip", ".gz", ".tar", ".tgz", ".rar", ".7z", ".dmg", ".exe", ".msi", ".png", ".jpg",
    ".jpeg", ".gif", ".webp", ".svg", ".ico", ".bmp", ".avif", ".mp3", ".mp4", ".webm", ".mov",
    ".avi", ".wav", ".ogg", ".flac", ".woff", ".woff2", ".ttf", ".otf", ".eot", ".css", ".js",
    ".json", ".xml", ".rss", ".doc", ".docx", ".xls", ".xlsx", ".ppt", ".pptx", ".csv", ".txt",
];

/// Multi-label public suffixes this build recognises. It is deliberately short: each entry is a
/// case where "the last two labels are the site" would be wrong in a way that changes asset policy.
const MULTI_PART_SUFFIXES: &[&str] = &[
    "co.uk", "org.uk", "ac.uk", "gov.uk", "me.uk", "ltd.uk", "plc.uk", "net.uk", "sch.uk",
    "com.au", "net.au", "org.au", "edu.au", "gov.au", "id.au", "asn.au", "com.br", "net.br",
    "org.br", "gov.br", "edu.br", "com.cn", "net.cn", "org.cn", "gov.cn", "edu.cn", "com.tw",
    "net.tw", "org.tw", "com.hk", "net.hk", "org.hk", "com.sg", "net.sg", "org.sg", "com.my",
    "net.my", "org.my", "co.jp", "ne.jp", "or.jp", "ac.jp", "go.jp", "co.kr", "ne.kr", "or.kr",
    "co.nz", "net.nz", "org.nz", "govt.nz", "co.za", "net.za", "org.za", "co.in", "net.in",
    "org.in", "firm.in", "gen.in", "ind.in", "com.mx", "net.mx", "org.mx", "com.ar", "net.ar",
    "org.ar", "com.tr", "net.tr", "org.tr", "com.sa", "net.sa", "org.sa", "co.id", "net.id",
    "or.id", "web.id", "co.il", "net.il", "org.il", "com.ua", "net.ua", "org.ua", "com.pl",
    "net.pl", "org.pl", "com.ru", "net.ru", "org.ru", "co.th", "in.th", "or.th", "com.vn",
    "net.vn", "org.vn", "com.ph", "net.ph", "org.ph", "com.pk", "net.pk", "org.pk",
];

/// One crawl's scope rules.
#[derive(Debug, Clone, Default)]
pub struct Scope {
    /// Treat subdomains of the seed host as the same site.
    pub include_subdomains: bool,
    /// Only paths under this prefix, e.g. `/docs`.
    pub prefix: Option<String>,
    /// Paths at or under these prefixes, e.g. `/private`.
    pub exclude: Vec<String>,
}

/// Why a URL could not be turned into a mirror path.
#[derive(Debug, thiserror::Error)]
pub enum UrlMapError {
    /// The input was empty.
    #[error("empty url")]
    Empty,
    /// The input did not parse as a URL.
    #[error("invalid url {input:?}: {message}")]
    Invalid {
        /// The input text.
        input: String,
        /// The parser's message.
        message: String,
    },
    /// A reference with a scheme the crawl cannot fetch.
    #[error("non-crawlable reference: {0}")]
    NonCrawlable(String),
    /// The URL had no host.
    #[error("url has no host: {0}")]
    Hostless(String),
    /// A path segment would escape the mirror root or contain a separator.
    #[error("unsafe path segment in {0:?}")]
    UnsafePath(String),
}

/// The URL → mirror-path mapper.
#[derive(Debug, Clone)]
pub struct UrlMap {
    seed: Url,
    seed_host: String,
    reserved: String,
    scope: Scope,
}

impl UrlMap {
    /// Build a map for `seed`.
    pub fn new(seed: Url, reserved: impl Into<String>, scope: Scope) -> Self {
        let seed_host = seed.host_str().unwrap_or_default().to_ascii_lowercase();
        Self {
            seed,
            seed_host,
            reserved: reserved.into(),
            scope,
        }
    }

    /// Parse a command-line seed. A bare host is assumed to be HTTPS.
    pub fn parse_seed(input: &str) -> Result<Url, UrlMapError> {
        let trimmed = input.trim();
        if trimmed.is_empty() {
            return Err(UrlMapError::Empty);
        }
        let with_scheme = if trimmed.contains("://") {
            trimmed.to_string()
        } else {
            format!("https://{trimmed}")
        };
        let parsed = Url::parse(&with_scheme).map_err(|error| UrlMapError::Invalid {
            input: input.to_string(),
            message: error.to_string(),
        })?;
        if parsed.host_str().is_none() {
            return Err(UrlMapError::Hostless(input.to_string()));
        }
        if !matches!(parsed.scheme(), "http" | "https") {
            return Err(UrlMapError::NonCrawlable(parsed.scheme().to_string()));
        }
        Ok(canonical(parsed))
    }

    /// Resolve `raw` against `base` and canonicalise it. Fragment-only, non-http and unparseable
    /// references are refused; the caller leaves those links untouched.
    pub fn normalize(&self, base: &Url, raw: &str) -> Result<Url, UrlMapError> {
        let raw = raw.trim();
        if raw.is_empty() {
            return Err(UrlMapError::Empty);
        }
        if raw.starts_with('#') {
            return Err(UrlMapError::NonCrawlable("fragment-only".to_string()));
        }
        let lower = raw.to_ascii_lowercase();
        for bad in [
            "javascript:",
            "mailto:",
            "tel:",
            "data:",
            "blob:",
            "about:",
            "ftp:",
            "sms:",
        ] {
            if lower.starts_with(bad) {
                return Err(UrlMapError::NonCrawlable(
                    bad.trim_end_matches(':').to_string(),
                ));
            }
        }
        let resolved = base.join(raw).map_err(|error| UrlMapError::Invalid {
            input: raw.to_string(),
            message: error.to_string(),
        })?;
        if resolved.host_str().is_none() {
            return Err(UrlMapError::Hostless(raw.to_string()));
        }
        if !matches!(resolved.scheme(), "http" | "https") {
            return Err(UrlMapError::NonCrawlable(resolved.scheme().to_string()));
        }
        Ok(canonical(resolved))
    }

    /// The seed URL.
    #[must_use]
    pub fn seed(&self) -> &Url {
        &self.seed
    }

    /// The seed host, lowercased.
    #[must_use]
    pub fn seed_host(&self) -> &str {
        &self.seed_host
    }

    /// Is this URL in crawl scope?
    #[must_use]
    pub fn in_scope(&self, url: &Url) -> bool {
        if !same_site(&self.seed_host, url, self.scope.include_subdomains) {
            return false;
        }
        if let Some(prefix) = &self.scope.prefix
            && !path_has_prefix(url.path(), prefix)
        {
            return false;
        }
        for exclude in &self.scope.exclude {
            if !exclude.is_empty() && path_has_prefix(url.path(), exclude) {
                return false;
            }
        }
        true
    }

    /// The page's mirror-relative path: a directory index under the URL path, with the query folded
    /// into the filename and a subdomain prefixed so its tree cannot collide with the seed's.
    pub fn page_path(&self, url: &Url) -> Result<PathBuf, UrlMapError> {
        let mut segments = decoded_segments(url)?;
        if matches!(
            segments.last().map(String::as_str),
            Some("index.html" | "index.htm")
        ) {
            segments.pop();
        }
        let leaf = apply_query("index.html", &query_suffix(url.query()));

        let mut path = PathBuf::new();
        let host = url.host_str().unwrap_or_default().to_ascii_lowercase();
        if host != self.seed_host {
            path.push(sanitize_segment(&host));
        }
        for segment in segments {
            path.push(segment);
        }
        path.push(leaf);
        ensure_relative(&path, url)?;
        Ok(path)
    }

    /// The page path with the query removed. Two URLs that differ only by query fold to one key, for
    /// reporting real pages separately from their `?q=...` variants.
    pub fn page_path_without_query(&self, url: &Url) -> Result<PathBuf, UrlMapError> {
        let mut url = url.clone();
        url.set_query(None);
        self.page_path(&url)
    }

    /// The asset's mirror-relative path, under the reserved directory.
    pub fn asset_path(&self, url: &Url) -> Result<PathBuf, UrlMapError> {
        let mut segments = decoded_segments(url)?;
        let directory_like = url.path().ends_with('/') || segments.is_empty();
        let mut name = if directory_like {
            "index".to_string()
        } else {
            segments.pop().unwrap_or_else(|| "index".to_string())
        };
        name = apply_query(&name, &query_suffix(url.query()));

        let mut path = PathBuf::new();
        path.push(&self.reserved);
        path.push(sanitize_segment(
            &url.host_str().unwrap_or_default().to_ascii_lowercase(),
        ));
        for segment in segments {
            path.push(segment);
        }
        path.push(name);
        ensure_relative(&path, url)?;
        Ok(path)
    }

    /// A relative link from the directory containing `from_file` to `to_file`.
    ///
    /// Both are mirror-relative paths. The result always uses `/`, because it goes into HTML or CSS,
    /// not into the filesystem API.
    #[must_use]
    pub fn relative(&self, from_file: &Path, to_file: &Path) -> String {
        let from_string = from_file
            .parent()
            .unwrap_or_else(|| Path::new(""))
            .to_string_lossy()
            .into_owned();
        let to_string = to_file.to_string_lossy().into_owned();
        let from_dir: Vec<&str> = from_string
            .split('/')
            .filter(|part| !part.is_empty())
            .collect();
        let to: Vec<&str> = to_string
            .split('/')
            .filter(|part| !part.is_empty())
            .collect();

        let mut common = 0;
        while common < from_dir.len() && common < to.len() && from_dir[common] == to[common] {
            common += 1;
        }
        let mut parts: Vec<String> =
            std::iter::repeat_n("..".to_string(), from_dir.len() - common).collect();
        parts.extend(to[common..].iter().map(|part| (*part).to_string()));
        if parts.is_empty() {
            ".".to_string()
        } else {
            parts.join("/")
        }
    }

    /// Whether a link target should be rendered as a page rather than downloaded as a file.
    #[must_use]
    pub fn likely_page(url: &Url) -> bool {
        let extension = extension(url);
        !BINARY_EXTENSIONS.contains(&extension.as_str())
    }

    /// Whether `url` shares the seed's registrable domain.
    #[must_use]
    pub fn same_registrable_domain(&self, url: &Url) -> bool {
        let Some(other) = url.host_str() else {
            return false;
        };
        same_registrable_domain(&self.seed_host, other)
    }
}

fn canonical(mut url: Url) -> Url {
    url.set_fragment(None);
    let default_port = match url.scheme() {
        "http" => Some(80),
        "https" => Some(443),
        _ => None,
    };
    if url.port() == default_port {
        url.set_port(None).ok();
    }
    url
}

fn decoded_segments(url: &Url) -> Result<Vec<String>, UrlMapError> {
    let mut out = Vec::new();
    for raw in url.path().split('/') {
        if raw.is_empty() {
            continue;
        }
        let decoded = percent_decode_str(raw).decode_utf8_lossy().into_owned();
        if decoded == "." || decoded == ".." {
            return Err(UrlMapError::UnsafePath(url.to_string()));
        }
        if decoded.contains('/') || decoded.contains('\\') || decoded.contains('\0') {
            return Err(UrlMapError::UnsafePath(url.to_string()));
        }
        out.push(sanitize_segment(&decoded));
    }
    Ok(out)
}

fn sanitize_segment(segment: &str) -> String {
    // A case-insensitive filesystem would fold `/A` and `/a` onto one file. Give a segment that
    // contains an uppercase character a stable suffix, so the two URLs remain distinct without
    // changing lower-case paths.
    let segment = case_safe(segment);
    let encoded = utf8_percent_encode(&segment, FILENAME_SET).to_string();
    if encoded.len() <= 200 {
        return encoded;
    }

    // Keep a sensible suffix and enough of the readable start, then a stable hash of the whole
    // segment. Truncating alone would let two long URLs collide.
    let extension = encoded
        .rfind('.')
        .filter(|dot| encoded.len() - dot <= 16)
        .map(|dot| encoded[dot..].to_string())
        .unwrap_or_default();
    let keep = 200usize.saturating_sub(extension.len() + 16);
    let mut end = keep.min(encoded.len());
    while !encoded.is_char_boundary(end) {
        end -= 1;
    }
    let mut digest = Sha256::new();
    digest.update(segment.as_bytes());
    let hash = format!("{:x}", digest.finalize());
    format!("{}__h-{}{}", &encoded[..end], &hash[..8], extension)
}

fn case_safe(segment: &str) -> String {
    if !segment.chars().any(char::is_uppercase) {
        return segment.to_string();
    }
    let mut digest = Sha256::new();
    digest.update(segment.as_bytes());
    let hash = format!("{:x}", digest.finalize());
    let tag = format!("__c-{}", &hash[..6]);
    match segment.rfind('.') {
        Some(dot) if dot > 0 => format!("{}{}{}", &segment[..dot], tag, &segment[dot..]),
        _ => format!("{segment}{tag}"),
    }
}

fn query_suffix(query: Option<&str>) -> String {
    match query {
        None | Some("") => String::new(),
        Some(query) => {
            let mut digest = Sha256::new();
            digest.update(query.as_bytes());
            let hash = format!("{:x}", digest.finalize());
            format!("__q-{}", &hash[..6])
        }
    }
}

fn apply_query(name: &str, suffix: &str) -> String {
    if suffix.is_empty() {
        return name.to_string();
    }
    match name.rfind('.') {
        Some(dot) if dot > 0 => format!("{}{}{}", &name[..dot], suffix, &name[dot..]),
        _ => format!("{name}{suffix}"),
    }
}

fn ensure_relative(path: &Path, url: &Url) -> Result<(), UrlMapError> {
    if path.components().any(|component| {
        matches!(
            component,
            Component::ParentDir | Component::RootDir | Component::Prefix(_)
        )
    }) {
        return Err(UrlMapError::UnsafePath(url.to_string()));
    }
    Ok(())
}

fn same_site(seed_host: &str, url: &Url, include_subdomains: bool) -> bool {
    let Some(host) = url.host_str() else {
        return false;
    };
    let host = host.to_ascii_lowercase();
    if host == seed_host {
        return true;
    }
    include_subdomains && host.ends_with(&format!(".{seed_host}"))
}

fn path_has_prefix(path: &str, prefix: &str) -> bool {
    if prefix.is_empty() {
        return false;
    }
    let prefix = if prefix.starts_with('/') {
        prefix.to_string()
    } else {
        format!("/{prefix}")
    };
    if path == prefix || path == prefix.trim_end_matches('/') {
        return true;
    }
    let with_slash = if prefix.ends_with('/') {
        prefix
    } else {
        format!("{prefix}/")
    };
    path.starts_with(&with_slash)
}

fn extension(url: &Url) -> String {
    let last = url
        .path()
        .trim_end_matches('/')
        .rsplit('/')
        .next()
        .unwrap_or_default();
    match last.rsplit_once('.') {
        Some((_, extension)) => format!(".{}", extension.to_ascii_lowercase()),
        None => String::new(),
    }
}

fn same_registrable_domain(seed_host: &str, other: &str) -> bool {
    let seed_host = seed_host.to_ascii_lowercase();
    let other = other.to_ascii_lowercase();
    if seed_host == other {
        return true;
    }
    match (registrable_domain(&seed_host), registrable_domain(&other)) {
        (Some(left), Some(right)) => left == right,
        _ => false,
    }
}

fn registrable_domain(host: &str) -> Option<String> {
    let host = host.trim_end_matches('.').to_ascii_lowercase();
    if host.parse::<std::net::IpAddr>().is_ok() || !host.contains('.') {
        return None;
    }
    let labels: Vec<&str> = host.split('.').collect();
    let suffix_len = if labels.len() >= 3
        && MULTI_PART_SUFFIXES.contains(&labels[labels.len() - 2..].join(".").as_str())
    {
        3
    } else {
        2
    };
    if labels.len() < suffix_len {
        return None;
    }
    Some(labels[labels.len() - suffix_len..].join("."))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn map() -> UrlMap {
        UrlMap::new(
            UrlMap::parse_seed("https://example.com/").expect("seed"),
            "_ferret",
            Scope::default(),
        )
    }

    fn page(url: &str) -> String {
        map()
            .page_path(&Url::parse(url).expect("url"))
            .expect("path")
            .display()
            .to_string()
    }

    fn asset(url: &str) -> String {
        map()
            .asset_path(&Url::parse(url).expect("url"))
            .expect("path")
            .display()
            .to_string()
    }

    #[test]
    fn a_bare_host_becomes_https() {
        assert_eq!(
            UrlMap::parse_seed("example.com").expect("seed").as_str(),
            "https://example.com/"
        );
        assert_eq!(
            UrlMap::parse_seed("HTTP://Example.COM:80/A")
                .expect("seed")
                .as_str(),
            "http://example.com/A"
        );
    }

    #[test]
    fn an_empty_seed_is_refused() {
        assert!(matches!(UrlMap::parse_seed("  "), Err(UrlMapError::Empty)));
    }

    #[test]
    fn non_http_references_are_refused() {
        let base = Url::parse("https://example.com/a").expect("base");
        for raw in [
            "mailto:a@b.com",
            "javascript:void(0)",
            "#top",
            "data:text/plain,x",
        ] {
            assert!(map().normalize(&base, raw).is_err(), "{raw}");
        }
    }

    #[test]
    fn relative_references_resolve_against_the_base() {
        let base = Url::parse("https://example.com/docs/intro").expect("base");
        assert_eq!(
            map()
                .normalize(&base, "../guide")
                .expect("resolve")
                .as_str(),
            "https://example.com/guide"
        );
        assert_eq!(
            map()
                .normalize(&base, "/a/b/../c")
                .expect("resolve")
                .as_str(),
            "https://example.com/a/c"
        );
    }

    #[test]
    fn a_directory_and_its_index_are_one_page() {
        assert_eq!(page("https://example.com/"), "index.html");
        assert_eq!(page("https://example.com/index.html"), "index.html");
        assert_eq!(page("https://example.com/docs/"), "docs/index.html");
        assert_eq!(page("https://example.com/docs"), "docs/index.html");
        assert_eq!(
            page("https://example.com/docs/index.html"),
            "docs/index.html"
        );
    }

    #[test]
    fn query_variants_get_distinct_files() {
        let first = page("https://example.com/search?q=rust");
        let second = page("https://example.com/search?q=go");
        assert_ne!(first, second);
        assert!(first.starts_with("search/index__q-"), "{first}");
        assert!(first.ends_with(".html"), "{first}");
    }

    #[test]
    fn a_subdomain_page_has_a_host_prefix() {
        let map = UrlMap::new(
            UrlMap::parse_seed("https://example.com/").expect("seed"),
            "_ferret",
            Scope {
                include_subdomains: true,
                ..Scope::default()
            },
        );
        let url = Url::parse("https://docs.example.com/start").expect("url");
        assert_eq!(
            map.page_path(&url).expect("path").display().to_string(),
            "docs.example.com/start/index.html"
        );
    }

    #[test]
    fn assets_live_under_the_reserved_directory() {
        assert_eq!(
            asset("https://example.com/img/logo.png"),
            "_ferret/example.com/img/logo.png"
        );
        assert_eq!(
            asset("https://cdn.example.net/a.css?v=1"),
            "_ferret/cdn.example.net/a__q-a798de.css"
        );
    }

    #[test]
    fn a_nested_page_links_to_a_root_asset() {
        let map = map();
        assert_eq!(
            map.relative(
                Path::new("docs/start.html"),
                Path::new("_ferret/example.com/logo.png")
            ),
            "../_ferret/example.com/logo.png"
        );
        assert_eq!(
            map.relative(Path::new("index.html"), Path::new("docs/start/index.html")),
            "docs/start/index.html"
        );
    }

    #[test]
    fn no_mapped_path_escapes_the_root() {
        let normalized = Url::parse("https://example.com/../../etc/passwd").expect("url");
        let path = map()
            .page_path(&normalized)
            .expect("safe after normalization");
        assert!(!path.to_string_lossy().contains(".."), "{path:?}");

        let encoded = Url::parse("https://example.com/a/%2e%2e/b").expect("url");
        assert!(
            !map()
                .page_path(&encoded)
                .expect("safe")
                .to_string_lossy()
                .contains("..")
        );
    }

    #[test]
    fn case_variants_do_not_collide_on_a_case_insensitive_filesystem() {
        let upper = page("https://example.com/Docs");
        let lower = page("https://example.com/docs");
        assert_ne!(
            upper, lower,
            "the two URLs must not fold to one output file"
        );
        assert!(upper.contains("__c-"), "{upper}");
        assert!(!lower.contains("__c-"), "{lower}");
        assert_eq!(
            page("https://example.com/Docs"),
            upper,
            "the suffix must be stable"
        );
    }

    #[test]
    fn a_long_segment_keeps_a_stable_suffix() {
        let url = Url::parse(&format!("https://example.com/{}", "a".repeat(300))).expect("url");
        let first = page(url.as_str());
        let second = page(url.as_str());
        assert_eq!(first, second);
        let segment = first.split('/').next().unwrap_or_default();
        assert!(segment.len() <= 200, "{}", segment.len());
        assert!(first.contains("__h-"));
    }

    #[test]
    fn an_illegal_filename_character_is_encoded() {
        let url = Url::parse("https://example.com/a:b*c%3F.txt").expect("url");
        let path = page(url.as_str());
        assert!(path.contains("a%3Ab%2Ac%3F.txt"), "{path}");
    }

    #[test]
    fn scope_matches_the_seed_site() {
        let map = map();
        assert!(map.in_scope(&Url::parse("https://example.com/a").expect("url")));
        assert!(!map.in_scope(&Url::parse("https://other.com/a").expect("url")));
        assert!(!map.in_scope(&Url::parse("https://sub.example.com/a").expect("url")));
        let sub = UrlMap::new(
            UrlMap::parse_seed("https://example.com/").expect("seed"),
            "_ferret",
            Scope {
                include_subdomains: true,
                ..Scope::default()
            },
        );
        assert!(sub.in_scope(&Url::parse("https://sub.example.com/a").expect("url")));
    }

    #[test]
    fn a_prefix_does_not_match_a_longer_word() {
        let map = UrlMap::new(
            UrlMap::parse_seed("https://example.com/").expect("seed"),
            "_ferret",
            Scope {
                prefix: Some("/docs".to_string()),
                ..Scope::default()
            },
        );
        assert!(map.in_scope(&Url::parse("https://example.com/docs").expect("url")));
        assert!(map.in_scope(&Url::parse("https://example.com/docs/x").expect("url")));
        assert!(!map.in_scope(&Url::parse("https://example.com/documentation").expect("url")));
    }

    #[test]
    fn an_excluded_prefix_is_refused() {
        let map = UrlMap::new(
            UrlMap::parse_seed("https://example.com/").expect("seed"),
            "_ferret",
            Scope {
                exclude: vec!["/private".to_string()],
                ..Scope::default()
            },
        );
        assert!(!map.in_scope(&Url::parse("https://example.com/private/x").expect("url")));
        assert!(map.in_scope(&Url::parse("https://example.com/a/private/x").expect("url")));
    }

    #[test]
    fn an_unrelated_cdn_is_not_the_same_domain() {
        let map = map();
        assert!(
            map.same_registrable_domain(&Url::parse("https://www.example.com/x").expect("url"))
        );
        assert!(
            map.same_registrable_domain(&Url::parse("https://images.example.com/x").expect("url"))
        );
        assert!(
            !map.same_registrable_domain(&Url::parse("https://cdn-example.net/x").expect("url"))
        );
    }

    #[test]
    fn a_multi_part_suffix_is_not_treated_as_the_site() {
        let map = UrlMap::new(
            UrlMap::parse_seed("https://example.co.uk/").expect("seed"),
            "_ferret",
            Scope::default(),
        );
        assert!(
            map.same_registrable_domain(
                &Url::parse("https://images.example.co.uk/x").expect("url")
            )
        );
        assert!(!map.same_registrable_domain(&Url::parse("https://other.co.uk/x").expect("url")));
    }

    #[test]
    fn a_binary_extension_is_not_a_page() {
        assert!(!UrlMap::likely_page(
            &Url::parse("https://example.com/a.pdf").expect("url")
        ));
        assert!(!UrlMap::likely_page(
            &Url::parse("https://example.com/a.css").expect("url")
        ));
        assert!(UrlMap::likely_page(
            &Url::parse("https://example.com/a").expect("url")
        ));
        assert!(UrlMap::likely_page(
            &Url::parse("https://example.com/").expect("url")
        ));
    }
}
