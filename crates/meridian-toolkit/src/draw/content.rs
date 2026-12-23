//! What a node shows itself, its paths, text, fields and glyphs.

mod picture;
mod spans;

#[cfg(test)]
use meridian_canvas::Transform;
use meridian_canvas::{
    Color, Glyph, Icon, NodeData, PathElement, Point, Rect, Rectangle, Spinner, Stroke, Text,
};
use meridian_style::alpha;
use meridian_text::Set;

#[cfg(test)]
use self::picture::live_placement;
pub(crate) use self::spans::{PaintedRun, PaintedUnderline, prepare_painted_spans, push_bucket};
use super::{CARET, DIMMED, Drawing, look::dims_text_only};
use crate::{
    entry::Field,
    tree::{self, Node, Place, Shown},
    view::{self, Align, Segment, Trace},
};

struct FieldBand {
    top: f32,
    height: f32,
    clip: Option<(f32, f32)>,
}

impl FieldBand {
    fn contains(&self, y0: f32, y1: f32) -> bool {
        self.clip
            .is_none_or(|(min_y, max_y)| y1 >= min_y && y0 <= max_y)
    }
}

fn field_strip(origin: Point, rect: [f32; 4], color: Color) -> NodeData {
    NodeData::Rectangle(Rectangle {
        rect: Rect {
            x: origin.x + rect[0],
            y: origin.y + rect[1],
            width: rect[2],
            height: rect[3],
        },
        radii: [2.0; 4],
        color,
        bottom: None,
        border: None,
    })
}

impl Drawing<'_> {
    pub(super) fn content<M>(&mut self, node: &mut Node<M>) -> Vec<NodeData> {
        let typing = node.touched.typing;
        let place = node.place;
        let label_dim = if dims_text_only(node) {
            node.look.opacity
        } else {
            1.0
        };
        match &mut node.shown {
            Shown::Entry(field) => self.field(field, typing, place),
            Shown::Spinner => vec![NodeData::Spinner(Spinner {
                rect: Rect {
                    x: 0.0,
                    y: 0.0,
                    width: place.width,
                    height: place.height,
                },
                color: self.foreground,
            })],
            Shown::Picture(pictured) => self.picture(pictured, &node.look, place),
            Shown::Label(text) => self.text(text, typing, place, node.layout.align[0], label_dim),
            Shown::Path(path) => vec![self.path(path, place)],
            Shown::Levels(spec) => crate::levels::levels_nodes(spec, place, self.foreground),
            Shown::RichText(rich) => {
                crate::rich_text::paint_rich_text(self, rich, typing, place, node.layout.align)
            }
            Shown::Icon(icon) if icon.names.is_empty() => Vec::new(),
            Shown::Icon(icon) => vec![NodeData::Icon(Icon {
                rect: Rect {
                    x: ((place.width - icon.size) / 2.0).floor(),
                    y: ((place.height - icon.size) / 2.0).floor(),
                    width: icon.size,
                    height: icon.size,
                },
                names: icon.names.clone(),
                palette: [
                    icon.color
                        .map_or(self.foreground, |paint| paint.over(self.foreground)),
                    self.signals[0],
                    self.signals[1],
                    self.signals[2],
                ],
            })],
            _ => Vec::new(),
        }
    }

    fn path(&self, path: &view::Path, place: Place) -> NodeData {
        let at = |x: f32, y: f32| {
            if path.pixels {
                Point { x, y }
            } else {
                Point {
                    x: x * place.width,
                    y: y * place.height,
                }
            }
        };
        let elements = path
            .segments
            .iter()
            .map(|segment| match *segment {
                Segment::Move(x, y) => PathElement::Move(at(x, y)),
                Segment::Line(x, y) => PathElement::Line(at(x, y)),
                Segment::Quad(cx, cy, x, y) => PathElement::Quadratic(at(cx, cy), at(x, y)),
                Segment::Cubic(c1x, c1y, c2x, c2y, x, y) => {
                    PathElement::Cubic(at(c1x, c1y), at(c2x, c2y), at(x, y))
                }
                Segment::Close => PathElement::Close,
            })
            .collect();
        let paint = match path.trace {
            Trace::Fill(paint) => meridian_canvas::Paint::Fill {
                rule: path.fill_rule,
                color: paint.over(self.foreground),
            },
            Trace::Line(width, paint) => meridian_canvas::Paint::Stroke(Stroke {
                width,
                cap: path.cap,
                join: path.join,
                miter_limit: path.miter_limit,
                dashes: path.dashes.clone(),
                dash_offset: path.dash_offset,
                color: paint.over(self.foreground),
            }),
        };
        NodeData::Path(meridian_canvas::Path { elements, paint })
    }

    /// A label's text nodes, its text centered down its place, and across
    /// it unless the label is `aligned` to one side, where it keeps to that
    /// side of its place too.
    fn text(
        &mut self,
        text: &tree::Text,
        typing: bool,
        place: Place,
        aligned: Align,
        dim: f32,
    ) -> Vec<NodeData> {
        let (Some(set), Some((x, y))) = (
            text.shown(),
            text.origin(place.width, place.height, aligned),
        ) else {
            return Vec::new();
        };
        let origin = Point { x, y };
        let mut nodes = Vec::new();
        if typing && text.label.selectable {
            for [x0, y0, x1, y1] in text.selection_boxes() {
                nodes.push(NodeData::Rectangle(Rectangle {
                    rect: Rect {
                        x: x + x0,
                        y: y + y0,
                        width: x1 - x0,
                        height: y1 - y0,
                    },
                    radii: [2.0; 4],
                    color: self.selection,
                    bottom: None,
                    border: None,
                }));
            }
        }
        let color = alpha(
            text.label
                .color
                .map_or(self.foreground, |paint| paint.over(self.foreground)),
            dim,
        );
        nodes.extend(self.styled_glyphs(
            set,
            origin,
            color,
            &text.label.links,
            &text.label.spans,
            dim,
        ));
        nodes
    }

    fn field(&mut self, field: &mut Field, typing: bool, place: Place) -> Vec<NodeData> {
        field.fit_scroll(place.width, place.height, typing, self.typesetter);
        let marks = field.marks(self.typesetter);
        let color = field
            .color
            .map_or(self.foreground, |paint| paint.over(self.foreground));
        let top = field.top(place.height, self.typesetter);
        let gutter = field.gutter_width(self.typesetter);
        let origin = Point {
            x: gutter - field.scroll,
            y: top,
        };
        let band = FieldBand {
            top,
            height: place.height,
            clip: (field.lines && place.height > 0.0).then_some((
                field.scroll_down - 48.0,
                field.scroll_down + place.height + 48.0,
            )),
        };
        let mut nodes = Vec::new();
        self.field_highlights(field, origin, &band, &mut nodes);
        if typing {
            for &[x0, y0, x1, y1] in &marks.selected {
                if band.contains(y0, y1) {
                    nodes.push(field_strip(
                        origin,
                        [x0, y0, x1 - x0, y1 - y0],
                        self.selection,
                    ));
                }
            }
        }
        self.field_text(field, origin, color, band.clip, &mut nodes);
        for &[x0, _, x1, y1] in &marks.composed {
            nodes.push(field_strip(origin, [x0, y1 - CARET, x1 - x0, CARET], color));
        }
        if gutter > 0.0 {
            self.field_gutter(field, gutter, &band, color, &mut nodes);
        }
        nodes
    }

    fn field_highlights(
        &mut self,
        field: &mut Field,
        origin: Point,
        band: &FieldBand,
        nodes: &mut Vec<NodeData>,
    ) {
        if field.highlights.is_empty() || field.blank() {
            return;
        }
        let highlights = field.highlights.clone();
        let active = field.active_highlight;
        let text_len = field.text.as_str().len();
        let [r, g, b, _] = self.signals[1];
        let passive_fill = [r, g, b, 0.25];
        let active_fill = [r, g, b, 0.55];
        let boxes: Vec<(Color, Vec<[f32; 4]>)> = {
            let line = field.line(self.typesetter);
            highlights
                .into_iter()
                .enumerate()
                .filter_map(|(idx, range)| {
                    let start = range.start.min(text_len);
                    let end = range.end.min(text_len);
                    if start >= end {
                        return None;
                    }
                    let fill = if active == Some(idx) {
                        active_fill
                    } else {
                        passive_fill
                    };
                    Some((fill, line.boxes(start..end)))
                })
                .collect()
        };
        for (fill, rects) in boxes {
            for [x0, y0, x1, y1] in rects {
                if band.contains(y0, y1) {
                    nodes.push(field_strip(origin, [x0, y0, x1 - x0, y1 - y0], fill));
                }
            }
        }
    }

    fn field_text(
        &mut self,
        field: &mut Field,
        origin: Point,
        color: Color,
        clip_band: Option<(f32, f32)>,
        nodes: &mut Vec<NodeData>,
    ) {
        if field.blank() && !field.placeholder.is_empty() {
            let placeholder = self.typesetter.set(&field.placeholder, &field.font, None);
            let origin = if field.centred {
                Point {
                    x: (origin.x - placeholder.width / 2.0).floor(),
                    ..origin
                }
            } else {
                origin
            };
            nodes.extend(self.glyphs(&placeholder, origin, alpha(color, DIMMED)));
            return;
        }
        let spans = field.active_spans().to_vec();
        let set = field.line(self.typesetter).runs_in_band(clip_band);
        if spans.is_empty() {
            nodes.extend(self.glyphs(&set, origin, color));
        } else {
            nodes.extend(self.styled_glyphs(&set, origin, color, &[], &spans, 1.0));
        }
    }

    fn field_gutter(
        &mut self,
        field: &mut Field,
        gutter: f32,
        band: &FieldBand,
        color: Color,
        nodes: &mut Vec<NodeData>,
    ) {
        let line_tops = field
            .line(self.typesetter)
            .logical_line_tops_in_band(band.clip);
        let num_font = field.font.clone().tabular();
        let num_color = alpha(color, DIMMED);
        let rule_x = (gutter - 7.0).floor();
        nodes.push(NodeData::Rectangle(Rectangle {
            rect: Rect {
                x: rule_x,
                y: 0.0,
                width: 1.0,
                height: band.height,
            },
            radii: [0.0; 4],
            color: alpha(self.foreground, 0.1),
            bottom: None,
            border: None,
        }));
        for (line_no, y0, y1) in line_tops {
            if !band.contains(y0, y1) {
                continue;
            }
            let text = line_no.to_string();
            let num_set = self.typesetter.set(&text, &num_font, None);
            let num_x = (rule_x - 6.0 - num_set.width).max(0.0).floor();
            let num_y = band.top + y0 + (((y1 - y0) - num_set.height) / 2.0).floor();
            nodes.extend(self.glyphs(&num_set, Point { x: num_x, y: num_y }, num_color));
        }
    }

    pub(super) fn caret(&mut self, field: &mut Field, place: Place) -> Option<NodeData> {
        let (x, y, height) = field.marks(self.typesetter).caret?;
        let color = field
            .color
            .map_or(self.foreground, |paint| paint.over(self.foreground));
        let top = field.top(place.height, self.typesetter);
        let gutter = field.gutter_width(self.typesetter);
        Some(NodeData::Rectangle(Rectangle {
            rect: Rect {
                x: gutter + x.round() - field.scroll,
                y: top + y,
                width: CARET,
                height,
            },
            radii: [0.0; 4],
            color,
            bottom: None,
            border: None,
        }))
    }

    pub(crate) fn glyphs(&mut self, set: &Set, origin: Point, color: Color) -> Vec<NodeData> {
        let mut nodes = Vec::new();
        for run in set.runs.iter().filter(|run| !run.glyphs.is_empty()) {
            let Some(font) = self.fonts.font(self.typesetter, &run.font, &run.coords) else {
                continue;
            };
            nodes.push(NodeData::Text(Text {
                origin,
                font,
                size: run.size,
                color,
                skew: run.skew,
                embolden: run.embolden,
                glyphs: run
                    .glyphs
                    .iter()
                    .map(|glyph| Glyph {
                        id: glyph.id,
                        offset: Point {
                            x: glyph.x,
                            y: glyph.y,
                        },
                    })
                    .collect(),
            }));
        }
        nodes
    }
}

#[cfg(test)]
mod tests;
