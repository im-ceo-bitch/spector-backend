//! Syntax for exact structured address fields after Unicode normalization.
//! These are conservative input grammars, never assertions that an address exists.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AddressRules {
    digits: Option<usize>,
    letter_suffix: bool,
}

impl AddressRules {
    /// Keep the numerical, variable-length search accepted by the v1 API.
    pub const fn legacy() -> Self {
        Self {
            digits: None,
            letter_suffix: false,
        }
    }

    /// Unknown countries retain numerical search until an explicit grammar is supplied.
    pub fn for_country(country_iso: &str) -> Self {
        match country_iso {
            "SA" => Self {
                digits: Some(5),
                letter_suffix: false,
            },
            "UZ" => Self {
                digits: Some(6),
                letter_suffix: true,
            },
            _ => Self::legacy(),
        }
    }

    pub fn postcode(self, normalized: &str) -> bool {
        (1..=16).contains(&normalized.len())
            && self.digits.is_none_or(|n| n == normalized.len())
            && normalized.bytes().all(|c| c.is_ascii_digit())
    }

    /// Preserve a single optional Latin/Cyrillic suffix. Do not strip units,
    /// punctuation, or misinterpret arbitrary text as a building number.
    pub fn building(self, normalized: &str) -> bool {
        let mut digits = normalized;
        if self.letter_suffix {
            if let Some((i, c)) = normalized.char_indices().next_back() {
                if c.is_ascii_alphabetic()
                    || matches!(
                        c,
                        'А'..='я' | 'Ё' | 'ё' | 'Ў' | 'ў' | 'Ғ' | 'ғ' | 'Қ' | 'қ' | 'Ҳ' | 'ҳ'
                    )
                {
                    digits = &normalized[..i];
                }
            }
        }
        !digits.is_empty()
            && normalized.chars().count() <= 16
            && digits.bytes().all(|b| b.is_ascii_digit())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn separate_numeric_and_suffixed_address_grammars() {
        let legacy = AddressRules::legacy();
        let sa = AddressRules::for_country("SA");
        let uz = AddressRules::for_country("UZ");
        for s in ["12a", "12A", "9б", "12Ғ"] {
            assert!(uz.building(s));
            assert!(!sa.building(s));
            assert!(!legacy.building(s));
        }
        assert!(legacy.postcode("123456"));
        assert!(sa.postcode("12345"));
        assert!(!sa.postcode("123456"));
        assert!(uz.postcode("010123"));
        assert!(!uz.postcode("10123"));
        for rules in [legacy, sa, uz] {
            assert!(rules.building("12"));
            for s in [
                "",
                "A",
                "12AB",
                "12/1",
                "A2",
                "12 A",
                "12!",
                "12\0",
                "12345678901234567",
            ] {
                assert!(!rules.building(s));
                assert!(!rules.postcode(s));
            }
        }
    }
}
