//! The access points operators give out, from the database of
//! mobile-broadband-provider-info where it is installed.

use std::{
    fs::OpenOptions,
    io::Read,
    os::unix::fs::OpenOptionsExt,
    path::{Path, PathBuf},
};

const DATABASE: &str = "mobile-broadband-provider-info/serviceproviders.xml";
// Bounds reads of user-writable provider XML databases; upstream XML is under 1 MiB.
const MAX_PROVIDER_DB_BYTES: usize = 8 * 1024 * 1024;

#[cfg(target_os = "linux")]
const O_NONBLOCK: i32 = {
    #[cfg(any(target_arch = "mips", target_arch = "mips64"))]
    {
        0x80
    }
    #[cfg(any(target_arch = "sparc", target_arch = "sparc64"))]
    {
        0x4000
    }
    #[cfg(not(any(
        target_arch = "mips",
        target_arch = "mips64",
        target_arch = "sparc",
        target_arch = "sparc64"
    )))]
    {
        0o4000
    }
};

/// A way onto the internet an operator gives out.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AccessPoint {
    /// The operator it is of.
    pub operator: String,
    /// What the operator calls it, when it has more than one.
    pub name: String,
    pub apn: String,
    pub username: String,
    pub password: String,
}

/// The access points for the internet in `database` of the operators whose
/// network has `code`, its country's three digits then its own; those of
/// the operator called `operator` first, as several can share a network.
pub fn access_points(database: &str, code: &str, operator: &str) -> Vec<AccessPoint> {
    let Some((country, network)) = code.split_at_checked(3) else {
        return Vec::new();
    };
    // The database names its DTD, which the parser turns down unless told.
    let options = roxmltree::ParsingOptions {
        allow_dtd: true,
        ..roxmltree::ParsingOptions::default()
    };
    let document = match roxmltree::Document::parse_with_options(database, options) {
        Ok(document) => document,
        Err(error) => {
            tracing::warn!("the operators' database is not read: {error}");
            return Vec::new();
        }
    };
    let named = |node: roxmltree::Node, name: &str| {
        node.children()
            .find(|child| child.has_tag_name(name))
            .and_then(|child| child.text())
            .map(|text| text.trim().to_owned())
            .unwrap_or_default()
    };
    let mut points = Vec::new();
    for provider in document
        .descendants()
        .filter(|node| node.has_tag_name("provider"))
    {
        let name = named(provider, "name");
        for gsm in provider.children().filter(|node| node.has_tag_name("gsm")) {
            let here = gsm.children().any(|id| {
                id.has_tag_name("network-id")
                    && id.attribute("mcc") == Some(country)
                    && id.attribute("mnc") == Some(network)
            });
            if !here {
                continue;
            }
            let internet = |apn: &roxmltree::Node| {
                let mut usages = apn
                    .children()
                    .filter(|usage| usage.has_tag_name("usage"))
                    .filter_map(|usage| usage.attribute("type"))
                    .peekable();
                usages.peek().is_none() || usages.any(|usage| usage.contains("internet"))
            };
            points.extend(
                gsm.children()
                    .filter(|apn| apn.has_tag_name("apn") && internet(apn))
                    .filter_map(|apn| {
                        Some(AccessPoint {
                            operator: name.clone(),
                            name: named(apn, "name"),
                            apn: apn.attribute("value")?.to_owned(),
                            username: named(apn, "username"),
                            password: named(apn, "password"),
                        })
                    }),
            );
        }
    }
    let own = |point: &AccessPoint| point.operator.trim().eq_ignore_ascii_case(operator.trim());
    points.sort_by_key(|point| !own(point));
    points
}

fn read_database(database: &Path) -> Option<String> {
    let file = match OpenOptions::new()
        .read(true)
        .custom_flags(O_NONBLOCK)
        .open(database)
    {
        Ok(file) => file,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return None,
        Err(error) => {
            tracing::warn!("{} is not read: {error}", database.display());
            return None;
        }
    };
    let metadata = match file.metadata() {
        Ok(metadata) => metadata,
        Err(error) => {
            tracing::warn!("{} is not read: {error}", database.display());
            return None;
        }
    };
    if !metadata.is_file() || metadata.len() > MAX_PROVIDER_DB_BYTES as u64 {
        tracing::warn!(
            "{} is not a regular file within {MAX_PROVIDER_DB_BYTES} bytes",
            database.display()
        );
        return None;
    }
    let mut bytes = Vec::new();
    let limit = (MAX_PROVIDER_DB_BYTES as u64).saturating_add(1);
    if let Err(error) = file.take(limit).read_to_end(&mut bytes) {
        tracing::warn!("{} is not read: {error}", database.display());
        return None;
    }
    if bytes.len() > MAX_PROVIDER_DB_BYTES {
        tracing::warn!(
            "{} exceeds {MAX_PROVIDER_DB_BYTES} bytes",
            database.display()
        );
        return None;
    }
    match String::from_utf8(bytes) {
        Ok(text) => Some(text),
        Err(error) => {
            tracing::warn!("{} is not valid UTF-8: {error}", database.display());
            None
        }
    }
}

fn installed_access_points_in(
    directories: &[PathBuf],
    code: &str,
    operator: &str,
) -> Vec<AccessPoint> {
    for directory in directories {
        let database = directory.join(DATABASE);
        if database.symlink_metadata().is_ok() {
            return read_database(&database)
                .map(|text| access_points(&text, code, operator))
                .unwrap_or_default();
        }
    }
    Vec::new()
}

/// As [`access_points`], from the database installed; none without one. It
/// reads a file of some hundred kilobytes, which is for a thread of its own.
pub fn installed_access_points(code: &str, operator: &str) -> Vec<AccessPoint> {
    let directories = meridian_dirs::data_folders();
    installed_access_points_in(&directories, code, operator)
}

#[cfg(test)]
mod tests;
