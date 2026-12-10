"""What the library's names in other languages mean in English, for the apps' search
(`GET /v1/search/aliases`): "monster" finds a title that means it in any of the common languages,
written in its own script or in Latin letters. From dictionaries only, no model: Wiktionary's
extracts with English glosses (kaikki.org, one JSON line per word, every language alike), which
hold each word's inflected forms and romanizations, so "krovi", "aishite" and "cantando" lead to
"blood", "love" and "sing".

A name is looked up in a language when it is written in that language's script, or when its song's
lyrics are kept in that language (the song's album and artist too); a name in Latin letters with
no other language known is taken as English and left alone. Each language's extract is downloaded
once, when the library first has a name in it, kept compressed (`meanings/dictionaries/`) and
fetched again after a month; the library's new words are looked up in the kept copy, and the words
found are kept with their glosses (`meanings/<language>.json`)."""

from __future__ import annotations

import gzip
import json
import logging
import os
import re
import sqlite3
import threading
import time
import unicodedata
import urllib.request
from pathlib import Path
from typing import Callable, Iterable, Iterator

from .transliterate import latin

log = logging.getLogger(__name__)

#: The common languages looked up, by the code the lyrics' language is kept under.
LANGUAGES = {
    "ar": "Arabic", "bn": "Bengali", "cs": "Czech", "da": "Danish", "de": "German", "el": "Greek", "es": "Spanish",
    "fa": "Persian", "fi": "Finnish", "fr": "French", "ga": "Irish", "he": "Hebrew", "hi": "Hindi", "hu": "Hungarian",
    "id": "Indonesian", "it": "Italian", "ja": "Japanese", "ko": "Korean", "nl": "Dutch", "no": "Norwegian Bokmål",
    "pl": "Polish", "pt": "Portuguese", "ro": "Romanian", "ru": "Russian", "sv": "Swedish", "sw": "Swahili",
    "th": "Thai", "tl": "Tagalog", "tr": "Turkish", "uk": "Ukrainian", "ur": "Urdu", "vi": "Vietnamese", "zh": "Chinese",
}
#: Scripts and the languages written in them, by code-point range.
SCRIPTS = [
    ((0x0400, 0x04FF), ("ru", "uk")), ((0x0370, 0x03FF), ("el",)), ((0x0590, 0x05FF), ("he",)),
    ((0x0600, 0x06FF), ("ar", "fa", "ur")), ((0x0900, 0x097F), ("hi",)), ((0x0980, 0x09FF), ("bn",)),
    ((0x0E00, 0x0E7F), ("th",)), ((0x3040, 0x30FF), ("ja",)), ((0xAC00, 0xD7AF), ("ko",)),
    ((0x4E00, 0x9FFF), ("zh", "ja")), ((0x3400, 0x4DBF), ("zh", "ja")),
]
#: Scripts written without spaces: every piece of a name in one may be a word.
SPACELESS = re.compile(r"[฀-๿぀-ヿ㐀-䶿一-鿿々ー]+")
LONGEST_PIECE = 10
#: Words of the English glosses that say nothing of the meaning.
STOP = frozenset("""a an the of in into to on at by for from with and or as is are be been being it its this that these
those i me my you your he him his she her we our they them their not no do does did so than then there here one ones
something someone sb sth etc esp oneself about up down out over off very""".split())
URL = "https://kaikki.org/dictionary/{name}/kaikki.org-dictionary-{file}.jsonl"
#: Glosses kept for one spelling: a romanization can be a dozen words' ("kakeru").
GLOSSES_PER_KEY = 48
#: Entries that are not words a title means: names, letters, bare romanizations.
NOT_WORDS = frozenset({"name", "character", "romanization", "syllable", "soft-redirect", "symbol", "letter"})
#: Senses that only point at another word ("genitive singular of ...", "alternative form of ...").
POINTERS = frozenset({"form-of", "alt-of", "romanization", "misspelling", "obsolete"})
#: How long a downloaded dictionary is kept before it is fetched again, for Wiktionary's edits.
REFRESH_AFTER = 30 * 24 * 3600.0
#: Glosses a word must be in to be taken for English.
ENGLISH_AT_LEAST = 20
#: Words of a meaning sent: the first senses' first, enough to find it by and not a page.
WORDS_PER_NAME = 120
#: How long the answer is kept before the library is read again for new ids.
ANSWER_FOR = 600.0

Stream = Callable[[str], Iterable[str]]


def fold(text: str) -> str:
    """Case and compatibility forms folded, stress and accent marks off Latin, Greek and Cyrillic
    letters (not the marks kana are spelt with), "ё" as "е"."""
    text = unicodedata.normalize("NFKC", text or "").lower()
    kept, base = [], ""
    for ch in unicodedata.normalize("NFD", text):
        if unicodedata.combining(ch):
            if base and ord(base) < 0x0530:
                continue
        else:
            base = ch
        kept.append(ch)
    return unicodedata.normalize("NFC", "".join(kept)).replace("ё", "е")


def words_of(text: str) -> list[str]:
    return [w for w in re.split(r"[^\w]+", fold(text)) if w]


def languages_of(name: str) -> set[str]:
    """The languages a name's script is written in."""
    found = set()
    for ch in name:
        code = ord(ch)
        for (low, high), languages in SCRIPTS:
            if low <= code <= high:
                found.update(languages)
    return found


def foreign(words: list[str], english: frozenset[str]) -> list[str]:
    """The words of a name that are not English: an English word in a title sung in another
    language ("machine", "world") is not split into a romanization's pieces. It is still looked
    up whole, as a romanization that is an English word too is one ("koi")."""
    return [w for w in words if not (w.isascii() and w in english)]


def runs(name: str, english: frozenset[str] = frozenset()) -> list[str]:
    """The parts of a name that may be several words run together: a script written without
    spaces, and a long word in any other ("Liebeslied", a romanized compound)."""
    folded = fold(name)
    spelt = foreign(latin(folded).split(), english)
    long_words = [w for w in foreign(words_of(name), english) + spelt if len(w) >= 6 and not SPACELESS.fullmatch(w)]
    # A short name's words may be one word written apart ("Soyo Soyo").
    together = ["".join(spelt)] if 1 < len(spelt) <= 4 and len("".join(spelt)) <= LONGEST_PIECE * 2 else []
    return SPACELESS.findall(folded) + long_words + together


def phrases(name: str) -> list[str]:
    """Two and three words of a name together, as a dictionary keeps a set phrase."""
    words = words_of(name)
    return [" ".join(words[i:i + n]) for n in (2, 3) for i in range(len(words) - n + 1)]


def pieces(name: str, english: frozenset[str] = frozenset()) -> set[str]:
    """What may be a word of a name: its words, folded and in Latin letters, and every piece of
    up to `LONGEST_PIECE` letters of the parts that may be words run together."""
    found = set(words_of(name)) | set(latin(fold(name)).split()) | set(phrases(name))
    for run in runs(name, english):
        for i in range(len(run)):
            for j in range(i + 1, min(len(run), i + LONGEST_PIECE) + 1):
                found.add(run[i:j])
    return {p for p in found if p}


def entry_keys(entry: dict) -> set[str]:
    """Every way a dictionary word may be written in a name: the word and its inflected forms,
    folded, and their romanizations and Latin spellings. A form written with the word's own start
    is romanized with the word's own romanization of that start ("始めました" as "hajime" +
    "mashita", from "始める", "hajimeru"), which a script with no spelling here cannot give."""
    word = fold(entry.get("word", ""))
    keys = {word}
    forms, romanizations = [], []
    for form in entry.get("forms", []):
        tags = form.get("tags", [])
        text = form.get("form", "")
        if not text or "table-tags" in tags or "inflection-template" in tags or " " in text.strip() and len(text) > 40:
            continue
        (romanizations if "romanization" in tags else forms).append(fold(text))
    keys.update(forms)
    keys.update(romanizations)
    for romanized in (re.sub(r"[^a-z]", "", r) for r in romanizations):
        tail = latin(word[-1:]) if word else ""
        if not romanized or not tail or not romanized.endswith(tail):
            continue
        for form in forms:
            shared = len(os.path.commonprefix([word, form]))
            rest = word[shared:]
            if 0 < shared and latin(rest) and romanized.endswith(latin(rest)):
                keys.add(romanized[: len(romanized) - len(latin(rest))] + latin(form[shared:]))
    for sound in entry.get("sounds", []):
        for field in ("zh_pron", "roman", "other"):
            if isinstance(sound.get(field), str) and len(sound[field]) < 40:
                keys.add(fold(sound[field]))
    spelt = {latin(k) for k in keys}
    keys |= {re.sub(r"[^a-z0-9]", "", s) for s in spelt} | spelt
    return {k for k in keys if k}


def glosses_of(entry: dict) -> list[str]:
    """What a word means: the first gloss of each of its first senses, not the senses that only
    point at another word, and nothing for names and letters."""
    if entry.get("pos") in NOT_WORDS:
        return []
    senses = [s for s in entry.get("senses", [])
              if s.get("glosses") and not s.get("form_of") and not s.get("alt_of")
              and not POINTERS & set(s.get("tags", []))]
    return [s["glosses"][0] for s in senses[:5]]


def gloss_words(glosses: Iterable[str]) -> list[str]:
    words = []
    for gloss in glosses:
        gloss = re.sub(r"\([^)]*\)", " ", gloss.lower())
        words += [w for w in re.findall(r"[a-z]+", gloss) if w not in STOP and len(w) > 1]
    return words


def kaikki(language: str) -> Iterator[str]:
    name = LANGUAGES[language]
    url = URL.format(name=urllib.request.quote(name), file=urllib.request.quote(name.replace(" ", "")))
    with urllib.request.urlopen(url, timeout=120) as response:
        for line in response:
            yield line.decode("utf-8")


class SearchMeanings:
    def __init__(self, data_dir: Path, navidrome_db: Path, stream: Stream = kaikki,
                 clock: Callable[[], float] = time.time):
        self.dir = data_dir / "meanings"
        self.translations = data_dir / "song-translations"
        self.navidrome_db = navidrome_db
        self.stream = stream
        self.clock = clock
        self._lock = threading.Lock()
        self._answer: tuple[float, dict[str, list[str]]] | None = None

    # The library ---------------------------------------------------------------------------------

    def _library(self) -> tuple[list[tuple], list[tuple], list[tuple]]:
        with sqlite3.connect(f"file:{self.navidrome_db}?mode=ro", uri=True) as db:
            songs = db.execute("select id, title, artist, album, album_id, artist_id from media_file"
                               " where missing = 0").fetchall()
            albums = db.execute("select id, name from album").fetchall()
            artists = db.execute("select id, name from artist").fetchall()
        return songs, albums, artists

    def _sung_in(self) -> dict[str, str]:
        """Each song's lyrics language, where it is kept and is not English."""
        found = {}
        for path in self.translations.glob("*.json") if self.translations.exists() else []:
            try:
                language = json.loads(path.read_text(encoding="utf-8")).get("language")
            except (OSError, ValueError):
                continue
            if language in LANGUAGES:
                found[path.stem] = language
        return found

    def names(self) -> dict[str, tuple[set[str], set[str]]]:
        """Each name to look up: the ids it names and the languages it may be in."""
        songs, albums, artists = self._library()
        sung = self._sung_in()
        by_album: dict[str, set[str]] = {}
        by_artist: dict[str, set[str]] = {}
        for song_id, _, _, _, album_id, artist_id in songs:
            if song_id in sung:
                by_album.setdefault(album_id, set()).add(sung[song_id])
                by_artist.setdefault(artist_id, set()).add(sung[song_id])
        found: dict[str, tuple[set[str], set[str]]] = {}

        def add(item_id, name, languages):
            languages = (languages | languages_of(name or "")) & LANGUAGES.keys()
            if name and languages:
                ids, known = found.setdefault(name, (set(), set()))
                ids.add(item_id)
                known.update(languages)

        for song_id, title, *_ in songs:
            add(song_id, title, {sung[song_id]} if song_id in sung else set())
        for album_id, name in albums:
            add(album_id, name, by_album.get(album_id, set()))
        for artist_id, name in artists:
            add(artist_id, name, by_artist.get(artist_id, set()))
        return found

    # The dictionaries ----------------------------------------------------------------------------

    def _kept(self, language: str) -> dict:
        path = self.dir / f"{language}.json"
        if not path.exists():
            return {"asked": [], "found": {}, "downloaded": 0.0}
        return json.loads(path.read_text(encoding="utf-8"))

    def _keep(self, language: str, kept: dict) -> None:
        self.dir.mkdir(parents=True, exist_ok=True)
        path = self.dir / f"{language}.json"
        temporary = path.with_suffix(".json.new")
        temporary.write_text(json.dumps(kept, ensure_ascii=False), encoding="utf-8")
        temporary.replace(path)

    def english(self) -> frozenset[str]:
        """English words: those the dictionaries' glosses use often. A romanization a gloss
        mentions now and then ("yoru") is not one."""
        path = self.dir / "english.json"
        if not path.exists():
            return frozenset()
        return frozenset(w for w, n in self._english_counts().items() if n >= ENGLISH_AT_LEAST)

    def _english_counts(self) -> dict[str, int]:
        path = self.dir / "english.json"
        if not path.exists():
            return {}
        kept = json.loads(path.read_text(encoding="utf-8"))
        # Kept as a list before counts were: a fresh count then.
        return kept if isinstance(kept, dict) else {}

    def _keep_english(self, counts: dict[str, int]) -> None:
        self.dir.mkdir(parents=True, exist_ok=True)
        path = self.dir / "english.json"
        temporary = path.with_suffix(".json.new")
        temporary.write_text(json.dumps(counts), encoding="utf-8")
        temporary.replace(path)

    def _dictionary(self, language: str, kept: dict) -> Path:
        """The language's dictionary on disk, downloaded when it is not there or a month old.
        A fresh one is a fresh start: every word is looked up in it again."""
        path = self.dir / "dictionaries" / f"{language}.jsonl.gz"
        if path.exists() and self.clock() - kept.get("downloaded", 0.0) < REFRESH_AFTER:
            return path
        path.parent.mkdir(parents=True, exist_ok=True)
        partial = path.with_suffix(".part")
        with gzip.open(partial, "wt", encoding="utf-8", compresslevel=1) as out:
            for line in self.stream(language):
                out.write(line if line.endswith("\n") else line + "\n")
        partial.replace(path)
        kept.update(asked=[], found={}, downloaded=self.clock())
        return path

    def look_up(self) -> int:
        """Looks up the library's words not yet looked up in each language's dictionary, keeping
        the glosses of those it holds. Returns how many words were looked up."""
        counts = self._english_counts()
        english = frozenset(w for w, n in counts.items() if n >= ENGLISH_AT_LEAST)
        wanted: dict[str, set[str]] = {}
        for name, (_, languages) in self.names().items():
            for language in languages:
                wanted.setdefault(language, set()).update(pieces(name, english))
        asked = 0
        # The languages most of the library is in first: a first download takes hours.
        for language, words in sorted(wanted.items(), key=lambda item: (-len(item[1]), item[0])):
            kept = self._kept(language)
            started = self.clock()
            try:
                dictionary = self._dictionary(language, kept)
            except Exception as error:  # noqa: BLE001 -- the next pass tries again
                log.warning("search meanings: the %s dictionary was not downloaded: %s", language, error)
                continue
            new = words - set(kept["asked"])
            if not new:
                continue
            found = kept["found"]
            try:
                with gzip.open(dictionary, "rt", encoding="utf-8") as lines:
                    for line in lines:
                        entry = json.loads(line)
                        glosses = glosses_of(entry)
                        if not glosses:
                            continue
                        for w in gloss_words(glosses):
                            if len(w) > 2:
                                counts[w] = counts.get(w, 0) + 1
                        for key in entry_keys(entry) & new:
                            known = found.setdefault(key, [])
                            known += [g for g in glosses if g not in known][: GLOSSES_PER_KEY - len(known)]
            except Exception as error:  # noqa: BLE001 -- the next pass tries again
                log.warning("search meanings: the %s dictionary was not read: %s", language, error)
                continue
            kept["asked"] = sorted(set(kept["asked"]) | new)
            self._keep(language, kept)
            self._keep_english(counts)
            asked += len(new)
            log.info("search meanings: %d %s words looked up in %.0f s, %d known", len(new), language,
                     self.clock() - started, len(found))
        with self._lock:
            self._answer = None
        return asked

    # The meanings --------------------------------------------------------------------------------

    def meaning(self, name: str, languages: set[str], found: dict[str, dict[str, list[str]]],
                english: frozenset[str] = frozenset()) -> list[str]:
        """The English words a name means, first senses first, from the dictionaries of the
        languages it may be in. Their inflections are the apps' to match ("loving" for "love")."""
        glosses: list[str] = []
        for language in sorted(languages):
            known = found.get(language, {})
            whole = phrases(name) + words_of(name) + latin(fold(name)).split()
            for word in whole:
                glosses += known.get(word, [])
            for run in runs(name, english):
                glosses += known[run] if run in known else self._split(run, known)
        words: list[str] = []
        for word in gloss_words(glosses):
            if word not in words:
                words.append(word)
        return words[:WORDS_PER_NAME]

    @staticmethod
    def _split(run: str, known: dict[str, list[str]]) -> list[str]:
        """The glosses of words run together, split into the longest known words. In a script
        without spaces a letter not part of a known word is passed over; a word in Latin letters
        is split only into known pieces that make it up whole, or not at all, and only its pieces of
        three letters or more count: shorter ones are syllables that mean anything ("no" joins
        "soyokaze" and "minato" but means nothing here)."""
        latin_word = run.isascii()
        least = 3 if latin_word else 1
        best: list[tuple[float, int, str] | None] = [None] * (len(run) + 1)
        best[0] = (0.0, 0, "")
        for i in range(1, len(run) + 1):
            for j in range(max(0, i - LONGEST_PIECE), i):
                if best[j] is None:
                    continue
                piece = run[j:i]
                if piece in known and (len(piece) >= 2 or not latin_word):
                    score = best[j][0] + len(piece) ** 2
                elif latin_word:
                    continue
                else:
                    score = best[j][0] - 1.0
                if best[i] is None or score > best[i][0]:
                    best[i] = (score, j, piece)
        glosses, i = [], len(run)
        while i > 0 and best[i] is not None:
            _, j, piece = best[i]
            glosses += known.get(piece, []) if len(piece) >= least else []
            i = j
        # A word in Latin letters can split two ways as well ("guren-ge", "gu-renge"): its long
        # known pieces count wherever they are.
        if latin_word:
            for i in range(len(run)):
                for j in range(i + 5, min(len(run), i + LONGEST_PIECE) + 1):
                    glosses += [g for g in known.get(run[i:j], []) if g not in glosses]
        return glosses

    def by_id(self) -> dict[str, list[str]]:
        """What each song, album and artist means, by id: one alias of its meaning's words."""
        found = {language: self._kept(language)["found"] for language in LANGUAGES
                 if (self.dir / f"{language}.json").exists()}
        english = self.english()
        answer: dict[str, list[str]] = {}
        for name, (ids, languages) in self.names().items():
            words = self.meaning(name, languages, found, english)
            if words:
                for item in ids:
                    answer[item] = [" ".join(words)]
        return answer

    def answer(self) -> dict[str, list[str]]:
        with self._lock:
            kept = self._answer
        if kept and self.clock() - kept[0] < ANSWER_FOR:
            return kept[1]
        found = self.by_id()
        with self._lock:
            self._answer = (self.clock(), found)
        return found

    def run_forever(self, every: float = 6 * 3600.0, first: float = 300.0) -> None:
        """Looks up new words a few minutes after start and every few hours after."""
        time.sleep(first)
        while True:
            try:
                self.look_up()
            except Exception as error:  # noqa: BLE001 -- the next pass tries again
                log.warning("search meanings: %s", error)
            time.sleep(every)
