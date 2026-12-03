import Foundation
import Testing
@testable import MusicLogic

struct LyricsLanguageTests {
    @Test func serverTagsBecomeTwoLetterCodes() {
        #expect(LyricsLanguage.code(fromTag: "jpn") == "ja")
        #expect(LyricsLanguage.code(fromTag: "ENG") == "en")
        #expect(LyricsLanguage.code(fromTag: "en-US") == "en")
        #expect(LyricsLanguage.code(fromTag: "ko") == "ko")
        #expect(LyricsLanguage.code(fromTag: "chi") == "zh")
        #expect(LyricsLanguage.code(fromTag: "ger") == "de")
    }

    @Test func anUnknownTagIsNoLanguage() {
        #expect(LyricsLanguage.code(fromTag: "xxx") == nil)
        #expect(LyricsLanguage.code(fromTag: "und") == nil)
        #expect(LyricsLanguage.code(fromTag: "") == nil)
        #expect(LyricsLanguage.code(fromTag: nil) == nil)
    }

    @Test func englishIsEnglishWhateverTheRegion() {
        #expect(LyricsLanguage.isEnglish("en"))
        #expect(LyricsLanguage.isEnglish("en-GB"))
        #expect(!LyricsLanguage.isEnglish("ja"))
        #expect(!LyricsLanguage.isEnglish(nil))
    }

    @Test func kanaSettlesItAsJapanese() {
        // A recognizer can take kanji-heavy lines for Chinese; one kana is enough to know.
        let lines = ["夜と雨", "△と○と罪と"]
        #expect(LyricsLanguage.resolve(lines: lines, tag: "eng", detected: "zh-Hans") == "ja")
    }

    @Test func aStrayKanaDoesNotMakeChineseJapanese() {
        let lines = ["我の城市", "今天下雨了", "我们在河边走"]
        #expect(LyricsLanguage.resolve(lines: lines, tag: nil, detected: "zh-Hans") == "zh-Hans")
    }

    @Test func hangulSettlesItAsKorean() {
        #expect(LyricsLanguage.resolve(lines: ["사랑해", "I love you"], tag: nil, detected: "en") == "ko")
    }

    @Test func otherwiseTheRecognizerThenTheTag() {
        #expect(LyricsLanguage.resolve(lines: ["你好"], tag: "jpn", detected: "zh-Hans") == "zh-Hans")
        #expect(LyricsLanguage.resolve(lines: ["Hola"], tag: "spa", detected: nil) == "es")
        #expect(LyricsLanguage.resolve(lines: ["Hola"], tag: "xxx", detected: nil) == nil)
    }

    @Test func theEnglishChorusOfAJapaneseSongIsLeftAlone() {
        let lines = ["川の向こうで待ってる", "We walk until morning", "", "♪", "また明日ね"]
        #expect(LyricsLanguage.linesToTranslate(lines) == [0, 4])
    }

    @Test func everyLineWithWordsIsTranslatedFromALatinScript() {
        let lines = ["Te quiero", "", "♪ ♪", "We walk until morning", "Siempre"]
        #expect(LyricsLanguage.linesToTranslate(lines) == [0, 3, 4])
    }

    @Test func aStrayWordInAnotherScriptDoesNotNarrowIt() {
        // Mostly Spanish with one word of Japanese: the Spanish still needs translating.
        let lines = ["Te quiero mucho, mi amor", "Arigato ありがとう", "Siempre conmigo"]
        #expect(LyricsLanguage.linesToTranslate(lines) == [0, 1, 2])
        #expect(LyricsLanguage.resolve(lines: lines, tag: nil, detected: "es") == "es")
    }

    @Test func cyrillicLettersTellTheLanguage() {
        // Ukrainian: і, ї and є.
        #expect(LyricsLanguage.guess(["Ранок у місті, і сонце над рікою", "Ми йдемо додому, бо їсти хочеться"]) == "uk")
        // Russian: ы and э.
        #expect(LyricsLanguage.guess(["Мы будем жить, и это наша песня", "Ты знаешь, что я здесь"]) == "ru")
        // Bulgarian: ъ as a vowel, and no ы or э.
        #expect(LyricsLanguage.guess(["Къде си ти, сърце мое, кажи ми път", "Във тъмнината съм сам"]) == "bg")
    }

    @Test func noGuessWithoutEnoughCyrillic() {
        #expect(LyricsLanguage.guess(["Good morning to the quiet street"]) == nil)
        #expect(LyricsLanguage.guess(["Да"]) == nil)
    }

    private let romaji = [
        "kimi no koe ga kikoeru yoru ni",
        "boku wa mada koko de matteiru",
        "sora wo miagete hoshi wo kazoeta",
        "ashita mo kitto hashitte yuku",
        "tooi machi no akari ga yureru",
        "namida wa kaze ni kiete itta",
    ]

    @Test func japaneseInLatinLettersIsToldByItsSyllables() {
        // A recognizer takes it for some other language; the desktop had nothing at all.
        #expect(LyricsLanguage.resolve(lines: romaji, tag: "xxx", detected: "es") == "ja")
        #expect(LyricsLanguage.resolve(lines: romaji, tag: nil, detected: nil) == "ja")
        // An English chorus between the verses still leaves it Japanese.
        let chorus = ["We walk until the morning comes", "Hold on, hold on"]
        #expect(LyricsLanguage.looksRomanizedJapanese(romaji + chorus + romaji.prefix(2)))
    }

    @Test func otherLatinLettersAreNotTakenForIt() {
        let english = [
            "We walk until the morning comes", "Hold on to the light inside your eyes",
            "Every night I call your name", "And the city sleeps without a sound",
        ]
        #expect(!LyricsLanguage.looksRomanizedJapanese(english))
        let spanish = [
            "Te quiero mucho, mi amor", "Siempre conmigo en la noche oscura",
            "No me dejes solo aqui", "Bailamos hasta el amanecer, corazon",
        ]
        #expect(!LyricsLanguage.looksRomanizedJapanese(spanish))
        // Open syllables too, but none of the consonants those syllables need.
        let open = ["e ku mau mau ka makani o ka aina", "ua mau ke ea o ka aina i ka pono",
                    "he mele no ka lani a me ka moana", "e hoi mai e hoi mai i ka home"]
        #expect(!LyricsLanguage.looksRomanizedJapanese(open))
        // Too few words to tell.
        #expect(!LyricsLanguage.looksRomanizedJapanese(["kimi no koe ga kikoeru"]))
    }

    @Test func romajiWordsBreakIntoKanaSyllables() {
        for word in ["kikoeru", "matteiru", "hashitte", "shinjitsu", "konnichiwa", "kyou", "matcha", "fuudo", "n"] {
            #expect(LyricsLanguage.isRomajiSyllables(Substring(word)), "\(word)")
        }
        for word in ["the", "walk", "baby", "strong", "cinta", "lani"] {
            #expect(!LyricsLanguage.isRomajiSyllables(Substring(word)), "\(word)")
        }
    }
}
