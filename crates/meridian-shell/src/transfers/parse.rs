//! Parsing and bounds enforcement for `org.hexmoss.meridian.Transfers`
//! D-Bus property dictionaries.

use std::path::PathBuf;

use meridian_loop::bus::{self, Properties, Refusal};

use super::{
    MAX_APP_ID_BYTES, MAX_ID_BYTES, MAX_TARGET_BYTES, MAX_TARGETS_PER_JOB, MAX_TEXT_BYTES,
    Transfer, TransferKey, TransferState,
};

fn parse_progress(info: &Properties) -> Result<Option<f32>, Refusal> {
    if !info.contains_key("progress") {
        return Ok(None);
    }
    let value = bus::get::<f64>(info, "progress").ok_or_else(|| {
        (
            bus::error::INVALID_ARGS,
            "progress must be a double".to_owned(),
        )
    })?;
    if !value.is_finite() {
        return Err((
            bus::error::INVALID_ARGS,
            "progress must be finite".to_owned(),
        ));
    }
    Ok((value >= 0.0).then_some((value.clamp(0.0, 1.0)) as f32))
}

fn parse_state(info: &Properties) -> Result<TransferState, Refusal> {
    if !info.contains_key("state") {
        return Ok(TransferState::Running);
    }
    let raw = bus::get::<String>(info, "state").ok_or_else(|| {
        (
            bus::error::INVALID_ARGS,
            "state must be a string".to_owned(),
        )
    })?;
    TransferState::from_wire(&raw)
        .ok_or_else(|| (bus::error::INVALID_ARGS, format!("unknown state {raw}")))
}

fn decode_target_path(raw: &str) -> Option<PathBuf> {
    if raw.is_empty() || raw.len() > MAX_TARGET_BYTES {
        return None;
    }
    if let Some(path) = meridian_desktop::exec::path_of_uri(raw) {
        return path.is_absolute().then_some(path);
    }
    (raw.starts_with('/') && !raw.as_bytes().contains(&0)).then(|| PathBuf::from(raw))
}

fn parse_targets(info: &Properties) -> Result<Vec<PathBuf>, Refusal> {
    if !info.contains_key("targets") {
        return Ok(Vec::new());
    }
    let raw_targets = bus::get::<Vec<String>>(info, "targets").ok_or_else(|| {
        (
            bus::error::INVALID_ARGS,
            "targets must be an array of strings".to_owned(),
        )
    })?;
    let mut targets = Vec::new();
    for raw in raw_targets {
        if targets.len() >= MAX_TARGETS_PER_JOB {
            break;
        }
        if let Some(path) = decode_target_path(&raw)
            && !targets.contains(&path)
        {
            targets.push(path);
        }
    }
    Ok(targets)
}

pub(super) fn parse_transfer(
    sender: &str,
    id: String,
    info: &Properties,
) -> Result<Transfer, Refusal> {
    if sender.is_empty() || id.is_empty() || id.len() > MAX_ID_BYTES {
        return Err((
            bus::error::INVALID_ARGS,
            format!("transfer id must be 1..={MAX_ID_BYTES} bytes"),
        ));
    }
    let title = bus::get::<String>(info, "title")
        .map(|text| truncate_utf8(&text, MAX_TEXT_BYTES))
        .filter(|text| !text.trim().is_empty())
        .ok_or_else(|| (bus::error::INVALID_ARGS, "title is required".to_owned()))?;
    let detail = bus::get::<String>(info, "detail")
        .map(|text| truncate_utf8(&text, MAX_TEXT_BYTES))
        .unwrap_or_default();
    let progress = parse_progress(info)?;
    let state = parse_state(info)?;
    let pausable = bus::get::<bool>(info, "pausable").unwrap_or(false);
    let cancellable = bus::get::<bool>(info, "cancellable").unwrap_or(true);
    let can_open = bus::get::<bool>(info, "can-open").unwrap_or(false);
    let app_id = bus::get::<String>(info, "app-id")
        .map(|text| truncate_utf8(&text, MAX_APP_ID_BYTES))
        .filter(|text| !text.trim().is_empty());
    let targets = parse_targets(info)?;
    Ok(Transfer {
        key: TransferKey {
            sender: sender.to_owned(),
            id,
        },
        title,
        detail,
        progress,
        state,
        pausable,
        cancellable,
        can_open,
        app_id,
        targets,
    })
}

pub(super) fn truncate_utf8(text: &str, limit: usize) -> String {
    if text.len() <= limit {
        return text.to_owned();
    }
    let mut end = limit;
    while end > 0 && !text.is_char_boundary(end) {
        end -= 1;
    }
    text[..end].to_owned()
}
