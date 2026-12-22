use zbus::zvariant::Value;

use super::*;

fn props(pairs: &[(&str, Value<'_>)]) -> Properties {
    pairs
        .iter()
        .map(|(key, value)| {
            (
                (*key).to_owned(),
                OwnedValue::try_from(value.clone()).unwrap(),
            )
        })
        .collect()
}

fn insert_obj(objects: &mut Objects, path: &str, interfaces: Vec<(&str, Properties)>) {
    objects.insert(
        OwnedObjectPath::try_from(path.to_owned()).unwrap(),
        interfaces
            .into_iter()
            .map(|(name, props)| (name.to_owned(), props))
            .collect(),
    );
}

fn nul_bytes(raw: &[u8]) -> Vec<u8> {
    let mut out = raw.to_vec();
    out.push(0);
    out
}

fn mount_list(points: &[&[u8]]) -> Value<'static> {
    Value::from(
        points
            .iter()
            .map(|point| nul_bytes(point))
            .collect::<Vec<_>>(),
    )
}

fn path_val(path: &str) -> OwnedObjectPath {
    OwnedObjectPath::try_from(path.to_owned()).unwrap()
}

mod external;
mod internal;
