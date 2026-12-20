//! The downloader, against a server on this computer. Nothing here touches the real network.

use std::io::{Read, Write};
use std::net::TcpListener;
use std::sync::atomic::AtomicBool;

use super::*;

/// Answers each request with `body` after `status`, announcing `announce` bytes if given, then
/// stops when `stall` is set (leaving the connection open without sending more).
fn serve(status: &'static str, body: Vec<u8>, announce: Option<usize>) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
    let address = listener.local_addr().expect("address");
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { return };
            let mut request = [0_u8; 2048];
            let _ = stream.read(&mut request);
            let length = announce.unwrap_or(body.len());
            let head = format!(
                "HTTP/1.1 {status}\r\nContent-Length: {length}\r\nConnection: close\r\n\r\n"
            );
            let _ = stream.write_all(head.as_bytes());
            let _ = stream.write_all(&body);
        }
    });
    format!("http://{address}/model.onnx")
}

fn folder(name: &str) -> PathBuf {
    let folder = std::env::temp_dir()
        .join(format!("rustysdr-{}", std::process::id()))
        .join(name);
    let _ = std::fs::remove_dir_all(&folder);
    folder
}

/// A body of a given size and the source that describes it.
fn source_for(body: &[u8], url: String) -> Source {
    let url: &'static str = Box::leak(url.into_boxed_str());
    let sha: &'static str = Box::leak(format!("{:x}", Sha256::digest(body)).into_boxed_str());
    Source {
        url,
        file: "model.onnx",
        size: body.len() as u64,
        sha256: sha,
    }
}

fn plain_agent() -> ureq::Agent {
    // Plain HTTP, to the local server; the real agent is HTTPS only.
    ureq::Agent::config_builder()
        .https_only(false)
        .timeout_recv_body(Some(Duration::from_secs(5)))
        .build()
        .into()
}

fn body() -> Vec<u8> {
    (0..300_000_u32).map(|n| (n % 251) as u8).collect()
}

fn leftovers(folder: &Path) -> Vec<String> {
    std::fs::read_dir(folder)
        .map(|entries| {
            entries
                .filter_map(Result::ok)
                .map(|entry| entry.file_name().to_string_lossy().into_owned())
                .collect()
        })
        .unwrap_or_default()
}

#[test]
fn the_real_agent_refuses_plain_http() {
    let body = body();
    let url = serve("200 OK", body.clone(), None);
    let folder = folder("download_https_only");
    let error = download(
        &agent(),
        source_for(&body, url),
        &folder,
        &AtomicBool::new(false),
        |_, _| {},
    )
    .expect_err("http is refused");
    assert!(matches!(error, DownloadError::Network(_)), "{error}");
    assert!(!leftovers(&folder).iter().any(|name| name == "model.onnx"));
}

#[test]
fn a_good_file_is_kept_and_progress_reaches_the_end() {
    let body = body();
    let url = serve("200 OK", body.clone(), None);
    let folder = folder("download_good");
    let mut last = (0, None);
    download(
        &plain_agent(),
        source_for(&body, url),
        &folder,
        &AtomicBool::new(false),
        |received, total| last = (received, total),
    )
    .expect("downloaded");
    assert_eq!(last, (body.len() as u64, Some(body.len() as u64)));
    assert_eq!(
        std::fs::read(folder.join("model.onnx")).expect("file"),
        body
    );
    assert_eq!(leftovers(&folder), ["model.onnx"]);
}

#[test]
fn a_file_with_the_wrong_checksum_is_not_kept() {
    let body = body();
    let mut other = body.clone();
    other[1_000] ^= 1;
    let url = serve("200 OK", other, None);
    let folder = folder("download_wrong");
    let error = download(
        &plain_agent(),
        source_for(&body, url),
        &folder,
        &AtomicBool::new(false),
        |_, _| {},
    )
    .expect_err("wrong file");
    assert!(matches!(error, DownloadError::WrongFile), "{error}");
    assert_eq!(leftovers(&folder), Vec::<String>::new());
}

#[test]
fn a_file_larger_than_the_model_is_refused_whatever_it_announces() {
    let body = body();
    let mut longer = body.clone();
    longer.extend_from_slice(&[0; 1_000]);
    // Announcing its size, and announcing nothing true: the server says less than it sends.
    for announce in [None, Some(10)] {
        let url = serve("200 OK", longer.clone(), announce);
        let folder = folder("download_large");
        let error = download(
            &plain_agent(),
            source_for(&body, url),
            &folder,
            &AtomicBool::new(false),
            |_, _| {},
        )
        .expect_err("too large");
        assert!(
            matches!(
                error,
                DownloadError::TooLarge | DownloadError::Network(_) | DownloadError::WrongFile
            ),
            "{announce:?}: {error}"
        );
        assert_eq!(leftovers(&folder), Vec::<String>::new());
    }
}

#[test]
fn a_dropped_connection_leaves_nothing_behind() {
    let body = body();
    // It announces the whole file and sends part of it.
    let url = serve("200 OK", body[..100_000].to_vec(), Some(body.len()));
    let folder = folder("download_dropped");
    let error = download(
        &plain_agent(),
        source_for(&body, url),
        &folder,
        &AtomicBool::new(false),
        |_, _| {},
    )
    .expect_err("short");
    assert!(
        matches!(error, DownloadError::Network(_) | DownloadError::WrongFile),
        "{error}"
    );
    assert_eq!(leftovers(&folder), Vec::<String>::new());
}

#[test]
fn a_server_error_is_reported_and_nothing_is_written() {
    let body = body();
    let url = serve("404 Not Found", Vec::new(), None);
    let folder = folder("download_404");
    let error = download(
        &plain_agent(),
        source_for(&body, url),
        &folder,
        &AtomicBool::new(false),
        |_, _| {},
    )
    .expect_err("404");
    assert!(matches!(error, DownloadError::Server(_)), "{error}");
    assert_eq!(leftovers(&folder), Vec::<String>::new());
}

#[test]
fn a_cancel_stops_it_and_keeps_nothing() {
    let body = body();
    let url = serve("200 OK", body.clone(), None);
    let folder = folder("download_cancel");
    let cancel = AtomicBool::new(true);
    let error = download(
        &plain_agent(),
        source_for(&body, url),
        &folder,
        &cancel,
        |_, _| {},
    )
    .expect_err("cancelled");
    assert!(matches!(error, DownloadError::Cancelled), "{error}");
    assert_eq!(leftovers(&folder), Vec::<String>::new());
}

#[test]
fn the_real_source_is_https_and_names_the_model_file() {
    assert!(DPDFNET2.url.starts_with("https://"));
    assert_eq!(DPDFNET2.file, "dpdfnet2.onnx");
    assert_eq!(DPDFNET2.sha256.len(), 64);
    assert!(
        DPDFNET2
            .sha256
            .bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
    );
}

/// Fetches the real model over the real network: `cargo test -- --ignored real_download`.
#[test]
#[ignore = "uses the network and downloads 10 MB"]
fn real_download_of_the_model_matches_its_checksum() {
    let folder = folder("download_real");
    let mut last = 0;
    download(
        &agent(),
        DPDFNET2,
        &folder,
        &AtomicBool::new(false),
        |received, _| last = received,
    )
    .expect("downloaded and checked");
    assert_eq!(last, DPDFNET2.size);
    assert_eq!(leftovers(&folder), ["dpdfnet2.onnx"]);
}
