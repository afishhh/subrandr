use super::common::*;

check_test! {
    name = root_inline_box,
    size = (16 * 6, 32),
    inline.ahem.fs32 {
        span.fs16 {
            text "Hello"
        }
    }
}

check_test! {
    name = intermediate_box,
    size = (16 * 6, 32),
    inline.ahem {
        span.fs32.cyan_bg {
            span.fs16 {
                text "Hello"
            }
        }
    }
}

check_test! {
    name = empty_box,
    size = (16 * 6, 32),
    inline.ahem {
        span.fs16 {
            text "Hello"
        }
        span.fs32 {}
    }
}

check_test! {
    name = empty_box2,
    size = (16 * 6, 32),
    inline.ahem {
        span.fs32 {}
        span.fs16 {
            text "Hello"
        }
    }
}
