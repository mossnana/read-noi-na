mod chunk;
mod english;
mod g2p;
mod input;
mod models;
mod normalize;
mod pipeline;
mod player;
mod status;
mod syllable;
mod synth;
mod tables;
mod ui;
mod wav;

use anyhow::{Context, Result, bail};
use clap::Parser;
use g2p::Lexicon;
use pipeline::{Options, Pipeline};
use player::Player;
use status::Status;
use std::collections::BTreeMap;
use std::io::{IsTerminal, stderr};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};
use std::{fs, panic, thread};
use synth::{EnglishVoice, ThaiVoice};
use ui::plain::Plain;
use ui::{Action, Look, Screen};
use wav::WavFile;

const FAREWELL: Duration = Duration::from_millis(1500);
const PLAIN_POLL: Duration = Duration::from_millis(20);

#[derive(Parser)]
#[command(
    version,
    about = "Reads long Thai articles aloud, offline after the first run"
)]
struct Cli {
    #[arg(help = "Text or Markdown file, or - for piped text")]
    file: Option<PathBuf>,
    #[arg(long, value_name = "FILE", help = "Also save the speech as a WAV file")]
    save: Option<PathBuf>,
    #[arg(long, requires = "save", help = "Only save, do not play")]
    no_play: bool,
    #[arg(long, requires = "save", help = "Replace an existing WAV file")]
    force: bool,
    #[arg(long, default_value_t = 1.0, value_parser = parse_speed, help = "Reading speed, 0.5 to 2.0")]
    speed: f32,
    #[arg(
        long,
        default_value_t = 1,
        value_name = "CHUNK",
        help = "Start from this chunk"
    )]
    from: usize,
    #[arg(long, help = "Parallel synthesis workers")]
    jobs: Option<usize>,
    #[arg(long, default_value_t = 16, help = "Chunks prepared ahead of playback")]
    window: usize,
    #[arg(
        long,
        value_name = "FILE",
        help = "Custom readings, one word=reading per line"
    )]
    dict: Option<PathBuf>,
    #[arg(long, help = "List words that were not in the dictionary")]
    show_unknown: bool,
    #[arg(long, help = "Print simple progress lines instead of the full screen")]
    plain: bool,
    #[arg(long, help = "Hide the custard apple")]
    no_mascot: bool,
    #[arg(long, help = "Print timing details at the end")]
    stats: bool,
}

fn parse_speed(text: &str) -> Result<f32, String> {
    match text.parse::<f32>() {
        Ok(speed) if (0.5..=2.0).contains(&speed) => Ok(speed),
        _ => Err("use a number from 0.5 to 2.0".to_string()),
    }
}

fn default_jobs(saving: bool) -> usize {
    let cores = thread::available_parallelism().map_or(2, usize::from);
    (cores / 2).clamp(1, if saving { 4 } else { 2 })
}

fn english_threads() -> usize {
    let cores = thread::available_parallelism().map_or(2, usize::from);
    (cores / 4).clamp(1, 4)
}

fn file_name(path: &Path) -> String {
    path.file_name().map_or_else(
        || path.display().to_string(),
        |n| n.to_string_lossy().into_owned(),
    )
}

fn run(cli: &Cli) -> Result<bool> {
    let text = input::read(cli.file.as_deref())?;
    let readings = match &cli.dict {
        Some(path) => g2p::parse_readings(
            &fs::read_to_string(path).with_context(|| format!("cannot read {}", path.display()))?,
        )?,
        None => Vec::new(),
    };
    let lexicon = Arc::new(Lexicon::new(&readings)?);
    let chunks = chunk::split(&text, |t| lexicon.segment(t));
    if cli.from == 0 || cli.from > chunks.len() {
        bail!("--from must be between 1 and {}", chunks.len());
    }
    let models = models::prepare()?;
    let wav = cli
        .save
        .as_ref()
        .map(|path| WavFile::create(path, cli.force))
        .transpose()?;
    let environment = ort::init()
        .with_name("read-noi-na")
        .with_telemetry(false)
        .build()?;
    let options = Options {
        jobs: cli
            .jobs
            .unwrap_or_else(|| default_jobs(cli.save.is_some()))
            .clamp(1, 32),
        window: cli.window.clamp(2, 256),
        start: cli.from - 1,
        wav,
    };
    let view = status::View {
        source: cli.file.as_deref().map_or("stdin".to_string(), file_name),
        speed: cli.speed,
        window: options.window,
        save_name: cli.save.as_deref().map(file_name),
    };
    let speed = cli.speed;
    let reader = lexicon.clone();
    let english = Arc::new(EnglishVoice::new(
        &environment,
        models.english,
        english_threads(),
        speed,
    ));
    let pipeline = Arc::new(Pipeline::start(Arc::new(chunks), options, move || {
        ThaiVoice::new(
            &environment,
            &models.thai,
            english.clone(),
            lexicon.clone(),
            speed,
        )
    }));
    let interrupted = Arc::new(AtomicBool::new(false));
    let flag = interrupted.clone();
    ctrlc::set_handler(move || flag.store(true, Ordering::Relaxed))?;

    let mut player = if cli.no_play {
        None
    } else {
        match Player::open(pipeline.clone()) {
            Ok(player) => Some(player),
            Err(error) => {
                discard(pipeline);
                return Err(error);
            }
        }
    };
    let mut display = match Display::open(cli, reader) {
        Ok(display) => display,
        Err(error) => {
            drop(player.take());
            discard(pipeline);
            return Err(error);
        }
    };
    let mut farewell = None;
    let mut first_sound = None;
    let mut finished_at = None;
    let mut stopped_at = None;
    let last = loop {
        let status = status::capture(&pipeline, player.as_ref(), &view);
        if first_sound.is_none() && player.as_ref().is_some_and(Player::started) {
            first_sound = Some(pipeline.age());
        }
        if status.fatal.is_some() || interrupted.load(Ordering::Relaxed) {
            break status;
        }
        if status.done {
            let since = *farewell.get_or_insert_with(Instant::now);
            if !display.lingers() || since.elapsed() > FAREWELL {
                break status;
            }
        } else {
            farewell = None;
            finished_at = None;
        }
        if status.done && finished_at.is_none() {
            finished_at = Some(pipeline.age());
        }
        let action = match display.update(&status) {
            Ok(action) => action,
            Err(error) => {
                eprintln!("read-noi-na: {error:#}");
                break status;
            }
        };
        match (action, &player) {
            (Some(Action::Quit), Some(_)) if pipeline.saving() && !pipeline.saved_everything() => {
                stopped_at = Some(status.chunk);
                player = None;
            }
            (Some(Action::Quit), _) => break status,
            (Some(Action::Pause), Some(player)) => player.toggle_pause(),
            (Some(Action::Back), Some(player)) => player.back(pipeline.start_chunk()),
            (Some(Action::Forward), Some(player)) if status.chunk + 1 < status.chunks => {
                player.jump(status.chunk + 1);
            }
            _ => {}
        }
    };
    drop(display);
    let age = finished_at.unwrap_or_else(|| pipeline.age());
    drop(player.take());

    let progress = pipeline.progress();
    let (wav, unknown) = Arc::into_inner(pipeline)
        .context("the pipeline is still in use")?
        .finish();
    if let (Some(wav), Some(path)) = (wav, &cli.save) {
        if wav::publish(wav)? {
            eprintln!("Saved {} ({})", path.display(), status::clock(last.total));
        } else {
            eprintln!("Cancelled, {} was not saved", path.display());
        }
    }
    if let Some(reason) = last.fatal {
        bail!(reason);
    }
    if !last.done && last.listening {
        stopped_at = Some(last.chunk);
    }
    if let Some(chunk) = stopped_at {
        eprintln!("Stopped. Continue with --from {}", chunk + 1);
    }
    for failure in &progress.failures {
        eprintln!(
            "Chunk {} could not be read: {}",
            failure.chunk + 1,
            failure.reason
        );
    }
    if cli.show_unknown {
        let mut counts: BTreeMap<&str, usize> = BTreeMap::new();
        for word in &unknown {
            *counts.entry(word).or_default() += 1;
        }
        for (word, count) in counts {
            println!("{word}\t{count}");
        }
    }
    if cli.stats {
        eprintln!(
            "chunks {}  first sound {:?}  synthesis {:.0}x  time {:.1?}  audio {}  underruns {}",
            last.chunks,
            first_sound,
            progress.speed.unwrap_or_default(),
            age,
            status::clock(last.total),
            last.underruns,
        );
    }
    Ok(progress.failures.is_empty())
}

enum Display {
    Full(Box<Screen>),
    Plain(Plain),
}

impl Display {
    fn open(cli: &Cli, lexicon: Arc<Lexicon>) -> Result<Self> {
        if cli.plain || !stderr().is_terminal() {
            return Ok(Self::Plain(Plain::default()));
        }
        let look = Look::new(!cli.no_mascot);
        Ok(Self::Full(Box::new(Screen::open(lexicon, look)?)))
    }

    fn lingers(&self) -> bool {
        matches!(self, Self::Full(_))
    }

    fn update(&mut self, status: &Status) -> Result<Option<Action>> {
        match self {
            Self::Full(screen) => {
                screen.show(status)?;
                screen.wait_for_key()
            }
            Self::Plain(plain) => {
                plain.show(status);
                thread::sleep(PLAIN_POLL);
                Ok(None)
            }
        }
    }
}

fn quiet_worker_panics() {
    let usual = panic::take_hook();
    panic::set_hook(Box::new(move |details| {
        if thread::current().name() == Some("main") {
            usual(details);
        }
    }));
}

fn discard(pipeline: Arc<Pipeline>) {
    if let Some(wav) = Arc::into_inner(pipeline).and_then(|p| p.finish().0) {
        let _ = wav::publish(wav);
    }
}

fn main() -> ExitCode {
    quiet_worker_panics();
    match run(&Cli::parse()) {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::from(2),
        Err(error) => {
            eprintln!("read-noi-na: {error:#}");
            ExitCode::FAILURE
        }
    }
}
