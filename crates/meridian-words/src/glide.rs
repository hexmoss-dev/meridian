//! The word a finger's glide across the keys traced: the path the keys of
//! each word likely to start and end where the glide does would make, held
//! against the glide by where it goes, by its shape, and most by where it
//! came down and lifted.

use crate::{
    Lexicon,
    keys::{Keys, Point, distance},
};

const POINTS: usize = 32;
const FOLLOWED: usize = 96;
const ENDS: f32 = 1.2;
const PASSES: f32 = 1.1;
const SHAPE: f32 = 1.5;
const ENDED: f32 = 1.0;
const RARITY: f32 = 1.2;

impl Lexicon {
    /// Up to `count` words the glide along `path` over `keys` most likely
    /// traced, the likeliest first.
    pub fn glide(&self, path: &[Point], keys: &Keys, count: usize) -> Vec<String> {
        if count == 0
            || !keys.width().is_finite()
            || keys.width() <= 0.0
            || path.iter().any(|&(x, y)| !x.is_finite() || !y.is_finite())
        {
            return Vec::new();
        }
        let (Some(&first), Some(&last)) = (path.first(), path.last()) else {
            return Vec::new();
        };
        let starts = keys.near(first, ENDS);
        let ends = keys.near(last, ENDS);
        let followed = resample(path, FOLLOWED);
        let glide = resample(path, POINTS);
        let glide_shape = shape(&glide, keys.width());
        let mut found: Vec<(f32, &str)> = self
            .words
            .iter()
            .filter(|word| {
                let mut letters = word.folded.chars().filter(|c| c.is_alphabetic());
                letters.next().is_some_and(|c| starts.contains(&c))
                    && word
                        .folded
                        .chars()
                        .rfind(|c| c.is_alphabetic())
                        .is_some_and(|c| ends.contains(&c))
            })
            .filter_map(|word| {
                let keyed = word_path(&word.folded, keys)?;
                if keyed.len() < 2 || !passes(&followed, &keyed, keys.width()) {
                    return None;
                }
                let traced = resample(&keyed, POINTS);
                let place = mean_distance(&glide, &traced) / keys.width();
                let form = mean_distance(&glide_shape, &shape(&traced, keys.width()));
                let ended = (distance(first, keyed[0]) + distance(last, keyed[keyed.len() - 1]))
                    / (2.0 * keys.width());
                Some((
                    place + SHAPE * form + ENDED * ended + RARITY * (1.0 - word.weight),
                    word.text.as_str(),
                ))
            })
            .collect();
        found.sort_by(|one, other| one.0.total_cmp(&other.0));
        let mut words: Vec<String> = Vec::new();
        for (_, word) in found {
            if !words.iter().any(|known| known == word) {
                words.push(word.to_owned());
            }
            if words.len() == count {
                break;
            }
        }
        words
    }
}

fn word_path(folded: &str, keys: &Keys) -> Option<Vec<Point>> {
    let mut points: Vec<Point> = Vec::new();
    for letter in folded.chars().filter(|c| c.is_alphabetic()) {
        let centre = keys.centre(letter)?;
        if points.last() != Some(&centre) {
            points.push(centre);
        }
    }
    Some(points)
}

fn passes(followed: &[Point], keyed: &[Point], width: f32) -> bool {
    let reach = PASSES * width;
    let mut from = 0;
    keyed.iter().all(|&key| {
        match followed[from..]
            .iter()
            .position(|&point| distance(point, key) <= reach)
        {
            Some(found) => {
                from += found;
                true
            }
            None => false,
        }
    })
}

fn resample(path: &[Point], count: usize) -> Vec<Point> {
    let lengths: Vec<f32> = path
        .windows(2)
        .map(|pair| distance(pair[0], pair[1]))
        .collect();
    let total: f32 = lengths.iter().sum();
    if !total.is_finite() || total <= f32::EPSILON {
        return vec![path[0]; count];
    }
    let mut points = Vec::with_capacity(count);
    let (mut segment, mut before) = (0, 0.0);
    for at in 0..count {
        let along = total * (at as f32 / (count - 1) as f32);
        while segment + 1 < lengths.len() && before + lengths[segment] < along {
            before += lengths[segment];
            segment += 1;
        }
        let (from, to) = (path[segment], path[segment + 1]);
        let part = ((along - before) / lengths[segment].max(f32::EPSILON)).clamp(0.0, 1.0);
        points.push((
            from.0 * (1.0 - part) + to.0 * part,
            from.1 * (1.0 - part) + to.1 * part,
        ));
    }
    points
}

fn shape(points: &[Point], width: f32) -> Vec<Point> {
    let count = points.len() as f32;
    let middle = (
        points.iter().map(|p| p.0).sum::<f32>() / count,
        points.iter().map(|p| p.1).sum::<f32>() / count,
    );
    let (mut least, mut most) = (points[0], points[0]);
    for &(x, y) in points {
        least = (least.0.min(x), least.1.min(y));
        most = (most.0.max(x), most.1.max(y));
    }
    let size = (most.0 - least.0).max(most.1 - least.1).max(width);
    points
        .iter()
        .map(|&(x, y)| ((x - middle.0) / size, (y - middle.1) / size))
        .collect()
}

fn mean_distance(one: &[Point], other: &[Point]) -> f32 {
    let count = one.len() as f32;
    one.iter()
        .zip(other)
        .map(|(&one, &other)| distance(one, other))
        .sum::<f32>()
        / count
}

#[cfg(test)]
mod tests;
