use esotereel_lib::plugin::property::value::FieldTypeKind;

/// Int/Float kind が宣言する min/max。
///
/// kind が Int/Float でない場合や bound が未宣言の場合は `None` になる。
/// C ABI 構造体への展開は `esotereel_gui_lib_c` 側で行う。
#[derive(Clone, Copy, Default, Debug, PartialEq)]
pub struct NumericRange {
    pub min_int: Option<i64>,
    pub max_int: Option<i64>,
    pub min_float: Option<f64>,
    pub max_float: Option<f64>,
}

impl NumericRange {
    pub fn from_kind(kind: &FieldTypeKind) -> Self {
        match kind {
            FieldTypeKind::Int { min, max } => Self {
                min_int: *min,
                max_int: *max,
                ..Self::default()
            },
            FieldTypeKind::Float { min, max, .. } => Self {
                min_float: *min,
                max_float: *max,
                ..Self::default()
            },
            _ => Self::default(),
        }
    }
}

#[cfg(test)]
mod tests {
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
}
