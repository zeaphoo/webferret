//! The client an engine adapter holds.
//!
//! One type covers both transports so an adapter never branches on which it has:
//! a browser-shaped [`ferret_tls::Session`] when one could be built, the plain
//! [`ferret_http::HttpClient`] otherwise. The difference is reported through
//! [`EngineClient::transport`] rather than through the call signature, because it
//! changes how much to trust a result, not what the adapter does with it.

use ferret_http::HttpClient;
use ferret_tls::{Session, SessionError};

use crate::engine::Transport;

/// A response reduced to what adapters need.
#[derive(Debug, Clone)]
pub struct ClientResponse {
    pub status: u16,
    pub content_type: Option<String>,
    pub headers: Vec<(String, String)>,
    pub body: String,
}

impl ClientResponse {
    pub fn header(&self, name: &str) -> Option<&str> {
        let needle = name.to_ascii_lowercase();
        self.headers
            .iter()
            .find(|(k, _)| *k == needle)
            .map(|(_, v)| v.as_str())
    }

    pub fn is_success(&self) -> bool {
        (200..=299).contains(&self.status)
    }
}

/// Why a request produced no response.
///
/// Two cases only, because that is the distinction an adapter acts on: a timeout is
/// our budget running out, anything else is the transport failing.
#[derive(Debug)]
pub enum ClientError {
    Timeout,
    Transport(String),
}

/// Either transport, behind one interface.
#[derive(Debug)]
pub enum EngineClient {
    Session(Box<Session>),
    Plain(Box<HttpClient>),
}

impl EngineClient {
    /// Warm a session-backed client, or do nothing on the plain one.
    pub async fn prepare(&self) {
        if let Self::Session(session) = self {
            session.warm_up().await;
        }
    }

    /// Prefer the session; fall back with a log line when it could not be built.
    pub fn new(engine: &'static str, plain: HttpClient, session: Option<Session>) -> Self {
        match session {
            Some(s) => Self::Session(Box::new(s)),
            None => {
                tracing::debug!(
                    engine,
                    "no browser-shaped session; engine will run on the plain client and \
                     report a degraded transport"
                );
                Self::Plain(Box::new(plain))
            }
        }
    }

    pub fn transport(&self) -> Transport {
        match self {
            Self::Session(_) => Transport::Tls,
            Self::Plain(_) => Transport::Plain,
        }
    }

    pub async fn get(
        &self,
        url: &str,
        headers: &[(&str, &str)],
    ) -> Result<ClientResponse, ClientError> {
        match self {
            Self::Session(s) => {
                let r = s.get(url, headers).await.map_err(map_session_error)?;
                Ok(ClientResponse {
                    status: r.status,
                    content_type: r.content_type,
                    headers: r.headers,
                    body: String::from_utf8_lossy(&r.body).into_owned(),
                })
            }
            Self::Plain(h) => {
                let r = h.get(url, headers).await.map_err(map_http_error)?;
                Ok(ClientResponse {
                    status: r.status,
                    content_type: r.content_type,
                    headers: r.headers,
                    body: String::from_utf8_lossy(&r.body).into_owned(),
                })
            }
        }
    }

    pub async fn post_form(
        &self,
        url: &str,
        body: &str,
        headers: &[(&str, &str)],
    ) -> Result<ClientResponse, ClientError> {
        match self {
            Self::Session(s) => {
                let r = s
                    .post_form(url, body, headers)
                    .await
                    .map_err(map_session_error)?;
                Ok(ClientResponse {
                    status: r.status,
                    content_type: r.content_type,
                    headers: r.headers,
                    body: String::from_utf8_lossy(&r.body).into_owned(),
                })
            }
            Self::Plain(h) => {
                let r = h
                    .post_form(url, body, headers)
                    .await
                    .map_err(map_http_error)?;
                Ok(ClientResponse {
                    status: r.status,
                    content_type: r.content_type,
                    headers: r.headers,
                    body: String::from_utf8_lossy(&r.body).into_owned(),
                })
            }
        }
    }
}

fn map_session_error(e: SessionError) -> ClientError {
    match e {
        SessionError::Timeout { .. } => ClientError::Timeout,
        other => ClientError::Transport(other.to_string()),
    }
}

fn map_http_error(e: ferret_http::HttpError) -> ClientError {
    match e {
        ferret_http::HttpError::Timeout { .. } => ClientError::Timeout,
        other => ClientError::Transport(other.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ferret_config::Config;
    use ferret_tls::{BrowserProfile, ClaimedPlatform, SessionSpec};
    use std::time::Duration;

    fn http() -> HttpClient {
        HttpClient::new(&Config::default()).expect("client builds")
    }

    fn session() -> Session {
        Session::new(SessionSpec {
            engine: "test",
            warmup_url: None,
            headers: vec![("Accept-Language", "en-US,en;q=0.9")],
            max_bytes: 4096,
            timeout: Duration::from_secs(1),
            profile: BrowserProfile::Chrome149,
            platform: ClaimedPlatform::Linux,
            proxy: None,
            no_proxy: None,
        })
        .expect("session builds")
    }

    #[test]
    fn a_session_reports_the_tls_transport() {
        let c = EngineClient::new("test", http(), Some(session()));
        assert_eq!(c.transport(), Transport::Tls);
    }

    #[test]
    fn no_session_reports_a_degraded_transport() {
        let c = EngineClient::new("test", http(), None);
        // Reported, not advised on: `Plain` is what a telemetry row shows for an engine that could
        // not build a session.
        assert_eq!(c.transport(), Transport::Plain);
    }

    #[test]
    fn both_transports_expose_the_same_response_shape() {
        // The compile-time property is what matters: adapters call `get`/`post_form`
        // without knowing which transport they hold.
        let with = EngineClient::new("test", http(), Some(session()));
        let without = EngineClient::new("test", http(), None);
        assert_ne!(with.transport(), without.transport());
    }
}
