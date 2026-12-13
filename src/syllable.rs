use regex::Regex;
use std::sync::LazyLock;

const CLUSTERS: [&str; 18] = [
    "กร", "กล", "กว", "ขร", "ขล", "ขว", "คร", "คล", "คว", "ตร", "ปร", "ปล", "ผล", "พร", "พล", "บร",
    "บล", "ฟร",
];
const FOREIGN_CLUSTERS: [&str; 3] = ["ฟล", "ดร", "ทร"];
const LED_BY_HO: [char; 8] = ['ง', 'ญ', 'น', 'ม', 'ย', 'ร', 'ล', 'ว'];

static SILENT: LazyLock<Regex> = LazyLock::new(|| Regex::new("[ก-ฮ][ิุ]?์").unwrap());

#[derive(Clone, Copy, PartialEq)]
enum Class {
    Mid,
    High,
    Low,
}

struct Syllable {
    onset: String,
    class: Class,
    vowel: &'static str,
    coda: &'static str,
    mark: Option<char>,
    long: bool,
}

#[derive(Clone)]
struct Best {
    cost: u32,
    from: usize,
    text: String,
    open_short: bool,
}

struct Cursor<'a> {
    chars: &'a [char],
    at: usize,
}

impl Cursor<'_> {
    fn peek(&self) -> Option<char> {
        self.chars.get(self.at).copied()
    }

    fn eat(&mut self, expected: char) -> bool {
        let found = self.peek() == Some(expected);
        if found {
            self.at += 1;
        }
        found
    }

    fn mark(&mut self) -> Option<char> {
        let mark = self.peek().filter(|c| ('่'..='๋').contains(c));
        if mark.is_some() {
            self.at += 1;
        }
        mark
    }
}

fn onset_sound(c: char) -> Option<(&'static str, Class)> {
    use Class::*;
    Some(match c {
        'ก' => ("k", Mid),
        'ข' | 'ฃ' => ("kʰ", High),
        'ค' | 'ฅ' | 'ฆ' => ("kʰ", Low),
        'ง' => ("ŋ", Low),
        'จ' => ("ʨ", Mid),
        'ฉ' => ("ʨʰ", High),
        'ช' | 'ฌ' => ("ʨʰ", Low),
        'ซ' => ("s", Low),
        'ญ' | 'ย' => ("j", Low),
        'ฎ' | 'ด' => ("d", Mid),
        'ฏ' | 'ต' => ("t", Mid),
        'ฐ' | 'ถ' => ("tʰ", High),
        'ฑ' | 'ฒ' | 'ท' | 'ธ' => ("tʰ", Low),
        'ณ' | 'น' => ("n", Low),
        'บ' => ("b", Mid),
        'ป' => ("p", Mid),
        'ผ' => ("pʰ", High),
        'ฝ' => ("f", High),
        'พ' | 'ภ' => ("pʰ", Low),
        'ฟ' => ("f", Low),
        'ม' => ("m", Low),
        'ร' => ("r", Low),
        'ล' | 'ฬ' => ("l", Low),
        'ว' => ("w", Low),
        'ศ' | 'ษ' | 'ส' => ("s", High),
        'ห' => ("h", High),
        'อ' => ("ʔ", Mid),
        'ฮ' => ("h", Low),
        _ => return None,
    })
}

fn coda_sound(c: char) -> Option<&'static str> {
    Some(match c {
        'ก' | 'ข' | 'ค' | 'ฆ' => "k",
        'ง' => "ŋ",
        'จ' | 'ช' | 'ซ' | 'ฌ' | 'ฎ' | 'ฏ' | 'ฐ' | 'ฑ' | 'ฒ' | 'ด' | 'ต' | 'ถ' | 'ท' | 'ธ' | 'ศ'
        | 'ษ' | 'ส' => "t",
        'ญ' | 'ณ' | 'น' | 'ร' | 'ล' | 'ฬ' => "n",
        'บ' | 'ป' | 'พ' | 'ฟ' | 'ภ' => "p",
        'ม' => "m",
        'ย' => "j",
        'ว' => "w",
        _ => return None,
    })
}

fn onsets(chars: &[char]) -> Vec<(usize, String, Class, u32)> {
    let mut found = Vec::new();
    let Some((first, class)) = chars.first().and_then(|c| onset_sound(*c)) else {
        return found;
    };
    found.push((1, first.to_string(), class, 0));
    if let Some((second, _)) = chars.get(1).and_then(|c| onset_sound(*c)) {
        let pair: String = chars[..2].iter().collect();
        if chars[0] == 'ห' && LED_BY_HO.contains(&chars[1]) {
            found.push((2, second.to_string(), Class::High, 0));
        } else if CLUSTERS.contains(&pair.as_str()) {
            found.push((2, format!("{first}{second}"), class, 0));
        } else if FOREIGN_CLUSTERS.contains(&pair.as_str()) {
            found.push((2, format!("{first}{second}"), class, 6));
        }
    }
    found
}

fn with_codas(cursor: &Cursor, required: bool, mut push: impl FnMut(usize, &'static str, u32)) {
    if !required {
        push(cursor.at, "", 0);
    }
    if let Some(coda) = cursor.peek().and_then(coda_sound) {
        push(cursor.at + 1, coda, 0);
    }
}

fn tone(syllable: &Syllable) -> char {
    let stop = matches!(syllable.coda, "k" | "t" | "p");
    let dead = stop || (syllable.coda.is_empty() && !syllable.long);
    match (syllable.mark, syllable.class) {
        (Some('่'), Class::Low) => '↘',
        (Some('่'), _) => '↓',
        (Some('้'), Class::Low) => '↑',
        (Some('้'), _) => '↘',
        (Some('๊'), _) => '↑',
        (Some(_), _) => '↗',
        (None, Class::Low) if dead && syllable.long => '↘',
        (None, Class::Low) if dead => '↑',
        (None, _) if dead => '↓',
        (None, Class::High) => '↗',
        (None, _) => '→',
    }
}

fn parse_at(chars: &[char], start: usize, mut emit: impl FnMut(usize, Syllable, u32)) {
    let lead = chars[start];
    let prefixed = ('เ'..='ไ').contains(&lead);
    let onset_start = start + usize::from(prefixed);
    for (width, onset, class, onset_cost) in onsets(&chars[onset_start..]) {
        let mut out = |end, vowel, coda, mark, long, cost| {
            emit(
                end,
                Syllable {
                    onset: onset.clone(),
                    class,
                    vowel,
                    coda,
                    mark,
                    long,
                },
                cost + onset_cost + 10,
            );
        };
        let mut cursor = Cursor {
            chars,
            at: onset_start + width,
        };
        let after_onset = cursor.at;

        match lead {
            'ไ' | 'ใ' => {
                let mark = cursor.mark();
                out(cursor.at, "a", "j", mark, true, 0);
                if lead == 'ไ' && cursor.eat('ย') {
                    out(cursor.at, "a", "j", mark, true, 0);
                }
            }
            'แ' | 'โ' => {
                let (long_vowel, short_vowel) = if lead == 'แ' {
                    ("ɛː", "ɛ")
                } else {
                    ("oː", "o")
                };
                if cursor.eat('็') {
                    with_codas(&cursor, true, |end, coda, cost| {
                        out(end, short_vowel, coda, None, false, cost);
                    });
                    continue;
                }
                let mark = cursor.mark();
                if cursor.peek() == Some('ะ') {
                    out(cursor.at + 1, short_vowel, "", mark, false, 0);
                    continue;
                }
                with_codas(&cursor, false, |end, coda, cost| {
                    out(end, long_vowel, coda, mark, true, cost);
                });
            }
            'เ' => {
                if cursor.eat('็') {
                    with_codas(&cursor, true, |end, coda, cost| {
                        out(end, "e", coda, None, false, cost);
                    });
                    continue;
                }
                if cursor.eat('ิ') {
                    let mark = cursor.mark();
                    with_codas(&cursor, true, |end, coda, cost| {
                        out(end, "ɤː", coda, mark, true, cost);
                    });
                    continue;
                }
                let raised = cursor.peek().filter(|c| matches!(c, 'ี' | 'ื'));
                if let Some(vowel) = raised {
                    cursor.at += 1;
                    let mark = cursor.mark();
                    let (glide, sound) = if vowel == 'ี' {
                        ('ย', "ia")
                    } else {
                        ('อ', "ɯa")
                    };
                    if cursor.eat(glide) {
                        if cursor.peek() == Some('ะ') {
                            out(cursor.at + 1, sound, "", mark, false, 0);
                        }
                        with_codas(&cursor, false, |end, coda, cost| {
                            out(end, sound, coda, mark, true, cost);
                        });
                    }
                    continue;
                }
                let mark = cursor.mark();
                if cursor.peek() == Some('า') {
                    if chars.get(cursor.at + 1) == Some(&'ะ') {
                        out(cursor.at + 2, "ɔ", "", mark, false, 0);
                    } else {
                        out(cursor.at + 1, "a", "w", mark, true, 0);
                    }
                    continue;
                }
                if cursor.peek() == Some('ะ') {
                    out(cursor.at + 1, "e", "", mark, false, 0);
                    continue;
                }
                if cursor.peek() == Some('อ') {
                    if chars.get(cursor.at + 1) == Some(&'ะ') {
                        out(cursor.at + 2, "ɤ", "", mark, false, 0);
                    } else {
                        let after = Cursor {
                            chars,
                            at: cursor.at + 1,
                        };
                        with_codas(&after, false, |end, coda, cost| {
                            out(end, "ɤː", coda, mark, true, cost);
                        });
                    }
                    continue;
                }
                if cursor.peek() == Some('ย') {
                    out(cursor.at + 1, "ɤː", "j", mark, true, 0);
                    continue;
                }
                with_codas(&cursor, false, |end, coda, cost| {
                    out(end, "eː", coda, mark, true, cost);
                });
            }
            _ => {
                if cursor.eat('็') {
                    if cursor.eat('อ') {
                        with_codas(&cursor, true, |end, coda, cost| {
                            out(end, "ɔ", coda, None, false, cost);
                        });
                    } else {
                        out(cursor.at, "ɔ", "", Some('้'), false, 0);
                    }
                    continue;
                }
                if cursor.eat('ั') {
                    let mark = cursor.mark();
                    if cursor.peek() == Some('ว') {
                        if chars.get(cursor.at + 1) == Some(&'ะ') {
                            out(cursor.at + 2, "ua", "", mark, false, 0);
                        } else {
                            out(cursor.at + 1, "ua", "", mark, true, 0);
                        }
                    } else {
                        with_codas(&cursor, true, |end, coda, cost| {
                            out(end, "a", coda, mark, false, cost);
                        });
                    }
                    continue;
                }
                let simple = match cursor.peek() {
                    Some('ิ') => Some(("i", false)),
                    Some('ี') => Some(("iː", true)),
                    Some('ึ') => Some(("ɯ", false)),
                    Some('ื') => Some(("ɯː", true)),
                    Some('ุ') => Some(("u", false)),
                    Some('ู') => Some(("uː", true)),
                    _ => None,
                };
                if let Some((vowel, long)) = simple {
                    let silent_carrier = cursor.peek() == Some('ื');
                    cursor.at += 1;
                    let mark = cursor.mark();
                    if silent_carrier && cursor.eat('อ') {
                        out(cursor.at, vowel, "", mark, long, 0);
                        continue;
                    }
                    with_codas(&cursor, false, |end, coda, cost| {
                        out(end, vowel, coda, mark, long, cost);
                    });
                    continue;
                }
                if cursor.eat('ร') && cursor.eat('ร') {
                    if let Some(coda) = cursor.peek().and_then(coda_sound) {
                        out(cursor.at + 1, "a", coda, None, false, 0);
                    }
                    out(cursor.at, "a", "n", None, false, 1);
                }
                cursor.at = after_onset;
                let mark = cursor.mark();
                match cursor.peek() {
                    Some('ะ') => out(cursor.at + 1, "a", "", mark, false, 0),
                    Some('ำ') => out(cursor.at + 1, "a", "m", mark, false, 0),
                    Some('า') => {
                        let after = Cursor {
                            chars,
                            at: cursor.at + 1,
                        };
                        with_codas(&after, false, |end, coda, cost| {
                            out(end, "aː", coda, mark, true, cost);
                        });
                    }
                    Some('อ') => {
                        let after = Cursor {
                            chars,
                            at: cursor.at + 1,
                        };
                        with_codas(&after, false, |end, coda, cost| {
                            out(end, "ɔː", coda, mark, true, cost);
                        });
                    }
                    next => {
                        if next == Some('ว') {
                            let after = Cursor {
                                chars,
                                at: cursor.at + 1,
                            };
                            with_codas(&after, true, |end, coda, cost| {
                                out(end, "ua", coda, mark, true, cost + 1);
                            });
                        }
                        with_codas(&cursor, true, |end, coda, cost| {
                            out(end, "o", coda, mark, false, cost + 5);
                        });
                        if mark.is_none() {
                            out(after_onset, "a", "", None, false, 9);
                        }
                    }
                }
            }
        }
    }
}

fn read_letter_name(word: &str) -> Option<String> {
    let mut chars = word.chars();
    let letter = chars.next()?;
    if chars.next().is_some() {
        return None;
    }
    let (onset, class) = onset_sound(letter)?;
    let tone = if class == Class::High { '↗' } else { '→' };
    Some(format!("{onset}ɔː{tone}"))
}

pub fn read(word: &str) -> Option<String> {
    if let Some(name) = read_letter_name(word) {
        return Some(name);
    }
    let cleaned = SILENT.replace_all(word, "");
    let chars: Vec<char> = cleaned.chars().collect();
    if chars.is_empty() {
        return None;
    }
    let mut best: Vec<Option<Best>> = vec![None; chars.len() + 1];
    best[0] = Some(Best {
        cost: 0,
        from: 0,
        text: String::new(),
        open_short: false,
    });
    for start in 0..chars.len() {
        let Some(base) = best[start].as_ref().map(|b| b.cost) else {
            continue;
        };
        parse_at(&chars, start, |end, syllable, cost| {
            let total = base + cost;
            if best[end].as_ref().is_none_or(|b| total < b.cost) {
                best[end] = Some(Best {
                    cost: total,
                    from: start,
                    text: format!(
                        "{}{}{}\u{0}{}",
                        syllable.onset,
                        syllable.vowel,
                        syllable.coda,
                        tone(&syllable)
                    ),
                    open_short: syllable.coda.is_empty() && !syllable.long,
                });
            }
        });
    }
    let mut syllables = Vec::new();
    let mut at = chars.len();
    while at > 0 {
        let step = best[at].as_ref()?;
        let closing = if step.open_short && at == chars.len() {
            "ʔ"
        } else {
            ""
        };
        syllables.push(step.text.replace('\u{0}', closing));
        at = step.from;
    }
    syllables.reverse();
    Some(syllables.join("."))
}

#[cfg(test)]
mod tests {
    use super::read;

    #[test]
    fn reads_common_syllable_shapes() {
        for (word, expected) in [
            ("มา", "maː→"),
            ("ม้า", "maː↑"),
            ("หมา", "maː↗"),
            ("ใกล้", "klaj↘"),
            ("เสียง", "siaŋ↗"),
            ("เรือน", "rɯan→"),
            ("จะ", "ʨaʔ↓"),
            ("รัก", "rak↑"),
            ("คน", "kʰon→"),
            ("กล้วย", "kluaj↘"),
            ("เดิน", "dɤːn→"),
            ("น้ำ", "nam↑"),
            ("เฟอร์", "fɤː→"),
            ("ล", "lɔː→"),
        ] {
            assert_eq!(read(word).as_deref(), Some(expected), "{word}");
        }
    }

    #[test]
    fn rejects_text_without_thai_consonants() {
        assert_eq!(read("ๆ"), None);
        assert_eq!(read(""), None);
        assert_eq!(read("漢字"), None);
    }
}
