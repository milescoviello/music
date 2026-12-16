//! The window's colours from the playing song's cover, by the desktop's rules
//! (`music-linux/src/backdrop.rs` `tame` and `pick`, `style.rs` `set_accent`): three pools of
//! light, brought to a lightness the pages read on and kept apart, and the accent from the most
//! colourful of them, its hue kept and its saturation and lightness set for text and fills.

pub type Rgb = (f64, f64, f64);

/// The pools with no cover, as the desktop's.
pub const RESTING: [Rgb; 3] = [(150.0, 40.0, 60.0), (30.0, 50.0, 110.0), (70.0, 40.0, 110.0)];

/// Brought to a lightness the pages read well on, and a little greyed.
pub fn tame(c: Rgb) -> Rgb {
    let (r, g, b) = (c.0 / 255.0, c.1 / 255.0, c.2 / 255.0);
    let lightness = (r.max(g).max(b) + r.min(g).min(b)) / 2.0;
    let target = lightness.clamp(0.3, 0.46);
    let grey = (r + g + b) / 3.0;
    let scale = if lightness > 0.001 { target / lightness } else { 1.0 };
    let channel = |v: f64| ((grey + (v - grey) * 0.8) * scale * 255.0).min(255.0);
    (channel(r), channel(g), channel(b))
}

/// Three pools from the cover's colours: the first, then each the farthest from those chosen,
/// or a darker shade of the first when nothing is far enough.
pub fn pick(colours: &[Rgb]) -> Vec<Rgb> {
    let usable: Vec<Rgb> = colours
        .iter()
        .map(|c| tame(*c))
        .filter(|c| c.0.max(c.1).max(c.2) > 25.0)
        .collect();
    let Some(first) = usable.first().copied() else {
        return RESTING.to_vec();
    };
    let distance = |a: Rgb, b: Rgb| {
        let (dr, dg, db) = (a.0 - b.0, a.1 - b.1, a.2 - b.2);
        dr * dr * 0.3 + dg * dg * 0.59 + db * db * 0.11
    };
    let mut chosen = vec![first];
    while chosen.len() < 3 {
        let nearest = |c: Rgb| chosen.iter().map(|x| distance(*x, c)).fold(f64::INFINITY, f64::min);
        let next = usable
            .iter()
            .copied()
            .max_by(|a, b| nearest(*a).total_cmp(&nearest(*b)))
            .unwrap_or(first);
        if nearest(next) < 120.0 {
            chosen.push((first.0 * 0.55, first.1 * 0.55, first.2 * 0.7));
        } else {
            chosen.push(next);
        }
    }
    chosen
}

/// The accent's text colour and fill from the most colourful pool.
pub fn accent(pools: &[Rgb]) -> Option<(Rgb, Rgb)> {
    let most = pools.iter().copied().max_by(|a, b| hsl(*a).1.total_cmp(&hsl(*b).1))?;
    let (h, s, _) = hsl(most);
    let saturation = s.clamp(0.45, 0.85);
    let rgb = |c: Rgb| (c.0 * 255.0, c.1 * 255.0, c.2 * 255.0);
    Some((rgb(from_hsl(h, saturation, 0.7)), rgb(from_hsl(h, saturation, 0.42))))
}

pub fn css(c: Rgb) -> String {
    format!("rgb({}, {}, {})", c.0 as i64, c.1 as i64, c.2 as i64)
}

fn hsl(c: Rgb) -> Rgb {
    let (r, g, b) = (c.0 / 255.0, c.1 / 255.0, c.2 / 255.0);
    let (high, low) = (r.max(g).max(b), r.min(g).min(b));
    let l = (high + low) / 2.0;
    if high == low {
        return (0.0, 0.0, l);
    }
    let d = high - low;
    let s = if l > 0.5 {
        d / (2.0 - high - low)
    } else {
        d / (high + low)
    };
    let h = if high == r {
        (g - b) / d + if g < b { 6.0 } else { 0.0 }
    } else if high == g {
        (b - r) / d + 2.0
    } else {
        (r - g) / d + 4.0
    };
    (h / 6.0, s, l)
}

fn from_hsl(h: f64, s: f64, l: f64) -> Rgb {
    if s == 0.0 {
        return (l, l, l);
    }
    let q = if l < 0.5 { l * (1.0 + s) } else { l + s - l * s };
    let p = 2.0 * l - q;
    let channel = |mut t: f64| {
        if t < 0.0 {
            t += 1.0;
        }
        if t > 1.0 {
            t -= 1.0;
        }
        if t < 1.0 / 6.0 {
            p + (q - p) * 6.0 * t
        } else if t < 0.5 {
            q
        } else if t < 2.0 / 3.0 {
            p + (q - p) * (2.0 / 3.0 - t) * 6.0
        } else {
            p
        }
    };
    (channel(h + 1.0 / 3.0), channel(h), channel(h - 1.0 / 3.0))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pale_cover_gives_an_accent_white_text_reads_on() {
        let pale = [(245.0, 240.0, 230.0), (230.0, 225.0, 215.0), (250.0, 250.0, 248.0)];
        let (text, fill) = accent(&pick(&pale)).unwrap();
        let lightness = |c: Rgb| (c.0.max(c.1).max(c.2) + c.0.min(c.1).min(c.2)) / 2.0 / 255.0;
        assert!((lightness(fill) - 0.42).abs() < 0.01, "fill {fill:?}");
        assert!((lightness(text) - 0.7).abs() < 0.01, "text {text:?}");
    }

    #[test]
    fn pools_are_tamed_and_kept_apart() {
        let white = tame((255.0, 255.0, 255.0));
        assert!((white.0 - 0.46 * 255.0).abs() < 0.01 && white.0 == white.1 && white.1 == white.2);
        let pools = pick(&[(255.0, 255.0, 255.0), (200.0, 30.0, 40.0), (20.0, 40.0, 200.0)]);
        // After the first, the farthest from those chosen: the blue is farther from the grey.
        assert_eq!(pools, vec![white, tame((20.0, 40.0, 200.0)), tame((200.0, 30.0, 40.0))]);
        assert_eq!(pick(&[]), RESTING.to_vec());
    }

    #[test]
    fn hsl_goes_there_and_back() {
        let (h, s, l) = hsl((200.0, 40.0, 60.0));
        let back = from_hsl(h, s, l);
        assert!((back.0 * 255.0 - 200.0).abs() < 0.5 && (back.1 * 255.0 - 40.0).abs() < 0.5);
    }
}
