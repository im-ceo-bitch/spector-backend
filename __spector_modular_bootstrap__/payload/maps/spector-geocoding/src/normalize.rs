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
            // Treat modifier-letter apostrophes like their keyboard and typographic forms.
            'ʻ' | 'ʼ' => ' ',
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
/// Weak cross-script retrieval key, never a transliterated display address.
/// Deliberately discards short keys and numeric terms; collisions remain possible.
pub fn cross_script_key(word: &str) -> Option<(bool, String)> {
    let ar = word.chars().all(|c| matches!(c, '\u{0621}'..='\u{064a}'));
    let latin = word.bytes().all(|b| b.is_ascii_lowercase());
    if !ar && !latin {
        return None;
    }
    let mut key = String::new();
    if ar {
        let w = word
            .strip_prefix("ال")
            .filter(|s| s.chars().count() >= 3)
            .unwrap_or(word);
        for c in w.chars() {
            key.push_str(match c {
                'ب' => "b",
                'ت' | 'ط' | 'ث' => "t",
                'ج' => "j",
                'ح' | 'ه' => "h",
                'خ' => "x",
                'د' | 'ض' | 'ذ' => "d",
                'ر' => "r",
                'ز' | 'ظ' => "z",
                'س' | 'ص' => "s",
                'ش' => "c",
                'ع' | 'ء' | 'ا' | 'و' | 'ي' | 'ؤ' | 'ئ' => "",
                'غ' => "g",
                'ف' => "f",
                'ق' | 'ك' => "k",
                'ل' => "l",
                'م' => "m",
                'ن' => "n",
                _ => "",
            });
        }
    } else {
        let w = word
            .strip_prefix("al")
            .or_else(|| word.strip_prefix("el"))
            .filter(|s| s.len() >= 3)
            .unwrap_or(word);
        let mut w = w;
        while !w.is_empty() {
            let (n, c) = if w.starts_with("kh") {
                (2, "x")
            } else if w.starts_with("sh") {
                (2, "c")
            } else if w.starts_with("gh") {
                (2, "g")
            } else if w.starts_with("dh") {
                (2, "d")
            } else if w.starts_with("th") {
                (2, "t")
            } else {
                (
                    1,
                    match &w[..1] {
                        "a" | "e" | "i" | "o" | "u" | "w" | "y" => "",
                        "q" => "k",
                        "p" => "b",
                        c => c,
                    },
                )
            };
            key.push_str(c);
            w = &w[n..];
        }
    }
    let mut dedup = String::new();
    for c in key.chars() {
        if !dedup.ends_with(c) {
            dedup.push(c);
        }
    }
    if dedup.len() > 3 && dedup.ends_with('h') {
        dedup.pop();
    }
    (dedup.len() >= 2).then_some((ar, dedup))
}

/// Optional whole-name cross-script key for split/merged transliterated words.
pub fn phrase_key(value: &str) -> Option<(bool, String)> {
    let mut script = None;
    let mut key = String::new();
    for word in value.split_whitespace() {
        if matches!(word, "al" | "el" | "ال") {
            continue;
        }
        let (ar, k) = cross_script_key(word)?;
        if script.is_some_and(|s| s != ar) {
            return None;
        }
        script = Some(ar);
        key.push_str(&k);
    }
    (key.len() >= 4).then_some((script?, key))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn cross_script_keys_are_approximate_and_never_numeric() {
        assert_eq!(cross_script_key("خالد"), Some((true, "xld".into())));
        assert_eq!(cross_script_key("khalid"), Some((false, "xld".into())));
        assert_eq!(cross_script_key("1234"), None);
        assert_eq!(
            phrase_key("المتحف الوطني").unwrap().1,
            phrase_key("al mat haf al watani").unwrap().1
        );
    }
    #[test]
    fn bilingual_and_digit_normalization() {
        assert_eq!(normalize("  مَــكَّة، أَجْيَاد ١٢۳٤"), "مكه اجياد 1234");
        assert_eq!(normalize("HÔTEL – RIYADH"), "hotel riyadh");
        assert_eq!(normalize("ＡＢＣ-۱۲۳۴"), "abc 1234");
    }
}
