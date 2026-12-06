//! Who may call the daemon, and on what host.
//!
//! Two gates, and the pair exists because they cover different mistakes. `docs/spec/serve-auth.md` is the
//! written form:
//!
//! * **The bind gate** runs before the socket opens. A non-loopback bind with no token and no explicit
//!   override refuses to start. Finding out that your tool is open to the network by reading a
//!   security advisory is the failure this prevents, and it is a refusal at startup rather than a
//!   warning because nobody reads startup warnings.
//! * **The request gate** runs before every request. With a token configured, a bearer token is
//!   required (constant-time compare). Without one, the request must come from a loopback Host and
//!   must not carry an `Origin` — a browser page reaching a local daemon is a cross-site request,
//!   and this API has no CORS story because it has no browser story.
//!
//! # Why the Host allowlist exists at all
//!
//! In open mode a loopback bind is protected by nothing but loopback. DNS rebinding is what turns
//! that into a remote attack: an attacker's page resolves their own hostname to `127.0.0.1` and the
//! browser then sends requests with `Host: attacker.example` to a server that never asked. Rejecting a
//! Host that is not loopback closes it, and rejecting any request with an `Origin` closes the plain
//! cross-site case.

use subtle::ConstantTimeEq;

/// One byte-at-a-time comparison that takes the same time whatever the input.
///
/// A `==` on two strings returns on the first differing byte, which leaks the prefix length. Over a
/// local network that is not a practical attack, and a token compare that is obviously correct costs
/// four lines.
///
/// Unequal lengths return immediately, which does leak the token's length. That is a deliberate stop:
/// hashing both sides to hide it would be a hash of a secret for no practical gain.
pub fn token_matches(expected: &str, provided: Option<&str>) -> bool {
    let Some(provided) = provided else {
        return false;
    };
    let a = expected.as_bytes();
    let b = provided.as_bytes();
    if a.len() != b.len() {
        return false;
    }
    a.ct_eq(b).into()
}

/// Trim a raw token; empty or whitespace-only means "no token configured".
///
/// The single predicate for "is a token set", used by both the bind gate and the request gate. Two
/// predicates would eventually disagree, and the disagreement would be a daemon that refuses to bind
/// and then accepts everything.
pub fn normalize_token(raw: Option<&str>) -> Option<String> {
    raw.map(str::trim)
        .filter(|t| !t.is_empty())
        .map(str::to_string)
}

/// Resolve the token: the environment variable wins, then the file it names.
///
/// A file that cannot be read is `None`, not an error — fail closed, and let the bind gate report
/// that no token is configured.
pub fn resolve_token(env_token: Option<&str>, token_file: Option<&str>) -> Option<String> {
    if let Some(token) = normalize_token(env_token) {
        return Some(token);
    }
    let path = normalize_token(token_file)?;
    std::fs::read_to_string(path)
        .ok()
        .and_then(|t| normalize_token(Some(&t)))
}

/// Whether a bind host is loopback.
///
/// Only the loopback spellings count. `0.0.0.0`, `::`, any hostname or LAN address is not loopback,
/// and there is no name resolution here: an unknown host is treated as remote, which is the direction
/// it is safe to be wrong in.
pub fn is_loopback_bind(host: &str) -> bool {
    let trimmed = host.trim();
    // A bracket is how a host is written in a URL, and an operator may well pass one.
    let bare = trimmed
        .strip_prefix('[')
        .and_then(|rest| rest.strip_suffix(']'))
        .unwrap_or(trimmed);
    if bare.eq_ignore_ascii_case("localhost") {
        return true;
    }
    bare.parse::<std::net::IpAddr>()
        .map(|address| address.is_loopback())
        .unwrap_or(false)
}

/// The bind gate's verdict.
#[derive(Debug, Clone, PartialEq)]
pub enum BindGate {
    Allowed { token: Option<String> },
    Refused { message: String },
}

/// Decide whether the daemon may start.
pub fn evaluate_bind_gate(
    host: &str,
    token: Option<String>,
    allow_unauthenticated: bool,
) -> BindGate {
    if is_loopback_bind(host) || token.is_some() || allow_unauthenticated {
        return BindGate::Allowed { token };
    }
    BindGate::Refused {
        message: format!(
            "Refusing to start: binding to a non-loopback address ({host}) with no API token. Set \
             FERRET_API_TOKEN (or FERRET_API_TOKEN_FILE) to require a bearer token, or pass \
             --allow-unauthenticated (or FERRET_SERVE_ALLOW_UNAUTHENTICATED=1) to opt into open \
             remote access."
        ),
    }
}

/// Everything the request gate needs.
#[derive(Debug, Clone)]
pub struct AuthContext {
    pub token: Option<String>,
    pub bind_is_loopback: bool,
    pub allow_unauthenticated: bool,
    pub bind_host: String,
}

/// The headers a request presented.
#[derive(Debug, Clone, Default)]
pub struct RequestAuth<'a> {
    pub host: Option<&'a str>,
    pub origin: Option<&'a str>,
    pub authorization: Option<&'a str>,
}

/// The request gate's verdict.
#[derive(Debug, Clone, PartialEq)]
pub enum AuthResult {
    Allow,
    /// 401: a token is configured and this request did not present it.
    Unauthorized {
        hint: &'static str,
    },
    /// 403: the request itself is not acceptable.
    Forbidden {
        reason: &'static str,
        hint: &'static str,
    },
}

const TOKEN_HINT: &str = "Provide a valid \"Authorization: Bearer <token>\" header. The token is set \
                          via FERRET_API_TOKEN (or FERRET_API_TOKEN_FILE).";

/// The credentials from an `Authorization` header.
///
/// The scheme is matched case-insensitively: HTTP auth schemes are case-insensitive, so `bearer x` and
/// `Bearer x` are the same credential, and refusing one is a client bug nobody can debug.
fn bearer(header: Option<&str>) -> Option<&str> {
    let header = header?.trim();
    let (scheme, credentials) = header.split_once(char::is_whitespace)?;
    scheme
        .eq_ignore_ascii_case("bearer")
        .then(|| credentials.trim())
}

impl AuthContext {
    /// Check one request.
    pub fn check(&self, req: &RequestAuth<'_>) -> AuthResult {
        if let Some(expected) = &self.token {
            if token_matches(expected, bearer(req.authorization)) {
                return AuthResult::Allow;
            }
            return AuthResult::Unauthorized { hint: TOKEN_HINT };
        }

        // Open mode. A remote-exposed bind with the explicit override skips the Host allowlist —
        // the operator said so — but never the Origin check: that one costs nothing to keep.
        let skip_host = !self.bind_is_loopback && self.allow_unauthenticated;
        if !skip_host && !host_allowed(req.host, &self.bind_host) {
            return AuthResult::Forbidden {
                reason: "host_not_allowed",
                hint: "Request Host is not on the loopback allowlist. Set FERRET_API_TOKEN to serve \
                       remote hosts.",
            };
        }
        if req.origin.is_some() {
            return AuthResult::Forbidden {
                reason: "origin_not_allowed",
                hint: "Browser-origin requests are not supported on this API. Use a server-side or \
                       CLI client.",
            };
        }
        AuthResult::Allow
    }
}

fn host_only(host_header: &str) -> &str {
    if let Some(end) = host_header.find(']') {
        return &host_header[..=end];
    }
    host_header.split(':').next().unwrap_or(host_header)
}

fn host_allowed(host_header: Option<&str>, bind_host: &str) -> bool {
    let Some(header) = host_header else {
        return false;
    };
    let host = host_only(header).to_ascii_lowercase();
    host == "localhost"
        || host == "127.0.0.1"
        || host == "[::1]"
        || host == "::1"
        || host == bind_host.to_ascii_lowercase()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ctx(token: Option<&str>, loopback: bool) -> AuthContext {
        AuthContext {
            token: token.map(str::to_string),
            bind_is_loopback: loopback,
            allow_unauthenticated: false,
            bind_host: "127.0.0.1".to_string(),
        }
    }

    fn req<'a>(host: &'a str, origin: Option<&'a str>, auth: Option<&'a str>) -> RequestAuth<'a> {
        RequestAuth {
            host: Some(host),
            origin,
            authorization: auth,
        }
    }

    #[test]
    fn a_token_is_required_when_one_is_configured() {
        let ctx = ctx(Some("secret"), true);
        assert_eq!(
            ctx.check(&req("127.0.0.1:3333", None, None)),
            AuthResult::Unauthorized { hint: TOKEN_HINT }
        );
        assert_eq!(
            ctx.check(&req("127.0.0.1:3333", None, Some("Bearer wrong"))),
            AuthResult::Unauthorized { hint: TOKEN_HINT }
        );
        assert_eq!(
            ctx.check(&req("127.0.0.1:3333", None, Some("Bearer secret"))),
            AuthResult::Allow
        );
        // A token configured means the Host allowlist is skipped: the caller is authenticated.
        assert_eq!(
            ctx.check(&req("evil.example", None, Some("Bearer secret"))),
            AuthResult::Allow
        );
    }

    #[test]
    fn the_bearer_scheme_is_case_insensitive_and_exact() {
        assert_eq!(bearer(Some("Bearer x")), Some("x"));
        assert_eq!(bearer(Some("bearer x")), Some("x"));
        assert_eq!(bearer(Some("BEARER   x  ")), Some("x"));
        assert_eq!(bearer(Some("Token x")), None);
        assert_eq!(
            bearer(Some("Bearerx")),
            None,
            "the scheme needs a separator"
        );
        assert_eq!(bearer(None), None);

        let ctx = ctx(Some("secret"), true);
        assert_eq!(
            ctx.check(&req("127.0.0.1:3333", None, Some("bearer secret"))),
            AuthResult::Allow
        );
    }

    #[test]
    fn a_token_compare_does_not_leak_by_prefix() {
        assert!(!token_matches("secret", Some("secre")));
        assert!(!token_matches("secret", Some("secrets")));
        assert!(!token_matches("secret", Some("Secret")));
        assert!(!token_matches("secret", None));
        assert!(token_matches("secret", Some("secret")));
    }

    #[test]
    fn open_mode_rejects_a_foreign_host_and_any_origin() {
        let ctx = ctx(None, true);
        assert_eq!(
            ctx.check(&req("127.0.0.1:3333", None, None)),
            AuthResult::Allow
        );
        assert_eq!(
            ctx.check(&req("localhost:3333", None, None)),
            AuthResult::Allow
        );
        assert_eq!(ctx.check(&req("[::1]:3333", None, None)), AuthResult::Allow);
        assert_eq!(
            ctx.check(&req("attacker.example", None, None)),
            AuthResult::Forbidden {
                reason: "host_not_allowed",
                hint: "Request Host is not on the loopback allowlist. Set FERRET_API_TOKEN to serve \
                       remote hosts.",
            }
        );
        assert_eq!(
            ctx.check(&req("127.0.0.1:3333", Some("http://x"), None)),
            AuthResult::Forbidden {
                reason: "origin_not_allowed",
                hint: "Browser-origin requests are not supported on this API. Use a server-side or \
                       CLI client.",
            }
        );
        // No Host header at all cannot be a loopback request.
        assert!(matches!(
            ctx.check(&RequestAuth::default()),
            AuthResult::Forbidden { .. }
        ));
    }

    #[test]
    fn a_remote_bind_with_the_override_still_rejects_a_browser_origin() {
        let mut ctx = ctx(None, false);
        ctx.allow_unauthenticated = true;
        ctx.bind_host = "0.0.0.0".to_string();
        // The Host allowlist is off (the operator opted in)…
        assert_eq!(
            ctx.check(&req("attacker.example", None, None)),
            AuthResult::Allow
        );
        // …but an Origin is still a browser and still refused.
        assert!(matches!(
            ctx.check(&req("attacker.example", Some("http://attacker"), None)),
            AuthResult::Forbidden {
                reason: "origin_not_allowed",
                ..
            }
        ));
    }

    #[test]
    fn the_bind_gate_refuses_a_remote_bind_with_no_token() {
        assert!(matches!(
            evaluate_bind_gate("127.0.0.1", None, false),
            BindGate::Allowed { .. }
        ));
        match evaluate_bind_gate("0.0.0.0", None, false) {
            BindGate::Refused { message } => {
                assert!(message.contains("FERRET_API_TOKEN"));
                assert!(message.contains("--allow-unauthenticated"));
            }
            other => panic!("expected a refusal, got {other:?}"),
        }
        // Either override opens it.
        assert!(matches!(
            evaluate_bind_gate("0.0.0.0", Some("t".into()), false),
            BindGate::Allowed { .. }
        ));
        assert!(matches!(
            evaluate_bind_gate("0.0.0.0", None, true),
            BindGate::Allowed { .. }
        ));
    }

    #[test]
    fn loopback_spellings_and_nothing_else() {
        for host in ["127.0.0.1", "127.1.2.3", "localhost", "::1", "[::1]"] {
            assert!(is_loopback_bind(host), "{host}");
        }
        for host in ["0.0.0.0", "::", "", "192.168.1.5", "example.com", "127.0.0"] {
            assert!(!is_loopback_bind(host), "{host}");
        }
    }

    #[test]
    fn an_empty_token_is_no_token() {
        assert_eq!(normalize_token(Some("   ")), None);
        assert_eq!(normalize_token(None), None);
        assert_eq!(normalize_token(Some(" abc ")), Some("abc".to_string()));
        // The environment wins over the file, and a missing file is no token at all.
        assert_eq!(
            resolve_token(Some("env"), Some("/nope")),
            Some("env".to_string())
        );
        assert_eq!(resolve_token(None, Some("/nope")), None);
    }
}
