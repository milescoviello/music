"""Latin letters for the scripts the library's names are written in, so a name in one script is
found by its spelling in another: kana in Hepburn (with its small kana and long marks), Hangul in
Revised Romanization, Cyrillic and Greek letter by letter. Other scripts pass through as they are."""

KANA = {}
_rows = [
    ("あいうえお", ["a", "i", "u", "e", "o"]), ("かきくけこ", ["ka", "ki", "ku", "ke", "ko"]),
    ("がぎぐげご", ["ga", "gi", "gu", "ge", "go"]), ("さしすせそ", ["sa", "shi", "su", "se", "so"]),
    ("ざじずぜぞ", ["za", "ji", "zu", "ze", "zo"]), ("たちつてと", ["ta", "chi", "tsu", "te", "to"]),
    ("だぢづでど", ["da", "ji", "zu", "de", "do"]), ("なにぬねの", ["na", "ni", "nu", "ne", "no"]),
    ("はひふへほ", ["ha", "hi", "fu", "he", "ho"]), ("ばびぶべぼ", ["ba", "bi", "bu", "be", "bo"]),
    ("ぱぴぷぺぽ", ["pa", "pi", "pu", "pe", "po"]), ("まみむめも", ["ma", "mi", "mu", "me", "mo"]),
    ("やゆよ", ["ya", "yu", "yo"]), ("らりるれろ", ["ra", "ri", "ru", "re", "ro"]), ("わをん", ["wa", "o", "n"]),
    ("ぁぃぅぇぉ", ["a", "i", "u", "e", "o"]), ("ゔ", ["vu"]),
]
for kana, sounds in _rows:
    for k, s in zip(kana, sounds):
        KANA[k] = s
SMALL_Y = {"ゃ": "a", "ゅ": "u", "ょ": "o"}

CYRILLIC = dict(zip("абвгдеёжзийклмнопрстуфхцчшщъыьэюяієїґ",
                    ["a", "b", "v", "g", "d", "e", "e", "zh", "z", "i", "i", "k", "l", "m", "n", "o", "p", "r", "s",
                     "t", "u", "f", "kh", "ts", "ch", "sh", "shch", "", "y", "", "e", "iu", "ia", "i", "ie", "i", "g"]))
GREEK = dict(zip("αβγδεζηθικλμνξοπρσςτυφχψω",
                 ["a", "v", "g", "d", "e", "z", "i", "th", "i", "k", "l", "m", "n", "x", "o", "p", "r", "s", "s", "t",
                  "y", "f", "ch", "ps", "o"]))

HANGUL_INITIAL = ["g", "kk", "n", "d", "tt", "r", "m", "b", "pp", "s", "ss", "", "j", "jj", "ch", "k", "t", "p", "h"]
HANGUL_VOWEL = ["a", "ae", "ya", "yae", "eo", "e", "yeo", "ye", "o", "wa", "wae", "oe", "yo", "u", "wo", "we", "wi", "yu",
                "eu", "ui", "i"]
HANGUL_FINAL = ["", "k", "k", "k", "n", "n", "n", "t", "l", "k", "m", "l", "l", "l", "p", "l", "m", "p", "p", "t", "t",
                "ng", "t", "t", "k", "t", "p", "t"]


def _kana(text: str) -> str:
    out = []
    i = 0
    while i < len(text):
        ch = text[i]
        if 0x30A1 <= ord(ch) <= 0x30F6:
            ch = chr(ord(ch) - 0x60)
        nxt = text[i + 1] if i + 1 < len(text) else ""
        if nxt and 0x30A1 <= ord(nxt) <= 0x30F6:
            nxt = chr(ord(nxt) - 0x60)
        if ch in ("っ",):
            follow = _kana(text[i + 1:i + 2])
            out.append(follow[:1] if follow and follow[0] not in "aiueon" else "")
        elif ch == "ー":
            out.append(out[-1][-1:] if out and out[-1] else "")
        elif ch in KANA and nxt in SMALL_Y:
            sound = KANA[ch]
            stem = sound[:-1] if sound.endswith("i") else sound
            out.append((stem if stem in ("sh", "ch", "j") else stem + "y") + SMALL_Y[nxt])
            i += 1
        elif ch in KANA:
            out.append(KANA[ch])
        else:
            out.append(ch)
        i += 1
    return "".join(out)


def _hangul(ch: str) -> str:
    code = ord(ch) - 0xAC00
    initial, rest = divmod(code, 588)
    vowel, final = divmod(rest, 28)
    return HANGUL_INITIAL[initial] + HANGUL_VOWEL[vowel] + HANGUL_FINAL[final]


def latin(text: str) -> str:
    """Folded text in Latin letters where its script has a spelling here; words kept apart."""
    out = []
    for ch in _kana(text):
        if 0xAC00 <= ord(ch) <= 0xD7A3:
            out.append(_hangul(ch))
        else:
            out.append(CYRILLIC.get(ch, GREEK.get(ch, ch)))
    return "".join(out)
