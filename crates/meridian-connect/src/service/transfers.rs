mod incoming;

use std::{
    collections::HashSet,
    fs::File,
    io::Read as _,
    path::PathBuf,
    sync::{
        Arc, Mutex, PoisonError,
        atomic::{AtomicBool, Ordering},
    },
};

use async_channel::Sender;
use rustix::fs::{Mode, OFlags, open};
use sha2::{Digest as _, Sha256};
use uuid::Uuid;

use self::incoming::{DiskWriteOp, spawn_incoming_disk_worker};
pub(super) use self::incoming::{
    handle_file_chunk, handle_file_complete, handle_transfer_complete, handle_transfer_offer,
};
use super::{ServiceError, ServiceInner, ensure_session, session::SessionChannels};
use crate::{
    protocol::{
        DecisionKind, FileChunk, FileComplete, Frame, MAX_DATA_CHUNK_BYTES, OfferEntry,
        TransferComplete, TransferDecision, TransferOffer, WireTransferKind,
    },
    transfer::{
        MAX_LABEL_BYTES, PlannedReceive, SendPlan, TransferDirection, TransferKind, TransferRecord,
        TransferState, collect_send_plan, create_pinned_dirs, sanitize_label, unix_now_secs,
        validate_link_payload,
    },
};

/// Caps in-flight file read chunks between disk worker thread and socket writer.
const DISK_PIPE_CAPACITY: usize = 4;

pub(super) struct OutgoingTransfer {
    pub(super) peer_id: String,
    pub(super) plan: Option<SendPlan>,
    pub(super) cancel: Arc<AtomicBool>,
}

pub(super) struct IncomingTransfer {
    pub(super) peer_id: String,
    pub(super) kind: TransferKind,
    pub(super) expected_files: u32,
    pub(super) bytes_total: u64,
    pub(super) bytes_done: u64,
    pub(super) files_done: u32,
    pub(super) entry_meta: Vec<(bool, u64)>,
    pub(super) completed_entries: HashSet<u32>,
    pub(super) current_index: Option<u32>,
    pub(super) accepted: bool,
    pub(super) pending_plan: Option<PlannedReceive>,
    disk_tx: Option<Sender<DiskWriteOp>>,
}

enum DiskReadItem {
    Chunk {
        entry_index: u32,
        offset: u64,
        data: Vec<u8>,
    },
    FileDone {
        entry_index: u32,
        sha256_hex: String,
    },
    Error(String),
}

pub(super) async fn send_files_inner(
    inner: &Arc<Mutex<ServiceInner>>,
    device_id: &str,
    paths: Vec<PathBuf>,
) -> Result<String, ServiceError> {
    let plan = meridian_loop::off_thread(move || collect_send_plan(&paths))
        .await
        .map_err(|_| ServiceError::Stopped)??;
    let channels = ensure_session(inner, device_id).await?;
    let transfer_id = Uuid::new_v4().to_string();
    let offer = build_file_offer(&transfer_id, &plan);
    register_outgoing_files(inner, device_id, &transfer_id, plan);

    if channels
        .control
        .send(Frame::TransferOffer(offer))
        .await
        .is_err()
    {
        rollback_failed_offer(inner, &transfer_id);
        return Err(ServiceError::Unreachable(device_id.to_owned()));
    }
    Ok(transfer_id)
}

fn build_file_offer(transfer_id: &str, plan: &SendPlan) -> TransferOffer {
    let entries = plan
        .entries
        .iter()
        .map(|entry| OfferEntry {
            relative_path: entry.relative_path.clone(),
            size: entry.size,
            is_dir: entry.is_dir,
        })
        .collect();
    TransferOffer {
        transfer_id: transfer_id.to_owned(),
        kind: plan.kind.to_wire(),
        title: plan.title.clone(),
        total_bytes: plan.total_bytes,
        entries,
        link_url: None,
        link_text: None,
    }
}

fn register_outgoing_files(
    inner: &Arc<Mutex<ServiceInner>>,
    device_id: &str,
    transfer_id: &str,
    plan: SendPlan,
) {
    let now = unix_now_secs();
    let mut guard = inner.lock().unwrap_or_else(PoisonError::into_inner);
    let peer_name = guard
        .paired_cache
        .get(device_id)
        .map(|device| device.name.clone())
        .unwrap_or_default();
    let record = TransferRecord {
        id: transfer_id.to_owned(),
        peer_id: device_id.to_owned(),
        peer_name,
        direction: TransferDirection::Outgoing,
        kind: plan.kind,
        title: plan.title.clone(),
        state: TransferState::PendingApproval,
        bytes_done: 0,
        bytes_total: plan.total_bytes,
        files_done: 0,
        files_total: plan.files_total,
        speed_bps: 0,
        eta_secs: None,
        saved_paths: plan
            .entries
            .iter()
            .map(|entry| entry.source_path.clone())
            .collect(),
        link_url: None,
        link_text: None,
        error: None,
        created_at: now,
        updated_at: now,
    };
    guard.outgoing_transfers.insert(
        transfer_id.to_owned(),
        OutgoingTransfer {
            peer_id: device_id.to_owned(),
            plan: Some(plan),
            cancel: Arc::new(AtomicBool::new(false)),
        },
    );
    guard.insert_transfer_record(record);
}

pub(super) async fn send_link_inner(
    inner: &Arc<Mutex<ServiceInner>>,
    device_id: &str,
    url: Option<String>,
    text: Option<String>,
) -> Result<String, ServiceError> {
    let link = validate_link_payload(url.as_deref(), text.as_deref())?;
    let channels = ensure_session(inner, device_id).await?;
    let transfer_id = Uuid::new_v4().to_string();
    let offer = TransferOffer {
        transfer_id: transfer_id.clone(),
        kind: WireTransferKind::Link,
        title: link.title.clone(),
        total_bytes: 0,
        entries: Vec::new(),
        link_url: link.url.clone(),
        link_text: link.text.clone(),
    };
    register_outgoing_link(inner, device_id, &transfer_id, link);

    if channels
        .control
        .send(Frame::TransferOffer(offer))
        .await
        .is_err()
    {
        rollback_failed_offer(inner, &transfer_id);
        return Err(ServiceError::Unreachable(device_id.to_owned()));
    }
    Ok(transfer_id)
}

fn register_outgoing_link(
    inner: &Arc<Mutex<ServiceInner>>,
    device_id: &str,
    transfer_id: &str,
    link: crate::transfer::SanitizedLink,
) {
    let now = unix_now_secs();
    let mut guard = inner.lock().unwrap_or_else(PoisonError::into_inner);
    let peer_name = guard
        .paired_cache
        .get(device_id)
        .map(|device| device.name.clone())
        .unwrap_or_default();
    let record = TransferRecord {
        id: transfer_id.to_owned(),
        peer_id: device_id.to_owned(),
        peer_name,
        direction: TransferDirection::Outgoing,
        kind: TransferKind::Link,
        title: link.title,
        state: TransferState::PendingApproval,
        bytes_done: 0,
        bytes_total: 0,
        files_done: 0,
        files_total: 1,
        speed_bps: 0,
        eta_secs: None,
        saved_paths: Vec::new(),
        link_url: link.url,
        link_text: link.text,
        error: None,
        created_at: now,
        updated_at: now,
    };
    guard.outgoing_transfers.insert(
        transfer_id.to_owned(),
        OutgoingTransfer {
            peer_id: device_id.to_owned(),
            plan: None,
            cancel: Arc::new(AtomicBool::new(false)),
        },
    );
    guard.insert_transfer_record(record);
}

fn rollback_failed_offer(inner: &Arc<Mutex<ServiceInner>>, transfer_id: &str) {
    let mut guard = inner.lock().unwrap_or_else(PoisonError::into_inner);
    guard.outgoing_transfers.remove(transfer_id);
    if let Some(record) = guard.transfers.set_state(
        transfer_id,
        TransferState::Failed,
        Some("peer disconnected".to_owned()),
    ) {
        guard.emit_transfer_progress(&record, true);
    }
}

enum PendingAccept {
    Link(Option<Sender<Frame>>),
    Files(String, PlannedReceive),
}

pub(super) async fn accept_transfer_inner(
    inner: &Arc<Mutex<ServiceInner>>,
    transfer_id: &str,
) -> Result<(), ServiceError> {
    let (peer_id, plan) = match take_pending_accept(inner, transfer_id)? {
        PendingAccept::Link(control) => return send_link_accept(control, transfer_id).await,
        PendingAccept::Files(peer_id, plan) => (peer_id, plan),
    };
    let prepared = meridian_loop::off_thread(move || {
        create_pinned_dirs(&plan.root_fd, &plan.entries)?;
        Ok::<PlannedReceive, crate::transfer::TransferError>(plan)
    })
    .await
    .map_err(|_| ServiceError::Stopped)?;

    let plan = match prepared {
        Ok(plan) => plan,
        Err(error) => {
            abort_failed_accept(inner, transfer_id, &peer_id, &error.to_string()).await;
            return Err(ServiceError::Transfer(error));
        }
    };
    let control = activate_accepted_files(inner, transfer_id, &peer_id, plan)?;
    if let Some(control) = control {
        let _ = control
            .send(Frame::TransferDecision(TransferDecision {
                transfer_id: transfer_id.to_owned(),
                decision: DecisionKind::Accept,
                reason: None,
            }))
            .await;
    }
    Ok(())
}

fn take_pending_accept(
    inner: &Arc<Mutex<ServiceInner>>,
    transfer_id: &str,
) -> Result<PendingAccept, ServiceError> {
    let mut guard = inner.lock().unwrap_or_else(PoisonError::into_inner);
    if !guard.config.enabled {
        return Err(ServiceError::Disabled);
    }
    let Some(incoming) = guard.incoming_transfers.get_mut(transfer_id) else {
        return Err(ServiceError::UnknownTransfer(transfer_id.to_owned()));
    };
    if incoming.accepted {
        return Err(ServiceError::TransferNotPending(transfer_id.to_owned()));
    }
    let peer_id = incoming.peer_id.clone();
    if incoming.kind == TransferKind::Link {
        guard.incoming_transfers.remove(transfer_id);
        let control = guard
            .sessions
            .get(&peer_id)
            .map(|session| session.channels.control.clone());
        if let Some(record) = guard
            .transfers
            .set_state(transfer_id, TransferState::Done, None)
        {
            guard.emit_transfer_progress(&record, true);
        }
        return Ok(PendingAccept::Link(control));
    }
    let Some(plan) = incoming.pending_plan.take() else {
        return Err(ServiceError::TransferNotPending(transfer_id.to_owned()));
    };
    Ok(PendingAccept::Files(peer_id, plan))
}

async fn abort_failed_accept(
    inner: &Arc<Mutex<ServiceInner>>,
    transfer_id: &str,
    peer_id: &str,
    reason: &str,
) {
    let control = fail_pending_accept(inner, transfer_id, peer_id, reason);
    if let Some(control) = control {
        let _ = control
            .send(Frame::TransferDecision(TransferDecision {
                transfer_id: transfer_id.to_owned(),
                decision: DecisionKind::Decline,
                reason: Some(reason.to_owned()),
            }))
            .await;
    }
}

fn activate_accepted_files(
    inner: &Arc<Mutex<ServiceInner>>,
    transfer_id: &str,
    peer_id: &str,
    plan: PlannedReceive,
) -> Result<Option<Sender<Frame>>, ServiceError> {
    let mut guard = inner.lock().unwrap_or_else(PoisonError::into_inner);
    if !guard.config.enabled {
        return Err(ServiceError::Disabled);
    }
    let Some(incoming) = guard.incoming_transfers.get_mut(transfer_id) else {
        return Err(ServiceError::UnknownTransfer(transfer_id.to_owned()));
    };
    incoming.disk_tx = Some(spawn_incoming_disk_worker(plan));
    incoming.accepted = true;
    if let Some(record) = guard
        .transfers
        .set_state(transfer_id, TransferState::Running, None)
    {
        guard.emit_transfer_progress(&record, true);
    }
    Ok(guard
        .sessions
        .get(peer_id)
        .map(|session| session.channels.control.clone()))
}

async fn send_link_accept(
    control: Option<Sender<Frame>>,
    transfer_id: &str,
) -> Result<(), ServiceError> {
    if let Some(control) = control {
        let _ = control
            .send(Frame::TransferDecision(TransferDecision {
                transfer_id: transfer_id.to_owned(),
                decision: DecisionKind::Accept,
                reason: None,
            }))
            .await;
        let _ = control
            .send(Frame::TransferComplete(TransferComplete {
                transfer_id: transfer_id.to_owned(),
                ok: true,
                error: None,
            }))
            .await;
    }
    Ok(())
}

fn fail_pending_accept(
    inner: &Arc<Mutex<ServiceInner>>,
    transfer_id: &str,
    peer_id: &str,
    reason: &str,
) -> Option<Sender<Frame>> {
    let mut guard = inner.lock().unwrap_or_else(PoisonError::into_inner);
    guard.incoming_transfers.remove(transfer_id);
    if let Some(record) =
        guard
            .transfers
            .set_state(transfer_id, TransferState::Failed, Some(reason.to_owned()))
    {
        guard.emit_transfer_progress(&record, true);
    }
    guard
        .sessions
        .get(peer_id)
        .map(|session| session.channels.control.clone())
}

pub(super) async fn deny_transfer_inner(
    inner: &Arc<Mutex<ServiceInner>>,
    transfer_id: &str,
) -> Result<(), ServiceError> {
    let control = {
        let mut guard = inner.lock().unwrap_or_else(PoisonError::into_inner);
        let Some(incoming) = guard.incoming_transfers.remove(transfer_id) else {
            return Err(ServiceError::UnknownTransfer(transfer_id.to_owned()));
        };
        if let Some(record) = guard.transfers.set_state(
            transfer_id,
            TransferState::Declined,
            Some("declined by user".to_owned()),
        ) {
            guard.emit_transfer_progress(&record, true);
        }
        guard
            .sessions
            .get(&incoming.peer_id)
            .map(|session| session.channels.control.clone())
    };
    if let Some(control) = control {
        let _ = control
            .send(Frame::TransferDecision(TransferDecision {
                transfer_id: transfer_id.to_owned(),
                decision: DecisionKind::Decline,
                reason: Some("declined by user".to_owned()),
            }))
            .await;
    }
    Ok(())
}

pub(super) async fn cancel_transfer_inner(
    inner: &Arc<Mutex<ServiceInner>>,
    transfer_id: &str,
) -> Result<(), ServiceError> {
    let control = {
        let mut guard = inner.lock().unwrap_or_else(PoisonError::into_inner);
        let peer_id = if let Some(outgoing) = guard.outgoing_transfers.remove(transfer_id) {
            outgoing.cancel.store(true, Ordering::Relaxed);
            Some(outgoing.peer_id)
        } else {
            guard
                .incoming_transfers
                .remove(transfer_id)
                .map(|incoming| incoming.peer_id)
        };
        let Some(peer_id) = peer_id else {
            return Err(ServiceError::UnknownTransfer(transfer_id.to_owned()));
        };
        if let Some(record) = guard.transfers.set_state(
            transfer_id,
            TransferState::Canceled,
            Some("canceled".to_owned()),
        ) {
            guard.emit_transfer_progress(&record, true);
        }
        guard
            .sessions
            .get(&peer_id)
            .map(|session| session.channels.control.clone())
    };
    if let Some(control) = control {
        let _ = control
            .send(Frame::TransferDecision(TransferDecision {
                transfer_id: transfer_id.to_owned(),
                decision: DecisionKind::Cancel,
                reason: Some("canceled".to_owned()),
            }))
            .await;
    }
    Ok(())
}

pub(super) async fn handle_transfer_decision(
    inner: &Arc<Mutex<ServiceInner>>,
    peer_id: &str,
    decision: TransferDecision,
    channels: &SessionChannels,
) {
    let clean_reason = decision
        .reason
        .as_deref()
        .map(|text| sanitize_label(text, MAX_LABEL_BYTES))
        .filter(|text| !text.is_empty());
    match decision.decision {
        DecisionKind::Accept => {
            handle_accept_decision(inner, peer_id, decision.transfer_id, channels);
        }
        DecisionKind::Decline => {
            let mut guard = inner.lock().unwrap_or_else(PoisonError::into_inner);
            let owned = guard
                .outgoing_transfers
                .get(&decision.transfer_id)
                .is_some_and(|out| out.peer_id == peer_id);
            if !owned {
                return;
            }
            if let Some(out) = guard.outgoing_transfers.remove(&decision.transfer_id) {
                out.cancel.store(true, Ordering::Relaxed);
                if let Some(record) = guard.transfers.set_state(
                    &decision.transfer_id,
                    TransferState::Declined,
                    clean_reason,
                ) {
                    guard.emit_transfer_progress(&record, true);
                }
            }
        }
        DecisionKind::Cancel => {
            handle_cancel_decision(inner, peer_id, &decision.transfer_id, clean_reason);
        }
    }
}

fn handle_accept_decision(
    inner: &Arc<Mutex<ServiceInner>>,
    peer_id: &str,
    transfer_id: String,
    channels: &SessionChannels,
) {
    let start_plan = {
        let mut guard = inner.lock().unwrap_or_else(PoisonError::into_inner);
        if !guard.config.enabled {
            return;
        }
        let Some(outgoing) = guard.outgoing_transfers.get_mut(&transfer_id) else {
            return;
        };
        if outgoing.peer_id != peer_id {
            return;
        }
        let plan = outgoing.plan.take();
        let cancel = Arc::clone(&outgoing.cancel);
        if let Some(record) = guard
            .transfers
            .set_state(&transfer_id, TransferState::Running, None)
        {
            guard.emit_transfer_progress(&record, true);
        }
        plan.map(|plan| (plan, cancel))
    };
    if let Some((plan, cancel)) = start_plan {
        let inner_bg = Arc::clone(inner);
        let tx_channels = channels.clone();
        meridian_loop::spawn(async move {
            stream_outgoing_files(inner_bg, transfer_id, plan, cancel, tx_channels).await;
        });
    }
}

fn handle_cancel_decision(
    inner: &Arc<Mutex<ServiceInner>>,
    peer_id: &str,
    transfer_id: &str,
    clean_reason: Option<String>,
) {
    let mut guard = inner.lock().unwrap_or_else(PoisonError::into_inner);
    let mut changed = false;
    if guard
        .outgoing_transfers
        .get(transfer_id)
        .is_some_and(|out| out.peer_id == peer_id)
        && let Some(out) = guard.outgoing_transfers.remove(transfer_id)
    {
        out.cancel.store(true, Ordering::Relaxed);
        changed = true;
    }
    if guard
        .incoming_transfers
        .get(transfer_id)
        .is_some_and(|incoming| incoming.peer_id == peer_id)
        && guard.incoming_transfers.remove(transfer_id).is_some()
    {
        changed = true;
    }
    if changed
        && let Some(record) =
            guard
                .transfers
                .set_state(transfer_id, TransferState::Canceled, clean_reason)
    {
        guard.emit_transfer_progress(&record, true);
    }
}

async fn stream_outgoing_files(
    inner: Arc<Mutex<ServiceInner>>,
    transfer_id: String,
    plan: SendPlan,
    cancel: Arc<AtomicBool>,
    channels: SessionChannels,
) {
    let (disk_tx, disk_rx) = async_channel::bounded::<DiskReadItem>(DISK_PIPE_CAPACITY);
    let cancel_reader = Arc::clone(&cancel);
    meridian_loop::spawn(async move {
        let _ = meridian_loop::off_thread(move || {
            read_plan_chunks_blocking(&plan, &cancel_reader, &disk_tx);
        })
        .await;
    });

    let mut bytes_done = 0_u64;
    let mut files_done = 0_u32;
    while let Ok(item) = disk_rx.recv().await {
        if cancel.load(Ordering::Relaxed) {
            return;
        }
        let step_ok = send_outgoing_item(
            &inner,
            &transfer_id,
            item,
            &cancel,
            &channels,
            &mut bytes_done,
            &mut files_done,
        )
        .await;
        if !step_ok {
            return;
        }
    }

    if !cancel.load(Ordering::Relaxed) {
        let _ = channels
            .data
            .send(Frame::TransferComplete(TransferComplete {
                transfer_id,
                ok: true,
                error: None,
            }))
            .await;
    }
}

async fn send_outgoing_item(
    inner: &Arc<Mutex<ServiceInner>>,
    transfer_id: &str,
    item: DiskReadItem,
    cancel: &AtomicBool,
    channels: &SessionChannels,
    bytes_done: &mut u64,
    files_done: &mut u32,
) -> bool {
    match item {
        DiskReadItem::Chunk {
            entry_index,
            offset,
            data,
        } => {
            let len = data.len() as u64;
            let frame = Frame::FileChunk(FileChunk {
                transfer_id: transfer_id.to_owned(),
                entry_index,
                offset,
                data,
            });
            if channels.data.send(frame).await.is_err() {
                cancel.store(true, Ordering::Relaxed);
                fail_outgoing(inner, transfer_id, "connection closed", &channels.control).await;
                return false;
            }
            *bytes_done = bytes_done.saturating_add(len);
            update_progress(inner, transfer_id, *bytes_done, *files_done, None, false);
            true
        }
        DiskReadItem::FileDone {
            entry_index,
            sha256_hex,
        } => {
            let frame = Frame::FileComplete(FileComplete {
                transfer_id: transfer_id.to_owned(),
                entry_index,
                sha256_hex,
            });
            if channels.data.send(frame).await.is_err() {
                cancel.store(true, Ordering::Relaxed);
                fail_outgoing(inner, transfer_id, "connection closed", &channels.control).await;
                return false;
            }
            *files_done = files_done.saturating_add(1);
            update_progress(inner, transfer_id, *bytes_done, *files_done, None, true);
            true
        }
        DiskReadItem::Error(message) => {
            fail_outgoing(inner, transfer_id, &message, &channels.control).await;
            false
        }
    }
}

fn read_plan_chunks_blocking(plan: &SendPlan, cancel: &AtomicBool, tx: &Sender<DiskReadItem>) {
    let mut buf = vec![0_u8; MAX_DATA_CHUNK_BYTES];
    for (index, entry) in plan.entries.iter().enumerate() {
        if entry.is_dir {
            continue;
        }
        if cancel.load(Ordering::Relaxed) {
            return;
        }
        let Ok(entry_index) = u32::try_from(index) else {
            let _ = tx.send_blocking(DiskReadItem::Error("entry index overflow".to_owned()));
            return;
        };
        if !stream_one_source_file(entry, entry_index, cancel, &mut buf, tx) {
            return;
        }
    }
}

fn open_regular_source(path: &std::path::Path) -> Result<File, crate::transfer::TransferError> {
    let fd = open(
        path,
        OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC,
        Mode::empty(),
    )
    .map_err(std::io::Error::from)?;
    let file = File::from(fd);
    if !file.metadata().is_ok_and(|meta| meta.is_file()) {
        return Err(crate::transfer::TransferError::InvalidPath(format!(
            "{} is not a regular file",
            path.display()
        )));
    }
    Ok(file)
}

fn stream_one_source_file(
    entry: &crate::transfer::SendEntry,
    entry_index: u32,
    cancel: &AtomicBool,
    buf: &mut [u8],
    tx: &Sender<DiskReadItem>,
) -> bool {
    let mut file = match open_regular_source(&entry.source_path) {
        Ok(file) => file,
        Err(error) => {
            let _ = tx.send_blocking(DiskReadItem::Error(error.to_string()));
            return false;
        }
    };
    let mut hasher = Sha256::new();
    let mut offset = 0_u64;
    loop {
        if cancel.load(Ordering::Relaxed) {
            return false;
        }
        let read = match file.read(buf) {
            Ok(0) => break,
            Ok(read) => read,
            Err(error) => {
                let _ = tx.send_blocking(DiskReadItem::Error(error.to_string()));
                return false;
            }
        };
        hasher.update(&buf[..read]);
        if tx
            .send_blocking(DiskReadItem::Chunk {
                entry_index,
                offset,
                data: buf[..read].to_vec(),
            })
            .is_err()
        {
            return false;
        }
        offset = offset.saturating_add(read as u64);
    }
    if offset != entry.size {
        let _ = tx.send_blocking(DiskReadItem::Error(
            "source file size changed during transfer".to_owned(),
        ));
        return false;
    }
    let sha256_hex = hex::encode(hasher.finalize());
    tx.send_blocking(DiskReadItem::FileDone {
        entry_index,
        sha256_hex,
    })
    .is_ok()
}

async fn fail_outgoing(
    inner: &Arc<Mutex<ServiceInner>>,
    transfer_id: &str,
    message: &str,
    control: &Sender<Frame>,
) {
    {
        let mut guard = inner.lock().unwrap_or_else(PoisonError::into_inner);
        guard.outgoing_transfers.remove(transfer_id);
        if let Some(record) =
            guard
                .transfers
                .set_state(transfer_id, TransferState::Failed, Some(message.to_owned()))
        {
            guard.emit_transfer_progress(&record, true);
        }
    }
    let _ = control
        .send(Frame::TransferComplete(TransferComplete {
            transfer_id: transfer_id.to_owned(),
            ok: false,
            error: Some(message.to_owned()),
        }))
        .await;
}

fn update_progress(
    inner: &Arc<Mutex<ServiceInner>>,
    transfer_id: &str,
    bytes_done: u64,
    files_done: u32,
    saved_path: Option<PathBuf>,
    force_emit: bool,
) {
    let mut guard = inner.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(record) =
        guard
            .transfers
            .update_progress(transfer_id, bytes_done, files_done, saved_path)
    {
        guard.emit_transfer_progress(&record, force_emit);
    }
}
