//! Inline formulas (`math` spans, see `spec/FORMAT.md`): LaTeX in KaTeX syntax, laid out by
//! [RaTeX](https://github.com/erweixin/RaTeX) with the embedded KaTeX fonts and rasterized to a
//! transparent PNG. Every client draws the same image, so formulas look alike everywhere.
//!
//! Rendering is fast (well under a millisecond for typical formulas); clients still cache the
//! result per source, size and color.

use ratex_layout::{LayoutOptions, layout, to_display_list, validate_layout};
use ratex_render::{RenderOptions, render_to_png};
use ratex_types::{color::Color, math_style::MathStyle};

/// Longest formula source that is rendered (longer ones are shown as source by clients).
pub const MAX_SOURCE_LENGTH: usize = 4000;

/// A rendered formula. Sizes are in pixels of the PNG.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Formula {
    pub png: Vec<u8>,
    pub width: u32,
    pub height: u32,
    /// Distance from the top of the image to the text baseline; align it with the baseline of
    /// the surrounding text.
    pub baseline: u32,
}

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum MathError {
    /// The source is not valid LaTeX (or uses an unsupported command).
    #[error("{0}")]
    Syntax(String),
    #[error("the formula is too large")]
    TooLarge,
}

/// Renders `source` (without `$`) in text style at `font_size` pixels per em, in `color`
/// (`0xAARRGGBB`), on a transparent background.
pub fn render(source: &str, font_size: f32, color: u32) -> Result<Formula, MathError> {
    if source.len() > MAX_SOURCE_LENGTH {
        return Err(MathError::TooLarge);
    }
    let channel = |shift: u32| ((color >> shift) & 0xFF) as f32 / 255.0;
    let options = LayoutOptions::default()
        .with_style(MathStyle::Text)
        .with_color(Color {
            r: channel(16),
            g: channel(8),
            b: channel(0),
            a: channel(24),
        });
    let ast = ratex_parser::parser::parse(source)
        .map_err(|e| MathError::Syntax(clean(&e.to_string())))?;
    let boxed = layout(&ast, &options);
    validate_layout(&boxed).map_err(|_| MathError::TooLarge)?;
    let list = to_display_list(&boxed);
    // A little room around the box: accents and italic glyphs may reach slightly outside it.
    let padding = (font_size * 0.08).ceil();
    let png = render_to_png(
        &list,
        &RenderOptions {
            font_size,
            padding,
            background_color: Color {
                r: 0.0,
                g: 0.0,
                b: 0.0,
                a: 0.0,
            },
            device_pixel_ratio: 1.0,
            ..Default::default()
        },
    )
    .map_err(|_| MathError::TooLarge)?;
    // Same rounding as the renderer.
    let width = ((list.width as f32 * font_size + 2.0 * padding).ceil() as u32).max(1);
    let height =
        (((list.height + list.depth) as f32 * font_size + 2.0 * padding).ceil() as u32).max(1);
    let baseline = (padding + list.height as f32 * font_size).round() as u32;
    Ok(Formula {
        png,
        width,
        height,
        baseline,
    })
}

/// Checks `source` without rendering it.
pub fn check(source: &str) -> Result<(), MathError> {
    if source.len() > MAX_SOURCE_LENGTH {
        return Err(MathError::TooLarge);
    }
    ratex_parser::parser::parse(source)
        .map(|_| ())
        .map_err(|e| MathError::Syntax(clean(&e.to_string())))
}

/// "ParseError at position 7: Unexpected end of input" → "Unexpected end of input (at 7)".
fn clean(message: &str) -> String {
    match message
        .strip_prefix("ParseError at position ")
        .and_then(|rest| rest.split_once(": "))
    {
        Some((position, text)) => format!("{text} (at {position})"),
        None => message
            .strip_prefix("ParseError: ")
            .unwrap_or(message)
            .to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn png_size(png: &[u8]) -> (u32, u32) {
        assert_eq!(&png[1..4], b"PNG");
        let be = |i: usize| u32::from_be_bytes(png[i..i + 4].try_into().unwrap());
        (be(16), be(20))
    }

    #[test]
    fn renders_with_matching_sizes_and_baseline() {
        let f = render(r"\frac{a+b}{c} = e^{i\pi}", 20.0, 0xFF000000).unwrap();
        assert_eq!(png_size(&f.png), (f.width, f.height));
        assert!(f.baseline > 0 && f.baseline < f.height);
        // A fraction reaches below the baseline.
        assert!(f.height - f.baseline > 4);
        let bigger = render(r"\frac{a+b}{c} = e^{i\pi}", 40.0, 0xFF000000).unwrap();
        assert!(bigger.width > f.width * 3 / 2);
    }

    #[test]
    fn reports_syntax_errors() {
        assert_eq!(
            check(r"\frac{1"),
            Err(MathError::Syntax(
                "Unexpected end of input in a macro argument (at 7)".into()
            ))
        );
        assert!(matches!(
            render(r"\nosuchcommand", 20.0, 0xFF000000),
            Err(MathError::Syntax(_))
        ));
        assert_eq!(
            check(&"x".repeat(MAX_SOURCE_LENGTH + 1)),
            Err(MathError::TooLarge)
        );
        assert_eq!(check("x^2"), Ok(()));
    }
}
