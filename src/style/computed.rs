use std::collections::BTreeMap;

use rasterize::{color::BGRA8, scene::Transform};
use util::{
    math::{Number, Signed, Vec2},
    rc::Rc,
};

use crate::{layout::FixedL, text::OpenTypeTag};

use super::ComputedStyle;

pub trait ToPhysicalPixels {
    type Output;

    fn to_physical_pixels(self, dpi: u32) -> Self::Output;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
#[repr(transparent)]
pub struct Length(FixedL);

impl Length {
    pub const MIN: Self = Self(FixedL::MIN);
    pub const MAX: Self = Self(FixedL::MAX);
    pub const ONE: Self = Self(FixedL::ONE);
    pub const HALF: Length = Length::from_pixels(FixedL::HALF);
    pub const ZERO: Self = Self(FixedL::ZERO);

    pub fn from_physical_pixels(pixels: FixedL, dpi: u32) -> Self {
        Self(pixels * 72 / dpi as i32)
    }

    pub const fn from_pixels(pixels: FixedL) -> Self {
        Self(pixels)
    }

    pub const fn from_points(pixels: FixedL) -> Self {
        // 96 / 72 = 4/3
        Self(FixedL::from_raw(pixels.into_raw() + pixels.into_raw() / 3))
    }

    pub const fn to_unscaled_pixels(self) -> FixedL {
        self.0
    }

    pub const fn to_f32(self) -> f32 {
        self.0.into_f32()
    }
}

impl ToPhysicalPixels for Length {
    type Output = FixedL;

    fn to_physical_pixels(self, dpi: u32) -> Self::Output {
        self.0 * dpi as i32 / 72
    }
}

impl ToPhysicalPixels for Option<Length> {
    type Output = Option<FixedL>;

    fn to_physical_pixels(self, dpi: u32) -> Self::Output {
        self.map(|l| l.to_physical_pixels(dpi))
    }
}

macro_rules! impl_length_op {
    ($trait: ident, $fun: ident, $trait_assign: ident, $fun_assign: ident, $op: tt, $op_assign: tt, $rhs_ty: ty, $($rhs_field: tt)*) => {
        impl std::ops::$trait<$rhs_ty> for Length {
            type Output = Self;

            #[track_caller]
            fn $fun(self, rhs: $rhs_ty) -> Self::Output {
                Self(self.0 $op rhs $($rhs_field)*)
            }
        }

        impl std::ops::$trait_assign<$rhs_ty> for Length {
            #[track_caller]
            fn $fun_assign(&mut self, rhs: $rhs_ty) {
                self.0 $op_assign rhs $($rhs_field)*;
            }
        }
    };
}

impl_length_op!(Add, add, AddAssign, add_assign, +, +=, Self, .0);
impl_length_op!(Sub, sub, SubAssign, sub_assign, -, -=, Self, .0);
impl_length_op!(Mul, mul, MulAssign, mul_assign, *, *=, Self, .0);
impl_length_op!(Div, div, DivAssign, div_assign, /, /=, Self, .0);
impl_length_op!(Mul, mul, MulAssign, mul_assign, *, *=, i32,);
impl_length_op!(Div, div, DivAssign, div_assign, /, /=, i32,);
impl_length_op!(Mul, mul, MulAssign, mul_assign, *, *=, f32,);
impl_length_op!(Div, div, DivAssign, div_assign, /, /=, f32,);

impl std::ops::Neg for Length {
    type Output = Self;

    #[track_caller]
    fn neg(self) -> Self::Output {
        Self(-self.0)
    }
}

impl Number for Length {
    const MIN: Self = Self(FixedL::MIN);
    const MAX: Self = Self(FixedL::MAX);
    const ONE: Self = Self::ONE;
    const ZERO: Self = Self::ZERO;
}

impl Signed for Length {}

impl ToPhysicalPixels for Vec2<Length> {
    type Output = Vec2<FixedL>;

    fn to_physical_pixels(self, dpi: u32) -> Self::Output {
        Vec2::new(
            self.x.to_physical_pixels(dpi),
            self.y.to_physical_pixels(dpi),
        )
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Color {
    CurrentColor,
    Srgb(BGRA8),
}

impl Color {
    pub const TRANSPARENT: Self = Self::Srgb(BGRA8::ZERO);

    pub fn to_used(self, style: &ComputedStyle) -> BGRA8 {
        match self {
            Color::CurrentColor => style.color(),
            Color::Srgb(srgb) => srgb,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TextAlign {
    Left,
    Center,
    Right,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum FontFamily {
    Name(Rc<str>),
    Generic(GenericFontFamily),
}

// https://drafts.csswg.org/css-fonts-4/#generic-family-name-syntax
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum GenericFontFamily {
    // Script-specific
    Fangsong,
    Kai,
    KhmerMul,
    Nastaliq,
    // Complete
    Serif,
    SansSerif,
    SystemUi,
    Cursive,
    Fantasy,
    Math,
    Monospace,
}

macro_rules! font_families {
    ($($elem: tt),* $(,)?) => {{
        let r: Rc<[crate::style::computed::FontFamily]> = util::rc_static!([
            $(crate::style::computed::font_families!(@elem $elem),)*
        ]);
        r
    }};
    (@elem $lit: literal) => { crate::style::computed::FontFamily::Name(util::rc_static!(str $lit)) };
    (@elem $generic: ident) => {
        crate::style::computed::FontFamily::Generic(
            crate::style::computed::GenericFontFamily::$generic
        )
    };
}
pub(crate) use font_families;

#[derive(Default, Debug, Clone, Copy)]
pub enum FontSlant {
    #[default]
    Regular,
    Italic,
}

#[derive(Debug, Clone, PartialEq)]
pub struct TextShadow {
    pub offset: Vec2<Length>,
    pub blur_radius: Length,
    pub color: Color,
}

#[derive(Debug, Clone)]
pub struct TextDecorationLines {
    pub underline: bool,
    pub line_through: bool,
}

impl TextDecorationLines {
    pub const NONE: Self = Self {
        underline: false,
        line_through: false,
    };
}

impl Default for TextDecorationLines {
    fn default() -> Self {
        Self::NONE
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FontFeatureSettings(BTreeMap<OpenTypeTag, u32>);

impl FontFeatureSettings {
    pub const fn empty() -> Self {
        Self(BTreeMap::new())
    }

    pub fn set(&mut self, tag: OpenTypeTag, value: u32) {
        self.0.insert(tag, value);
    }

    pub fn iter(&self) -> impl Iterator<Item = (OpenTypeTag, u32)> + use<'_> {
        self.0.iter().map(|(&t, &v)| (t, v))
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

#[derive(Debug, Clone, Copy)]
pub enum InlineSizing {
    Normal,
    Stretch,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BaselineSource {
    Last,
}

// https://drafts.csswg.org/css-writing-modes-4/#propdef-direction
#[derive(Debug, Clone, Copy)]
pub enum Direction {
    Ltr,
    Rtl,
}

// https://drafts.csswg.org/css-writing-modes-4/#propdef-writing-mode
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WritingMode {
    HorizontalTtb,
    VerticalRtl,
    VerticalLtr,
    SidewaysRtl,
    // TODO: SidewaysLtr
}

// https://drafts.csswg.org/css-writing-modes-4/#text-orientation
#[derive(Debug, Clone, Copy)]
pub enum TextOrientation {
    Mixed,
    // TODO: Upright
}

#[derive(Debug, Clone, Copy)]
pub enum WhiteSpaceCollapse {
    Collapse,
    PreserveBreaks,
    Preserve,
}

// https://drafts.csswg.org/css-display-3/#visibility
#[derive(Default, Debug, Clone, Copy, PartialEq, Eq)]
pub enum Visibility {
    #[default]
    Visible,
    Hidden,
}

impl Visibility {
    pub fn is_visible(&self) -> bool {
        matches!(self, Self::Visible)
    }
}

// https://drafts.csswg.org/css-transforms-1/#transform-property
pub type UnscaledTransform = Transform<f32, Length>;

impl ToPhysicalPixels for UnscaledTransform {
    type Output = Transform<f32>;

    fn to_physical_pixels(self, dpi: u32) -> Self::Output {
        Transform {
            linear: self.linear,
            translation: self.translation.map(|x| x.to_f32() * (dpi as f32 / 72.0)),
        }
    }
}
