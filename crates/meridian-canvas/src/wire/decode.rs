use std::num::NonZeroU32;

use crate::{
    Animation, Border, Cap, Channel, Clip, Color, Contrast, Curve, DropShadow, Edit, FillRule,
    Filter, FontId, Glass, Glyph, Group, Icon, Image, ImageId, Join, NodeData, NodeId, Paint, Path,
    PathElement, Point, Radii, Rect, Rectangle, Rim, Shadow, Sine, Spinner, Sticky, Stroke, Text,
    Transform, limits,
};

use super::{
    ANIMATE, CHILDREN, DESTROY, GLASS, GLASS_AT_EDGE_BITS, GLASS_BEHIND_WINDOW_BIT,
    GLASS_KNOWN_FLAGS, GLASS_PANE, GROUP, ICON, IMAGE, Malformed, PATH, RECTANGLE, RIM, ROOT,
    SHADOW, SIZE, SPINNER, SYNTHESIZED_TEXT, TEXT, TINTED_IMAGE, bounds,
};

/// The edits in a commit's bytes, one at a time, ending at the first that
/// is malformed.
#[derive(Debug)]
pub struct Decoder<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl<'a> Decoder<'a> {
    pub fn new(bytes: &'a [u8]) -> Self {
        Self { bytes, at: 0 }
    }
}

impl Iterator for Decoder<'_> {
    type Item = Result<Edit, Malformed>;

    fn next(&mut self) -> Option<Self::Item> {
        if self.at >= self.bytes.len() {
            return None;
        }
        let start = self.at;
        let edit = Reader {
            bytes: self.bytes,
            at: &mut self.at,
        }
        .edit();
        if edit.is_err() {
            self.at = self.bytes.len();
        }
        Some(edit.map_err(|what| Malformed {
            offset: start,
            what,
        }))
    }
}

type Read<T> = Result<T, &'static str>;

struct Reader<'a, 'b> {
    bytes: &'a [u8],
    at: &'b mut usize,
}

impl Reader<'_, '_> {
    fn take<const N: usize>(&mut self) -> Read<[u8; N]> {
        let end = self.at.checked_add(N).ok_or("ends early")?;
        let bytes = self.bytes.get(*self.at..end).ok_or("ends early")?;
        *self.at = end;
        Ok(bytes.try_into().expect("a slice of N bytes"))
    }

    fn remaining(&self) -> usize {
        self.bytes.len().saturating_sub(*self.at)
    }

    fn u8(&mut self) -> Read<u8> {
        Ok(self.take::<1>()?[0])
    }

    fn u32(&mut self) -> Read<u32> {
        Ok(u32::from_le_bytes(self.take()?))
    }

    fn f32(&mut self) -> Read<f32> {
        let value = f32::from_le_bytes(self.take()?);
        if value.is_finite() {
            Ok(value)
        } else {
            Err("a value is not finite")
        }
    }

    fn within(&mut self, low: f32, high: f32, what: &'static str) -> Read<f32> {
        let value = self.f32()?;
        if (low..=high).contains(&value) {
            Ok(value)
        } else {
            Err(what)
        }
    }

    fn coordinate(&mut self) -> Read<f32> {
        self.within(
            -limits::COORDINATE,
            limits::COORDINATE,
            "a coordinate is out of bounds",
        )
    }

    fn length(&mut self) -> Read<f32> {
        self.within(0.0, limits::COORDINATE, "a length is out of bounds")
    }

    fn pixels(&mut self) -> Read<u32> {
        let value = self.u32()?;
        if value <= limits::SIZE {
            Ok(value)
        } else {
            Err("a size is out of bounds")
        }
    }

    fn unit(&mut self) -> Read<f32> {
        self.within(0.0, 1.0, "a share is not from 0 to 1")
    }

    fn bool(&mut self) -> Read<bool> {
        match self.u8()? {
            0 => Ok(false),
            1 => Ok(true),
            _ => Err("a flag is neither 0 nor 1"),
        }
    }

    fn id(&mut self) -> Read<NodeId> {
        NonZeroU32::new(self.u32()?)
            .map(NodeId)
            .ok_or("a node id is 0")
    }

    fn count(&mut self, most: usize, least: usize) -> Read<usize> {
        let count = usize::try_from(self.u32()?).map_err(|_| "a list is too long")?;
        if count > most {
            return Err("a list is too long");
        }
        if count.saturating_mul(least) > self.remaining() {
            return Err("ends early");
        }
        Ok(count)
    }

    fn point(&mut self) -> Read<Point> {
        Ok(Point {
            x: self.coordinate()?,
            y: self.coordinate()?,
        })
    }

    fn rect(&mut self) -> Read<Rect> {
        Ok(Rect {
            x: self.coordinate()?,
            y: self.coordinate()?,
            width: self.length()?,
            height: self.length()?,
        })
    }

    fn blocks(&mut self) -> Read<u8> {
        let blocks = self.u8()?;
        if blocks > limits::BLOCKS {
            return Err("blocks are too wide");
        }
        Ok(blocks)
    }

    fn radii(&mut self) -> Read<Radii> {
        Ok([
            self.length()?,
            self.length()?,
            self.length()?,
            self.length()?,
        ])
    }

    fn color(&mut self) -> Read<Color> {
        Ok([self.unit()?, self.unit()?, self.unit()?, self.unit()?])
    }

    fn blur(&mut self) -> Read<f32> {
        self.within(0.0, limits::BLUR, "a blur is out of bounds")
    }

    fn edit(&mut self) -> Read<Edit> {
        Ok(match self.u8()? {
            SIZE => Edit::Size {
                width: self.pixels()?,
                height: self.pixels()?,
            },
            ROOT => Edit::Root(NonZeroU32::new(self.u32()?).map(NodeId)),
            DESTROY => Edit::Destroy(self.id()?),
            CHILDREN => {
                let group = self.id()?;
                let count = self.count(limits::CHILDREN, 4)?;
                let children = (0..count).map(|_| self.id()).collect::<Read<_>>()?;
                Edit::Children { group, children }
            }
            ANIMATE => Edit::Animate(self.animation()?),
            GROUP => Edit::Node {
                id: self.id()?,
                node: NodeData::Group(self.group()?),
            },
            RECTANGLE => Edit::Node {
                id: self.id()?,
                node: NodeData::Rectangle(self.rectangle()?),
            },
            SHADOW => Edit::Node {
                id: self.id()?,
                node: NodeData::Shadow(Shadow {
                    rect: self.rect()?,
                    radii: self.radii()?,
                    offset: self.point()?,
                    blur: self.blur()?,
                    spread: self.coordinate()?,
                    color: self.color()?,
                    inset: self.bool()?,
                }),
            },
            GLASS => Edit::Node {
                id: self.id()?,
                node: NodeData::Glass(self.glass(false)?),
            },
            GLASS_PANE => Edit::Node {
                id: self.id()?,
                node: NodeData::Glass(self.glass(true)?),
            },
            TEXT => Edit::Node {
                id: self.id()?,
                node: NodeData::Text(self.text(false)?),
            },
            SYNTHESIZED_TEXT => Edit::Node {
                id: self.id()?,
                node: NodeData::Text(self.text(true)?),
            },
            ICON => Edit::Node {
                id: self.id()?,
                node: NodeData::Icon(self.icon()?),
            },
            IMAGE => Edit::Node {
                id: self.id()?,
                node: NodeData::Image(self.image(false)?),
            },
            TINTED_IMAGE => Edit::Node {
                id: self.id()?,
                node: NodeData::Image(self.image(true)?),
            },
            PATH => Edit::Node {
                id: self.id()?,
                node: NodeData::Path(self.path()?),
            },
            SPINNER => Edit::Node {
                id: self.id()?,
                node: NodeData::Spinner(Spinner {
                    rect: self.rect()?,
                    color: self.color()?,
                }),
            },
            RIM => Edit::Node {
                id: self.id()?,
                node: NodeData::Rim(Rim {
                    rect: self.rect()?,
                    radii: self.radii()?,
                    color: self.color()?,
                    bottom: if self.bool()? {
                        Some(self.color()?)
                    } else {
                        None
                    },
                    outer: self.bool()?,
                }),
            },
            _ => return Err("no edit has this byte"),
        })
    }

    fn rectangle(&mut self) -> Read<Rectangle> {
        Ok(Rectangle {
            rect: self.rect()?,
            radii: self.radii()?,
            color: self.color()?,
            bottom: if self.bool()? {
                Some(self.color()?)
            } else {
                None
            },
            border: if self.bool()? {
                Some(Border {
                    width: self.length()?,
                    color: self.color()?,
                })
            } else {
                None
            },
        })
    }

    fn image(&mut self, tinted: bool) -> Read<Image> {
        Ok(Image {
            rect: self.rect()?,
            image: ImageId(self.u32()?),
            source: if self.bool()? {
                Some(self.rect()?)
            } else {
                None
            },
            radii: self.radii()?,
            blocks: self.blocks()?,
            transform: Transform::from_wire(self.u8()?).ok_or("no transform has this byte")?,
            tint: if tinted { Some(self.color()?) } else { None },
        })
    }

    fn animation(&mut self) -> Read<Animation> {
        let node = self.id()?;
        let channel = match self.u8()? {
            0 => Channel::Translation,
            1 => Channel::Scale,
            2 => Channel::Opacity,
            3 => Channel::Bounds,
            4 => Channel::Color,
            5 => Channel::Turn,
            6 => Channel::Radii,
            7 => Channel::BorderColor,
            8 => Channel::BottomColor,
            9 => Channel::SuccessColor,
            10 => Channel::WarningColor,
            11 => Channel::ErrorColor,
            _ => return Err("no channel has this byte"),
        };
        let mut target = [0.0; 4];
        for (index, value) in target[..channel.count()].iter_mut().enumerate() {
            let (low, high, what) = bounds(channel, index);
            *value = self.within(low, high, what)?;
        }
        let velocity = if self.bool()? {
            let mut velocity = [0.0; 4];
            for value in &mut velocity[..channel.count()] {
                *value = self.within(
                    -limits::VELOCITY,
                    limits::VELOCITY,
                    "a velocity is out of bounds",
                )?;
            }
            Some(velocity)
        } else {
            None
        };
        let curve = self.curve(channel, &target)?;
        Ok(Animation {
            node,
            channel,
            target,
            velocity,
            curve,
            cookie: self.u32()?,
        })
    }

    fn curve(&mut self, channel: Channel, target: &[f32; 4]) -> Read<Curve> {
        Ok(match self.u8()? {
            0 => Curve::Spring {
                response: self.positive(limits::SPRING_RESPONSE, "a response is out of bounds")?,
            },
            1 => Curve::Decay {
                rate: self.within(
                    limits::MIN_DECAY_RATE,
                    limits::DECAY_RATE,
                    "a rate is out of bounds",
                )?,
            },
            2 => {
                let mut swing = [0.0; 4];
                for (index, value) in swing[..channel.count()].iter_mut().enumerate() {
                    *value = self.f32()?;
                    let (low, high, _) = bounds(channel, index);
                    let ends = [target[index] - *value, target[index] + *value];
                    if !ends.iter().all(|end| (low..=high).contains(end)) {
                        return Err("a shake swings out of bounds");
                    }
                }
                Curve::Shake { swing }
            }
            3 => {
                let mut height = [0.0; 4];
                for (index, value) in height[..channel.count()].iter_mut().enumerate() {
                    *value = self.f32()?;
                    let (low, high, _) = bounds(channel, index);
                    if !(low..=high).contains(&(target[index] + *value)) {
                        return Err("a leap goes out of bounds");
                    }
                }
                Curve::Leap {
                    height,
                    period: self
                        .positive(limits::LEAP_PERIOD, "a leap's period is out of bounds")?,
                    leaps: self.u32()?,
                }
            }
            4 => {
                let mut span = [0.0; 4];
                for (index, value) in span[..channel.count()].iter_mut().enumerate() {
                    *value = self.f32()?;
                    let (low, high, _) = bounds(channel, index);
                    if !(low..=high).contains(&(target[index] + *value)) {
                        return Err("a sweep goes out of bounds");
                    }
                }
                Curve::Sweep {
                    span,
                    travel: self
                        .positive(limits::SWEEP_TIME, "a sweep's crossing is out of bounds")?,
                    wait: self.within(
                        0.0,
                        limits::SWEEP_TIME,
                        "a sweep's wait is out of bounds",
                    )?,
                }
            }
            5 => {
                let mut swing = [0.0; 4];
                for value in &mut swing[..channel.count()] {
                    *value = self.f32()?;
                }
                let sines = self.sines()?;
                let most: f32 = sines.iter().map(|sine| sine.amplitude.abs()).sum();
                for (index, value) in swing[..channel.count()].iter().enumerate() {
                    let (low, high, _) = bounds(channel, index);
                    let ends = [target[index] - value * most, target[index] + value * most];
                    if !ends.iter().all(|end| (low..=high).contains(end)) {
                        return Err("a wave swings out of bounds");
                    }
                }
                Curve::Wave { swing, sines }
            }
            7 => Curve::Follow {
                ago: self.within(0.0, limits::FOLLOWED_AGO, "a followed place is too old")?,
            },
            _ => return Err("no curve has this byte"),
        })
    }

    fn sines(&mut self) -> Read<[Sine; 3]> {
        let mut sines = [Sine {
            frequency: 0.0,
            amplitude: 0.0,
            phase: 0.0,
        }; 3];
        for sine in &mut sines {
            *sine = Sine {
                frequency: self.within(
                    0.0,
                    limits::WAVE_FREQUENCY,
                    "a sine's frequency is out of bounds",
                )?,
                amplitude: self.within(-1.0, 1.0, "a sine's amplitude is out of bounds")?,
                phase: self.within(
                    -limits::WAVE_PHASE,
                    limits::WAVE_PHASE,
                    "a sine's phase is out of bounds",
                )?,
            };
        }
        Ok(sines)
    }

    fn positive(&mut self, most: f32, what: &'static str) -> Read<f32> {
        let value = self.within(0.0, most, what)?;
        if value > 0.0 { Ok(value) } else { Err(what) }
    }

    fn group(&mut self) -> Read<Group> {
        let translation = self.point()?;
        let scale = Point {
            x: self.within(0.0, limits::SCALE, "a scale is out of bounds")?,
            y: self.within(0.0, limits::SCALE, "a scale is out of bounds")?,
        };
        let turn = self.within(-limits::TURN, limits::TURN, "a turn is out of bounds")?;
        let pivot = self.point()?;
        let opacity = self.unit()?;
        let clip = if self.bool()? {
            Some(Clip {
                rect: self.rect()?,
                radii: self.radii()?,
                fade: Point {
                    x: self.length()?,
                    y: self.length()?,
                },
            })
        } else {
            None
        };
        let filter = if self.bool()? {
            let factor = |reader: &mut Self| {
                reader.within(
                    0.0,
                    limits::FILTER_FACTOR,
                    "a filter's factor is out of bounds",
                )
            };
            Some(Filter {
                blur: self.blur()?,
                brightness: factor(self)?,
                saturation: factor(self)?,
            })
        } else {
            None
        };
        let count = self.count(limits::SHADOWS, 28)?;
        let shadows = (0..count)
            .map(|_| {
                Ok(DropShadow {
                    offset: self.point()?,
                    blur: self.blur()?,
                    color: self.color()?,
                })
            })
            .collect::<Read<_>>()?;
        let sticky = if self.bool()? {
            Some(Sticky {
                top: self.coordinate()?,
                until: self.coordinate()?,
            })
        } else {
            None
        };
        Ok(Group {
            translation,
            scale,
            turn,
            pivot,
            opacity,
            clip,
            filter,
            shadows,
            sticky,
        })
    }

    fn glass(&mut self, extended: bool) -> Read<Glass> {
        let rect = self.rect()?;
        let radii = [
            self.coordinate()?,
            self.coordinate()?,
            self.coordinate()?,
            self.coordinate()?,
        ];
        let opacity = self.unit()?;
        let contrast = match self.u8()? {
            0 => Contrast::None,
            1 => Contrast::Dark,
            2 => Contrast::Light,
            3 => Contrast::Adaptive,
            4 => Contrast::Clear,
            5 => Contrast::AdaptiveDark,
            _ => return Err("no contrast has this byte"),
        };
        let frost = self.u8()?;
        let valid_frost = if extended {
            frost <= limits::FROST
        } else {
            (1..=limits::FROST).contains(&frost)
        };
        if !valid_frost {
            return Err("a frost is out of bounds");
        }
        let fade = self.length()?;
        let (at_edge, behind_window) = if extended {
            let flags = self.u8()?;
            if flags & !GLASS_KNOWN_FLAGS != 0 {
                return Err("unknown glass pane flags");
            }
            (
                GLASS_AT_EDGE_BITS.map(|bit| flags & bit != 0),
                flags & GLASS_BEHIND_WINDOW_BIT != 0,
            )
        } else {
            ([false; 4], false)
        };
        Ok(Glass {
            rect,
            radii,
            opacity,
            contrast,
            frost,
            fade,
            at_edge,
            behind_window,
        })
    }

    fn text(&mut self, synthesized: bool) -> Read<Text> {
        let origin = self.point()?;
        let font = FontId(self.u32()?);
        let size = self.positive(limits::FONT_SIZE, "a font size is out of bounds")?;
        let color = self.color()?;
        let (skew, embolden) = if synthesized {
            (
                self.within(-limits::SKEW, limits::SKEW, "a skew is out of bounds")?,
                self.bool()?,
            )
        } else {
            (0.0, false)
        };
        let count = self.count(limits::GLYPHS, 12)?;
        let glyphs = (0..count)
            .map(|_| {
                Ok(Glyph {
                    id: self.u32()?,
                    offset: self.point()?,
                })
            })
            .collect::<Read<_>>()?;
        Ok(Text {
            origin,
            font,
            size,
            color,
            skew,
            embolden,
            glyphs,
        })
    }

    fn icon(&mut self) -> Read<Icon> {
        let rect = self.rect()?;
        let count = self.count(limits::ICON_NAMES, 5)?;
        if count == 0 {
            return Err("an icon has no name");
        }
        let names = (0..count)
            .map(|_| {
                let len = self.count(limits::ICON_NAME, 1)?;
                let end = *self.at + len;
                let name = std::str::from_utf8(&self.bytes[*self.at..end])
                    .map_err(|_| "an icon's name is not UTF-8")?;
                if !limits::icon_name(name) {
                    return Err("an icon's name is not one an icon theme has");
                }
                let name = name.to_owned();
                *self.at = end;
                Ok(name)
            })
            .collect::<Read<Vec<String>>>()?;
        Ok(Icon {
            rect,
            names,
            palette: [self.color()?, self.color()?, self.color()?, self.color()?],
        })
    }

    fn path(&mut self) -> Read<Path> {
        let count = self.count(limits::PATH_ELEMENTS, 1)?;
        let elements = (0..count)
            .map(|_| {
                Ok(match self.u8()? {
                    0 => PathElement::Move(self.point()?),
                    1 => PathElement::Line(self.point()?),
                    2 => PathElement::Quadratic(self.point()?, self.point()?),
                    3 => PathElement::Cubic(self.point()?, self.point()?, self.point()?),
                    4 => PathElement::Close,
                    _ => return Err("no path element has this byte"),
                })
            })
            .collect::<Read<_>>()?;
        let paint = match self.u8()? {
            0 => Paint::Fill {
                rule: match self.u8()? {
                    0 => FillRule::NonZero,
                    1 => FillRule::EvenOdd,
                    _ => return Err("no fill rule has this byte"),
                },
                color: self.color()?,
            },
            1 => Paint::Stroke(self.stroke()?),
            _ => return Err("no paint has this byte"),
        };
        Ok(Path { elements, paint })
    }

    fn stroke(&mut self) -> Read<Stroke> {
        let width = self.positive(limits::STROKE_WIDTH, "a stroke's width is out of bounds")?;
        let cap = match self.u8()? {
            0 => Cap::Butt,
            1 => Cap::Round,
            2 => Cap::Square,
            _ => return Err("no cap has this byte"),
        };
        let join = match self.u8()? {
            0 => Join::Miter,
            1 => Join::Round,
            2 => Join::Bevel,
            _ => return Err("no join has this byte"),
        };
        let miter_limit =
            self.within(1.0, limits::MITER_LIMIT, "a miter limit is out of bounds")?;
        let count = self.count(limits::DASHES, 4)?;
        let dashes: Vec<f32> = (0..count).map(|_| self.length()).collect::<Read<_>>()?;
        if !dashes.is_empty() && dashes.iter().sum::<f32>() <= 0.0 {
            return Err("dashes add up to nothing");
        }
        Ok(Stroke {
            width,
            cap,
            join,
            miter_limit,
            dashes,
            dash_offset: self.coordinate()?,
            color: self.color()?,
        })
    }
}
