use std::{
    collections::HashSet,
    path::PathBuf,
    sync::{Arc, Mutex, PoisonError},
};

use async_channel::{Receiver, Sender};
use meridian_paired::{FileSharePolicy, PairedDevice};

use super::IncomingTransfer;
use crate::{
    protocol::{
        DecisionKind, FileChunk, FileComplete, Frame, TransferComplete, TransferDecision,
        TransferOffer, WireTransferKind,
    },
    service::{ServiceInner, session::SessionChannels},
    transfer::{
        IncomingFileWriter, MAX_LABEL_BYTES, PlannedReceive, TransferDirection, TransferError,
        TransferKind, TransferRecord, TransferState, create_pinned_dirs, is_valid_transfer_id,
        plan_receive_destinations, sanitize_label, unix_now_secs, validate_link_payload,
    },
};

/// Maximum concurrent active incoming transfers across all peers.
const MAX_ACTIVE_INCOMING_TRANSFERS: usize = 16;
/// Maximum concurrent active incoming transfers accepted from a single peer.
const MAX_ACTIVE_TRANSFERS_PER_PEER: usize = 8;
/// Bounded command queue between session reader and per-transfer disk worker.
const DISK_WRITE_QUEUE_CAPACITY: usize = 8;

pub(in crate::service::transfers) enum DiskWriteOp {
    Chunk {
        entry_index: u32,
        offset: u64,
        data: Vec<u8>,
        reply: Sender<Result<(), TransferError>>,
    },
    FileComplete {
        entry_index: u32,
        sha256_hex: String,
        reply: Sender<Result<PathBuf, TransferError>>,
    },
}

pub(in crate::service::transfers) fn spawn_incoming_disk_worker(
    plan: PlannedReceive,
) -> Sender<DiskWriteOp> {
    let (tx, rx) = async_channel::bounded::<DiskWriteOp>(DISK_WRITE_QUEUE_CAPACITY);
    meridian_loop::spawn(async move {
        let _ = meridian_loop::off_thread(move || run_disk_worker(&plan, &rx)).await;
    });
    tx
}

fn run_disk_worker(plan: &PlannedReceive, rx: &Receiver<DiskWriteOp>) {
    let mut active: Option<(u32, IncomingFileWriter)> = None;
    while let Ok(op) = rx.recv_blocking() {
        match op {
            DiskWriteOp::Chunk {
                entry_index,
                offset,
                data,
                reply,
            } => {
                let res = apply_worker_chunk(plan, &mut active, entry_index, offset, &data);
                let ok = res.is_ok();
                let _ = reply.send_blocking(res);
                if !ok {
                    active = None;
                }
            }
            DiskWriteOp::FileComplete {
                entry_index,
                sha256_hex,
                reply,
            } => {
                let res = apply_worker_complete(plan, &mut active, entry_index, &sha256_hex);
                let _ = reply.send_blocking(res);
            }
        }
    }
}

fn apply_worker_chunk(
    plan: &PlannedReceive,
    active: &mut Option<(u32, IncomingFileWriter)>,
    entry_index: u32,
    offset: u64,
    data: &[u8],
) -> Result<(), TransferError> {
    let Some((rel_path, entry)) = plan.entries.get(entry_index as usize) else {
        return Err(TransferError::Protocol("entry index out of range"));
    };
    if entry.is_dir {
        return Err(TransferError::Protocol("chunk targeted a directory"));
    }
    if active.as_ref().is_none_or(|(idx, _)| *idx != entry_index) {
        if active.is_some() {
            return Err(TransferError::Protocol("previous file incomplete"));
        }
        let writer =
            IncomingFileWriter::create(&plan.root_fd, &plan.receive_dir, rel_path, entry.size)?;
        *active = Some((entry_index, writer));
    }
    let Some((_, writer)) = active.as_mut() else {
        return Err(TransferError::Protocol("missing active writer"));
    };
    writer.write_chunk(offset, data)
}

fn apply_worker_complete(
    plan: &PlannedReceive,
    active: &mut Option<(u32, IncomingFileWriter)>,
    entry_index: u32,
    sha256_hex: &str,
) -> Result<PathBuf, TransferError> {
    let Some((rel_path, entry)) = plan.entries.get(entry_index as usize) else {
        return Err(TransferError::Protocol("entry index out of range"));
    };
    if entry.is_dir {
        return Err(TransferError::Protocol(
            "file completion targeted a directory",
        ));
    }
    let writer = match active.take() {
        Some((idx, writer)) if idx == entry_index => writer,
        None if entry.size == 0 => {
            IncomingFileWriter::create(&plan.root_fd, &plan.receive_dir, rel_path, 0)?
        }
        _ => return Err(TransferError::Protocol("unexpected file completion")),
    };
    writer.finish(sha256_hex)
}

fn check_offer_admissible(
    guard: &ServiceInner,
    peer_id: &str,
    transfer_id: &str,
) -> Result<PairedDevice, &'static str> {
    if !guard.config.enabled {
        return Err("connectivity is disabled");
    }
    if !is_valid_transfer_id(transfer_id) {
        return Err("invalid transfer id");
    }
    let Some(device) = guard.paired_cache.get(peer_id).cloned() else {
        return Err("device is not paired");
    };
    if device.file_sharing == FileSharePolicy::Off {
        return Err("file sharing is turned off for this device");
    }
    if guard.incoming_transfers.contains_key(transfer_id)
        || guard.outgoing_transfers.contains_key(transfer_id)
        || guard.transfers.get(transfer_id).is_some()
    {
        return Err("duplicate transfer id");
    }
    if guard.incoming_transfers.len() >= MAX_ACTIVE_INCOMING_TRANSFERS {
        return Err("too many concurrent incoming transfers");
    }
    let peer_count = guard
        .incoming_transfers
        .values()
        .filter(|transfer| transfer.peer_id == peer_id)
        .count();
    if peer_count >= MAX_ACTIVE_TRANSFERS_PER_PEER {
        return Err("too many concurrent transfers from this device");
    }
    Ok(device)
}

pub(in crate::service) async fn handle_transfer_offer(
    inner: &Arc<Mutex<ServiceInner>>,
    peer_id: &str,
    session_id: u64,
    offer: TransferOffer,
    channels: &SessionChannels,
) {
    let preflight = {
        let guard = inner.lock().unwrap_or_else(PoisonError::into_inner);
        check_offer_admissible(&guard, peer_id, &offer.transfer_id)
            .map(|device| (device, guard.receive_dir()))
    };
    let (device, receive_dir) = match preflight {
        Ok(ok) => ok,
        Err(reason) => {
            send_decline(&channels.control, offer.transfer_id, reason).await;
            return;
        }
    };
    if offer.kind == WireTransferKind::Link {
        handle_incoming_link_offer(inner, &device, offer, &channels.control).await;
        return;
    }
    handle_incoming_file_offer(
        inner,
        peer_id,
        session_id,
        &device,
        receive_dir,
        offer,
        channels,
    )
    .await;
}

async fn handle_incoming_file_offer(
    inner: &Arc<Mutex<ServiceInner>>,
    peer_id: &str,
    session_id: u64,
    device: &PairedDevice,
    receive_dir: PathBuf,
    offer: TransferOffer,
    channels: &SessionChannels,
) {
    let auto_accept = device.file_sharing == FileSharePolicy::AutoAccept;
    let transfer_id = offer.transfer_id.clone();
    let offer_for_plan = offer.clone();
    let planned_res = meridian_loop::off_thread(move || {
        let plan = plan_receive_destinations(&receive_dir, &offer_for_plan)?;
        if auto_accept {
            create_pinned_dirs(&plan.root_fd, &plan.entries)?;
        }
        Ok::<PlannedReceive, TransferError>(plan)
    })
    .await;

    let plan = match planned_res {
        Ok(Ok(plan)) => plan,
        Ok(Err(error)) => {
            tracing::warn!("rejected transfer {transfer_id} from {peer_id}: {error}");
            send_decline(&channels.control, transfer_id, &error.to_string()).await;
            return;
        }
        Err(_) => return,
    };
    match register_incoming_file_offer(inner, peer_id, session_id, device, &offer, plan) {
        Ok(true) => {
            let _ = channels
                .control
                .send(Frame::TransferDecision(TransferDecision {
                    transfer_id,
                    decision: DecisionKind::Accept,
                    reason: None,
                }))
                .await;
        }
        Ok(false) => {}
        Err(reason) => send_decline(&channels.control, transfer_id, reason).await,
    }
}

fn register_incoming_file_offer(
    inner: &Arc<Mutex<ServiceInner>>,
    peer_id: &str,
    session_id: u64,
    device: &PairedDevice,
    offer: &TransferOffer,
    plan: PlannedReceive,
) -> Result<bool, &'static str> {
    let mut guard = inner.lock().unwrap_or_else(PoisonError::into_inner);
    let session_alive = guard
        .sessions
        .get(peer_id)
        .is_some_and(|session| session.session_id == session_id);
    if !session_alive {
        return Err("session closed");
    }
    let _ = check_offer_admissible(&guard, peer_id, &offer.transfer_id)?;
    let auto_accept = device.file_sharing == FileSharePolicy::AutoAccept;
    let (record, incoming) = build_incoming_file_state(peer_id, device, offer, plan, auto_accept);
    guard.incoming_transfers.insert(record.id.clone(), incoming);
    guard.insert_transfer_record(record);
    Ok(auto_accept)
}

fn build_incoming_file_state(
    peer_id: &str,
    device: &PairedDevice,
    offer: &TransferOffer,
    plan: PlannedReceive,
    auto_accept: bool,
) -> (TransferRecord, IncomingTransfer) {
    let entry_meta: Vec<(bool, u64)> = plan
        .entries
        .iter()
        .map(|(_, entry)| (entry.is_dir, entry.size))
        .collect();
    let files_total =
        u32::try_from(entry_meta.iter().filter(|(is_dir, _)| !*is_dir).count()).unwrap_or(0);
    let kind = TransferKind::from_wire(offer.kind);
    let record = build_incoming_record(device, offer, kind, files_total, auto_accept);
    let (pending_plan, disk_tx) = if auto_accept {
        (None, Some(spawn_incoming_disk_worker(plan)))
    } else {
        (Some(plan), None)
    };
    let incoming = IncomingTransfer {
        peer_id: peer_id.to_owned(),
        kind,
        expected_files: files_total,
        bytes_total: offer.total_bytes,
        bytes_done: 0,
        files_done: 0,
        entry_meta,
        completed_entries: HashSet::new(),
        current_index: None,
        accepted: auto_accept,
        pending_plan,
        disk_tx,
    };
    (record, incoming)
}

fn build_incoming_record(
    device: &PairedDevice,
    offer: &TransferOffer,
    kind: TransferKind,
    files_total: u32,
    auto_accept: bool,
) -> TransferRecord {
    let cleaned = sanitize_label(&offer.title, MAX_LABEL_BYTES);
    let title = if cleaned.is_empty() {
        "Transfer".to_owned()
    } else {
        cleaned
    };
    let now = unix_now_secs();
    TransferRecord {
        id: offer.transfer_id.clone(),
        peer_id: device.id.clone(),
        peer_name: device.name.clone(),
        direction: TransferDirection::Incoming,
        kind,
        title,
        state: if auto_accept {
            TransferState::Running
        } else {
            TransferState::PendingApproval
        },
        bytes_done: 0,
        bytes_total: offer.total_bytes,
        files_done: 0,
        files_total,
        speed_bps: 0,
        eta_secs: None,
        saved_paths: Vec::new(),
        link_url: None,
        link_text: None,
        error: None,
        created_at: now,
        updated_at: now,
    }
}

async fn send_decline(control: &Sender<Frame>, transfer_id: String, reason: &str) {
    let _ = control
        .send(Frame::TransferDecision(TransferDecision {
            transfer_id,
            decision: DecisionKind::Decline,
            reason: Some(reason.to_owned()),
        }))
        .await;
}

async fn handle_incoming_link_offer(
    inner: &Arc<Mutex<ServiceInner>>,
    device: &PairedDevice,
    offer: TransferOffer,
    control: &Sender<Frame>,
) {
    let link = match validate_link_payload(offer.link_url.as_deref(), offer.link_text.as_deref()) {
        Ok(link) => link,
        Err(error) => {
            send_decline(control, offer.transfer_id, &error.to_string()).await;
            return;
        }
    };
    let auto_accept = device.file_sharing == FileSharePolicy::AutoAccept;
    if !register_incoming_link(inner, device, &offer.transfer_id, link, auto_accept) {
        return;
    }
    if auto_accept {
        let _ = control
            .send(Frame::TransferDecision(TransferDecision {
                transfer_id: offer.transfer_id.clone(),
                decision: DecisionKind::Accept,
                reason: None,
            }))
            .await;
        let _ = control
            .send(Frame::TransferComplete(TransferComplete {
                transfer_id: offer.transfer_id,
                ok: true,
                error: None,
            }))
            .await;
    }
}

fn register_incoming_link(
    inner: &Arc<Mutex<ServiceInner>>,
    device: &PairedDevice,
    transfer_id: &str,
    link: crate::transfer::SanitizedLink,
    auto_accept: bool,
) -> bool {
    let mut guard = inner.lock().unwrap_or_else(PoisonError::into_inner);
    if check_offer_admissible(&guard, &device.id, transfer_id).is_err() {
        return false;
    }
    let record = build_incoming_link_record(device, transfer_id, link, auto_accept);
    if !auto_accept {
        guard.incoming_transfers.insert(
            transfer_id.to_owned(),
            IncomingTransfer {
                peer_id: device.id.clone(),
                kind: TransferKind::Link,
                expected_files: 1,
                bytes_total: 0,
                bytes_done: 0,
                files_done: 0,
                entry_meta: Vec::new(),
                completed_entries: HashSet::new(),
                current_index: None,
                accepted: false,
                pending_plan: None,
                disk_tx: None,
            },
        );
    }
    guard.insert_transfer_record(record);
    true
}

fn build_incoming_link_record(
    device: &PairedDevice,
    transfer_id: &str,
    link: crate::transfer::SanitizedLink,
    auto_accept: bool,
) -> TransferRecord {
    let now = unix_now_secs();
    TransferRecord {
        id: transfer_id.to_owned(),
        peer_id: device.id.clone(),
        peer_name: device.name.clone(),
        direction: TransferDirection::Incoming,
        kind: TransferKind::Link,
        title: link.title,
        state: if auto_accept {
            TransferState::Done
        } else {
            TransferState::PendingApproval
        },
        bytes_done: 0,
        bytes_total: 0,
        files_done: u32::from(auto_accept),
        files_total: 1,
        speed_bps: 0,
        eta_secs: auto_accept.then_some(0),
        saved_paths: Vec::new(),
        link_url: link.url,
        link_text: link.text,
        error: None,
        created_at: now,
        updated_at: now,
    }
}

pub(in crate::service) async fn handle_file_chunk(
    inner: &Arc<Mutex<ServiceInner>>,
    peer_id: &str,
    chunk: FileChunk,
    channels: &SessionChannels,
) {
    let chunk_len = chunk.data.len() as u64;
    let disk_tx = match validate_chunk_state(inner, peer_id, &chunk, chunk_len) {
        ChunkValidation::Dispatch(tx) => tx,
        ChunkValidation::Ignore => return,
        ChunkValidation::Fail(reason) => {
            fail_incoming(inner, &chunk.transfer_id, reason, &channels.control).await;
            return;
        }
    };

    let (reply_tx, reply_rx) = async_channel::bounded(1);
    let op = DiskWriteOp::Chunk {
        entry_index: chunk.entry_index,
        offset: chunk.offset,
        data: chunk.data,
        reply: reply_tx,
    };
    if disk_tx.send(op).await.is_err() {
        return;
    }
    match reply_rx.recv().await {
        Ok(Ok(())) => {
            let mut guard = inner.lock().unwrap_or_else(PoisonError::into_inner);
            if let Some(transfer) = guard.incoming_transfers.get_mut(&chunk.transfer_id)
                && transfer.peer_id == peer_id
            {
                transfer.bytes_done = transfer.bytes_done.saturating_add(chunk_len);
                let bytes_done = transfer.bytes_done;
                let files_done = transfer.files_done;
                if let Some(record) = guard.transfers.update_progress(
                    &chunk.transfer_id,
                    bytes_done,
                    files_done,
                    None,
                ) {
                    guard.emit_transfer_progress(&record, false);
                }
            }
        }
        Ok(Err(error)) => {
            fail_incoming(
                inner,
                &chunk.transfer_id,
                &error.to_string(),
                &channels.control,
            )
            .await;
        }
        Err(_) => {}
    }
}

enum ChunkValidation {
    Dispatch(Sender<DiskWriteOp>),
    Ignore,
    Fail(&'static str),
}

fn validate_chunk_state(
    inner: &Arc<Mutex<ServiceInner>>,
    peer_id: &str,
    chunk: &FileChunk,
    chunk_len: u64,
) -> ChunkValidation {
    let mut guard = inner.lock().unwrap_or_else(PoisonError::into_inner);
    if !guard.config.enabled {
        return ChunkValidation::Ignore;
    }
    let Some(transfer) = guard.incoming_transfers.get_mut(&chunk.transfer_id) else {
        return ChunkValidation::Ignore;
    };
    if transfer.peer_id != peer_id || !transfer.accepted {
        return ChunkValidation::Ignore;
    }
    let Some(&(is_dir, _)) = transfer.entry_meta.get(chunk.entry_index as usize) else {
        return ChunkValidation::Fail("entry index out of range");
    };
    if is_dir {
        return ChunkValidation::Fail("chunk targeted a directory");
    }
    if transfer.completed_entries.contains(&chunk.entry_index) {
        return ChunkValidation::Fail("duplicate entry replay");
    }
    if transfer
        .current_index
        .is_some_and(|current| current != chunk.entry_index)
    {
        return ChunkValidation::Fail("previous file incomplete");
    }
    if transfer
        .bytes_done
        .checked_add(chunk_len)
        .is_none_or(|next| next > transfer.bytes_total)
    {
        return ChunkValidation::Fail("transfer byte limit exceeded");
    }
    transfer.current_index = Some(chunk.entry_index);
    match transfer.disk_tx.clone() {
        Some(tx) => ChunkValidation::Dispatch(tx),
        None => ChunkValidation::Ignore,
    }
}

pub(in crate::service) async fn handle_file_complete(
    inner: &Arc<Mutex<ServiceInner>>,
    peer_id: &str,
    done: FileComplete,
    channels: &SessionChannels,
) {
    let disk_tx = match validate_complete_state(inner, peer_id, &done) {
        ChunkValidation::Dispatch(tx) => tx,
        ChunkValidation::Ignore => return,
        ChunkValidation::Fail(reason) => {
            fail_incoming(inner, &done.transfer_id, reason, &channels.control).await;
            return;
        }
    };

    let (reply_tx, reply_rx) = async_channel::bounded(1);
    let op = DiskWriteOp::FileComplete {
        entry_index: done.entry_index,
        sha256_hex: done.sha256_hex,
        reply: reply_tx,
    };
    if disk_tx.send(op).await.is_err() {
        return;
    }
    match reply_rx.recv().await {
        Ok(Ok(saved_path)) => {
            let mut guard = inner.lock().unwrap_or_else(PoisonError::into_inner);
            if let Some(transfer) = guard.incoming_transfers.get_mut(&done.transfer_id)
                && transfer.peer_id == peer_id
            {
                transfer.completed_entries.insert(done.entry_index);
                transfer.current_index = None;
                transfer.files_done = transfer.files_done.saturating_add(1);
                let bytes_done = transfer.bytes_done;
                let files_done = transfer.files_done;
                if let Some(record) = guard.transfers.update_progress(
                    &done.transfer_id,
                    bytes_done,
                    files_done,
                    Some(saved_path),
                ) {
                    guard.emit_transfer_progress(&record, true);
                }
            }
        }
        Ok(Err(error)) => {
            fail_incoming(
                inner,
                &done.transfer_id,
                &error.to_string(),
                &channels.control,
            )
            .await;
        }
        Err(_) => {}
    }
}

fn validate_complete_state(
    inner: &Arc<Mutex<ServiceInner>>,
    peer_id: &str,
    done: &FileComplete,
) -> ChunkValidation {
    let guard = inner.lock().unwrap_or_else(PoisonError::into_inner);
    if !guard.config.enabled {
        return ChunkValidation::Ignore;
    }
    let Some(transfer) = guard.incoming_transfers.get(&done.transfer_id) else {
        return ChunkValidation::Ignore;
    };
    if transfer.peer_id != peer_id || !transfer.accepted {
        return ChunkValidation::Ignore;
    }
    let Some(&(is_dir, size)) = transfer.entry_meta.get(done.entry_index as usize) else {
        return ChunkValidation::Fail("entry index out of range");
    };
    if is_dir {
        return ChunkValidation::Fail("file completion targeted a directory");
    }
    if transfer.completed_entries.contains(&done.entry_index) {
        return ChunkValidation::Fail("duplicate entry completion");
    }
    let valid_active = match transfer.current_index {
        Some(current) => current == done.entry_index,
        None => size == 0,
    };
    if !valid_active {
        return ChunkValidation::Fail("unexpected file completion");
    }
    match transfer.disk_tx.clone() {
        Some(tx) => ChunkValidation::Dispatch(tx),
        None => ChunkValidation::Ignore,
    }
}

pub(in crate::service) async fn handle_transfer_complete(
    inner: &Arc<Mutex<ServiceInner>>,
    peer_id: &str,
    done: TransferComplete,
    channels: &SessionChannels,
) {
    let clean_error = done
        .error
        .as_deref()
        .map(|text| sanitize_label(text, MAX_LABEL_BYTES))
        .filter(|text| !text.is_empty());

    let reply_frame = {
        let mut guard = inner.lock().unwrap_or_else(PoisonError::into_inner);
        if guard
            .incoming_transfers
            .get(&done.transfer_id)
            .is_some_and(|incoming| incoming.peer_id == peer_id)
        {
            finalize_incoming_transfer(&mut guard, &done.transfer_id, done.ok, clean_error)
        } else if guard
            .outgoing_transfers
            .get(&done.transfer_id)
            .is_some_and(|out| out.peer_id == peer_id)
        {
            guard.outgoing_transfers.remove(&done.transfer_id);
            let next_state = if done.ok {
                TransferState::Done
            } else {
                TransferState::Failed
            };
            if let Some(record) =
                guard
                    .transfers
                    .set_state(&done.transfer_id, next_state, clean_error)
            {
                guard.emit_transfer_progress(&record, true);
            }
            None
        } else {
            None
        }
    };

    if let Some(frame) = reply_frame {
        let _ = channels.control.send(frame).await;
    }
}

fn finalize_incoming_transfer(
    guard: &mut ServiceInner,
    transfer_id: &str,
    ok: bool,
    clean_error: Option<String>,
) -> Option<Frame> {
    let incoming = guard.incoming_transfers.remove(transfer_id)?;
    if !ok {
        if let Some(record) =
            guard
                .transfers
                .set_state(transfer_id, TransferState::Failed, clean_error)
        {
            guard.emit_transfer_progress(&record, true);
        }
        return None;
    }
    let complete = incoming.files_done == incoming.expected_files
        && incoming.current_index.is_none()
        && incoming.bytes_done == incoming.bytes_total;
    if !complete {
        if let Some(record) = guard.transfers.set_state(
            transfer_id,
            TransferState::Failed,
            Some("transfer ended with incomplete files".to_owned()),
        ) {
            guard.emit_transfer_progress(&record, true);
        }
        return Some(Frame::TransferComplete(TransferComplete {
            transfer_id: transfer_id.to_owned(),
            ok: false,
            error: Some("incomplete files".to_owned()),
        }));
    }
    if let Some(record) = guard
        .transfers
        .set_state(transfer_id, TransferState::Done, None)
    {
        guard.emit_transfer_progress(&record, true);
    }
    Some(Frame::TransferComplete(TransferComplete {
        transfer_id: transfer_id.to_owned(),
        ok: true,
        error: None,
    }))
}

async fn fail_incoming(
    inner: &Arc<Mutex<ServiceInner>>,
    transfer_id: &str,
    reason: &str,
    control: &Sender<Frame>,
) {
    {
        let mut guard = inner.lock().unwrap_or_else(PoisonError::into_inner);
        guard.incoming_transfers.remove(transfer_id);
        if let Some(record) =
            guard
                .transfers
                .set_state(transfer_id, TransferState::Failed, Some(reason.to_owned()))
        {
            guard.emit_transfer_progress(&record, true);
        }
    }
    let _ = control
        .send(Frame::TransferComplete(TransferComplete {
            transfer_id: transfer_id.to_owned(),
            ok: false,
            error: Some(reason.to_owned()),
        }))
        .await;
}
