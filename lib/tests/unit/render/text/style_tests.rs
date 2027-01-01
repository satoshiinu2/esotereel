use super::*;

#[test]
fn missing_fields_are_filled_from_default() {
    let style: TextStyle = serde_json::from_str(r##"{"size": 32}"##).unwrap();
    assert_eq!(style.size, 32.0);
    assert_eq!(style.font, "");
    assert_eq!(style.weight, 400);
    assert!(!style.italic);
    assert_eq!(style.align, TextAlign::Left);
    assert_eq!(style.color.r, 1.0);
}

#[test]
fn unknown_field_is_rejected() {
    let result: Result<TextStyle, _> = serde_json::from_str(r##"{"colour": "#FF0000"}"##);
    assert!(result.is_err());
}

#[test]
fn color_accepts_hex_string() {
    let style: TextStyle = serde_json::from_str(r##"{"color": "#FF8000"}"##).unwrap();
    assert_eq!(style.color.r, 1.0);
    assert!((style.color.g - 128.0 / 255.0).abs() < f32::EPSILON);
    assert_eq!(style.color.b, 0.0);
    assert_eq!(style.color.a, 1.0);
}

#[test]
fn cache_key_is_stable_and_style_sensitive() {
    let style = TextStyle::default();
    assert_eq!(style.cache_key("Text"), style.cache_key("Text"));
    assert_ne!(style.cache_key("Text"), style.cache_key("text"));

    let bigger = TextStyle {
        size: 65.0,
        ..TextStyle::default()
    };
    assert_ne!(style.cache_key("Text"), bigger.cache_key("Text"));
}
