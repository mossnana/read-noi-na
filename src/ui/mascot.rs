use crate::status::Mood;

pub const WIDTH: u16 = 22;
pub const HEIGHT: u16 = 6;

struct Pose {
    eyes: &'static str,
    mouth: &'static str,
    feet: &'static str,
    aside: [&'static str; 3],
}

fn pick<T: Copy, const N: usize>(frames: [T; N], tick: usize, hold: usize) -> T {
    frames[tick / hold % N]
}

fn pose(mood: Mood, tick: usize, level: f32) -> Pose {
    match mood {
        Mood::Waking => Pose {
            eyes: pick(["-  -", "-  -", "o  -", "o  o"], tick, 3),
            mouth: pick(["__", "()", "()", "__"], tick, 3),
            feet: "d  b",
            aside: pick([["", "", ""], ["", "  ~yawn", ""]], tick, 6),
        },
        Mood::Cranking => Pose {
            eyes: pick([">  <", "o  o"], tick, 6),
            mouth: "--",
            feet: pick(["d  b", "d b "], tick, 4),
            aside: pick(
                [
                    ["    |", " --[*]", ""],
                    ["     /", " --[+]", ""],
                    ["", " --[*]--", ""],
                    ["", " --[+]", "     \\"],
                    ["", " --[*]", "    |"],
                    ["", " --[+]", "   /"],
                ],
                tick,
                1,
            ),
        },
        Mood::Reading => Pose {
            eyes: if tick % 34 < 2 { "-  -" } else { "o  o" },
            mouth: match level {
                l if l < 0.015 => "--",
                l if l < 0.06 => "<>",
                _ => "()",
            },
            feet: "d  b",
            aside: match level {
                l if l < 0.015 => ["", "", ""],
                l if l < 0.06 => ["", "  )", ""],
                _ => ["  \\", "  ) )", "  /"],
            },
        },
        Mood::Sleeping => Pose {
            eyes: "-  -",
            mouth: "__",
            feet: "d  b",
            aside: pick(
                [["", "", " z"], ["", "  z", " z"], ["    Z", "  z", " z"]],
                tick,
                6,
            ),
        },
        Mood::Worried => Pose {
            eyes: pick(["o  o", " oo "], tick, 5),
            mouth: "~~",
            feet: pick(["d  b", "d  p"], tick, 2),
            aside: pick([["  ;", "", ""], ["", "  ;", ""]], tick, 4),
        },
        Mood::Surprised(_) => Pose {
            eyes: "O  O",
            mouth: "()",
            feet: "d  b",
            aside: pick([["  !", "  !", "  ."], ["", "", ""]], tick, 4),
        },
        Mood::Goodbye => Pose {
            eyes: "^  ^",
            mouth: "\\/",
            feet: "d  b",
            aside: pick([["  \\", " --", ""], ["   /", " --", ""]], tick, 3),
        },
    }
}

pub fn frame(mood: Mood, tick: usize, level: f32) -> [String; HEIGHT as usize] {
    let Pose {
        eyes,
        mouth,
        feet,
        aside: [top, middle, bottom],
    } = pose(mood, tick, level);
    [
        "     \\|/".to_string(),
        format!("  .(_)(_).  {top}"),
        format!(" (_ {eyes} _) {middle}"),
        format!(" (_  {mouth}  _) {bottom}"),
        "  '(_)(_)'".to_string(),
        format!("    {feet}"),
    ]
}

pub fn caption(mood: Mood) -> String {
    match mood {
        Mood::Waking => "Waking up the voice".to_string(),
        Mood::Cranking => "Making speech".to_string(),
        Mood::Reading => "Reading to you".to_string(),
        Mood::Sleeping => "Paused".to_string(),
        Mood::Worried => "Waiting for more speech".to_string(),
        Mood::Surprised(chunk) => format!("Could not read chunk {}", chunk + 1),
        Mood::Goodbye => "All done, bye!".to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MOODS: [Mood; 7] = [
        Mood::Waking,
        Mood::Cranking,
        Mood::Reading,
        Mood::Sleeping,
        Mood::Worried,
        Mood::Surprised(4),
        Mood::Goodbye,
    ];

    #[test]
    fn every_frame_fits_and_every_mood_moves() {
        for mood in MOODS {
            let frames: Vec<_> = (0..80)
                .map(|tick| frame(mood, tick, (tick % 10) as f32 / 100.0))
                .collect();
            assert!(
                frames
                    .iter()
                    .flatten()
                    .all(|l| l.is_ascii() && l.len() <= WIDTH as usize)
            );
            assert!(
                frames.iter().any(|f| *f != frames[0]),
                "{mood:?} never moves"
            );
            assert!(!caption(mood).is_empty());
        }
    }
}
