use std::{collections::HashMap, fs, path::Path};

#[test]
fn index_theme_directories_and_scalable_min_sizes_are_consistent() {
    let index_path =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data/icons/Meridian/index.theme");
    let text = fs::read_to_string(&index_path).expect("Meridian index.theme exists");

    let mut sections: HashMap<String, HashMap<String, String>> = HashMap::new();
    let mut current: Option<String> = None;
    for line in text.lines() {
        if let Some(name) = line
            .strip_prefix('[')
            .and_then(|line| line.strip_suffix(']'))
        {
            current = Some(name.to_owned());
            sections.entry(name.to_owned()).or_default();
        } else if let (Some(section), Some((key, value))) = (&current, line.split_once('=')) {
            sections
                .entry(section.clone())
                .or_default()
                .insert(key.to_owned(), value.to_owned());
        }
    }

    let listed: Vec<&str> = sections["Icon Theme"]["Directories"]
        .split(',')
        .filter(|dir| !dir.is_empty())
        .collect();
    for dir in &listed {
        assert!(
            sections.contains_key(*dir),
            "Directories lists `{dir}` without a matching section"
        );
    }
    for section in sections.keys() {
        if section != "Icon Theme" {
            assert!(
                listed.contains(&section.as_str()),
                "section `[{section}]` is missing from Directories"
            );
        }
    }

    for context in ["places", "mimetypes", "devices", "status"] {
        let scalable = format!("scalable/{context}");
        let min_size = sections[&scalable].get("MinSize").map(String::as_str);
        assert_eq!(
            min_size,
            Some("28"),
            "[{scalable}] must set MinSize=28 so 16-27 px sizes resolve to fixed-size art"
        );
    }
}
