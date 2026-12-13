use crate::pipeline::{Audio, Pipeline};
use crate::synth::SAMPLE_RATE;
use anyhow::{Context, Result};
use crossbeam_channel::{Receiver, SendTimeoutError, Sender, bounded};
use rodio::{ChannelCount, DeviceSinkBuilder, MixerDeviceSink, SampleRate, Source};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering::Relaxed};
use std::thread::{self, JoinHandle};
use std::time::Duration;

const BLOCK: usize = 240;
const QUEUED: usize = 2;
const POLL: Duration = Duration::from_millis(40);
const RESTART_AFTER: usize = 2 * SAMPLE_RATE as usize;

enum Item {
    Chunk(u32, usize, Audio),
    End(u32),
}

#[derive(Default)]
pub struct Deck {
    paused: AtomicBool,
    closed: AtomicBool,
    starved: AtomicBool,
    ended: AtomicBool,
    epoch: AtomicU32,
    target: AtomicUsize,
    chunk: AtomicUsize,
    position: AtomicUsize,
    level: AtomicU32,
    underruns: AtomicUsize,
    started: AtomicBool,
}

struct Feed {
    deck: Arc<Deck>,
    items: Receiver<Item>,
    current: Option<(Audio, usize)>,
    epoch: u32,
    gain: f32,
    tick: usize,
    energy: f32,
    flowing: bool,
}

pub struct Player {
    deck: Arc<Deck>,
    feeder: Option<JoinHandle<()>>,
    _device: Option<MixerDeviceSink>,
}

impl Feed {
    fn new(deck: Arc<Deck>, items: Receiver<Item>) -> Self {
        Self {
            deck,
            items,
            current: None,
            epoch: 0,
            gain: 1.0,
            tick: 0,
            energy: 0.0,
            flowing: false,
        }
    }

    fn advance(&mut self) {
        while let Ok(item) = self.items.try_recv() {
            match item {
                Item::Chunk(epoch, chunk, audio) if epoch == self.epoch => {
                    self.deck.chunk.store(chunk, Relaxed);
                    self.deck.position.store(0, Relaxed);
                    self.deck.starved.store(false, Relaxed);
                    self.deck.started.store(true, Relaxed);
                    self.flowing = true;
                    self.current = Some((audio, 0));
                    return;
                }
                Item::End(epoch) if epoch == self.epoch => {
                    self.flowing = false;
                    self.deck.ended.store(true, Relaxed);
                    self.deck.starved.store(false, Relaxed);
                    return;
                }
                _ => {}
            }
        }
        if self.flowing {
            self.deck.underruns.fetch_add(1, Relaxed);
            self.flowing = false;
        }
        if !self.deck.ended.load(Relaxed) {
            self.deck.starved.store(true, Relaxed);
        }
    }

    fn report(&mut self) {
        let level = (self.energy / BLOCK as f32).sqrt();
        self.deck.level.store(level.to_bits(), Relaxed);
        self.energy = 0.0;
        if let Some((_, at)) = &self.current {
            self.deck.position.store(*at, Relaxed);
        }
    }

    fn sample(&mut self) -> f32 {
        let stale = self.epoch != self.deck.epoch.load(Relaxed);
        let muted = stale || self.deck.paused.load(Relaxed);
        let step = if muted { -1.0 } else { 1.0 } / BLOCK as f32;
        self.gain = (self.gain + step).clamp(0.0, 1.0);
        if stale && (self.gain == 0.0 || self.current.is_none()) {
            self.epoch = self.deck.epoch.load(Relaxed);
            self.current = None;
            self.flowing = false;
        }
        if muted && self.gain == 0.0 {
            return 0.0;
        }
        if self.current.is_none() {
            self.advance();
        }
        let Some((audio, at)) = &mut self.current else {
            return 0.0;
        };
        let value = audio.get(*at).copied().unwrap_or(0.0);
        *at += 1;
        if *at >= audio.len() {
            self.current = None;
        }
        value * self.gain
    }
}

impl Iterator for Feed {
    type Item = f32;

    fn next(&mut self) -> Option<f32> {
        if self.deck.closed.load(Relaxed) {
            return None;
        }
        let value = self.sample();
        self.energy += value * value;
        self.tick += 1;
        if self.tick == BLOCK {
            self.tick = 0;
            self.report();
        }
        Some(value)
    }
}

impl Source for Feed {
    fn current_span_len(&self) -> Option<usize> {
        None
    }

    fn channels(&self) -> ChannelCount {
        ChannelCount::MIN
    }

    fn sample_rate(&self) -> SampleRate {
        SampleRate::new(SAMPLE_RATE).unwrap_or(SampleRate::MIN)
    }

    fn total_duration(&self) -> Option<Duration> {
        None
    }
}

fn feed_loop(deck: &Deck, pipeline: &Pipeline, items: &Sender<Item>) {
    let total = pipeline.chunks().len();
    let mut epoch = deck.epoch.load(Relaxed);
    let mut next = deck.target.load(Relaxed);
    let mut finished = false;
    while !deck.closed.load(Relaxed) {
        let latest = deck.epoch.load(Relaxed);
        if latest != epoch {
            epoch = latest;
            next = deck.target.load(Relaxed);
            finished = false;
        }
        pipeline.move_to(deck.playing());
        let mut item = if finished {
            thread::sleep(POLL);
            continue;
        } else if next == total {
            Item::End(epoch)
        } else if let Some(audio) = pipeline.fetch(next, POLL) {
            Item::Chunk(epoch, next, audio)
        } else {
            if pipeline.halted() {
                thread::sleep(POLL);
            }
            continue;
        };
        loop {
            match items.send_timeout(item, POLL) {
                Ok(()) => {
                    finished = next == total;
                    next += 1;
                    break;
                }
                Err(SendTimeoutError::Timeout(returned)) => {
                    if deck.closed.load(Relaxed) || deck.epoch.load(Relaxed) != epoch {
                        break;
                    }
                    pipeline.move_to(deck.playing());
                    item = returned;
                }
                Err(SendTimeoutError::Disconnected(_)) => return,
            }
        }
    }
}

impl Deck {
    fn playing(&self) -> usize {
        self.chunk.load(Relaxed)
    }
}

impl Player {
    fn prepare(pipeline: Arc<Pipeline>) -> (Self, Feed) {
        let deck = Arc::new(Deck::default());
        deck.target.store(pipeline.start_chunk(), Relaxed);
        deck.chunk.store(pipeline.start_chunk(), Relaxed);
        let (sender, receiver) = bounded(QUEUED);
        let feed = Feed::new(deck.clone(), receiver);
        let shared = deck.clone();
        let feeder = thread::spawn(move || feed_loop(&shared, &pipeline, &sender));
        let player = Self {
            deck,
            feeder: Some(feeder),
            _device: None,
        };
        (player, feed)
    }

    pub fn open(pipeline: Arc<Pipeline>) -> Result<Self> {
        let mut device = DeviceSinkBuilder::open_default_sink()
            .context("cannot open the speakers, use --save with --no-play instead")?;
        device.log_on_drop(false);
        let (mut player, feed) = Self::prepare(pipeline);
        device.mixer().add(feed);
        player._device = Some(device);
        Ok(player)
    }

    pub fn toggle_pause(&self) {
        self.deck.paused.fetch_xor(true, Relaxed);
    }

    pub fn jump(&self, chunk: usize) {
        self.deck.target.store(chunk, Relaxed);
        self.deck.chunk.store(chunk, Relaxed);
        self.deck.position.store(0, Relaxed);
        self.deck.ended.store(false, Relaxed);
        self.deck.epoch.fetch_add(1, Relaxed);
    }

    pub fn back(&self, first: usize) {
        let restart = self.deck.position.load(Relaxed) > RESTART_AFTER;
        let chunk = self.chunk();
        self.jump(if restart {
            chunk
        } else {
            chunk.saturating_sub(1).max(first)
        });
    }

    pub fn chunk(&self) -> usize {
        self.deck.playing()
    }

    pub fn position(&self) -> f32 {
        self.deck.position.load(Relaxed) as f32 / SAMPLE_RATE as f32
    }

    pub fn level(&self) -> f32 {
        f32::from_bits(self.deck.level.load(Relaxed))
    }

    pub fn paused(&self) -> bool {
        self.deck.paused.load(Relaxed)
    }

    pub fn starved(&self) -> bool {
        self.deck.starved.load(Relaxed)
    }

    pub fn started(&self) -> bool {
        self.deck.started.load(Relaxed)
    }

    pub fn ended(&self) -> bool {
        self.deck.ended.load(Relaxed)
    }

    pub fn underruns(&self) -> usize {
        self.deck.underruns.load(Relaxed)
    }
}

impl Drop for Player {
    fn drop(&mut self) {
        self.deck.closed.store(true, Relaxed);
        if let Some(feeder) = self.feeder.take() {
            let _ = feeder.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::chunk::Chunk;
    use crate::pipeline::Options;
    use crate::synth::{Speech, Voice};

    struct Tone;

    impl Voice for Tone {
        fn speak(&mut self, text: &str) -> Result<Speech> {
            Ok(Speech {
                samples: vec![text.parse::<f32>()? / 100.0; 4800],
                unknown: Vec::new(),
            })
        }
    }

    fn player(count: usize) -> (Player, Feed) {
        let chunks = (1..=count)
            .map(|n| Chunk {
                text: n.to_string(),
                pause: 0.0,
            })
            .collect();
        let options = Options {
            jobs: 2,
            window: 6,
            start: 0,
            wav: None,
        };
        let pipeline = Pipeline::start(Arc::new(chunks), options, || Ok(Tone));
        Player::prepare(Arc::new(pipeline))
    }

    fn heard(feed: &mut Feed, until: impl Fn(&Deck) -> bool) -> Vec<f32> {
        let mut levels: Vec<f32> = Vec::new();
        for _ in 0..4000 {
            for _ in 0..BLOCK {
                let value = feed.next().unwrap();
                if feed.gain == 1.0 && value != 0.0 && levels.last() != Some(&value) {
                    levels.push(value);
                }
            }
            if until(&feed.deck) {
                return levels;
            }
            thread::sleep(Duration::from_millis(1));
        }
        panic!("the player stalled");
    }

    #[test]
    fn plays_every_chunk_once_and_ends() {
        let (player, mut feed) = player(12);
        let levels = heard(&mut feed, |deck| deck.ended.load(Relaxed));
        let expected: Vec<f32> = (1..=12).map(|n| n as f32 / 100.0).collect();
        assert_eq!(levels, expected);
        assert!(player.ended());
    }

    #[test]
    fn jumps_pauses_and_resumes() {
        let (player, mut feed) = player(40);
        heard(&mut feed, |deck| deck.started.load(Relaxed));
        player.jump(29);
        let levels = heard(&mut feed, |deck| deck.ended.load(Relaxed));
        assert!(levels.contains(&0.3) && levels.contains(&0.4));
        assert!(!levels.contains(&0.2));

        player.jump(5);
        assert!(!player.ended());
        heard(&mut feed, |deck| deck.playing() == 6);
        player.toggle_pause();
        let before = (0..BLOCK * 2)
            .map(|_| feed.next().unwrap())
            .fold(1.0, |_, value| value);
        assert_eq!(before, 0.0);
        let chunk = player.chunk();
        for _ in 0..20_000 {
            assert_eq!(feed.next(), Some(0.0));
        }
        assert_eq!(player.chunk(), chunk);
        player.toggle_pause();
        heard(&mut feed, |deck| deck.playing() > chunk);
        player.back(0);
        assert!(player.chunk() <= chunk + 1);
    }
}
