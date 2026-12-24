//! Links that open a planet in the browser version.
//!
//! The planet travels in the address itself, after `#planet=`: the settings
//! that an empty planet file does not already give, as base64url JSON. Browsers do not
//! send that part to the server, so nothing is uploaded.

use crate::planet_file::{self, PlanetFile};
use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use serde_json::{Map, Value};

/// The published browser version.
pub const BROWSER_URL: &str = "https://ra100.github.io/planet-gen/";

const KEY: &str = "planet=";

fn fields(file: &PlanetFile) -> Result<Map<String, Value>, String> {
    match serde_json::to_value(file).map_err(|e| e.to_string())? {
        Value::Object(fields) => Ok(fields),
        _ => Err("a planet file is not a JSON object".to_owned()),
    }
}

/// The address that opens `file`, as seen now, on the page at `base`.
pub fn link(base: &str, file: &PlanetFile) -> Result<String, String> {
    let factory = fields(&planet_file::empty()?)?;
    let mut changed = fields(file)?;
    changed.retain(|name, value| factory.get(name) != Some(value));
    let json = Value::Object(changed).to_string();
    Ok(format!("{base}#{KEY}{}", URL_SAFE_NO_PAD.encode(json)))
}

/// The planet in an address fragment (with or without its `#`), or `None`
/// when it carries none. Checked like a file, since anyone can write a link.
pub fn planet_in_fragment(fragment: &str) -> Option<Result<PlanetFile, String>> {
    let encoded = fragment.trim_start_matches('#').strip_prefix(KEY)?;
    Some(
        URL_SAFE_NO_PAD
            .decode(encoded)
            .ok()
            .and_then(|bytes| String::from_utf8(bytes).ok())
            .ok_or_else(|| "the link is damaged or incomplete".to_owned())
            .and_then(|json| planet_file::checked_load(&json)),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn opened(link: &str) -> Result<PlanetFile, String> {
        let (_, fragment) = link.split_once('#').expect("a link has a fragment");
        planet_in_fragment(fragment).expect("a link carries a planet")
    }

    #[test]
    fn every_preset_survives_a_link() {
        for name in crate::presets::PRESETS {
            let mut file = crate::presets::preset_file(name);
            file.planet_name = "Žižkov & moon #2".to_owned();
            file.rot = [[0.6, 0.0, 0.8], [0.0, 1.0, 0.0], [-0.8, 0.0, 0.6]];
            let link = link(BROWSER_URL, &file).expect("settings serialize");
            assert_eq!(opened(&link), Ok(file), "{name}");
            assert!(link.len() < 2000, "{name}: {} characters", link.len());
        }
    }

    #[test]
    fn a_link_uses_only_characters_that_chats_keep_together() {
        let file = crate::presets::preset_file("SATURN");
        let link = link("", &file).expect("settings serialize");
        assert!(
            link[1..]
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || "-_=".contains(c))
        );
    }

    #[test]
    fn other_fragments_and_broken_links_are_told_apart() {
        assert!(planet_in_fragment("").is_none());
        assert!(planet_in_fragment("#about").is_none());
        assert!(planet_in_fragment("#planet=%%%").is_some_and(|r| r.is_err()));
        let impossible = URL_SAFE_NO_PAD.encode(r#"{"mass_earth":-1}"#);
        assert!(planet_in_fragment(&format!("planet={impossible}")).is_some_and(|r| r.is_err()));
    }
}
