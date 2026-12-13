use crate::synth::SAMPLE_RATE;
use anyhow::{Context, Result, bail};
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

const HEADER: u64 = 44;

#[derive(Clone, Copy, Debug)]
pub struct Span {
    offset: u64,
    samples: usize,
}

pub struct WavFile {
    file: File,
    target: PathBuf,
    partial: PathBuf,
    bytes: u64,
    finished: bool,
}

fn header(bytes: u64) -> [u8; HEADER as usize] {
    let data = u32::try_from(bytes).unwrap_or(u32::MAX - HEADER as u32);
    let mut header = [0; HEADER as usize];
    header[0..4].copy_from_slice(b"RIFF");
    header[4..8].copy_from_slice(&(data + HEADER as u32 - 8).to_le_bytes());
    header[8..16].copy_from_slice(b"WAVEfmt ");
    header[16..20].copy_from_slice(&16u32.to_le_bytes());
    header[20..22].copy_from_slice(&1u16.to_le_bytes());
    header[22..24].copy_from_slice(&1u16.to_le_bytes());
    header[24..28].copy_from_slice(&SAMPLE_RATE.to_le_bytes());
    header[28..32].copy_from_slice(&(SAMPLE_RATE * 2).to_le_bytes());
    header[32..34].copy_from_slice(&2u16.to_le_bytes());
    header[34..36].copy_from_slice(&16u16.to_le_bytes());
    header[36..40].copy_from_slice(b"data");
    header[40..44].copy_from_slice(&data.to_le_bytes());
    header
}

impl WavFile {
    pub fn create(target: &Path, overwrite: bool) -> Result<Self> {
        if target.exists() && !overwrite {
            bail!(
                "{} already exists, add --force to replace it",
                target.display()
            );
        }
        let mut name = target
            .file_name()
            .context("--save needs a file name")?
            .to_owned();
        name.push(".part");
        let partial = target.with_file_name(name);
        let mut file = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(true)
            .open(&partial)
            .with_context(|| format!("cannot write {}", partial.display()))?;
        file.write_all(&header(0))?;
        Ok(Self {
            file,
            target: target.to_path_buf(),
            partial,
            bytes: 0,
            finished: false,
        })
    }

    pub fn append(&mut self, samples: &[f32]) -> Result<Span> {
        let bytes: Vec<u8> = samples
            .iter()
            .flat_map(|s| ((s.clamp(-1.0, 1.0) * 32767.0) as i16).to_le_bytes())
            .collect();
        if HEADER + self.bytes + bytes.len() as u64 > u64::from(u32::MAX) {
            bail!("the WAV format is limited to 4 GB, continue with --from in a new file");
        }
        let offset = HEADER + self.bytes;
        self.file.seek(SeekFrom::Start(offset))?;
        self.file.write_all(&bytes)?;
        self.bytes += bytes.len() as u64;
        Ok(Span {
            offset,
            samples: samples.len(),
        })
    }

    pub fn read(&mut self, span: Span) -> Result<Vec<f32>> {
        let mut bytes = vec![0; span.samples * 2];
        self.file.seek(SeekFrom::Start(span.offset))?;
        self.file.read_exact(&mut bytes)?;
        Ok(bytes
            .as_chunks::<2>()
            .0
            .iter()
            .map(|pair| f32::from(i16::from_le_bytes(*pair)) / 32767.0)
            .collect())
    }

    pub fn complete(&mut self) -> Result<()> {
        self.file.seek(SeekFrom::Start(0))?;
        self.file.write_all(&header(self.bytes))?;
        self.file.sync_all()?;
        self.finished = true;
        Ok(())
    }
}

pub fn publish(wav: WavFile) -> Result<bool> {
    let WavFile {
        file,
        target,
        partial,
        finished,
        ..
    } = wav;
    drop(file);
    if !finished {
        fs::remove_file(&partial)?;
        return Ok(false);
    }
    fs::rename(&partial, &target)
        .with_context(|| format!("cannot move {} to {}", partial.display(), target.display()))?;
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn writes_a_file_other_tools_can_read() {
        let target = std::env::temp_dir().join(format!("read-noi-na-{}.wav", std::process::id()));
        let mut wav = WavFile::create(&target, true).unwrap();
        wav.append(&[0.0, 0.5]).unwrap();
        let span = wav.append(&[-0.5, 2.0, -2.0]).unwrap();
        let back = wav.read(span).unwrap();
        assert!((back[0] + 0.5).abs() < 0.001 && back[1] == 1.0 && back[2] == -1.0);
        wav.append(&[0.25]).unwrap();
        wav.complete().unwrap();
        assert!(publish(wav).unwrap());
        let reader = hound::WavReader::open(&target).unwrap();
        assert_eq!(reader.spec().sample_rate, SAMPLE_RATE);
        assert_eq!(reader.len(), 6);
        assert!(WavFile::create(&target, false).is_err());
        let abandoned = WavFile::create(&target, true).unwrap();
        assert!(!publish(abandoned).unwrap());
        assert!(target.exists());
        fs::remove_file(target).unwrap();
    }
}
