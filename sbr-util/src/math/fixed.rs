use std::{
    fmt::{Debug, Display},
    ops::{Add, AddAssign, Div, DivAssign, Mul, MulAssign, Neg, Sub, SubAssign},
};

use crate::math::NumericFrom;

#[repr(transparent)]
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Fixed<const P: u32, T>(T);

macro_rules! define_simple_fixed_operator {
            ($ftype: ty, @all $($tt: tt)*) => {
                define_simple_fixed_operator!(
                    $ftype,
                    [Self [Self] [.0]],
                    $($tt)*
                );
                define_simple_fixed_operator!(
                    $ftype,
                    @conversions
                    $($tt)*
                );
            };
            ($ftype: ty, @conversions $($tt: tt)*) => {
                define_simple_fixed_operator!(
                    $ftype,
                    [$ftype [] [] Self::new],
                    $($tt)*
                );
                define_simple_fixed_operator!($ftype, @f32_conversion $($tt)*);
            };
            ($ftype: ty, @f32_conversion $($tt: tt)*) => {
                define_simple_fixed_operator!(
                    $ftype,
                    [f32 [] [] Self::from_f32],
                    $($tt)*
                );
            };
            (
                $ftype: ty,
                [$type: ty [$($ctor: tt)?] [$($dot: tt)*] $($construct: tt)*],
                $trait: ident,
                $f: ident,
                $op: tt,
                $trait_assign: ident,
                $f_assign: ident,
                $op_assign: tt
            ) => {
                impl<const P: u32> $trait<$type> for Fixed<P, $ftype> {
                    type Output = Self;

                    #[track_caller]
                    fn $f(self, rhs: $type) -> Self::Output {
                        $($ctor)? (self$($dot)* $op $($construct)*(rhs)$($dot)*)
                    }
                }

                impl<const P: u32> $trait_assign<$type> for Fixed<P, $ftype> {
                    #[track_caller]
                    fn $f_assign(&mut self, rhs: $type) {
                        (*self)$($dot)* $op_assign $($construct)*(rhs)$($dot)*
                    }
                }
            };
        }

// TODO: Once a way to have const functions in traits is stabilised
//       rewrite this to use a trait instead, as that will allow for
//       better inference and thus ergonomics.
macro_rules! define_fixed_for_type {
    (
        signedness = $signedness: tt,
        inner = $type: ty,
        widen = $wide: ty
        $(, unsigned = $unsigned: ty)?
    ) => {
        #[allow(dead_code)]
        impl<const P: u32> Fixed<P, $type> {
            pub const fn new(value: $type) -> Self {
                Self(value << P)
            }

            #[track_caller]
            pub const fn from_quotient(numerator: $type, denominator: $type) -> Self {
                Self::from_wide_quotient(numerator as $wide, denominator as $wide)
            }

            #[track_caller]
            pub const fn from_wide_quotient(numerator: $wide, denominator: $wide) -> Self {
                Self(((numerator << P) / denominator) as $type)
            }

            pub const fn from_raw(value: $type) -> Self {
                Self(value)
            }

            pub const fn into_raw(self) -> $type {
                self.0
            }

            pub const fn from_f32(value: f32) -> Self {
                Self((value * (1 << P) as f32) as $type)
            }

            pub const fn from_f64(value: f64) -> Self {
                Self((value * (1 << P) as f64) as $type)
            }

            pub const fn floor(self) -> Self {
                Self((self.0 >> P) << P)
            }

            pub const fn floor_to_inner(self) -> $type {
                self.0 >> P
            }

            pub const fn trunc_to_inner(self) -> $type {
                self.trunc().0 >> P
            }

            pub const fn round_to_inner(self) -> $type {
                self.round().0 >> P
            }

            pub fn ceil(self) -> Self {
                Self(self.0 + (Self::ONE.0 - 1)).floor()
            }

            pub fn ceil_to_inner(self) -> $type {
                self.ceil().0 >> P
            }

            pub const fn is_integer(self) -> bool {
                self.fract().0 == Self::ZERO.0
            }

            pub const ONE: Self = Self(1 << P);
            pub const ZERO: Self = Self(0);
            pub const MIN: Self = Self(<$type>::MIN);
            pub const MAX: Self = Self(<$type>::MAX);
            pub const HALF: Self = Self(1 << (P - 1));
            pub const EPS: Self = Self(1);

            const FRACTIONAL_MASK: $type = (1 << P) - 1;
            const WHOLE_MASK: $type = !Self::FRACTIONAL_MASK;
        }

        define_fixed_for_type!(@$signedness $type, $wide $(, $unsigned)?);

        impl<const P1: u32, const P2: u32> Mul<Fixed<P2, $type>> for Fixed<P1, $type> {
            type Output = Self;

            #[track_caller]
            fn mul(self, rhs: Fixed<P2, $type>) -> Self::Output {
                Self(((self.0 as $wide * rhs.0 as $wide) >> P2) as $type)
            }
        }

        impl<const P1: u32, const P2: u32> MulAssign<Fixed<P2, $type>> for Fixed<P1, $type> {
            #[track_caller]
            fn mul_assign(&mut self, rhs: Fixed<P2, $type>) {
                *self = *self * rhs;
            }
        }

        impl<const P: u32> Mul<$type> for Fixed<P, $type> {
            type Output = Self;

            #[track_caller]
            fn mul(self, rhs: $type) -> Self::Output {
                Self(self.0 * rhs)
            }
        }

        impl<const P: u32> MulAssign<$type> for Fixed<P, $type> {
            #[track_caller]
            fn mul_assign(&mut self, rhs: $type) {
                *self = *self * rhs;
            }
        }

        impl<const P1: u32, const P2: u32> Div<Fixed<P2, $type>> for Fixed<P1, $type> {
            type Output = Self;

            #[track_caller]
            fn div(self, rhs: Fixed<P2, $type>) -> Self::Output {
                let wide_result = ((self.0 as $wide) << P2) / rhs.0 as $wide;
                Self(wide_result as $type)
            }
        }

        impl<const P1: u32, const P2: u32> DivAssign<Fixed<P2, $type>> for Fixed<P1, $type> {
            #[track_caller]
            fn div_assign(&mut self, rhs: Fixed<P2, $type>) {
                *self = *self / rhs;
            }
        }

        impl<const P: u32> PartialEq<$type> for Fixed<P, $type> {
            fn eq(&self, other: &$type) -> bool {
                (self.0 & Self::FRACTIONAL_MASK) == 0 && (self.0 >> P) == *other
            }
        }

        impl<const P: u32> Display for Fixed<P, $type> {
            fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                Display::fmt(&self.into_f64(), f)
            }
        }

        impl<const P: u32> Debug for Fixed<P, $type> {
            fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                Display::fmt(self, f)
            }
        }

        define_simple_fixed_operator!(
            $type, @all Add, add, +, AddAssign, add_assign, +=
        );

        define_simple_fixed_operator!(
            $type, @all Sub, sub, -, SubAssign, sub_assign, -=
        );

        // TODO: Both Div and Mul can be implemented more efficiently when
        //       multiplying by integers
        define_simple_fixed_operator!(
            $type, @conversions Div, div, /, DivAssign, div_assign, /=
        );

        define_simple_fixed_operator!(
            $type, @f32_conversion Mul, mul, *, MulAssign, mul_assign, *=
        );

        impl<const P: u32> PartialOrd<$type> for Fixed<P, $type> {
            fn partial_cmp(&self, &other: &$type) -> Option<std::cmp::Ordering> {
                (self.0 as $wide).partial_cmp(&((other as $wide) << P))
            }
        }

        impl<const P: u32> std::iter::Sum<Fixed<P, $type>> for Fixed<P, $type> {
            fn sum<I: Iterator<Item = Self>>(iter: I) -> Self {
                iter.fold(Self::ZERO, <Self as std::ops::Add>::add)
            }
        }

        impl<const P: u32> NumericFrom<Fixed<P, $type>> for f32 {
            fn numeric_from(value: Fixed<P, $type>) -> Self {
                value.into_f32()
            }
        }

        impl<const P: u32> NumericFrom<Fixed<P, $type>> for f64 {
            fn numeric_from(value: Fixed<P, $type>) -> Self {
                value.into_f64()
            }
        }

        impl<const P: u32> NumericFrom<f32> for Fixed<P, $type> {
            fn numeric_from(value: f32) -> Self {
                Self::from_f32(value)
            }
        }

        impl<const P: u32> NumericFrom<$type> for Fixed<P, $type> {
            fn numeric_from(value: $type) -> Self {
                Self::new(value)
            }
        }
    };
    (@signed $type: ty, $wide: ty, $unsigned: ty) => {
        impl<const P: u32> Fixed<P, $type> {
            const SIGN_MASK: $type = 1 << (<$type>::BITS - 1);

            pub const fn trunc(self) -> Self {
                let signed_floor = (self.0 >> P) << P;
                let was_negative_with_fract = (self.0 & (Self::FRACTIONAL_MASK | Self::SIGN_MASK))
                    as u32
                    > Self::SIGN_MASK as u32;
                Self(signed_floor + Self::ONE.0 * (was_negative_with_fract as $type))
            }

            // TODO: Most callsites of this are using it when they shouldn't or don't need to.
            //       Fix them?
            pub const fn fract(self) -> Self {
                let unsigned = self.0 & Self::FRACTIONAL_MASK;
                let mut extension = (self.0 & Self::SIGN_MASK) >> (<$type>::BITS - P - 1);
                extension *= (unsigned > 0) as $type;
                Self(unsigned | extension)
            }

            pub const fn round(self) -> Self {
                let fract = self.fract();
                if fract.0 >= Self::HALF.0 {
                    Self((self.0 & Self::WHOLE_MASK) + Self::ONE.0)
                } else if fract.0 <= -Self::HALF.0 {
                    Self(self.0 & Self::WHOLE_MASK)
                } else {
                    self.trunc()
                }
            }

            pub const fn signum(self) -> Self {
                Self(Self::ONE.0 * (1 | (self.0 >> (<$type>::BITS - 1))))
            }

            pub const fn abs(self) -> Self {
                Self(self.0.abs())
            }

            pub const fn unsigned_abs(self) -> Fixed<P, $unsigned> {
                Fixed(self.0.unsigned_abs())
            }

            pub const fn into_f32(self) -> f32 {
                f32_from_fixed32::<P>(self.0.is_negative(), self.0.unsigned_abs() as u32)
            }

            pub const fn into_f64(self) -> f64 {
                f64_from_fixed32::<P>(self.0.is_negative(), self.0.unsigned_abs() as u32)
            }
        }

        impl<const P: u32> Neg for Fixed<P, $type> {
            type Output = Self;

            fn neg(self) -> Self::Output {
                Self(-self.0)
            }
        }

        impl<const P: u32> super::Number for Fixed<P, $type> {
            const ZERO: Self = Self::ZERO;
            const MIN: Self = Self::MIN;
            const ONE: Self = Self::ONE;
            const MAX: Self = Self::MAX;
        }

        impl<const P: u32> super::Signed for Fixed<P, $type> {}
    };
    (@unsigned $type: ty, $wide: ty) => {
        impl<const P: u32> Fixed<P, $type> {
            pub const fn trunc(self) -> Self {
                Self((self.0 >> P) << P)
            }

            pub const fn fract(self) -> Self {
                Self(self.0 & Self::FRACTIONAL_MASK)
            }

            pub const fn round(self) -> Self {
                let fract = self.fract();
                if fract.0 >= Self::HALF.0 {
                    Self((self.0 & Self::WHOLE_MASK) + Self::ONE.0)
                }  else {
                    self.trunc()
                }
            }

            pub const fn into_f32(self) -> f32 {
                f32_from_fixed32::<P>(false, self.0 as u32)
            }

            pub const fn into_f64(self) -> f64 {
                f64_from_fixed32::<P>(false, self.0 as u32)
            }
        }
    };
}

// NOTE: Do not define these for 64-bit types because the float conversions
//       unconditionally operate on u32.
define_fixed_for_type!(
    signedness = signed,
    inner = i32,
    widen = i64,
    unsigned = u32
);
define_fixed_for_type!(signedness = unsigned, inner = u32, widen = u64);
define_fixed_for_type!(signedness = unsigned, inner = u16, widen = u32);

// Lossy, rounds away from zero
const fn f32_from_fixed32<const P: u32>(sign: bool, value: u32) -> f32 {
    if value == 0 {
        debug_assert!(!sign);
        return 0.0;
    }

    let lz = value.leading_zeros();
    let exp = 127 - P + 32 - lz - 1;
    let full_mant = value.wrapping_shl(lz + 1);
    let mut bits = ((sign as u32) << 31) | (exp << 23) | (full_mant >> 9);
    bits += (full_mant >> 7) & 1;
    f32::from_bits(bits)
}

// Lossless
const fn f64_from_fixed32<const P: u32>(sign: bool, value: u32) -> f64 {
    if value == 0 {
        debug_assert!(!sign);
        return 0.0;
    }

    let lz = value.leading_zeros();
    let exp = 1023 - P + 32 - lz - 1;
    // TODO: MSRV 1.87 unbounded_shl
    let mant = ((if lz >= 31 { 0 } else { value << (lz + 1) }) as u64) << 20;
    f64::from_bits(((sign as u64) << 63) | ((exp as u64) << 52) | mant)
}

pub type I26Dot6 = Fixed<6, i32>;
pub type I16Dot16 = Fixed<16, i32>;

#[allow(non_camel_case_types)]
type FT_Fixed = std::ffi::c_long;

impl<const P: u32> Fixed<P, i32> {
    #[allow(clippy::unnecessary_cast)]
    pub const fn into_ft(self) -> FT_Fixed {
        Self::into_raw(self) as _
    }

    #[allow(clippy::unnecessary_cast)]
    pub const fn from_ft(value: FT_Fixed) -> Self {
        Self::from_raw(value as i32)
    }
}

#[cfg(test)]
macro_rules! test_module {
    ($fixed_type: ty, signed = $signed: tt) => {
        use super::*;

        type TestFixed = $fixed_type;

        const EPS: f32 = TestFixed::EPS.into_f32();

        const SMALL_DATA: &[(f32, f32)] = &[
            (2.5, 1.0),
            (60.0, 20.0),
            (2353.0, 3102.0),
            (EPS, EPS),
            (1.0 + EPS, EPS),
            (1.0 - EPS, EPS),
        ];

        const SIGNED_DATA: &[(f32, f32)] = &[
            (3353.0, -1102.0),
            (-200.0, -500.0),
            (-500.0, -200.0),
            (-2.0005, 4.0005),
            (0.0, -34031.0),
            (1.0 + EPS, -EPS),
        ];

        const EXTREME_DATA: &[(f32, f32)] = &[
            (2620388.0, 4019.0),
            (2620387.0, 34031.0),
            (1.0, EPS),
            (26.0, EPS),
        ];

        #[test]
        fn addsub() {
            for &(a, b) in SMALL_DATA.iter().chain(EXTREME_DATA.iter()).chain(
                const {
                    if $signed {
                        SIGNED_DATA
                    } else {
                        &[]
                    }
                },
            ) {
                let ra = f32::numeric_from(TestFixed::from_f32(a) + TestFixed::from_f32(b));
                let ea = a + b;
                println!("{a} + {b} = {ra}");
                assert!((ra - ea).abs() < EPS);
                if $signed {
                    let rs = f32::numeric_from(TestFixed::from_f32(a) - TestFixed::from_f32(b));
                    let es = a - b;
                    println!("{a} - {b} = {rs}");
                    assert!((rs - es).abs() < EPS);
                }
            }
        }

        #[test]
        fn mul() {
            for &(a, b) in SMALL_DATA {
                let r = f32::numeric_from(TestFixed::from_f32(a) * TestFixed::from_f32(b));
                let e = a * b;
                println!("{a} * {b} = {r}");
                assert!((r - e).abs() < EPS);
            }
        }

        #[test]
        fn div() {
            for &(a, b) in SMALL_DATA.iter().chain(EXTREME_DATA.iter()) {
                let r = f32::numeric_from(TestFixed::from_f32(a) / TestFixed::from_f32(b));
                let e = a / b;
                println!("{a} / {b} = {r}");
                assert!((r - e).abs() < EPS);
            }
        }

        const ROUND_DATA: &[f32] = &[
            0.0, 0.5, 0.6, 0.495, 0.499, 1.0, 5.3,
            5.7, 5.5, 5.0, 100.2, 300., 0.59765625,
            230.115, 1.0 + 2.0 * EPS, 1.0 + EPS,
            2.0 * EPS, EPS,
        ];

        #[test]
        fn trunc_fract() {
            for &n in ROUND_DATA {
                let rw = TestFixed::from_f32(n).trunc().into_f32();
                let rf = TestFixed::from_f32(n).fract().into_f32();
                println!("{n}.trunc() = {rw}");
                println!("{n}.fract() = {rf}");
                assert!((rw - n.trunc()).abs() < EPS);
                assert!((rf - n.fract()).abs() < EPS);
            }
        }

        #[test]
        fn floor() {
            for &d in ROUND_DATA {
                let ep = d.floor();
                let rp = TestFixed::from_f32(d).floor().into_f32();
                println!("{d}.floor() = {rp}");
                assert!((ep - rp).abs() < EPS);
                if $signed {
                    let en = (-d).floor();
                    let rn = TestFixed::from_f32(-d).floor().into_f32();
                    println!("{}.floor() = {rn}", -d);
                    assert!((rn - en).abs() < EPS);
                }
            }
        }

        #[test]
        fn round() {
            for &d in ROUND_DATA {
                let ep = d.round();
                let rp = TestFixed::from_f32(d).round().into_f32();
                println!("{d}.round() = {rp}");
                assert!((ep - rp).abs() < EPS);
                if $signed {
                    let en = (-d).round();
                    let rn = TestFixed::from_f32(-d).round().into_f32();
                    println!("{}.round() = {rn}", -d);
                    assert!((rn - en).abs() < EPS);
                }
            }
        }

        #[test]
        fn ceil() {
            for &d in ROUND_DATA {
                let ep = d.ceil();
                let rp = TestFixed::from_f32(d).ceil().into_f32();
                println!("{d}.ceil() = {rp}");
                assert!((ep - rp).abs() < EPS);
                if $signed {
                    let en = (-d).ceil();
                    let rn = TestFixed::from_f32(-d).ceil().into_f32();
                    println!("{}.ceil() = {rn}", -d);
                    assert!((rn - en).abs() < EPS);
                }
            }
        }

        test_module!(@signedness_specific $signed);
    };
    (@signedness_specific false) => {};
    (@signedness_specific true) => {
        #[test]
        fn signum() {
            for a in const { SIGNED_DATA }.iter().flat_map(|&(a, b)| [a, b]) {
                let ra = f32::numeric_from(TestFixed::from_f32(a).signum());
                let ea = a.signum();
                println!("{a}.signum() = {ra}");
                assert!((ra - ea).abs() < EPS);
            }
        }
    };
}

#[cfg(test)]
mod test_signed_24_dot_8 {
    test_module!(Fixed<8, i32>, signed = true);
}

#[cfg(test)]
mod test_unsigned_24_dot_8 {
    test_module!(Fixed<8, u32>, signed = false);
}

#[cfg(test)]
mod test_other {
    use super::{Fixed, I16Dot16, I26Dot6};

    #[test]
    fn test_cross_precision_multiply() {
        assert_eq!(
            I26Dot6::from_quotient(1, 4) * I16Dot16::from_quotient(1, 2),
            I26Dot6::from_quotient(1, 8)
        );

        assert_eq!(
            I26Dot6::new(17) * I16Dot16::from_quotient(1, 56),
            I26Dot6::from_quotient(17, 56)
        );

        assert_eq!(
            I16Dot16::new(100) * I26Dot6::from_quotient(11, 2),
            I16Dot16::new(550)
        );
    }

    #[test]
    fn test_fixed32_into_f32() {
        assert_eq!(I26Dot6::new(4).into_f32(), 4.0);
        assert_eq!(I26Dot6::from_quotient(1, 8).into_f32(), 0.125);
        assert_eq!(I26Dot6::new(15).into_f32(), 15.0);
        assert_eq!(I26Dot6::from_f32(15.1875).into_f32(), 15.1875);
        assert_eq!(I26Dot6::ZERO.into_f32(), 0.0);
        assert_eq!(I26Dot6::MAX.into_f32(), 33554431.984375);
        assert_eq!(Fixed::<6, u32>::MAX.into_f32(), 67108864.0);
        assert_eq!(I26Dot6::from_f64(33554427.5).into_f32(), 33554428.0);
        assert_eq!(I26Dot6::from_f64(33554427.6).into_f32(), 33554428.0);
        assert_eq!(I26Dot6::from_f64(33554427.25).into_f32(), 33554426.0);
        assert_eq!(I26Dot6::from_f64(-33554427.5).into_f32(), -33554428.0);
        assert_eq!(I26Dot6::from_f64(-33554427.6).into_f32(), -33554428.0);
        assert_eq!(I26Dot6::from_f64(-33554427.25).into_f32(), -33554426.0);
        assert_eq!(I16Dot16::MIN.into_f32(), -32768.0);
    }

    #[test]
    fn test_fixed32_into_f64() {
        assert_eq!(I26Dot6::new(4).into_f64(), 4.0);
        assert_eq!(I26Dot6::from_quotient(1, 8).into_f64(), 0.125);
        assert_eq!(I26Dot6::new(15).into_f64(), 15.0);
        assert_eq!(I26Dot6::from_f64(15.1875).into_f64(), 15.1875);
        assert_eq!(I26Dot6::ZERO.into_f64(), 0.0);
        assert_eq!(Fixed::<6, u32>::MAX.into_f64(), 67108863.984375);
        assert_eq!(I26Dot6::MAX.into_f64(), 33554431.984375);
        assert_eq!(I26Dot6::MAX.into_f64(), 33554431.984375);
        assert_eq!(I16Dot16::MIN.into_f64(), -32768.0);
    }
}
