use tiny_skia::{Path, PathBuilder};

struct Numbers<'a> {
    rest: &'a str,
}

impl Numbers<'_> {
    fn skip_spaces(&mut self) {
        self.rest = self.rest.trim_start_matches([' ', ',', '\n', '\t', '\r']);
    }

    fn command(&mut self) -> Option<char> {
        self.skip_spaces();
        let first = self.rest.chars().next().filter(char::is_ascii_alphabetic)?;
        self.rest = &self.rest[1..];
        Some(first)
    }

    fn has_number(&mut self) -> bool {
        self.skip_spaces();
        self.rest
            .starts_with(|c: char| c.is_ascii_digit() || matches!(c, '-' | '+' | '.'))
    }

    fn number(&mut self) -> Result<f32, String> {
        self.skip_spaces();
        let mut has_point = false;
        let end = self
            .rest
            .char_indices()
            .find(|(index, c)| match c {
                '-' | '+' => *index > 0,
                '.' => std::mem::replace(&mut has_point, true),
                _ => !c.is_ascii_digit(),
            })
            .map_or(self.rest.len(), |(index, _)| index);
        let (number, rest) = self.rest.split_at(end);
        self.rest = rest;
        number
            .parse()
            .map_err(|_| format!("a number was expected at \u{201c}{number}{rest}\u{201d}"))
    }
}

/// SVG's path commands, but for its arcs: a circle is a layer of its own.
pub fn parse(text: &str) -> Result<Path, String> {
    let mut numbers = Numbers { rest: text };
    let mut path = PathBuilder::new();
    let mut at = (0.0f32, 0.0f32);
    let mut began = at;
    while let Some(command) = numbers.command() {
        let is_relative = command.is_ascii_lowercase();
        loop {
            let origin = if is_relative { at } else { (0.0, 0.0) };
            let mut point =
                || -> Result<(f32, f32), String> { Ok((origin.0 + numbers.number()?, origin.1 + numbers.number()?)) };
            match command.to_ascii_uppercase() {
                'M' => {
                    at = point()?;
                    began = at;
                    path.move_to(at.0, at.1);
                }
                'L' => {
                    at = point()?;
                    path.line_to(at.0, at.1);
                }
                'H' => {
                    at.0 = origin.0 + numbers.number()?;
                    path.line_to(at.0, at.1);
                }
                'V' => {
                    at.1 = origin.1 + numbers.number()?;
                    path.line_to(at.0, at.1);
                }
                'Q' => {
                    let bend = point()?;
                    at = point()?;
                    path.quad_to(bend.0, bend.1, at.0, at.1);
                }
                'C' => {
                    let (first, second) = (point()?, point()?);
                    at = point()?;
                    path.cubic_to(first.0, first.1, second.0, second.1, at.0, at.1);
                }
                'Z' => {
                    path.close();
                    at = began;
                }
                _ => {
                    return Err(format!(
                        "the path command \u{201c}{command}\u{201d} is not one a skin can use"
                    ));
                }
            }
            if command.eq_ignore_ascii_case(&'Z') || !numbers.has_number() {
                break;
            }
        }
    }
    numbers.skip_spaces();
    if !numbers.rest.is_empty() {
        return Err(format!("the path cannot be read from \u{201c}{}\u{201d}", numbers.rest));
    }
    path.finish().ok_or_else(|| "the path draws nothing".to_string())
}
