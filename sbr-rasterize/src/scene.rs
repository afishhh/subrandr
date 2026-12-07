use std::{collections::VecDeque, convert::Infallible, fmt::Debug, ops::Mul, rc::Rc};

use util::{
    math::{
        I26Dot6, Number, NumericFrom, Outline, OutlineEvent, OutlineIterExt, Point2, Point2f,
        Rect2, Rect2f, Signed, Vec2, Vec2f,
    },
    AnyError,
};

use crate::{
    color::BGRA8,
    sw::{self, Strips},
    Rasterizer, Texture,
};

const CMP_EPS: f32 = 1e-6;
pub type Point2S = Point2f;
pub type Vec2S = Vec2f;
pub type Rect2S = Rect2f;

#[derive(Clone)]
pub struct Scene(pub(crate) Rc<[SceneNode]>);

impl Debug for Scene {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Scene@{:?}", Rc::as_ptr(&self.0) as *const ())
    }
}

impl Scene {
    pub fn empty() -> Self {
        Self(Rc::default())
    }

    pub(crate) fn bounding_box(&self) -> Rect2S {
        let mut bbox = Rect2S::NOTHING;

        for node in self.0.iter() {
            node.expand_bounding_box(&mut bbox);
        }

        bbox
    }

    pub(crate) fn is_mono(&self) -> bool {
        for node in self.0.iter() {
            if !node.is_mono() {
                return false;
            }
        }

        true
    }

    pub fn memory_footprint(&self) -> usize {
        std::mem::size_of::<Self>()
            + std::mem::size_of_val::<[_]>(&*self.0)
            + self
                .0
                .iter()
                .map(|node| match node {
                    SceneNode::Bitmap(bitmap) => bitmap.texture.memory_footprint(),
                    SceneNode::FilledRect(_) => 0,
                    SceneNode::FilledOutline(FilledOutline { events, .. }) => {
                        std::mem::size_of_val::<[_]>(events)
                    }
                    SceneNode::Subscene(Subscene {
                        kind: SubsceneKind::External(external),
                        ..
                    }) => std::mem::size_of_val(&**external),
                    SceneNode::Subscene(Subscene {
                        kind: SubsceneKind::Scene(child_scene),
                        ..
                    }) => child_scene.memory_footprint(),
                })
                .sum::<usize>()
    }
}

#[derive(Clone)]
pub(crate) enum SceneNode {
    Bitmap(Bitmap),
    FilledOutline(FilledOutline),
    FilledRect(FilledRect),
    Subscene(Subscene),
}

impl SceneNode {
    pub(crate) fn expand_bounding_box(&self, bbox: &mut Rect2S) {
        match self {
            SceneNode::Bitmap(bitmap) => bbox.expand_to_rect(Rect2S::from_min_size(
                bitmap.pos.cast(),
                bitmap.scaled_size.cast(),
            )),
            SceneNode::FilledOutline(outline) => {
                bbox.expand_to_rect(outline.events.control_box());
            }
            SceneNode::FilledRect(filled_rect) => {
                bbox.expand_to_rect(filled_rect.rect);
            }
            SceneNode::Subscene(subscene) => bbox.expand_to_rect(subscene.bounding_box()),
        }
    }

    pub(crate) fn bounding_box(&self) -> Rect2S {
        let mut result = Rect2::NOTHING;
        self.expand_bounding_box(&mut result);
        result
    }

    pub(crate) fn is_mono(&self) -> bool {
        match self {
            SceneNode::Bitmap(bitmap) => {
                bitmap.texture.is_mono() && bitmap.color == SceneColor::ACTIVE
            }
            &SceneNode::FilledOutline(FilledOutline { color, .. })
            | &SceneNode::FilledRect(FilledRect { color, .. }) => color == SceneColor::ACTIVE,
            SceneNode::Subscene(subscene) => {
                subscene.active_color == SceneColor::ACTIVE
                    && match (&subscene.scene_filter, &subscene.kind) {
                        (Some(SceneFilter::ExtractAlpha { .. }), _) => true,
                        (None, SubsceneKind::External(_)) => false,
                        (None, SubsceneKind::Scene(scene)) => scene.is_mono(),
                    }
            }
        }
    }
}

pub struct SceneBuilder {
    nodes: Vec<SceneNode>,
}

impl SceneBuilder {
    pub fn new() -> Self {
        Self { nodes: Vec::new() }
    }

    pub fn reset(&mut self) {
        self.nodes.clear();
    }

    pub fn root(&mut self) -> SceneContentBuilder<'_> {
        SceneContentBuilder {
            parent: self,
            transform: Transform::IDENTITY,
        }
    }

    pub fn finish(&mut self) -> Scene {
        Scene(self.nodes.drain(..).collect())
    }
}

#[derive(Default, Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Rotation {
    #[default]
    None = 0,
    Clockwise90 = 1,
    FlipXY = 2,
    CounterClockwise90 = 3,
}

impl Mul<Rotation> for Rotation {
    type Output = Rotation;

    fn mul(self, rhs: Rotation) -> Self::Output {
        match (self as u8 + rhs as u8) % 4 {
            0 => Rotation::None,
            1 => Rotation::Clockwise90,
            2 => Rotation::FlipXY,
            3 => Rotation::CounterClockwise90,
            _ => unreachable!(),
        }
    }
}

impl Rotation {
    pub fn inverse(self) -> Self {
        match self {
            Rotation::None => Rotation::None,
            Rotation::Clockwise90 => Rotation::CounterClockwise90,
            Rotation::FlipXY => Rotation::FlipXY,
            Rotation::CounterClockwise90 => Rotation::Clockwise90,
        }
    }
}

impl<N: Signed> Mul<Vec2<N>> for Rotation {
    type Output = Vec2<N>;

    fn mul(self, rhs: Vec2<N>) -> Self::Output {
        match self {
            Rotation::None => rhs,
            Rotation::Clockwise90 => Vec2::new(-rhs.y, rhs.x),
            Rotation::FlipXY => Vec2::new(-rhs.x, -rhs.y),
            Rotation::CounterClockwise90 => Vec2::new(rhs.y, -rhs.x),
        }
    }
}

impl<N: Number + Signed> Mul<Rect2<N>> for Rotation {
    type Output = Rect2<N>;

    fn mul(self, rhs: Rect2<N>) -> Self::Output {
        match self {
            Rotation::None => Rect2::new(rhs.min, rhs.max),
            Rotation::Clockwise90 => Rect2::new(
                Point2::new(-rhs.max.y, rhs.min.x),
                Point2::new(-rhs.min.y, rhs.max.x),
            ),
            Rotation::FlipXY => Rect2::new(
                Point2::new(-rhs.max.x, -rhs.max.y),
                Point2::new(-rhs.min.x, -rhs.min.y),
            ),
            Rotation::CounterClockwise90 => Rect2::new(
                Point2::new(rhs.min.y, -rhs.max.x),
                Point2::new(rhs.max.y, -rhs.min.x),
            ),
        }
    }
}

// Not a fully general linear transform because the rasterizer cannot handle general
// linear transforms on bitmaps.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct LinearTransform<L> {
    pub rotation: Rotation,
    pub scale: Vec2<L>,
}

impl<L: Number + Signed> LinearTransform<L> {
    pub const IDENTITY: Self = Self {
        rotation: Rotation::None,
        scale: Vec2::splat(L::ONE),
    };

    pub fn map<U>(&self, mapper: impl FnMut(L) -> U) -> LinearTransform<U> {
        LinearTransform {
            rotation: self.rotation,
            scale: self.scale.map(mapper),
        }
    }

    pub fn apply_inverse(self, mut point: Vec2<L>) -> Vec2<L> {
        point.x /= self.scale.x;
        point.y /= self.scale.y;
        self.rotation.inverse() * point
    }
}

impl<L: Number + Signed, U: Number + Signed + Mul<L, Output = U>> Mul<Vec2<U>>
    for LinearTransform<L>
{
    type Output = Vec2<U>;

    fn mul(self, rhs: Vec2<U>) -> Self::Output {
        let mut result = self.rotation * rhs;
        result.x = result.x * self.scale.x;
        result.y = result.y * self.scale.y;
        result
    }
}

impl<L: Number + Signed> Mul<Rect2<L>> for LinearTransform<L> {
    type Output = Rect2<L>;

    fn mul(self, rhs: Rect2<L>) -> Self::Output {
        let mut result = self.rotation * rhs;
        result.min.x *= self.scale.x;
        result.max.x *= self.scale.x;
        result.min.y *= self.scale.y;
        result.max.y *= self.scale.y;
        result
    }
}

impl<L: Number> Mul for LinearTransform<L> {
    type Output = Self;

    fn mul(mut self, rhs: Self) -> Self::Output {
        match self.rotation {
            Rotation::None | Rotation::FlipXY => {
                self.scale.x *= rhs.scale.x;
                self.scale.y *= rhs.scale.y;
            }
            Rotation::Clockwise90 | Rotation::CounterClockwise90 => {
                self.scale.y *= rhs.scale.x;
                self.scale.x *= rhs.scale.y;
            }
        }
        self.rotation = self.rotation * rhs.rotation;

        self
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Transform<L, T = L> {
    pub linear: LinearTransform<L>,
    pub translation: Vec2<T>,
}

impl<L: Number + Signed, T: Number> Transform<L, T> {
    pub const IDENTITY: Self = Self {
        linear: LinearTransform::IDENTITY,
        translation: Vec2::ZERO,
    };

    pub fn rotate(rotation: Rotation) -> Self {
        Self {
            linear: LinearTransform {
                rotation,
                ..LinearTransform::IDENTITY
            },
            ..Self::IDENTITY
        }
    }

    pub fn scale(scale: Vec2<L>) -> Self {
        Self {
            linear: LinearTransform {
                scale,
                ..LinearTransform::IDENTITY
            },
            ..Self::IDENTITY
        }
    }

    pub fn translate(translation: Vec2<T>) -> Self {
        Self {
            translation,
            ..Self::IDENTITY
        }
    }
}

impl<T: Number, L> From<LinearTransform<L>> for Transform<L, T> {
    fn from(linear: LinearTransform<L>) -> Self {
        Self {
            linear,
            translation: Vec2::ZERO,
        }
    }
}

impl<T: Number, L: Number + Signed> Mul for Transform<L, T>
where
    LinearTransform<L>: Mul<Vec2<T>, Output = Vec2<T>>,
    LinearTransform<L>: Mul<LinearTransform<L>, Output = LinearTransform<L>>,
{
    type Output = Self;

    fn mul(mut self, rhs: Self) -> Self::Output {
        self.translation += self.linear * rhs.translation;
        self.linear = self.linear * rhs.linear;
        self
    }
}

impl LinearTransform<f32> {
    pub fn is_approximately_singular(self) -> bool {
        self.scale.x.abs() < CMP_EPS && self.scale.y.abs() < CMP_EPS
    }

    pub fn is_approximately_identity(self) -> bool {
        self.rotation == Rotation::None
            && (self.scale.x - 1.0).abs() < CMP_EPS
            && (self.scale.y - 1.0).abs() < CMP_EPS
    }
}

impl Transform<f32> {
    pub fn is_approximately_identity(self) -> bool {
        self.translation.x.abs() < CMP_EPS
            && self.translation.y.abs() < CMP_EPS
            && self.linear.is_approximately_identity()
    }
}

pub struct SceneContentBuilder<'a> {
    parent: &'a mut SceneBuilder,
    transform: Transform<f32>,
}

impl<'a> SceneContentBuilder<'a> {
    pub fn child(&mut self) -> SceneContentBuilder<'_> {
        SceneContentBuilder {
            parent: self.parent,
            ..*self
        }
    }

    pub fn apply_translation(&mut self, translation: Vec2S) -> &mut SceneContentBuilder<'a> {
        self.apply_transform(Transform::translate(translation))
    }

    pub fn apply_transform(
        &mut self,
        transform: impl Into<Transform<f32>>,
    ) -> &mut SceneContentBuilder<'a> {
        self.transform = self.transform * transform.into();
        self
    }

    pub fn with_translation(&mut self, translation: Vec2S) -> SceneContentBuilder<'_> {
        let mut child = self.child();
        child.apply_translation(translation);
        child
    }

    pub fn current_transform(&self) -> Transform<f32> {
        self.transform
    }

    fn rounded_translation(&self) -> Vec2<i32> {
        self.transform.translation.map(|v| v.round() as i32)
    }

    pub fn bitmap(
        &mut self,
        texture: Texture,
        mut scaled_size: Vec2<u32>,
        filter: Option<BitmapFilter>,
        color: impl Into<SceneColor>,
    ) {
        let mut pos = self.rounded_translation().to_point();

        scaled_size.x = (scaled_size.x as f32 * self.transform.linear.scale.x) as u32;
        scaled_size.y = (scaled_size.y as f32 * self.transform.linear.scale.y) as u32;
        if scaled_size.x == 0 || scaled_size.y == 0 {
            return;
        }

        match self.transform.linear.rotation {
            Rotation::None => (),
            Rotation::Clockwise90 => {
                pos.x -= scaled_size.y as i32;
                std::mem::swap(&mut scaled_size.x, &mut scaled_size.y);
            }

            Rotation::FlipXY => pos -= Vec2::new(scaled_size.x as i32, scaled_size.y as i32),
            Rotation::CounterClockwise90 => {
                pos.y -= scaled_size.x as i32;
                std::mem::swap(&mut scaled_size.x, &mut scaled_size.y);
            }
        }

        self.parent.nodes.push(SceneNode::Bitmap(Bitmap {
            pos,
            scaled_size,
            texture,
            filter,
            rotation: self.transform.linear.rotation,
            color: color.into(),
        }));
    }

    pub fn stroked_polyline(
        &mut self,
        points: &[Point2f],
        width: f32,
        color: impl Into<SceneColor>,
    ) {
        self.filled_outline(stroke_polyline(points.iter().copied(), width / 2.), color);
    }

    pub fn filled_outline(
        &mut self,
        outline: Vec<OutlineEvent<f32>>,
        color: impl Into<SceneColor>,
    ) {
        if self.transform.linear.is_approximately_singular() {
            return;
        }

        self.parent
            .nodes
            .push(SceneNode::FilledOutline(FilledOutline {
                events: outline
                    .into_iter()
                    .map_points(|point| {
                        (self.transform.linear * point.to_vec() + self.transform.translation)
                            .to_point()
                    })
                    .collect(),
                color: color.into(),
            }));
    }

    pub fn filled_rect(&mut self, rect: Rect2S, color: impl Into<SceneColor>) {
        self.parent.nodes.push(SceneNode::FilledRect(FilledRect {
            rect: (self.transform.linear * rect).translate(self.transform.translation),
            color: color.into(),
        }));
    }

    pub fn try_subscene<E>(
        &mut self,
        scene_filter: Option<SceneFilter>,
        active_color: impl Into<SceneColor>,
        content_fn: impl FnOnce(Transform<f32>) -> Result<SubsceneKind, E>,
    ) -> Result<(), E> {
        let floored_pos = self.transform.translation.map(f32::floor);
        let fract_translation = self.transform.translation - floored_pos;

        if self.transform.linear.is_approximately_singular() {
            // Since subscenes are conceptually composited with bitmap semantics, flattening the
            // coordinate space into 1D should result in not output.
            return Ok(());
        }

        let (outer_transform, inner_transform) = match scene_filter {
            None
            | Some(SceneFilter::ExtractAlpha {
                blur_stddev: I26Dot6::ZERO,
            }) => (
                LinearTransform::IDENTITY,
                Transform {
                    translation: fract_translation,
                    ..self.transform
                },
            ),
            Some(SceneFilter::ExtractAlpha { blur_stddev: _ }) => {
                let mut inner_translation = self.transform.linear.apply_inverse(fract_translation);
                if inner_translation.x.abs() >= 1.0 || inner_translation.y.abs() >= 1.0 {
                    inner_translation = Vec2::ZERO;
                }

                (
                    self.transform.linear,
                    Transform::translate(inner_translation),
                )
            }
        };

        // TODO: We should actually only pass rotation to the callback if
        //       scene_filter is None because the filter is supossed to
        //       operate on a bitmap conceptually.
        //       This doesn't matter for rotations though (with current filters).
        self.parent.nodes.push(SceneNode::Subscene(Subscene {
            pos: floored_pos.map(|v| v as i32).to_point(),
            scene_filter,
            kind: content_fn(inner_transform)?,
            transform: outer_transform,
            active_color: active_color.into(),
        }));

        Ok(())
    }

    pub fn subscene(
        &mut self,
        scene_filter: Option<SceneFilter>,
        active_color: impl Into<SceneColor>,
        content_fn: impl FnOnce(Transform<f32>) -> SubsceneKind,
    ) {
        match self.try_subscene(scene_filter, active_color, |transform| {
            Ok::<_, Infallible>(content_fn(transform))
        }) {
            Ok(()) => (),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SceneColor(BGRA8);

impl SceneColor {
    pub const ACTIVE: Self = Self(BGRA8::new(1, 0, 0, 0));

    pub(crate) fn compute(self, active_color: BGRA8) -> BGRA8 {
        if self == Self::ACTIVE {
            active_color
        } else {
            self.0
        }
    }
}

impl From<BGRA8> for SceneColor {
    fn from(value: BGRA8) -> Self {
        Self(if value.a == 0 { BGRA8::ZERO } else { value })
    }
}

#[derive(Clone)]
pub(crate) struct Bitmap {
    pub(crate) pos: Point2<i32>,
    pub(crate) scaled_size: Vec2<u32>,
    pub(crate) texture: Texture,
    pub(crate) filter: Option<BitmapFilter>,
    pub(crate) rotation: Rotation,
    pub(crate) color: SceneColor,
}

#[derive(Debug, Clone, Copy, Hash, PartialEq, Eq)]
pub enum BitmapFilter {
    ExtractAlpha,
}

#[derive(Debug, Clone)]
pub(crate) struct FilledOutline {
    pub(crate) events: Rc<[OutlineEvent<f32>]>,
    pub(crate) color: SceneColor,
}

#[derive(Clone, Copy)]
pub(crate) struct FilledRect {
    pub(crate) rect: Rect2S,
    pub(crate) color: SceneColor,
}

#[derive(Debug, Clone, Copy, Hash, PartialEq, Eq)]
pub enum SceneFilter {
    ExtractAlpha { blur_stddev: I26Dot6 },
}

#[derive(Clone)]
pub(crate) struct Subscene {
    pub(crate) pos: Point2<i32>,
    pub(crate) kind: SubsceneKind,
    pub(crate) scene_filter: Option<SceneFilter>,
    pub(crate) transform: LinearTransform<f32>,
    pub(crate) active_color: SceneColor,
}

#[derive(Clone)]
pub enum SubsceneKind {
    External(Rc<dyn ExternalSubscene>),
    Scene(Scene),
}

pub trait ExternalSubscene {
    fn write_debug_name(&self, fmt: &mut std::fmt::Formatter) -> std::fmt::Result {
        _ = fmt;
        Ok(())
    }

    fn bounding_box(&self) -> Rect2S;
    fn rasterize(&self, rasterizer: &mut dyn Rasterizer) -> Result<(Vec2<i32>, Texture), AnyError>;
}

impl Subscene {
    pub(crate) fn bounding_box(&self) -> Rect2S {
        let inner_bbox = match &self.kind {
            SubsceneKind::External(external) => external.bounding_box(),
            SubsceneKind::Scene(scene) => scene.bounding_box(),
        };

        if inner_bbox == Rect2S::MAX || inner_bbox == Rect2S::NOTHING {
            return inner_bbox;
        }

        let mut result = inner_bbox;
        match self.scene_filter {
            Some(SceneFilter::ExtractAlpha { blur_stddev }) => {
                let expansion = f32::numeric_from(blur_stddev) * 3.0;
                result.expand(expansion, expansion);
            }
            None => (),
        }

        result = self.transform * result;

        result = result.translate(self.pos.cast::<f32>().to_vec());

        result
    }
}

impl FilledOutline {
    pub fn to_strips(
        &self,
        strip_rasterizer: &mut sw::StripRasterizer,
    ) -> (Point2<i32>, Vec2<u32>, Strips) {
        let bbox = self.events.control_box();

        let output_pos = Point2::new(bbox.min.x.floor() as i32, bbox.min.y.floor() as i32);
        let input_shift = output_pos.cast::<f32>().to_vec();
        let output_size = Vec2::new(
            (bbox.max.x.ceil() as i32 - output_pos.x) as u32,
            (bbox.max.y.ceil() as i32 - output_pos.y) as u32,
        );

        strip_rasterizer.add_outline(self.events.events().map_points(|p| p - input_shift));

        (output_pos, output_size, strip_rasterizer.rasterize())
    }
}

fn stroke_polyline(
    mut points: std::iter::Copied<std::slice::Iter<Point2f>>,
    half_width: f32,
) -> Vec<OutlineEvent<f32>> {
    let Some(mut current) = points.next() else {
        return Vec::new();
    };

    let Some(mut next) = points.next() else {
        return Vec::new();
    };

    let mut output = VecDeque::with_capacity(points.len() * 2);
    let mut prev_offset = None;
    loop {
        let normal = (next - current).normal().normalize();
        let offset = normal * half_width;

        if let Some(prev_offset) = prev_offset {
            output.push_back(OutlineEvent::LineTo(current - prev_offset));
            output.push_front(OutlineEvent::LineTo(current + prev_offset));
        }
        output.push_back(OutlineEvent::LineTo(current - offset));
        output.push_front(OutlineEvent::LineTo(current + offset));

        current = next;
        next = match points.next() {
            Some(next_next) => next_next,
            None => {
                output.push_back(OutlineEvent::LineTo(next - offset));
                output.push_front(OutlineEvent::MoveTo(next + offset));
                break;
            }
        };
        prev_offset = Some(offset);
    }

    output.into()
}
