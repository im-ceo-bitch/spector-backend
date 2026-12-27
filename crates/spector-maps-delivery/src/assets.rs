//! Verify a trusted asset manifest and preload bounded immutable glyph/sprite files.
use anyhow::{ensure, Context, Result};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::{collections::BTreeMap, fs, path::Path, sync::Arc};
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Manifest {
    schema_version: u32,
    font_stack: String,
    files: BTreeMap<String, String>,
}
#[derive(Clone)]
pub struct Assets {
    pub sha256: String,
    files: Arc<BTreeMap<String, Vec<u8>>>,
}
impl Assets {
    pub fn open(root: &Path, expected: &str) -> Result<Self> {
        let mp = root.join("assets.json");
        ensure!(
            mp.metadata()?.len() <= 512 * 1024,
            "asset manifest too large"
        );
        let bytes = fs::read(mp)?;
        ensure!(
            format!("{:x}", Sha256::digest(&bytes)) == expected,
            "asset manifest hash mismatch"
        );
        let m: Manifest = serde_json::from_slice(&bytes)?;
        ensure!(
            matches!(m.schema_version, 1 | 2)
                && m.font_stack == crate::style::FONT
                && !m.files.is_empty()
                && m.files.len() <= 512,
            "unsupported assets"
        );
        let mut files = BTreeMap::new();
        let mut total = 0u64;
        for (name, sha) in m.files {
            ensure!(
                valid(&name) && crate::model::is_sha(&sha),
                "invalid asset path"
            );
            let p = root.join(&name);
            ensure!(
                p.canonicalize()?.starts_with(root.canonicalize()?) && p.metadata()?.is_file(),
                "invalid asset file"
            );
            let len = p.metadata()?.len();
            total += len;
            ensure!(
                len <= 2 * 1024 * 1024 && total <= 32 * 1024 * 1024,
                "asset budget exceeded"
            );
            let data = fs::read(&p)?;
            ensure!(
                format!("{:x}", Sha256::digest(&data)) == sha,
                "asset hash mismatch: {name}"
            );
            files.insert(name, data);
        }
        for f in [
            "sprite.json",
            "sprite.png",
            "sprite@2x.json",
            "sprite@2x.png",
            "glyphs/0-255.pbf",
        ] {
            files
                .get(f)
                .with_context(|| format!("required asset missing: {f}"))?;
        }
        let assets = Self {
            sha256: expected.into(),
            files: Arc::new(files),
        };
        if m.schema_version == 1 {
            // V1 always required the legacy Arabic ranges even when opened alone.
            assets.validate_locales(None)?;
        }
        Ok(assets)
    }

    /// A minimum range-file check, not a claim of coverage for every glyph.
    /// The full audit lists actual codepoints for comparison with the font PBFs.
    pub(crate) fn validate_locales(&self, locales: Option<&[String]>) -> Result<()> {
        let require = |name: &str| {
            ensure!(
                self.files.contains_key(name),
                "required glyph range missing: {name}"
            );
            Ok::<(), anyhow::Error>(())
        };
        let has = |lang: &str| {
            locales.is_some_and(|ls| ls.iter().any(|l| l.split('-').next() == Some(lang)))
        };
        if locales.is_none() || has("ar") {
            require("glyphs/1536-1791.pbf")?;
            require("glyphs/65024-65279.pbf")?;
        }
        if has("ru")
            || locales.is_some_and(|ls| ls.iter().any(|l| l.split('-').any(|part| part == "Cyrl")))
        {
            require("glyphs/1024-1279.pbf")?;
        }
        if locales.is_some_and(|ls| ls.iter().any(|l| l == "uz" || l.starts_with("uz-Latn"))) {
            require("glyphs/512-767.pbf")?;
        }
        Ok(())
    }
    pub(crate) fn get(&self, name: &str) -> Option<&[u8]> {
        self.files.get(name).map(Vec::as_slice)
    }
}
fn valid(name: &str) -> bool {
    if matches!(
        name,
        "sprite.json" | "sprite.png" | "sprite@2x.json" | "sprite@2x.png"
    ) {
        return true;
    }
    let Some(range) = name
        .strip_prefix("glyphs/")
        .and_then(|s| s.strip_suffix(".pbf"))
    else {
        return false;
    };
    let Some((a, b)) = range.split_once('-') else {
        return false;
    };
    a.parse::<u32>()
        .ok()
        .zip(b.parse::<u32>().ok())
        .is_some_and(|(a, b)| {
            a % 256 == 0 && a <= 65280 && b == a + 255 && range == format!("{a}-{b}")
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn regional_asset_ranges_are_checked_independently() -> Result<()> {
        let root = tempfile::tempdir()?;
        std::fs::create_dir(root.path().join("glyphs"))?;
        let mut files = BTreeMap::new();
        for name in [
            "sprite.json",
            "sprite.png",
            "sprite@2x.json",
            "sprite@2x.png",
            "glyphs/0-255.pbf",
            "glyphs/512-767.pbf",
            "glyphs/1024-1279.pbf",
        ] {
            std::fs::write(root.path().join(name), b"test-only")?;
            files.insert(name, format!("{:x}", Sha256::digest(b"test-only")));
        }
        let open = |schema_version| -> Result<Assets> {
            let bytes = serde_json::to_vec(
                &serde_json::json!({"schema_version":schema_version,"font_stack":crate::style::FONT,"files":files}),
            )?;
            std::fs::write(root.path().join("assets.json"), &bytes)?;
            Assets::open(root.path(), &format!("{:x}", Sha256::digest(&bytes)))
        };
        assert!(open(1).is_err());
        let assets = open(2)?;
        assets.validate_locales(Some(&["uz-Latn".into(), "uz-Cyrl".into(), "ru".into()]))?;
        assert!(assets.validate_locales(None).is_err());
        assert!(assets.validate_locales(Some(&["ar-SA".into()])).is_err());
        Ok(())
    }
}
