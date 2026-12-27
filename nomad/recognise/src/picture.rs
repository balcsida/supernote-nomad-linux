//! Pen strokes drawn as the grey picture of one line of writing, the way the model saw scans.
use crate::Points;

/// A grey picture, row by row; 1 is paper and 0 is ink.
pub struct Picture {
    pub width: usize,
    pub height: usize,
    pub grey: Vec<f32>,
    /// Picture pixels per page pixel, sideways.
    pub scale: f32,
    /// Where the left edge of the picture is on the page.
    pub left: f32,
}

/// Left, top, right, bottom of `strokes`.
pub fn bounds<'a>(strokes: impl IntoIterator<Item = &'a Points>) -> Option<[f32; 4]> {
    strokes.into_iter().flatten().fold(None, |b: Option<[f32; 4]>, &(x, y)| {
        let [l, t, r, d] = b.unwrap_or([x, y, x, y]);
        Some([l.min(x), t.min(y), r.max(x), d.max(y)])
    })
}

/// Draws `strokes` into a picture `height` high, with lines `pen` picture pixels wide and
/// some paper around them, stretched sideways by `wide`. The picture shows at least `least`
/// page pixels from top to bottom, so that a lone dash stays small.
pub fn draw(strokes: &[&Points], height: usize, pen: f32, wide: f32, least: f32) -> Option<Picture> {
    let [l, t, r, b] = bounds(strokes.iter().copied())?;
    let edge = height as f32 / 16.0 + pen / 2.0;
    let room = height as f32 - 2.0 * edge;
    let scale = room / (b - t).max(least).max(1.0);
    let width = ((r - l) * scale * wide + 2.0 * edge).ceil().max(1.0) as usize;
    let mut grey = vec![1f32; width * height];
    let down = (height as f32 - (b - t) * scale) / 2.0;
    let place = |&(x, y): &(f32, f32)| ((x - l) * scale * wide + edge, (y - t) * scale + down);
    let reach = pen / 2.0 + 0.5;
    let mut segment = |a: (f32, f32), b: (f32, f32)| {
        let (dx, dy) = (b.0 - a.0, b.1 - a.1);
        let long = dx * dx + dy * dy;
        let span = |p: f32, q: f32, end: usize| ((p.min(q) - reach).max(0.0) as usize, ((p.max(q) + reach).ceil().max(0.0) as usize).min(end));
        let ((x0, x1), (y0, y1)) = (span(a.0, b.0, width), span(a.1, b.1, height));
        for y in y0..y1 {
            for x in x0..x1 {
                let (px, py) = (x as f32 + 0.5 - a.0, y as f32 + 0.5 - a.1);
                let along = if long > 0.0 { ((px * dx + py * dy) / long).clamp(0.0, 1.0) } else { 0.0 };
                let far = ((px - along * dx).powi(2) + (py - along * dy).powi(2)).sqrt();
                let paper = (far + 0.5 - pen / 2.0).clamp(0.0, 1.0);
                let pixel = &mut grey[y * width + x];
                *pixel = pixel.min(paper);
            }
        }
    };
    for stroke in strokes {
        let points: Vec<_> = stroke.iter().map(place).collect();
        if let [only] = points[..] { segment(only, only) }
        points.windows(2).for_each(|w| segment(w[0], w[1]));
    }
    Some(Picture { width, height, grey, scale: scale * wide, left: l - edge / (scale * wide) })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_line_fills_the_height_and_a_dot_does_not() {
        let p = draw(&[&[(100.0, 50.0), (100.0, 90.0)], &[(140.0, 50.0), (140.0, 90.0)]], 48, 2.0, 1.0, 20.0).unwrap();
        let ink = |x: usize| (0..48).filter(|y| p.grey[y * p.width + x] < 0.5).count();
        let at = ((100.0 - p.left) * p.scale) as usize;
        assert!(ink(at) >= 40, "{}", ink(at));
        assert_eq!(ink(p.width / 2), 0);
        let dot = draw(&[&[(10.0, 10.0)]], 48, 2.0, 1.0, 20.0).unwrap();
        assert!(dot.width < 20, "{}", dot.width);
        assert!(dot.grey.iter().any(|g| *g < 0.5));
        assert!(draw(&[], 48, 2.0, 1.0, 20.0).is_none());
        let dash = draw(&[&[(0.0, 0.0), (30.0, 0.0)]], 48, 2.0, 1.0, 20.0).unwrap();
        assert!(dash.width <= 70, "{}", dash.width);
    }
}
