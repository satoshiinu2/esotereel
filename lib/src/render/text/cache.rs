use std::{collections::HashMap, sync::Arc};

use crate::{
    project::ids::TextTextureId,
    render::text::{RenderedText, TextRenderer, TextStyle},
};

pub struct TextCache {
    renderer: TextRenderer,
    entries: HashMap<TextTextureId, Arc<RenderedText>>,
}

impl TextCache {
    pub fn get_or_render(&mut self, text: &str, style: &TextStyle) -> (TextTextureId, u32, u32) {
        let id = style.cache_key(text);
        let entry = self
            .entries
            .entry(id)
            .or_insert_with(|| Arc::new(self.renderer.render(text, style)));
        (id, entry.width, entry.height)
    }

    pub fn get(&self, id: TextTextureId) -> Option<Arc<RenderedText>> {
        self.entries.get(&id).cloned()
    }
}
