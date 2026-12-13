use crate::pipeline::{Failure, Pipeline, Progress};
use crate::player::Player;
use std::time::Duration;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mood {
    Waking,
    Cranking,
    Reading,
    Sleeping,
    Worried,
    Surprised(usize),
    Goodbye,
}

#[derive(Clone, Debug)]
pub struct Saving {
    pub name: String,
    pub done: usize,
    pub total: usize,
}

#[derive(Clone, Debug)]
pub struct Status {
    pub mood: Mood,
    pub source: String,
    pub chunk: usize,
    pub chunks: usize,
    pub speed: f32,
    pub window: usize,
    pub elapsed: f32,
    pub total: f32,
    pub ready_until: f32,
    pub exact_total: bool,
    pub buffered: usize,
    pub synthesis: Option<f32>,
    pub busy: Vec<bool>,
    pub level: f32,
    pub saving: Option<Saving>,
    pub listening: bool,
    pub previous: String,
    pub current: String,
    pub next: String,
    pub underruns: usize,
    pub failures: usize,
    pub fatal: Option<String>,
    pub done: bool,
}

pub struct View {
    pub source: String,
    pub speed: f32,
    pub window: usize,
    pub save_name: Option<String>,
}

fn mood(progress: &Progress, player: Option<&Player>, chunk: usize, done: bool) -> Mood {
    if done {
        return Mood::Goodbye;
    }
    let Some(player) = player else {
        return match progress.failures.last() {
            Some(Failure { chunk, .. }) if chunk + 3 > progress.written => Mood::Surprised(*chunk),
            _ if progress.loaded => Mood::Cranking,
            _ => Mood::Waking,
        };
    };
    if player.paused() {
        Mood::Sleeping
    } else if progress.failures.iter().any(|f| f.chunk == chunk) {
        Mood::Surprised(chunk)
    } else if !player.started() {
        if progress.loaded {
            Mood::Cranking
        } else {
            Mood::Waking
        }
    } else if player.starved() {
        Mood::Worried
    } else if player.ended() {
        Mood::Cranking
    } else {
        Mood::Reading
    }
}

pub fn capture(pipeline: &Pipeline, player: Option<&Player>, view: &View) -> Status {
    let progress = pipeline.progress();
    let chunks = pipeline.chunks();
    let first = pipeline.start_chunk();
    let spoken_to = |end: usize| progress.seconds[first..end.max(first)].iter().sum::<f32>();
    let listened = player.is_none_or(Player::ended);
    let saved = !pipeline.saving() || pipeline.saved_everything();
    let done = listened && saved;
    let chunk = match player {
        Some(player) => player.chunk(),
        None => (first + progress.written).min(chunks.len() - 1),
    };
    let total = spoken_to(chunks.len());
    let elapsed = match player {
        Some(player) if player.ended() => total,
        Some(player) => spoken_to(chunk) + player.position(),
        None => spoken_to(first + progress.written),
    };
    let ready_end = if pipeline.saving() {
        first + progress.written
    } else {
        chunk + progress.ready[chunk..].iter().take_while(|r| **r).count()
    };
    let text = |at: Option<usize>| {
        at.and_then(|at| chunks.get(at))
            .map(|c| c.text.clone())
            .unwrap_or_default()
    };
    Status {
        mood: mood(&progress, player, chunk, done),
        source: view.source.clone(),
        chunk,
        chunks: chunks.len(),
        speed: view.speed,
        window: view.window,
        elapsed,
        total,
        ready_until: spoken_to(ready_end).max(elapsed),
        exact_total: progress.exact_total,
        buffered: progress.buffered,
        synthesis: progress.speed,
        busy: progress.busy,
        level: player.map_or(0.0, Player::level),
        saving: view.save_name.as_ref().map(|name| Saving {
            name: name.clone(),
            done: progress.written,
            total: chunks.len() - first,
        }),
        listening: player.is_some(),
        previous: text(chunk.checked_sub(1)),
        current: text(Some(chunk)),
        next: text(Some(chunk + 1)),
        underruns: player.map_or(0, Player::underruns),
        failures: progress.failures.len(),
        fatal: progress.fatal,
        done,
    }
}

pub fn clock(seconds: f32) -> String {
    let whole = Duration::from_secs_f32(seconds.max(0.0)).as_secs();
    let (hours, minutes, seconds) = (whole / 3600, whole / 60 % 60, whole % 60);
    if hours > 0 {
        format!("{hours}:{minutes:02}:{seconds:02}")
    } else {
        format!("{minutes:02}:{seconds:02}")
    }
}

#[cfg(test)]
mod tests {
    use super::clock;

    #[test]
    fn formats_time() {
        assert_eq!(clock(-1.0), "00:00");
        assert_eq!(clock(724.9), "12:04");
        assert_eq!(clock(5310.0), "1:28:30");
    }
}
