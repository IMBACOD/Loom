//! Lower windowless replicas to the ordinary display list. A copy is a canvas
//! placement and a per-primitive alpha, not an already-composited bitmap.
//! Keep the existing renderer and shared display format unchanged.
use super::SceneDrawing;
use crate::{
    Frame,
    geometry::Affine,
    list::{BoxShape, Command, Error, Layer, MAX_COMMANDS, PathStyle, Quad, frame_ok},
};
use loom_runtime::display::{Effect, Replicas, Step};
use std::collections::BTreeMap;

#[derive(Clone, Copy)]
enum Copy {
    One(Affine, f64),
    Many(Replicas, Frame),
}

#[derive(Default)]
pub(super) struct Copies {
    groups: BTreeMap<u32, Copy>,
    path_alpha: BTreeMap<u32, f64>,
    quad_alpha: BTreeMap<u32, [f64; 2]>,
    opacities: BTreeMap<u32, f64>,
    until: usize,
}

fn affine(t: loom_runtime::display::Affine) -> Affine {
    Affine {
        a: t.a,
        b: t.b,
        c: t.c,
        d: t.d,
        tx: t.tx,
        ty: t.ty,
    }
}

impl Copies {
    pub(super) fn record(&mut self, layer: u32, effect: Effect, at: usize, end: usize) {
        let copy = match effect {
            Effect::Replica { transform, opacity } => Copy::One(affine(transform), opacity),
            Effect::Replicate { copies, frame } => Copy::Many(copies, frame),
            Effect::Opacity(alpha) if at < self.until => {
                self.opacities.insert(layer, alpha);
                return;
            }
            _ => return,
        };
        self.until = self.until.max(end);
        self.groups.insert(layer, copy);
    }

    pub(super) fn colors(
        &mut self,
        drawing: &SceneDrawing,
        step: Step,
        at: usize,
        path_start: usize,
        quad_start: usize,
    ) {
        if at >= self.until {
            return;
        }
        // Match the source color before the display list quantizes its alpha.
        for (i, path) in drawing.paths.paths.iter().enumerate().skip(path_start) {
            let alpha = match step {
                Step::Path { fill, stroke, .. } => match path.style {
                    PathStyle::Fill { .. } => fill.map(|v| v[3]),
                    PathStyle::Stroke { .. } => stroke.map(|v| v.color[3]),
                },
                Step::Border { stroke, .. } => Some(stroke.color[3]),
                _ => None,
            };
            if let Some(alpha) = alpha {
                self.path_alpha.insert(i as u32, alpha);
            }
        }
        let alpha = match step {
            Step::Fill { color, .. } => Some([color[3], 0.]),
            // A border-only command has no independent fill color.
            Step::Border { stroke, .. } => Some([stroke.color[3]; 2]),
            _ => None,
        };
        if let Some(alpha) = alpha {
            for i in quad_start..drawing.quads.len() {
                self.quad_alpha.insert(i as u32, alpha);
            }
        }
    }

    pub(super) fn expand(self, drawing: &mut SceneDrawing) -> Result<bool, Error> {
        if self.groups.is_empty() {
            return Ok(false);
        }
        let commands = std::mem::take(&mut drawing.commands);
        let mut lower = Lower {
            drawing,
            copies: self,
            out: Vec::with_capacity(commands.len()),
            work: 0,
        };
        lower.walk(&commands, None)?;
        lower.drawing.commands = lower.out;
        Ok(true)
    }
}

#[derive(Clone, Copy)]
struct Place {
    transform: Affine,
    opacity: f64,
}

impl Place {
    const NONE: Self = Self {
        transform: Affine::IDENTITY,
        opacity: 1.,
    };
    fn then(self, transform: Affine, opacity: f64) -> Result<Self, Error> {
        if !(0. ..=1.).contains(&opacity) {
            return Err(Error::Geometry);
        }
        let transform = transform.then(self.transform);
        let opacity = opacity * self.opacity;
        if !transform.is_finite() || !(0. ..=1.).contains(&opacity) {
            return Err(Error::Geometry);
        }
        Ok(Self { transform, opacity })
    }
}

struct Lower<'a> {
    drawing: &'a mut SceneDrawing,
    copies: Copies,
    out: Vec<Command>,
    work: usize,
}

fn moved(x: f64, y: f64) -> Affine {
    Affine {
        tx: x,
        ty: y,
        ..Affine::IDENTITY
    }
}
fn scaled(s: f64) -> Affine {
    Affine {
        a: s,
        d: s,
        ..Affine::IDENTITY
    }
}

// The display list stores quantized colors. Use the original alpha where
// available to avoid rounding twice; without it only opaque/empty colors
// have an unambiguous alpha after fading.
fn faded(color: u32, opacity: f64, original: Option<f64>) -> Result<u32, Error> {
    if opacity == 1. || color & 255 == 0 {
        return Ok(color);
    }
    let source = original
        .or_else(|| (color & 255 == 255).then_some(1.))
        .ok_or(Error::Effect)?;
    if !(0. ..=1.).contains(&source) {
        return Err(Error::Geometry);
    }
    Ok(color & !255 | (source * opacity * 255.).round() as u32)
}

impl Lower<'_> {
    fn spend(&mut self) -> Result<(), Error> {
        self.work = self
            .work
            .checked_add(1)
            .filter(|n| *n <= MAX_COMMANDS)
            .ok_or(Error::Limit)?;
        Ok(())
    }
    fn push(&mut self, c: Command) -> Result<(), Error> {
        if self.out.len() >= MAX_COMMANDS {
            return Err(Error::Limit);
        }
        self.out.push(c);
        Ok(())
    }

    fn walk(&mut self, mut commands: &[Command], place: Option<Place>) -> Result<(), Error> {
        while let Some((&command, rest)) = commands.split_first() {
            self.spend()?;
            commands = rest;
            match command {
                Command::Group { layer, children } => {
                    let (body, tail) = rest
                        .split_at_checked(children as usize)
                        .ok_or(Error::Group)?;
                    commands = tail;
                    if let Some(copy) = self.copies.groups.get(&layer).copied() {
                        self.copy(copy, body, place.unwrap_or(Place::NONE))?;
                    } else {
                        self.group(layer, body, place)?;
                    }
                }
                _ if place.is_none() => self.push(command)?,
                Command::Path(index) => {
                    let p = place.unwrap_or(Place::NONE);
                    let mut path = *self
                        .drawing
                        .paths
                        .paths
                        .get(index as usize)
                        .ok_or(Error::Index)?;
                    if path.gradient.is_some() {
                        return Err(Error::Effect);
                    }
                    path.transform = path.transform.then(p.transform);
                    if !path.transform.is_finite() {
                        return Err(Error::Geometry);
                    }
                    path.color = faded(
                        path.color,
                        p.opacity,
                        self.copies.path_alpha.get(&index).copied(),
                    )?;
                    if self.drawing.paths.paths.len() >= MAX_COMMANDS {
                        return Err(Error::Limit);
                    }
                    let index = self.drawing.paths.paths.len() as u32;
                    self.drawing.paths.paths.push(path);
                    self.push(Command::Path(index))?;
                }
                Command::Quad(index) => {
                    let quad = *self.drawing.quads.get(index as usize).ok_or(Error::Index)?;
                    self.quad(
                        quad,
                        place.unwrap_or(Place::NONE),
                        self.copies.quad_alpha.get(&index).copied(),
                    )?;
                }
                // Content/resource registration is one-time in a normal list,
                // and arbitrary masks, filters and pictures require their own
                // placement rules. Refuse rather than draw a wrong copy.
                _ => return Err(Error::Effect),
            }
        }
        Ok(())
    }

    fn copy(&mut self, copy: Copy, body: &[Command], outer: Place) -> Result<(), Error> {
        match copy {
            Copy::One(t, a) => self.walk(body, Some(outer.then(t, a)?)),
            Copy::Many(c, frame) => {
                if c.count == 0
                    || !frame_ok(frame)
                    || !c.delay.is_finite()
                    || !c.scale.is_finite()
                    || !c.rotation.is_finite()
                    || !c.offset.iter().all(|v| v.is_finite())
                    || !c.opacity_step.is_finite()
                {
                    return Err(Error::Geometry);
                }
                let (x, y) = (frame.x + frame.width / 2., frame.y + frame.height / 2.);
                let (sin, cos) = c.rotation.sin_cos();
                let step = scaled(c.scale)
                    .then(Affine {
                        a: cos,
                        b: sin,
                        c: -sin,
                        d: cos,
                        ..Affine::IDENTITY
                    })
                    .then(moved(c.offset[0], c.offset[1]));
                let mut at = Affine::IDENTITY;
                for i in 0..c.count {
                    self.spend()?;
                    let opacity = c.opacity(i);
                    if opacity <= 0. {
                        break;
                    }
                    let transform = moved(-x, -y).then(at).then(moved(x, y));
                    self.walk(body, Some(outer.then(transform, opacity)?))?;
                    at = at.then(step);
                }
                Ok(())
            }
        }
    }

    fn group(&mut self, index: u32, body: &[Command], place: Option<Place>) -> Result<(), Error> {
        let mut layer = *self
            .drawing
            .layers
            .get(index as usize)
            .ok_or(Error::Index)?;
        if let Some(p) = place {
            match layer {
                Layer::Transform(t) => return self.walk(body, Some(p.then(t, 1.)?)),
                Layer::Opacity(a) => {
                    return self.walk(
                        body,
                        Some(
                            p.then(
                                Affine::IDENTITY,
                                self.copies
                                    .opacities
                                    .get(&index)
                                    .copied()
                                    .unwrap_or(a.into()),
                            )?,
                        ),
                    );
                }
                Layer::Clip(frame) if p.transform.straight() => {
                    layer = Layer::Clip(p.transform.bounds(frame))
                }
                Layer::RoundedClip(mut shape)
                    if p.transform.straight() && p.transform.a == p.transform.d =>
                {
                    shape.frame = p.transform.bounds(shape.frame);
                    shape.radii = shape.radii.map(|r| (f64::from(r) * p.transform.a) as f32);
                    layer = Layer::RoundedClip(shape);
                }
                Layer::Clip(frame) => {
                    return self.rotated_clip(
                        BoxShape {
                            frame,
                            ..Default::default()
                        },
                        body,
                        p,
                    );
                }
                Layer::RoundedClip(shape) if !shape.smooth => {
                    return self.rotated_clip(shape, body, p);
                }
                // Mask children can be placed directly too. The stencil does
                // not inherit the opacity of the copy, matching the window.
                Layer::Mask { bounds, content } => {
                    layer = Layer::Mask {
                        bounds: p.transform.bounds(bounds),
                        content,
                    }
                }
                _ => return Err(Error::Effect),
            }
        }
        let start = self.out.len();
        self.push(Command::Group {
            layer: index,
            children: 0,
        })?;
        let split = match layer {
            Layer::Mask { content, .. } => Some(content),
            Layer::CrossFade { before, .. } => Some(before),
            _ => None,
        };
        if let Some(split) = split {
            let (left, right) = body.split_at_checked(split as usize).ok_or(Error::Group)?;
            self.walk(left, place)?;
            let split = (self.out.len() - start - 1) as u32;
            let stencil_place = if matches!(layer, Layer::Mask { .. }) {
                place.map(|p| Place { opacity: 1., ..p })
            } else {
                place
            };
            self.walk(right, stencil_place)?;
            match &mut layer {
                Layer::Mask { content, .. } => *content = split,
                Layer::CrossFade { before, .. } => *before = split,
                _ => unreachable!(),
            }
        } else {
            self.walk(body, place)?;
        }
        let layer_index = if place.is_some() {
            if self.drawing.layers.len() >= MAX_COMMANDS {
                return Err(Error::Limit);
            }
            let layer_index = self.drawing.layers.len() as u32;
            self.drawing.layers.push(layer);
            layer_index
        } else {
            self.drawing.layers[index as usize] = layer;
            index
        };
        self.out[start] = Command::Group {
            layer: layer_index,
            children: (self.out.len() - start - 1) as u32,
        };
        Ok(())
    }

    fn rotated_clip(&mut self, shape: BoxShape, body: &[Command], p: Place) -> Result<(), Error> {
        let start = self.out.len();
        self.push(Command::Group {
            layer: 0,
            children: 0,
        })?;
        self.walk(body, Some(p))?;
        let content = (self.out.len() - start - 1) as u32;
        let stencil = self.contour(
            shape,
            0.,
            p.transform,
            u32::MAX,
            PathStyle::Fill { even_odd: false },
        )?;
        self.push(stencil)?;
        if self.drawing.layers.len() >= MAX_COMMANDS {
            return Err(Error::Limit);
        }
        let layer = self.drawing.layers.len() as u32;
        self.drawing.layers.push(Layer::Mask {
            bounds: p.transform.bounds(shape.frame),
            content,
        });
        self.out[start] = Command::Group {
            layer,
            children: (self.out.len() - start - 1) as u32,
        };
        Ok(())
    }

    fn contour(
        &mut self,
        shape: BoxShape,
        inset: f64,
        transform: Affine,
        color: u32,
        style: PathStyle,
    ) -> Result<Command, Error> {
        let mut verbs = Vec::new();
        let mut points = Vec::new();
        crate::glass::rounded_contour(shape, inset, |verb, coords| {
            verbs.push(verb);
            points.extend(coords.iter().map(|&v| v as f32));
        });
        if self.drawing.paths.paths.len() >= MAX_COMMANDS {
            return Err(Error::Limit);
        }
        self.drawing
            .paths
            .push_path(&verbs, &points, &[], transform, style, color)
    }

    fn quad(&mut self, mut q: Quad, p: Place, alpha: Option<[f64; 2]>) -> Result<(), Error> {
        if q.gradient.is_some() {
            return Err(Error::Effect);
        }
        q.color = faded(q.color, p.opacity, alpha.map(|a| a[0]))?;
        q.border_color = faded(q.border_color, p.opacity, alpha.map(|a| a[1]))?;
        if q.color & 255 == 0 && (q.border == 0. || q.border_color & 255 == 0) {
            return Ok(());
        }
        if p.transform.straight() && p.transform.a == p.transform.d && !q.shape.needs_contour() {
            q.shape.frame = p.transform.bounds(q.shape.frame);
            let s = p.transform.a;
            q.shape.radii = q.shape.radii.map(|r| (f64::from(r) * s) as f32);
            q.border = (f64::from(q.border) * s) as f32;
            if self.drawing.quads.len() >= MAX_COMMANDS {
                return Err(Error::Limit);
            }
            let index = self.drawing.quads.len() as u32;
            self.drawing.quads.push(q);
            return self.push(Command::Quad(index));
        }
        if q.shape.smooth {
            return Err(Error::Effect);
        }
        // Same contour used for a non-straight quad in the window renderer.
        for (inset, color, style) in [
            (0., q.color, PathStyle::Fill { even_odd: false }),
            (
                f64::from(q.border) / 2.,
                q.border_color,
                PathStyle::Stroke {
                    width: q.border,
                    miter: 10.,
                    cap: 0,
                    join: 0,
                    dash: Default::default(),
                },
            ),
        ] {
            if color & 255 == 0 || matches!(style,PathStyle::Stroke { width,.. } if width<=0.) {
                continue;
            }
            let path = self.contour(q.shape, inset, p.transform, color, style)?;
            self.push(path)?;
        }
        Ok(())
    }
}
