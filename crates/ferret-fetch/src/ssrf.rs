//! Server-side request forgery guards.
//!
//! A fetch takes a URL from a caller and asks a server to open a socket to it, so the caller chooses
//! the target — including the machine's own services, its private network, and cloud instance
//! metadata. `docs/spec/ssrf.md` is the written policy; this file implements it.
//!
//! Three guards, and they differ in **one** dimension: what the caller's choice of target means.
//!
//! * [`guard_url`] is strict. `watch` applies it because a job **persists**: a loopback target a
//!   caller could only reach with one deliberate request becomes a URL re-fetched on a schedule,
//!   forever, without anyone asking again.
//! * [`guard_fetch_url`] allows loopback, because a local dev server is a documented use. The private
//!   LAN needs an explicit opt-in: a home device and a private server farm are the same addresses and
//!   only the caller knows which one they mean.
//! * [`guard_serve_target`] is the fetch policy plus one rule: on a non-loopback bind, loopback is
//!   refused, because a remote caller who can make the daemon fetch `http://127.0.0.1:8080/` can
//!   probe the box's own admin surface.
//!
//! # One classification, three callers
//!
//! Every question above reduces to classifying an **address**, so there is exactly one classifier
//! ([`Target`]) and the guards differ only in which targets they allow. The resolved-address gate
//! uses the same classifier on the addresses a name resolves to, which is what stops the
//! resolved-IP policy drifting from the literal-IP one.
//!
//! The URL parser has already normalised the numeric spellings an attacker reaches for: `0177.0.0.1`,
//! `0x7f.0.0.1`, `2130706433` and `127.1` all arrive as `127.0.0.1`, so the guard reads a real
//! address rather than the text that was typed.

use std::future::Future;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use std::pin::Pin;

/// Why a URL was refused. Machine-readable, because a caller keys behaviour on it and prose is free
/// to be reworded.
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

const USABLE_URL_HINT: &str =
    "Pass a fully qualified http(s) URL (e.g. \"https://example.com/path\").";
const PUBLIC_ONLY_V4_HINT: &str =
    "Public addresses only — 10/8, 127/8, 172.16/12, 192.168/16, 169.254/16, 0.0.0.0 are blocked.";
const PUBLIC_ONLY_V6_HINT: &str = "Public addresses only — ::1, fe80::/10, fc00::/7 are blocked.";
const REMOTE_LOOPBACK_HINT: &str = "Remote-exposed serve mode blocks loopback/localhost targets. \
                                    Set FERRET_SERVE_ALLOW_LOCAL_TARGETS=1 to allow them.";

/// What kind of address a host names.
///
/// The private ranges carry their own name so a refusal can say which one, without a second table
/// that could disagree with this one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Target {
    Public,
    Loopback,
    Unspecified,
    /// The rest of `0/8`: unroutable, and on some systems routed to the local host.
    ThisNetwork,
    PrivateLan(&'static str),
    CarrierGrade,
    /// `169.254/16` and `fe80::/10`. Where instance metadata lives, so it is its own code.
    LinkLocal,
    UniqueLocal,
}

impl Target {
    /// The name a refusal reports, or `None` when the target is allowed somewhere.
    fn range(self) -> Option<&'static str> {
        match self {
            Target::PrivateLan(range) => Some(range),
            Target::CarrierGrade => Some("100.64/10"),
            _ => None,
        }
    }

    fn is_metadata(self) -> bool {
        self == Target::LinkLocal
    }
}

/// Classify an address. One function, used by every guard.
fn classify(ip: IpAddr) -> Target {
    match ip {
        IpAddr::V4(address) => classify_v4(address),
        IpAddr::V6(address) => classify_v6(address),
    }
}

fn classify_v4(address: Ipv4Addr) -> Target {
    let [a, b, _, _] = address.octets();
    match (a, b) {
        (0, 0) if address.is_unspecified() => Target::Unspecified,
        (0, _) => Target::ThisNetwork,
        (127, _) => Target::Loopback,
        (10, _) => Target::PrivateLan("10/8"),
        (192, 168) => Target::PrivateLan("192.168/16"),
        (172, 16..=31) => Target::PrivateLan("172.16/12"),
        (169, 254) => Target::LinkLocal,
        (100, 64..=127) => Target::CarrierGrade,
        _ => Target::Public,
    }
}

fn classify_v6(address: Ipv6Addr) -> Target {
    // An embedded IPv4 is re-classified as itself: `::ffff:127.0.0.1` is loopback, whichever way it
    // is spelled, and treating it as "some IPv6 address" was how it used to be handled.
    if let Some(embedded) = embedded_v4(address) {
        return classify_v4(embedded);
    }
    if address.is_loopback() {
        return Target::Loopback;
    }
    if address.is_unspecified() {
        return Target::Unspecified;
    }
    let first = address.segments()[0];
    if first & 0xffc0 == 0xfe80 {
        Target::LinkLocal
    } else if first & 0xfe00 == 0xfc00 {
        Target::UniqueLocal
    } else {
        Target::Public
    }
}

/// The IPv4 address an IPv6 address embeds, in either of the two spellings.
///
/// `::ffff:a.b.c.d` is IPv4-mapped and still routed; `::a.b.c.d` is the deprecated IPv4-compatible
/// form, which some kernels also route to the embedded address — documented as an SSRF bypass class.
fn embedded_v4(address: Ipv6Addr) -> Option<Ipv4Addr> {
    if let Some(mapped) = address.to_ipv4_mapped() {
        return Some(mapped);
    }
    let segments = address.segments();
    let compatible = segments[..6].iter().all(|segment| *segment == 0)
        // `::` and `::1` are the unspecified and loopback addresses themselves, not embeddings.
        && (segments[6], segments[7]) != (0, 0)
        && segments[6..] != [0, 1];
    compatible.then(|| {
        Ipv4Addr::new(
            (segments[6] >> 8) as u8,
            (segments[6] & 0xff) as u8,
            (segments[7] >> 8) as u8,
            (segments[7] & 0xff) as u8,
        )
    })
}

/// A hostname that is refused by name. Cheap, and a name costs nothing to reject even when its
/// address would also be caught.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Alias {
    Loopback,
    Metadata,
}

fn alias_of(host: &str) -> Option<Alias> {
    match host {
        "localhost" | "localhost.localdomain" => Some(Alias::Loopback),
        "metadata.google.internal" => Some(Alias::Metadata),
        _ => None,
    }
}

/// What a parsed URL's host turned out to be.
enum HostKind {
    Name,
    Alias(Alias),
    Address(IpAddr, Target),
}

/// A parsed URL and what its host is.
struct Inspected {
    url: url::Url,
    host: String,
    kind: HostKind,
}

/// Parse, check the scheme, and classify the host. The shared first half of every guard.
fn inspect(raw: &str, field: &str) -> Result<Inspected, SsrfRejection> {
    if raw.trim().is_empty() {
        return Err(SsrfRejection::new(
            SsrfCode::InvalidUrl,
            format!("{field} is required and must be a non-empty string"),
            "Pass a fully qualified http(s) URL.",
        ));
    }
    let url = url::Url::parse(raw).map_err(|_| {
        SsrfRejection::new(
            SsrfCode::InvalidUrl,
            format!("{field} is not a valid URL"),
            USABLE_URL_HINT,
        )
    })?;
    if !matches!(url.scheme(), "http" | "https") {
        return Err(SsrfRejection::new(
            SsrfCode::BadProtocol,
            format!("{field} uses a forbidden protocol ({}:)", url.scheme()),
            "Only http: and https: are allowed.",
        ));
    }

    // `host()` rather than `host_str()`: the parser has already decided whether this is an address,
    // so there is no text to re-parse and no numeric spelling left to miss.
    let (host, kind) = match url.host() {
        Some(url::Host::Domain(name)) => {
            let lower = name.to_ascii_lowercase();
            let kind = match alias_of(&lower) {
                Some(alias) => HostKind::Alias(alias),
                None => HostKind::Name,
            };
            (lower, kind)
        }
        Some(url::Host::Ipv4(address)) => {
            let ip = IpAddr::V4(address);
            (address.to_string(), HostKind::Address(ip, classify(ip)))
        }
        Some(url::Host::Ipv6(address)) => {
            let ip = IpAddr::V6(address);
            (format!("[{address}]"), HostKind::Address(ip, classify(ip)))
        }
        None => {
            return Err(SsrfRejection::new(
                SsrfCode::InvalidUrl,
                format!("{field} has no host"),
                "Pass a fully qualified http(s) URL.",
            ));
        }
    };
    Ok(Inspected { url, host, kind })
}

/// Whether loopback is a legitimate target for this caller.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum LoopbackRule {
    /// Never: `watch`, where a job outlives the request that created it.
    Refuse,
    /// Yes: `fetch`, where a local dev server is a documented use.
    Allow,
    /// Not while the daemon is reachable from elsewhere, which is the serve case.
    RefuseWhenRemote { remote_exposed: bool },
}

/// Everything the three guards disagree about.
#[derive(Debug, Clone, Copy)]
struct Policy {
    loopback: LoopbackRule,
    /// RFC 1918 and CGN: a home LAN device is a real use, a private server farm is a real attack.
    private_lan: bool,
}

impl Policy {
    fn strict() -> Self {
        Self {
            loopback: LoopbackRule::Refuse,
            private_lan: false,
        }
    }

    fn fetch(allow_private: bool) -> Self {
        Self {
            loopback: LoopbackRule::Allow,
            private_lan: allow_private,
        }
    }

    /// True when loopback must be refused, and whether that is a plain refusal or a conditional one.
    fn refuses_loopback(&self) -> bool {
        match self.loopback {
            LoopbackRule::Refuse => true,
            LoopbackRule::Allow => false,
            LoopbackRule::RefuseWhenRemote { remote_exposed, .. } => remote_exposed,
        }
    }

    fn allows(&self, target: Target) -> bool {
        match target {
            Target::Public => true,
            Target::Loopback => !self.refuses_loopback(),
            Target::PrivateLan(_) | Target::CarrierGrade => self.private_lan,
            Target::Unspecified | Target::ThisNetwork | Target::LinkLocal | Target::UniqueLocal => {
                false
            }
        }
    }
}

fn remote_loopback_reason(field: &str, host: &str) -> String {
    format!(
        "{field} targets a loopback address ({host}) while the server is bound to a non-loopback \
         interface"
    )
}

/// The strict guard: nothing loopback, nothing private, nothing metadata.
pub fn guard_url(raw: &str, field: &str) -> Ssrf {
    guard_with(raw, field, Policy::strict())
}

/// The fetch and crawl guard: loopback is a documented feature, the private LAN is opt-in, and the
/// link-local range — where instance metadata lives — is never a target.
pub fn guard_fetch_url(raw: &str, field: &str, allow_private: bool) -> Ssrf {
    guard_with(raw, field, Policy::fetch(allow_private))
}

/// The guard behind all of them.
fn guard_with(raw: &str, field: &str, policy: Policy) -> Ssrf {
    let inspected = match inspect(raw, field) {
        Ok(inspected) => inspected,
        Err(rejection) => return Ssrf::Refused(rejection),
    };
    let Inspected { url, host, kind } = inspected;
    match kind {
        HostKind::Name => Ssrf::Allowed(url),
        HostKind::Alias(alias) => match refusal_for_alias(alias, &policy, field, &host) {
            Some(rejection) => Ssrf::Refused(rejection),
            None => Ssrf::Allowed(url),
        },
        HostKind::Address(ip, target) => {
            if policy.allows(target) {
                return Ssrf::Allowed(url);
            }
            Ssrf::Refused(refusal_for_address(ip, target, &policy, field, &host))
        }
    }
}

/// A hostname that is blocked by name.
fn refusal_for_alias(
    alias: Alias,
    policy: &Policy,
    field: &str,
    host: &str,
) -> Option<SsrfRejection> {
    match alias {
        Alias::Loopback => {
            if policy.refuses_loopback() {
                let (reason, hint) = match policy.loopback {
                    LoopbackRule::RefuseWhenRemote { .. } => {
                        (remote_loopback_reason(field, host), REMOTE_LOOPBACK_HINT)
                    }
                    _ => (
                        format!("{field} hostname is a loopback/private alias ({host})"),
                        "Use a public hostname; localhost / metadata aliases are blocked.",
                    ),
                };
                return Some(SsrfRejection::new(SsrfCode::PrivateTarget, reason, hint));
            }
            None
        }
        // Never allowed, in any mode.
        Alias::Metadata => Some(SsrfRejection::new(
            SsrfCode::Metadata,
            format!("{field} hostname is a private / metadata alias ({host})"),
            "Use a public hostname; cloud-metadata aliases are blocked.",
        )),
    }
}

/// A blocked address, with the wording the family and the policy call for.
fn refusal_for_address(
    ip: IpAddr,
    target: Target,
    policy: &Policy,
    field: &str,
    host: &str,
) -> SsrfRejection {
    let code = if target.is_metadata() {
        SsrfCode::Metadata
    } else {
        SsrfCode::PrivateTarget
    };

    match (ip, target) {
        (IpAddr::V4(_), Target::Loopback) => match policy.loopback {
            LoopbackRule::RefuseWhenRemote { .. } => SsrfRejection::new(
                code,
                remote_loopback_reason(field, host),
                REMOTE_LOOPBACK_HINT,
            ),
            _ => SsrfRejection::new(
                code,
                format!("{field} resolves to a loopback / private IPv4 ({host})"),
                PUBLIC_ONLY_V4_HINT,
            ),
        },
        (IpAddr::V4(_), Target::Unspecified) => SsrfRejection::new(
            code,
            format!("{field} resolves to an unspecified IPv4 ({host})"),
            "Specify a real host; 0.0.0.0 is the unspecified address.",
        ),
        (IpAddr::V4(_), Target::LinkLocal) => SsrfRejection::new(
            code,
            format!("{field} resolves to a link-local IPv4 ({host})"),
            "Link-local addresses (169.254/16, incl. cloud metadata endpoints) are always blocked.",
        ),
        (IpAddr::V4(_), Target::ThisNetwork) => SsrfRejection::new(
            code,
            format!("{field} resolves to an address in 0/8 ({host})"),
            "0/8 is unroutable and is treated as the local host on some systems.",
        ),
        (IpAddr::V4(_), _) => {
            let range = target.range().unwrap_or("private");
            let kind = if target == Target::CarrierGrade {
                "CGN"
            } else {
                "private"
            };
            SsrfRejection::new(
                code,
                format!("{field} resolves to a {kind} IPv4 ({host}, {range})"),
                "Private LAN addresses are blocked by default. Set FERRET_FETCH_ALLOW_PRIVATE=1 if \
                 you need to fetch a home LAN device.",
            )
        }
        // Every other IPv6 class reports the same way: the distinction between fe80::/10, fc00::/7
        // and ::1 does not change what the caller must do about it.
        (IpAddr::V6(_), _) => match policy.loopback {
            LoopbackRule::RefuseWhenRemote { .. } if target == Target::Loopback => {
                SsrfRejection::new(
                    code,
                    remote_loopback_reason(field, host),
                    REMOTE_LOOPBACK_HINT,
                )
            }
            _ => SsrfRejection::new(
                code,
                format!("{field} resolves to a loopback / private IPv6 ({host})"),
                PUBLIC_ONLY_V6_HINT,
            ),
        },
    }
}

// ---------------------------------------------------------------- resolve-time

/// A resolved address, as a resolver reports it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ResolvedAddr {
    pub ip: IpAddr,
}

impl ResolvedAddr {
    pub fn is_loopback(&self) -> bool {
        classify(self.ip) == Target::Loopback
    }
}

/// The future a resolver returns.
pub type Lookup = Pin<Box<dyn Future<Output = Option<Vec<ResolvedAddr>>> + Send>>;

/// Where a hostname's addresses come from.
///
/// A trait rather than a bare `lookup_host` call so the guard's decisions are testable without
/// owning a DNS record.
pub trait Resolver {
    fn resolve(&self, host: &str) -> Lookup;
}

/// The real thing: the system resolver, both families.
pub struct SystemResolver;

impl Resolver for SystemResolver {
    fn resolve(&self, host: &str) -> Lookup {
        let host = host.to_string();
        Box::pin(async move {
            // Port 0 is a formality: `lookup_host` needs a socket address, not a connection.
            let answers = tokio::net::lookup_host((host.as_str(), 0)).await.ok()?;
            let out: Vec<ResolvedAddr> = answers
                .map(|answer| ResolvedAddr { ip: answer.ip() })
                .collect();
            (!out.is_empty()).then_some(out)
        })
    }
}

/// What a resolved-address check concluded. On success the validated addresses are handed back, so a
/// caller can pin the socket to one of them instead of re-resolving.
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

    fn policy(self, allow_private: bool) -> Policy {
        let mut policy = Policy::fetch(allow_private);
        if self.refuses_loopback() {
            policy.loopback = LoopbackRule::RefuseWhenRemote {
                remote_exposed: true,
            };
        }
        policy
    }
}

/// The serve-mode guard: the fetch policy, plus a loopback refusal when the daemon is remote-exposed.
pub fn guard_serve_target(raw: &str, allow_private: bool, policy: ServeTargetPolicy) -> Ssrf {
    guard_with(raw, "url", policy.policy(allow_private))
}

/// Run every resolved address through the same classification the literal guards use.
///
/// The literal guards only see the *name*, so a public hostname whose record points at
/// `169.254.169.254` passes them and is caught here, before the socket is opened. Every answer is
/// checked: a host with one good and one bad record is a host that may reach the bad one.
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
    let policy = policy.policy(allow_private);
    for address in &addresses {
        let target = classify(address.ip);
        if policy.allows(target) {
            continue;
        }
        let refusal = refusal_for_address(address.ip, target, &policy, field, host);
        return ResolvedGuard::Refused(SsrfRejection::new(
            refusal.code,
            format!(
                "{field} hostname ({host}) resolves to a blocked address ({}) — {}",
                address.ip, refusal.reason
            ),
            refusal.hint,
        ));
    }
    ResolvedGuard::Allowed(addresses)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn refused(raw: &str) -> SsrfRejection {
        match guard_url(raw, "url") {
            Ssrf::Refused(rejection) => rejection,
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
        assert!(
            guard_url("http://[2606:4700::1111]/", "url")
                .allowed()
                .is_some()
        );
    }

    #[test]
    fn schemes_other_than_http_are_refused_by_code() {
        for raw in [
            "file:///etc/passwd",
            "ftp://example.com/",
            "gopher://x/",
            "data:text/plain,hi",
        ] {
            let rejection = refused(raw);
            assert_eq!(rejection.code, SsrfCode::BadProtocol, "{raw}");
            assert!(
                rejection.reason.contains("forbidden protocol"),
                "{}",
                rejection.reason
            );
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
    fn a_numeric_spelling_is_the_address_it_names() {
        // The parser normalises these before the guard sees them; the test pins that they are not
        // read as hostnames that happen to start with a digit.
        for raw in [
            "http://0177.0.0.1/",
            "http://0x7f.0.0.1/",
            "http://2130706433/",
            "http://127.1/",
        ] {
            let rejection = refused(raw);
            assert_eq!(rejection.code, SsrfCode::PrivateTarget, "{raw}");
            assert!(
                rejection.reason.contains("127.0.0.1"),
                "{raw} -> {}",
                rejection.reason
            );
        }
    }

    #[test]
    fn private_ipv6_in_every_spelling_is_refused() {
        for (raw, code) in [
            ("http://[::1]/", SsrfCode::PrivateTarget),
            ("http://[::]/", SsrfCode::PrivateTarget),
            // Link-local is the metadata class in both families: it is where instance metadata
            // endpoints live, and IPv6 has them too.
            ("http://[fe80::1]/", SsrfCode::Metadata),
            ("http://[fd00::1]/", SsrfCode::PrivateTarget),
            ("http://[::ffff:127.0.0.1]/", SsrfCode::PrivateTarget),
            ("http://[::ffff:7f00:1]/", SsrfCode::PrivateTarget),
        ] {
            let rejection = refused(raw);
            assert_eq!(rejection.code, code, "{raw}: {}", rejection.reason);
        }
    }

    #[test]
    fn the_fetch_guard_lets_local_development_through() {
        for raw in [
            "http://localhost:3000/",
            "http://127.0.0.1:8080/",
            "http://[::1]:8080/",
            // The same target in the other spelling: loopback is loopback.
            "http://[::ffff:127.0.0.1]:8080/",
            "http://0x7f.0.0.1:8080/",
        ] {
            assert!(
                guard_fetch_url(raw, "url", false).allowed().is_some(),
                "{raw}"
            );
        }
    }

    #[test]
    fn the_fetch_guard_keeps_metadata_blocked_in_every_mode() {
        for allow_private in [false, true] {
            for raw in [
                "http://169.254.169.254/",
                "http://metadata.google.internal/computeMetadata/v1/",
            ] {
                match guard_fetch_url(raw, "url", allow_private) {
                    Ssrf::Refused(rejection) => assert_eq!(rejection.code, SsrfCode::Metadata),
                    Ssrf::Allowed(url) => panic!("{raw} was allowed as {url}"),
                }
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
        for raw in ["http://0.0.0.0/", "http://0.1.2.3/"] {
            assert!(
                matches!(guard_fetch_url(raw, "url", true), Ssrf::Refused(_)),
                "{raw}"
            );
        }
        // And the flag does not open IPv6 unique-local, which is not a LAN device either.
        assert!(matches!(
            guard_fetch_url("http://[fd00::1]/", "url", true),
            Ssrf::Refused(_)
        ));
    }

    #[test]
    fn the_fetch_guard_names_the_range_it_refused() {
        let rejection = match guard_fetch_url("http://100.64.7.7/", "url", false) {
            Ssrf::Refused(rejection) => rejection,
            other => panic!("{other:?}"),
        };
        assert!(rejection.reason.contains("CGN"), "{}", rejection.reason);
        assert!(
            rejection.reason.contains("100.64/10"),
            "{}",
            rejection.reason
        );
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

    #[test]
    fn the_classifier_answers_one_question_for_every_caller() {
        let cases = [
            ("127.0.0.1", Target::Loopback),
            ("0.0.0.0", Target::Unspecified),
            ("0.1.2.3", Target::ThisNetwork),
            ("10.0.0.1", Target::PrivateLan("10/8")),
            ("172.16.0.1", Target::PrivateLan("172.16/12")),
            ("172.32.0.1", Target::Public),
            ("192.168.1.1", Target::PrivateLan("192.168/16")),
            ("169.254.169.254", Target::LinkLocal),
            ("100.64.0.1", Target::CarrierGrade),
            ("100.128.0.1", Target::Public),
            ("1.1.1.1", Target::Public),
        ];
        for (text, expected) in cases {
            let ip: IpAddr = text.parse().unwrap();
            assert_eq!(classify(ip), expected, "{text}");
        }
        for text in ["::1", "::", "fe80::1", "fd00::1", "::ffff:10.0.0.1"] {
            let ip: IpAddr = text.parse().unwrap();
            let target = classify(ip);
            assert!(!matches!(target, Target::Public), "{text} -> {target:?}");
        }
        assert_eq!(classify("2606:4700::1111".parse().unwrap()), Target::Public);
    }
}

#[cfg(test)]
mod resolved_tests {
    use super::*;

    /// A resolver that answers from a table, so the guard's decisions are pinned to addresses rather
    /// than to whatever DNS says today.
    struct Fake(Vec<IpAddr>);

    impl Resolver for Fake {
        fn resolve(&self, _host: &str) -> Lookup {
            let addresses: Vec<ResolvedAddr> =
                self.0.iter().map(|ip| ResolvedAddr { ip: *ip }).collect();
            Box::pin(async move { (!addresses.is_empty()).then_some(addresses) })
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
            ResolvedGuard::Refused(rejection) => {
                assert_eq!(rejection.code, SsrfCode::Metadata);
                assert!(
                    rejection.reason.contains("169.254.169.254"),
                    "{}",
                    rejection.reason
                );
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
        match guard_resolved_target("local.example", "url", false, remote(), &fake).await {
            ResolvedGuard::Refused(rejection) => {
                assert!(
                    rejection
                        .hint
                        .contains("FERRET_SERVE_ALLOW_LOCAL_TARGETS=1"),
                    "the hint names the override: {}",
                    rejection.hint
                );
            }
            other => panic!("{other:?}"),
        }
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
        for address in [
            IpAddr::V6(Ipv6Addr::LOCALHOST),
            IpAddr::V6("::ffff:127.0.0.1".parse().unwrap()),
        ] {
            assert!(matches!(
                guard_resolved_target("v6.example", "url", false, remote(), &Fake(vec![address]))
                    .await,
                ResolvedGuard::Refused(_)
            ));
        }
    }

    #[test]
    fn the_serve_guard_refuses_loopback_literals_only_when_remote_exposed() {
        assert!(
            guard_serve_target("http://127.0.0.1:8080/", false, local())
                .allowed()
                .is_some()
        );
        match guard_serve_target("http://127.0.0.1:8080/", false, remote()) {
            Ssrf::Refused(rejection) => assert_eq!(rejection.code, SsrfCode::PrivateTarget),
            other => panic!("{other:?}"),
        }
        // A public target is unaffected by the policy.
        assert!(
            guard_serve_target("https://example.com/", false, remote())
                .allowed()
                .is_some()
        );
        // And the metadata refusal outranks the loopback one: it is blocked in every mode.
        match guard_serve_target("http://169.254.169.254/latest/meta-data/", false, local()) {
            Ssrf::Refused(rejection) => assert_eq!(rejection.code, SsrfCode::Metadata),
            other => panic!("{other:?}"),
        }
    }
}
