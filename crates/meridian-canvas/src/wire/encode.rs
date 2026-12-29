use crate::{
    Animation, Cap, Color, Contrast, Curve, Edit, FillRule, Join, NodeData, NodeId, Paint,
    PathElement, Point, Radii, Rect, Stroke, limits,
};

use super::{
    ANIMATE, CHILDREN, DESTROY, GLASS, GLASS_AT_EDGE_BITS, GLASS_BEHIND_WINDOW_BIT, GLASS_PANE,
    GROUP, ICON, IMAGE, PATH, RECTANGLE, RIM, ROOT, SHADOW, SIZE, SPINNER, SYNTHESIZED_TEXT, TEXT,
    TINTED_IMAGE, bounds, byte_of,
};

impl Edit {
    /// Appends the edit's bytes to `out`, its values as they are.
    pub fn write(&self, out: &mut Vec<u8>) {
        Writer { out, fit: false }.edit(self);
    }

    /// Appends the edit's bytes to `out` as reading takes them: every value
    /// kept within its bounds, one not a number at the bound nearest 0, and
    /// every list cut to its limit, so that what a client draws is never
    /// refused for a value its arithmetic took a little past an end.
    pub fn write_within_limits(&self, out: &mut Vec<u8>) {
        Writer { out, fit: true }.edit(self);
    }
}

struct Writer<'a> {
    out: &'a mut Vec<u8>,
    fit: bool,
}

fn kept(value: f32, low: f32, high: f32) -> f32 {
    if value.is_nan() {
        0.0_f32.clamp(low, high)
    } else {
        value.clamp(low, high)
    }
}

fn room(target: f32, times: f32, (low, high, _): (f32, f32, &str)) -> f32 {
    if times == 0.0 {
        return f32::MAX;
    }
    let within = |most: f32| {
        (low..=high).contains(&(target - most * times))
            && (low..=high).contains(&(target + most * times))
    };
    // Divided back, the most can be an ulp or two past what multiplies
    // back within.
    let mut most = ((target - low).min(high - target) / times).clamp(0.0, f32::MAX);
    for _ in 0..4 {
        if within(most) {
            return most;
        }
        most = most.next_down();
    }
    0.0
}

fn reach(target: f32, (low, high, _): (f32, f32, &str)) -> (f32, f32) {
    let (mut least, mut most) = ((low - target).min(0.0), (high - target).max(0.0));
    for _ in 0..4 {
        if target + least < low {
            least = least.next_up();
        }
        if target + most > high {
            most = most.next_down();
        }
    }
    if target + least < low {
        least = 0.0;
    }
    if target + most > high {
        most = 0.0;
    }
    (least, most)
}

impl Writer<'_> {
    fn u8(&mut self, value: u8) {
        self.out.push(value);
    }

    fn u32(&mut self, value: u32) {
        self.out.extend_from_slice(&value.to_le_bytes());
    }

    fn f32(&mut self, value: f32) {
        self.out.extend_from_slice(&value.to_le_bytes());
    }

    fn within(&mut self, value: f32, low: f32, high: f32) {
        self.f32(if self.fit {
            kept(value, low, high)
        } else {
            value
        });
    }

    fn positive(&mut self, value: f32, most: f32) {
        self.f32(if !self.fit {
            value
        } else if value > 0.0 {
            value.min(most)
        } else {
            f32::MIN_POSITIVE
        });
    }

    fn coordinate(&mut self, value: f32) {
        self.within(value, -limits::COORDINATE, limits::COORDINATE);
    }

    fn length(&mut self, value: f32) {
        self.within(value, 0.0, limits::COORDINATE);
    }

    fn unit(&mut self, value: f32) {
        self.within(value, 0.0, 1.0);
    }

    fn blur(&mut self, value: f32) {
        self.within(value, 0.0, limits::BLUR);
    }

    fn pixels(&mut self, value: u32) {
        self.u32(if self.fit {
            value.min(limits::SIZE)
        } else {
            value
        });
    }

    fn bool(&mut self, value: bool) {
        self.u8(u8::from(value));
    }

    fn id(&mut self, id: NodeId) {
        self.u32(id.0.get());
    }

    fn count(&mut self, count: usize, most: usize) -> usize {
        let count = if self.fit { count.min(most) } else { count };
        self.u32(u32::try_from(count).unwrap_or(u32::MAX));
        count
    }

    fn point(&mut self, point: Point) {
        self.coordinate(point.x);
        self.coordinate(point.y);
    }

    fn rect(&mut self, rect: Rect) {
        self.coordinate(rect.x);
        self.coordinate(rect.y);
        self.length(rect.width);
        self.length(rect.height);
    }

    fn radii(&mut self, radii: Radii) {
        for radius in radii {
            self.length(radius);
        }
    }

    fn color(&mut self, color: Color) {
        for value in color {
            self.unit(value);
        }
    }

    fn edit(&mut self, edit: &Edit) {
        match edit {
            Edit::Size { width, height } => {
                self.u8(SIZE);
                self.pixels(*width);
                self.pixels(*height);
            }
            Edit::Root(root) => {
                self.u8(ROOT);
                self.u32(root.map_or(0, |id| id.0.get()));
            }
            Edit::Destroy(id) => {
                self.u8(DESTROY);
                self.id(*id);
            }
            Edit::Children { group, children } => {
                self.u8(CHILDREN);
                self.id(*group);
                let count = self.count(children.len(), limits::CHILDREN);
                for child in &children[..count] {
                    self.id(*child);
                }
            }
            Edit::Animate(animation) => self.animation(animation),
            Edit::Node { id, node } => self.node(*id, node),
        }
    }

    fn animation(&mut self, animation: &Animation) {
        self.u8(ANIMATE);
        self.id(animation.node);
        let channel = animation.channel;
        self.u8(byte_of(channel));
        let len = channel.count();
        let mut target = animation.target;
        for (index, value) in target[..len].iter_mut().enumerate() {
            let (low, high, _) = bounds(channel, index);
            if self.fit {
                *value = kept(*value, low, high);
            }
            self.f32(*value);
        }
        self.bool(animation.velocity.is_some());
        if let Some(velocity) = &animation.velocity {
            for value in &velocity[..len] {
                self.within(*value, -limits::VELOCITY, limits::VELOCITY);
            }
        }
        // What swings about the target, at most as far as it may go from
        // it either way.
        let swing = |writer: &mut Self, values: &[f32; 4], times: f32| {
            for (index, value) in values[..len].iter().enumerate() {
                if writer.fit {
                    let most = room(target[index], times, bounds(channel, index));
                    writer.within(*value, -most, most);
                } else {
                    writer.f32(*value);
                }
            }
        };
        // What goes out from the target one way, as far as its bounds.
        let out = |writer: &mut Self, values: &[f32; 4]| {
            for (index, value) in values[..len].iter().enumerate() {
                if writer.fit {
                    let (least, most) = reach(target[index], bounds(channel, index));
                    writer.within(*value, least, most);
                } else {
                    writer.f32(*value);
                }
            }
        };
        match &animation.curve {
            Curve::Spring { response } => {
                self.u8(0);
                self.positive(*response, limits::SPRING_RESPONSE);
            }
            Curve::Decay { rate } => {
                self.u8(1);
                self.within(*rate, limits::MIN_DECAY_RATE, limits::DECAY_RATE);
            }
            Curve::Shake { swing: shake } => {
                self.u8(2);
                swing(self, shake, 1.0);
            }
            Curve::Leap {
                height,
                period,
                leaps,
            } => {
                self.u8(3);
                out(self, height);
                self.positive(*period, limits::LEAP_PERIOD);
                self.u32(*leaps);
            }
            Curve::Sweep { span, travel, wait } => {
                self.u8(4);
                out(self, span);
                self.positive(*travel, limits::SWEEP_TIME);
                self.within(*wait, 0.0, limits::SWEEP_TIME);
            }
            Curve::Wave {
                swing: waving,
                sines,
            } => {
                self.u8(5);
                let amplitudes = sines.map(|sine| {
                    if self.fit {
                        kept(sine.amplitude, -1.0, 1.0)
                    } else {
                        sine.amplitude
                    }
                });
                let most: f32 = amplitudes.iter().map(|amplitude| amplitude.abs()).sum();
                swing(self, waving, most);
                for (sine, amplitude) in sines.iter().zip(amplitudes) {
                    self.within(sine.frequency, 0.0, limits::WAVE_FREQUENCY);
                    self.f32(amplitude);
                    self.within(sine.phase, -limits::WAVE_PHASE, limits::WAVE_PHASE);
                }
            }
            Curve::Follow { ago } => {
                self.u8(7);
                self.within(*ago, 0.0, limits::FOLLOWED_AGO);
            }
        }
        self.u32(animation.cookie);
    }

    #[expect(
        clippy::too_many_lines,
        reason = "one arm a kind of node, each as plain as the next"
    )]
    fn node(&mut self, id: NodeId, node: &NodeData) {
        match node {
            NodeData::Group(group) => {
                self.u8(GROUP);
                self.id(id);
                self.point(group.translation);
                self.within(group.scale.x, 0.0, limits::SCALE);
                self.within(group.scale.y, 0.0, limits::SCALE);
                self.within(group.turn, -limits::TURN, limits::TURN);
                self.point(group.pivot);
                self.unit(group.opacity);
                self.bool(group.clip.is_some());
                if let Some(clip) = &group.clip {
                    self.rect(clip.rect);
                    self.radii(clip.radii);
                    self.length(clip.fade.x);
                    self.length(clip.fade.y);
                }
                self.bool(group.filter.is_some());
                if let Some(filter) = &group.filter {
                    self.blur(filter.blur);
                    self.within(filter.brightness, 0.0, limits::FILTER_FACTOR);
                    self.within(filter.saturation, 0.0, limits::FILTER_FACTOR);
                }
                let count = self.count(group.shadows.len(), limits::SHADOWS);
                for shadow in &group.shadows[..count] {
                    self.point(shadow.offset);
                    self.blur(shadow.blur);
                    self.color(shadow.color);
                }
                self.bool(group.sticky.is_some());
                if let Some(sticky) = group.sticky {
                    self.coordinate(sticky.top);
                    self.coordinate(sticky.until);
                }
            }
            NodeData::Rectangle(rectangle) => {
                self.u8(RECTANGLE);
                self.id(id);
                self.rect(rectangle.rect);
                self.radii(rectangle.radii);
                self.color(rectangle.color);
                self.bool(rectangle.bottom.is_some());
                if let Some(bottom) = rectangle.bottom {
                    self.color(bottom);
                }
                self.bool(rectangle.border.is_some());
                if let Some(border) = &rectangle.border {
                    self.length(border.width);
                    self.color(border.color);
                }
            }
            NodeData::Shadow(shadow) => {
                self.u8(SHADOW);
                self.id(id);
                self.rect(shadow.rect);
                self.radii(shadow.radii);
                self.point(shadow.offset);
                self.blur(shadow.blur);
                self.coordinate(shadow.spread);
                self.color(shadow.color);
                self.bool(shadow.inset);
            }
            NodeData::Glass(glass) => {
                let frost = if self.fit {
                    glass.frost.min(limits::FROST)
                } else {
                    glass.frost
                };
                let extended = frost == 0 || glass.at_edge != [false; 4] || glass.behind_window;
                self.u8(if extended { GLASS_PANE } else { GLASS });
                self.id(id);
                self.rect(glass.rect);
                for radius in glass.radii {
                    self.coordinate(radius);
                }
                self.unit(glass.opacity);
                self.u8(match glass.contrast {
                    Contrast::None => 0,
                    Contrast::Dark => 1,
                    Contrast::Light => 2,
                    Contrast::Adaptive => 3,
                    Contrast::Clear => 4,
                    Contrast::AdaptiveDark => 5,
                });
                self.u8(frost);
                self.length(glass.fade);
                if extended {
                    let mut flags = 0u8;
                    for (attached, bit) in glass.at_edge.into_iter().zip(GLASS_AT_EDGE_BITS) {
                        if attached {
                            flags |= bit;
                        }
                    }
                    if glass.behind_window {
                        flags |= GLASS_BEHIND_WINDOW_BIT;
                    }
                    self.u8(flags);
                }
            }
            NodeData::Text(text) => {
                let skew = if self.fit {
                    kept(text.skew, -limits::SKEW, limits::SKEW)
                } else {
                    text.skew
                };
                let synthesized = skew != 0.0 || text.embolden;
                self.u8(if synthesized { SYNTHESIZED_TEXT } else { TEXT });
                self.id(id);
                self.point(text.origin);
                self.u32(text.font.0);
                self.positive(text.size, limits::FONT_SIZE);
                self.color(text.color);
                if synthesized {
                    self.f32(skew);
                    self.bool(text.embolden);
                }
                let count = self.count(text.glyphs.len(), limits::GLYPHS);
                for glyph in &text.glyphs[..count] {
                    self.u32(glyph.id);
                    self.point(glyph.offset);
                }
            }
            NodeData::Icon(icon) => {
                self.u8(ICON);
                self.id(id);
                self.rect(icon.rect);
                let fit = self.fit;
                let mut names: Vec<&str> = icon
                    .names
                    .iter()
                    .map(String::as_str)
                    .filter(|name| !fit || limits::icon_name(name))
                    .collect();
                // An icon has a name: one no theme has is drawn as missing.
                if fit && names.is_empty() {
                    names.push("image-missing");
                }
                let count = self.count(names.len(), limits::ICON_NAMES);
                for name in &names[..count] {
                    self.u32(u32::try_from(name.len()).unwrap_or(u32::MAX));
                    self.out.extend_from_slice(name.as_bytes());
                }
                for color in icon.palette {
                    self.color(color);
                }
            }
            NodeData::Image(image) => {
                self.u8(if image.tint.is_some() {
                    TINTED_IMAGE
                } else {
                    IMAGE
                });
                self.id(id);
                self.rect(image.rect);
                self.u32(image.image.0);
                self.bool(image.source.is_some());
                if let Some(source) = image.source {
                    self.rect(source);
                }
                self.radii(image.radii);
                self.u8(if self.fit {
                    image.blocks.min(limits::BLOCKS)
                } else {
                    image.blocks
                });
                self.u8(image.transform.wire());
                if let Some(tint) = image.tint {
                    self.color(tint);
                }
            }
            NodeData::Spinner(spinner) => {
                self.u8(SPINNER);
                self.id(id);
                self.rect(spinner.rect);
                self.color(spinner.color);
            }
            NodeData::Rim(rim) => {
                self.u8(RIM);
                self.id(id);
                self.rect(rim.rect);
                self.radii(rim.radii);
                self.color(rim.color);
                self.bool(rim.bottom.is_some());
                if let Some(bottom) = rim.bottom {
                    self.color(bottom);
                }
                self.bool(rim.outer);
            }
            NodeData::Path(path) => {
                self.u8(PATH);
                self.id(id);
                let count = self.count(path.elements.len(), limits::PATH_ELEMENTS);
                for element in &path.elements[..count] {
                    match *element {
                        PathElement::Move(to) => {
                            self.u8(0);
                            self.point(to);
                        }
                        PathElement::Line(to) => {
                            self.u8(1);
                            self.point(to);
                        }
                        PathElement::Quadratic(control, to) => {
                            self.u8(2);
                            self.point(control);
                            self.point(to);
                        }
                        PathElement::Cubic(first, second, to) => {
                            self.u8(3);
                            self.point(first);
                            self.point(second);
                            self.point(to);
                        }
                        PathElement::Close => self.u8(4),
                    }
                }
                match &path.paint {
                    Paint::Fill { rule, color } => {
                        self.u8(0);
                        self.u8(match rule {
                            FillRule::NonZero => 0,
                            FillRule::EvenOdd => 1,
                        });
                        self.color(*color);
                    }
                    Paint::Stroke(stroke) => self.stroke(stroke),
                }
            }
        }
    }

    fn stroke(&mut self, stroke: &Stroke) {
        self.u8(1);
        self.positive(stroke.width, limits::STROKE_WIDTH);
        self.u8(match stroke.cap {
            Cap::Butt => 0,
            Cap::Round => 1,
            Cap::Square => 2,
        });
        self.u8(match stroke.join {
            Join::Miter => 0,
            Join::Round => 1,
            Join::Bevel => 2,
        });
        self.within(stroke.miter_limit, 1.0, limits::MITER_LIMIT);
        let mut dashes = stroke.dashes.as_slice();
        if self.fit {
            let capped = &dashes[..dashes.len().min(limits::DASHES)];
            // Dashes that add up to nothing leave the line whole.
            if capped
                .iter()
                .map(|dash| kept(*dash, 0.0, limits::COORDINATE))
                .sum::<f32>()
                <= 0.0
            {
                dashes = &[];
            } else {
                dashes = capped;
            }
        }
        let count = self.count(dashes.len(), limits::DASHES);
        for dash in &dashes[..count] {
            self.length(*dash);
        }
        self.coordinate(stroke.dash_offset);
        self.color(stroke.color);
    }
}
