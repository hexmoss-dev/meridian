use std::{
    any::Any,
    fmt,
    ops::Range,
    os::fd::{AsFd, BorrowedFd, OwnedFd},
    sync::Arc,
    time::{Duration, Instant},
};

use ash::vk;

use crate::{
    Access, Commands, Device, Host, Mapped, Pass, Semaphore, Timeline, VulkanError,
    export_sync_file, image::ImageState, import_sync_file,
};

use super::{
    Renderer,
    barriers::{Use, before},
    texture::{Storage, Texture},
};

const MAX_RUNS: usize = 16;
// Caps retained GPU timing entries so callers that never drain `take_gpu_runs`
// cannot grow `finished` without bound.
pub(super) const MAX_FINISHED_RUNS: usize = 256;

/// What the copies of textures uploaded at the start of a run are marked
/// as, while passes are timed.
pub const UPLOADS: &str = "uploads";

pub(super) struct Run {
    pub(super) commands: Commands,
    pub(super) done: Option<Semaphore>,
    pub(super) arena: Option<Mapped>,
}

impl Run {
    fn ensure_done(&mut self, device: &Arc<Device>) -> Result<&Semaphore, VulkanError> {
        if self.done.is_none() {
            self.done = Some(Semaphore::exportable(device)?);
        }
        Ok(self.done.as_ref().expect("semaphore initialized above"))
    }

    fn export_done(&mut self, device: &Arc<Device>) -> Result<Option<OwnedFd>, VulkanError> {
        let exported = self
            .done
            .as_ref()
            .expect("exportable semaphore created before submit")
            .export_sync_file();
        self.finish_export(device, exported)
    }

    pub(super) fn finish_export(
        &mut self,
        device: &Arc<Device>,
        exported: Result<Option<OwnedFd>, VulkanError>,
    ) -> Result<Option<OwnedFd>, VulkanError> {
        if exported.is_err() {
            if let Some(signaled) = self.done.take() {
                self.commands.keep(signaled);
            }
            self.done = Semaphore::exportable(device).ok();
        }
        exported
    }
}

pub(super) fn is_implicit_sync_unsupported(error: &std::io::Error) -> bool {
    matches!(
        rustix::io::Errno::from_io_error(error),
        Some(rustix::io::Errno::NOTTY | rustix::io::Errno::OPNOTSUPP)
    )
}

pub(crate) struct Recording {
    pub(super) run: usize,
    pub buffer: vk::CommandBuffer,
    waits: Vec<Semaphore>,
    pub(super) shared: Vec<(Texture, Access)>,
    pub(crate) export_sync: bool,
    textures: Vec<Texture>,
    kept: Vec<Box<dyn Any>>,
    fenced: Vec<Box<dyn Fenced>>,
    saved_layouts: Vec<(Texture, ImageState)>,
    saved_fresh: Vec<Texture>,
    arena_used: usize,
}

/// What a frame uses only until the GPU's work on it is fenced: given the
/// run's sync file once it is submitted with one, and let go of then.
pub trait Fenced {
    /// Whether it took the sync file; one that did not is kept until the
    /// run ends.
    fn fenced(&self, sync_file: BorrowedFd<'_>) -> bool;
}

impl Recording {
    pub(crate) fn extend_waits(&mut self, waits: Vec<Semaphore>) {
        self.waits.extend(waits);
    }

    pub(super) fn save_layout(&mut self, texture: &Texture, old: ImageState) {
        if !self
            .saved_layouts
            .iter()
            .any(|(saved, _)| saved.same(texture))
        {
            self.saved_layouts.push((texture.clone(), old));
        }
    }

    pub(super) fn save_fresh(&mut self, texture: &Texture) {
        if !self.saved_fresh.iter().any(|saved| saved.same(texture)) {
            self.saved_fresh.push(texture.clone());
        }
    }

    /// Notes a dmabuf the run uses, to wait for its fences first and hand
    /// it the run's after.
    pub fn touch(&mut self, texture: &Texture, used: Use) {
        if !texture.is_shared() {
            return;
        }
        let access = if used.writes() {
            Access::Write
        } else {
            Access::Read
        };
        match self
            .shared
            .iter_mut()
            .find(|(touched, _)| touched.same(texture))
        {
            Some((_, kept)) if access == Access::Write => *kept = Access::Write,
            Some(_) => {}
            None => self.shared.push((texture.clone(), access)),
        }
    }

    pub fn keep(&mut self, value: impl Any) {
        self.kept.push(Box::new(value));
    }

    pub(crate) fn keep_texture(&mut self, texture: Texture) {
        self.textures.push(texture);
    }

    pub(crate) fn keep_textures(&mut self, textures: impl IntoIterator<Item = Texture>) {
        self.textures.extend(textures);
    }

    pub(crate) fn extend_kept(&mut self, values: impl IntoIterator<Item = Box<dyn Any>>) {
        self.kept.extend(values);
    }

    pub fn hand_back(&mut self, values: impl IntoIterator<Item = Box<dyn Fenced>>) {
        self.fenced.extend(values);
    }
}

/// How a run ends: the value the renderer's timeline reaches then, and a
/// sync file that signals then where one was taken out.
pub struct Ended {
    timeline: Arc<Timeline>,
    value: u64,
    sync_file: Option<OwnedFd>,
}

impl fmt::Debug for Ended {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Ended")
            .field("value", &self.value)
            .field("sync_file", &self.sync_file)
            .finish_non_exhaustive()
    }
}

impl Ended {
    pub fn ticket(&self) -> u64 {
        self.value
    }

    pub fn sync_file(&self) -> Option<BorrowedFd<'_>> {
        self.sync_file.as_ref().map(AsFd::as_fd)
    }

    /// Whether it ended, without waiting.
    ///
    /// # Errors
    /// When the GPU is lost.
    pub fn reached(&self) -> Result<bool, VulkanError> {
        if !self.timeline.submitted(self.value) {
            return Ok(false);
        }
        self.timeline.reached(self.value)
    }

    /// Waits for it to end, `timeout` at most, none for as long as it
    /// takes.
    ///
    /// # Errors
    /// When the GPU fails, or does not end it in time.
    pub fn wait(&self, timeout: Option<Duration>) -> Result<(), VulkanError> {
        if !self.timeline.submitted(self.value) {
            return Err(VulkanError::Misuse(
                "waiting for frames not submitted, never flushed",
            ));
        }
        let nanos = timeout.map_or(u64::MAX, |timeout| {
            u64::try_from(timeout.as_nanos()).unwrap_or(u64::MAX)
        });
        self.timeline.wait(self.value, nanos)
    }

    /// Whether it is a run of `renderer`, which runs after it on the same
    /// queue in order.
    pub fn of(&self, renderer: &Renderer) -> bool {
        Arc::ptr_eq(&self.timeline, &renderer.timeline)
    }
}

pub(super) fn upload_batches<T>(
    uploads: &[T],
    same_target: impl Fn(&T, &T) -> bool,
) -> Vec<Range<usize>> {
    if uploads.is_empty() {
        return Vec::new();
    }
    let mut batches = Vec::new();
    let mut start = 0;
    for index in 0..uploads.len() {
        if uploads[start..index]
            .iter()
            .any(|prev| same_target(prev, &uploads[index]))
        {
            batches.push(start..index);
            start = index;
        }
    }
    batches.push(start..uploads.len());
    batches
}

impl Renderer {
    /// Each run that ended since this was last asked, in submission order,
    /// with its timeline ticket and GPU time; none where GPU timing is off or
    /// the queue keeps no time.
    pub fn take_gpu_runs(&mut self) -> Option<Vec<(u64, crate::Took)>> {
        if !self.timing_gpu {
            return None;
        }
        self.device.timestamp_period?;
        let _ = self.timeline.read();
        for at in 0..self.runs.len() {
            self.count_gpu_time(at);
        }
        let mut runs: Vec<_> = self.finished.drain(..).collect();
        runs.sort_by_key(|(ticket, _)| *ticket);
        Some(runs)
    }

    /// How long the GPU took over the runs that ended since this was last
    /// asked; none where GPU timing is off or the queue keeps no time.
    pub fn take_gpu_time(&mut self) -> Option<Duration> {
        let runs = self.take_gpu_runs()?;
        let mut total = Duration::ZERO;
        for (_, took) in runs {
            total += took.run;
            if self.timing_passes {
                self.passes.extend(took.passes);
            }
        }
        Some(total)
    }

    /// Enables or disables GPU timestamp query recording and per-run timing
    /// collection. Disabling avoids creating query pools, recording timestamps,
    /// and polling query results on callers that do not report GPU timings.
    pub fn time_gpu(&mut self, on: bool) {
        self.timing_gpu = on;
        for run in &self.runs {
            run.commands.set_timing(on);
        }
        if !on {
            self.timing_passes = false;
            self.finished.clear();
            self.passes.clear();
        }
    }

    /// Has each frame's time told apart from the rest of its run's, at the
    /// cost of the GPU finishing each before the next starts.
    pub fn time_passes(&mut self, on: bool) {
        if on && !self.timing_gpu {
            self.time_gpu(true);
        }
        self.timing_passes = on;
        self.passes.clear();
    }

    /// How long the frames of the runs that ended since this was last asked
    /// took, and the uploads before them, while they are timed.
    pub fn take_gpu_passes(&mut self) -> Vec<(Pass, Duration)> {
        std::mem::take(&mut self.passes)
    }

    pub(crate) fn mark_pass(&self, recording: &Recording, pass: Pass) {
        if self.timing_gpu && self.timing_passes {
            self.runs[recording.run].commands.mark(pass);
        }
    }

    fn count_gpu_time(&mut self, at: usize) {
        if !self.timing_gpu {
            return;
        }
        let Some((ticket, took)) = self.runs[at].commands.gpu_time() else {
            return;
        };
        if self.finished.len() >= MAX_FINISHED_RUNS {
            self.finished.pop_front();
        }
        self.finished.push_back((ticket, took));
    }

    pub(crate) fn import_waits(
        &self,
        sync_files: impl IntoIterator<Item = OwnedFd>,
    ) -> Result<Vec<Semaphore>, VulkanError> {
        sync_files
            .into_iter()
            .map(|sync_file| Semaphore::from_sync_file(&self.device, sync_file))
            .collect()
    }

    pub(crate) fn restore_open(&mut self, recording: Recording) {
        self.open = Some(recording);
    }

    pub(super) fn abandon(&mut self, mut recording: Recording) {
        for (texture, layout) in recording.saved_layouts.drain(..) {
            if let Storage::Own(image) = &texture.0.storage {
                image.layout.replace(layout);
            }
        }
        for texture in recording.saved_fresh.drain(..) {
            if let Storage::Shared { image } = &texture.0.storage {
                image.restore_fresh();
            }
        }
        self.runs[recording.run].commands.reset();
    }

    pub(crate) fn begin(&mut self) -> Result<Recording, VulkanError> {
        self.device.ensure_alive("running commands")?;
        let sync_files = std::mem::take(&mut self.waits);
        let waits = self.import_waits(sync_files)?;
        if let Some(mut recording) = self.open.take() {
            recording.extend_waits(waits);
            self.record_uploads(&mut recording);
            return Ok(recording);
        }
        // An idle run, else the one that ran first if it ended since.
        let idle = self
            .runs
            .iter()
            .position(|run| run.commands.ticket().is_none());
        let oldest = self
            .runs
            .iter()
            .enumerate()
            .min_by_key(|(_, run)| run.commands.ticket())
            .map(|(at, _)| at);
        let free = match idle {
            Some(at) => Some(at),
            None => match oldest {
                Some(at) if self.runs[at].commands.done()? => Some(at),
                _ => None,
            },
        };
        let run = match free {
            Some(free) => free,
            None if self.runs.len() < MAX_RUNS => {
                self.runs.push(Run {
                    commands: Commands::new_timed(
                        &self.device,
                        self.device.graphics,
                        &self.timeline,
                        self.timing_gpu,
                    )?,
                    done: Some(Semaphore::exportable(&self.device)?),
                    arena: None,
                });
                self.runs.len() - 1
            }
            None => oldest.unwrap_or(0),
        };
        // A run reused before its time was taken is counted all the same.
        self.runs[run].commands.wait(None)?;
        self.count_gpu_time(run);
        let buffer = self.runs[run].commands.begin()?;
        let mut recording = Recording {
            run,
            buffer,
            waits,
            shared: Vec::new(),
            export_sync: false,
            textures: Vec::new(),
            kept: Vec::new(),
            fenced: Vec::new(),
            saved_layouts: Vec::new(),
            saved_fresh: Vec::new(),
            arena_used: 0,
        };
        self.record_uploads(&mut recording);
        Ok(recording)
    }

    fn record_uploads(&mut self, recording: &mut Recording) {
        let buffer = recording.buffer;
        let uploads = std::mem::take(&mut self.uploads);
        // Batch barriers across distinct textures while splitting batches on
        // repeated targets to preserve write-after-write ordering.
        let mut barriers = Vec::new();
        for range in upload_batches(&uploads, |a, b| a.texture.same(&b.texture)) {
            barriers.clear();
            for upload in &uploads[range.clone()] {
                if let Some(barrier) = before(recording, &upload.texture, Use::CopyTarget) {
                    barriers.push(barrier);
                }
            }
            self.barriers(buffer, &barriers);
            for upload in &uploads[range] {
                // SAFETY: the buffer is recording; the texture is in the layout
                // copies write to, the staging buffer holds every region.
                unsafe {
                    self.device.device.cmd_copy_buffer_to_image(
                        buffer,
                        upload.staging.buffer,
                        upload.texture.image(),
                        vk::ImageLayout::TRANSFER_DST_OPTIMAL,
                        &upload.regions,
                    );
                }
            }
        }
        if !uploads.is_empty() {
            self.mark_pass(
                recording,
                Pass {
                    size: (0, 0),
                    what: UPLOADS,
                },
            );
            recording.keep(uploads);
        }
    }

    pub(crate) fn barriers(
        &self,
        buffer: vk::CommandBuffer,
        barriers: &[vk::ImageMemoryBarrier2<'_>],
    ) {
        if barriers.is_empty() {
            return;
        }
        let dependency = vk::DependencyInfo::default().image_memory_barriers(barriers);
        // SAFETY: the buffer is recording.
        unsafe {
            self.device
                .device
                .cmd_pipeline_barrier2(buffer, &dependency);
        }
    }

    pub(crate) fn arena(
        &mut self,
        recording: &mut Recording,
        data: &[u8],
    ) -> Result<(vk::Buffer, usize), VulkanError> {
        let run = &mut self.runs[recording.run];
        let mut offset = recording
            .arena_used
            .next_multiple_of(self.uniform_align.max(16));
        if run
            .arena
            .as_ref()
            .is_none_or(|arena| arena.size < offset + data.len())
        {
            let larger = Mapped::new(
                &self.device,
                (offset + data.len()).next_power_of_two().max(4096),
                vk::BufferUsageFlags::VERTEX_BUFFER | vk::BufferUsageFlags::UNIFORM_BUFFER,
                Host::Writes,
            )?;
            if let Some(old) = run.arena.replace(larger)
                && offset > 0
            {
                recording.kept.push(Box::new(old));
            }
            offset = 0;
        }
        let arena = run.arena.as_mut().expect("made above");
        // SAFETY: `run.commands` was waited on in `begin()` before reusing
        // this run's arena, so no GPU command reads `[offset..offset + data.len()]`.
        let arena_bytes = unsafe { arena.bytes_mut() };
        arena_bytes[offset..offset + data.len()].copy_from_slice(data);
        arena.flush(offset..offset + data.len());
        recording.arena_used = offset + data.len();
        Ok((arena.buffer, offset))
    }

    /// Ends a frame recorded into `recording`: submitted now when
    /// `submit_shared` is set and it touches a dmabuf or requests an explicit
    /// completion sync file, kept open for the next frames otherwise.
    pub(crate) fn end_frame(
        &mut self,
        recording: Recording,
        submit_shared: bool,
    ) -> Result<Ended, VulkanError> {
        if submit_shared && (!recording.shared.is_empty() || recording.export_sync) {
            let export = recording.export_sync;
            return self.submit(recording, export);
        }
        self.open = Some(recording);
        Ok(Ended {
            timeline: Arc::clone(&self.timeline),
            value: self.timeline.upcoming(),
            sync_file: None,
        })
    }

    /// Attaches `sync_file` to `texture`'s dmabuf for write access when
    /// falling back from explicit synchronization to implicit dmabuf fences.
    pub fn import_dmabuf_sync_file(&self, texture: &Texture, sync_file: BorrowedFd<'_>) {
        if !self.implicit_sync || !texture.is_shared() {
            return;
        }
        for file in texture.files() {
            if let Err(error) = import_sync_file(file.as_fd(), sync_file, Access::Write) {
                tracing::warn!("a dmabuf was not handed the GPU's fence: {error}");
            }
        }
    }

    /// Hands the GPU a run with what is recorded and not yet submitted, if
    /// anything: a GPU that powers down as it rests stays up for a while.
    ///
    /// # Errors
    /// When the GPU fails to run it.
    pub fn keep_awake(&mut self) -> Result<(), VulkanError> {
        let recording = self.begin()?;
        self.submit(recording, false).map(drop)
    }

    /// Submits the frames recorded and not yet submitted, then frees the
    /// dmabufs let go of, in time for the next frame.
    ///
    /// # Errors
    /// When the GPU fails to run them.
    pub fn flush(&mut self) -> Result<(), VulkanError> {
        if self.device.is_lost() {
            if let Some(recording) = self.open.take() {
                self.abandon(recording);
            }
            self.released.free_all();
            self.heap.drain_pending();
            self.staging.drain_pending();
            return Err(VulkanError::Call(
                "running commands",
                vk::Result::ERROR_DEVICE_LOST,
            ));
        }
        let submitted = match self.open.take() {
            Some(recording) => self.submit(recording, false).map(drop),
            None => Ok(()),
        };
        let freed_dmabuf = self.released.free(&self.timeline);
        self.free_spares_after_submit(Instant::now(), freed_dmabuf);
        submitted
    }

    fn free_spares_after_submit(&self, now: Instant, freed_dmabuf: bool) {
        if freed_dmabuf {
            self.heap.drain_excess_pending();
            self.staging.drain_excess_pending();
            return;
        }
        if self.heap.free_one(now) {
            self.staging.drain_excess_pending();
        } else {
            self.staging.free_one(now);
        }
    }

    fn wait_on_shared(&mut self, recording: &mut Recording) -> Result<(), VulkanError> {
        if !self.implicit_sync {
            return Ok(());
        }
        for (texture, access) in &recording.shared {
            for file in texture.files() {
                let fence = match export_sync_file(file.as_fd(), *access) {
                    Ok(fence) => fence,
                    Err(error) if is_implicit_sync_unsupported(&error) => {
                        tracing::warn!(
                            "dmabufs are drawn without waiting for their fences: {error}"
                        );
                        self.implicit_sync = false;
                        return Ok(());
                    }
                    Err(error) => {
                        tracing::warn!(
                            "a dmabuf fence could not be exported; drawing without it: {error}"
                        );
                        continue;
                    }
                };
                recording
                    .waits
                    .push(Semaphore::from_sync_file(&self.device, fence)?);
            }
        }
        Ok(())
    }

    fn prepare_signal(
        &mut self,
        run: usize,
        export: bool,
    ) -> Result<Option<vk::SemaphoreSubmitInfo<'static>>, VulkanError> {
        if !export {
            return Ok(None);
        }
        let done = self.runs[run].ensure_done(&self.device)?;
        Ok(Some(done.wait_info(vk::PipelineStageFlags2::ALL_COMMANDS)))
    }

    fn import_shared_fences(&self, shared: &[(Texture, Access)], sync_file: BorrowedFd<'_>) {
        if !self.implicit_sync {
            return;
        }
        for (texture, access) in shared {
            for file in texture.files() {
                if let Err(error) = import_sync_file(file.as_fd(), sync_file, *access) {
                    tracing::warn!("a dmabuf was not handed the GPU's fence: {error}");
                }
            }
        }
    }

    pub(crate) fn submit(
        &mut self,
        mut recording: Recording,
        export: bool,
    ) -> Result<Ended, VulkanError> {
        if let Err(error) = self.wait_on_shared(&mut recording) {
            self.restore_open(recording);
            return Err(error);
        }
        let export = export
            || recording.export_sync
            || !recording.shared.is_empty()
            || !recording.fenced.is_empty();
        let signal = match self.prepare_signal(recording.run, export) {
            Ok(signal) => signal,
            Err(error) => {
                self.restore_open(recording);
                return Err(error);
            }
        };
        let waits: Vec<_> = recording
            .waits
            .iter()
            .map(|wait| wait.wait_info(vk::PipelineStageFlags2::ALL_COMMANDS))
            .collect();
        // Taking a sync file out costs a call to the kernel, and closing it
        // another: a run only the GPU waits for, on this queue, needs none.
        let submitted = self.runs[recording.run]
            .commands
            .submit(&waits, signal.as_slice());
        if let Err(error) = submitted {
            self.abandon(recording);
            return Err(error);
        }
        recording.saved_layouts.clear();
        let run = &mut self.runs[recording.run];
        run.commands.keep(std::mem::take(&mut recording.waits));
        run.commands.keep(std::mem::take(&mut recording.textures));
        run.commands.keep(std::mem::take(&mut recording.kept));
        let shared = std::mem::take(&mut recording.shared);
        let fenced = std::mem::take(&mut recording.fenced);
        let sync_file = if export {
            match run.export_done(&self.device) {
                Ok(sync_file) => sync_file,
                Err(error) => {
                    run.commands.keep(shared);
                    run.commands.keep(fenced);
                    return Err(error);
                }
            }
        } else {
            None
        };
        let ticket = run.commands.ticket().expect("submitted above");
        if let Some(sync_file) = &sync_file {
            self.import_shared_fences(&shared, sync_file.as_fd());
        }
        let commands = &self.runs[recording.run].commands;
        commands.keep(shared);
        // Fenced only where the dmabufs were handed the sync file too, for
        // waiters using implicit buffer fences instead of the sync file.
        let unfenced: Vec<Box<dyn Fenced>> = match &sync_file {
            Some(sync_file) if self.implicit_sync => fenced
                .into_iter()
                .filter(|value| !value.fenced(sync_file.as_fd()))
                .collect(),
            _ => fenced,
        };
        commands.keep(unfenced);
        Ok(Ended {
            timeline: Arc::clone(&self.timeline),
            value: ticket,
            sync_file,
        })
    }
}
