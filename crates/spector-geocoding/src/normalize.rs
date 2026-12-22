//! Search-only normalization; display strings and source IDs stay unchanged.
use unicode_normalization::{char::is_combining_mark, UnicodeNormalization};
pub fn normalize(text: &str) -> String {
    let mut result = String::with_capacity(text.len());
    for c in text.nfkd().flat_map(char::to_lowercase) {
        if is_combining_mark(c)
            || matches!(
                c,
                '\u{0640}' | '\u{200c}' | '\u{200d}' | '\u{200e}' | '\u{200f}' | '\u{061c}'
            )
        {
            continue;
        }
        let c = match c {
            'أ' | 'إ' | 'آ' | 'ٱ' => 'ا',
            'ى' | 'ی' => 'ي',
            'ة' => 'ه',
            'ک' => 'ك',
            '\u{0660}'..='\u{0669}' => char::from_u32(c as u32 - 0x0660 + 48).unwrap(),
            '\u{06f0}'..='\u{06f9}' => char::from_u32(c as u32 - 0x06f0 + 48).unwrap(),
            _ => c,
        };
        if c.is_alphanumeric() {
            result.push(c);
        } else if !result.is_empty() && !result.ends_with(' ') {
            result.push(' ');
        }
    }
    if result.ends_with(' ') {
        result.pop();
    }
    result
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn bilingual_and_digit_normalization() {
        assert_eq!(normalize("  مَــكَّة، أَجْيَاد ١٢۳٤"), "مكه اجياد 1234");
        assert_eq!(normalize("HÔTEL – RIYADH"), "hotel riyadh");
        assert_eq!(normalize("ＡＢＣ-۱۲۳۴"), "abc 1234");
    }
}
