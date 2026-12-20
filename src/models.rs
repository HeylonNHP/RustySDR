//! Fetches the neural noise-reduction model when the user has agreed to it
//! (`docs/NEURAL_NR_PLAN.md`, phase 3b).
//!
//! The address and the checksum are fixed here: nothing about what is fetched comes from the
//! config, the window or the network. The bytes go to a `.part` file beside the real one and are
//! renamed into place only once their SHA-256 matches, so a half or wrong file is never loaded.
//! It runs on a thread of its own and reports through the same events as everything else.

use std::fs::File;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use flume::Sender;
use messages::{Event, ModelDownload};
use sha2::{Digest, Sha256};

/// What to fetch and what it must turn out to be.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Source {
    pub url: &'static str,
    /// The file's name in the models folder.
    pub file: &'static str,
    /// Its size in bytes: more than this is refused, and fewer fails the checksum.
    pub size: u64,
    /// Its SHA-256, in lowercase hexadecimal.
    pub sha256: &'static str,
}

/// `dpdfnet2.onnx` from the DPDFNet release on Hugging Face (Apache-2.0).
pub(crate) const DPDFNET2: Source = Source {
    url: "https://huggingface.co/Ceva-IP/DPDFNet/resolve/main/onnx/dpdfnet2.onnx",
    file: "dpdfnet2.onnx",
    size: 10_178_747,
    sha256: "4f0ee28935b4a32abecc717d745416976565834d839601acf43031094b4dc94c",
};

/// How long a download may go without a byte before it is given up.
const STALL: Duration = Duration::from_secs(30);
/// How often progress is reported.
const REPORT_EVERY: Duration = Duration::from_millis(100);

/// Why a download did not give a file. Each says what to do in plain words.
#[derive(Debug, thiserror::Error)]
pub(crate) enum DownloadError {
    #[error("could not reach the server: {0}")]
    Network(String),
    #[error("the server answered with an error: {0}")]
    Server(String),
    #[error("the file is larger than the model it should be")]
    TooLarge,
    #[error("the downloaded file was not the expected model, so it was not kept")]
    WrongFile,
    #[error("could not write the file in {folder}: {reason}")]
    Disk { folder: PathBuf, reason: String },
    #[error("stopped")]
    Cancelled,
}

/// The agent for the real thing: HTTPS only, certificates checked by the system's store.
///
/// rustls marks its `ring` provider deprecated for lacking post-quantum key exchange. What is
/// fetched is a public file that is checked against a fixed hash, so nothing secret crosses the
/// connection, and the alternative (`aws-lc-rs`) needs a C toolchain, so it is used on purpose.
#[allow(deprecated)]
pub(crate) fn agent() -> ureq::Agent {
    ureq::Agent::config_builder()
        .https_only(true)
        .tls_config(
            ureq::tls::TlsConfig::builder()
                .provider(ureq::tls::TlsProvider::Rustls)
                .unversioned_rustls_crypto_provider(Arc::new(
                    rustls::crypto::ring::default_provider(),
                ))
                .root_certs(ureq::tls::RootCerts::PlatformVerifier)
                .build(),
        )
        .timeout_recv_body(Some(STALL))
        .timeout_connect(Some(STALL))
        .build()
        .into()
}

/// Fetch `source` into `folder`, calling `progress` with bytes received and bytes expected.
///
/// # Errors
///
/// Returns why nothing was kept. On any error, no file is left in the folder.
pub(crate) fn download(
    agent: &ureq::Agent,
    source: Source,
    folder: &Path,
    cancel: &AtomicBool,
    mut progress: impl FnMut(u64, Option<u64>),
) -> Result<(), DownloadError> {
    let disk = |error: std::io::Error| DownloadError::Disk {
        folder: folder.to_path_buf(),
        reason: error.to_string(),
    };
    std::fs::create_dir_all(folder).map_err(disk)?;
    let part = folder.join(format!("{}.part", source.file));
    let result = fetch(agent, source, &part, cancel, &mut progress);
    let result =
        result.and_then(|()| std::fs::rename(&part, folder.join(source.file)).map_err(disk));
    if result.is_err() {
        // Best effort: a leftover `.part` is overwritten by the next try anyway.
        let _ = std::fs::remove_file(&part);
    }
    result
}

fn fetch(
    agent: &ureq::Agent,
    source: Source,
    part: &Path,
    cancel: &AtomicBool,
    progress: &mut impl FnMut(u64, Option<u64>),
) -> Result<(), DownloadError> {
    let mut response = agent.get(source.url).call().map_err(|error| match error {
        ureq::Error::StatusCode(code) => DownloadError::Server(format!("status {code}")),
        other => DownloadError::Network(other.to_string()),
    })?;
    let total = response.body().content_length();
    if total.is_some_and(|total| total > source.size) {
        return Err(DownloadError::TooLarge);
    }
    let mut reader = response
        .body_mut()
        .with_config()
        .limit(source.size + 1)
        .reader();
    let disk = |error: std::io::Error| DownloadError::Disk {
        folder: part.parent().map(Path::to_path_buf).unwrap_or_default(),
        reason: error.to_string(),
    };
    let mut file = File::create(part).map_err(disk)?;
    let mut hash = Sha256::new();
    let mut buffer = vec![0_u8; 64 * 1024];
    let mut received = 0_u64;
    let mut last_report = Instant::now();
    loop {
        if cancel.load(Ordering::Relaxed) {
            return Err(DownloadError::Cancelled);
        }
        let read = reader
            .read(&mut buffer)
            .map_err(|error| DownloadError::Network(error.to_string()))?;
        if read == 0 {
            break;
        }
        received += read as u64;
        if received > source.size {
            return Err(DownloadError::TooLarge);
        }
        hash.update(&buffer[..read]);
        file.write_all(&buffer[..read]).map_err(disk)?;
        if last_report.elapsed() >= REPORT_EVERY {
            last_report = Instant::now();
            progress(received, total);
        }
    }
    file.flush().map_err(disk)?;
    drop(file);
    progress(received, total);
    if received != source.size || format!("{:x}", hash.finalize()) != source.sha256 {
        return Err(DownloadError::WrongFile);
    }
    Ok(())
}

/// The one download that may be running, and what stops it.
struct Running {
    cancel: Arc<AtomicBool>,
    thread: JoinHandle<()>,
}

/// Starts and stops downloads for the window, which asks by closure.
pub(crate) struct Downloads {
    folder: PathBuf,
    events: Sender<Event>,
    source: Source,
    running: Mutex<Option<Running>>,
}

impl Downloads {
    pub(crate) fn new(folder: PathBuf, events: Sender<Event>) -> Self {
        Self {
            folder,
            events,
            source: DPDFNET2,
            running: Mutex::new(None),
        }
    }

    /// Start fetching, unless a download is already going.
    pub(crate) fn start(&self) {
        let mut running = self.running.lock().unwrap_or_else(PoisonError::into_inner);
        if running
            .as_ref()
            .is_some_and(|run| !run.thread.is_finished())
        {
            return;
        }
        let cancel = Arc::new(AtomicBool::new(false));
        let (folder, events, source) = (self.folder.clone(), self.events.clone(), self.source);
        let flag = Arc::clone(&cancel);
        let span = tracing::Span::current();
        let thread = std::thread::Builder::new()
            .name("model download".into())
            .spawn(move || {
                let _entered = span.enter();
                tracing::info!(event = "model_download_started", file = source.file);
                let say = |what| {
                    // The window may already be closed.
                    let _ = events.send(Event::ModelDownload(what));
                };
                let result = download(&agent(), source, &folder, &flag, |received, total| {
                    say(ModelDownload::Progress { received, total });
                });
                match result {
                    Ok(()) => {
                        tracing::info!(event = "model_download_finished", file = source.file);
                        say(ModelDownload::Finished);
                    },
                    Err(DownloadError::Cancelled) => {
                        tracing::info!(event = "model_download_cancelled");
                        say(ModelDownload::Cancelled);
                    },
                    Err(error) => {
                        tracing::warn!(event = "model_download_failed", %error);
                        say(ModelDownload::Failed(format!(
                            "The noise-reduction model could not be downloaded: {error}."
                        )));
                    },
                }
            });
        match thread {
            Ok(thread) => *running = Some(Running { cancel, thread }),
            Err(error) => {
                tracing::error!(event = "model_download_thread_failed", %error);
                let _ = self
                    .events
                    .send(Event::ModelDownload(ModelDownload::Failed(format!(
                        "The noise-reduction model could not be downloaded: {error}."
                    ))));
            },
        }
    }

    /// Stop the download, if one is going. It reports `Cancelled` when it has.
    pub(crate) fn cancel(&self) {
        let running = self.running.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(run) = running.as_ref() {
            run.cancel.store(true, Ordering::Relaxed);
        }
    }

    /// Stop and wait for the thread, so that no `.part` file outlives the program.
    pub(crate) fn finish(&self) {
        self.cancel();
        let run = self
            .running
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
        if let Some(run) = run {
            let _ = run.thread.join();
        }
    }
}

#[cfg(test)]
mod tests;
