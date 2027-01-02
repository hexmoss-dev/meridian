//! The toolkit's own strings, from a catalog of its own, so that an
//! app's catalog never needs them.

const EN_US: &str = include_str!("../locale/en-US/meridian-toolkit.ftl");
const DE: &str = include_str!("../locale/de/meridian-toolkit.ftl");
const ES: &str = include_str!("../locale/es/meridian-toolkit.ftl");
const FR: &str = include_str!("../locale/fr/meridian-toolkit.ftl");
const IT: &str = include_str!("../locale/it/meridian-toolkit.ftl");
const JA: &str = include_str!("../locale/ja/meridian-toolkit.ftl");
const KO: &str = include_str!("../locale/ko/meridian-toolkit.ftl");
const PL: &str = include_str!("../locale/pl/meridian-toolkit.ftl");
const PT_BR: &str = include_str!("../locale/pt-BR/meridian-toolkit.ftl");
const RU: &str = include_str!("../locale/ru/meridian-toolkit.ftl");
const UK: &str = include_str!("../locale/uk/meridian-toolkit.ftl");
const ZH_CN: &str = include_str!("../locale/zh-CN/meridian-toolkit.ftl");

const BUILTINS: &[(&str, &str)] = &[
    ("de", DE),
    ("es", ES),
    ("fr", FR),
    ("it", IT),
    ("ja", JA),
    ("ko", KO),
    ("pl", PL),
    ("pt-BR", PT_BR),
    ("ru", RU),
    ("uk", UK),
    ("zh-CN", ZH_CN),
];

pub(crate) static CATALOG: meridian_i18n::Catalog =
    meridian_i18n::Catalog::with_builtins("meridian-toolkit", EN_US, BUILTINS);

macro_rules! tr {
    ($($message:tt)+) => {
        meridian_i18n::tr!(@ $crate::i18n::CATALOG, $($message)+)
    };
}

pub(crate) use tr;

#[cfg(test)]
mod tests;
