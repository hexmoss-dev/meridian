use parley::Layout;

use crate::{Font, Set, Typesetter, cache::MAX_CACHED_TEXT_BYTES, set::Kept};

pub(crate) const ELLIPSIS: &str = "\u{2026}";

impl Typesetter {
    /// `text` in `font`, a line for each of its lines, none wrapped: a
    /// line wider than `width` is cut at the end and ends in an ellipsis.
    pub fn set(&mut self, text: &str, font: &Font, width: Option<f32>) -> Set {
        if width.is_none()
            && let Some(cached) = self.sets.get(text, font)
        {
            return cached.clone();
        }
        let mut set = Set::default();
        let mut at = 0;
        for line in text.split('\n') {
            let (laid, kept) = match width {
                Some(width) => self.fitted(line, font, width, false),
                None => (self.lay_out(line, font, None), Kept::Whole),
            };
            set.add(&laid, kept, at);
            at += line.len() + 1;
        }
        if width.is_none() && text.len() <= MAX_CACHED_TEXT_BYTES {
            self.sets.insert(text, font, set.clone());
        }
        set
    }

    /// `text` in `font` as [`Typesetter::set`] sets it, but for a line
    /// wider than `width` cut in its middle, its start and its end kept
    /// about as long either side of an ellipsis, as a file's name keeps its
    /// extension.
    pub fn set_cut_in_middle(&mut self, text: &str, font: &Font, width: f32) -> Set {
        let mut set = Set::default();
        let mut at = 0;
        for line in text.split('\n') {
            let (laid, kept) = self.fitted_in_middle(line, font, width);
            set.add(&laid, kept, at);
            at += line.len() + 1;
        }
        set
    }

    /// How wide the ellipsis ending a line cut short is in `font`: all a
    /// line with anything in it takes when it is cut to no room.
    pub fn ellipsis(&mut self, font: &Font) -> f32 {
        self.set(ELLIPSIS, font, None).width
    }

    pub(crate) fn fitted(
        &mut self,
        line: &str,
        font: &Font,
        width: f32,
        more: bool,
    ) -> (Layout<()>, Kept) {
        let whole = self.lay_out(line, font, None);
        if !more && whole.width() <= width {
            return (whole, Kept::Whole);
        }
        let ends = cluster_ends(&whole);
        let cuts = cut_points(&ends, line.len(), more);
        let at = |fits: usize| if fits == 0 { 0 } else { cuts[fits - 1] };
        let cut = |typesetter: &mut Self, fits: usize| {
            let start = line[..at(fits)].trim_end();
            let kept = format!("{start}{ELLIPSIS}");
            (
                typesetter.lay_out(&kept, font, None),
                Kept::Start(start.len()),
            )
        };
        // The longest cut the whole line's clusters leave room for: set on
        // its own, a cut is a little narrower or wider where shaping joins
        // its last cluster to the ellipsis, so it is set and the cuts on
        // either side tried until the longest that fits is found. A longer
        // cut is never narrower.
        let ellipsis = self.ellipsis(font);
        let before = |at: usize| {
            let end = line[..at].trim_end().len();
            let clusters = ends.partition_point(|&(cluster_end, _)| cluster_end <= end);
            clusters.checked_sub(1).map_or(0.0, |last| ends[last].1)
        };
        let mut fits = (1..=cuts.len())
            .rev()
            .find(|&fits| before(at(fits)) + ellipsis <= width)
            .unwrap_or(0);
        let mut set = cut(self, fits);
        let mut shorter = false;
        while fits > 0 && set.0.width() > width {
            fits -= 1;
            set = cut(self, fits);
            shorter = true;
        }
        while !shorter && fits < cuts.len() {
            let longer = cut(self, fits + 1);
            if longer.0.width() > width {
                break;
            }
            fits += 1;
            set = longer;
        }
        set
    }

    pub(crate) fn fitted_in_middle(
        &mut self,
        line: &str,
        font: &Font,
        width: f32,
    ) -> (Layout<()>, Kept) {
        let whole = self.lay_out(line, font, None);
        if whole.width() <= width || line.is_empty() {
            return (whole, Kept::Whole);
        }
        let bounds = cluster_bounds(&whole, line.len());
        let clusters = bounds.len() - 1;
        if clusters == 0 {
            return (whole, Kept::Whole);
        }
        let cut = |typesetter: &mut Self, kept: usize| {
            let (start, end) = (bounds[kept.div_ceil(2)], bounds[clusters - kept / 2]);
            let (start, end) = (line[..start].trim_end(), line[end..].trim_start());
            let kept = format!("{start}{ELLIPSIS}{end}");
            (
                typesetter.lay_out(&kept, font, None),
                Kept::Ends(start.len(), line.len() - end.len()),
            )
        };
        // The most clusters kept that fit, found by halving: keeping more
        // is never narrower.
        let (mut fits, mut over) = (0, clusters - 1);
        while fits < over {
            let middle = (fits + over).div_ceil(2);
            if cut(self, middle).0.width() <= width {
                fits = middle;
            } else {
                over = middle - 1;
            }
        }
        cut(self, fits)
    }
}

fn cluster_ends(whole: &Layout<()>) -> Vec<(usize, f32)> {
    let mut ends: Vec<(usize, f32)> = whole
        .lines()
        .flat_map(|laid| laid.runs().collect::<Vec<_>>())
        .flat_map(|run| {
            run.clusters()
                .map(|cluster| (cluster.text_range().end, cluster.advance()))
                .collect::<Vec<_>>()
        })
        .collect();
    ends.sort_unstable_by_key(|&(end, _)| end);
    let mut wide = 0.0;
    for (_, advance) in &mut ends {
        wide += *advance;
        *advance = wide;
    }
    ends
}

fn cut_points(ends: &[(usize, f32)], len: usize, more: bool) -> Vec<usize> {
    let mut cuts: Vec<usize> = ends.iter().map(|&(end, _)| end).collect();
    cuts.retain(|&at| at > 0 && (more || at < len));
    if more {
        cuts.push(len);
    }
    cuts.dedup();
    cuts
}

fn cluster_bounds(whole: &Layout<()>, len: usize) -> Vec<usize> {
    let mut bounds: Vec<usize> = whole
        .lines()
        .flat_map(|laid| laid.runs().collect::<Vec<_>>())
        .flat_map(|run| {
            run.clusters()
                .map(|cluster| cluster.text_range().start)
                .collect::<Vec<_>>()
        })
        .chain([0, len])
        .collect();
    bounds.sort_unstable();
    bounds.dedup();
    bounds
}

#[cfg(test)]
mod tests;
