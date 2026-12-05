//! SSRF guards, transcribed from the reference's `watch/ssrf.ts`.
//!
//! Two policies, one file, because they must not drift:
//!
//! * [`guard_url`] is the strict one. `watch` applies it because a job **persists**: a loopback
//!   target that a caller could only reach with one deliberate request becomes a URL the tool
//!   re-fetches on a schedule, forever, without anyone asking again.
//! * [`guard_fetch_url`] is the permissive one. `fetch` and `crawl` exempt loopback so that a
//!   local dev server keeps working — the documented promise — while cloud-metadata addresses
//!   stay blocked in every mode, because they are never a legitimate target.
//!
//! Both are applied to the **literal** hostname. A public name that resolves to a blocked address
//! passes here; catching that needs a resolved-address re-check, which the reference runs right
//! before the socket (and on every redirect hop). That is serve-mode work and is not ported yet —
//! said out loud rather than implied by the presence of a guard.
//!
//! DNS rebinding is out of scope in the reference and out of scope here.

/// Why a URL was refused. Machine-readable, because a caller keys behaviour on it and prose is
/// free to be reworded.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SsrfCode {
    InvalidUrl,
    BadProtocol,
    PrivateTarget,
    Metadata,
}

impl SsrfCode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::InvalidUrl => "ssrf_invalid_url",
            Self::BadProtocol => "ssrf_bad_protocol",
            Self::PrivateTarget => "ssrf_private_target",
            Self::Metadata => "ssrf_metadata",
        }
    }
}

/// A refusal: which code, what happened, and what to do instead.
#[derive(Debug, Clone, PartialEq)]
pub struct SsrfRejection {
    pub code: SsrfCode,
    pub reason: String,
    pub hint: String,
}

impl SsrfRejection {
    fn new(code: SsrfCode, reason: impl Into<String>, hint: impl Into<String>) -> Self {
        Self {
            code,
            reason: reason.into(),
            hint: hint.into(),
        }
    }
}

/// What a guard decided.
#[derive(Debug, Clone, PartialEq)]
pub enum Ssrf {
    Allowed(url::Url),
    Refused(SsrfRejection),
}

impl Ssrf {
    pub fn allowed(self) -> Option<url::Url> {
        match self {
            Self::Allowed(url) => Some(url),
            Self::Refused(_) => None,
        }
    }
}

/// `localhost` and the cheap metadata aliases. Rejecting by name is redundant with the address
/// checks and costs nothing, which is the reference's reasoning too.
const PRIVATE_HOSTNAMES: &[&str] = &[
    "localhost",
    "localhost.localdomain",
    "metadata.google.internal",
];

fn parse(raw: &str, field: &str, hint: &str) -> Result<url::Url, SsrfRejection> {
    if raw.trim().is_empty() {
        return Err(SsrfRejection::new(
            SsrfCode::InvalidUrl,
            format!("{field} is required and must be a non-empty string"),
            "Pass a fully qualified http(s) URL.",
        ));
    }
    let parsed = url::Url::parse(raw).map_err(|_| {
        SsrfRejection::new(
            SsrfCode::InvalidUrl,
            format!("{field} is not a valid URL"),
            hint,
        )
    })?;
    if !matches!(parsed.scheme(), "http" | "https") {
        return Err(SsrfRejection::new(
            SsrfCode::BadProtocol,
            format!("{field} uses a forbidden protocol ({}:)", parsed.scheme()),
            "Only http: and https: are allowed.",
        ));
    }
    Ok(parsed)
}

/// The four dotted octets of `host`, if it is a dotted-quad literal.
fn octets(host: &str) -> Option<[u8; 4]> {
    let mut parts = host.split('.');
    let mut out = [0u8; 4];
    for (i, slot) in out.iter_mut().enumerate() {
        let part = parts.next()?;
        if part.is_empty() || part.len() > 3 {
            return None;
        }
        *slot = part.parse::<u8>().ok()?;
        let _ = i;
    }
    parts.next().is_none().then_some(out)
}

/// Loopback, unspecified, RFC 1918, link-local and CGN — the ranges that mean "the machine or its
/// neighbours", plus 169.254/16 which is where cloud metadata endpoints live.
fn is_private_ipv4([a, b, _, _]: [u8; 4]) -> bool {
    a == 0
        || a == 127
        || a == 10
        || (a == 192 && b == 168)
        || (a == 172 && (16..=31).contains(&b))
        || (a == 169 && b == 254)
        || (a == 100 && (64..=127).contains(&b))
}

/// Loopback, unspecified, link-local `fe80::/10`, unique-local `fc00::/7`, and every spelling of
/// an IPv4 address embedded in one — the bypass class the reference's comments enumerate.
///
/// Rust's `url` crate normalises IPv6 hosts, so the `::ffff:7f00:1` forms arrive as real addresses
/// and are re-expanded here rather than pattern-matched as text.
fn is_private_ipv6(host: &str) -> bool {
    let bare = host.trim_matches(['[', ']']).to_ascii_lowercase();
    if let Ok(addr) = bare.parse::<std::net::Ipv6Addr>() {
        if addr.is_loopback() || addr.is_unspecified() {
            return true;
        }
        // fe80::/10 link-local and fc00::/7 unique-local.
        let first = addr.segments()[0];
        if (first & 0xffc0) == 0xfe80 || (first & 0xfe00) == 0xfc00 {
            return true;
        }
        if let Some(v4) = addr.to_ipv4_mapped() {
            return is_private_ipv4(v4.octets());
        }
        // The deprecated IPv4-compatible form (`::7f00:1`), still routed to the embedded
        // address by some kernels — documented as an SSRF bypass class.
        if addr.segments()[..6].iter().all(|s| *s == 0) {
            return is_private_ipv4([
                (addr.segments()[6] >> 8) as u8,
                (addr.segments()[6] & 0xff) as u8,
                (addr.segments()[7] >> 8) as u8,
                (addr.segments()[7] & 0xff) as u8,
            ]);
        }
        return false;
    }
    bare == "::1" || bare == "::"
}

fn host_is_ipv6(host: &str) -> bool {
    host.contains(':') || host.starts_with('[')
}

/// The strict guard: nothing loopback, nothing private, nothing metadata.
pub fn guard_url(raw: &str, field: &str) -> Ssrf {
    let parsed = match parse(
        raw,
        field,
        "Pass a fully qualified http(s) URL (e.g. \"https://example.com/path\").",
    ) {
        Ok(url) => url,
        Err(rejection) => return Ssrf::Refused(rejection),
    };

    let Some(host) = parsed.host_str().map(str::to_ascii_lowercase) else {
        return Ssrf::Refused(SsrfRejection::new(
            SsrfCode::InvalidUrl,
            format!("{field} has no host"),
            "Pass a fully qualified http(s) URL.",
        ));
    };

    if PRIVATE_HOSTNAMES.contains(&host.as_str()) {
        let code = if host == "metadata.google.internal" {
            SsrfCode::Metadata
        } else {
            SsrfCode::PrivateTarget
        };
        return Ssrf::Refused(SsrfRejection::new(
            code,
            format!("{field} hostname is a loopback/private alias ({host})"),
            "Use a public hostname; localhost / metadata aliases are blocked.",
        ));
    }

    if let Some(octets) = octets(&host)
        && is_private_ipv4(octets)
    {
        let code = if octets[0] == 169 && octets[1] == 254 {
            SsrfCode::Metadata
        } else {
            SsrfCode::PrivateTarget
        };
        return Ssrf::Refused(SsrfRejection::new(
            code,
            format!("{field} resolves to a loopback / private IPv4 ({host})"),
            "Public addresses only — 10/8, 127/8, 172.16/12, 192.168/16, 169.254/16, 0.0.0.0 are blocked.",
        ));
    }

    if host_is_ipv6(&host) && is_private_ipv6(&host) {
        return Ssrf::Refused(SsrfRejection::new(
            SsrfCode::PrivateTarget,
            format!("{field} resolves to a loopback / private IPv6 ({host})"),
            "Public addresses only — ::1, fe80::/10, fc00::/7 are blocked.",
        ));
    }

    Ssrf::Allowed(parsed)
}

/// The fetch/crawl guard: loopback is a documented feature, everything else is not.
///
/// `allow_private` (the reference's `WIGOLO_FETCH_ALLOW_PRIVATE`) opens the RFC 1918 and CGN
/// ranges for home LAN devices. Link-local IPv4 stays closed in **every** mode: an instance
/// metadata endpoint is never a fetch target.
pub fn guard_fetch_url(raw: &str, field: &str, allow_private: bool) -> Ssrf {
    let parsed = match parse(
        raw,
        field,
        "Pass a fully qualified http(s) URL (e.g. \"https://example.com/path\").",
    ) {
        Ok(url) => url,
        Err(rejection) => return Ssrf::Refused(rejection),
    };

    let Some(host) = parsed.host_str().map(str::to_ascii_lowercase) else {
        return Ssrf::Refused(SsrfRejection::new(
            SsrfCode::InvalidUrl,
            format!("{field} has no host"),
            "Pass a fully qualified http(s) URL.",
        ));
    };

    if PRIVATE_HOSTNAMES.contains(&host.as_str()) {
        if host == "localhost" || host == "localhost.localdomain" {
            return Ssrf::Allowed(parsed);
        }
        return Ssrf::Refused(SsrfRejection::new(
            SsrfCode::Metadata,
            format!("{field} hostname is a private / metadata alias ({host})"),
            "Use a public hostname; cloud-metadata aliases are blocked.",
        ));
    }

    if let Some(octets) = octets(&host) {
        // Unspecified is never a real target, and client-side it commonly routes to localhost.
        if octets == [0, 0, 0, 0] {
            return Ssrf::Refused(SsrfRejection::new(
                SsrfCode::PrivateTarget,
                format!("{field} resolves to an unspecified IPv4 ({host})"),
                "Specify a real host; 0.0.0.0 is the unspecified address.",
            ));
        }
        // Loopback is allowed for fetch/crawl: the local-dev promise.
        if octets[0] == 127 {
            return Ssrf::Allowed(parsed);
        }
        if octets[0] == 169 && octets[1] == 254 {
            return Ssrf::Refused(SsrfRejection::new(
                SsrfCode::Metadata,
                format!("{field} resolves to a link-local IPv4 ({host})"),
                "Link-local addresses (169.254/16, incl. cloud metadata endpoints) are always blocked.",
            ));
        }
    }

    if !allow_private && let Some(octets) = octets(&host) {
        {
            let range = match octets {
                [10, ..] => Some("10/8"),
                [192, 168, ..] => Some("192.168/16"),
                [172, b, ..] if (16..=31).contains(&b) => Some("172.16/12"),
                [100, b, ..] if (64..=127).contains(&b) => Some("100.64/10"),
                _ => None,
            };
            if let Some(range) = range {
                let kind = if range == "100.64/10" {
                    "CGN"
                } else {
                    "private"
                };
                return Ssrf::Refused(SsrfRejection::new(
                    SsrfCode::PrivateTarget,
                    format!("{field} resolves to a {kind} IPv4 ({host}, {range})"),
                    "Private LAN addresses are blocked by default. Set FERRET_FETCH_ALLOW_PRIVATE=1 \
                     if you need to fetch a home LAN device.",
                ));
            }
        }
    }

    if host_is_ipv6(&host) {
        let bare = host.trim_matches(['[', ']']);
        if bare == "::1" || bare == "0:0:0:0:0:0:0:1" {
            return Ssrf::Allowed(parsed);
        }
        if is_private_ipv6(&host) {
            return Ssrf::Refused(SsrfRejection::new(
                SsrfCode::PrivateTarget,
                format!("{field} resolves to a loopback / private IPv6 ({host})"),
                "Public IPv6 addresses only — ::1, fe80::/10, fc00::/7 are blocked.",
            ));
        }
    }

    Ssrf::Allowed(parsed)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn refused(raw: &str) -> SsrfRejection {
        match guard_url(raw, "url") {
            Ssrf::Refused(r) => r,
            Ssrf::Allowed(url) => panic!("{raw} was allowed as {url}"),
        }
    }

    #[test]
    fn a_public_url_is_allowed() {
        assert!(
            guard_url("https://example.com/a?b=c", "url")
                .allowed()
                .is_some()
        );
        assert!(guard_url("http://1.1.1.1/", "url").allowed().is_some());
    }

    #[test]
    fn schemes_other_than_http_are_refused_by_code() {
        for raw in [
            "file:///etc/passwd",
            "ftp://example.com/",
            "gopher://x/",
            "data:text/plain,hi",
        ] {
            let r = refused(raw);
            assert_eq!(r.code, SsrfCode::BadProtocol, "{raw}");
            assert!(r.reason.contains("forbidden protocol"), "{}", r.reason);
        }
        assert_eq!(refused("").code, SsrfCode::InvalidUrl);
        assert_eq!(refused("not a url").code, SsrfCode::InvalidUrl);
    }

    #[test]
    fn loopback_and_private_ipv4_are_refused() {
        for (raw, code) in [
            ("http://127.0.0.1/", SsrfCode::PrivateTarget),
            ("http://127.1.2.3:8080/x", SsrfCode::PrivateTarget),
            ("http://0.0.0.0/", SsrfCode::PrivateTarget),
            ("http://10.1.2.3/", SsrfCode::PrivateTarget),
            ("http://192.168.1.1/", SsrfCode::PrivateTarget),
            ("http://172.16.0.1/", SsrfCode::PrivateTarget),
            (
                "http://169.254.169.254/latest/meta-data/",
                SsrfCode::Metadata,
            ),
            ("http://localhost:3000/", SsrfCode::PrivateTarget),
            ("http://metadata.google.internal/", SsrfCode::Metadata),
        ] {
            assert_eq!(refused(raw).code, code, "{raw}");
        }
    }

    #[test]
    fn private_ipv6_in_every_spelling_is_refused() {
        for raw in [
            "http://[::1]/",
            "http://[::]/",
            "http://[fe80::1]/",
            "http://[fd00::1]/",
            "http://[::ffff:127.0.0.1]/",
        ] {
            let r = refused(raw);
            assert_eq!(r.code, SsrfCode::PrivateTarget, "{raw}: {}", r.reason);
        }
        assert!(
            guard_url("http://[2606:4700::1111]/", "url")
                .allowed()
                .is_some()
        );
    }

    #[test]
    fn the_fetch_guard_lets_local_development_through() {
        assert!(
            guard_fetch_url("http://localhost:3000/", "url", false)
                .allowed()
                .is_some()
        );
        assert!(
            guard_fetch_url("http://127.0.0.1:8080/", "url", false)
                .allowed()
                .is_some()
        );
        assert!(
            guard_fetch_url("http://[::1]:8080/", "url", false)
                .allowed()
                .is_some()
        );
    }

    #[test]
    fn the_fetch_guard_keeps_metadata_blocked_in_every_mode() {
        for allow_private in [false, true] {
            match guard_fetch_url("http://169.254.169.254/", "url", allow_private) {
                Ssrf::Refused(r) => assert_eq!(r.code, SsrfCode::Metadata),
                Ssrf::Allowed(_) => panic!("metadata must never be allowed"),
            }
        }
    }

    #[test]
    fn the_fetch_guard_opens_private_ranges_only_on_request() {
        assert!(matches!(
            guard_fetch_url("http://192.168.1.10/", "url", false),
            Ssrf::Refused(_)
        ));
        assert!(
            guard_fetch_url("http://192.168.1.10/", "url", true)
                .allowed()
                .is_some()
        );
        // 0.0.0.0 is refused even then: it is not a LAN device, it is "all interfaces".
        assert!(matches!(
            guard_fetch_url("http://0.0.0.0/", "url", true),
            Ssrf::Refused(_)
        ));
    }

    #[test]
    fn the_two_guards_differ_on_exactly_loopback() {
        let loopback = "http://127.0.0.1:3000/";
        assert!(guard_url(loopback, "url").allowed().is_none());
        assert!(guard_fetch_url(loopback, "url", false).allowed().is_some());
        let private = "http://10.0.0.5/";
        assert!(guard_url(private, "url").allowed().is_none());
        assert!(guard_fetch_url(private, "url", false).allowed().is_none());
    }
}

// ---------------------------------------------------------------- resolve-time

/// A resolved address and its family, as a resolver reports it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ResolvedAddr {
    pub ip: std::net::IpAddr,
}

impl ResolvedAddr {
    pub fn is_loopback(&self) -> bool {
        match self.ip {
            std::net::IpAddr::V4(v4) => v4.is_loopback(),
            std::net::IpAddr::V6(v6) => {
                v6.is_loopback() || v6.to_ipv4_mapped().is_some_and(|v4| v4.is_loopback())
            }
        }
    }
}

/// Where a hostname's addresses come from.
///
/// A trait rather than a bare `tokio::net::lookup_host` call so the guard's decisions are
/// testable without owning a DNS record — the reference passes its `LookupAll` in for the same
/// reason. The production implementation is [`SystemResolver`].
pub trait Resolver {
    fn resolve(
        &self,
        host: &str,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Option<Vec<ResolvedAddr>>> + Send>>;
}

/// The real thing: the system resolver, IPv4 and IPv6.
pub struct SystemResolver;

impl Resolver for SystemResolver {
    fn resolve(
        &self,
        host: &str,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Option<Vec<ResolvedAddr>>> + Send>>
    {
        let host = host.to_string();
        Box::pin(async move {
            // Port 0 is a formality: `lookup_host` needs a socket address, not a connection.
            let addrs = tokio::net::lookup_host((host.as_str(), 0)).await.ok()?;
            let out: Vec<ResolvedAddr> = addrs.map(|a| ResolvedAddr { ip: a.ip() }).collect();
            if out.is_empty() { None } else { Some(out) }
        })
    }
}

/// What a resolved-address check concluded. On success the validated addresses are handed back
/// so a caller can pin the socket to one of them instead of re-resolving.
#[derive(Debug, Clone, PartialEq)]
pub enum ResolvedGuard {
    Allowed(Vec<ResolvedAddr>),
    /// The host did not resolve. Not a bypass: there is nothing to connect to.
    Unresolved,
    Refused(SsrfRejection),
}

/// Serve-mode target policy, applied on top of the fetch guard.
#[derive(Debug, Clone, Copy)]
pub struct ServeTargetPolicy {
    /// True when the daemon listens on loopback. A loopback bind is a local tool, so its target
    /// policy is the ordinary fetch policy.
    pub bind_is_loopback: bool,
    /// The operator's explicit override (`FERRET_SERVE_ALLOW_LOCAL_TARGETS=1`).
    pub allow_local_targets: bool,
}

impl ServeTargetPolicy {
    /// True when loopback targets must be refused, which is the remote-exposed case.
    pub fn refuses_loopback(&self) -> bool {
        !self.bind_is_loopback && !self.allow_local_targets
    }
}

fn is_loopback_literal(host: &str) -> bool {
    let bare = host.trim_matches(['[', ']']).to_ascii_lowercase();
    bare == "localhost"
        || bare == "localhost.localdomain"
        || bare == "::1"
        || bare == "0:0:0:0:0:0:0:1"
        || octets(&bare).is_some_and(|o| o[0] == 127)
}

/// The serve-mode literal guard: the fetch guard plus a loopback refusal when the daemon is
/// remote-exposed.
///
/// A remote caller who can ask the daemon to fetch `http://127.0.0.1:8080/` can probe the box's
/// own services — including the daemon's own admin surface. That is the only difference from
/// `fetch`, and it exists only on a non-loopback bind: a local dev server must keep working.
pub fn guard_serve_target(raw: &str, allow_private: bool, policy: ServeTargetPolicy) -> Ssrf {
    let base = guard_fetch_url(raw, "url", allow_private);
    let Ssrf::Allowed(parsed) = &base else {
        return base;
    };
    if !policy.refuses_loopback() {
        return base;
    }
    let Some(host) = parsed.host_str().map(str::to_ascii_lowercase) else {
        return base;
    };
    if is_loopback_literal(&host) {
        return Ssrf::Refused(SsrfRejection::new(
            SsrfCode::PrivateTarget,
            format!(
                "url targets a loopback address ({host}) while the server is bound to a \
                 non-loopback interface"
            ),
            "Remote-exposed serve mode blocks loopback/localhost targets. Set \
             FERRET_SERVE_ALLOW_LOCAL_TARGETS=1 to allow them.",
        ));
    }
    base
}

/// Run every resolved address back through [`guard_fetch_url`].
///
/// The literal guards above only look at the *name*. A public hostname whose record points at
/// `169.254.169.254` (or `127.0.0.1` under a remote-exposed bind) passes them and is caught here,
/// before the socket is opened. Running each address through the same literal guard is what stops
/// the resolved-IP policy drifting from the literal-IP one — one policy, two spellings of the same
/// question.
///
/// `pinned`: the returned addresses are what a caller should dial, which closes the window between
/// this check and the connection. This port does not yet pin (see the module note) so the check
/// closes the static-record case only.
pub async fn guard_resolved_target<R: Resolver + ?Sized>(
    host: &str,
    field: &str,
    allow_private: bool,
    policy: ServeTargetPolicy,
    resolver: &R,
) -> ResolvedGuard {
    let Some(addresses) = resolver.resolve(host).await else {
        return ResolvedGuard::Unresolved;
    };
    for addr in &addresses {
        // Spell the address as a URL so there is exactly one literal-address policy in the file.
        let ip_url = match addr.ip {
            std::net::IpAddr::V4(v4) => format!("http://{v4}/"),
            std::net::IpAddr::V6(v6) => format!("http://[{v6}]/"),
        };
        if let Ssrf::Refused(refusal) = guard_fetch_url(&ip_url, field, allow_private) {
            return ResolvedGuard::Refused(SsrfRejection::new(
                refusal.code,
                format!(
                    "{field} hostname ({host}) resolves to a blocked address ({}) — {}",
                    addr.ip, refusal.reason
                ),
                refusal.hint,
            ));
        }
        if policy.refuses_loopback() && addr.is_loopback() {
            return ResolvedGuard::Refused(SsrfRejection::new(
                SsrfCode::PrivateTarget,
                format!(
                    "{field} hostname ({host}) resolves to a loopback address ({}) while the \
                     server is bound to a non-loopback interface",
                    addr.ip
                ),
                "Remote-exposed serve mode blocks loopback/localhost targets. Set \
                 FERRET_SERVE_ALLOW_LOCAL_TARGETS=1 to allow them.",
            ));
        }
    }
    ResolvedGuard::Allowed(addresses)
}

#[cfg(test)]
mod resolved_tests {
    use super::*;
    use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

    /// A resolver that answers from a table, so the guard's decisions are pinned to addresses
    /// rather than to whatever DNS says today.
    struct Fake(Vec<IpAddr>);

    impl Resolver for Fake {
        fn resolve(
            &self,
            _host: &str,
        ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Option<Vec<ResolvedAddr>>> + Send>>
        {
            let addrs: Vec<ResolvedAddr> =
                self.0.iter().map(|ip| ResolvedAddr { ip: *ip }).collect();
            Box::pin(async move { if addrs.is_empty() { None } else { Some(addrs) } })
        }
    }

    fn local() -> ServeTargetPolicy {
        ServeTargetPolicy {
            bind_is_loopback: true,
            allow_local_targets: false,
        }
    }

    fn remote() -> ServeTargetPolicy {
        ServeTargetPolicy {
            bind_is_loopback: false,
            allow_local_targets: false,
        }
    }

    #[tokio::test]
    async fn a_public_host_resolving_to_metadata_is_refused() {
        let fake = Fake(vec![IpAddr::V4(Ipv4Addr::new(169, 254, 169, 254))]);
        let out = guard_resolved_target("innocent.example", "url", false, local(), &fake).await;
        match out {
            ResolvedGuard::Refused(r) => {
                assert_eq!(r.code, SsrfCode::Metadata);
                assert!(r.reason.contains("169.254.169.254"), "{}", r.reason);
            }
            other => panic!("expected a refusal, got {other:?}"),
        }
    }

    #[tokio::test]
    async fn one_bad_address_among_good_ones_is_enough_to_refuse() {
        let fake = Fake(vec![
            IpAddr::V4(Ipv4Addr::new(93, 184, 216, 34)),
            IpAddr::V4(Ipv4Addr::new(10, 0, 0, 7)),
        ]);
        assert!(matches!(
            guard_resolved_target("mixed.example", "url", false, local(), &fake).await,
            ResolvedGuard::Refused(_)
        ));
    }

    #[tokio::test]
    async fn a_host_that_does_not_resolve_is_not_a_bypass() {
        assert_eq!(
            guard_resolved_target("nxdomain.example", "url", false, local(), &Fake(vec![])).await,
            ResolvedGuard::Unresolved
        );
    }

    #[tokio::test]
    async fn loopback_resolution_is_allowed_locally_and_refused_when_remote_exposed() {
        let fake = Fake(vec![IpAddr::V4(Ipv4Addr::new(127, 0, 0, 1))]);
        assert!(matches!(
            guard_resolved_target("local.example", "url", false, local(), &fake).await,
            ResolvedGuard::Allowed(_)
        ));
        assert!(matches!(
            guard_resolved_target("local.example", "url", false, remote(), &fake).await,
            ResolvedGuard::Refused(_)
        ));
        // The operator override is what the hint promises.
        let permissive = ServeTargetPolicy {
            bind_is_loopback: false,
            allow_local_targets: true,
        };
        assert!(matches!(
            guard_resolved_target("local.example", "url", false, permissive, &fake).await,
            ResolvedGuard::Allowed(_)
        ));
    }

    #[tokio::test]
    async fn an_ipv6_loopback_resolution_is_recognised() {
        let fake = Fake(vec![IpAddr::V6(Ipv6Addr::LOCALHOST)]);
        assert!(matches!(
            guard_resolved_target("v6.example", "url", false, remote(), &fake).await,
            ResolvedGuard::Refused(_)
        ));
    }

    #[test]
    fn the_serve_guard_refuses_loopback_literals_only_when_remote_exposed() {
        assert!(
            guard_serve_target("http://127.0.0.1:8080/", false, local())
                .allowed()
                .is_some()
        );
        assert!(matches!(
            guard_serve_target("http://127.0.0.1:8080/", false, remote()),
            Ssrf::Refused(_)
        ));
        // A public target is unaffected by the policy.
        assert!(
            guard_serve_target("https://example.com/", false, remote())
                .allowed()
                .is_some()
        );
        // And the metadata refusal outranks the loopback one: it is blocked in every mode.
        match guard_serve_target("http://169.254.169.254/latest/meta-data/", false, local()) {
            Ssrf::Refused(r) => assert_eq!(r.code, SsrfCode::Metadata),
            other => panic!("{other:?}"),
        }
    }
}
