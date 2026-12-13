use crate::g2p::{self, Language, Lexicon, Piece};
use crate::pipeline::Audio;
use anyhow::Result;
use ort::environment::Environment;
use ort::ep::CPU;
use ort::session::Session;
use ort::session::builder::{AutoDevicePolicy, GraphOptimizationLevel};
use ort::value::Tensor;
use std::collections::HashMap;
use std::iter;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

pub const SAMPLE_RATE: u32 = 24_000;
const MAX_SOUNDS: usize = 260;
const SPACE: u8 = 16;
const FRAME: usize = 240;
const MARGIN_FRAMES: usize = 4;
const FADE: usize = 192;
const FULL_STOP: u8 = 4;
const STYLE_SIZE: usize = 256;
const SWITCH_PAUSE: f32 = 0.04;
const THAI_LOUDNESS: f32 = 0.084;
const LOUDEST_PEAK: f32 = 0.95;
const CACHED_SAMPLES: usize = 32 * 1024 * 1024 / size_of::<f32>();
static THAI_MODEL: &[u8] = include_bytes!("../assets/model.onnx");
static ENGLISH_MODEL: &[u8] = include_bytes!("../assets/english.onnx");
static ENGLISH_STYLES: &[u8] = include_bytes!("../assets/english-voice.bin");

#[derive(Default)]
pub struct Speech {
    pub samples: Vec<f32>,
    pub unknown: Vec<String>,
}

pub trait Voice {
    fn speak(&mut self, text: &str) -> Result<Speech>;
}

fn open_session(environment: &Environment, model: &[u8], threads: usize) -> Result<Session> {
    Ok(Session::builder(environment)?
        .with_auto_device(AutoDevicePolicy::PreferCPU)
        .map_err(ort::Error::<()>::from)?
        .with_execution_providers([CPU::default().with_arena_allocator(false).build()])
        .map_err(ort::Error::<()>::from)?
        .with_optimization_level(GraphOptimizationLevel::All)
        .map_err(ort::Error::<()>::from)?
        .with_intra_threads(threads)
        .map_err(ort::Error::<()>::from)?
        .with_inter_threads(1)
        .map_err(ort::Error::<()>::from)?
        .with_intra_op_spinning(false)
        .map_err(ort::Error::<()>::from)?
        .commit_from_memory(model)?)
}

fn padded(sounds: &[u8]) -> Vec<i64> {
    iter::once(0)
        .chain(sounds.iter().map(|id| i64::from(*id)))
        .chain(iter::once(0))
        .collect()
}

#[derive(Default)]
struct Cache {
    entries: HashMap<Vec<u8>, (u64, Audio)>,
    samples: usize,
    clock: u64,
}

impl Cache {
    fn get(&mut self, sounds: &[u8]) -> Option<Audio> {
        self.clock += 1;
        let (used, audio) = self.entries.get_mut(sounds)?;
        *used = self.clock;
        Some(audio.clone())
    }

    fn insert(&mut self, sounds: &[u8], audio: Audio, limit: usize) {
        self.clock += 1;
        self.samples += audio.len();
        if let Some((_, old)) = self.entries.insert(sounds.to_vec(), (self.clock, audio)) {
            self.samples -= old.len();
        }
        while self.samples > limit {
            let Some(oldest) = self
                .entries
                .iter()
                .min_by_key(|(_, (used, _))| *used)
                .map(|(sounds, _)| sounds.clone())
            else {
                break;
            };
            if let Some((_, old)) = self.entries.remove(&oldest) {
                self.samples -= old.len();
            }
        }
    }
}

fn locked<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

struct Renderer<S> {
    session: Mutex<Option<S>>,
    cache: Mutex<Cache>,
    limit: usize,
}

impl<S> Renderer<S> {
    fn new(limit: usize) -> Self {
        Self {
            session: Mutex::new(None),
            cache: Mutex::new(Cache::default()),
            limit,
        }
    }

    fn render(
        &self,
        sounds: &[u8],
        open: impl FnOnce() -> Result<S>,
        infer: impl FnOnce(&mut S) -> Result<Vec<f32>>,
    ) -> Result<Audio> {
        if let Some(audio) = locked(&self.cache).get(sounds) {
            return Ok(audio);
        }
        let mut session = locked(&self.session);
        if let Some(audio) = locked(&self.cache).get(sounds) {
            return Ok(audio);
        }
        let session = match session.as_mut() {
            Some(session) => session,
            None => session.insert(open()?),
        };
        let audio = Arc::new(infer(session)?);
        locked(&self.cache).insert(sounds, audio.clone(), self.limit);
        Ok(audio)
    }
}

pub struct EnglishVoice {
    environment: Environment,
    renderer: Renderer<Session>,
    threads: usize,
    speed: f32,
}

impl EnglishVoice {
    pub fn new(environment: &Environment, threads: usize, speed: f32) -> Self {
        Self {
            environment: environment.clone(),
            renderer: Renderer::new(CACHED_SAMPLES),
            threads,
            speed,
        }
    }

    fn speak(&self, sounds: &[u8]) -> Result<Audio> {
        self.renderer.render(
            sounds,
            || open_session(&self.environment, ENGLISH_MODEL, self.threads),
            |session| {
                let ids = padded(sounds);
                let shape = [1usize, ids.len()];
                let outputs = session.run(ort::inputs! {
                    "input_ids" => Tensor::from_array((shape, ids))?,
                    "style" => Tensor::from_array(([1usize, STYLE_SIZE], style(sounds.len())))?,
                    "speed" => Tensor::from_array(([1usize], vec![self.speed]))?,
                })?;
                let (_, samples) = outputs[0].try_extract_tensor::<f32>()?;
                Ok(level(trim(samples.to_vec())))
            },
        )
    }
}

fn style(sounds: usize) -> Vec<f32> {
    let row = STYLE_SIZE * size_of::<f32>();
    let last = ENGLISH_STYLES.len() / row - 1;
    let start = sounds.min(last) * row;
    let (values, _) = ENGLISH_STYLES[start..start + row].as_chunks();
    values
        .iter()
        .map(|bytes| f32::from_le_bytes(*bytes))
        .collect()
}

fn level(mut samples: Vec<f32>) -> Vec<f32> {
    let power = samples.iter().map(|s| s * s).sum::<f32>() / samples.len().max(1) as f32;
    let peak = samples.iter().fold(0.0, |peak: f32, s| peak.max(s.abs()));
    if peak > 0.0 {
        let gain = (THAI_LOUDNESS / power.sqrt()).min(LOUDEST_PEAK / peak);
        samples.iter_mut().for_each(|sample| *sample *= gain);
    }
    samples
}

pub struct ThaiVoice {
    session: Session,
    english: Arc<EnglishVoice>,
    lexicon: Arc<Lexicon>,
    speed: f32,
}

impl ThaiVoice {
    pub fn new(
        environment: &Environment,
        english: Arc<EnglishVoice>,
        lexicon: Arc<Lexicon>,
        speed: f32,
    ) -> Result<Self> {
        Ok(Self {
            session: open_session(environment, THAI_MODEL, 1)?,
            english,
            lexicon,
            speed,
        })
    }

    fn infer(&mut self, sounds: &[u8]) -> Result<Vec<f32>> {
        let ids = padded(sounds);
        let shape = [1usize, ids.len()];
        let outputs = self.session.run(ort::inputs! {
            "input_ids" => Tensor::from_array((shape, ids))?,
            "speed" => Tensor::from_array(([1usize], vec![self.speed]))?,
        })?;
        let (_, samples) = outputs[0].try_extract_tensor::<f32>()?;
        Ok(samples.to_vec())
    }

    fn speak_piece(&mut self, piece: &Piece) -> Result<Vec<f32>> {
        let mut sounds = g2p::join(&piece.words);
        let mut samples = Vec::new();
        match piece.language {
            Language::Thai => {
                for part in parts(&sounds) {
                    samples.extend(trim(self.infer(part)?));
                }
            }
            Language::English => {
                sounds.push(FULL_STOP);
                for part in parts(&sounds) {
                    samples.extend_from_slice(&self.english.speak(part)?);
                }
            }
        }
        Ok(samples)
    }
}

impl Voice for ThaiVoice {
    fn speak(&mut self, text: &str) -> Result<Speech> {
        let mut speech = Speech::default();
        let mut spoken = Vec::new();
        for piece in self.lexicon.pieces(text) {
            spoken.push((piece.language, self.speak_piece(&piece)?));
            let unknown = piece.words.into_iter().filter(|word| !word.known);
            speech.unknown.extend(unknown.map(|word| word.text));
        }
        speech.samples = connect(spoken, self.speed);
        Ok(speech)
    }
}

fn connect(pieces: Vec<(Language, Vec<f32>)>, speed: f32) -> Vec<f32> {
    let pause = (SWITCH_PAUSE * SAMPLE_RATE as f32 / speed) as usize;
    let mut samples = Vec::new();
    let mut previous = None;
    for (language, audio) in pieces {
        if audio.is_empty() {
            continue;
        }
        if previous.is_some_and(|previous| previous != language) {
            samples.resize(samples.len() + pause, 0.0);
        }
        samples.extend(audio);
        previous = Some(language);
    }
    samples
}

fn parts(sounds: &[u8]) -> Vec<&[u8]> {
    let mut parts = Vec::new();
    let mut rest = sounds;
    while rest.len() > MAX_SOUNDS {
        let at = rest[..MAX_SOUNDS]
            .iter()
            .rposition(|id| *id == SPACE)
            .filter(|at| *at > 0)
            .unwrap_or(MAX_SOUNDS);
        parts.push(&rest[..at]);
        rest = &rest[at..];
        rest = rest.strip_prefix(&[SPACE]).unwrap_or(rest);
    }
    if !rest.is_empty() {
        parts.push(rest);
    }
    parts
}

fn trim(samples: Vec<f32>) -> Vec<f32> {
    let energy: Vec<f32> = samples
        .chunks(FRAME)
        .map(|frame| (frame.iter().map(|s| s * s).sum::<f32>() / frame.len() as f32).sqrt())
        .collect();
    let floor = energy.iter().copied().fold(0.0, f32::max) * 0.08;
    let Some(first) = energy.iter().position(|e| *e > floor) else {
        return Vec::new();
    };
    let last = energy.iter().rposition(|e| *e > floor).unwrap_or(first);
    let start = first.saturating_sub(MARGIN_FRAMES) * FRAME;
    let end = ((last + 1 + MARGIN_FRAMES) * FRAME).min(samples.len());
    let mut kept = samples[start..end].to_vec();
    let fade = FADE.min(kept.len() / 2);
    let length = kept.len();
    for at in 0..fade {
        let gain = at as f32 / fade as f32;
        kept[at] *= gain;
        kept[length - 1 - at] *= gain;
    }
    kept
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::thread;

    #[test]
    fn splits_long_input_at_spaces() {
        let sounds: Vec<u8> = (0..1400)
            .map(|i| if i % 7 == 6 { SPACE } else { 50 })
            .collect();
        let pieces = parts(&sounds);
        assert!(
            pieces
                .iter()
                .all(|p| p.len() <= MAX_SOUNDS && p[0] != SPACE)
        );
        let spoken: usize = pieces
            .iter()
            .flat_map(|p| p.iter())
            .filter(|id| **id == 50)
            .count();
        assert_eq!(spoken, 1200);
        assert!(parts(&[]).is_empty());
        assert_eq!(parts(&[50; MAX_SOUNDS * 2 + 1]).len(), 3);
    }

    #[test]
    fn trims_silence_and_fades_edges() {
        let mut samples = vec![0.0; 4800];
        samples.extend((0..4800).map(|i| (i as f32 * 0.1).sin()));
        samples.extend(vec![0.0; 4800]);
        let kept = trim(samples);
        assert!(kept.len() < 4800 + 2 * FRAME * (MARGIN_FRAMES + 1));
        assert_eq!(kept[0], 0.0);
        assert_eq!(*kept.last().unwrap(), 0.0);
        assert!(trim(vec![0.0; 1000]).is_empty());
    }

    #[test]
    fn pauses_only_when_the_language_changes() {
        use Language::{English, Thai};
        let word = || vec![1.0; 100];
        let pause = (SWITCH_PAUSE * SAMPLE_RATE as f32) as usize;
        let length = |pieces| connect(pieces, 1.0).len();
        assert_eq!(length(vec![(English, word())]), 100);
        assert_eq!(length(vec![(English, word()), (English, word())]), 200);
        let mixed = || vec![(Thai, word()), (English, word()), (Thai, word())];
        let samples = connect(mixed(), 1.0);
        assert_eq!(samples.len(), 300 + 2 * pause);
        assert_eq!((samples[0], samples[samples.len() - 1]), (1.0, 1.0));
        assert_eq!(samples[100], 0.0);
        assert_eq!(connect(mixed(), 2.0).len(), 300 + pause);
        assert_eq!(length(vec![(Thai, vec![]), (English, word())]), 100);
    }

    #[test]
    fn forgets_the_least_recent_audio_without_breaking_users() {
        let mut cache = Cache::default();
        cache.insert(&[1], Arc::new(vec![0.1; 40]), 100);
        cache.insert(&[2], Arc::new(vec![0.2; 40]), 100);
        let held = cache.get(&[2]).unwrap();
        cache.get(&[1]).unwrap();
        cache.insert(&[3], Arc::new(vec![0.3; 40]), 100);
        assert!(cache.get(&[2]).is_none());
        assert!(cache.get(&[1]).is_some() && cache.get(&[3]).is_some());
        assert_eq!(cache.samples, 80);
        assert_eq!(held.len(), 40);
        cache.insert(&[4], Arc::new(vec![0.4; 400]), 100);
        assert_eq!((cache.samples, cache.entries.len()), (0, 0));
    }

    #[test]
    fn renders_a_shared_phrase_once() {
        let renderer = Renderer::<()>::new(1000);
        let (opened, rendered) = (AtomicUsize::new(0), AtomicUsize::new(0));
        thread::scope(|scope| {
            for worker in 0..8u8 {
                let (renderer, opened, rendered) = (&renderer, &opened, &rendered);
                scope.spawn(move || {
                    for phrase in 0..5u8 {
                        let sounds = [(phrase + worker) % 5];
                        let audio = renderer.render(
                            &sounds,
                            || {
                                opened.fetch_add(1, Ordering::SeqCst);
                                Ok(())
                            },
                            |()| {
                                rendered.fetch_add(1, Ordering::SeqCst);
                                Ok(vec![f32::from(sounds[0]); 10])
                            },
                        );
                        assert_eq!(audio.unwrap()[0], f32::from(sounds[0]));
                    }
                });
            }
        });
        assert_eq!(opened.load(Ordering::SeqCst), 1);
        assert_eq!(rendered.load(Ordering::SeqCst), 5);
    }
}
