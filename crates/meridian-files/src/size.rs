//! Byte sizes formatted in SI decimal or IEC binary units.

const DECIMAL_UNITS: [(u64, &str); 6] = [
    (1_000_000_000_000_000_000, "EB"),
    (1_000_000_000_000_000, "PB"),
    (1_000_000_000_000, "TB"),
    (1_000_000_000, "GB"),
    (1_000_000, "MB"),
    (1_000, "kB"),
];

const IEC_UNITS: [(u64, &str); 6] = [
    (1 << 60, "EiB"),
    (1 << 50, "PiB"),
    (1 << 40, "TiB"),
    (1 << 30, "GiB"),
    (1 << 20, "MiB"),
    (1 << 10, "KiB"),
];

/// Formats `bytes` with SI powers of 1000 (`kB`, `MB`, `GB`, ...).
pub fn decimal(bytes: u64) -> String {
    format_with(bytes, &DECIMAL_UNITS)
}

/// Formats `bytes` with IEC powers of 1024 (`KiB`, `MiB`, `GiB`, ...).
pub fn iec(bytes: u64) -> String {
    format_with(bytes, &IEC_UNITS)
}

fn format_with(bytes: u64, units: &[(u64, &str); 6]) -> String {
    for &(factor, suffix) in units {
        if bytes >= factor {
            return format!("{:.1}\u{a0}{suffix}", bytes as f64 / factor as f64);
        }
    }
    if bytes == 1 {
        "1 byte".to_owned()
    } else {
        format!("{bytes} bytes")
    }
}

#[cfg(test)]
mod tests;
