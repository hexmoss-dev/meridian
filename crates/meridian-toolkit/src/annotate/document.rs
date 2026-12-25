use meridian_canvas::Color;

use super::{Brush, CropRect, Mark, RasterError, Size, rasterize_marks};
use crate::image::Pixels;

#[derive(Debug, Clone, PartialEq)]
enum Action {
    AddMark(Mark),
    SetCrop {
        before: Option<CropRect>,
        after: Option<CropRect>,
    },
}

/// Stateful annotation document tracking committed marks, an optional crop
/// rectangle, live drag previews, and unified undo/redo history.
#[derive(Debug, Clone, Default)]
pub struct Document {
    marks: Vec<Mark>,
    crop: Option<CropRect>,
    active_mark: Option<Mark>,
    crop_preview: Option<CropRect>,
    undo: Vec<Action>,
    redo: Vec<Action>,
    revision: u64,
}

impl Document {
    /// Creates an empty annotation document.
    pub fn new() -> Self {
        Self::default()
    }

    /// Committed marks in paint order.
    pub fn marks(&self) -> &[Mark] {
        &self.marks
    }

    /// Mark currently being dragged, if any.
    pub fn active_mark(&self) -> Option<&Mark> {
        self.active_mark.as_ref()
    }

    /// Iterator over committed marks followed by any in-progress mark.
    pub fn visible_marks(&self) -> impl Iterator<Item = &Mark> {
        self.marks.iter().chain(self.active_mark.iter())
    }

    /// Committed crop rectangle, if any.
    pub const fn crop(&self) -> Option<CropRect> {
        self.crop
    }

    /// Active crop drag preview if present, otherwise the committed crop.
    pub const fn effective_crop(&self) -> Option<CropRect> {
        match self.crop_preview {
            Some(preview) => Some(preview),
            None => self.crop,
        }
    }

    /// Whether any committed marks exist.
    pub fn has_marks(&self) -> bool {
        !self.marks.is_empty()
    }

    /// Whether any committed marks or crop differ from the untouched image.
    pub fn is_dirty(&self) -> bool {
        !self.marks.is_empty() || self.crop.is_some()
    }

    /// Monotonic revision incremented whenever committed state changes.
    pub const fn revision(&self) -> u64 {
        self.revision
    }

    /// Whether [`Self::undo`] can revert a committed action.
    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    /// Whether [`Self::redo`] can reapply an undone action.
    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    /// Next 1-based step badge number following existing committed steps.
    pub fn next_step_number(&self) -> usize {
        self.marks.iter().filter(|mark| mark.is_step()).count() + 1
    }

    /// Begins a draggable mark at scale `1.0`, returning whether `brush`
    /// started an active drag mark.
    pub fn begin_mark(&mut self, brush: Brush, at: (f32, f32), color: Color, size: Size) -> bool {
        self.begin_mark_scaled(brush, at, color, size, 1.0)
    }

    /// Begins a draggable mark scaled by `scale`.
    pub fn begin_mark_scaled(
        &mut self,
        brush: Brush,
        at: (f32, f32),
        color: Color,
        size: Size,
        scale: f32,
    ) -> bool {
        self.active_mark = Mark::begin_scaled(brush, at, color, size, scale);
        self.active_mark.is_some()
    }

    /// Extends the active draggable mark to `to`.
    pub fn extend_mark(&mut self, to: (f32, f32)) -> bool {
        let Some(mark) = self.active_mark.as_mut() else {
            return false;
        };
        mark.extend(to);
        true
    }

    /// Commits the active draggable mark onto the undo stack.
    pub fn finish_mark(&mut self) -> bool {
        let Some(mark) = self.active_mark.take() else {
            return false;
        };
        self.push_mark(mark);
        true
    }

    /// Discards the active draggable mark without touching history.
    pub fn cancel_mark(&mut self) -> bool {
        self.active_mark.take().is_some()
    }

    /// Commits `mark` directly onto the document and undo stack.
    pub fn push_mark(&mut self, mark: Mark) {
        self.marks.push(mark.clone());
        self.undo.push(Action::AddMark(mark));
        self.redo.clear();
        self.revision = self.revision.wrapping_add(1);
    }

    /// Commits a trimmed text mark at scale `1.0`; returns `false` when empty.
    pub fn add_text(&mut self, at: (f32, f32), text: &str, color: Color, size: Size) -> bool {
        self.add_text_scaled(at, text, color, size, 1.0)
    }

    /// Commits a trimmed text mark scaled by `scale`; returns `false` when empty.
    pub fn add_text_scaled(
        &mut self,
        at: (f32, f32),
        text: &str,
        color: Color,
        size: Size,
        scale: f32,
    ) -> bool {
        let trimmed = text.trim();
        if trimmed.is_empty() {
            return false;
        }
        self.push_mark(Mark::text_scaled(at, trimmed, color, size, scale));
        true
    }

    /// Commits the next numbered step badge at `at` with scale `1.0`.
    pub fn add_step(&mut self, at: (f32, f32), color: Color, size: Size) -> usize {
        self.add_step_scaled(at, color, size, 1.0)
    }

    /// Commits the next numbered step badge at `at` scaled by `scale`.
    pub fn add_step_scaled(
        &mut self,
        at: (f32, f32),
        color: Color,
        size: Size,
        scale: f32,
    ) -> usize {
        let number = self.next_step_number();
        self.push_mark(Mark::step_scaled(at, number, color, size, scale));
        number
    }

    /// Sets the live crop drag preview without recording an undo step.
    pub fn preview_crop(&mut self, crop: Option<CropRect>) {
        self.crop_preview = crop;
    }

    /// Cancels any active crop drag preview.
    pub fn cancel_crop_preview(&mut self) -> bool {
        self.crop_preview.take().is_some()
    }

    /// Commits the live crop drag preview clamped to `bounds`, normalizing a
    /// whole-image crop to `None`.
    pub fn commit_crop(&mut self, bounds: (u32, u32)) -> bool {
        let Some(preview) = self.crop_preview.take() else {
            return false;
        };
        self.set_crop(Some(preview), bounds)
    }

    /// Sets the committed crop rectangle clamped to `bounds`, pushing one undo
    /// entry when the effective crop changes.
    pub fn set_crop(&mut self, crop: Option<CropRect>, bounds: (u32, u32)) -> bool {
        self.crop_preview = None;
        let normalized = crop
            .and_then(|rect| rect.clamped(bounds))
            .filter(|rect| !rect.covers_whole(bounds));
        if self.crop == normalized {
            return false;
        }
        let before = self.crop;
        self.crop = normalized;
        self.undo.push(Action::SetCrop {
            before,
            after: normalized,
        });
        self.redo.clear();
        self.revision = self.revision.wrapping_add(1);
        true
    }

    /// Clears any committed crop rectangle via the undo stack.
    pub fn clear_crop(&mut self) -> bool {
        self.crop_preview = None;
        let Some(before) = self.crop.take() else {
            return false;
        };
        self.undo.push(Action::SetCrop {
            before: Some(before),
            after: None,
        });
        self.redo.clear();
        self.revision = self.revision.wrapping_add(1);
        true
    }

    /// Reverts the last committed mark or crop edit.
    pub fn undo(&mut self) -> bool {
        let Some(action) = self.undo.pop() else {
            return false;
        };
        match &action {
            Action::AddMark(_) => {
                self.marks.pop();
            }
            Action::SetCrop { before, .. } => {
                self.crop = *before;
                self.crop_preview = None;
            }
        }
        self.redo.push(action);
        self.revision = self.revision.wrapping_add(1);
        true
    }

    /// Reapplies the last undone mark or crop edit.
    pub fn redo(&mut self) -> bool {
        let Some(action) = self.redo.pop() else {
            return false;
        };
        match &action {
            Action::AddMark(mark) => self.marks.push(mark.clone()),
            Action::SetCrop { after, .. } => {
                self.crop = *after;
                self.crop_preview = None;
            }
        }
        self.undo.push(action);
        self.revision = self.revision.wrapping_add(1);
        true
    }

    /// Clears all marks, crop state, live previews, and undo/redo history.
    pub fn clear(&mut self) {
        self.marks.clear();
        self.crop = None;
        self.active_mark = None;
        self.crop_preview = None;
        self.undo.clear();
        self.redo.clear();
        self.revision = self.revision.wrapping_add(1);
    }

    /// Moves all committed marks out of the document and resets its history.
    pub fn take_marks(&mut self) -> Vec<Mark> {
        let marks = std::mem::take(&mut self.marks);
        self.crop = None;
        self.active_mark = None;
        self.crop_preview = None;
        self.undo.clear();
        self.redo.clear();
        self.revision = self.revision.wrapping_add(1);
        marks
    }

    /// Rasterizes committed marks onto `source` and applies the committed crop,
    /// returning premultiplied ARGB8888 [`Pixels`].
    ///
    /// # Errors
    /// Returns [`RasterError`] when `source` or the crop rectangle is invalid.
    pub fn rasterize(&self, source: &Pixels) -> Result<Pixels, RasterError> {
        rasterize_marks(source, &self.marks, self.crop)
    }
}
