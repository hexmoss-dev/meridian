//! The access points operators give out, from the database of
//! mobile-broadband-provider-info where it is installed.

use std::path::PathBuf;

const DATABASE: &str = "mobile-broadband-provider-info/serviceproviders.xml";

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

fn installed() -> Option<PathBuf> {
    meridian_dirs::data_folders()
        .into_iter()
        .map(|directory| directory.join(DATABASE))
        .find(|database| database.is_file())
}

/// As [`access_points`], from the database installed; none without one. It
/// reads a file of some hundred kilobytes, which is for a thread of its own.
pub fn installed_access_points(code: &str, operator: &str) -> Vec<AccessPoint> {
    let Some(database) = installed() else {
        return Vec::new();
    };
    match std::fs::read_to_string(&database) {
        Ok(text) => access_points(&text, code, operator),
        Err(error) => {
            tracing::warn!("{} is not read: {error}", database.display());
            Vec::new()
        }
    }
}

#[cfg(test)]
mod tests;
