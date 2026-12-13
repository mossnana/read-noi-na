mod mascot;
pub mod plain;
mod timeline;
mod wrap;

use crate::g2p::Lexicon;
use crate::status::{Mood, Status, clock};
use anyhow::Result;
use crossterm::event::{self, Event, KeyCode, KeyEventKind, KeyModifiers};
use crossterm::execute;
use crossterm::terminal::{
    EnterAlternateScreen, LeaveAlternateScreen, disable_raw_mode, enable_raw_mode,
};
use ratatui::backend::CrosstermBackend;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span, Text};
use ratatui::widgets::{Block, BorderType, Paragraph};
use ratatui::{Frame, Terminal};
use std::env;
use std::io::{Stderr, stderr};
use std::sync::Arc;
use std::time::{Duration, Instant};
use timeline::Cell;

const FRAME_TIME: Duration = Duration::from_millis(100);

pub enum Action {
    Pause,
    Back,
    Forward,
    Quit,
}

#[derive(Clone, Copy)]
pub struct Look {
    pub color: bool,
    pub mascot: bool,
}

impl Look {
    pub fn new(mascot: bool) -> Self {
        let color = env::var_os("NO_COLOR").is_none_or(|value| value.is_empty());
        Self { color, mascot }
    }

    fn paint(self, color: Color) -> Style {
        if self.color {
            Style::new().fg(color)
        } else {
            Style::new()
        }
    }

    fn dim(self) -> Style {
        self.paint(Color::DarkGray).add_modifier(if self.color {
            Modifier::empty()
        } else {
            Modifier::DIM
        })
    }
}

pub struct Screen {
    terminal: Terminal<CrosstermBackend<Stderr>>,
    lexicon: Arc<Lexicon>,
    look: Look,
    tick: usize,
    words: (String, Vec<String>),
}

impl Screen {
    pub fn open(lexicon: Arc<Lexicon>, look: Look) -> Result<Self> {
        enable_raw_mode()?;
        if let Err(error) = execute!(stderr(), EnterAlternateScreen) {
            disable_raw_mode()?;
            return Err(error.into());
        }
        Ok(Self {
            terminal: Terminal::new(CrosstermBackend::new(stderr()))?,
            lexicon,
            look,
            tick: 0,
            words: Default::default(),
        })
    }

    pub fn show(&mut self, status: &Status) -> Result<()> {
        if self.words.0 != status.current {
            self.words = (
                status.current.clone(),
                self.lexicon.segment(&status.current),
            );
        }
        let (look, tick, words) = (self.look, self.tick, &self.words.1);
        self.terminal
            .draw(|frame| draw(frame, status, words, look, tick))?;
        self.tick += 1;
        Ok(())
    }

    pub fn wait_for_key(&self) -> Result<Option<Action>> {
        let deadline = Instant::now() + FRAME_TIME;
        while let Some(left) = deadline.checked_duration_since(Instant::now()) {
            if !event::poll(left)? {
                break;
            }
            let Event::Key(key) = event::read()? else {
                continue;
            };
            if key.kind == KeyEventKind::Release {
                continue;
            }
            let control = key.modifiers.contains(KeyModifiers::CONTROL);
            let action = match key.code {
                KeyCode::Char('c') if control => Action::Quit,
                KeyCode::Char(' ') => Action::Pause,
                KeyCode::Left => Action::Back,
                KeyCode::Right => Action::Forward,
                KeyCode::Char('q' | 'Q' | 'ๆ') | KeyCode::Esc => Action::Quit,
                _ => continue,
            };
            return Ok(Some(action));
        }
        Ok(None)
    }
}

impl Drop for Screen {
    fn drop(&mut self) {
        let _ = execute!(stderr(), LeaveAlternateScreen);
        let _ = disable_raw_mode();
        let _ = self.terminal.show_cursor();
    }
}

fn draw(frame: &mut Frame, status: &Status, words: &[String], look: Look, tick: usize) {
    let block = Block::bordered()
        .border_type(BorderType::Rounded)
        .border_style(look.paint(Color::Green))
        .title(Line::styled(
            " Read Noi Na ",
            look.paint(Color::LightGreen).add_modifier(Modifier::BOLD),
        ))
        .title(Line::from(format!(" {} ", wrap::shorten(&status.source, 40))).right_aligned());
    let outer = block.inner(frame.area());
    frame.render_widget(block, frame.area());
    let area = Rect {
        x: outer.x + 1,
        width: outer.width.saturating_sub(2),
        ..outer
    };

    let saving = u16::from(status.saving.is_some());
    let fixed = 2 + saving;
    let with_mascot = look.mascot && area.width >= 52 && area.height >= mascot::HEIGHT + fixed + 6;
    let facts = facts(status, look);
    let top = if with_mascot {
        mascot::HEIGHT.max(facts.len() as u16)
    } else if area.height >= facts.len() as u16 + fixed + 4 {
        facts.len() as u16
    } else {
        0
    };
    let gap = u16::from(top > 0);
    let [head, _, story, bar, saved, keys] = Layout::vertical([
        Constraint::Length(top),
        Constraint::Length(gap),
        Constraint::Min(1),
        Constraint::Length(1),
        Constraint::Length(saving),
        Constraint::Length(1),
    ])
    .areas(area);

    if with_mascot {
        let [left, right] =
            Layout::horizontal([Constraint::Length(mascot::WIDTH + 2), Constraint::Min(0)])
                .areas(head);
        draw_mascot(frame, left, status, look, tick);
        frame.render_widget(Text::from(facts), right);
    } else if top > 0 {
        frame.render_widget(Text::from(facts), head);
    }
    draw_story(frame, story, status, words, look);
    draw_timeline(frame, bar, status, look);
    draw_saving(frame, saved, status, look);
    let help = match (status.listening, &status.saving) {
        (true, _) => "space pause   ←/→ skip   q quit",
        (false, _) => "q cancel",
    };
    frame.render_widget(Paragraph::new(help).style(look.dim()), keys);
}

fn draw_mascot(frame: &mut Frame, area: Rect, status: &Status, look: Look, tick: usize) {
    let color = match status.mood {
        Mood::Sleeping => Color::Blue,
        Mood::Worried => Color::Yellow,
        Mood::Surprised(_) => Color::Red,
        _ => Color::LightGreen,
    };
    let lines: Vec<Line> = mascot::frame(status.mood, tick, status.level)
        .into_iter()
        .map(|line| Line::styled(line, look.paint(color)))
        .collect();
    frame.render_widget(Text::from(lines), area);
}

fn facts(status: &Status, look: Look) -> Vec<Line<'static>> {
    let label = |text: &str| Span::styled(format!("{text:<10}"), look.dim());
    let speed = status
        .synthesis
        .map_or("measuring".to_string(), |s| format!("{s:.0}x real time"));
    let mut workers = vec![label("Workers")];
    for busy in &status.busy {
        workers.push(if *busy {
            Span::styled("■ ", look.paint(Color::LightGreen))
        } else {
            Span::styled("□ ", look.dim())
        });
    }
    let working = status.busy.iter().filter(|b| **b).count();
    workers.push(Span::raw(format!(
        "{working} of {} busy",
        status.busy.len()
    )));
    let mut lines = vec![
        Line::styled(
            mascot::caption(status.mood),
            Style::new().add_modifier(Modifier::BOLD),
        ),
        Line::from(vec![
            label("Chunk"),
            Span::raw(format!("{} of {}", status.chunk + 1, status.chunks)),
        ]),
        Line::from(vec![label("Speech"), Span::raw(speed)]),
        Line::from(workers),
    ];
    if status.listening {
        lines.push(Line::from(vec![
            label("Ready"),
            Span::raw(format!(
                "{} of {} chunks ahead, speed {:.1}x",
                status.buffered.min(status.window),
                status.window,
                status.speed
            )),
        ]));
    }
    if status.failures > 0 {
        lines.push(Line::styled(
            format!("{} chunks could not be read", status.failures),
            look.paint(Color::Red),
        ));
    }
    lines
}

fn draw_story(frame: &mut Frame, area: Rect, status: &Status, words: &[String], look: Look) {
    let width = area.width as usize;
    let strong = look.paint(Color::White).add_modifier(Modifier::BOLD);
    let current = wrap::wrap(words, width);
    let room = (area.height as usize).saturating_sub(current.len());
    let mut lines: Vec<Line> = Vec::new();
    if room >= 2 && !status.previous.is_empty() {
        lines.push(Line::styled(
            wrap::shorten(&status.previous, width),
            look.dim(),
        ));
    }
    lines.extend(current.into_iter().map(|line| Line::styled(line, strong)));
    if room >= 1 {
        lines.push(Line::styled(wrap::shorten(&status.next, width), look.dim()));
    }
    frame.render_widget(Text::from(lines), area);
}

fn draw_timeline(frame: &mut Frame, area: Rect, status: &Status, look: Look) {
    let about = if status.exact_total { "" } else { "~" };
    let left = format!("{} ", clock(status.elapsed));
    let right = format!(" {about}{}", clock(status.total));
    let width = (area.width as usize).saturating_sub(left.len() + right.len());
    let mut spans = vec![Span::raw(left)];
    for cell in timeline::cells(width, status.elapsed, status.ready_until, status.total) {
        let style = match cell {
            Cell::Played => look.paint(Color::LightGreen),
            Cell::Ready => look.paint(Color::Green),
            Cell::Waiting => look.dim(),
        };
        spans.push(Span::styled(cell.glyph(), style));
    }
    spans.push(Span::raw(right));
    frame.render_widget(Line::from(spans), area);
}

fn draw_saving(frame: &mut Frame, area: Rect, status: &Status, look: Look) {
    let Some(saving) = &status.saving else {
        return;
    };
    let percent = saving.done * 100 / saving.total.max(1);
    let text = if saving.done == saving.total {
        format!("Saved {}", saving.name)
    } else {
        format!("Saving {}  {percent}%", saving.name)
    };
    frame.render_widget(
        Line::styled(
            wrap::shorten(&text, area.width as usize),
            look.paint(Color::Cyan),
        ),
        area,
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::status::Saving;
    use ratatui::backend::TestBackend;

    fn status(mood: Mood) -> Status {
        Status {
            mood,
            source: "บทความ.txt".into(),
            chunk: 41,
            chunks: 310,
            speed: 1.0,
            window: 16,
            elapsed: 724.0,
            total: 5310.0,
            ready_until: 1500.0,
            exact_total: false,
            buffered: 16,
            synthesis: Some(41.0),
            busy: vec![true, true, false, false],
            level: 0.08,
            saving: Some(Saving {
                name: "out.wav".into(),
                done: 180,
                total: 310,
            }),
            listening: true,
            previous: "ก่อนที่จะมีตัวหนังสือ".into(),
            current: "ผู้เฒ่าผู้แก่จะนั่งล้อมวงรอบกองไฟ แล้วเล่าเรื่องราวของบรรพบุรุษให้ลูกหลานฟัง".into(),
            next: "เรื่องเล่าเหล่านั้นไม่ได้มีไว้เพื่อความบันเทิง".into(),
            underruns: 0,
            failures: 0,
            fatal: None,
            done: false,
        }
    }

    fn render(status: &Status, width: u16, height: u16) -> String {
        let lexicon = Lexicon::new(&[]).unwrap();
        let words = lexicon.segment(&status.current);
        let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
        let look = Look {
            color: true,
            mascot: true,
        };
        terminal
            .draw(|frame| draw(frame, status, &words, look, 8))
            .unwrap();
        terminal.backend().to_string()
    }

    #[test]
    fn shows_everything_on_a_normal_terminal() {
        let moods = [
            Mood::Waking,
            Mood::Cranking,
            Mood::Reading,
            Mood::Sleeping,
            Mood::Worried,
            Mood::Surprised(6),
            Mood::Goodbye,
        ];
        for mood in moods {
            let screen = render(&status(mood), 80, 20);
            println!("{screen}");
            for expected in ["(_)(_)", "42 of 310", "12:04", "~1:28:30", "58%", "ผู้เฒ่า"]
            {
                assert!(screen.contains(expected), "{expected} missing for {mood:?}");
            }
            assert!(screen.contains(&mascot::caption(mood)));
        }
    }

    #[test]
    fn gives_up_extras_before_the_current_text() {
        for (width, height) in [(60, 12), (40, 10), (40, 7), (30, 6)] {
            let screen = render(&status(Mood::Reading), width, height);
            println!("{screen}");
            assert!(!screen.contains("(_)(_)"));
            assert!(
                screen.contains("ผู้เฒ่า") && screen.contains("12:04"),
                "{width}x{height}"
            );
        }
        for (width, height) in [(1, 1), (5, 3), (200, 60)] {
            render(&status(Mood::Reading), width, height);
        }
    }
}
