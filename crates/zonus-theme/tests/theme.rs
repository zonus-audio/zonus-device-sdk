//! The data is well formed: every built-in is a JSON object named as it is listed, with the
//! sections a theme file has. That the values are the app's is the app's test.

#[test]
fn every_built_in_theme_is_a_named_theme_file() {
    for b in zonus_theme::BUILT_IN {
        let v: serde_json::Value = serde_json::from_str(b.json).expect("JSON");
        let colours = v["colours"].as_object().map_or(0, |c| c.len());
        let text = v["text"].as_object().map_or(0, |c| c.len());
        println!(
            "{}: {colours} colours, {text} text styles, {} bytes",
            b.name,
            b.json.len()
        );
        assert_eq!(v["name"], b.name, "named as listed");
        assert!(
            colours > 50 && text > 5,
            "{}: a resolved theme has every token",
            b.name
        );
        assert!(v.get("base").is_none(), "{}: resolved, no base", b.name);
    }
    assert_eq!(
        zonus_theme::built_in(zonus_theme::DEFAULT),
        Some(zonus_theme::BUILT_IN[0].json)
    );
    assert_eq!(
        zonus_theme::file_name("High Contrast"),
        "high-contrast.json"
    );
}
