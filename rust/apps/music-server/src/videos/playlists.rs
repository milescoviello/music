use std::collections::{BTreeMap, HashMap};
use std::fmt::Write;
use std::sync::LazyLock;

use regex::Regex;

use crate::names::pattern;

/// YouTube has nothing taller in H.264, and not every phone can decode its VP9 and AV1.
pub const TALLEST: u32 = 1080;
/// Where a player starts: a picture in a second or two, and up to 1080p within a few segments.
const FIRST: u32 = 720;

static ATTRIBUTE: LazyLock<Regex> = LazyLock::new(|| pattern(r#"([A-Z0-9-]+)=("[^"]*"|[^,]*)"#));
static AUDIO_CODEC: LazyLock<Regex> = LazyLock::new(|| pattern(r#",mp4a[^"]*""#));
static ITAG: LazyLock<Regex> = LazyLock::new(|| pattern(r"/itag/(\d+)(?:/|$)"));

#[derive(Debug, Clone, PartialEq)]
pub struct Segment {
    offset: u64,
    size: u64,
    seconds: f64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Index {
    header: u64,
    segments: Vec<Segment>,
}

struct Bytes<'a>(&'a [u8]);

impl Bytes<'_> {
    fn number<const N: usize>(&mut self) -> Option<u64> {
        let (number, rest) = self.0.split_first_chunk::<N>()?;
        self.0 = rest;
        Some(number.iter().fold(0, |total, byte| total << 8 | u64::from(*byte)))
    }
}

impl Index {
    pub fn read(data: &[u8]) -> Option<Index> {
        let mut at = 0_usize;
        loop {
            let mut head = Bytes(data.get(at..)?);
            let mut size = head.number::<4>()?;
            let kind = head.number::<4>()? as u32;
            let mut header = 8;
            if size == 1 {
                size = head.number::<8>()?;
                header = 16;
            }
            if size < header {
                return None;
            }
            let end = at + size as usize;
            if kind != u32::from_be_bytes(*b"sidx") {
                at = end;
                continue;
            }
            return Index::boxed(Bytes(data.get(at + header as usize..end)?), at as u64, end as u64);
        }
    }

    fn boxed(mut body: Bytes, header: u64, end: u64) -> Option<Index> {
        let version = body.number::<1>()?;
        body.number::<3>()?;
        body.number::<4>()?;
        let timescale = body.number::<4>().filter(|timescale| *timescale > 0)? as f64;
        let first = if version == 0 {
            body.number::<4>()?;
            body.number::<4>()?
        } else {
            body.number::<8>()?;
            body.number::<8>()?
        };
        body.number::<2>()?;
        let count = body.number::<2>()?;
        let mut offset = end + first;
        let mut segments = Vec::with_capacity(count as usize);
        for _ in 0..count {
            let size = body.number::<4>()? & 0x7fff_ffff;
            let seconds = body.number::<4>()? as f64 / timescale;
            body.number::<4>()?;
            segments.push(Segment { offset, size, seconds });
            offset += size;
        }
        (!segments.is_empty()).then_some(Index { header, segments })
    }

    pub fn peak(&self) -> f64 {
        let rates = self.segments.iter().filter(|segment| segment.seconds > 0.0);
        rates
            .map(|segment| segment.size as f64 * 8.0 / segment.seconds)
            .fold(0.0, f64::max)
    }

    pub fn playlist(&self, address: &str) -> String {
        let longest = self
            .segments
            .iter()
            .map(|segment| segment.seconds)
            .fold(1.0, f64::max)
            .ceil();
        let mut text = format!(
            "#EXTM3U\n#EXT-X-VERSION:7\n#EXT-X-TARGETDURATION:{longest}\n#EXT-X-MEDIA-SEQUENCE:0\n\
             #EXT-X-PLAYLIST-TYPE:VOD\n#EXT-X-INDEPENDENT-SEGMENTS\n\
             #EXT-X-MAP:URI=\"{address}\",BYTERANGE=\"{}@0\"\n",
            self.header
        );
        for Segment { offset, size, seconds } in &self.segments {
            _ = writeln!(
                text,
                "#EXTINF:{seconds:.5},\n#EXT-X-BYTERANGE:{size}@{offset}\n{address}"
            );
        }
        text + "#EXT-X-ENDLIST\n"
    }
}

pub struct Variant {
    pub itag: String,
    pub codec: String,
    pub width: u32,
    pub height: u32,
    pub rate: f64,
    pub peak: f64,
    pub average: f64,
}

pub fn of_streams(videos: &[Variant], audio: &Variant, suffix: &str) -> String {
    let mut text = format!(
        "#EXTM3U\n#EXT-X-VERSION:7\n#EXT-X-INDEPENDENT-SEGMENTS\n\
         #EXT-X-MEDIA:TYPE=AUDIO,GROUP-ID=\"audio\",NAME=\"Audio\",DEFAULT=YES,AUTOSELECT=YES,CHANNELS=\"2\",\
         URI=\"{}.m3u8{suffix}\"\n",
        audio.itag
    );
    for video in videos {
        let peak = (video.peak + audio.peak) as u64;
        let average = (video.average + audio.average) as u64;
        _ = writeln!(
            text,
            "#EXT-X-STREAM-INF:BANDWIDTH={peak},AVERAGE-BANDWIDTH={average},CODECS=\"{},{}\",RESOLUTION={}x{},\
             FRAME-RATE={:.3},AUDIO=\"audio\"\n{}.m3u8{suffix}",
            video.codec, audio.codec, video.width, video.height, video.rate, video.itag
        );
    }
    text
}

/// What YouTube calls 1080p is 1920 wide whatever its shape: 788 tall for a widescreen film, and 1920
/// for a phone's video.
pub fn tier(itag: &str, width: u32, height: u32) -> u32 {
    match itag {
        "269" | "160" => 144,
        "229" | "133" => 240,
        "230" | "134" => 360,
        "231" | "135" => 480,
        "232" | "136" | "298" | "311" => 720,
        "270" | "137" | "299" | "312" => 1080,
        _ => {
            let (short, long) = (width.min(height), width.max(height));
            [144, 240, 360, 480, 720, 1080, 1440, 2160]
                .into_iter()
                .find(|named| short <= *named && long * 9 <= named * 16 + 18)
                .unwrap_or(4320)
        }
    }
}

pub fn nearest(tiers: impl IntoIterator<Item = u32>, height: Option<u32>) -> Vec<u32> {
    let mut tiers: Vec<u32> = tiers.into_iter().collect();
    tiers.sort_unstable_by(|a, b| b.cmp(a));
    let Some(height) = height else {
        return tiers;
    };
    let one = tiers.iter().find(|tier| **tier <= height).or(tiers.last());
    one.copied().into_iter().collect()
}

type Attributes = HashMap<String, String>;

fn attributes(line: &str) -> Attributes {
    let (_, list) = line.split_once(':').unwrap_or(("", ""));
    let pairs = ATTRIBUTE.captures_iter(list);
    pairs
        .map(|pair| (pair[1].to_string(), pair[2].trim_matches('"').to_string()))
        .collect()
}

fn itag(address: &str) -> Option<String> {
    ITAG.captures(address).map(|found| found[1].to_string())
}

#[derive(Debug, Clone)]
pub struct Master {
    pub playlist: String,
    pub media: Vec<(String, String)>,
    pub tallest: String,
    pub width: u32,
    pub height: u32,
    pub audio: String,
}

struct Choice<'a> {
    attributes: &'a Attributes,
    address: &'a str,
    width: u32,
    height: u32,
    bandwidth: u64,
}

fn size(attributes: &Attributes) -> Option<(u32, u32)> {
    let (width, height) = attributes.get("RESOLUTION")?.split_once('x')?;
    Some((width.parse().ok()?, height.parse().ok()?)).filter(|(_, height)| *height > 0)
}

fn h264<'a>(
    variants: &'a [(Attributes, &'a str)],
    audio: &HashMap<String, String>,
    codec: &str,
) -> BTreeMap<u32, Choice<'a>> {
    let mut found: BTreeMap<u32, Choice> = BTreeMap::new();
    for (attributes, address) in variants {
        let text = |name: &str| attributes.get(name).map_or("", String::as_str);
        let Some((width, height)) = size(attributes) else {
            continue;
        };
        let named = tier(&itag(address).unwrap_or_default(), width, height);
        let is_playable = text("CODECS").starts_with("avc1") && text("CODECS").contains(codec) && named <= TALLEST;
        if !is_playable || !audio.contains_key(text("AUDIO")) || address.is_empty() || address.starts_with('#') {
            continue;
        }
        let bandwidth = text("BANDWIDTH").parse().unwrap_or(0);
        if found.get(&named).is_none_or(|other| bandwidth > other.bandwidth) {
            let choice = Choice {
                attributes,
                address,
                width,
                height,
                bandwidth,
            };
            found.insert(named, choice);
        }
    }
    found
}

/// YouTube's own HLS, cut to what every iPhone plays, H.264 with the better of its two AACs, and
/// pointed at the relay.
pub fn master(text: &str, suffix: &str, height: Option<u32>) -> Option<Master> {
    let lines: Vec<&str> = text.lines().collect();
    let mut audio: HashMap<String, String> = HashMap::new();
    let mut variants: Vec<(Attributes, &str)> = Vec::new();
    for (at, line) in lines.iter().enumerate() {
        if line.starts_with("#EXT-X-MEDIA:") {
            let found = attributes(line);
            if let (Some("AUDIO"), Some(address)) = (found.get("TYPE").map(String::as_str), found.get("URI")) {
                let group = found.get("GROUP-ID").cloned().unwrap_or_default();
                audio.entry(group).or_insert_with(|| address.clone());
            }
        } else if line.starts_with("#EXT-X-STREAM-INF:")
            && let Some(address) = lines.get(at + 1)
        {
            variants.push((attributes(line), address.trim()));
        }
    }
    let chosen = ["mp4a.40.2", "mp4a.40.5"]
        .into_iter()
        .map(|codec| h264(&variants, &audio, codec))
        .find(|found| !found.is_empty())?;
    let tiers = nearest(chosen.keys().copied(), height);
    let tallest = &chosen[tiers.first()?];
    let from = &audio[&tallest.attributes["AUDIO"]];
    let audio_itag = itag(from).unwrap_or_else(|| "0".into());
    let mut media = vec![(audio_itag.clone(), from.clone())];
    let mut playlist = format!(
        "#EXTM3U\n#EXT-X-INDEPENDENT-SEGMENTS\n\
         #EXT-X-MEDIA:TYPE=AUDIO,GROUP-ID=\"audio\",NAME=\"Audio\",DEFAULT=YES,AUTOSELECT=YES,CHANNELS=\"2\",\
         URI=\"h{audio_itag}.m3u8{suffix}\"\n"
    );
    let mut order = tiers.clone();
    order.sort_by_key(|tier| *tier != FIRST);
    for named in order {
        let choice = &chosen[&named];
        let video_itag = itag(choice.address).unwrap_or_else(|| named.to_string());
        let rate = choice.attributes.get("FRAME-RATE").filter(|rate| !rate.is_empty());
        let rate = rate.map_or_else(String::new, |rate| format!(",FRAME-RATE={rate}"));
        _ = writeln!(
            playlist,
            "#EXT-X-STREAM-INF:BANDWIDTH={},CODECS=\"{}\",RESOLUTION={}x{}{rate},AUDIO=\"audio\"\n\
             h{video_itag}.m3u8{suffix}",
            choice.bandwidth, choice.attributes["CODECS"], choice.width, choice.height
        );
        media.push((video_itag, choice.address.to_string()));
    }
    Some(Master {
        playlist,
        media,
        tallest: itag(tallest.address).unwrap_or_else(|| tiers[0].to_string()),
        width: tallest.width,
        height: tallest.height,
        audio: audio_itag,
    })
}

/// A player takes an audio codec with no track of its own for sound inside the video, so the codec goes too.
pub fn picture_only(playlist: &str) -> String {
    let mut text = String::with_capacity(playlist.len());
    for line in playlist.lines().filter(|line| !line.starts_with("#EXT-X-MEDIA:")) {
        let line = AUDIO_CODEC.replace(line, "\"");
        text += &line.replace(",AUDIO=\"audio\"", "");
        text.push('\n');
    }
    text
}

fn joined(base: &str, address: &str) -> String {
    if address.contains("://") {
        return address.to_string();
    }
    let host = base
        .find("://")
        .and_then(|at| base[at + 3..].find('/').map(|slash| at + 3 + slash));
    let root = if address.starts_with('/') {
        host
    } else {
        base.rfind('/').map(|at| at + 1)
    };
    format!("{}{address}", &base[..root.unwrap_or(base.len())])
}

fn extension(address: &str) -> &'static str {
    let path = address.split(['?', '#']).next().unwrap_or("");
    [".ts", ".mp4", ".m4s", ".aac"]
        .into_iter()
        .find(|kind| path.ends_with(kind))
        .unwrap_or(".ts")
}

pub fn media(text: &str, base: &str, itag: &str, suffix: &str) -> (String, Vec<String>) {
    let mut segments: Vec<String> = Vec::new();
    let mut out = String::with_capacity(text.len());
    for line in text.lines().map(str::trim) {
        let mut here = |address: &str| {
            let from = joined(base, address);
            let name = format!("h{itag}/{}{}{suffix}", segments.len(), extension(&from));
            segments.push(from);
            name
        };
        let map = line
            .strip_prefix("#EXT-X-MAP:")
            .and_then(|_| attributes(line).remove("URI"));
        let line = match map {
            Some(address) => line.replace(&format!("URI=\"{address}\""), &format!("URI=\"{}\"", here(&address))),
            None if !line.is_empty() && !line.starts_with('#') => here(line),
            None => line.to_string(),
        };
        out.push_str(&line);
        out.push('\n');
    }
    (out, segments)
}

#[cfg(test)]
mod tests {
    use super::*;

    const HLS: &str = r#"#EXTM3U
#EXT-X-INDEPENDENT-SEGMENTS
#EXT-X-MEDIA:URI="https://manifest.example/id/x/itag/233/file/index.m3u8",TYPE=AUDIO,GROUP-ID="233",NAME="Default"
#EXT-X-MEDIA:URI="https://manifest.example/id/x/itag/234/file/index.m3u8",TYPE=AUDIO,GROUP-ID="234",NAME="Default"
#EXT-X-STREAM-INF:BANDWIDTH=309585,CODECS="avc1.4D4015,mp4a.40.5",RESOLUTION=426x240,FRAME-RATE=25,YT-EXT-LOUDNESS=-17.250,AUDIO="233"
https://manifest.example/id/x/itag/229/file/index.m3u8
#EXT-X-STREAM-INF:BANDWIDTH=394219,CODECS="avc1.4D4015,mp4a.40.2",RESOLUTION=426x240,FRAME-RATE=25,AUDIO="234"
https://manifest.example/id/x/itag/229/a/file/index.m3u8
#EXT-X-STREAM-INF:BANDWIDTH=1773415,CODECS="avc1.4D401F,mp4a.40.2",RESOLUTION=1280x720,FRAME-RATE=25,AUDIO="234"
https://manifest.example/id/x/itag/232/file/index.m3u8
#EXT-X-STREAM-INF:BANDWIDTH=4515084,CODECS="avc1.640028,mp4a.40.2",RESOLUTION=1920x1080,FRAME-RATE=25,AUDIO="234"
https://manifest.example/id/x/itag/270/file/index.m3u8
#EXT-X-STREAM-INF:BANDWIDTH=4757620,CODECS="vp09.00.40.08,mp4a.40.2",RESOLUTION=1920x1080,FRAME-RATE=25,AUDIO="234"
https://manifest.example/id/x/itag/616/file/index.m3u8
"#;

    fn addresses(playlist: &str) -> Vec<&str> {
        playlist.lines().filter(|line| !line.starts_with('#')).collect()
    }

    #[test]
    fn a_master_keeps_h264_with_the_better_audio_720p_first() {
        let master = master(HLS, "?token=t", None).unwrap();
        assert_eq!(
            addresses(&master.playlist),
            ["h232.m3u8?token=t", "h270.m3u8?token=t", "h229.m3u8?token=t"]
        );
        assert!(master.playlist.contains(r#"URI="h234.m3u8?token=t""#));
        assert!(
            !["vp09", "mp4a.40.5", "YT-EXT"]
                .iter()
                .any(|word| master.playlist.contains(word))
        );
        assert_eq!(
            (master.tallest.as_str(), master.width, master.height),
            ("270", 1920, 1080)
        );
        assert_eq!((master.audio.as_str(), master.media[1].0.as_str()), ("234", "232"));
    }

    #[test]
    fn a_picture_alone_names_no_sound() {
        let whole = master(HLS, "?token=t", None).unwrap().playlist;
        let picture = picture_only(&whole);
        assert_eq!(addresses(&picture), addresses(&whole));
        assert!(!["AUDIO", "mp4a", "h234"].iter().any(|word| picture.contains(word)));
        assert!(picture.contains("CODECS=\"avc1.4D401F\",RESOLUTION=1280x720"));
    }

    #[test]
    fn a_chosen_quality_is_that_one_or_the_nearest_under_it() {
        let only = |text: &str, height: u32| {
            let master = master(text, "", Some(height)).unwrap();
            addresses(&master.playlist).join(" ")
        };
        assert_eq!(only(HLS, 720), "h232.m3u8");
        assert_eq!(only(HLS, 480), "h229.m3u8");
        assert_eq!(only(HLS, 144), "h229.m3u8");
        let wide = HLS.replace("1920x1080", "1920x788").replace("1280x720", "1280x526");
        assert_eq!(only(&wide, 720), "h232.m3u8");
        assert_eq!(master(&wide, "", None).unwrap().height, 788);
        assert_eq!(
            (tier("", 1080, 1920), tier("", 640, 272), tier("", 9000, 9000)),
            (1080, 360, 4320)
        );
        let other: String = HLS
            .lines()
            .filter(|line| !line.contains("avc1"))
            .map(|line| format!("{line}\n"))
            .collect();
        assert!(master(&other, "", None).is_none());
    }

    #[test]
    fn every_segment_is_pointed_here() {
        let text = "#EXTM3U\n#EXT-X-MAP:URI=\"init.mp4\"\n#EXTINF:6.44,\nhttps://a.example/sq/0/seg.ts\n#EXTINF:6.08,\n\
            /sq/1/seg.m4s?x=1\n#EXT-X-ENDLIST\n";
        let (playlist, segments) = media(text, "https://manifest.example/a/index.m3u8", "270", "?token=t");
        assert_eq!(addresses(&playlist), ["h270/1.ts?token=t", "h270/2.m4s?token=t"]);
        assert!(playlist.contains("#EXT-X-MAP:URI=\"h270/0.mp4?token=t\"\n#EXTINF:6.44,"));
        assert_eq!(
            segments,
            [
                "https://manifest.example/a/init.mp4",
                "https://a.example/sq/0/seg.ts",
                "https://manifest.example/sq/1/seg.m4s?x=1"
            ]
        );
    }

    fn fragmented(segments: &[(u32, u32)]) -> (Vec<u8>, usize) {
        let mut file = [
            &16_u32.to_be_bytes()[..],
            b"ftypdash\0\0\0\0",
            &48_u32.to_be_bytes(),
            b"moov",
            &[0; 40],
        ]
        .concat();
        let header = file.len();
        let mut body = [0_u32, 1, 1000, 0, 0].map(u32::to_be_bytes).concat();
        body.extend((segments.len() as u32).to_be_bytes());
        for (size, milliseconds) in segments {
            body.extend([*size, *milliseconds, 0x9000_0000].map(u32::to_be_bytes).concat());
        }
        file.extend((body.len() as u32 + 8).to_be_bytes());
        file.extend(b"sidx");
        file.extend(body);
        (file, header)
    }

    #[test]
    fn a_fragmented_file_is_played_by_its_own_index() {
        let (mut file, header) = fragmented(&[(1000, 5000), (2000, 7500)]);
        assert_eq!(Index::read(&file[..file.len() - 2]), None);
        let end = file.len();
        file.extend([0; 64]);
        let index = Index::read(&file).unwrap();
        assert_eq!(
            (index.header, index.segments[1].offset),
            (header as u64, end as u64 + 1000)
        );
        assert!((index.peak() - 2000.0 * 8.0 / 7.5).abs() < 1e-6);
        let playlist = index.playlist("137.mp4");
        assert!(playlist.contains(&format!("#EXT-X-MAP:URI=\"137.mp4\",BYTERANGE=\"{header}@0\"")));
        assert!(playlist.contains("#EXT-X-TARGETDURATION:8\n"));
        assert!(playlist.contains(&format!(
            "#EXTINF:7.50000,\n#EXT-X-BYTERANGE:2000@{}\n137.mp4\n",
            end + 1000
        )));
        assert!(playlist.ends_with("#EXT-X-ENDLIST\n"));
    }

    #[test]
    fn separate_streams_are_named_with_their_codecs() {
        let stream = |itag: &str, codec: &str, peak: f64| Variant {
            itag: itag.into(),
            codec: codec.into(),
            width: 1920,
            height: 1080,
            rate: 24.0,
            peak,
            average: peak / 2.0,
        };
        let (video, audio) = (stream("137", "avc1.640028", 2e6), stream("140", "mp4a.40.2", 1.3e5));
        let text = of_streams(&[video], &audio, "?token=t");
        assert!(text.contains("URI=\"140.m3u8?token=t\"") && text.contains("BANDWIDTH=2130000,"));
        assert!(text.contains("CODECS=\"avc1.640028,mp4a.40.2\",RESOLUTION=1920x1080,FRAME-RATE=24.000"));
        assert!(text.ends_with("137.m3u8?token=t\n"));
    }
}
