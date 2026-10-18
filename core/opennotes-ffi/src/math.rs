use crate::{CoreError, Result};

/// An inline formula rendered to a transparent PNG; sizes in pixels.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct RenderedFormula {
    pub png: Vec<u8>,
    pub width: u32,
    pub height: u32,
    /// Distance from the top of the image to the text baseline.
    pub baseline: u32,
}

/// Renders the LaTeX `source` of a `math` span at `font_size` pixels per em in `color`
/// (`0xAARRGGBB`). Fails with `InvalidData` (the message describes the syntax error).
#[uniffi::export]
pub fn render_formula(source: String, font_size: f32, color: u32) -> Result<RenderedFormula> {
    let f =
        opennotes_math::render(&source, font_size, color).map_err(|e| CoreError::InvalidData {
            details: e.to_string(),
        })?;
    Ok(RenderedFormula {
        png: f.png,
        width: f.width,
        height: f.height,
        baseline: f.baseline,
    })
}

/// The syntax error of a formula source, or `None` if it is valid.
#[uniffi::export]
pub fn formula_error(source: String) -> Option<String> {
    opennotes_math::check(&source).err().map(|e| e.to_string())
}
