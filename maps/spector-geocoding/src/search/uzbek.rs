//! Secondary retrieval for profiles declaring Uzbek. No generated spelling
//! becomes a display string, a source alias, or a structured address.
use super::{
    exact, normalize, BooleanQuery, Field, Occur, Place, Query, SearchRequest, TantivyDocument,
    STRING,
};
use std::collections::BTreeSet;
use tantivy::schema::SchemaBuilder;
use unicode_normalization::UnicodeNormalization;

#[derive(Clone, Copy)]
pub(super) struct Keys {
    label: Field,
    phrase: Field,
    street: Field,
}

impl Keys {
    pub(super) fn new(schema: &mut SchemaBuilder) -> Self {
        Self {
            label: schema.add_text_field("uz_label_token", STRING),
            phrase: schema.add_text_field("uz_label_phrase", STRING),
            street: schema.add_text_field("uz_street_token", STRING),
        }
    }

    pub(super) fn index(self, p: &Place, doc: &mut TantivyDocument) {
        let mut words = BTreeSet::new();
        let mut phrases = BTreeSet::new();
        for value in [p.name.as_ref(), p.name_en.as_ref()]
            .into_iter()
            .flatten()
            .chain(p.names_by_locale.values())
            .chain(&p.aliases)
        {
            if let Some(tokens) = folded(value) {
                phrases.insert(tokens.join(" "));
                words.extend(tokens);
            }
        }
        for term in words {
            doc.add_text(self.label, term);
        }
        for phrase in phrases {
            doc.add_text(self.phrase, phrase);
        }
        if let Some(tokens) = p.address.street.as_deref().and_then(folded) {
            for term in tokens {
                doc.add_text(self.street, term);
            }
        }
    }

    /// Called only after the original query has no visible hits. All folded
    /// tokens are mandatory. A single explicit number must be an exact match
    /// in the mapped building field, never a postal code, unit or POI token.
    pub(super) fn fallback(
        self,
        request: &SearchRequest,
        building_field: Field,
        filters: &[(Occur, Box<dyn Query>)],
    ) -> Option<BooleanQuery> {
        if !request.fuzzy || request.structured_address.is_some() {
            return None;
        }
        let words = folded(&request.query)?;
        if words.len() > 8
            || !words
                .iter()
                .any(|w| w.len() >= 3 && w.bytes().all(|b| b.is_ascii_alphabetic()))
        {
            return None;
        }
        let mut clauses = Vec::new();
        let mut number = None;
        for raw in request
            .query
            .split_whitespace()
            .filter(|v| v.chars().any(char::is_numeric))
        {
            if number.is_some()
                || !raw.chars().all(char::is_alphanumeric)
                || !raw.starts_with(|c: char| c.is_ascii_digit())
            {
                return None;
            }
            number = Some(normalize(raw));
        }
        let field = if let Some(number) = number {
            clauses.push((Occur::Must, exact(building_field, &number, 1.)));
            self.street
        } else {
            clauses.push((Occur::Should, exact(self.phrase, &words.join(" "), 12.)));
            self.label
        };
        for word in words
            .iter()
            .filter(|s| !s.bytes().any(|b| b.is_ascii_digit()))
        {
            clauses.push((Occur::Must, exact(field, word, 1.)));
        }
        clauses.extend(filters.iter().map(|(occur, q)| (*occur, q.box_clone())));
        Some(BooleanQuery::new(clauses))
    }
}

/// Transliterate before accent folding so й, ў, ё are not silently reduced
/// to и, у, е. Accept an apostrophe inside an observed word, e.g. Oʻrik.
/// Other scripts disable this retrieval branch instead of losing a token.
fn folded(text: &str) -> Option<Vec<String>> {
    let mut latin = String::with_capacity(text.len());
    let mut chars = text.nfc().flat_map(char::to_lowercase).peekable();
    while let Some(c) = chars.next() {
        if c.is_ascii_alphanumeric() {
            latin.push(c);
            continue;
        }
        latin.push_str(match c {
            'а' => "a",
            'б' => "b",
            'в' => "v",
            'г' | 'ғ' => "g",
            'д' => "d",
            'е' | 'э' => "e",
            'ё' => "yo",
            'ж' => "j",
            'з' => "z",
            'и' | 'ы' => "i",
            'й' => "y",
            'к' => "k",
            'л' => "l",
            'м' => "m",
            'н' => "n",
            'о' | 'ў' => "o",
            'п' => "p",
            'р' => "r",
            'с' => "s",
            'т' => "t",
            'у' => "u",
            'ф' => "f",
            'х' => "x",
            'ц' => "ts",
            'ч' => "ch",
            'ш' => "sh",
            'щ' => "shch",
            'ь' | 'ъ' => "",
            'ю' => "yu",
            'я' => "ya",
            'қ' => "q",
            'ҳ' => "h",
            'ʻ' | 'ʼ' | '‘' | '’' | '\'' | '`' | '´'
                if latin.ends_with(|v: char| v.is_ascii_alphabetic())
                    && chars.peek().is_some_and(|v| v.is_alphabetic()) =>
            {
                ""
            }
            _ if c.is_alphanumeric() => return None,
            _ => " ",
        });
    }
    let words: Vec<_> = latin.split_whitespace().collect();
    let subway = words.iter().any(|w| matches!(*w, "metro" | "metrosi"));
    let tokens: Vec<_> = words
        .into_iter()
        .filter_map(|w| {
            // Only fold generic designations. Never invent a proper name or infer
            // station type merely from the broader transport category.
            let word = match w {
                "station" | "bekat" | "bekati" | "stantsiya" if subway => return None,
                "metrosi" => "metro",
                "kochasi" | "street" | "ulitsa" => "kocha",
                "tumani" | "district" | "rayon" => "tuman",
                "mehmonxonasi" | "gostinitsa" | "otel" | "hotel" => "mehmonxona",
                "masjidi" | "mechet" | "mosque" => "masjid",
                "aeroporti" | "airport" => "aeroport",
                "bozori" | "bazar" | "bazaar" => "bozor",
                "stadioni" | "stadium" => "stadion",
                "maydoni" | "ploshchad" | "square" => "maydon",
                _ => w,
            };
            Some(word.to_owned())
        })
        .collect();
    (!tokens.is_empty()).then_some(tokens)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cross_script_and_keyboard_variants() {
        for (a, b) in [
            ("Қўрғон кўчаси", "Qo‘rg‘on ko'chasi"),
            ("Ғалаба тумани", "Gʻalaba tumani"),
            ("Йўлдош майдони", "Yo’ldosh square"),
            ("Станция метро «Олмазор»", "Metro Olmazor bekati"),
            ("Олмазор метроси", "Olmazor metro station"),
            ("янги шаҳар", "Yangi shahar"),
        ] {
            assert!(folded(a).is_some());
            assert_eq!(folded(a), folded(b), "{a}");
        }
        assert_ne!(folded("Йўлдош"), folded("Иулдош"));
        assert_ne!(folded("Qishloq bekati"), folded("Qishloq metro bekati"));
        assert_eq!(folded("Bekat مطار"), None);
        assert_eq!(folded(" ء "), None);
        assert_eq!(folded(""), None);
    }
}
