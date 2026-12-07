//! A PDF is read as text, not as lossy bytes.
//!
//! `pdf-extract` is pure Rust and takes the bytes already in memory, so the test serves a tiny
//! generated PDF from loopback and asserts the fetch path turned it into its text.

use std::io::{Read, Write};
use std::net::TcpListener;
use std::thread;

use ferret_config::Config;
use ferret_fetch::{FetchRequest, Fetcher};

fn pdf_bytes(text: &str) -> Vec<u8> {
    let content = format!("BT /F1 24 Tf 72 720 Td ({text}) Tj ET\n");
    let objects = [
        "<< /Type /Catalog /Pages 2 0 R >>".to_string(),
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_string(),
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Contents 4 0 R \
         /Resources << /Font << /F1 5 0 R >> >> >>"
            .to_string(),
        format!(
            "<< /Length {} >>\nstream\n{}endstream",
            content.len(),
            content
        ),
        "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".to_string(),
    ];
    let mut out = String::from("%PDF-1.4\n");
    let mut offsets = Vec::new();
    for (index, object) in objects.iter().enumerate() {
        offsets.push(out.len());
        out.push_str(&format!("{} 0 obj\n{}\nendobj\n", index + 1, object));
    }
    let xref_at = out.len();
    out.push_str(&format!(
        "xref\n0 {}\n0000000000 65535 f \n",
        objects.len() + 1
    ));
    for offset in &offsets {
        out.push_str(&format!("{offset:010} 00000 n \n"));
    }
    out.push_str(&format!(
        "trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{}\n%%EOF\n",
        objects.len() + 1,
        xref_at
    ));
    out.into_bytes()
}

fn serve(body: Vec<u8>) -> std::net::SocketAddr {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
    let addr = listener.local_addr().expect("addr");
    thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let body = body.clone();
            thread::spawn(move || {
                let mut stream = stream;
                let mut buf = [0u8; 4096];
                let _ = stream.read(&mut buf);
                let header = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/pdf\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                );
                let _ = stream.write_all(header.as_bytes());
                let _ = stream.write_all(&body);
                let _ = stream.flush();
            });
        }
    });
    addr
}

fn fetcher() -> Fetcher {
    let cfg = Config {
        data_dir: std::env::temp_dir().join(format!(
            "ferret-fetch-pdf-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        )),
        cache_enabled: false,
        ..Config::default()
    };
    Fetcher::from_config(&cfg).expect("an HTTP client builds without the network")
}

#[tokio::test]
async fn a_pdf_is_returned_as_its_text() {
    let addr = serve(pdf_bytes("Hello PDF"));
    let outcome = fetcher()
        .fetch(
            &format!("http://{addr}/paper.pdf"),
            &FetchRequest {
                render: false,
                force_refresh: true,
                headers: Vec::new(),

                ..FetchRequest::default()
            },
        )
        .await;
    assert!(outcome.failure.is_none(), "{:?}", outcome.failure);
    assert!(
        outcome.payload.markdown.contains("Hello PDF"),
        "markdown was {:?}",
        outcome.payload.markdown
    );
    assert_eq!(
        outcome.payload.http_status,
        Some(200),
        "the document was served by the HTTP rung"
    );
}

#[tokio::test]
async fn an_unreadable_pdf_falls_back_rather_than_failing() {
    let addr = serve(b"%PDF-1.4\nnot actually a pdf".to_vec());
    let outcome = fetcher()
        .fetch(
            &format!("http://{addr}/broken.pdf"),
            &FetchRequest {
                render: false,
                force_refresh: true,
                headers: Vec::new(),

                ..FetchRequest::default()
            },
        )
        .await;
    assert!(outcome.failure.is_none(), "{:?}", outcome.failure);
    assert_eq!(outcome.payload.http_status, Some(200));
}
