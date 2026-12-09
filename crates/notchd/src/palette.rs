//! Colours from artwork: k-means in Lab space, then background, accent and text colours.

use image::imageops::FilterType;
use kmeans_colors::{Sort, get_kmeans};
use notch_core::Palette;
use palette::{Clamp, FromColor, IntoColor, Lab, Lch, Srgb};

const SIZE: u32 = 64;
const CLUSTERS: usize = 5;
const MAX_ITERATIONS: usize = 20;
// Convergence threshold in Lab units, as the kmeans_colors docs suggest for Lab.
const CONVERGE: f32 = 5.0;
const SEED: u64 = 0;

/// The largest cluster is the background, the most saturated one the accent.
pub fn from_image(bytes: &[u8]) -> Option<Palette> {
    let image = image::load_from_memory(bytes).ok()?;
    let pixels = image
        .resize_exact(SIZE, SIZE, FilterType::Triangle)
        .to_rgb8();
    let lab: Vec<Lab> = pixels
        .pixels()
        .map(|p| {
            Srgb::new(p[0], p[1], p[2])
                .into_format::<f32>()
                .into_color()
        })
        .collect();

    let result = get_kmeans(CLUSTERS, MAX_ITERATIONS, CONVERGE, false, &lab, SEED);
    let clusters = Lab::sort_indexed_colors(&result.centroids, &result.indices);
    let background = clusters
        .iter()
        .max_by(|a, b| a.percentage.total_cmp(&b.percentage))?
        .centroid;
    let accent = clusters
        .iter()
        .map(|c| c.centroid)
        .max_by(|a, b| chroma(a).total_cmp(&chroma(b)))?;

    let background = to_srgb(background);
    Some(Palette {
        background: hex(background),
        accent: hex(to_srgb(accent)),
        text: text_for(background).into(),
    })
}

fn chroma(color: &Lab) -> f32 {
    Lch::from_color(*color).chroma
}

fn to_srgb(color: Lab) -> Srgb<u8> {
    Srgb::from_color(color).clamp().into_format()
}

fn hex(color: Srgb<u8>) -> String {
    format!("#{:02x}{:02x}{:02x}", color.red, color.green, color.blue)
}

/// White or black, whichever contrasts more with `background`.
/// One of the two always reaches the 4.5:1 that WCAG asks for.
fn text_for(background: Srgb<u8>) -> &'static str {
    let l = luminance(background);
    let with_white = 1.05 / (l + 0.05);
    let with_black = (l + 0.05) / 0.05;
    if with_white >= with_black {
        "#ffffff"
    } else {
        "#000000"
    }
}

/// WCAG 2.1 relative luminance.
fn luminance(color: Srgb<u8>) -> f32 {
    let linear = |c: u8| {
        let c = f32::from(c) / 255.0;
        if c <= 0.04045 {
            c / 12.92
        } else {
            ((c + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * linear(color.red) + 0.7152 * linear(color.green) + 0.0722 * linear(color.blue)
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{ImageFormat, Rgb, RgbImage};
    use std::io::Cursor;

    /// A 100-pixel square of `base` with a 30-pixel block of `block` in one corner.
    fn png(base: [u8; 3], block: [u8; 3]) -> Vec<u8> {
        let image = RgbImage::from_fn(100, 100, |x, y| {
            if x < 30 && y < 30 {
                Rgb(block)
            } else {
                Rgb(base)
            }
        });
        let mut bytes = Vec::new();
        image
            .write_to(&mut Cursor::new(&mut bytes), ImageFormat::Png)
            .unwrap();
        bytes
    }

    fn rgb(hex: &str) -> [u8; 3] {
        let n = u32::from_str_radix(&hex[1..], 16).unwrap();
        [(n >> 16) as u8, (n >> 8) as u8, n as u8]
    }

    fn close(a: &str, b: [u8; 3]) -> bool {
        rgb(a).iter().zip(b).all(|(x, y)| x.abs_diff(y) <= 6)
    }

    #[test]
    fn dark_blue_cover_with_yellow_block() {
        let blue = [0x1d, 0x3a, 0x8a];
        let yellow = [0xf5, 0xc5, 0x18];
        let palette = from_image(&png(blue, yellow)).unwrap();
        assert!(close(&palette.background, blue), "{palette:?}");
        assert!(close(&palette.accent, yellow), "{palette:?}");
        assert_eq!(palette.text, "#ffffff");
    }

    #[test]
    fn light_cover_gets_black_text() {
        let cream = [0xf4, 0xec, 0xd8];
        let red = [0xd0, 0x20, 0x20];
        let palette = from_image(&png(cream, red)).unwrap();
        assert!(close(&palette.background, cream), "{palette:?}");
        assert!(close(&palette.accent, red), "{palette:?}");
        assert_eq!(palette.text, "#000000");
    }

    #[test]
    fn text_colour_always_meets_contrast() {
        for gray in (0..=255).step_by(5) {
            let bg = Srgb::new(gray, gray, gray);
            let l = luminance(bg);
            let ratio = match text_for(bg) {
                "#ffffff" => 1.05 / (l + 0.05),
                _ => (l + 0.05) / 0.05,
            };
            assert!(ratio >= 4.5, "gray {gray}: {ratio}");
        }
    }

    #[test]
    fn rejects_bytes_that_are_not_an_image() {
        assert_eq!(from_image(b"not an image"), None);
    }
}
