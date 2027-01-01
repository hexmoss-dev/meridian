//! Bounded background segment prefetcher for VOD HLS streams.

use std::{
    collections::VecDeque,
    sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError},
    thread,
    time::Duration,
};

use ureq::Agent;

use super::{HlsError, HlsSegment, InitSection, MAX_INIT_BYTES, MAX_SEGMENT_BYTES, Segment};
use crate::stream::http::{CancelFlag, HttpError, StreamSource};

/// Segments prefetched ahead of the playback cursor: covers several typical
/// 2-6 s HLS segments so segment boundaries stay buffered without over-fetching
/// on seek or variant switch.
pub(super) const PREFETCH_SEGMENTS: usize = 3;
/// Cap on prefetched segment bytes kept in memory: holds several 1080p segments
/// while bounding RSS; the immediate next segment still loads when empty.
pub(super) const MAX_PREFETCH_BYTES: usize = 32 << 20;

pub(super) struct PrefetchState {
    segments: Arc<[Segment]>,
    playlist_gen: u64,
    generation: u64,
    wanted: usize,
    active: bool,
    closed: bool,
    cancel: CancelFlag,
    ready: VecDeque<(usize, HlsSegment)>,
    failure: Option<(usize, HlsError)>,
}

impl PrefetchState {
    pub(super) fn invalidate(
        &mut self,
        wanted: usize,
        new_segments: Option<Arc<[Segment]>>,
    ) -> CancelFlag {
        if let Some(segments) = new_segments {
            self.segments = segments;
            self.playlist_gen = self.playlist_gen.wrapping_add(1);
        }
        self.generation = self.generation.wrapping_add(1);
        self.wanted = wanted;
        self.ready.clear();
        self.failure = None;
        std::mem::replace(&mut self.cancel, CancelFlag::new())
    }

    pub(super) fn next_job(&self) -> Option<PrefetchJob> {
        if !self.active || self.closed || self.failure.is_some() {
            return None;
        }
        let index = self.ready.back().map_or(self.wanted, |(last, _)| last + 1);
        let segment = self.segments.get(index)?.clone();
        let queued_bytes = self.ready.iter().fold(0usize, |total, (_, seg)| {
            total.saturating_add(seg.bytes.len())
        });
        if self.ready.len() >= PREFETCH_SEGMENTS
            || (!self.ready.is_empty() && queued_bytes >= MAX_PREFETCH_BYTES)
        {
            return None;
        }
        Some(PrefetchJob {
            generation: self.generation,
            playlist_gen: self.playlist_gen,
            index,
            segment,
            cancel: self.cancel.clone(),
        })
    }

    fn pop_target(&mut self, target: usize) -> Option<Result<HlsSegment, HlsError>> {
        while self.ready.front().is_some_and(|(index, _)| *index < target) {
            self.ready.pop_front();
        }
        if self
            .ready
            .front()
            .is_some_and(|(index, _)| *index == target)
        {
            return self.ready.pop_front().map(|(_, segment)| Ok(segment));
        }
        if self
            .failure
            .as_ref()
            .is_some_and(|(index, _)| *index == target)
        {
            self.active = false;
            return self.failure.take().map(|(_, error)| Err(error));
        }
        None
    }

    #[cfg(test)]
    pub(super) fn new_for_test(segments: Arc<[Segment]>, active: bool) -> Self {
        Self {
            segments,
            playlist_gen: 0,
            generation: 0,
            wanted: 0,
            active,
            closed: false,
            cancel: CancelFlag::new(),
            ready: VecDeque::new(),
            failure: None,
        }
    }

    #[cfg(test)]
    pub(super) fn push_ready_for_test(&mut self, index: usize, segment: HlsSegment) {
        self.ready.push_back((index, segment));
    }
}

pub(super) struct PrefetchShared {
    state: Mutex<PrefetchState>,
    changed: Condvar,
}

impl PrefetchShared {
    pub(super) fn new(segments: Arc<[Segment]>) -> Self {
        Self {
            state: Mutex::new(PrefetchState {
                segments,
                playlist_gen: 0,
                generation: 0,
                wanted: 0,
                active: false,
                closed: false,
                cancel: CancelFlag::new(),
                ready: VecDeque::new(),
                failure: None,
            }),
            changed: Condvar::new(),
        }
    }

    fn lock(&self) -> MutexGuard<'_, PrefetchState> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn wait<'a>(&self, state: MutexGuard<'a, PrefetchState>) -> MutexGuard<'a, PrefetchState> {
        self.changed
            .wait(state)
            .unwrap_or_else(PoisonError::into_inner)
    }

    pub(super) fn is_ready(&self, index: usize) -> bool {
        let state = self.lock();
        state
            .ready
            .front()
            .is_some_and(|(queued, _)| *queued == index)
            || state
                .failure
                .as_ref()
                .is_some_and(|(failed, _)| *failed == index)
    }

    pub(super) fn buffered_until(&self) -> Option<Duration> {
        let state = self.lock();
        let (_, last) = state.ready.back()?;
        Some(last.start + last.duration)
    }

    pub(super) fn invalidate(&self, wanted: usize, new_segments: Option<Arc<[Segment]>>) {
        let old_cancel = self.lock().invalidate(wanted, new_segments);
        old_cancel.cancel();
        self.changed.notify_all();
    }

    pub(super) fn cancel(&self, wanted: usize) {
        let old_cancel = {
            let mut state = self.lock();
            state.active = false;
            state.invalidate(wanted, None)
        };
        old_cancel.cancel();
        self.changed.notify_all();
    }

    pub(super) fn close(&self) {
        let cancel = {
            let mut state = self.lock();
            state.closed = true;
            state.ready.clear();
            state.cancel.clone()
        };
        cancel.cancel();
        self.changed.notify_all();
    }

    pub(super) fn take_next(&self, target: usize) -> Result<HlsSegment, HlsError> {
        let mut state = self.lock();
        state.active = true;
        state.wanted = target;
        self.changed.notify_all();
        loop {
            if let Some(outcome) = state.pop_target(target) {
                if outcome.is_ok() {
                    state.wanted = target + 1;
                }
                drop(state);
                self.changed.notify_all();
                return outcome;
            }
            if state.closed {
                return Err(HlsError::Http(HttpError::Canceled));
            }
            state = self.wait(state);
        }
    }
}

pub(super) struct PrefetchJob {
    generation: u64,
    playlist_gen: u64,
    pub(super) index: usize,
    segment: Segment,
    cancel: CancelFlag,
}

pub(super) struct Prefetcher {
    shared: Arc<PrefetchShared>,
    source: StreamSource,
    agent: Agent,
    init: Option<(u64, InitSection, Arc<[u8]>)>,
}

impl Prefetcher {
    pub(super) fn spawn(shared: Arc<PrefetchShared>, source: StreamSource) -> Result<(), HlsError> {
        let agent = source.agent();
        let prefetcher = Self {
            shared,
            source,
            agent,
            init: None,
        };
        thread::Builder::new()
            .name("hls-prefetch".to_owned())
            .spawn(move || prefetcher.run())
            .map_err(|error| HlsError::Http(HttpError::Thread(Arc::new(error))))?;
        Ok(())
    }

    fn run(mut self) {
        while let Some(job) = self.take_job() {
            let fetched = self.fetch_job(&job);
            let mut state = self.shared.lock();
            if state.closed || state.generation != job.generation || !state.active {
                continue;
            }
            match fetched {
                Ok(segment) => state.ready.push_back((job.index, segment)),
                Err(error) => state.failure = Some((job.index, error)),
            }
            drop(state);
            self.shared.changed.notify_all();
        }
    }

    fn take_job(&self) -> Option<PrefetchJob> {
        let mut state = self.shared.lock();
        loop {
            if state.closed {
                return None;
            }
            if let Some(job) = state.next_job() {
                return Some(job);
            }
            state = self.shared.wait(state);
        }
    }

    fn fetch_job(&mut self, job: &PrefetchJob) -> Result<HlsSegment, HlsError> {
        let init = match &job.segment.init {
            Some(section) => Some(self.init_bytes(job.playlist_gen, section, &job.cancel)?),
            None => None,
        };
        let range = job.segment.range.map(|range| (range.offset, range.length));
        let (bytes, _) = self.source.fetch_with_cancel(
            &self.agent,
            &job.segment.uri,
            range,
            MAX_SEGMENT_BYTES,
            Some(&job.cancel),
        )?;
        Ok(HlsSegment {
            sequence: job.segment.sequence,
            start: job.segment.start,
            duration: job.segment.duration,
            discontinuity: job.segment.discontinuity,
            bytes,
            init,
        })
    }

    fn init_bytes(
        &mut self,
        playlist_gen: u64,
        section: &InitSection,
        cancel: &CancelFlag,
    ) -> Result<Arc<[u8]>, HlsError> {
        if let Some((cached_gen, cached, bytes)) = &self.init
            && *cached_gen == playlist_gen
            && cached == section
        {
            return Ok(Arc::clone(bytes));
        }
        let range = section.range.map(|range| (range.offset, range.length));
        let (bytes, _) = self.source.fetch_with_cancel(
            &self.agent,
            &section.uri,
            range,
            MAX_INIT_BYTES,
            Some(cancel),
        )?;
        let bytes: Arc<[u8]> = bytes.into();
        self.init = Some((playlist_gen, section.clone(), Arc::clone(&bytes)));
        Ok(bytes)
    }
}
