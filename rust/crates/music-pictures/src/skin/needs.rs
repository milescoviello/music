use std::ops::{BitOr, BitOrAssign};

use super::file::{Fill, Layer, Words};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Needs(u8);

impl Needs {
    pub const NOTHING: Needs = Needs(0);
    pub const TITLE: Needs = Needs(1);
    pub const ARTIST: Needs = Needs(1 << 1);
    pub const ALBUM: Needs = Needs(1 << 2);
    pub const FORMAT: Needs = Needs(1 << 3);
    pub const DURATION: Needs = Needs(1 << 4);
    pub const WAVEFORM: Needs = Needs(1 << 5);
    pub const COVER: Needs = Needs(1 << 6);

    pub fn meets(self, other: Needs) -> bool {
        self.0 & other.0 != 0
    }

    pub fn when(self, is_so: bool) -> Needs {
        if is_so { self } else { Needs::NOTHING }
    }

    pub fn of(layer: &Layer) -> Needs {
        let shadows = [&layer.shadow, &layer.inner].into_iter().flatten();
        let fills = [&layer.fill, &layer.stroke].into_iter().flatten();
        let played = layer.wave.iter().map(|wave| &wave.played);
        let has_cover_colours = shadows.map(|shadow| &shadow.fill).any(|fill| is_of_cover(fill))
            || fills.chain(played).any(Fill::is_of_cover);
        let words = layer.text.as_ref().map_or(Needs::NOTHING, |text| match text.show {
            Words::Title => Needs::TITLE,
            Words::Artist => Needs::ARTIST,
            Words::Album => Needs::ALBUM,
            Words::Format => Needs::FORMAT,
            Words::Duration => Needs::DURATION,
            Words::Elapsed | Words::Left | Words::Always(_) => Needs::NOTHING,
        });
        words
            | Needs::WAVEFORM.when(layer.wave.is_some())
            | Needs::COVER.when(layer.cover.is_some() || has_cover_colours)
    }
}

impl BitOr for Needs {
    type Output = Needs;

    fn bitor(self, other: Needs) -> Needs {
        Needs(self.0 | other.0)
    }
}

impl BitOrAssign for Needs {
    fn bitor_assign(&mut self, other: Needs) {
        self.0 |= other.0;
    }
}

fn is_of_cover(colour: &str) -> bool {
    !colour.starts_with('#')
}

impl Fill {
    /// A colour that is not written out may be a name for one of the cover's.
    fn is_of_cover(&self) -> bool {
        match self {
            Fill::Colour(colour) => is_of_cover(colour),
            Fill::Linear { stops, .. } | Fill::Radial { stops, .. } | Fill::Sweep { sweep: stops, .. } => {
                stops.iter().any(|(_, colour)| is_of_cover(colour))
            }
        }
    }
}
