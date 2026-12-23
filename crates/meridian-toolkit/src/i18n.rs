//! The toolkit's own strings, from a catalog of its own, so that an
//! app's catalog never needs them.

const EN_US: &str = include_str!("../locale/en-US/meridian-toolkit.ftl");
const RU: &str = include_str!("../locale/ru/meridian-toolkit.ftl");
const UK: &str = include_str!("../locale/uk/meridian-toolkit.ftl");

pub(crate) static CATALOG: meridian_i18n::Catalog =
    meridian_i18n::Catalog::with_builtins("meridian-toolkit", EN_US, &[("ru", RU), ("uk", UK)]);

macro_rules! tr {
    ($($message:tt)+) => {
        meridian_i18n::tr!(@ $crate::i18n::CATALOG, $($message)+)
    };
}

pub(crate) use tr;

#[cfg(test)]
mod tests;
