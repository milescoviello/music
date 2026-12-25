const SOUNDS: [(&str, &[&str]); 30] = [
    ("あいうえお", &["a", "i", "u", "e", "o"]),
    ("かきくけこ", &["ka", "ki", "ku", "ke", "ko"]),
    ("がぎぐげご", &["ga", "gi", "gu", "ge", "go"]),
    ("さしすせそ", &["sa", "shi", "su", "se", "so"]),
    ("ざじずぜぞ", &["za", "ji", "zu", "ze", "zo"]),
    ("たちつてと", &["ta", "chi", "tsu", "te", "to"]),
    ("だぢづでど", &["da", "ji", "zu", "de", "do"]),
    ("なにぬねの", &["na", "ni", "nu", "ne", "no"]),
    ("はひふへほ", &["ha", "hi", "fu", "he", "ho"]),
    ("ばびぶべぼ", &["ba", "bi", "bu", "be", "bo"]),
    ("ぱぴぷぺぽ", &["pa", "pi", "pu", "pe", "po"]),
    ("まみむめも", &["ma", "mi", "mu", "me", "mo"]),
    ("やゆよ", &["ya", "yu", "yo"]),
    ("らりるれろ", &["ra", "ri", "ru", "re", "ro"]),
    ("わゐゑをん", &["wa", "wi", "we", "wo", "n"]),
    ("ゔヷヸヹヺ", &["vu", "va", "vi", "ve", "vo"]),
    ("ゃゅょ", &["ya", "yu", "yo"]),
    ("ぁぃぅぇぉ", &["a", "i", "u", "e", "o"]),
    ("ゎゕゖヶ", &["wa", "ka", "ke", "ga"]),
    ("ㇰㇱㇲㇳㇴ", &["k", "shi", "su", "to", "nu"]),
    ("ㇵㇶㇷㇸㇹ", &["ha", "hi", "fu", "he", "ho"]),
    ("ㇺㇻㇼㇽㇾㇿ", &["mu", "ra", "ri", "ru", "re", "ro"]),
    ("𛅐𛅑𛅒𛅤𛅥𛅦𛅧", &["wi", "we", "wo", "wi", "we", "wo", "n"]),
    ("\u{3099}\u{309a}", &["", ""]),
    ("ー", &["-"]),
    ("。、？！：，", &[".", ",", "?", "!", ":", ","]),
    ("「」『』", &["\"", "\"", "\"", "\""]),
    ("（）《》", &["(", ")", "(", ")"]),
    ("【】", &["[", "]"]),
    ("・", &["/"]),
];

const PAIRS: [(&str, &str); 13] = [
    ("しゃ", "sha"),
    ("しゅ", "shu"),
    ("しょ", "sho"),
    ("じゃ", "ja"),
    ("じゅ", "ju"),
    ("じょ", "jo"),
    ("ちゃ", "cha"),
    ("ちゅ", "chu"),
    ("ちょ", "cho"),
    ("わ\u{3099}", "va"),
    ("ゑ\u{3099}", "ve"),
    ("を\u{3099}", "vo"),
    ("ㇷ\u{309a}", "p"),
];

const SMALL: &str = "ゃゅょぁぃぅぇぉ";
const LONG: char = 'ー';
const DOUBLED: char = 'っ';
const REPEATED: &str = "ゝヽ";
const REPEATED_VOICED: char = 'ゞ';
const REPEATED_KANJI: &str = "々〃";
const UNVOICED: &str = "かきくけこさしすせそたちつてとはひふへほ";
const VOICED: &str = "がぎぐげござじずぜぞだぢづでどばびぶべぼ";

pub fn hiragana(text: &str) -> String {
    text.chars()
        .map(|kana| match kana {
            'ァ'..='ヶ' | 'ヽ' | 'ヾ' => char::from_u32(kana as u32 - 0x60).unwrap_or(kana),
            _ => kana,
        })
        .collect()
}

pub fn sound(kana: char) -> Option<&'static str> {
    SOUNDS.iter().find_map(|(row, sounds)| {
        let at = row.chars().position(|other| other == kana)?;
        sounds.get(at).copied()
    })
}

fn pair(first: char, second: char) -> Option<&'static str> {
    PAIRS
        .iter()
        .find(|(kana, _)| kana.chars().eq([first, second]))
        .map(|(_, sound)| *sound)
}

pub fn symbol(text: &str) -> Option<&'static str> {
    let mut kana = text.chars();
    match (kana.next(), kana.next(), kana.next()) {
        (Some(one), None, _) => sound(one),
        (Some(first), Some(second), None) => pair(first, second),
        _ => None,
    }
}

fn voiced(kana: char) -> Option<char> {
    let at = UNVOICED.chars().position(|other| other == kana)?;
    VOICED.chars().nth(at)
}

fn without_the_vowel(sound: &str) -> &str {
    sound.get(..sound.len().saturating_sub(1)).unwrap_or("")
}

fn spelt(before: Option<char>, kana: char, after: Option<char>) -> String {
    let of = |kana: char| sound(kana).unwrap_or("");
    if REPEATED.contains(kana) {
        return before.map(String::from).unwrap_or_default();
    }
    if kana == REPEATED_VOICED {
        return before.and_then(voiced).map_or("", of).to_string();
    }
    if REPEATED_KANJI.contains(kana) {
        return String::new();
    }
    if let Some(sound) = before.and_then(|before| pair(before, kana)) {
        return sound.to_string();
    }
    if after.is_some_and(|after| pair(kana, after).is_some()) {
        return String::new();
    }
    if let Some(small) = after.filter(|after| SMALL.contains(*after)) {
        return if kana == DOUBLED {
            String::new()
        } else {
            format!("{}{}", without_the_vowel(of(kana)), of(small))
        };
    }
    if SMALL.contains(kana) {
        return String::new();
    }
    match (kana, after) {
        (LONG, _) => match before.and_then(sound) {
            Some(sound) => sound.chars().last().map(String::from).unwrap_or_default(),
            None => "-".into(),
        },
        (DOUBLED, None) => DOUBLED.into(),
        (DOUBLED, Some('ち')) => "t".into(),
        (DOUBLED, Some(after)) if "あいうえおっ".contains(after) => "-".into(),
        (DOUBLED, Some(after)) => of(after).chars().take(1).collect(),
        ('ん', Some(after)) if "あいうえおやゆよ".contains(after) => "n'".into(),
        _ => of(kana).into(),
    }
}

pub fn romaji(kana: &str) -> String {
    let kana: Vec<char> = kana.chars().collect();
    (0..kana.len())
        .map(|at| {
            let before = at.checked_sub(1).map(|before| kana[before]);
            spelt(before, kana[at], kana.get(at + 1).copied())
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kana_is_spelt_as_it_is_sung() {
        for (kana, expected) in [
            ("トウキョウ", "toukyou"),
            ("ダンス", "dansu"),
            ("ハロー", "haroo"),
            ("ジャズ", "jazu"),
            ("ファイト", "faito"),
            ("マッチ", "matchi"),
            ("キット", "kitto"),
            ("シンヤ", "shin'ya"),
            ("ノッ", "noっ"),
            ("ッテ", "tte"),
            ("ー", "-"),
            ("イスゞ", "isuzu"),
            ("ヴォーカル", "vookaru"),
        ] {
            assert_eq!(romaji(&hiragana(kana)), expected, "{kana}");
        }
        assert_eq!((symbol("！"), symbol("♪"), symbol("……")), (Some("!"), None, None));
    }
}
