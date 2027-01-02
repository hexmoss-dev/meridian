//! Every message the sources ask for is in its catalog's English, with
//! the variables the call gives, and every message there is asked for.

use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Path, PathBuf},
};

use fluent_bundle::{FluentArgs, FluentResource, FluentValue, concurrent::FluentBundle};
use fluent_syntax::ast::{Entry, Expression, InlineExpression, Pattern, PatternElement};
use unic_langid::LanguageIdentifier;

const CRATES: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/..");
const MERIDIAN: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../locale/en-US/meridian.ftl"
);
const TOOLKIT: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../meridian-toolkit/locale/en-US/meridian-toolkit.ftl"
);
const EXPECTED_LOCALES: &[&str] = &[
    "de", "en-US", "es", "fr", "it", "ja", "ko", "pl", "pt-BR", "ru", "uk", "zh-CN",
];
const PLURAL_SAMPLES: &[Option<usize>] = &[
    Some(0),
    Some(1),
    Some(2),
    Some(3),
    Some(4),
    Some(5),
    Some(11),
    Some(21),
    Some(22),
    Some(100),
];

struct Asked {
    at: String,
    id: String,
    given: Option<BTreeSet<String>>,
}

#[test]
fn the_meridian_catalogue_has_every_message_asked_for_and_no_other() {
    let sources = rust_files(Path::new(CRATES))
        .into_iter()
        .filter(|path| !path.starts_with(Path::new(CRATES).join("meridian-toolkit")))
        .collect();
    check(MERIDIAN, sources);
}

#[test]
fn the_toolkit_catalogue_has_every_message_asked_for_and_no_other() {
    check(
        TOOLKIT,
        rust_files(&Path::new(CRATES).join("meridian-toolkit")),
    );
}

#[test]
fn sibling_locale_catalogues_match_english_keys_and_variables() {
    check_siblings(Path::new(MERIDIAN));
    check_siblings(Path::new(TOOLKIT));
}

#[test]
fn all_locale_catalogues_parse_and_format_plurals_with_fluent_bundle() {
    check_bundles(Path::new(MERIDIAN));
    check_bundles(Path::new(TOOLKIT));
}

// Dynamic tr!() sites backed by tr_noop! tables; counts catch new untracked calls.
const DYNAMIC_TR_SITES: &[(&str, usize)] = &[
    ("meridian-keyboard/src/emoji.rs", 1),
    ("meridian-pages/src/lib.rs", 2),
    ("meridian-settings/src/appearance/style.rs", 1),
    ("meridian-settings/src/default_apps.rs", 1),
    ("meridian-settings/src/displays.rs", 1),
    ("meridian-settings/src/dock.rs", 2),
    ("meridian-settings/src/power.rs", 3),
    ("meridian-settings/src/privacy.rs", 1),
    ("meridian-settings/src/shortcuts.rs", 4),
    ("meridian-settings/src/sound.rs", 3),
    ("meridian-settings/src/window.rs", 6),
    ("meridian-settings/src/window_rules.rs", 1),
    ("meridian-shell/src/bar/control_center/controls.rs", 2),
    ("meridian-shell/src/emoji_picker.rs", 1),
    ("meridian-shell/src/search.rs", 1),
    ("meridian-shell/src/search_card/browse.rs", 1),
    ("meridian-shell/src/search_card/results.rs", 2),
    ("meridian-shell/src/search_card/view.rs", 1),
];

#[test]
fn dynamic_tr_calls_match_tracked_tr_noop_sites() {
    let root = Path::new(CRATES);
    let mut found: BTreeMap<String, usize> = BTreeMap::new();
    for path in rust_files(root) {
        let text = fs::read_to_string(&path).expect("a source");
        let count = dynamic_tr_in(&text);
        if count > 0 {
            let relative = path
                .strip_prefix(root)
                .expect("under crates")
                .to_string_lossy()
                .replace('\\', "/");
            found.insert(relative, count);
        }
    }
    let expected: BTreeMap<String, usize> = DYNAMIC_TR_SITES
        .iter()
        .map(|&(path, count)| (path.to_owned(), count))
        .collect();
    assert_eq!(found, expected, "unexpected or stale dynamic tr!() sites");
}

fn dynamic_tr_in(text: &str) -> usize {
    macro_calls(text, "tr!(")
        .filter(|&(_, rest)| !rest.starts_with('"') && !rest.starts_with('$'))
        .count()
}

fn macro_calls<'a>(text: &'a str, macro_name: &'a str) -> impl Iterator<Item = (usize, &'a str)> {
    let mut from = 0;
    std::iter::from_fn(move || {
        while let Some(found) = text[from..].find(macro_name) {
            let start = from + found;
            from = start + macro_name.len();
            let before = text[..start].chars().next_back();
            if before.is_some_and(|c| c.is_alphanumeric() || c == '_') {
                continue;
            }
            let rest = text[from..].trim_start();
            let rest = rest.strip_prefix('@').map_or(rest, |rest| {
                rest.split_once(',')
                    .map_or(rest, |(_, rest)| rest.trim_start())
            });
            return Some((start, rest));
        }
        None
    })
}

fn check_siblings(english_path: &Path) {
    let english = messages(english_path.to_str().expect("UTF-8 path"));
    let file_name = english_path.file_name().expect("catalog file name");
    let locale_root = english_path
        .parent()
        .and_then(Path::parent)
        .expect("locale folder");
    let mut problems = Vec::new();
    let mut found_locales = BTreeSet::new();
    for entry in fs::read_dir(locale_root).expect("locale root").flatten() {
        let lang_dir = entry.path();
        if !lang_dir.is_dir() {
            continue;
        }
        let lang = entry.file_name().to_string_lossy().into_owned();
        let sibling_path = lang_dir.join(file_name);
        if !sibling_path.is_file() {
            problems.push(format!(
                "{}: missing {}",
                lang_dir.display(),
                file_name.to_string_lossy()
            ));
            continue;
        }
        found_locales.insert(lang.clone());
        if lang != "en-US" {
            compare_sibling_messages(&sibling_path, &english, &mut problems);
        }
    }
    let expected_locales: BTreeSet<String> =
        EXPECTED_LOCALES.iter().map(|&tag| tag.to_owned()).collect();
    assert_eq!(
        found_locales,
        expected_locales,
        "{} locales must match EXPECTED_LOCALES",
        locale_root.display()
    );
    assert!(problems.is_empty(), "{}", problems.join("\n"));
}

fn compare_sibling_messages(
    sibling_path: &Path,
    english: &BTreeMap<String, BTreeSet<String>>,
    problems: &mut Vec<String>,
) {
    let sibling = messages(sibling_path.to_str().expect("UTF-8 path"));
    let label = sibling_path.display();
    for (id, expected) in english {
        match sibling.get(id) {
            None => problems.push(format!("{label}: missing message {id}")),
            Some(found) if found != expected => problems.push(format!(
                "{label}: {id} takes {expected:?} in en-US, found {found:?}"
            )),
            Some(_) => {}
        }
    }
    for id in sibling.keys() {
        if !english.contains_key(id) {
            problems.push(format!("{label}: unknown message {id}"));
        }
    }
}

fn check_bundles(english_path: &Path) {
    let english = message_shapes(english_path);
    let file_name = english_path.file_name().expect("catalog file name");
    let locale_root = english_path
        .parent()
        .and_then(Path::parent)
        .expect("locale folder");
    let mut problems = Vec::new();
    for &lang in EXPECTED_LOCALES {
        let path = locale_root.join(lang).join(file_name);
        check_bundle_file(lang, &path, &english, &mut problems);
    }
    assert!(problems.is_empty(), "{}", problems.join("\n"));
}

fn check_bundle_file(
    lang: &str,
    path: &Path,
    english: &BTreeMap<String, MessageShape>,
    problems: &mut Vec<String>,
) {
    let label = path.display();
    let lang_id: LanguageIdentifier = lang.parse().expect("valid language identifier");
    let text = fs::read_to_string(path).expect("locale file readable");
    let resource = match FluentResource::try_new(text) {
        Ok(resource) => resource,
        Err((_, errors)) => {
            problems.push(format!("{label}: Fluent parse errors: {errors:?}"));
            return;
        }
    };
    let mut bundle = FluentBundle::new_concurrent(vec![lang_id]);
    bundle.set_use_isolating(false);
    if let Err(errors) = bundle.add_resource(resource) {
        problems.push(format!("{label}: bundle add_resource errors: {errors:?}"));
        return;
    }
    for (id, shape) in english {
        let Some(pattern) = bundle.get_message(id).and_then(|msg| msg.value()) else {
            problems.push(format!("{label}: missing message {id}"));
            continue;
        };
        let samples: &[Option<usize>] = if shape.selectors.is_empty() {
            &[None]
        } else {
            PLURAL_SAMPLES
        };
        for &count in samples {
            format_and_check(&bundle, &label, id, pattern, shape, count, problems);
        }
    }
}

fn format_and_check(
    bundle: &FluentBundle<FluentResource>,
    label: &std::path::Display<'_>,
    id: &str,
    pattern: &Pattern<&str>,
    shape: &MessageShape,
    count: Option<usize>,
    problems: &mut Vec<String>,
) {
    let mut args = FluentArgs::with_capacity(shape.variables.len());
    for var in &shape.variables {
        if let Some(count) = count
            && shape.selectors.contains(var)
        {
            args.set(var.as_str(), FluentValue::from(count));
        } else {
            args.set(var.as_str(), FluentValue::from("sample"));
        }
    }
    let mut errors = Vec::new();
    let formatted = bundle.format_pattern(pattern, Some(&args), &mut errors);
    if !errors.is_empty() {
        problems.push(format!(
            "{label}: {id} ({count:?}) format errors: {errors:?}"
        ));
    }
    if formatted.trim().is_empty() {
        problems.push(format!(
            "{label}: {id} ({count:?}) formatted to empty string"
        ));
    }
}

struct MessageShape {
    variables: BTreeSet<String>,
    selectors: BTreeSet<String>,
}

fn message_shapes(path: &Path) -> BTreeMap<String, MessageShape> {
    let text = fs::read_to_string(path).expect("the catalogue");
    let resource = fluent_syntax::parser::parse(text.as_str()).expect("a catalogue that parses");
    let mut shapes = BTreeMap::new();
    for entry in resource.body {
        if let Entry::Message(message) = entry {
            let mut variables = BTreeSet::new();
            let mut selectors = BTreeSet::new();
            if let Some(pattern) = &message.value {
                collect_pattern_vars(pattern, &mut variables, &mut selectors);
            }
            assert!(
                shapes
                    .insert(
                        message.id.name.to_owned(),
                        MessageShape {
                            variables,
                            selectors,
                        },
                    )
                    .is_none(),
                "{} is there twice",
                message.id.name
            );
        }
    }
    shapes
}

fn collect_pattern_vars(
    pattern: &Pattern<&str>,
    variables: &mut BTreeSet<String>,
    selectors: &mut BTreeSet<String>,
) {
    for element in &pattern.elements {
        if let PatternElement::Placeable { expression } = element {
            collect_expr_vars(expression, variables, selectors);
        }
    }
}

fn collect_expr_vars(
    expression: &Expression<&str>,
    variables: &mut BTreeSet<String>,
    selectors: &mut BTreeSet<String>,
) {
    match expression {
        Expression::Inline(inline) => collect_inline_vars(inline, variables, selectors),
        Expression::Select { selector, variants } => {
            if let InlineExpression::VariableReference { id } = selector {
                selectors.insert(id.name.to_owned());
            }
            collect_inline_vars(selector, variables, selectors);
            for variant in variants {
                collect_pattern_vars(&variant.value, variables, selectors);
            }
        }
    }
}

fn collect_inline_vars(
    inline: &InlineExpression<&str>,
    variables: &mut BTreeSet<String>,
    selectors: &mut BTreeSet<String>,
) {
    match inline {
        InlineExpression::VariableReference { id } => {
            variables.insert(id.name.to_owned());
        }
        InlineExpression::Placeable { expression } => {
            collect_expr_vars(expression, variables, selectors);
        }
        _ => {}
    }
}

fn check(catalogue: &str, sources: Vec<PathBuf>) {
    let messages = messages(catalogue);
    let mut asked = Vec::new();
    for path in sources {
        let text = fs::read_to_string(&path).expect("a source");
        asked.extend(asked_in(&path, &text));
    }
    let mut problems = Vec::new();
    let mut used = BTreeSet::new();
    for asked in &asked {
        used.insert(asked.id.clone());
        let Some(variables) = messages.get(&asked.id) else {
            problems.push(format!("{}: no message {}", asked.at, asked.id));
            continue;
        };
        if let Some(given) = &asked.given
            && given != variables
        {
            problems.push(format!(
                "{}: {} takes {variables:?}, given {given:?}",
                asked.at, asked.id
            ));
        }
    }
    for id in messages.keys() {
        if !used.contains(id) {
            problems.push(format!("{id} is asked for nowhere"));
        }
    }
    assert!(problems.is_empty(), "{}", problems.join("\n"));
}

fn rust_files(folder: &Path) -> Vec<PathBuf> {
    let mut found = Vec::new();
    let mut folders = vec![folder.to_owned()];
    while let Some(folder) = folders.pop() {
        for entry in fs::read_dir(&folder).expect("a folder").flatten() {
            let path = entry.path();
            let name = entry.file_name();
            if path.is_dir()
                && name != "target"
                && name != "meridian-i18n"
                && name != "meridian-locale"
            {
                folders.push(path);
            } else if path.extension().is_some_and(|extension| extension == "rs") {
                found.push(path);
            }
        }
    }
    found
}

fn messages(path: &str) -> BTreeMap<String, BTreeSet<String>> {
    message_shapes(Path::new(path))
        .into_iter()
        .map(|(id, shape)| (id, shape.variables))
        .collect()
}

fn asked_in(path: &Path, text: &str) -> Vec<Asked> {
    let mut asked = Vec::new();
    for (macro_name, takes_variables) in [("tr!(", true), ("tr_noop!(", false)] {
        for (start, rest) in macro_calls(text, macro_name) {
            let Some(rest) = rest.strip_prefix('"') else {
                continue;
            };
            let Some((id, after)) = rest.split_once('"') else {
                continue;
            };
            if macro_name == "tr!(" && id.starts_with('$') {
                continue;
            }
            let line = text[..start].matches('\n').count() + 1;
            asked.push(Asked {
                at: format!("{}:{line}", path.display()),
                id: id.to_owned(),
                given: takes_variables.then(|| variables_given(after)).flatten(),
            });
        }
    }
    asked
}

fn variables_given(after: &str) -> Option<BTreeSet<String>> {
    let after = after.trim_start();
    if after.starts_with(';') {
        return None;
    }
    let mut names = BTreeSet::new();
    let mut depth = 0;
    let mut item = String::new();
    let mut in_string = false;
    let mut escaped = false;
    for c in after.chars() {
        if in_string {
            if escaped {
                escaped = false;
            } else if c == '\\' {
                escaped = true;
            } else if c == '"' {
                in_string = false;
            }
            continue;
        }
        match c {
            '"' => in_string = true,
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' if depth == 0 => {
                names.extend(name_of(&item));
                return Some(names);
            }
            ')' | ']' | '}' => depth -= 1,
            ',' if depth == 0 => {
                names.extend(name_of(&item));
                item.clear();
                continue;
            }
            _ => {}
        }
        if depth == 0 {
            item.push(c);
        }
    }
    Some(names)
}

fn name_of(item: &str) -> Option<String> {
    let (name, _) = item.split_once('=')?;
    let name = name.trim();
    (!name.is_empty() && name.chars().all(|c| c.is_alphanumeric() || c == '_'))
        .then(|| name.to_owned())
}
