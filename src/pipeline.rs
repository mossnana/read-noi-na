use crate::chunk::Chunk;
use crate::synth::{SAMPLE_RATE, Speech, Voice};
use crate::wav::{Span, WavFile};
use anyhow::{Result, anyhow};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

const KEEP_PLAYED: usize = 4;
const UNWRITTEN_LIMIT: usize = 64;
const FAILED_SECONDS: f32 = 0.4;
const DEFAULT_SECONDS_PER_CHAR: f32 = 0.065;

pub type Audio = Arc<Vec<f32>>;

enum Slot {
    Waiting,
    Running,
    Ready(Audio),
    Saved(Span),
}

#[derive(Clone, Debug)]
pub struct Failure {
    pub chunk: usize,
    pub reason: String,
}

struct State {
    slots: Vec<Slot>,
    seconds: Vec<Option<f32>>,
    cursor: usize,
    filling: bool,
    written: usize,
    wav: Option<WavFile>,
    stopped: bool,
    fatal: Option<String>,
    completed: usize,
    busy: Vec<bool>,
    failures: Vec<Failure>,
    unknown: Vec<String>,
    spoken_seconds: f32,
    started: Instant,
    active: Duration,
    active_since: Option<Instant>,
}

struct Shared {
    chunks: Arc<Vec<Chunk>>,
    start: usize,
    window: usize,
    saving: bool,
    state: Mutex<State>,
    changed: Condvar,
}

pub struct Pipeline {
    shared: Arc<Shared>,
    workers: Vec<JoinHandle<()>>,
}

pub struct Options {
    pub jobs: usize,
    pub window: usize,
    pub start: usize,
    pub wav: Option<WavFile>,
}

#[derive(Clone, Debug, Default)]
pub struct Progress {
    pub ready: Vec<bool>,
    pub seconds: Vec<f32>,
    pub exact_total: bool,
    pub buffered: usize,
    pub written: usize,
    pub busy: Vec<bool>,
    pub loaded: bool,
    pub failures: Vec<Failure>,
    pub speed: Option<f32>,
    pub fatal: Option<String>,
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn window_end(&self, state: &State) -> usize {
        (state.cursor + self.window).min(self.chunks.len())
    }

    fn next_job(&self, state: &mut State) -> Option<usize> {
        let waiting = |at: &usize| matches!(state.slots[*at], Slot::Waiting);
        if self.saving {
            let end = (state.written + UNWRITTEN_LIMIT).min(self.chunks.len());
            return (state.written..end).find(waiting);
        }
        let end = self.window_end(state);
        let Some(job) = (state.cursor..end).find(waiting) else {
            state.filling = false;
            return None;
        };
        if job - state.cursor <= self.window / 2 {
            state.filling = true;
        }
        state.filling.then_some(job)
    }

    fn evict(&self, state: &mut State) {
        if self.saving {
            return;
        }
        let keep = state.cursor.saturating_sub(KEEP_PLAYED)..self.window_end(state);
        for (at, slot) in state.slots.iter_mut().enumerate() {
            if !keep.contains(&at) && matches!(slot, Slot::Ready(_)) {
                *slot = Slot::Waiting;
            }
        }
    }

    fn store(&self, state: &mut State, at: usize, audio: Vec<f32>) {
        state.seconds[at] = Some(audio.len() as f32 / SAMPLE_RATE as f32);
        state.slots[at] = Slot::Ready(Arc::new(audio));
        while let Some(Slot::Ready(audio)) = state.slots.get(state.written) {
            let audio = audio.clone();
            let Some(wav) = state.wav.as_mut() else {
                break;
            };
            let mut outcome = wav.append(&audio);
            if state.written + 1 == self.chunks.len() && outcome.is_ok() {
                outcome = wav.complete().and(outcome);
            }
            match outcome {
                Ok(span) => {
                    state.slots[state.written] = Slot::Saved(span);
                    state.written += 1;
                }
                Err(error) => {
                    state.fatal = Some(format!("saving failed: {error:#}"));
                    state.stopped = true;
                    break;
                }
            }
        }
        self.evict(state);
    }

    fn set_busy(state: &mut State, worker: usize, busy: bool) {
        state.busy[worker] = busy;
        let any = state.busy.contains(&true);
        match (any, state.active_since) {
            (true, None) => state.active_since = Some(Instant::now()),
            (false, Some(since)) => {
                state.active += since.elapsed();
                state.active_since = None;
            }
            _ => {}
        }
    }

    fn work(&self, worker: usize, voice: &mut dyn Voice) {
        loop {
            let mut state = self.lock();
            let job = loop {
                if state.stopped {
                    return;
                }
                if let Some(job) = self.next_job(&mut state) {
                    break job;
                }
                state = self
                    .changed
                    .wait(state)
                    .unwrap_or_else(PoisonError::into_inner);
            };
            state.slots[job] = Slot::Running;
            Self::set_busy(&mut state, worker, true);
            drop(state);

            let chunk = &self.chunks[job];
            let outcome = catch_unwind(AssertUnwindSafe(|| voice.speak(&chunk.text)))
                .unwrap_or_else(|_| Err(anyhow!("the synthesiser crashed")));
            let (speech, failure) = match outcome {
                Ok(speech) => (speech, None),
                Err(error) => {
                    let silence = vec![0.0; (FAILED_SECONDS * SAMPLE_RATE as f32) as usize];
                    let speech = Speech {
                        samples: silence,
                        unknown: Vec::new(),
                    };
                    (speech, Some(format!("{error:#}")))
                }
            };
            let mut audio = speech.samples;
            let spoken = audio.len() as f32 / SAMPLE_RATE as f32;
            let pause = (chunk.pause * SAMPLE_RATE as f32) as usize;
            audio.resize(audio.len() + pause, 0.0);

            let mut state = self.lock();
            if let Some(reason) = failure {
                state.failures.retain(|f| f.chunk != job);
                state.failures.push(Failure { chunk: job, reason });
            } else {
                state.spoken_seconds += spoken;
            }
            if state.seconds[job].is_none() {
                state.unknown.extend(speech.unknown);
            }
            state.completed += 1;
            Self::set_busy(&mut state, worker, false);
            self.store(&mut state, job, audio);
            drop(state);
            self.changed.notify_all();
        }
    }
}

impl Pipeline {
    pub fn start<V, F>(chunks: Arc<Vec<Chunk>>, options: Options, make_voice: F) -> Self
    where
        V: Voice,
        F: Fn() -> Result<V> + Send + Sync + 'static,
    {
        let jobs = options.jobs.max(1);
        let shared = Arc::new(Shared {
            start: options.start,
            window: options.window.max(2),
            saving: options.wav.is_some(),
            state: Mutex::new(State {
                slots: chunks.iter().map(|_| Slot::Waiting).collect(),
                seconds: vec![None; chunks.len()],
                cursor: options.start,
                filling: true,
                written: options.start,
                wav: options.wav,
                stopped: false,
                fatal: None,
                completed: 0,
                busy: vec![false; jobs],
                failures: Vec::new(),
                unknown: Vec::new(),
                spoken_seconds: 0.0,
                started: Instant::now(),
                active: Duration::ZERO,
                active_since: None,
            }),
            changed: Condvar::new(),
            chunks,
        });
        let make_voice = Arc::new(make_voice);
        let workers = (0..jobs)
            .map(|worker| {
                let shared = shared.clone();
                let make_voice = make_voice.clone();
                thread::spawn(move || {
                    if worker > 0 && !shared.wait_for_first_chunk() {
                        return;
                    }
                    match make_voice() {
                        Ok(mut voice) => shared.work(worker, &mut voice),
                        Err(error) => {
                            let mut state = shared.lock();
                            state.fatal = Some(format!("cannot load the voice: {error:#}"));
                            state.stopped = true;
                            drop(state);
                            shared.changed.notify_all();
                        }
                    }
                })
            })
            .collect();
        Self { shared, workers }
    }

    pub fn chunks(&self) -> &[Chunk] {
        &self.shared.chunks
    }

    pub fn start_chunk(&self) -> usize {
        self.shared.start
    }

    pub fn saving(&self) -> bool {
        self.shared.saving
    }

    pub fn move_to(&self, chunk: usize) {
        let mut state = self.shared.lock();
        if state.cursor == chunk {
            return;
        }
        state.cursor = chunk;
        self.shared.evict(&mut state);
        drop(state);
        self.shared.changed.notify_all();
    }

    pub fn fetch(&self, chunk: usize, patience: Duration) -> Option<Audio> {
        let deadline = Instant::now() + patience;
        let mut state = self.shared.lock();
        loop {
            if let Slot::Ready(audio) = &state.slots[chunk] {
                return Some(audio.clone());
            }
            if let Slot::Saved(span) = state.slots[chunk] {
                return state.wav.as_mut()?.read(span).ok().map(Arc::new);
            }
            let left = deadline.checked_duration_since(Instant::now())?;
            if state.stopped {
                return None;
            }
            state = self
                .shared
                .changed
                .wait_timeout(state, left)
                .unwrap_or_else(PoisonError::into_inner)
                .0;
        }
    }

    pub fn progress(&self) -> Progress {
        let state = self.shared.lock();
        let known = || {
            state
                .seconds
                .iter()
                .zip(self.chunks())
                .filter_map(|(seconds, chunk)| seconds.map(|s| (s, chunk.text.chars().count())))
        };
        let (heard, chars) = known().fold((0.0, 0), |(s, c), (seconds, count)| {
            (s + seconds, c + count)
        });
        let rate = if chars > 0 {
            heard / chars as f32
        } else {
            DEFAULT_SECONDS_PER_CHAR
        };
        let ready: Vec<bool> = state
            .slots
            .iter()
            .map(|slot| matches!(slot, Slot::Ready(_) | Slot::Saved(_)))
            .collect();
        let active = state.active + state.active_since.map_or(Duration::ZERO, |s| s.elapsed());
        Progress {
            buffered: ready[state.cursor.min(ready.len())..]
                .iter()
                .take_while(|r| **r)
                .count(),
            ready,
            seconds: state
                .seconds
                .iter()
                .zip(self.chunks())
                .map(|(s, chunk)| s.unwrap_or(chunk.text.chars().count() as f32 * rate))
                .collect(),
            exact_total: state.seconds[self.shared.start..]
                .iter()
                .all(Option::is_some),
            written: state.written - self.shared.start,
            busy: state.busy.clone(),
            loaded: state.completed > 0 || state.busy.contains(&true),
            failures: state.failures.clone(),
            speed: (state.spoken_seconds > 0.0 && active > Duration::ZERO)
                .then(|| state.spoken_seconds / active.as_secs_f32()),
            fatal: state.fatal.clone(),
        }
    }

    pub fn saved_everything(&self) -> bool {
        self.saving() && self.shared.lock().written == self.chunks().len()
    }

    pub fn halted(&self) -> bool {
        self.shared.lock().stopped
    }

    pub fn age(&self) -> Duration {
        self.shared.lock().started.elapsed()
    }

    pub fn stop(&self) {
        self.shared.lock().stopped = true;
        self.shared.changed.notify_all();
    }

    pub fn finish(mut self) -> (Option<WavFile>, Vec<String>) {
        self.stop();
        for worker in self.workers.drain(..) {
            let _ = worker.join();
        }
        let mut state = self.shared.lock();
        (state.wav.take(), std::mem::take(&mut state.unknown))
    }
}

impl Shared {
    fn wait_for_first_chunk(&self) -> bool {
        let state = self
            .changed
            .wait_while(self.lock(), |s| s.completed == 0 && !s.stopped)
            .unwrap_or_else(PoisonError::into_inner);
        !state.stopped
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    const PATIENCE: Duration = Duration::from_secs(10);

    struct FakeVoice {
        spoken: Arc<AtomicUsize>,
    }

    impl Voice for FakeVoice {
        fn speak(&mut self, text: &str) -> Result<Speech> {
            let number: usize = text.parse()?;
            self.spoken.fetch_max(number, Ordering::SeqCst);
            thread::sleep(Duration::from_micros((number as u64 * 7919) % 3000));
            match number % 50 {
                13 => Err(anyhow!("refused")),
                29 => panic!("crashed"),
                _ => Ok(Speech {
                    samples: vec![number as f32 / 1000.0; 100],
                    unknown: Vec::new(),
                }),
            }
        }
    }

    fn pipeline(count: usize, options: Options) -> (Pipeline, Arc<AtomicUsize>) {
        let chunks = (0..count)
            .map(|n| Chunk {
                text: n.to_string(),
                pause: 0.0,
            })
            .collect();
        let spoken = Arc::new(AtomicUsize::new(0));
        let seen = spoken.clone();
        let pipeline = Pipeline::start(Arc::new(chunks), options, move || {
            Ok(FakeVoice {
                spoken: seen.clone(),
            })
        });
        (pipeline, spoken)
    }

    fn options(jobs: usize, window: usize) -> Options {
        Options {
            jobs,
            window,
            start: 0,
            wav: None,
        }
    }

    fn expected(number: usize) -> f32 {
        if matches!(number % 50, 13 | 29) {
            0.0
        } else {
            number as f32 / 1000.0
        }
    }

    #[test]
    fn plays_in_order_and_respects_the_window() {
        for jobs in [1, 4, 7] {
            let (pipeline, spoken) = pipeline(300, options(jobs, 10));
            for number in 0..300 {
                pipeline.move_to(number);
                let audio = pipeline.fetch(number, PATIENCE).expect("deadlock");
                assert_eq!(audio[0], expected(number));
                assert!(spoken.load(Ordering::SeqCst) < number + 10);
            }
            assert_eq!(pipeline.progress().failures.len(), 12);
            assert!(pipeline.progress().exact_total);
            pipeline.finish();
        }
    }

    #[test]
    fn survives_jumping_around() {
        let (pipeline, _) = pipeline(500, options(4, 8));
        for step in 0..200 {
            let number = (step * 7919) % 500;
            pipeline.move_to(number);
            let audio = pipeline.fetch(number, PATIENCE).expect("deadlock");
            assert_eq!(audio[0], expected(number));
            let kept = pipeline.progress().ready.iter().filter(|r| **r).count();
            assert!(kept <= 8 + KEEP_PLAYED);
        }
        pipeline.finish();
    }

    #[test]
    fn rests_until_the_buffer_is_half_empty() {
        let (pipeline, spoken) = pipeline(100, options(2, 10));
        pipeline.fetch(9, PATIENCE).unwrap();
        pipeline.move_to(3);
        thread::sleep(Duration::from_millis(60));
        assert_eq!(spoken.load(Ordering::SeqCst), 9);
        pipeline.move_to(5);
        pipeline.fetch(14, PATIENCE).unwrap();
        pipeline.finish();
    }

    #[test]
    fn saves_everything_in_order_while_listening_elsewhere() {
        let target =
            std::env::temp_dir().join(format!("noi-na-pipeline-{}.wav", std::process::id()));
        let mut choices = options(5, 4);
        choices.start = 20;
        choices.wav = Some(WavFile::create(&target, true).unwrap());
        let (pipeline, _) = pipeline(220, choices);
        pipeline.move_to(150);
        let audio = pipeline.fetch(150, PATIENCE).unwrap();
        assert!((audio[0] - expected(150)).abs() < 0.001);
        pipeline.move_to(30);
        let deadline = Instant::now() + PATIENCE;
        while !pipeline.saved_everything() {
            assert!(Instant::now() < deadline, "deadlock");
            thread::sleep(Duration::from_millis(1));
        }
        crate::wav::publish(pipeline.finish().0.unwrap()).unwrap();
        let mut reader = hound::WavReader::open(&target).unwrap();
        let samples: Vec<i16> = reader.samples().map(Result::unwrap).collect();
        let mut at = 0;
        for number in 20..220 {
            let failed = matches!(number % 50, 13 | 29);
            let heard = f32::from(samples[at]) / 32767.0;
            assert!((heard - expected(number)).abs() < 0.001, "chunk {number}");
            at += if failed {
                (FAILED_SECONDS * SAMPLE_RATE as f32) as usize
            } else {
                100
            };
        }
        assert_eq!(at, samples.len());
        std::fs::remove_file(target).unwrap();
    }

    #[test]
    fn reports_a_voice_that_cannot_load() {
        let chunks = vec![Chunk {
            text: "1".into(),
            pause: 0.0,
        }];
        let pipeline = Pipeline::start(Arc::new(chunks), options(3, 4), || {
            Err::<FakeVoice, _>(anyhow!("no model"))
        });
        assert!(pipeline.fetch(0, PATIENCE).is_none());
        assert!(pipeline.progress().fatal.unwrap().contains("no model"));
        pipeline.finish();
    }
}
