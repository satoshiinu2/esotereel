use cosmic_text::{Attrs, Buffer, Color, Family, FontSystem, Metrics, Shaping, SwashCache};

pub mod style;

pub struct TextRenderer {
    font_system: FontSystem,
    swash_cache: SwashCache,
}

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

    pub fn render(&mut self, text: &str, size: f32) -> RenderedText {
        let metrics = Metrics::new(size, size * 1.2);
        let mut buffer = Buffer::new(&mut self.font_system, metrics);
        let mut buffer = buffer.borrow_with(&mut self.font_system);
        buffer.set_size(None, None);

        let attrs = Attrs::new().family(Family::SansSerif);
        buffer.set_text(text, &attrs, Shaping::Advanced, None);
        buffer.shape_until_scroll(true);

        let mut width = 0.0f32;
        let mut lines = 0u32;
        for run in buffer.layout_runs() {
            width = width.max(run.line_w);
            lines += 1;
        }
        let width = (width.ceil() as u32).max(1);
        let height = ((lines as f32 * metrics.line_height).ceil() as u32).max(1);
        let mut rgba = vec![0u8; (width * height * 4) as usize];

        buffer.draw(
            &mut self.swash_cache,
            Color::rgb(0xFF, 0xFF, 0xFF),
            |x, y, w, h, color| {
                let a = color.a() as f32 / 255.0;
                for dy in 0..h as i32 {
                    for dx in 0..w as i32 {
                        let (px, py) = (x + dx, y + dy);
                        if px < 0 || py < 0 || px >= width as i32 || py >= height as i32 {
                            continue;
                        }
                        let i = ((py as u32 * width + px as u32) * 4) as usize;
                        for (dst, src) in
                            rgba[i..i + 3]
                                .iter_mut()
                                .zip([color.r(), color.g(), color.b()])
                        {
                            *dst = (src as f32 * a + *dst as f32 * (1.0 - a)) as u8;
                        }
                        rgba[i + 3] = (255.0 * a + rgba[i + 3] as f32 * (1.0 - a)) as u8;
                    }
                }
            },
        );

        RenderedText {
            width,
            height,
            rgba,
        }
    }
}
