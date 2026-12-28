//! Reads the pages of PDF files: the text in them, and how they look.

use crate::web::LARGEST_SIDE;
use hayro::hayro_interpret::font::GlyphRun;
use hayro::hayro_interpret::hayro_cmap::BfString;
use hayro::hayro_interpret::{
    BlendMode, ClipPath, Context, Device, DrawMode, DrawProps, Image, ImageDrawProps, InterpreterCache,
    InterpreterSettings, SoftMask, interpret_page,
};
use hayro::hayro_syntax::Pdf;
use hayro::kurbo::{Affine, BezPath, Point, Rect};
use hayro::vello_cpu::color::palette::css::WHITE;
use hayro::{PixmapSettings, RenderCache, RenderSettings, render};
use image::{DynamicImage, RgbaImage};

/// The longer side of a page without a scan, in pixels
const DRAWN: f32 = 3500.0;

pub struct Book(Pdf);

/// What is on a page
#[derive(Default)]
pub struct Content {
    pub text: String,
    /// Is it mostly a picture? Then the text was recognized by a program.
    pub scan: bool,
    /// Pixels to a point in its sharpest large picture
    sharpness: f64,
}

impl Book {
    pub fn open(bytes: &[u8]) -> Result<Self, String> {
        let book = Pdf::new(bytes.to_vec()).map_err(|e| format!("This PDF can't be read: {e}."))?;
        if book.pages().is_empty() { Err("This PDF has no pages that can be read.".into()) } else { Ok(Book(book)) }
    }

    pub fn len(&self) -> usize {
        self.0.pages().len()
    }

    /// The pages from one on, with their numbers. The fonts are kept from page to page.
    pub fn contents(&self, from: usize) -> impl Iterator<Item = (usize, Content)> {
        let cache = InterpreterCache::new();
        (from.max(1)..=self.len()).map(move |number| (number, self.content(number, &cache)))
    }

    fn content<'a>(&'a self, number: usize, cache: &InterpreterCache<'a>) -> Content {
        let page = &self.0.pages()[number - 1];
        let (width, height) = page.render_dimensions();
        let area = Rect::new(0.0, 0.0, width.into(), height.into());
        let transform = hayro::hayro_interpret::TransformExt::to_kurbo(&page.initial_transform(true));
        let mut context = Context::new(transform, area, cache, page.xref(), InterpreterSettings::default());
        let mut reader = Reader { area, ..Default::default() };
        interpret_page(page, &mut context, &mut reader);
        // letters without a meaning are only shapes
        if reader.unknown * 4 > reader.known {
            reader.content.text.clear();
        }
        reader.content
    }

    /// How a page looks, as large as the scan on it
    pub fn picture(&self, number: usize) -> Result<DynamicImage, String> {
        let page = self.0.pages().get(number - 1);
        let page = page.ok_or_else(|| format!("This PDF has only {} pages.", self.len()))?;
        let content = self.content(number, &InterpreterCache::new());
        let (width, height) = page.render_dimensions();
        let side = width.max(height).max(1.0);
        let scale = if content.sharpness > 0.0 { content.sharpness as f32 } else { DRAWN / side };
        let scale = scale.min(LARGEST_SIDE / side);
        let size = PixmapSettings { x_scale: scale, y_scale: scale, bg_color: WHITE };
        let settings = InterpreterSettings::default();
        let page = render(page, &RenderCache::new(), &settings, &RenderSettings::default(), &size);
        let picture = RgbaImage::from_raw(page.width().into(), page.height().into(), page.data_as_u8_slice().to_vec());
        Ok(picture.ok_or("This page can't be shown.")?.into())
    }
}

#[derive(Default)]
struct Reader {
    content: Content,
    area: Rect,
    /// How much of the page its pictures cover
    covered: f64,
    known: usize,
    unknown: usize,
    /// Where the last letter is, how wide it is, and which one
    last: Option<(Affine, f64, String)>,
    /// The first letter of the last piece of text
    piece: Option<(Point, String)>,
}

impl Reader {
    /// Spaces and lines have to be told from where the letters are
    fn letter(&mut self, place: Affine, width: f64, letter: String) {
        let text = &mut self.content.text;
        if let Some((last, wide, _)) = &self.last {
            // seen from the last letter, in parts of its size, so that turned pages read as others do
            let at = last.inverse() * place.translation().to_point() - Point::new(*wide, 0.0);
            let (along, down) = (at.x / 1000.0, at.y / 1000.0);
            if down.abs() > 0.5 || along < -1.0 {
                text.truncate(text.trim_end_matches(' ').len());
                text.push('\n');
            } else if along > 2.5 {
                text.push_str(" | "); // the next column
            } else if along > 0.15 && !text.ends_with(char::is_whitespace) && !letter.starts_with(char::is_whitespace) {
                text.push(' ');
            }
        }
        if !(letter.trim().is_empty() && text.ends_with(char::is_whitespace)) {
            text.push_str(&letter);
        }
        if place.determinant().abs() > 1e-12 {
            self.last = Some((place, width, letter));
        }
    }
}

impl Device<'_> for Reader {
    fn draw_glyph_run(&mut self, run: &GlyphRun<'_, '_>, props: DrawProps<'_>, _: &DrawMode) {
        for (i, glyph) in run.glyphs().iter().enumerate() {
            let letter = match glyph.as_unicode() {
                Some(BfString::Char(c)) => c.to_string(),
                Some(BfString::String(text)) => text,
                None => String::new(),
            };
            if letter.is_empty() || letter.chars().any(|c| c.is_control() || c == '\u{fffd}') {
                self.unknown += 1;
                continue;
            }
            self.known += 1;
            let place = props.transform * glyph.transform();
            if i == 0 {
                // bold letters can be drawn twice, and outlines after the letters
                let start = place.translation().to_point();
                let near = 100.0 * place.determinant().abs().sqrt();
                if self.piece.as_ref().is_some_and(|(at, first)| *first == letter && at.distance(start) < near) {
                    return;
                }
                self.piece = Some((start, letter.clone()));
            }
            let width = match &**glyph {
                hayro::hayro_interpret::font::Glyph::Outline(glyph) => glyph.advance_width(),
                hayro::hayro_interpret::font::Glyph::Type3(glyph) => glyph.advance_width(),
            };
            self.letter(place, width.unwrap_or(500.0).into(), letter);
        }
    }

    fn draw_image(&mut self, image: Image<'_, '_>, props: ImageDrawProps<'_>) {
        let whole = Rect::new(0.0, 0.0, image.width().into(), image.height().into());
        let place = props.transform.transform_rect_bbox(whole).intersect(self.area);
        let part = place.area() / self.area.area().max(1.0);
        self.covered += part;
        self.content.scan = self.covered > 0.4;
        if part > 0.02 {
            let [a, b, ..] = props.transform.as_coeffs();
            self.content.sharpness = self.content.sharpness.max(1.0 / a.hypot(b).max(1e-3));
        }
    }

    fn draw_path(&mut self, _: &BezPath, _: DrawProps<'_>, _: &DrawMode) {}
    fn push_clip_path(&mut self, _: &ClipPath) {}
    fn push_transparency_group(&mut self, _: f32, _: Option<SoftMask<'_>>, _: BlendMode, _: bool, _: bool) {}
    fn pop_clip(&mut self) {}
    fn pop_transparency_group(&mut self) {}
}
