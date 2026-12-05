use std::{
    fmt::Debug,
    ops::{Add, AddAssign, Div, Mul, Neg, Sub, SubAssign},
};

mod curve;
pub use curve::*;
mod fixed;
pub use fixed::*;
mod num;
pub use num::*;
mod outline;
pub use outline::*;

#[derive(Clone, Copy, Default, PartialEq, Eq, Hash)]
#[repr(C)]
pub struct Point2<N> {
    pub x: N,
    pub y: N,
}

pub type Point2f = Point2<f32>;

impl<N> Point2<N> {
    pub const fn new(x: N, y: N) -> Self {
        Self { x, y }
    }

    pub fn map<U>(self, mut mapper: impl FnMut(N) -> U) -> Point2<U> {
        Point2 {
            x: mapper(self.x),
            y: mapper(self.y),
        }
    }

    pub fn cast<U: NumericFrom<N>>(self) -> Point2<U> {
        self.map(U::numeric_from)
    }

    pub const fn to_vec(self) -> Vec2<N>
    where
        N: Copy,
    {
        Vec2::new(self.x, self.y)
    }
}

impl<N: Number> Point2<N> {
    pub fn midpoint(self, other: Self) -> Self {
        Self {
            x: self.x + (other.x - self.x) / (N::ONE + N::ONE),
            y: self.y + (other.y - self.y) / (N::ONE + N::ONE),
        }
    }

    pub const ZERO: Self = Self::new(N::ZERO, N::ZERO);
}

impl<N: Debug> Debug for Point2<N> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "({:?}, {:?})", self.x, self.y)
    }
}

#[derive(Clone, Copy, Default, PartialEq, Eq, Hash)]
#[repr(C)]
pub struct Vec2<N> {
    pub x: N,
    pub y: N,
}

pub type Vec2f = Vec2<f32>;

impl<N> Vec2<N> {
    pub const fn new(x: N, y: N) -> Self {
        Self { x, y }
    }

    pub fn map<U>(self, mut mapper: impl FnMut(N) -> U) -> Vec2<U> {
        Vec2 {
            x: mapper(self.x),
            y: mapper(self.y),
        }
    }

    pub fn cast<U: NumericFrom<N>>(self) -> Vec2<U> {
        self.map(U::numeric_from)
    }

    pub const fn to_point(self) -> Point2<N>
    where
        N: Copy,
    {
        Point2::new(self.x, self.y)
    }
}

impl<N: Copy> Vec2<N> {
    pub const fn splat(v: N) -> Self {
        Self { x: v, y: v }
    }
}

impl<N: Number + Signed> Vec2<N> {
    #[track_caller]
    pub fn normal(self) -> Self {
        Self::new(self.y, -self.x)
    }
}

impl<N: Number> Vec2<N> {
    pub const ZERO: Self = Self::splat(N::ZERO);

    #[track_caller]
    pub fn length(self) -> N
    where
        N: Sqrt,
    {
        (self.x * self.x + self.y * self.y).sqrt()
    }

    #[track_caller]
    pub fn length_sq(self) -> N {
        self.x * self.x + self.y * self.y
    }

    pub fn normalize(self) -> Self
    where
        N: Sqrt,
    {
        N::fast_normalize(self)
    }
}

impl<N: Debug> Debug for Vec2<N> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "[{:?}, {:?}]", self.x, self.y)
    }
}

impl<N: Number> Mul<N> for Vec2<N> {
    type Output = Self;

    #[track_caller]
    fn mul(self, rhs: N) -> Self::Output {
        Self {
            x: self.x * rhs,
            y: self.y * rhs,
        }
    }
}

impl<N: Number> Div<N> for Vec2<N> {
    type Output = Self;

    #[track_caller]
    fn div(self, rhs: N) -> Self::Output {
        Self {
            x: self.x / rhs,
            y: self.y / rhs,
        }
    }
}

macro_rules! impl_binop {
    (@arg_or_self $arg: ident) => { $arg<N> };
    (@arg_or_self) => { Self };
    ($trait: ident, $fn: ident$(, $trait_assign: ident, $fn_assign: ident)?; $dst: ident, $operator: tt, $operator_assign: tt, $src: ident$(, $output: ident)?) => {
        impl<N: Number, U: Number> $trait<$src<U>> for $dst<N> where N: $trait<U, Output = N> {
            type Output = impl_binop!(@arg_or_self $($output)?);

            #[track_caller]
            fn $fn(self, rhs: $src<U>)-> Self::Output {
                <impl_binop!(@arg_or_self $($output)?)>::new(
                    self.x $operator rhs.x,
                    self.y $operator rhs.y,
                )
            }
        }

        $(
            impl<N: Number> $trait_assign<$src<N>> for $dst<N> {
                #[track_caller]
                fn $fn_assign(&mut self, rhs: $src<N>) {
                    self.x $operator_assign rhs.x;
                    self.y $operator_assign rhs.y;
                }
            }
        )?
    };
}

impl_binop!(
    Add, add, AddAssign, add_assign;
    Vec2, +, +=, Vec2
);

impl_binop!(
    Sub, sub, SubAssign, sub_assign;
    Vec2, -, -=, Vec2
);

impl_binop!(
    Add, add, AddAssign, add_assign;
    Point2, +, +=, Vec2
);

impl_binop!(
    Sub, sub, SubAssign, sub_assign;
    Point2, -, -=, Vec2
);

impl_binop!(
    Sub, sub;
    Point2, -, _, Point2, Vec2
);

impl<N: Number + Signed> Neg for Vec2<N> {
    type Output = Self;

    #[track_caller]
    fn neg(self) -> Self::Output {
        Self::new(-self.x, -self.y)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
#[repr(C)]
pub struct Rect2<N> {
    pub min: Point2<N>,
    pub max: Point2<N>,
}

pub type Rect2f = Rect2<f32>;

impl<N> Rect2<N> {
    pub const fn new(min: Point2<N>, max: Point2<N>) -> Self {
        Self { min, max }
    }

    pub fn map<U>(self, mut mapper: impl FnMut(Point2<N>) -> Point2<U>) -> Rect2<U> {
        Rect2 {
            min: mapper(self.min),
            max: mapper(self.max),
        }
    }

    pub fn cast<U: NumericFrom<N>>(self) -> Rect2<U> {
        self.map(Point2::cast)
    }
}

impl<N: Number> Rect2<N> {
    pub const NOTHING: Self = Self {
        min: Point2::new(N::MAX, N::MAX),
        max: Point2::new(N::MIN, N::MIN),
    };

    pub const MAX: Self = Self {
        min: Point2::new(N::MIN, N::MIN),
        max: Point2::new(N::MAX, N::MAX),
    };

    pub fn from_min_size(min: Point2<N>, size: Vec2<N>) -> Self {
        Self {
            min,
            max: min + size,
        }
    }

    #[track_caller]
    pub fn translate<U>(self, vector: Vec2<U>) -> Self
    where
        U: Number,
        N: Add<U, Output = N>,
    {
        Self {
            min: self.min + vector,
            max: self.max + vector,
        }
    }

    pub fn intersects(&self, other: &Self) -> bool {
        self.min.x <= other.max.x
            && self.max.x >= other.min.x
            && self.min.y <= other.max.y
            && self.max.y >= other.min.y
    }

    pub fn includes(&self, other: Rect2<N>) -> bool {
        self.min.x <= other.min.x
            && self.max.x >= other.max.x
            && self.min.y <= other.min.y
            && self.max.y >= other.max.y
    }

    pub fn is_empty(&self) -> bool {
        self.min.x >= self.max.x || self.min.y >= self.max.y
    }

    pub fn size(&self) -> Vec2<N> {
        self.max - self.min
    }

    pub fn width(&self) -> N {
        self.size().x
    }

    pub fn height(&self) -> N {
        self.size().y
    }

    pub fn expand_to_point(&mut self, point: Point2<N>) {
        self.min.x = self.min.x.min(point.x);
        self.min.y = self.min.y.min(point.y);
        self.max.x = self.max.x.max(point.x);
        self.max.y = self.max.y.max(point.y);
    }

    pub fn expand_to_rect(&mut self, rect: Rect2<N>) {
        self.min.x = self.min.x.min(rect.min.x);
        self.min.y = self.min.y.min(rect.min.y);
        self.max.x = self.max.x.max(rect.max.x);
        self.max.y = self.max.y.max(rect.max.y);
    }

    pub fn expand(&mut self, x: N, y: N) {
        self.min.x -= x;
        self.min.y -= y;
        self.max.x += x;
        self.max.y += y;
    }

    pub fn bounding_box_of_points(points: impl IntoIterator<Item = Point2<N>>) -> Self {
        let mut result = Rect2::NOTHING;
        for point in points {
            result.expand_to_point(point);
        }
        result
    }

    pub fn to_points(self) -> [Point2<N>; 4] {
        [
            self.min,
            Point2::new(self.max.x, self.min.y),
            self.max,
            Point2::new(self.min.x, self.max.y),
        ]
    }

    fn points_to_outline(points: [Point2<N>; 4]) -> [OutlineEvent<N>; 4] {
        [
            OutlineEvent::MoveTo(points[0]),
            OutlineEvent::LineTo(points[1]),
            OutlineEvent::LineTo(points[2]),
            OutlineEvent::LineTo(points[3]),
        ]
    }

    pub fn to_outline(self, clockwise: bool) -> [OutlineEvent<N>; 4] {
        let mut points = self.to_points();
        if clockwise {
            points.reverse();
        }
        Self::points_to_outline(points)
    }
}

fn fast_divide_by_sqrt<O, T>(numerator: T, squared_denominator: f32) -> O
where
    T: Div<f32, Output = O> + Mul<f32, Output = O>,
{
    #[cfg(target_feature = "sse")]
    unsafe {
        #[cfg(target_arch = "x86")]
        use std::arch::x86::*;
        #[cfg(target_arch = "x86_64")]
        use std::arch::x86_64::*;
        use std::mem::MaybeUninit;

        let mut result = {
            let mut rsqrt: MaybeUninit<f32> = MaybeUninit::uninit();
            _mm_store_ss(
                rsqrt.as_mut_ptr(),
                _mm_rsqrt_ss(_mm_set_ss(squared_denominator)),
            );
            rsqrt.assume_init()
        };
        // rsqrtss + one newton-raphson step = 22-bits of accuracy
        result *= 1.5 - (squared_denominator * 0.5 * result * result);
        numerator * result
    }
    #[cfg(not(target_feature = "sse"))]
    {
        numerator / squared_denominator.sqrt()
    }
}
