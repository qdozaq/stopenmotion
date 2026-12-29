//! Whether something heard is a certain phrase.

/// What people say around a command without meaning anything by it.
const FILLERS: [&str; 14] = [
    "ah", "eh", "er", "erm", "hm", "hmm", "mm", "oh", "ok", "okay", "please", "uh", "uhm", "um",
];
/// From this many letters on, one of them may be wrong.
const LONG: usize = 6;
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
const TENS: [&str; 8] = [
    "twenty", "thirty", "forty", "fifty", "sixty", "seventy", "eighty", "ninety",
];

pub fn is_said(text: &str, phrase: &str) -> bool {
    let phrase = words(phrase);
    let text: Vec<String> = words(text)
        .into_iter()
        .filter(|w| phrase.contains(w) || !FILLERS.contains(&w.as_str()))
        .collect();
    if phrase.is_empty() || text.is_empty() {
        return false;
    }
    let similar = text.chunks(phrase.len()).all(|said| {
        said.len() == phrase.len() && said.iter().zip(&phrase).all(|(a, b)| same(a, b))
    });
    // The model may write "snapshot" as two words, or "stop motion" as one.
    let (text, phrase) = (text.concat(), phrase.concat());
    similar || text.replace(&phrase, "").is_empty()
}

/// In lower case and without accents and punctuation, numbers as digits.
fn words(text: &str) -> Vec<String> {
    let plain: String = text
        .chars()
        .filter(|c| !"'’ʼ".contains(*c) && !is_mark(*c))
        .flat_map(char::to_lowercase)
        .collect();
    let mut words: Vec<String> = vec![];
    let mut tens = false;
    for word in plain.split(|c: char| !c.is_alphanumeric()) {
        // Lower case may bring an accent of its own, as for "İ".
        let word: String = word.chars().map(without_accent).collect();
        if word.is_empty() {
            continue;
        }
        let small = SMALL.iter().position(|w| *w == word);
        match (small, words.last_mut()) {
            (Some(n @ 1..10), Some(last)) if tens => {
                last.pop();
                *last += &n.to_string();
                tens = false;
                continue;
            }
            _ => {}
        }
        let ten = TENS.iter().position(|w| *w == word);
        tens = ten.is_some();
        let number = small.or(ten.map(|n| 10 * (n + 2)));
        words.push(number.map_or(word, |n| n.to_string()));
    }
    words
}

/// An accent written after its letter.
fn is_mark(c: char) -> bool {
    ('\u{300}'..='\u{36f}').contains(&c)
}

fn without_accent(c: char) -> char {
    const LETTERS: [(char, &str); 15] = [
        ('a', "àáâãäåāăą"),
        ('c', "çćĉċč"),
        ('d', "ďđ"),
        ('e', "èéêëēĕėęě"),
        ('g', "ĝğġģ"),
        ('i', "ìíîïĩīĭįı"),
        ('l', "ĺļľł"),
        ('n', "ñńņň"),
        ('o', "òóôõöøōŏő"),
        ('r', "ŕŗř"),
        ('s', "śŝşšș"),
        ('t', "ţťț"),
        ('u', "ùúûüũūŭůűų"),
        ('y', "ýÿ"),
        ('z', "źżž"),
    ];
    let plain = LETTERS.iter().find(|(_, with)| with.contains(c));
    plain.map_or(c, |(letter, _)| *letter)
}

/// One letter in a long word may be misheard, but not the first or the last: "rapture" and
/// "captured" are other words than "capture".
fn same(a: &str, b: &str) -> bool {
    if a == b {
        return true;
    }
    let (a, b): (Vec<char>, Vec<char>) = (a.chars().collect(), b.chars().collect());
    let long = a.len().min(b.len()) >= LONG && a.iter().chain(&b).all(|c| c.is_alphabetic());
    if !long || a[0] != b[0] || a.last() != b.last() {
        return false;
    }
    let start = a.iter().zip(&b).take_while(|(a, b)| a == b).count();
    let (a, b) = (&a[start..], &b[start..]);
    let end = (a.iter().rev().zip(b.iter().rev()))
        .take_while(|(a, b)| a == b)
        .count();
    a.len().max(b.len()) - end <= 1
}

#[cfg(test)]
mod tests {
    use super::*;

    #[track_caller]
    fn check(phrase: &str, said: &[&str], not: &[&str]) {
        for text in said {
            assert!(is_said(text, phrase), "{text:?} is {phrase:?}");
        }
        for text in not {
            assert!(!is_said(text, phrase), "{text:?} is not {phrase:?}");
        }
    }

    #[test]
    fn the_word_on_its_own() {
        check(
            "Capture",
            &["capture", "Capture.", " CAPTURE! ", "“Capture”", "cápture"],
            &[
                "",
                "...",
                "Let's capture this later.",
                "capture this",
                "Don't capture.",
                "cap",
            ],
        );
    }

    #[test]
    fn fillers_do_not_matter() {
        check(
            "take",
            &[
                "Uh, take.",
                "Okay, take",
                "take, please",
                "Um... take, um, take.",
            ],
            &["okay", "uh", "I take", "take it"],
        );
        // Unless they are what is waited for.
        check(
            "okay",
            &["Okay.", "uh, okay", "okay okay"],
            &["uh", "ok go"],
        );
        check("take please", &["Take, please."], &["take"]);
    }

    #[test]
    fn several_times() {
        check(
            "capture",
            &["Capture, capture.", "capture capture capture"],
            &["capture and capture", "capture cap"],
        );
        check(
            "next one",
            &["Next one. Next one!"],
            &["next one next", "next", "one next"],
        );
    }

    #[test]
    fn numbers_as_words_or_digits() {
        check(
            "take two",
            &["Take 2.", "take two"],
            &["take 3", "take to", "take 22"],
        );
        check(
            "take 21",
            &["Take twenty-one.", "take twenty one"],
            &["take 20 one hundred"],
        );
        check("chapter 2", &["chapter two"], &["chapter 3", "chapter 12"]);
        check("20", &["twenty"], &["two", "zero"]);
    }

    #[test]
    fn a_long_word_may_have_one_wrong_letter() {
        check(
            "capture",
            &["Capsure.", "cappture", "captre"],
            &[
                "captured",
                "captures",
                "capturing",
                "rapture",
                "chapter",
                "cature it",
                "capsule",
                "culture",
                "captain",
            ],
        );
        check("photo", &["Photo?"], &["photos", "phono", "foto"]);
        check("snap", &["snap"], &["snip", "nap", "snaps", "snack"]);
        check("go", &["Go!"], &["no", "god", "got", "goo"]);
    }

    #[test]
    fn written_together_or_apart() {
        check("snapshot", &["Snap shot.", "snap-shot"], &["snap", "shot"]);
        check("stop motion", &["Stopmotion"], &["motion stop"]);
        check("let's go", &["Lets go", "let’s go"], &["go"]);
    }

    #[test]
    fn other_languages() {
        check("Prêt", &["pret", "PRE\u{302}T"], &["prat"]);
        check("Straße", &["straße"], &[]);
        check("снято", &["Снято!"], &["снят"]);
        check("撮影", &["撮影。"], &["撮影します"]);
    }

    #[test]
    fn an_empty_phrase_is_never_said() {
        for phrase in ["", "  ", "...", "'"] {
            check(phrase, &[], &["", "capture", "...", phrase]);
        }
    }
}
