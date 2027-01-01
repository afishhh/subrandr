use super::common::*;

check_test! {
    name = empty,
    size = (16, 16),
    inline.ahem {}
}

check_test! {
    name = empty_string,
    size = (16, 16),
    inline.ahem {
        text ""
    }
}

check_test! {
    name = newlines,
    size = (16, 48),
    inline.ahem {
        text "\n\n"
    }
}

check_test! {
    name = chars_and_newlines,
    size = (16, 96),
    inline.ahem {
        text "\na\n\nb\n"
    }
}

test_define_style! {
    .padding_left_16 "padding-left: 16px"
    .padding_right_16 "padding-right: 16px"
    .rtl "direction: rtl"
}

// This empty span will insert a strut item.
check_test! {
    name = empty_span,
    size = (16, 16),
    inline.ahem {
        span.red_bg.padding_left_16 {}
    }
}

// This empty span will insert a strut item.
check_test! {
    name = empty_spans_clipped,
    size = (16, 32),
    inline.ahem {
        span.red_bg.padding_left_16 {}
        span.blue_bg.padding_right_16 {}
    }
}

// This empty span should attach to the previous text item.
check_test! {
    name = empty_span_after_text,
    size = (32, 16),
    inline.ahem {
        text "A"
        span.red_bg.padding_left_16 {}
    }
}

check_test! {
    name = empty_spans_around_text,
    size = (16 * 7, 16),
    inline.ahem {
        span.red_bg.padding_left_16 {}
        span.red_bg.padding_right_16 {}
        span.red_bg.padding_left_16 {}
        text "A"
        span.blue_bg.padding_left_16 {}
        span.blue_bg.padding_right_16 {}
        span.blue_bg.padding_left_16 {}
    }
}

check_test! {
    name = empty_spans_around_text_clipped,
    size = (16 * 4, 32),
    inline.ahem {
        span.red_bg.padding_left_16 {}
        span.red_bg.padding_left_16 {}
        text "A"
        span.blue_bg.padding_left_16 {}
        span.blue_bg.padding_left_16 {}
    }
}

check_test! {
    name = empty_spans_around_text_clipped2,
    size = (16 * 2, 32),
    inline.ahem {
        span.red_bg.padding_left_16 {}
        span.red_bg.padding_left_16 {}
        text "A"
        span.blue_bg.padding_left_16 {}
        span.blue_bg.padding_left_16 {}
    }
}

check_test! {
    name = empty_spans_around_text_clipped3,
    size = (16, 32),
    inline.ahem {
        span.red_bg.padding_left_16 {}
        span.red_bg.padding_left_16 {}
        text "A"
        span.blue_bg.padding_left_16 {}
        span.blue_bg.padding_left_16 {}
    }
}

check_test! {
    name = empty_spans_after_ltr_text,
    size = (80, 16),
    inline.ahem {
        text "A"
        text "B"
        span.red_bg.padding_left_16 {}
        span.green_bg.padding_left_16 {}
        span.blue_bg.padding_left_16 {}
    }
}

// Triggers reordering (otherwise we only test the fast path for fully LTR text).
check_test! {
    name = empty_spans_after_ltr_mixed_text,
    size = (16 * 6, 16),
    inline.ahem {
        text "A\u{2067}B\u{2069}C"
        span.red_bg.padding_right_16 {}
        span.green_bg.padding_left_16 {}
        span.blue_bg.padding_left_16 {}
    }
}

check_test! {
    name = empty_spans_after_rtl_mixed_text,
    size = (16 * 6, 16),
    inline.ahem.rtl {
        text "\u{2067}A\u{2069}B\u{2067}C\u{2069}"
        span.red_bg.padding_left_16 {}
        span.green_bg.padding_right_16 {}
        span.blue_bg.padding_left_16 {}
    }
}

check_test! {
    name = empty_span_inside_text,
    size = (48, 16),
    inline.ahem {
        text "A"
        span.red_bg.padding_left_16 {}
        text "B"
    }
}

check_test! {
    name = nested_empty_spans,
    size = (48, 16),
    inline.ahem {
        span.blue_bg.padding_left_16.padding_right_16 {
            span.red_bg.padding_left_16 {}
        }
    }
}

check_test! {
    name = cross_paragraph_span_fragmentation,
    size = (80, 32),
    inline.ahem {
        text "a"
        span.blue_bg.padding_left_16.padding_right_16 {
            text "te\nxt"
        }
        text "b"
    }
}

check_test! {
    name = end_of_paragraph_span_end,
    size = (64, 32),
    inline.ahem {
        span.blue_bg.padding_right_16 {
            text "abc\n"
        }
        text "b"
    }
}

check_test! {
    name = end_of_paragraph_span_end2,
    size = (64, 32),
    inline.ahem {
        span.blue_bg.padding_right_16 {
            text "abc\n"
        }
        span.red_bg.padding_right_16 { }
    }
}

check_test! {
    name = end_of_paragraph_span_end3,
    size = (64, 32),
    inline.ahem {
        span.blue_bg.padding_right_16 {
            text "abc\n"
        }
        block {}
        span.red_bg.padding_right_16 { }
    }
}
