//! Songs and pictures as bytes: `stream` (the file, or a conversion), `download` (the file) and
//! `getCoverArt`.
//!
//! A song is sent as it is unless a format, or a bitrate under its own, is asked for; then
//! ffmpeg converts it with the database's `transcoding` profile for that format (`%s` the
//! file, `%b` the bitrate, `%t` where to start). A whole conversion from the start is kept, so
//! the next request for it is a file with ranges.
//!
//! A picture is found from its cover id (`mf-`, `al-`, `ar-`, `pl-`, `dc-`, or a bare id): the
//! artwork already kept under its hash, else the source `item_artwork` names (the picture in
//! the audio file, or an image file beside it), else the album's. With `size`, ffmpeg scales
//! it to fit a square that size, kept for the next time.

use std::path::{Path, PathBuf};
use std::process::Command;

use rusqlite::types::Value as Sql;
use sha2::{Digest, Sha256};

use crate::catalogue::{Context, Query};
use crate::database::Record;
use crate::envelope::SubsonicError;
use crate::shapes::content_type;

pub const DEFAULT_FORMAT: &str = "mp3";
pub const LARGEST_COVER: i64 = 3000;

/// What to send for a media request.
#[derive(Debug, Clone, PartialEq)]
pub enum Media {
    /// A file, with ranges; `download` names it for saving.
    File {
        path: PathBuf,
        content_type: String,
        download: Option<String>,
    },
    /// ffmpeg's output as it comes; kept at `keep` once whole, when it starts at the start.
    Convert {
        argv: Vec<String>,
        keep: Option<PathBuf>,
        content_type: String,
    },
}

pub fn format_type(format: &str) -> &'static str {
    match format {
        "mp3" => "audio/mpeg",
        "opus" | "ogg" => "audio/ogg",
        "aac" => "audio/aac",
        "flac" => "audio/flac",
        "m4a" => "audio/mp4",
        _ => "application/octet-stream",
    }
}

/// A song row's file here.
pub fn song_path(context: &Context, row: &Record) -> Option<PathBuf> {
    let root = context
        .rows(
            "select path from library where id = ?",
            &[Sql::Integer(row.int("library_id"))],
        )
        .ok()?
        .first()
        .map(|r| r.text("path"))
        .unwrap_or_default();
    let stored = if root.is_empty() {
        row.text("path")
    } else {
        format!("{}/{}", root.trim_end_matches('/'), row.text("path"))
    };
    context.state.config.local_path(&stored)
}

fn existing_file(context: &Context, row: &Record) -> Result<PathBuf, SubsonicError> {
    song_path(context, row)
        .filter(|path| path.exists())
        .ok_or_else(|| SubsonicError::new(70, "The song's file is not there"))
}

pub fn download(context: &Context) -> Result<Media, SubsonicError> {
    let song = context.song_row(&context.query.required("id")?)?;
    let path = existing_file(context, &song)?;
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned());
    Ok(Media::File {
        path,
        content_type: content_type(&song.text("suffix")).into(),
        download: name,
    })
}

/// The format and bitrate to convert to, or None to send the file as it is.
pub fn conversion(song: &Record, query: &Query) -> Result<Option<(String, i64)>, SubsonicError> {
    let asked = query.get("format").unwrap_or("").to_lowercase();
    let ceiling = query.number("maxBitRate", 0, 0, 100_000)?;
    let own = song.int("bit_rate");
    if asked == "raw" {
        return Ok(None);
    }
    let fits = ceiling == 0 || ceiling >= own;
    if asked.is_empty() {
        return Ok(if fits {
            None
        } else {
            Some((DEFAULT_FORMAT.into(), ceiling))
        });
    }
    if asked == song.text("suffix").to_lowercase() && fits {
        return Ok(None);
    }
    Ok(Some((asked, ceiling)))
}

/// A profile's command with the file, the bitrate and the start filled in.
pub fn command(profile: &str, default_rate: i64, path: &Path, bitrate: i64, offset: i64) -> Vec<String> {
    let rate = if bitrate > 0 { bitrate } else { default_rate };
    profile
        .split_whitespace()
        .map(|word| {
            if word == "%s" {
                path.to_string_lossy().into_owned()
            } else {
                word.replace("%b", &rate.to_string()).replace("%t", &offset.to_string())
            }
        })
        .collect()
}

pub fn stream(context: &Context) -> Result<Media, SubsonicError> {
    let song = context.song_row(&context.query.required("id")?)?;
    let path = existing_file(context, &song)?;
    let Some((target, bitrate)) = conversion(&song, &context.query)? else {
        return Ok(Media::File {
            path,
            content_type: content_type(&song.text("suffix")).into(),
            download: None,
        });
    };
    let profile = context
        .rows(
            "select command, default_bit_rate from transcoding where target_format = ?",
            &[Sql::Text(target.clone())],
        )?
        .into_iter()
        .next()
        .ok_or_else(|| SubsonicError::new(0, format!("No conversion to {target}")))?;
    let offset = context.query.number("timeOffset", 0, 0, i64::MAX)?;
    let argv = command(
        &profile.text("command"),
        profile.int("default_bit_rate"),
        &path,
        bitrate,
        offset,
    );
    let key = format!(
        "{:x}",
        Sha256::digest(format!(
            "{}|{}|{}",
            song.text("id"),
            song.text("updated_at"),
            argv.join(" ")
        ))
    );
    let kept = context.state.transcodes().join(format!("{}.{target}", &key[..32]));
    if kept.exists() {
        return Ok(Media::File {
            path: kept,
            content_type: format_type(&target).into(),
            download: None,
        });
    }
    Ok(Media::Convert {
        argv,
        keep: (offset == 0).then_some(kept),
        content_type: format_type(&target).into(),
    })
}

fn cover_kind(context: &Context, id: &str) -> Result<(String, String), SubsonicError> {
    if let Some((kind, rest)) = id.split_once('-')
        && ["mf", "al", "ar", "pl", "dc"].contains(&kind)
    {
        let item = match rest.rsplit_once('_') {
            Some((item, hash)) if hash.len() >= 8 && hash.chars().all(|c| c.is_ascii_hexdigit()) => item,
            _ => rest,
        };
        return Ok(if kind == "dc" {
            ("al".into(), item.split(':').next().unwrap_or(item).into())
        } else {
            (kind.into(), item.into())
        });
    }
    for (kind, table) in [
        ("mf", "media_file"),
        ("al", "album"),
        ("ar", "artist"),
        ("pl", "playlist"),
    ] {
        if !context
            .rows(&format!("select 1 from {table} where id = ?"), &[Sql::Text(id.into())])?
            .is_empty()
        {
            return Ok((kind.into(), id.into()));
        }
    }
    Err(SubsonicError::not_found("Artwork"))
}

fn kept_artwork(artwork: &Path, hash: &str) -> Option<PathBuf> {
    if hash.len() < 4 {
        return None;
    }
    let folder = artwork.join("hashed").join(&hash[..2]).join(&hash[2..4]);
    std::fs::read_dir(folder)
        .ok()?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .find(|p| p.file_stem().and_then(|s| s.to_str()) == Some(hash))
}

/// The picture's file (an image, or audio with one inside) and a name for its scaled copies.
pub fn cover_source(context: &Context, cover: &str) -> Result<(PathBuf, String), SubsonicError> {
    let (kind, item) = cover_kind(context, cover)?;
    let mut candidates = vec![(kind.clone(), item.clone())];
    if kind == "mf"
        && let Some(album) = context
            .rows(
                "select album_id from media_file where id = ?",
                &[Sql::Text(item.clone())],
            )?
            .first()
    {
        candidates.push(("al".into(), album.text("album_id")));
    }
    for (kind, item) in candidates {
        let Some(row) = context
            .rows(
                "select hash, source, source_path from item_artwork where item_kind = ? and item_id = ? and image_type = 'primary'",
                &[Sql::Text(kind.clone()), Sql::Text(item.clone())],
            )?
            .into_iter()
            .next()
        else {
            // A song's picture in its own file, before anything has been kept about it.
            if kind == "mf"
                && let Some(song) = context
                    .rows("select * from media_file where id = ? and has_cover_art", &[Sql::Text(item.clone())])?
                    .first()
                && let Some(path) = song_path(context, song).filter(|p| p.exists())
            {
                let name = format!("{:x}", Sha256::digest(format!("{item}|{}", song.text("updated_at"))))[..16].to_string();
                return Ok((path, name));
            }
            continue;
        };
        let hash = row.text("hash");
        if let Some(kept) = kept_artwork(&context.state.artwork(), &hash) {
            return Ok((kept, hash));
        }
        if ["embedded", "folder"].contains(&row.text("source").as_str())
            && let Some(local) = context
                .state
                .config
                .local_path(&row.text("source_path"))
                .filter(|p| p.exists())
        {
            let name = if hash.is_empty() {
                format!("{:x}", Sha256::digest(local.to_string_lossy().as_bytes()))[..16].to_string()
            } else {
                hash
            };
            return Ok((local, name));
        }
    }
    Err(SubsonicError::not_found("Artwork"))
}

pub fn cover(context: &Context) -> Result<Media, SubsonicError> {
    let cover = context.query.required("id")?;
    let size = context.query.number("size", 0, 0, LARGEST_COVER)?;
    let (path, name) = cover_source(context, &cover)?;
    let extension = path.extension().and_then(|e| e.to_str()).unwrap_or("").to_lowercase();
    let image = ["jpg", "jpeg", "png", "webp", "gif"].contains(&extension.as_str());
    if size == 0 && image {
        let content_type = match extension.as_str() {
            "png" => "image/png",
            "webp" => "image/webp",
            "gif" => "image/gif",
            _ => "image/jpeg",
        };
        return Ok(Media::File {
            path,
            content_type: content_type.into(),
            download: None,
        });
    }
    let kept = context.state.covers().join(format!("{name}-{size}.jpg"));
    if !kept.exists() {
        scale(&path, &kept, size)?;
    }
    Ok(Media::File {
        path: kept,
        content_type: "image/jpeg".into(),
        download: None,
    })
}

fn scale(source: &Path, target: &Path, size: i64) -> Result<(), SubsonicError> {
    if let Some(parent) = target.parent() {
        std::fs::create_dir_all(parent).map_err(|e| SubsonicError::new(0, e.to_string()))?;
    }
    let partial = target.with_extension("part.jpg");
    let mut arguments: Vec<String> = ["-v", "error", "-nostdin", "-y", "-i"]
        .iter()
        .map(|s| s.to_string())
        .collect();
    arguments.push(source.to_string_lossy().into_owned());
    arguments.extend(["-map", "0:v:0", "-frames:v", "1"].iter().map(|s| s.to_string()));
    if size > 0 {
        arguments.extend([
            "-vf".to_string(),
            format!("scale={size}:{size}:force_original_aspect_ratio=decrease"),
        ]);
    }
    arguments.extend(
        ["-c:v", "mjpeg", "-q:v", "2", "-f", "image2"]
            .iter()
            .map(|s| s.to_string()),
    );
    arguments.push(partial.to_string_lossy().into_owned());
    let done = Command::new("ffmpeg")
        .args(&arguments)
        .output()
        .map_err(|e| SubsonicError::new(0, format!("ffmpeg: {e}")))?;
    if !done.status.success() || !partial.exists() {
        let _ = std::fs::remove_file(&partial);
        let why = String::from_utf8_lossy(&done.stderr)
            .trim()
            .chars()
            .take(200)
            .collect::<String>();
        return Err(SubsonicError::new(70, format!("Artwork could not be read: {why}")));
    }
    std::fs::rename(&partial, target).map_err(|e| SubsonicError::new(0, e.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::database::Record;

    fn song(suffix: &str, bit_rate: i64) -> Record {
        let connection = rusqlite::Connection::open_in_memory().unwrap();
        connection
            .query_row(
                &format!("select '{suffix}' as suffix, {bit_rate} as bit_rate"),
                [],
                Record::from_row,
            )
            .unwrap()
    }

    fn query(pairs: &[(&str, &str)]) -> Query {
        Query::new(pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect())
    }

    #[test]
    fn a_song_is_converted_only_when_its_format_or_bitrate_is_not_what_was_asked() {
        let flac = song("flac", 900);
        assert_eq!(conversion(&flac, &query(&[])).unwrap(), None);
        assert_eq!(
            conversion(&flac, &query(&[("format", "raw"), ("maxBitRate", "128")])).unwrap(),
            None
        );
        assert_eq!(
            conversion(&flac, &query(&[("maxBitRate", "320")])).unwrap(),
            Some(("mp3".into(), 320))
        );
        assert_eq!(
            conversion(&flac, &query(&[("format", "mp3"), ("maxBitRate", "192")])).unwrap(),
            Some(("mp3".into(), 192))
        );
        let mp3 = song("mp3", 256);
        assert_eq!(
            conversion(&mp3, &query(&[("format", "mp3"), ("maxBitRate", "320")])).unwrap(),
            None
        );
        assert_eq!(
            conversion(&mp3, &query(&[("format", "mp3"), ("maxBitRate", "128")])).unwrap(),
            Some(("mp3".into(), 128))
        );
    }

    #[test]
    fn a_profile_is_filled_with_the_file_bitrate_and_start() {
        let argv = command(
            "ffmpeg -ss %t -i %s -b:a %bk -f mp3 -",
            192,
            Path::new("/m/Song A.flac"),
            0,
            30,
        );
        assert_eq!(
            argv,
            vec![
                "ffmpeg",
                "-ss",
                "30",
                "-i",
                "/m/Song A.flac",
                "-b:a",
                "192k",
                "-f",
                "mp3",
                "-"
            ]
        );
    }
}
