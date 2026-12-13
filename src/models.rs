use anyhow::{Context, Result, ensure};
use sha2::{Digest, Sha256};
use std::fs::{self, File};
use std::io::{IsTerminal, Read, Write, stderr};
use std::path::{Path, PathBuf};
use std::time::Duration;
use ureq::Agent;
use ureq::tls::{RootCerts, TlsConfig, TlsProvider};

const TIMEOUT: Duration = Duration::from_secs(30);
const BLOCK: usize = 64 * 1024;
const MEGABYTE: u64 = 1_000_000;

struct Model {
    name: &'static str,
    file: &'static str,
    url: &'static str,
    size: u64,
    sha256: &'static str,
}

const THAI: Model = Model {
    name: "Thai voice",
    file: "thai.onnx",
    url: "https://huggingface.co/pythainlp/MakHamTTS/resolve/cd812941e8848bffe0dcc9182720ba7cc8ddd13e/paradee_thai/paradee_thai.onnx",
    size: 34_778_468,
    sha256: "245dd682d70b9ec72ff480ecd1fa139d1c792100417a97f1f56390c9965a7a1e",
};

const ENGLISH: Model = Model {
    name: "English voice",
    file: "english.onnx",
    url: "https://huggingface.co/onnx-community/Kokoro-82M-v1.0-ONNX/resolve/1939ad2a8e416c0acfeecc08a694d14ef25f2231/onnx/model_quantized.onnx",
    size: 92_361_116,
    sha256: "fbae9257e1e05ffc727e951ef9b9c98418e6d79f1c9b6b13bd59f5c9028a1478",
};

pub struct Models {
    pub thai: PathBuf,
    pub english: PathBuf,
}

pub fn prepare() -> Result<Models> {
    let folder = dirs::data_local_dir()
        .context("cannot find your local data folder")?
        .join("read-noi-na")
        .join("models");
    let models = [&THAI, &ENGLISH];
    if !models.iter().all(|model| model.is_ready(&folder)) {
        fetch_missing(&folder, &models)?;
    }
    Ok(Models {
        thai: folder.join(THAI.file),
        english: folder.join(ENGLISH.file),
    })
}

fn fetch_missing(folder: &Path, models: &[&Model]) -> Result<()> {
    fs::create_dir_all(folder).with_context(|| format!("cannot create {}", folder.display()))?;
    let lock = File::create(folder.join("download.lock"))?;
    lock.lock()?;
    let missing: Vec<_> = models
        .iter()
        .filter(|model| !model.is_ready(folder))
        .collect();
    if missing.is_empty() {
        return Ok(());
    }
    let total: u64 = missing.iter().map(|model| model.size).sum();
    eprintln!(
        "Downloading voice models ({} MB, first time only) to {}",
        total / MEGABYTE,
        folder.display()
    );
    let agent = agent();
    for model in missing {
        model.download(&agent, folder).with_context(|| {
            format!(
                "cannot download the {}; check your internet connection and run again, or save {} as {}",
                model.name,
                model.url,
                folder.join(model.file).display()
            )
        })?;
    }
    Ok(())
}

fn agent() -> Agent {
    let tls = TlsConfig::builder()
        .provider(TlsProvider::NativeTls)
        .root_certs(RootCerts::PlatformVerifier)
        .build();
    Agent::config_builder()
        .tls_config(tls)
        .https_only(true)
        .timeout_connect(Some(TIMEOUT))
        .timeout_recv_response(Some(TIMEOUT))
        .build()
        .into()
}

impl Model {
    fn is_ready(&self, folder: &Path) -> bool {
        fs::metadata(folder.join(self.file))
            .is_ok_and(|found| found.is_file() && found.len() == self.size)
    }

    fn download(&self, agent: &Agent, folder: &Path) -> Result<()> {
        let body = agent.get(self.url).call()?.into_body().into_reader();
        let mut progress = Progress::new(self);
        let stored = self.store(body, folder, |received| progress.show(received));
        progress.finish();
        stored
    }

    fn store(&self, body: impl Read, folder: &Path, progress: impl FnMut(u64)) -> Result<()> {
        let partial = folder.join(format!("{}.part", self.file));
        let stored = self
            .write_verified(body, &partial, progress)
            .and_then(|()| Ok(fs::rename(&partial, folder.join(self.file))?));
        if stored.is_err() {
            let _ = fs::remove_file(&partial);
        }
        stored
    }

    fn write_verified(
        &self,
        body: impl Read,
        path: &Path,
        mut progress: impl FnMut(u64),
    ) -> Result<()> {
        let mut body = body.take(self.size + 1);
        let mut file = File::create(path)?;
        let mut hasher = Sha256::new();
        let mut block = vec![0; BLOCK];
        let mut received = 0;
        loop {
            let length = body.read(&mut block)?;
            if length == 0 {
                break;
            }
            file.write_all(&block[..length])?;
            hasher.update(&block[..length]);
            received += length as u64;
            progress(received);
        }
        ensure!(
            received == self.size,
            "the download has the wrong size, expected {} bytes",
            self.size
        );
        ensure!(
            format!("{:x}", hasher.finalize()) == self.sha256,
            "the downloaded file is damaged"
        );
        file.sync_all()?;
        Ok(())
    }
}

struct Progress<'a> {
    model: &'a Model,
    live: bool,
    percent: Option<u64>,
}

impl<'a> Progress<'a> {
    fn new(model: &'a Model) -> Self {
        let live = stderr().is_terminal();
        if !live {
            eprintln!("{} ({} MB)", model.name, model.size / MEGABYTE);
        }
        Self {
            model,
            live,
            percent: None,
        }
    }

    fn show(&mut self, received: u64) {
        let percent = received.min(self.model.size) * 100 / self.model.size;
        if self.live && self.percent != Some(percent) {
            self.percent = Some(percent);
            eprint!(
                "\r{:<14}{percent:>3}%  {} of {} MB",
                self.model.name,
                received / MEGABYTE,
                self.model.size / MEGABYTE
            );
        }
    }

    fn finish(&self) {
        if self.percent.is_some() {
            eprintln!();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{env, process};

    const SAMPLE: Model = Model {
        name: "sample",
        file: "sample.onnx",
        url: "",
        size: 3,
        sha256: "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad",
    };

    fn folder(name: &str) -> PathBuf {
        let folder = env::temp_dir().join(format!("read-noi-na-{}-{name}", process::id()));
        fs::create_dir_all(&folder).unwrap();
        folder
    }

    #[test]
    fn keeps_a_complete_download() {
        let folder = folder("complete");
        assert!(!SAMPLE.is_ready(&folder));
        let mut seen = 0;
        SAMPLE
            .store(&b"abc"[..], &folder, |received| seen = received)
            .unwrap();
        assert_eq!(seen, 3);
        assert!(SAMPLE.is_ready(&folder));
        assert_eq!(fs::read_dir(&folder).unwrap().count(), 1);
        fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn leaves_nothing_behind_after_a_bad_download() {
        let folder = folder("bad");
        for body in [&b"ab"[..], b"abd", b"abcd", b""] {
            assert!(SAMPLE.store(body, &folder, |_| ()).is_err());
            assert!(!SAMPLE.is_ready(&folder));
            assert_eq!(fs::read_dir(&folder).unwrap().count(), 0);
        }
        fs::remove_dir_all(folder).unwrap();
    }
}
