//! Geometry of cropped images (FORMAT.md, "Cropped images"): the size of the result and the
//! perspective mapping from it back into the original, plus a plain RGBA warp for clients
//! without one of their own. Pinned down by `spec/test-vectors/imaging/`.

/// Corners of a crop: top left, top right, bottom right, bottom left, in pixels of the
/// upright original.
pub type Corners = [[i64; 2]; 4];

/// Size of the cropped image: the longer of each pair of opposite edges, rounded, at least 1.
pub fn crop_output_size(corners: &Corners) -> (u32, u32) {
    let [tl, tr, br, bl] = corners.map(|[x, y]| (x as f64, y as f64));
    let len = |a: (f64, f64), b: (f64, f64)| (a.0 - b.0).hypot(a.1 - b.1);
    let width = len(tl, tr).max(len(bl, br));
    let height = len(tl, bl).max(len(tr, br));
    (
        (width.round() as u32).max(1),
        (height.round() as u32).max(1),
    )
}

/// The whole image as a crop (no cut).
pub fn full_corners(width: u32, height: u32) -> Corners {
    let (w, h) = (width as i64, height as i64);
    [[0, 0], [w, 0], [w, h], [0, h]]
}

/// Whether the corners form an upright rectangle (a plain crop without perspective).
pub fn is_rectangle(corners: &Corners) -> bool {
    let [tl, tr, br, bl] = corners;
    tl[1] == tr[1] && bl[1] == br[1] && tl[0] == bl[0] && tr[0] == br[0]
}

/// Whether the corners make a usable crop: a convex quadrilateral in this order (clockwise on
/// screen) with an area of at least one pixel.
pub fn valid_corners(corners: &Corners) -> bool {
    let p = corners.map(|[x, y]| (x as f64, y as f64));
    let cross = |i: usize| {
        let (a, b, c) = (p[i], p[(i + 1) % 4], p[(i + 2) % 4]);
        (b.0 - a.0) * (c.1 - b.1) - (b.1 - a.1) * (c.0 - b.0)
    };
    let area: f64 = (0..4)
        .map(|i| p[i].0 * p[(i + 1) % 4].1 - p[(i + 1) % 4].0 * p[i].1)
        .sum::<f64>()
        / 2.0;
    (0..4).all(|i| cross(i) > 0.0) && area >= 1.0
}

/// Projective map from the unit square onto the crop quadrilateral: (0,0) → top left,
/// (1,0) → top right, (1,1) → bottom right, (0,1) → bottom left.
#[derive(Clone, Copy, Debug)]
pub struct QuadMap {
    a: f64,
    b: f64,
    c: f64,
    d: f64,
    e: f64,
    f: f64,
    g: f64,
    h: f64,
}

impl QuadMap {
    /// `None` for degenerate corners (three on a line).
    pub fn new(corners: &Corners) -> Option<Self> {
        let [(x0, y0), (x1, y1), (x2, y2), (x3, y3)] = corners.map(|[x, y]| (x as f64, y as f64));
        let (dx1, dx2, dx3) = (x1 - x2, x3 - x2, x0 - x1 + x2 - x3);
        let (dy1, dy2, dy3) = (y1 - y2, y3 - y2, y0 - y1 + y2 - y3);
        let det = dx1 * dy2 - dx2 * dy1;
        if det.abs() < 1e-12 {
            return None;
        }
        let g = (dx3 * dy2 - dx2 * dy3) / det;
        let h = (dx1 * dy3 - dx3 * dy1) / det;
        Some(Self {
            a: x1 - x0 + g * x1,
            b: x3 - x0 + h * x3,
            c: x0,
            d: y1 - y0 + g * y1,
            e: y3 - y0 + h * y3,
            f: y0,
            g,
            h,
        })
    }

    /// The point of the original at (`s`, `t`) of the unit square.
    pub fn map(&self, s: f64, t: f64) -> (f64, f64) {
        let w = self.g * s + self.h * t + 1.0;
        (
            (self.a * s + self.b * t + self.c) / w,
            (self.d * s + self.e * t + self.f) / w,
        )
    }
}

/// Cuts the crop out of an RGBA image (4 bytes per pixel, `stride` bytes per row) and maps it
/// onto a rectangle of [`crop_output_size`]: each result pixel samples the original at the
/// mapped position of its center, bilinear, edges clamped. Returns the pixels (tightly packed)
/// and the size, or `None` for degenerate corners.
pub fn warp_rgba(
    pixels: &[u8],
    width: u32,
    height: u32,
    stride: usize,
    corners: &Corners,
) -> Option<(Vec<u8>, u32, u32)> {
    let map = QuadMap::new(corners)?;
    let (out_w, out_h) = crop_output_size(corners);
    let (w, h) = (width as i64, height as i64);
    if w == 0 || h == 0 {
        return None;
    }
    let pixel = |x: i64, y: i64, ch: usize| -> f64 {
        let (x, y) = (x.clamp(0, w - 1) as usize, y.clamp(0, h - 1) as usize);
        pixels[y * stride + x * 4 + ch] as f64
    };
    let mut out = Vec::with_capacity(out_w as usize * out_h as usize * 4);
    for j in 0..out_h {
        let t = (j as f64 + 0.5) / out_h as f64;
        for i in 0..out_w {
            let s = (i as f64 + 0.5) / out_w as f64;
            let (x, y) = map.map(s, t);
            // Pixel centers sit at +0.5.
            let (fx, fy) = (x - 0.5, y - 0.5);
            let (x0, y0) = (fx.floor() as i64, fy.floor() as i64);
            let (ax, ay) = (fx - x0 as f64, fy - y0 as f64);
            for ch in 0..4 {
                let top = pixel(x0, y0, ch) * (1.0 - ax) + pixel(x0 + 1, y0, ch) * ax;
                let bottom = pixel(x0, y0 + 1, ch) * (1.0 - ax) + pixel(x0 + 1, y0 + 1, ch) * ax;
                out.push((top * (1.0 - ay) + bottom * ay).round().clamp(0.0, 255.0) as u8);
            }
        }
    }
    Some((out, out_w, out_h))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rectangle_maps_linearly() {
        let corners = [[10, 20], [110, 20], [110, 70], [10, 70]];
        assert!(is_rectangle(&corners) && valid_corners(&corners));
        assert_eq!(crop_output_size(&corners), (100, 50));
        let map = QuadMap::new(&corners).unwrap();
        assert_eq!(map.map(0.5, 0.5), (60.0, 45.0));
    }

    #[test]
    fn rejects_twisted_corners() {
        assert!(!valid_corners(&[[0, 0], [10, 10], [10, 0], [0, 10]]));
        assert!(!valid_corners(&[[0, 0], [0, 0], [0, 0], [0, 0]]));
    }
}
