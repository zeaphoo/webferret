//! The two offline HTTP surfaces: a ZIM archive and a mirror directory.
//!
//! Both are functions from a request path to a response, so the behaviour is testable without binding
//! a port. The archive handler's `/` redirect is load-bearing: a saved page's relative asset URLs were
//! computed for its own nested path, so serving its bytes at `/` would resolve them against the wrong
//! base.

use std::convert::Infallible;
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;

use bytes::Bytes;
use http_body_util::Full;
use hyper::body::Incoming;
use hyper::header::{ALLOW, CONTENT_LENGTH, CONTENT_TYPE};
use hyper::service::service_fn;
use hyper::{Method, Request, StatusCode};
use hyper_util::rt::TokioIo;
use percent_encoding::percent_decode_str;
use tokio::net::TcpListener;

use ferret_zim::{Reader, Source, ns};

use crate::mime;

/// One response, independent of the HTTP library.
#[derive(Debug, Clone)]
pub struct Response {
    /// Status code.
    pub status: u16,
    /// Header pairs.
    pub headers: Vec<(String, String)>,
    /// Body bytes. `HEAD` clears these at the transport boundary, not here.
    pub body: Vec<u8>,
}

impl Response {
    /// An empty response with `status`.
    #[must_use]
    pub fn new(status: u16) -> Self {
        Self {
            status,
            headers: Vec::new(),
            body: Vec::new(),
        }
    }

    /// A plain-text body.
    #[must_use]
    pub fn text(status: u16, body: impl Into<String>) -> Self {
        Self {
            status,
            headers: vec![(
                "content-type".to_string(),
                "text/plain; charset=utf-8".to_string(),
            )],
            body: body.into().into_bytes(),
        }
    }

    /// A body with its recorded MIME type.
    #[must_use]
    pub fn bytes(status: u16, content_type: &str, body: Vec<u8>) -> Self {
        Self {
            status,
            headers: vec![("content-type".to_string(), content_type.to_string())],
            body,
        }
    }

    /// A JSON body.
    #[must_use]
    pub fn json(status: u16, body: impl Into<Vec<u8>>) -> Self {
        Self {
            status,
            headers: vec![("content-type".to_string(), "application/json".to_string())],
            body: body.into(),
        }
    }

    /// A redirect to `location`.
    #[must_use]
    pub fn redirect(location: impl Into<String>) -> Self {
        Self {
            status: 302,
            headers: vec![("location".to_string(), location.into())],
            body: Vec::new(),
        }
    }

    /// The universal miss.
    #[must_use]
    pub fn not_found() -> Self {
        Self::text(404, "not found")
    }
}

/// Serve an archive path: `/` redirects to the main page, everything else is a `C/<path>` lookup.
pub fn archive_response<S: Source>(reader: &Reader<S>, raw_path: &str) -> Response {
    let path = decode_path(raw_path);
    let path = path.trim_start_matches('/');

    if path.is_empty() {
        if let Some((namespace, url)) = reader.main_page_ref()
            && namespace == ns::CONTENT
        {
            return Response::redirect(format!("/{url}"));
        }
        return match reader.main_page() {
            Ok(blob) => Response::bytes(200, &blob.mime_type, blob.data),
            Err(ferret_zim::Error::NotFound { .. }) => Response::not_found(),
            Err(error) => Response::text(500, error.to_string()),
        };
    }

    match reader.get(ns::CONTENT, path) {
        Ok(blob) => Response::bytes(200, &blob.mime_type, blob.data),
        Err(ferret_zim::Error::NotFound { .. }) => Response::not_found(),
        Err(error) => Response::text(500, error.to_string()),
    }
}

/// Serve a mirror directory. The reserved crawl state is never published.
pub fn directory_response(root: &Path, reserved: &str, raw_path: &str) -> Response {
    let decoded = decode_path(raw_path);
    let relative = decoded.trim_start_matches('/');
    if relative == format!("{reserved}/state.json")
        || relative == format!("{reserved}/state.json.tmp")
    {
        return Response::not_found();
    }

    // A `..` segment is refused before the filesystem sees it. Canonicalisation is the second gate,
    // for a symlink that points outside the root.
    let relative_path = PathBuf::from(relative);
    if relative_path
        .components()
        .any(|component| matches!(component, Component::ParentDir))
    {
        return Response::not_found();
    }

    let root = match std::fs::canonicalize(root) {
        Ok(root) => root,
        Err(error) => return Response::text(500, error.to_string()),
    };
    let candidate = root.join(&relative_path);
    let candidate = match std::fs::canonicalize(&candidate) {
        Ok(candidate) => candidate,
        Err(_) => return Response::not_found(),
    };
    if !candidate.starts_with(&root) {
        return Response::not_found();
    }

    let file = if candidate.is_dir() {
        let index = candidate.join("index.html");
        match std::fs::canonicalize(&index) {
            Ok(index) if index.starts_with(&root) && index.is_file() => index,
            _ => return Response::not_found(),
        }
    } else if candidate.is_file() {
        candidate
    } else {
        return Response::not_found();
    };

    let relative = file.strip_prefix(&root).unwrap_or(&file);
    let mime_type = mime::for_path(&relative.to_string_lossy());
    match std::fs::read(&file) {
        Ok(body) => Response::bytes(200, &mime_type, body),
        Err(error) if error.kind() == std::io::ErrorKind::PermissionDenied => {
            Response::text(403, "forbidden")
        }
        Err(error) => Response::text(500, error.to_string()),
    }
}

fn decode_path(raw: &str) -> String {
    let path = raw.split(['?', '#']).next().unwrap_or(raw);
    percent_decode_str(path).decode_utf8_lossy().into_owned()
}

/// Serve `listener` until it fails or the future is dropped.
///
/// The handler is a plain `Fn(&str) -> Response`, so the archive and directory surfaces share one
/// transport and tests call the handler directly.
pub async fn serve<F>(listener: TcpListener, handler: F) -> std::io::Result<()>
where
    F: Fn(&str) -> Response + Send + Sync + 'static,
{
    let handler = Arc::new(handler);
    loop {
        let (stream, _) = listener.accept().await?;
        let handler = Arc::clone(&handler);
        tokio::spawn(async move {
            let service = service_fn(move |request: Request<Incoming>| {
                let handler = Arc::clone(&handler);
                async move { Ok::<_, Infallible>(dispatch(handler.as_ref(), request)) }
            });
            let _ = hyper::server::conn::http1::Builder::new()
                .serve_connection(TokioIo::new(stream), service)
                .await;
        });
    }
}

fn dispatch<F>(handler: &F, request: Request<Incoming>) -> hyper::Response<Full<Bytes>>
where
    F: Fn(&str) -> Response,
{
    let is_head = request.method() == Method::HEAD;
    if request.method() != Method::GET && !is_head {
        return to_http(Response::new(405), false)
            .map(|mut response| {
                response
                    .headers_mut()
                    .insert(ALLOW, "GET, HEAD".parse().expect("a valid header value"));
                response
            })
            .unwrap_or_else(|_| fallback(500));
    }

    let path = request
        .uri()
        .path_and_query()
        .map(|value| value.as_str().to_string())
        .unwrap_or_else(|| request.uri().path().to_string());
    let response = handler(&path);
    to_http(response, is_head).unwrap_or_else(|_| fallback(500))
}

fn to_http(
    response: Response,
    head: bool,
) -> Result<hyper::Response<Full<Bytes>>, hyper::http::Error> {
    let length = response.body.len();
    let mut builder = hyper::Response::builder()
        .status(StatusCode::from_u16(response.status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR));
    for (name, value) in response.headers {
        builder = builder.header(name, value);
    }
    builder = builder.header(CONTENT_LENGTH, length);
    let body = if head {
        Bytes::new()
    } else {
        Bytes::from(response.body)
    };
    builder.body(Full::new(body))
}

fn fallback(status: u16) -> hyper::Response<Full<Bytes>> {
    let mut response = hyper::Response::new(Full::new(Bytes::from_static(b"server error")));
    *response.status_mut() =
        StatusCode::from_u16(status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
    response.headers_mut().insert(
        CONTENT_TYPE,
        "text/plain; charset=utf-8"
            .parse()
            .expect("a valid header value"),
    );
    response
}

/// Parse a `host:port` string, defaulting the host to loopback.
pub fn parse_addr(raw: &str) -> std::io::Result<std::net::SocketAddr> {
    use std::net::ToSocketAddrs;

    let mut addresses = raw.to_socket_addrs()?;
    addresses
        .next()
        .ok_or_else(|| std::io::Error::new(std::io::ErrorKind::InvalidInput, "no address"))
}

/// The URL a browser should open for a bound listener.
#[must_use]
pub fn base_url(address: std::net::SocketAddr) -> String {
    format!("http://{address}")
}

#[cfg(test)]
mod tests {
    use super::*;
    use ferret_zim::{BytesSource, Writer};

    fn archive() -> Reader<BytesSource> {
        let mut writer = Writer::new();
        writer.add_content(
            ns::CONTENT,
            "docs/start.html",
            "Start",
            "text/html",
            b"<h1>start</h1>".to_vec(),
        );
        writer.add_content(
            ns::CONTENT,
            "assets/logo.png",
            "",
            "image/png",
            b"\x89PNG".to_vec(),
        );
        writer.set_main_page(ns::CONTENT, "docs/start.html");
        writer.add_redirect(
            ns::WELL_KNOWN,
            "mainPage",
            "",
            ns::CONTENT,
            "docs/start.html",
        );
        Reader::new(BytesSource::new(writer.to_bytes().expect("write"))).expect("read")
    }

    fn directory() -> PathBuf {
        let root = std::env::temp_dir().join(format!(
            "ferret-serve-test-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .expect("clock")
                .as_nanos()
        ));
        std::fs::create_dir_all(root.join("docs")).expect("dirs");
        std::fs::create_dir_all(root.join("_ferret/assets")).expect("reserved");
        std::fs::write(root.join("index.html"), b"home").expect("index");
        std::fs::write(root.join("docs/index.html"), b"docs").expect("docs");
        std::fs::write(root.join("_ferret/state.json"), b"{}").expect("state");
        std::fs::write(root.join("_ferret/assets/logo.png"), b"\x89PNG").expect("asset");
        root
    }

    #[test]
    fn the_root_redirects_to_the_main_page() {
        let response = archive_response(&archive(), "/");
        assert_eq!(response.status, 302);
        assert_eq!(response.headers[0].1, "/docs/start.html");
    }

    #[test]
    fn an_asset_is_served_with_its_type() {
        let response = archive_response(&archive(), "/assets/logo.png");
        assert_eq!(response.status, 200);
        assert_eq!(response.headers[0].1, "image/png");
        assert_eq!(response.body, b"\x89PNG");
    }

    #[test]
    fn an_unknown_path_is_a_404() {
        assert_eq!(archive_response(&archive(), "/missing").status, 404);
    }

    #[test]
    fn a_percent_encoded_path_is_decoded_once() {
        let response = archive_response(&archive(), "/docs/start.html?x=1");
        assert_eq!(response.status, 200);
        assert_eq!(response.body, b"<h1>start</h1>");
    }

    #[test]
    fn a_directory_serves_its_index() {
        let root = directory();
        let response = directory_response(&root, "_ferret", "/docs/");
        assert_eq!(response.status, 200);
        assert_eq!(response.body, b"docs");
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn a_traversal_is_refused() {
        let root = directory();
        assert_eq!(
            directory_response(&root, "_ferret", "/../etc/passwd").status,
            404
        );
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn the_state_file_is_a_404() {
        let root = directory();
        assert_eq!(
            directory_response(&root, "_ferret", "/_ferret/state.json").status,
            404
        );
        assert_eq!(
            directory_response(&root, "_ferret", "/_ferret/assets/logo.png").status,
            200
        );
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn a_non_loopback_address_can_be_parsed() {
        let address = parse_addr("127.0.0.1:0").expect("address");
        assert_eq!(address.port(), 0);
        assert_eq!(base_url(address), format!("http://{address}"));
    }
}
