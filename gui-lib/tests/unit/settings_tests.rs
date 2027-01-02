use super::*;

#[test]
fn numeric_range_int_with_bounds() {
    let range = NumericRange::from_kind(&FieldTypeKind::Int {
        min: Some(0),
        max: Some(100),
    });
    assert_eq!(range.min_int, Some(0));
    assert_eq!(range.max_int, Some(100));
    assert_eq!(range.min_float, None);
    assert_eq!(range.max_float, None);
}

#[test]
fn numeric_range_int_without_bounds_is_none() {
    let range = NumericRange::from_kind(&FieldTypeKind::Int {
        min: None,
        max: None,
    });
    assert_eq!(range, NumericRange::default());
}

#[test]
fn numeric_range_float_with_bounds() {
    let range = NumericRange::from_kind(&FieldTypeKind::Float {
        min: Some(0.0),
        max: Some(1.0),
        step: 0.01,
    });
    assert_eq!(range.min_int, None);
    assert_eq!(range.max_int, None);
    assert_eq!(range.min_float, Some(0.0));
    assert_eq!(range.max_float, Some(1.0));
}

#[test]
fn numeric_range_non_numeric_kind_is_none() {
    let range = NumericRange::from_kind(&FieldTypeKind::Bool);
    assert_eq!(range, NumericRange::default());
}
