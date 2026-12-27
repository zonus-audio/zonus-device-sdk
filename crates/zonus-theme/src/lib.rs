//! The Zonus themes as data: the built-in Dark, Light and High Contrast, each a theme file of
//! every token, resolved (no base left to look up), in the schema `zonus-ui`'s `Theme::to_json`
//! writes and `ThemeSet::parse` reads. What a device editor wears outside Zonus (default Dark),
//! and what Zonus sends a device through `theme/1` is the same shape.
//!
//! **The source is the Zonus app** (`rs/crates/zonus-app-ui`, `theme.rs` and `theme_set.rs`, the
//! person's decision of 2026-10-30): these files are what it generates, and a test there fails when
//! they and the app's themes part, saying how to write them again. Nothing here depends on the
//! toolkit, so a device library pays only for the strings.

/// A built-in theme: its name and its file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BuiltIn {
    pub name: &'static str,
    pub json: &'static str,
}

/// The theme a device editor wears when nothing else says: outside Zonus, with no choice saved.
pub const DEFAULT: &str = "Dark";

/// The built-in themes, Dark first.
pub const BUILT_IN: [BuiltIn; 3] = [
    BuiltIn {
        name: "Dark",
        json: include_str!("../themes/dark.json"),
    },
    BuiltIn {
        name: "Light",
        json: include_str!("../themes/light.json"),
    },
    BuiltIn {
        name: "High Contrast",
        json: include_str!("../themes/high-contrast.json"),
    },
];

/// The file of the built-in theme `name`.
pub fn built_in(name: &str) -> Option<&'static str> {
    BUILT_IN.iter().find(|b| b.name == name).map(|b| b.json)
}

/// The file name a built-in theme is kept under in `themes/` ("High Contrast" is
/// `high-contrast.json`): what the app's test writes when the files are regenerated.
pub fn file_name(name: &str) -> String {
    format!("{}.json", name.to_lowercase().replace(' ', "-"))
}
