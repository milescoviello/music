//! The instrumental filter's data: the server's word on which tracks are mostly without a
//! voice (its analysis), and the choice of what to keep.

use std::collections::HashSet;
use std::time::Duration;

use serde::Deserialize;

use crate::sonic::{SonicClient, SonicError};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum VoiceFilter {
    #[default]
    Any,
    Instrumental,
    Vocals,
}

impl VoiceFilter {
    pub const ALL: [VoiceFilter; 3] = [VoiceFilter::Any, VoiceFilter::Instrumental, VoiceFilter::Vocals];

    /// As settings keep it.
    pub fn key(self) -> &'static str {
        match self {
            VoiceFilter::Any => "any",
            VoiceFilter::Instrumental => "instrumental",
            VoiceFilter::Vocals => "vocals",
        }
    }

    pub fn from_key(key: &str) -> Option<VoiceFilter> {
        VoiceFilter::ALL.into_iter().find(|f| f.key() == key)
    }

    pub fn title(self) -> &'static str {
        match self {
            VoiceFilter::Any => "Any",
            VoiceFilter::Instrumental => "Instrumental Only",
            VoiceFilter::Vocals => "With Vocals Only",
        }
    }
}

/// The tracks mostly without a voice, of those the server has analysed.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Voices {
    pub instrumental: HashSet<String>,
    /// How many tracks the server knows either way.
    pub known: usize,
}

#[derive(Deserialize)]
struct Answer {
    instrumental: Vec<String>,
    known: usize,
}

impl Voices {
    pub async fn fetch(client: &SonicClient) -> Result<Voices, SonicError> {
        let answer: Answer = client.get("v1/tracks/voices", &[], Duration::from_secs(30)).await?;
        Ok(Voices {
            instrumental: answer.instrumental.into_iter().collect(),
            known: answer.known,
        })
    }

    /// Whether the filter keeps a track. A track the server has not analysed counts as
    /// sung, as most are: kept with vocals, left out of instrumental.
    pub fn keeps(&self, filter: VoiceFilter, song_id: &str) -> bool {
        match filter {
            VoiceFilter::Any => true,
            VoiceFilter::Instrumental => self.instrumental.contains(song_id),
            VoiceFilter::Vocals => !self.instrumental.contains(song_id),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_filter_keeps_its_tracks() {
        let voices = Voices {
            instrumental: ["calm".to_string()].into_iter().collect(),
            known: 2,
        };
        assert!(voices.keeps(VoiceFilter::Any, "sung"));
        assert!(voices.keeps(VoiceFilter::Instrumental, "calm"));
        assert!(!voices.keeps(VoiceFilter::Instrumental, "sung"));
        assert!(!voices.keeps(VoiceFilter::Instrumental, "never-analysed"));
        assert!(voices.keeps(VoiceFilter::Vocals, "sung"));
        assert!(!voices.keeps(VoiceFilter::Vocals, "calm"));
    }

    #[test]
    fn the_filter_reads_back_what_settings_keep() {
        for filter in VoiceFilter::ALL {
            assert_eq!(VoiceFilter::from_key(filter.key()), Some(filter));
        }
        assert_eq!(VoiceFilter::from_key("loud"), None);
    }
}
