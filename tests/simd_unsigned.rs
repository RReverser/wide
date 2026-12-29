use wide::{u8x16, u8x32, u8x64, u16x8, u16x16, u16x32, u32x4, u32x8, u32x16, u64x2, u64x4, u64x8};

use crate::utils::{assert_eq, for_simd_types, fuzz_iter};

#[test]
fn test_add_signed() {
    for_simd_types!(|T: Unsigned, N| {
        for (a, b) in fuzz_iter::<([T; N], [Signed; N])>() {
            let expected =
                Simd::from_array(std::array::from_fn(|i| a[i].wrapping_add_signed(b[i])));
            let actual = Simd::from_array(a).add_signed(SimdSigned::from_array(b));

            assert_eq!(actual, expected, dbg!(a, b));
        }
    });
}

#[test]
fn test_sub_signed() {
    for_simd_types!(|T: Unsigned, N| {
        for (a, b) in fuzz_iter::<([T; N], [Signed; N])>() {
            let expected =
                Simd::from_array(std::array::from_fn(|i| a[i].wrapping_sub_signed(b[i])));
            let actual = Simd::from_array(a).sub_signed(SimdSigned::from_array(b));

            assert_eq!(actual, expected, dbg!(a, b));
        }
    });
}

#[test]
fn test_saturating_add_signed() {
    for_simd_types!(|T: Unsigned, N| {
        for (a, b) in fuzz_iter::<([T; N], [Signed; N])>() {
            let expected =
                Simd::from_array(std::array::from_fn(|i| a[i].saturating_add_signed(b[i])));
            let actual = Simd::from_array(a).saturating_add_signed(SimdSigned::from_array(b));

            assert_eq!(actual, expected, dbg!(a, b));
        }
    });
}

#[test]
fn test_saturating_sub_signed() {
    for_simd_types!(|T: Unsigned, N| {
        for (a, b) in fuzz_iter::<([T; N], [Signed; N])>() {
            let expected =
                Simd::from_array(std::array::from_fn(|i| a[i].saturating_sub_signed(b[i])));
            let actual = Simd::from_array(a).saturating_sub_signed(SimdSigned::from_array(b));

            assert_eq!(actual, expected, dbg!(a, b));
        }
    });
}

#[test]
fn test_overflowing_add_signed() {
    for_simd_types!(|T: Unsigned, N| {
        for (a, b) in fuzz_iter::<([T; N], [Signed; N])>() {
            let expected = (
                Simd::from_array(std::array::from_fn(|i| a[i].overflowing_add_signed(b[i]).0)),
                Simd::from_array(std::array::from_fn(|i| {
                    if a[i].overflowing_add_signed(b[i]).1 {
                        !0
                    } else {
                        0
                    }
                })),
            );
            let actual = Simd::from_array(a).overflowing_add_signed(SimdSigned::from_array(b));

            assert_eq!(actual, expected, dbg!(a, b));
        }
    });
}

#[test]
fn test_overflowing_sub_signed() {
    for_simd_types!(|T: Unsigned, N| {
        for (a, b) in fuzz_iter::<([T; N], [Signed; N])>() {
            let expected = (
                Simd::from_array(std::array::from_fn(|i| a[i].overflowing_sub_signed(b[i]).0)),
                Simd::from_array(std::array::from_fn(|i| {
                    if a[i].overflowing_sub_signed(b[i]).1 {
                        !0
                    } else {
                        0
                    }
                })),
            );
            let actual = Simd::from_array(a).overflowing_sub_signed(SimdSigned::from_array(b));

            assert_eq!(actual, expected, dbg!(a, b));
        }
    });
}

#[test]
fn test_dot() {
    // `dot` is inconsistently missing from types.
    macro_rules! test {
        ($Simd:ident, [$T:ident; $N:literal], $Output:ident, $Wide:ident) => {
            let test = |a: [$T; $N], b: [$T; $N]| {
                let product = |i: usize| $Wide::from(a[i]) * $Wide::from(b[i]);
                let expected = $Output::from_array(std::array::from_fn(|i| {
                    product(2 * i).wrapping_add(product(2 * i + 1))
                }));
                let actual = $Simd::from_array(a).dot($Simd::from_array(b));

                assert_eq!(actual, expected, dbg!(a, b));
            };

            for a in [0, 1, $T::MAX / 2, $T::MAX / 2 + 1, $T::MAX] {
                for b in [0, 1, $T::MAX / 2, $T::MAX / 2 + 1, $T::MAX] {
                    test([a; $N], [b; $N]);
                }
            }

            for (a, b) in fuzz_iter::<([$T; $N], [$T; $N])>() {
                test(a, b);
            }
        };
    }

    test!(u8x16, [u8; 16], u16x8, u16);
    test!(u8x32, [u8; 32], u16x16, u16);
    test!(u8x64, [u8; 64], u16x32, u16);
    test!(u16x8, [u16; 8], u32x4, u32);
    test!(u16x16, [u16; 16], u32x8, u32);
    test!(u16x32, [u16; 32], u32x16, u32);
    test!(u32x4, [u32; 4], u64x2, u64);
    test!(u32x8, [u32; 8], u64x4, u64);
    test!(u32x16, [u32; 16], u64x8, u64);
}
