//! CLI-level proof for the slice-A commands: the binary can pack a fixture, and the archive it
//! writes is readable by the library. `open` is exercised through its handler tests; a spawned
//! listener would only make this test flaky on a busy port.

use std::path::{Path, PathBuf};
use std::process::Command;

use ferret_pack::{archive_response, embedded_from, open_index};
use ferret_zim::{Reader, ns};

fn fixture() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../testdata/mirrors/mini")
        .canonicalize()
        .expect("the fixture mirror exists")
}

fn temp_dir(name: &str) -> PathBuf {
    let root = std::env::temp_dir().join(format!(
        "ferret-cli-{name}-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("clock")
            .as_nanos()
    ));
    std::fs::create_dir_all(&root).expect("temp dir");
    root
}

#[test]
fn pack_writes_a_readable_archive() {
    let out = temp_dir("pack").join("mini.zim");
    let output = Command::new(env!("CARGO_BIN_EXE_ferret"))
        .args([
            "pack",
            fixture().to_str().expect("utf8"),
            "--out",
            out.to_str().expect("utf8"),
            "--date",
            "2026-01-01",
        ])
        .output()
        .expect("run ferret pack");

    assert!(
        output.status.success(),
        "ferret pack failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(
        String::from_utf8_lossy(&output.stderr).contains("entries"),
        "the summary should name the entry count"
    );
    assert!(out.is_file(), "the archive was not written");

    let reader = Reader::open(&out).expect("open the archive");
    assert_eq!(
        reader.main_page_ref(),
        Some((ns::CONTENT, "index.html".to_string()))
    );
    assert_eq!(
        reader.get(ns::METADATA, "Date").expect("date").data,
        b"2026-01-01"
    );
    let _ = std::fs::remove_dir_all(out.parent().expect("parent"));
}

#[test]
fn pack_index_builds_a_searchable_private_index() {
    let out = temp_dir("index");
    let zim = out.join("mini.zim");
    let output = Command::new(env!("CARGO_BIN_EXE_ferret"))
        .args([
            "pack",
            fixture().to_str().expect("utf8"),
            "--index",
            "--out",
            zim.to_str().expect("utf8"),
        ])
        .output()
        .expect("run ferret pack --index");
    assert!(
        output.status.success(),
        "ferret pack --index failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let reader = Reader::open(&zim).expect("open archive");
    let blob = reader
        .get(ferret_zim::ns::SEARCH, ferret_pack::INDEX_PATH)
        .expect("private index entry");
    let index = open_index(&blob.data).expect("open index");
    let hits = index.search("mini", 5).expect("search");
    assert!(!hits.is_empty());
    let _ = std::fs::remove_dir_all(out);
}

#[test]
fn pack_binary_appends_the_archive_and_the_viewer_can_find_it() {
    let out = temp_dir("binary");
    let packed = out.join("viewer");
    let output = Command::new(env!("CARGO_BIN_EXE_ferret"))
        .args([
            "pack",
            fixture().to_str().expect("utf8"),
            "--format",
            "binary",
            "--base",
            env!("CARGO_BIN_EXE_ferret"),
            "--out",
            packed.to_str().expect("utf8"),
        ])
        .output()
        .expect("run ferret pack --format binary");
    assert!(
        output.status.success(),
        "ferret pack --format binary failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(packed.is_file());
    let reader = embedded_from(&packed).expect("the archive is at the trailer");
    assert_eq!(
        reader.main_page_ref(),
        Some((ferret_zim::ns::CONTENT, "index.html".to_string()))
    );
    let _ = std::fs::remove_dir_all(out);
}

#[test]
fn help_names_the_new_commands() {
    let output = Command::new(env!("CARGO_BIN_EXE_ferret"))
        .arg("--help")
        .output()
        .expect("run ferret --help");
    // `ferret --help` uses clap's help error path, which this binary reports with exit code 2;
    // the content is what this test owns.
    let text = String::from_utf8_lossy(&output.stdout);
    assert!(text.contains("pack"), "{text}");
    assert!(text.contains("open"), "{text}");
    assert!(text.contains("warmup"), "{text}");
}

/// A tiny blocking HTTP server for the CLI clone test. It stops after a fixed number of requests,
/// which is enough for the seed and its two assets.
fn start_static_server() -> (
    String,
    std::sync::Arc<std::sync::atomic::AtomicBool>,
    std::thread::JoinHandle<()>,
) {
    use std::io::{ErrorKind, Read, Write};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind");
    listener.set_nonblocking(true).expect("nonblocking");
    let address = listener.local_addr().expect("address");
    let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let stop_for_thread = std::sync::Arc::clone(&stop);
    let handle = std::thread::spawn(move || {
        while !stop_for_thread.load(std::sync::atomic::Ordering::Relaxed) {
            let (mut stream, _) = match listener.accept() {
                Ok(connection) => connection,
                Err(error) if error.kind() == ErrorKind::WouldBlock => {
                    std::thread::sleep(std::time::Duration::from_millis(5));
                    continue;
                }
                Err(_) => break,
            };
            let mut request = [0u8; 4096];
            let Ok(n) = stream.read(&mut request) else {
                continue;
            };
            let request = String::from_utf8_lossy(&request[..n]);
            let path = request
                .lines()
                .next()
                .and_then(|line| line.split_whitespace().nth(1))
                .unwrap_or("/");
            let (content_type, body): (&str, &[u8]) = match path {
                "/" => (
                    "text/html",
                    b"<!doctype html><title>Home</title><script>alert(1)</script><noscript><p>fallback</p></noscript><div id=\"__consent\" class=\"md-consent\">consent</div><h1>home</h1><a href=\"/docs.html\">docs</a><img src=\"/logo.png\">",
                ),
                "/docs.html" => ("text/html", b"<!doctype html><title>Docs</title><h1>docs</h1>"),
                "/logo.png" => ("image/png", b"\x89PNG"),
                _ => ("text/plain", b"missing"),
            };
            let status = if path == "/" || path == "/docs.html" || path == "/logo.png" {
                "200 OK"
            } else {
                "404 Not Found"
            };
            let response = format!(
                "HTTP/1.1 {status}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                body.len()
            );
            let _ = stream.write_all(response.as_bytes());
            let _ = stream.write_all(body);
        }
    });
    (format!("http://{address}"), stop, handle)
}

#[test]
fn clone_no_render_writes_a_script_free_mirror() {
    let out = temp_dir("clone");
    let (origin, stop, server) = start_static_server();
    let output = Command::new(env!("CARGO_BIN_EXE_ferret"))
        .args([
            "clone",
            &format!("{origin}/"),
            "--no-render",
            "--no-robots",
            "--no-sitemap",
            "--no-resume",
            "--keep-noscript",
            "--mobile",
            "--out",
            out.to_str().expect("utf8"),
            "--quiet",
        ])
        .output()
        .expect("run ferret clone");
    stop.store(true, std::sync::atomic::Ordering::Relaxed);
    let _ = server.join();

    assert!(
        output.status.success(),
        "ferret clone failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let mirror = out.join("127.0.0.1");
    let index = std::fs::read_to_string(mirror.join("index.html")).expect("index");
    assert!(!index.contains("<script"), "{index}");
    assert!(index.contains("fallback"), "{index}");
    assert!(!index.to_ascii_lowercase().contains("<noscript"), "{index}");
    assert!(index.contains("id=\"ferret-mobile\""), "{index}");
    assert!(index.contains("ferret-overlays"), "{index}");
    assert!(!index.contains("id=\"__consent\""), "{index}");
    assert!(index.contains("charset=\"utf-8\""), "{index}");
    assert!(index.contains("docs.html/index.html"), "{index}");
    assert!(mirror.join("docs.html/index.html").is_file());
    assert!(mirror.join("_ferret/127.0.0.1/logo.png").is_file());

    // The same mirror packs, and the archive handler serves the page the clone wrote.
    let zim = out.join("mirror.zim");
    let pack = Command::new(env!("CARGO_BIN_EXE_ferret"))
        .args([
            "pack",
            mirror.to_str().expect("utf8"),
            "--out",
            zim.to_str().expect("utf8"),
            "--date",
            "2026-01-01",
        ])
        .output()
        .expect("run ferret pack");
    assert!(
        pack.status.success(),
        "ferret pack failed: {}",
        String::from_utf8_lossy(&pack.stderr)
    );
    let reader = Reader::open(&zim).expect("open archive");
    assert_eq!(archive_response(&reader, "/").status, 302);
    assert_eq!(
        archive_response(&reader, "/docs.html/index.html").status,
        200
    );
    assert_eq!(
        archive_response(&reader, "/_ferret/127.0.0.1/logo.png").status,
        200
    );
    let _ = std::fs::remove_dir_all(out);
}

/// `ferret config --set` writes a file the loader reads back, and refuses a key it would ignore.
#[test]
fn config_set_writes_a_value_and_refuses_an_unknown_key() {
    let data_dir = temp_dir("config");
    let run = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_ferret"))
            .args(args)
            .env("FERRET_DATA_DIR", &data_dir)
            .output()
            .expect("run ferret config")
    };

    let set = run(&["config", "--set", "learn_routing=false"]);
    assert!(
        set.status.success(),
        "config --set failed: {}",
        String::from_utf8_lossy(&set.stderr)
    );
    let printed: serde_json::Value =
        serde_json::from_slice(&set.stdout).expect("one JSON document on stdout");
    assert_eq!(printed["written"], true);
    assert_eq!(printed["changed"][0], "learn_routing");

    let file = std::fs::read_to_string(data_dir.join("config.toml")).expect("config file");
    assert!(file.contains("learn_routing = false"), "{file}");

    // The effective configuration now says false, through the same loader every command uses.
    let show = run(&["config"]);
    let effective: serde_json::Value =
        serde_json::from_slice(&show.stdout).expect("the effective config");
    assert_eq!(effective["learn_routing"], false);

    // A typo is refused by name, and the file is left alone.
    let bad = run(&["config", "--set", "learn_routin=false"]);
    assert!(!bad.status.success(), "an unknown key must fail");
    let message = String::from_utf8_lossy(&bad.stderr);
    assert!(message.contains("unknown config key"), "{message}");
    let after = std::fs::read_to_string(data_dir.join("config.toml")).expect("config file");
    assert_eq!(after, file, "a refused edit must not rewrite the file");
}

/// `ferret warmup` prepares what is local and reports an absent browser as skipped, not failed.
#[test]
fn warmup_reports_the_local_costs_and_never_fails_on_an_absent_browser() {
    let data_dir = temp_dir("warmup");
    let output = Command::new(env!("CARGO_BIN_EXE_ferret"))
        .args(["warmup", "--json"])
        .env("FERRET_DATA_DIR", &data_dir)
        .env_remove("FERRET_BROWSER_PATH")
        .output()
        .expect("run ferret warmup");
    assert!(
        output.status.success(),
        "warmup failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let report: serde_json::Value =
        serde_json::from_slice(&output.stdout).expect("one JSON document on stdout");
    assert_eq!(report["ok"], true, "{report}");
    let names: Vec<&str> = report["checks"]
        .as_array()
        .expect("checks")
        .iter()
        .map(|check| check["name"].as_str().unwrap_or_default())
        .collect();
    assert_eq!(
        names,
        vec!["store", "http", "browser", "models"],
        "{report}"
    );
    assert!(data_dir.join("cache.db").is_file(), "the store was created");
}

/// `doctor --fix --dry-run` prints what it would do and changes nothing.
#[test]
fn doctor_dry_run_plans_the_fix_without_running_it() {
    let data_dir = temp_dir("doctor-dry");
    let output = Command::new(env!("CARGO_BIN_EXE_ferret"))
        .args(["doctor", "--fix", "--dry-run", "--json"])
        .env("FERRET_DATA_DIR", &data_dir)
        .env_remove("FERRET_BROWSER_PATH")
        .output()
        .expect("run ferret doctor");
    let report: serde_json::Value =
        serde_json::from_slice(&output.stdout).expect("one JSON document on stdout");
    let applied = report["applied"].as_array().expect("an applied array");
    // With no browser on this machine the browser fix is the one planned; a machine that has one
    // plans nothing, which is also correct.
    for entry in applied {
        assert_eq!(entry["ran"], false, "{entry}");
        assert_eq!(entry["ok"], true, "{entry}");
    }
    assert!(
        !data_dir.join("browsers").exists()
            || std::fs::read_dir(data_dir.join("browsers"))
                .map(|mut dir| dir.next().is_none())
                .unwrap_or(true),
        "a dry run must not install anything"
    );
}
