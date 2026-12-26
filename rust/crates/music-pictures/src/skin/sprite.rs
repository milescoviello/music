use std::sync::Arc;

use tiny_skia::{IntRect, Pixmap, PremultipliedColorU8, Rect, Transform};

use crate::face::{Picture, Piece, new_key};

pub struct Sprite {
    key: u64,
    picture: Arc<Picture>,
    left: i32,
    top: i32,
}

impl Sprite {
    /// With room for what lies left of and above the corner, which a pixmap cannot hold.
    pub fn draw(reach: Rect, scale: f32, draw: impl FnOnce(&mut Pixmap, Transform)) -> Option<Sprite> {
        let at_rest = Transform::from_scale(scale, scale);
        let bounds = reach.transform(at_rest)?.round_out()?;
        let (left, top) = (bounds.x() - 1, bounds.y() - 1);
        let mut picture = Pixmap::new(bounds.width() + 2, bounds.height() + 2)?;
        draw(&mut picture, at_rest.post_translate(-left as f32, -top as f32));
        cropped(picture, left, top)
    }

    pub fn piece(&self, place: Transform, scale: f32, opacity: f32) -> Piece {
        let mut place = place
            .pre_scale(1.0 / scale, 1.0 / scale)
            .pre_translate(self.left as f32, self.top as f32);
        // Between two pixels, letters and thin lines would be smeared over both.
        if (place.sx - 1.0).abs() < 1e-3 && (place.sy - 1.0).abs() < 1e-3 && place.kx.abs() + place.ky.abs() < 1e-3 {
            place = Transform::from_translate(place.tx.round(), place.ty.round());
        }
        Piece {
            key: self.key,
            picture: self.picture.clone(),
            place: [place.sx, place.ky, place.kx, place.sy, place.tx, place.ty],
            opacity,
            is_pixel_art: false,
        }
    }
}

fn cropped(layer: Pixmap, from_left: i32, from_top: i32) -> Option<Sprite> {
    let rows: Vec<_> = layer.pixels().chunks(layer.width() as usize).collect();
    let is_drawn = |pixel: &PremultipliedColorU8| pixel.alpha() > 0;
    let top = rows.iter().position(|row| row.iter().any(is_drawn))?;
    let bottom = rows.iter().rposition(|row| row.iter().any(is_drawn))?;
    let left = rows.iter().filter_map(|row| row.iter().position(is_drawn)).min()?;
    let right = rows.iter().filter_map(|row| row.iter().rposition(is_drawn)).max()?;
    let area = IntRect::from_ltrb(left as i32, top as i32, right as i32 + 1, bottom as i32 + 1)?;
    let picture = layer.clone_rect(area)?;
    Some(Sprite {
        key: new_key(),
        picture: Arc::new(Picture {
            width: picture.width(),
            height: picture.height(),
            premultiplied_rgba: picture.take(),
        }),
        left: from_left + left as i32,
        top: from_top + top as i32,
    })
}
