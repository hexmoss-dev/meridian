//! Where the controls go on the card: four columns, each control taking one
//! to all of them and one or two rows, in the order the user keeps them,
//! each in the first room it fits in, on pages of a set number of rows.

/// Columns across the card.
pub const COLUMNS: u32 = 4;
/// Between columns, and between rows.
pub const SPACING: i32 = 12;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Size {
    /// One column: a round tile with its icon alone.
    Small,
    /// Two columns: an icon with a title and a subtitle.
    Medium,
    /// Two columns, two rows.
    Large,
    /// All the columns.
    Wide,
}

impl Size {
    /// Columns and rows taken.
    pub const fn span(self) -> (u32, u32) {
        match self {
            Self::Small => (1, 1),
            Self::Medium => (2, 1),
            Self::Large => (2, 2),
            Self::Wide => (COLUMNS, 1),
        }
    }

    /// As the layout keeps it.
    pub const fn name(self) -> &'static str {
        match self {
            Self::Small => "small",
            Self::Medium => "medium",
            Self::Large => "large",
            Self::Wide => "wide",
        }
    }

    pub fn named(name: &str) -> Option<Self> {
        [Self::Small, Self::Medium, Self::Large, Self::Wide]
            .into_iter()
            .find(|size| size.name() == name)
    }
}

fn column_width(width: f64) -> f64 {
    (width - f64::from(SPACING) * f64::from(COLUMNS - 1)) / f64::from(COLUMNS)
}

fn spanned(lines: u32, each: f64) -> f64 {
    f64::from(lines) * each + f64::from(lines.saturating_sub(1)) * f64::from(SPACING)
}

/// Where a control is put: its page, and its columns and rows on it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Cell {
    pub page: u32,
    pub column: u32,
    pub row: u32,
    pub width: u32,
    pub height: u32,
}

/// Puts controls of `sizes`, in order, each in the first room it fits on
/// pages of `rows` rows: the first page, the highest row, then the leftmost
/// column. A hole left by one too wide for it is taken by the next that fits,
/// and a control does not go across two pages.
pub fn pack(sizes: &[Size], rows: u32) -> Vec<Cell> {
    let mut taken: Vec<[bool; COLUMNS as usize]> = Vec::new();
    sizes
        .iter()
        .map(|size| {
            let (width, height) = size.span();
            let free = |taken: &[[bool; COLUMNS as usize]], column: u32, row: u32| {
                (row..row + height).all(|row| {
                    (column..column + width).all(|column| {
                        !taken
                            .get(row as usize)
                            .is_some_and(|line| line[column as usize])
                    })
                })
            };
            // Under every row taken, there is room, past the end of a page
            // at the furthest.
            let below = u32::try_from(taken.len()).unwrap_or(u32::MAX);
            let (column, row) = (0..=below + height)
                .filter(|row| row % rows + height <= rows)
                .flat_map(|row| (0..=COLUMNS - width).map(move |column| (column, row)))
                .find(|&(column, row)| free(&taken, column, row))
                .unwrap_or((0, below));
            for line in row..row + height {
                if taken.len() <= line as usize {
                    taken.resize(line as usize + 1, [false; COLUMNS as usize]);
                }
                for column in column..column + width {
                    taken[line as usize][column as usize] = true;
                }
            }
            Cell {
                page: row / rows,
                column,
                row: row % rows,
                width,
                height,
            }
        })
        .collect()
}

/// How many pages controls put in `cells` take.
pub fn page_count(cells: &[Cell]) -> u32 {
    cells.iter().map(|cell| cell.page + 1).max().unwrap_or(1)
}

/// Where a control is drawn on the grid.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Frame {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

impl Frame {
    fn middle(self) -> (f64, f64) {
        (self.x + self.width / 2.0, self.y + self.height / 2.0)
    }
}

/// Where the controls put in `cells` are drawn on a page `width` across:
/// each row, on every page alike, as tall as the tallest control of one row
/// in it would be, of `heights`, and rows under one of two rows taller if it
/// needs them to be.
pub fn frames(cells: &[Cell], heights: &[f64], width: f64) -> Vec<Frame> {
    let rows = cells
        .iter()
        .map(|cell| cell.row + cell.height)
        .max()
        .unwrap_or(0);
    let mut tall = vec![0.0_f64; rows as usize];
    for (cell, &height) in cells.iter().zip(heights) {
        if cell.height == 1 {
            tall[cell.row as usize] = tall[cell.row as usize].max(height);
        }
    }
    for (cell, &height) in cells.iter().zip(heights) {
        let lines = cell.row as usize..(cell.row + cell.height) as usize;
        let short = height
            - (tall[lines.clone()].iter().sum::<f64>()
                + f64::from(SPACING) * f64::from(cell.height - 1));
        if cell.height > 1 && short > 0.0 {
            for line in &mut tall[lines] {
                *line += short / f64::from(cell.height);
            }
        }
    }
    let top =
        |row: u32| tall[..row as usize].iter().sum::<f64>() + f64::from(SPACING) * f64::from(row);
    let column = column_width(width);
    cells
        .iter()
        .map(|cell| Frame {
            x: f64::from(cell.column) * (column + f64::from(SPACING)),
            y: top(cell.row),
            width: spanned(cell.width, column),
            height: top(cell.row + cell.height) - top(cell.row) - f64::from(SPACING),
        })
        .collect()
}

/// Pages of a grid `width` across and of `rows` rows, each `pitch` on from
/// the one before.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Paged {
    pub width: f64,
    pub rows: u32,
    pub pitch: f64,
}

/// Where among the controls of `sizes` the one at `from` goes for its
/// middle to come nearest `to` on the page `page`, where each would be as
/// tall as `heights` has it: the place it takes in their order. Each place is
/// tried with the others packed around it, so that one it cannot take, as
/// beside a control across the card, is never chosen, and one on another page
/// is that much further; one no nearer than where it is leaves it there.
pub fn nearest_place(
    sizes: &[Size],
    heights: &[f64],
    from: usize,
    (page, to): (u32, (f64, f64)),
    paged: Paged,
) -> usize {
    let away = |at: usize| {
        let mut order: Vec<usize> = (0..sizes.len()).filter(|&kept| kept != from).collect();
        order.insert(at, from);
        let cells = pack(
            &order.iter().map(|&kept| sizes[kept]).collect::<Vec<_>>(),
            paged.rows,
        );
        let heights: Vec<f64> = order.iter().map(|&kept| heights[kept]).collect();
        let (x, y) = frames(&cells, &heights, paged.width)[at].middle();
        let on_page = f64::from(cells[at].page) - f64::from(page);
        (x + on_page * paged.pitch - to.0).hypot(y - to.1)
    };
    let mut nearest = (from, away(from));
    for at in 0..sizes.len() {
        let distance = away(at);
        // Nearer by more than a pixel, for two places as near not to
        // take turns.
        if distance < nearest.1 - 1.0 {
            nearest = (at, distance);
        }
    }
    nearest.0
}

/// The layout as kept, each control once, with a size there is.
pub fn read(kept: Vec<(String, String)>) -> Vec<(String, Size)> {
    let mut layout: Vec<(String, Size)> = Vec::new();
    for (id, size) in kept {
        if let Some(size) = Size::named(&size)
            && !layout.iter().any(|(placed, _)| *placed == id)
        {
            layout.push((id, size));
        }
    }
    layout
}

/// The layout as it is kept.
pub fn written(layout: &[(String, Size)]) -> Vec<(String, String)> {
    layout
        .iter()
        .map(|(id, size)| (id.clone(), size.name().to_owned()))
        .collect()
}

#[cfg(test)]
mod tests;
