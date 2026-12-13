const FIRST_LIMITS: [usize; 2] = [45, 80];
const LIMIT: usize = 110;
const PHRASE_PAUSE: f32 = 0.18;
const SENTENCE_PAUSE: f32 = 0.35;
const LINE_PAUSE: f32 = 0.45;
const PARAGRAPH_PAUSE: f32 = 0.7;

#[derive(Clone, Debug, PartialEq)]
pub struct Chunk {
    pub text: String,
    pub pause: f32,
}

fn limit(index: usize) -> usize {
    FIRST_LIMITS.get(index).copied().unwrap_or(LIMIT)
}

fn length(text: &str) -> usize {
    text.chars().count()
}

fn byte_at(text: &str, chars: usize) -> usize {
    text.char_indices()
        .nth(chars)
        .map_or(text.len(), |(at, _)| at)
}

fn breaks_naturally(before: &str, after: &str) -> bool {
    let left = before.chars().next_back();
    let right = after.trim_start().chars().next();
    let joins =
        |c: Option<char>| c.is_some_and(|c| c.is_ascii_alphanumeric() || ('๐'..='๙').contains(&c));
    !joins(left) && !joins(right) && right != Some('ๆ')
}

fn cut_point(line: &str, limit: usize, segment: &impl Fn(&str) -> Vec<String>) -> usize {
    let end = byte_at(line, limit);
    let spaces: Vec<usize> = line[..end]
        .char_indices()
        .filter(|(at, c)| c.is_whitespace() && *at > 0)
        .map(|(at, _)| at)
        .collect();
    let early = byte_at(line, limit / 4);
    let natural = spaces
        .iter()
        .rev()
        .find(|at| **at >= early && breaks_naturally(&line[..**at], &line[**at..]));
    let any = spaces.iter().rev().find(|at| **at >= early);
    if let Some(at) = natural.or(any) {
        return *at;
    }
    let mut total = 0;
    for word in segment(&line[..byte_at(line, limit + 40)]) {
        if total > 0 && total + word.len() > end {
            break;
        }
        total += word.len();
    }
    total
        .min(byte_at(line, limit + 40))
        .max(line.chars().next().map_or(0, char::len_utf8))
}

fn pause_after(text: &str) -> f32 {
    if text.ends_with(['.', '!', '?', '…', 'ฯ']) {
        SENTENCE_PAUSE
    } else {
        PHRASE_PAUSE
    }
}

pub fn split(text: &str, segment: impl Fn(&str) -> Vec<String>) -> Vec<Chunk> {
    let mut chunks: Vec<Chunk> = Vec::new();
    for line in text.split('\n') {
        let mut rest = line.trim();
        if rest.is_empty() {
            if let Some(last) = chunks.last_mut() {
                last.pause = PARAGRAPH_PAUSE;
            }
            continue;
        }
        while !rest.is_empty() {
            let limit = limit(chunks.len());
            let at = if length(rest) <= limit {
                rest.len()
            } else {
                cut_point(rest, limit, &segment)
            };
            let piece = rest[..at].trim();
            rest = rest[at..].trim_start();
            let pause = if rest.is_empty() {
                LINE_PAUSE
            } else {
                pause_after(piece)
            };
            if piece.chars().any(char::is_alphanumeric) {
                chunks.push(Chunk {
                    text: piece.to_string(),
                    pause,
                });
            }
        }
    }
    chunks
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::g2p::Lexicon;

    fn compact(text: &str) -> String {
        text.split_whitespace().collect()
    }

    #[test]
    fn keeps_all_text_and_never_cuts_a_word() {
        let lexicon = Lexicon::new(&[]).unwrap();
        let sentence = "ประเทศไทยมีประวัติศาสตร์ยาวนานและมีวัฒนธรรมที่หลากหลาย";
        let text = format!("{}\nสั้น\n\n{}", sentence.repeat(12), [sentence; 9].join(" "));
        let chunks = split(&text, |t| lexicon.segment(t));
        let joined: String = chunks.iter().map(|c| compact(&c.text)).collect();
        assert_eq!(joined, compact(&text));
        assert!(chunks.iter().all(|c| length(&c.text) <= LIMIT + 40));
        assert!(length(&chunks[0].text) <= FIRST_LIMITS[0] + 40);
        let words = lexicon.segment(sentence);
        for chunk in &chunks {
            for word in lexicon.segment(&compact(&chunk.text)) {
                assert!(
                    words.contains(&word) || word == "สั้น",
                    "cut inside a word: {word}"
                );
            }
        }
    }

    #[test]
    fn keeps_numbers_with_their_units() {
        let text = format!("{} ความเร็ว 1.5 เท่า ของเดิม", "ก".repeat(30));
        let chunks = split(&text, |t| vec![t.to_string()]);
        assert!(
            chunks.iter().all(|c| !c.text.ends_with("1.5")),
            "{chunks:?}"
        );
    }

    #[test]
    fn pauses_longer_between_paragraphs() {
        let chunks = split("หนึ่ง\nสอง\n\nสาม\n***\n", |t| {
            vec![t.to_string()]
        });
        let pauses: Vec<f32> = chunks.iter().map(|c| c.pause).collect();
        assert_eq!(pauses, [LINE_PAUSE, PARAGRAPH_PAUSE, PARAGRAPH_PAUSE]);
    }
}
