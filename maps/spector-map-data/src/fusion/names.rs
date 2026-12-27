//! Deliberately conservative localized comparison. No automatic
//! transliteration, token reordering, stopword stripping, or phonetic matching.
use super::policy::Policy;
use serde_json::Value;
use std::collections::BTreeSet;
use unicode_normalization::UnicodeNormalization;

pub(super) fn normalize(s: &str) -> String {
    let mut result = String::new();
    let mut space = false;
    for c in s.nfkc().flat_map(char::to_lowercase) {
        let c = match c {
            '\u{0640}'
            | '\u{0610}'..='\u{061a}'
            | '\u{064b}'..='\u{065f}'
            | '\u{0670}'
            | '\u{06d6}'..='\u{06ed}'
            | '\u{200c}'
            | '\u{200d}' => continue,
            'أ' | 'إ' | 'آ' | 'ٱ' => 'ا',
            '٠'..='٩' => char::from_u32(c as u32 - '٠' as u32 + '0' as u32).unwrap(),
            '۰'..='۹' => char::from_u32(c as u32 - '۰' as u32 + '0' as u32).unwrap(),
            _ => c,
        };
        if c.is_alphanumeric() {
            if space && !result.is_empty() {
                result.push(' ');
            }
            space = false;
            result.push(c);
        } else if unicode_normalization::char::is_combining_mark(c) {
            // Keep non-Arabic marks; do not silently equate distinct Latin words.
            result.push(c);
        } else {
            space = true;
        }
    }
    result
}

pub(super) fn names(r: &crate::model::Record, osm: bool, policy: &Policy) -> Vec<String> {
    let mut set = BTreeSet::new();
    let mut add = |v: Option<&Value>| {
        if let Some(s) = v.and_then(Value::as_str).filter(|s| s.len() <= 512) {
            let s = normalize(s);
            if s.chars().filter(|c| c.is_alphanumeric()).count() >= 3
                && s.len() <= 512
                && !generic(&s)
            {
                set.insert(s);
            }
        }
    };
    if osm {
        for key in &policy.osm_keys {
            add(r.properties.get(key));
        }
    } else if let Some(v) = r.properties.get("names") {
        add(v.get("primary"));
        if let Some(common) = v.get("common") {
            for locale in &policy.common {
                add(common.get(locale));
            }
            // Parquet MAP fields may be encoded as a list of key/value entries.
            if let Some(items) = common.as_array() {
                for item in items.iter().take(256) {
                    if let Some((key, value)) =
                        item.as_array().and_then(|a| a.first().zip(a.get(1)))
                    {
                        if key.as_str().is_some_and(|k| policy.common.contains(k)) {
                            add(Some(value));
                        }
                    } else if item
                        .get("key")
                        .and_then(Value::as_str)
                        .is_some_and(|k| policy.common.contains(k))
                    {
                        add(item.get("value"));
                    }
                }
            }
        }
    }
    set.into_iter().take(16).collect()
}

fn generic(s: &str) -> bool {
    matches!(
        s,
        "mosque"
            | "masjid"
            | "مسجد"
            | "جامع"
            | "restaurant"
            | "مطعم"
            | "cafe"
            | "coffee"
            | "مقهى"
            | "كوفي"
            | "pharmacy"
            | "صيدلية"
            | "hotel"
            | "فندق"
            | "school"
            | "مدرسة"
            | "hospital"
            | "مستشفى"
            | "bakery"
            | "مخبز"
            | "supermarket"
            | "سوبر ماركت"
            | "بقالة"
            | "bank"
            | "بنك"
            | "shop"
            | "متجر"
            | "park"
            | "حديقة"
            // Category labels alone provide no cross-source identity evidence.
            | "mehmonxona" | "меҳмонхона" | "отель" | "гостиница"
            | "restoran" | "ресторан" | "kafe" | "кафе"
            | "dorixona" | "дорихона" | "аптека"
            | "maktab" | "мактаб" | "школа"
            | "shifoxona" | "шифохона" | "больница"
            | "масжид" | "мечеть" | "банк" | "парк"
            | "магазин" | "дўкон" | "do kon" | "doʻkon" | "doʼkon"
            | "супермаркет" | "пекарня" | "nonvoyxona" | "нонвойхона"
    )
}

pub(super) fn exact(a: &[String], b: &[String]) -> bool {
    a.iter().any(|n| b.binary_search(n).is_ok())
}

pub(super) fn fuzzy(a: &[String], b: &[String]) -> bool {
    a.iter().any(|x| {
        b.iter().any(|y| {
            // Long names only, and identical digit sequences (branch numbers matter).
            x.chars().count() >= 8
                && y.chars().count() >= 8
                && x.chars()
                    .filter(char::is_ascii_digit)
                    .eq(y.chars().filter(char::is_ascii_digit))
                && strsim::normalized_levenshtein(x, y) >= 0.90
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn arabic_and_latin() {
        assert_eq!(normalize("مَسْجِدُ الإمَام ـ ١٢"), "مسجد الامام 12");
        assert_eq!(normalize("  KING—Fahd  Café "), "king fahd café");
        assert_ne!(normalize("مدرسة"), normalize("مدرسه"));
        assert_ne!(normalize("café"), normalize("cafe"));
        assert!(!fuzzy(&["city branch 1".into()], &["city branch 2".into()]));
    }
}
