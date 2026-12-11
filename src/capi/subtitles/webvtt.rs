use std::{
    cell::RefCell,
    ffi::{c_char, c_int},
};

use crate::{
    capi::{str_from_utf8_arg, subtitles::CSubtitles},
    vtt, Subtitles,
};

#[track_caller]
fn ensure_webvtt(subtitles: &Subtitles) -> &RefCell<vtt::Subtitles> {
    match subtitles {
        Subtitles::Vtt(cell) => cell,
        _ => panic!(
            "Expected WebVTT subtitles but got subtitles with format {:?}",
            subtitles.format()
        ),
    }
}

#[unsafe(no_mangle)]
unsafe extern "C" fn sbr_webvtt_subtitles_insert_cue(
    this: *const CSubtitles,
    start_time: u32,
    end_time: u32,
    identifier: *const c_char,
    identifier_len: usize,
    settings_list: *const c_char,
    settings_list_len: usize,
    text: *const c_char,
    text_len: usize,
) -> c_int {
    let lib = &*(*this).lib;
    let subtitles = ensure_webvtt(&(*this).inner);
    let identifier = ctry!(str_from_utf8_arg(identifier, identifier_len));
    let settings_list = ctry!(str_from_utf8_arg(settings_list, settings_list_len));
    let text = ctry!(str_from_utf8_arg(text, text_len));

    let cue =
        vtt::parse::Cue::parse_from_parts(start_time, end_time, identifier, settings_list, text);
    subtitles
        .borrow_mut()
        .add_cue(&lib.root_logger.new_ctx(), cue);

    0
}
