use std::{collections::HashMap, sync::Arc};

use crate::render::text::{RenderedText, TextRenderer, TextStyle, TextTextureId};

pub struct TextCache {
    // FontSystem 生成が重いため初回描画まで遅延
    renderer: Option<TextRenderer>,
    entries: HashMap<TextTextureId, Arc<RenderedText>>,
}

impl TextCache {
    pub fn new() -> Self {
        Self {
            renderer: None,
            entries: HashMap::new(),
        }
    }

    pub fn get_or_render(&mut self, text: &str, style: &TextStyle) -> (TextTextureId, u32, u32) {
        let id = style.cache_key(text);
        if !self.entries.contains_key(&id) {
            let renderer = self.renderer.get_or_insert_with(TextRenderer::new);
            let rendered = renderer.render(text, style);
            self.entries.insert(id, Arc::new(rendered));
        }
        let entry = &self.entries[&id];
        (id, entry.width, entry.height)
    }

    pub fn get(&self, id: TextTextureId) -> Option<Arc<RenderedText>> {
        self.entries.get(&id).cloned()
    }

    pub fn dimensions(&self, id: TextTextureId) -> Option<(u32, u32)> {
        self.entries
            .get(&id)
            .map(|entry| (entry.width, entry.height))
    }
}

impl Default for TextCache {
    fn default() -> Self {
        Self::new()
    }
}
