use serde::Deserialize;

#[derive(Deserialize)]
#[serde(default, deny_unknown_fields)]
struct TextStyle {
    font: String,
    size: f32,
    weight: u16,
    italic: bool,
}

impl Default for TextStyle {
    fn default() -> Self {
        Self {
            font: String::new(),
            size: 64.0,
            weight: 400,
            italic: false,
        }
    }
}
