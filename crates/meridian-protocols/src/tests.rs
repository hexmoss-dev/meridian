use std::{collections::HashMap, fs, path::Path};

fn attr<'a>(tag: &'a str, name: &str) -> Option<&'a str> {
    let needle = format!("{name}=\"");
    let start = tag.find(&needle)? + needle.len();
    let rest = &tag[start..];
    let end = rest.find('"')?;
    Some(&rest[..end])
}

#[test]
fn child_interface_versions_match_or_exceed_factory_versions() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("protocols");
    let mut files: Vec<_> = fs::read_dir(&dir)
        .expect("read protocols directory")
        .map(|entry| entry.expect("dir entry").path())
        .filter(|path| path.extension().and_then(|ext| ext.to_str()) == Some("xml"))
        .collect();
    files.sort();
    assert!(!files.is_empty(), "no protocol XMLs found in {dir:?}");

    let mut canvas_children = 0usize;
    for path in files {
        let xml = fs::read_to_string(&path).expect("read protocol XML");
        let mut versions: HashMap<String, u32> = HashMap::new();
        let mut edges: Vec<(String, String)> = Vec::new();
        let mut current_interface: Option<String> = None;

        for chunk in xml.split('<').skip(1) {
            let Some(tag) = chunk.split('>').next() else {
                continue;
            };
            let trimmed = tag.trim();
            if trimmed.starts_with("interface ") {
                let name = attr(trimmed, "name").expect("interface name");
                let version: u32 = attr(trimmed, "version")
                    .expect("interface version")
                    .parse()
                    .expect("numeric version");
                versions.insert(name.to_owned(), version);
                current_interface = Some(name.to_owned());
            } else if trimmed.starts_with("/interface") {
                current_interface = None;
            } else if trimmed.starts_with("arg ")
                && attr(trimmed, "type") == Some("new_id")
                && let (Some(parent), Some(child)) =
                    (&current_interface, attr(trimmed, "interface"))
            {
                edges.push((parent.clone(), child.to_owned()));
            }
        }

        let is_canvas =
            path.file_name().and_then(|name| name.to_str()) == Some("meridian-canvas-v1.xml");
        for (parent, child) in edges {
            let Some(&child_version) = versions.get(&child) else {
                continue;
            };
            let parent_version = versions[&parent];
            if is_canvas {
                canvas_children += 1;
            }
            assert!(
                child_version >= parent_version,
                "{}: child interface {child} (v{child_version}) is lower than factory {parent} (v{parent_version})",
                path.display()
            );
        }
    }
    assert!(
        canvas_children >= 5,
        "expected at least 5 canvas child edges, saw {canvas_children}"
    );
}

#[cfg(feature = "client")]
#[test]
fn canvas_manager_proxy_version_matches_protocol_xml() {
    use wayland_client::Proxy;

    let xml = fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("protocols/meridian-canvas-v1.xml"),
    )
    .expect("read canvas protocol XML");
    let tag = xml
        .split('<')
        .find_map(|chunk| {
            let tag = chunk.split('>').next()?.trim();
            (tag.starts_with("interface ")
                && attr(tag, "name") == Some("meridian_canvas_manager_v1"))
            .then_some(tag)
        })
        .expect("meridian_canvas_manager_v1 interface tag");
    let xml_version: u32 = attr(tag, "version")
        .expect("version attribute")
        .parse()
        .expect("numeric version");
    assert_eq!(
        crate::canvas::client::meridian_canvas_manager_v1::MeridianCanvasManagerV1::interface()
            .version,
        xml_version,
        "compiled proxy version must match protocols/meridian-canvas-v1.xml"
    );
}
