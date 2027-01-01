use cosmic_text::{
    Align, Attrs, Buffer, Color, Family, FontSystem, Metrics, Shaping, Style, SwashCache, Weight,
};

pub mod cache;
pub mod style;

pub use style::{TextAlign, TextStyle};

#[repr(transparent)]
#[derive(Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Clone, Copy)]
pub struct TextTextureId(u64);

/// `get_text_texture` の返り値。寸法は焼き上がり時点の実寸
#[derive(Debug, Clone, Copy)]
pub struct TextTextureHandle {
    pub id: TextTextureId,
    pub width: u32,
    pub height: u32,
}

pub struct TextRenderer {
    font_system: FontSystem,
    swash_cache: SwashCache,
}

/// ラスタライズ結果。RGBA は straight alpha
/// （GPU の `ALPHA_BLENDING` 前提）
pub struct RenderedText {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

impl TextRenderer {
    pub fn new() -> Self {
        Self {
            font_system: FontSystem::new(),
            swash_cache: SwashCache::new(),
        }
    }

    pub fn render(&mut self, text: &str, style: &TextStyle) -> RenderedText {
        // idk this shit
        let style = style.normalized();
        let metrics = Metrics::new(style.size, style.size * 1.2);
        let mut buffer = Buffer::new(&mut self.font_system, metrics);
        let mut buffer = buffer.borrow_with(&mut self.font_system);
        buffer.set_size(None, None);

        let family = if style.font.is_empty() {
            Family::SansSerif
        } else {
            Family::Name(&style.font)
        };
        let to_u8 = |v: f32| (v * 255.0).round() as u8;
        let attrs = Attrs::new()
            .family(family)
            .weight(Weight(style.weight))
            .style(if style.italic {
                Style::Italic
            } else {
                Style::Normal
            })
            .color(Color::rgba(
                to_u8(style.color.r),
                to_u8(style.color.g),
                to_u8(style.color.b),
                to_u8(style.color.a),
            ));
        let align = match style.align {
            TextAlign::Left => Align::Left,
            TextAlign::Center => Align::Center,
            TextAlign::Right => Align::Right,
        };
        buffer.set_text(text, &attrs, Shaping::Advanced, Some(align));
        buffer.shape_until_scroll(true);

        let mut width = 0.0f32;
        let mut lines = 0u32;
        for run in buffer.layout_runs() {
            width = width.max(run.line_w);
            lines += 1;
        }
        let width = (width.ceil() as u32).max(1);
        let height = ((lines as f32 * metrics.line_height).ceil() as u32).max(1);

        // 重なり合成のため premultiplied で積み、最後に straight へ戻す
        let mut accum = vec![0.0f32; (width * height * 4) as usize];
        buffer.draw(
            &mut self.swash_cache,
            Color::rgb(0xFF, 0xFF, 0xFF),
            |x, y, w, h, color| {
                let a = color.a() as f32 / 255.0;
                let src = [
                    color.r() as f32 / 255.0 * a,
                    color.g() as f32 / 255.0 * a,
                    color.b() as f32 / 255.0 * a,
                    a,
                ];
                for dy in 0..h as i32 {
                    for dx in 0..w as i32 {
                        let (px, py) = (x + dx, y + dy);
                        if px < 0 || py < 0 || px >= width as i32 || py >= height as i32 {
                            continue;
                        }
                        let i = ((py as u32 * width + px as u32) * 4) as usize;
                        for (dst, s) in accum[i..i + 4].iter_mut().zip(src) {
                            *dst = s + *dst * (1.0 - a);
                        }
                    }
                }
            },
        );

        let mut rgba = vec![0u8; accum.len()];
        for (dst, src) in rgba.chunks_exact_mut(4).zip(accum.chunks_exact(4)) {
            let a = src[3];
            if a > 0.0 {
                for (d, s) in dst[..3].iter_mut().zip(&src[..3]) {
                    *d = ((s / a).clamp(0.0, 1.0) * 255.0).round() as u8;
                }
                dst[3] = (a.clamp(0.0, 1.0) * 255.0).round() as u8;
            }
        }

        RenderedText {
            width,
            height,
            rgba,
        }
    }
}
