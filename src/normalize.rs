use crate::tables::{
    ABBREVIATIONS, CURRENCY_CODES, DIGITS, EMAIL_WORDS, LATIN_UNITS, LETTERS, THAI_UNITS,
};
use regex::{Captures, Regex};
use std::sync::LazyLock;

macro_rules! pattern {
    ($name:ident, $source:expr) => {
        static $name: LazyLock<Regex> = LazyLock::new(|| Regex::new(&$source).unwrap());
    };
}

pattern!(URL, r"(?i)\b(?:https?://|www\.)[^\s<>()\[\]ก-๛]+");
pattern!(EMAIL, r"[A-Za-z0-9._-]+@[A-Za-z0-9.-]+\.[A-Za-z]{2,}");
pattern!(
    PHONE,
    r"\b0\d{1,3}[-.]\d{3,4}[-.]\d{3,4}\b|\b0\d{1,2}-\d{6,7}\b"
);
pattern!(RANGE, r"(\d)\s*[-–—]\s*(\d)");
pattern!(DASH_CHAIN, r"\d+(?:-\d+){2,}");
pattern!(LOOSE_DASH, r"[–—]");
pattern!(
    CURRENCY_CODE,
    format!(r"(?i)(?-u:\b)({})(?-u:\b)", alternatives(CURRENCY_CODES))
);
pattern!(
    LATIN_UNIT,
    format!(r"(?i)(\d)\s*({})(?-u:\b)", alternatives(LATIN_UNITS))
);
pattern!(THAI_UNIT, format!(r"(\d)\s*({})", alternatives(THAI_UNITS)));
pattern!(CURRENCY, r"([$€£¥฿])\s*(\d[\d,]*(?:\.\d+)?)");
pattern!(
    CLOCK,
    r"(?-u:\b)(\d{1,2}):([0-5]\d)(?-u:\b)(?:\s*(?:นาฬิกา|น\.))?"
);
pattern!(
    DOTTED_CLOCK,
    r"(?-u:\b)(\d{1,2})\.([0-5]\d)\s*(?:นาฬิกา|น\.)"
);
pattern!(
    CODE,
    r"[A-Za-z]+-?\d+[-\dA-Za-z]*|\d+-?[A-Za-z]+[-\dA-Za-z]*"
);
pattern!(SLASH_NUMBER, r"(\d)\s*/\s*(\d)");
pattern!(NUMBER, r"(^|[\s(])?(-)?(\d{1,3}(?:,\d{3})+|\d+)(\.\d+)?");
pattern!(ABBREVIATION, alternatives(ABBREVIATIONS));
pattern!(CODE_PART, r"[A-Za-z]+|\d+");
pattern!(LATIN_AND, r"([A-Za-z])\s*&\s*([A-Za-z])");
pattern!(INVISIBLE, r"[\u{200b}-\u{200f}\u{2060}\u{feff}\u{00ad}]");

fn alternatives(table: &[(&str, &str)]) -> String {
    let mut keys: Vec<&str> = table.iter().map(|(key, _)| *key).collect();
    keys.sort_by_key(|key| std::cmp::Reverse(key.chars().count()));
    keys.iter()
        .map(|key| regex::escape(key))
        .collect::<Vec<_>>()
        .join("|")
}

fn find(table: &[(&'static str, &'static str)], key: &str) -> &'static str {
    table
        .iter()
        .find(|(candidate, _)| candidate.eq_ignore_ascii_case(key))
        .map_or("", |(_, value)| value)
}

fn spell(text: &str) -> String {
    text.chars()
        .map(|c| match c {
            '0'..='9' => DIGITS[c as usize - '0' as usize],
            'a'..='z' => LETTERS[c as usize - 'a' as usize],
            'A'..='Z' => LETTERS[c as usize - 'A' as usize],
            _ => " ",
        })
        .collect()
}

fn below_million(n: u64, follows_millions: bool) -> String {
    const PLACES: [(u64, &str); 4] = [
        (100_000, "แสน"),
        (10_000, "หมื่น"),
        (1_000, "พัน"),
        (100, "ร้อย"),
    ];
    let mut text = String::new();
    let mut rest = n;
    for (place, name) in PLACES {
        let digit = rest / place;
        rest %= place;
        if digit > 0 {
            text.push_str(DIGITS[digit as usize]);
            text.push_str(name);
        }
    }
    match rest / 10 {
        0 => {}
        1 => text.push_str("สิบ"),
        2 => text.push_str("ยี่สิบ"),
        tens => {
            text.push_str(DIGITS[tens as usize]);
            text.push_str("สิบ");
        }
    }
    match rest % 10 {
        0 => {}
        1 if n > 1 || follows_millions => text.push_str("เอ็ด"),
        ones => text.push_str(DIGITS[ones as usize]),
    }
    text
}

fn integer(n: u64) -> String {
    if n == 0 {
        return DIGITS[0].to_string();
    }
    let mut groups = Vec::new();
    let mut rest = n;
    let mut millions = 0;
    while rest > 0 {
        let group = rest % 1_000_000;
        rest /= 1_000_000;
        if group > 0 {
            groups.push(below_million(group, rest > 0) + &"ล้าน".repeat(millions));
        }
        millions += 1;
    }
    groups.reverse();
    groups.concat()
}

fn number(found: &Captures) -> String {
    let before = found.get(1);
    let dash = found.get(2).is_some();
    let sign = match (dash, before.is_some()) {
        (true, true) => "ลบ",
        (true, false) => " ",
        _ => "",
    };
    let whole = &found[3];
    let digits = whole.replace(',', "");
    let grouped = digits.len() != whole.len();
    let identifier = !grouped && (digits.len() >= 7 || digits.len() > 1 && digits.starts_with('0'));
    let spoken = match digits.parse::<u64>() {
        Ok(value) if !identifier => integer(value),
        _ => spell(&digits),
    };
    let fraction = found
        .get(4)
        .map(|f| format!("จุด{}", spell(&f.as_str()[1..])))
        .unwrap_or_default();
    format!(
        "{}{sign}{spoken}{fraction}",
        before.map_or("", |b| b.as_str())
    )
}

fn clock(found: &Captures) -> String {
    let hour: u64 = found[1].parse().unwrap();
    let minute: u64 = found[2].parse().unwrap();
    if hour > 24 {
        return found[0].to_string();
    }
    let minutes = match minute {
        0 => String::new(),
        m => integer(m) + "นาที",
    };
    format!("{}นาฬิกา{minutes}", integer(hour))
}

fn email(found: &Captures) -> String {
    let mut spoken = String::new();
    for part in found[0].split_inclusive(['@', '.', '-', '_']) {
        let word = part.trim_end_matches(['@', '.', '-', '_']);
        match find(EMAIL_WORDS, word) {
            "" => spoken.push_str(&spell(word)),
            known => spoken.push_str(known),
        }
        spoken.push_str(match &part[word.len()..] {
            "@" => " แอท ",
            "." => " ดอท ",
            "-" => " ขีด ",
            "_" => " ขีดล่าง ",
            _ => "",
        });
    }
    spoken
}

fn currency(found: &Captures) -> String {
    let name = match &found[1] {
        "$" => "ดอลลาร์",
        "€" => "ยูโร",
        "£" => "ปอนด์",
        "¥" => "เยน",
        _ => "บาท",
    };
    format!("{}{name}", &found[2])
}

fn english_number(digits: &str) -> String {
    const SMALL: [&str; 20] = [
        "zero",
        "one",
        "two",
        "three",
        "four",
        "five",
        "six",
        "seven",
        "eight",
        "nine",
        "ten",
        "eleven",
        "twelve",
        "thirteen",
        "fourteen",
        "fifteen",
        "sixteen",
        "seventeen",
        "eighteen",
        "nineteen",
    ];
    const TENS: [&str; 10] = [
        "", "", "twenty", "thirty", "forty", "fifty", "sixty", "seventy", "eighty", "ninety",
    ];
    let spaced = |digits: &str| {
        digits
            .bytes()
            .map(|digit| SMALL[usize::from(digit - b'0')])
            .collect::<Vec<_>>()
            .join(" ")
    };
    match digits.parse::<usize>() {
        Ok(value) if digits.len() == 2 && (10..20).contains(&value) => SMALL[value].to_string(),
        Ok(value) if digits.len() == 2 && value >= 20 && value % 10 == 0 => {
            TENS[value / 10].to_string()
        }
        Ok(value) if digits.len() == 2 && value > 20 => {
            format!("{} {}", TENS[value / 10], SMALL[value % 10])
        }
        _ => spaced(digits),
    }
}

fn code(text: &str) -> String {
    CODE_PART
        .find_iter(text)
        .map(|part| match part.as_str() {
            digits if digits.starts_with(|c: char| c.is_ascii_digit()) => english_number(digits),
            letter if letter.len() == 1 => letter.to_ascii_uppercase(),
            letters => letters.to_string(),
        })
        .collect::<Vec<_>>()
        .join("_")
}

pub fn clean(text: &str) -> String {
    INVISIBLE
        .replace_all(text, "")
        .replace("ํา", "ำ")
        .replace("ํ้า", "้ำ")
        .replace("เเ", "แ")
        .replace('\u{a0}', " ")
}

pub fn normalize(text: &str) -> String {
    let text: String = clean(text)
        .chars()
        .map(|c| match c {
            '๐'..='๙' => (b'0' + (c as u32 - '๐' as u32) as u8) as char,
            _ => c,
        })
        .collect();
    let text = URL.replace_all(&text, " ลิงก์ ");
    let text = EMAIL.replace_all(&text, email);
    let text = CURRENCY_CODE.replace_all(&text, |f: &Captures| find(CURRENCY_CODES, &f[1]));
    let text = LATIN_UNIT.replace_all(&text, |f: &Captures| {
        format!("{}{}", &f[1], find(LATIN_UNITS, &f[2]))
    });
    let text = THAI_UNIT.replace_all(&text, |f: &Captures| {
        format!("{}{}", &f[1], find(THAI_UNITS, &f[2]))
    });
    let text = CURRENCY.replace_all(&text, currency);
    let text = LATIN_AND.replace_all(&text, "$1 and $2");
    let text = text
        .replace('%', "เปอร์เซ็นต์")
        .replace("°C", "องศาเซลเซียส")
        .replace("°F", "องศาฟาเรนไฮต์")
        .replace('°', "องศา")
        .replace('@', " แอท ")
        .replace('&', " และ ")
        .replace('+', " บวก ")
        .replace('=', " เท่ากับ ");
    let text = CLOCK.replace_all(&text, clock);
    let text = DOTTED_CLOCK.replace_all(&text, clock);
    let text = PHONE.replace_all(&text, |f: &Captures| spell(&f[0]));
    let text = CODE.replace_all(&text, |f: &Captures| code(&f[0]));
    let text = DASH_CHAIN.replace_all(&text, |f: &Captures| f[0].replace('-', " "));
    let text = RANGE.replace_all(&text, "${1}ถึง${2}");
    let text = SLASH_NUMBER.replace_all(&text, "$1 ทับ $2");
    let text = LOOSE_DASH.replace_all(&text, " ");
    let text = NUMBER.replace_all(&text, number);
    let text = ABBREVIATION.replace_all(&text, |f: &Captures| find(ABBREVIATIONS, &f[0]));
    text.replace(['-', '/'], " ")
}

#[cfg(test)]
mod tests {
    use super::normalize;

    #[test]
    fn speaks_numbers_and_symbols() {
        for (text, expected) in [
            ("0", "ศูนย์"),
            ("11 21 101", "สิบเอ็ด ยี่สิบเอ็ด หนึ่งร้อยเอ็ด"),
            ("1,000,001", "หนึ่งล้านเอ็ด"),
            ("12,500", "หนึ่งหมื่นสองพันห้าร้อย"),
            ("3.14", "สามจุดหนึ่งสี่"),
            ("๒๕๖๙", "สองพันห้าร้อยหกสิบเก้า"),
            ("หน้า 10-20", "หน้า สิบถึงยี่สิบ"),
            ("2007-09-28", "สองพันเจ็ด ศูนย์เก้า ยี่สิบแปด"),
            ("ช่วง -5", "ช่วง ลบห้า"),
            ("30%", "สามสิบเปอร์เซ็นต์"),
            ("8:05 น.", "แปดนาฬิกาห้านาที"),
            ("17.30 น.", "สิบเจ็ดนาฬิกาสามสิบนาที"),
            ("99:30", "เก้าสิบเก้า:สามสิบ"),
            ("5 กม.", "ห้ากิโลเมตร"),
            ("8 GB", "แปดกิกะไบต์"),
            ("$100", "หนึ่งร้อยดอลลาร์"),
            ("ห้อง 007", "ห้อง ศูนย์ศูนย์เจ็ด"),
            ("02-123-4567", "ศูนย์สอง หนึ่งสองสาม สี่ห้าหกเจ็ด"),
            ("A10G", "A_ten_G"),
            ("ใช้ EC2 และ base64", "ใช้ EC_two และ base_sixty four"),
            ("R&D", "R and D"),
            ("Google", "Google"),
            ("และ/หรือ", "และ หรือ"),
            ("ดู https://example.com/a?b=1 นะ", "ดู  ลิงก์  นะ"),
        ] {
            assert_eq!(normalize(text), expected, "{text}");
        }
    }

    #[test]
    fn survives_inputs_that_break_the_reference() {
        assert_eq!(normalize("1234567.5"), "หนึ่งสองสามสี่ห้าหกเจ็ดจุดห้า");
        assert_eq!(normalize("application"), "application");
        assert!(!normalize("99999999999999999999999").is_empty());
        assert_eq!(normalize("กําหนด"), "กำหนด");
    }
}
