use std::{collections::HashMap, ops::Range};

use icu_locale::{LanguageIdentifier, LocaleDirectionality};
use log::{log_once_state, warn, LogContext, LogOnceSet};
use rasterize::{color::BGRA8, scene::Rotation};
use util::{
    math::{I16Dot16, I26Dot6, Vec2},
    rc::Rc,
};

use crate::{
    layout::{
        self,
        block::{BlockContainer, BlockContainerContent},
        inline::{InlineContent, InlineContentBuilder, InlineSpanBuilder},
        Axes, Axis, FixedL, InlineLayoutError, LayoutConstraint, Point2L, Vec2W,
        Vec2WritingModeExt,
    },
    renderer::{FrameLayoutPass, SubtitleEvent},
    style::{
        computed::{
            Color, Direction, FontSlant, InlineSizing, Length, TextAlign, TextShadow, Transform,
            Visibility, WritingMode,
        },
        ComputedStyle,
    },
    text::OpenTypeTag,
    SubtitleContext,
};

mod parse;
use parse::{
    parse_segment_interior_xml, EdgeType, Event, FontStyle, ModeHint, Pen, Point, PrintDir,
    RubyPart, RubyPosition, SegmentSpanKind, WindowStyle,
};

pub use parse::{parse, probe, BodyParser};

macro_rules! static_rc_of_static_strings {
    [$($values: literal),* $(,)?] => {
        util::rc_static!([
            $(util::rc_static!(str $values)),*
        ])
    };
}

impl FontStyle {
    const fn to_families(self) -> Rc<[Rc<str>]> {
        match self {
            FontStyle::MonospaceSerif => static_rc_of_static_strings![
                b"Courier New",
                b"Courier",
                b"Nimbus Mono L",
                b"Cutive Mono",
                b"monospace",
            ],
            FontStyle::Serif => static_rc_of_static_strings![
                b"Times New Roman",
                b"Times",
                b"Georgia",
                b"Cambria",
                b"PT Serif Caption",
                b"serif",
            ],
            FontStyle::MonospaceSansSerif => static_rc_of_static_strings![
                b"Deja Vu Sans Mono", // not a real font :(
                b"Lucida Console",
                b"Monaco",
                b"Consolas",
                b"PT Mono",
                b"monospace",
            ],
            FontStyle::SansSerif => static_rc_of_static_strings![
                b"YouTube Noto",
                b"Roboto",
                b"Arial",
                b"Helvetica",
                b"Verdana",
                b"PT Sans Caption",
                b"sans-serif",
            ],
            FontStyle::Fantasy => {
                static_rc_of_static_strings![b"Comic Sans Ms", b"Impact", b"Handlee", b"fantasy"]
            }
            FontStyle::Cursive => static_rc_of_static_strings![
                b"Monotype Corsiva",
                b"URW Chancery L",
                b"Apple Chancery",
                b"Dancing Script",
                b"cursive",
            ],
            FontStyle::SmallCaps => static_rc_of_static_strings![
                b"Arial",
                b"Helvetica",
                b"Verdana",
                b"Marcellus SC",
                b"sans-serif",
            ],
        }
    }
}

fn convert_coordinate(coord: f32) -> f32 {
    0.02 + coord * 0.0096
}

fn calculate_font_scale(
    mut video_width: f32,
    video_height: f32,
    player_width: f32,
    player_height: f32,
) -> f32 {
    let mut h = video_height / 360.0 * 16.0;
    if video_height >= video_width {
        video_width = 640.0;
        if player_height > player_width * 1.3 {
            video_width = 480.0;
        }
        h = player_width / video_width * 16.0;
    }
    h
}

fn font_scale_from_ctx(ctx: &SubtitleContext) -> f32 {
    calculate_font_scale(
        Length::from_physical_pixels(ctx.video_width, ctx.dpi).to_f32(),
        Length::from_physical_pixels(ctx.video_height, ctx.dpi).to_f32(),
        Length::from_physical_pixels(ctx.player_width(), ctx.dpi).to_f32(),
        Length::from_physical_pixels(ctx.player_height(), ctx.dpi).to_f32(),
    )
}

#[allow(clippy::let_and_return)] // shut up
fn font_size_to_pixels(size: u16) -> f32 {
    let c = 1.0 + 0.25 * (size as f32 / 100.0 - 1.0);
    // NOTE: This appears to be further modified based on the "of" (subscript/superscript)
    //       attribute which we currently don't support.
    //       `if of == 0 || of == 2 { c *= 0.8 }`.
    c
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Align {
    Min,
    Center,
    Max,
}

impl Point {
    fn split(self) -> Vec2<Align> {
        match self {
            Point::TopLeft => Vec2::new(Align::Min, Align::Min),
            Point::TopCenter => Vec2::new(Align::Center, Align::Min),
            Point::TopRight => Vec2::new(Align::Max, Align::Min),
            Point::MiddleLeft => Vec2::new(Align::Min, Align::Center),
            Point::MiddleCenter => Vec2::new(Align::Center, Align::Center),
            Point::MiddleRight => Vec2::new(Align::Max, Align::Center),
            Point::BottomLeft => Vec2::new(Align::Min, Align::Max),
            Point::BottomCenter => Vec2::new(Align::Center, Align::Max),
            Point::BottomRight => Vec2::new(Align::Max, Align::Max),
        }
    }
}

#[derive(Debug)]
pub struct Subtitles {
    windows: Vec<Window>,
}

#[derive(Debug)]
struct Window {
    x: f32,
    y: f32,
    // TODO: What the heck does this do
    //       How does a timestamp on a window work?
    //       Currently this is just ignored until I figure out what to do with it.
    range: Range<u32>,
    segment_style: ComputedStyle,
    block_align: Align,
    lines: Vec<VisualLine>,
    window_style: WindowStyle,
}

#[derive(Debug)]
// NOTE: Only public for SubtitleEvent, don't use by name
#[doc(hidden)]
pub struct VisualLine {
    range: Range<u32>,
    segments: Vec<LineSegment>,
}

#[derive(Debug, Clone)]
struct Segment {
    pen: Pen,
    base_style: ComputedStyle,
    time_offset: u32,
    text: std::rc::Rc<str>,
}

#[derive(Debug, Clone)]
struct LineSegment {
    inner: Segment,
    annotation: Option<Segment>,
}

impl Segment {
    fn compute_shadows(&self, ctx: &SubtitleContext, out: &mut Vec<TextShadow>) {
        // Clamp to epsilon to make sure the SoftShadow loop terminates even
        // when the scale rounds to zero.
        let scale = FixedL::from_f32(font_scale_from_ctx(ctx) / 32.0).max(FixedL::EPS);
        let l1 = Length::from_pixels((scale).max(FixedL::ONE));
        let l2 = Length::from_pixels((scale * 2).max(FixedL::ONE));
        let l3 = Length::from_pixels((scale * 3).max(FixedL::ONE));
        let l5 = Length::from_pixels((scale * 5).max(FixedL::ONE));
        let primary_color = BGRA8::from_argb32(
            self.pen
                .edge_color
                .map_or(0x222222 | (self.pen.foreground_color << 24), |c| {
                    c | 0xFF000000
                }),
        );

        match self.pen.edge_type {
            EdgeType::None => (),
            EdgeType::HardShadow => {
                let step = Length::HALF * (ctx.dpi < 144) as i32 + Length::HALF;
                let mut x = l1;
                while x <= l3 {
                    out.push(TextShadow {
                        offset: Vec2::new(x, x),
                        blur_radius: Length::ZERO,
                        color: Color::Srgb(primary_color),
                    });
                    x += step;
                }
            }
            EdgeType::Bevel => {
                // If there is no explicit edge color set then `Bevel` will use two
                // distinct colors for the positive-offset and negative-offset shadow.
                // The "inner" shadow will end up with a very light gray but the "outer" one
                // will be the usual black.
                let secondary_color = if self.pen.edge_color.is_none() {
                    BGRA8::from_argb32(0xCCCCCC | (self.pen.foreground_color << 24))
                } else {
                    primary_color
                };
                let offset = Vec2::new(l1, l1);
                out.push(TextShadow {
                    offset,
                    blur_radius: Length::ZERO,
                    color: Color::Srgb(secondary_color),
                });
                out.push(TextShadow {
                    offset: -offset,
                    blur_radius: Length::ZERO,
                    color: Color::Srgb(primary_color),
                });
            }
            EdgeType::Glow => out.extend(std::iter::repeat_n(
                TextShadow {
                    offset: Vec2::ZERO,
                    blur_radius: l2,
                    color: Color::Srgb(primary_color),
                },
                5,
            )),
            EdgeType::SoftShadow => {
                let offset = Vec2::new(l2, l2);
                let mut x = l3;
                while x <= l5 {
                    out.push(TextShadow {
                        offset,
                        blur_radius: x,
                        color: Color::Srgb(primary_color),
                    });
                    x += Length::from_pixels(scale);
                }
            }
        }
    }
}

impl VisualLine {
    fn compute_segment_style(
        &self,
        pass: &mut FrameLayoutPass,
        segment: &Segment,
        ws: &WindowStyle,
    ) -> Option<ComputedStyle> {
        let mut result = segment.base_style.clone();
        pass.add_animation_point(self.range.start + segment.time_offset);
        if segment.time_offset > pass.t - self.range.start {
            match ws.mode_hint {
                ModeHint::Default => {
                    *result.make_visibility_mut() = Visibility::Hidden;
                }
                ModeHint::Scroll => return None,
            }
        }

        if pass.srv3_use_inlines {
            *result.make_inline_sizing_mut() = InlineSizing::Stretch;
        }

        *result.make_font_size_mut() = I26Dot6::from(
            font_size_to_pixels(segment.pen.font_size) * font_scale_from_ctx(pass.sctx),
        );

        let mut shadows = vec![];
        segment.compute_shadows(pass.sctx, &mut shadows);

        if !shadows.is_empty() {
            *result.make_text_shadows_mut() = shadows.into();
        }

        Some(result)
    }

    fn to_inline_content(
        &self,
        pass: &mut FrameLayoutPass,
        root_inline_style: ComputedStyle,
        ws: &WindowStyle,
    ) -> InlineContent {
        let mut builder = InlineContentBuilder::new(root_inline_style);
        let mut root = builder.root();
        let mut it = self.segments.iter();
        let mut take_next = move |pass: &mut FrameLayoutPass| loop {
            let segment = it.next()?;
            if let Some(style) = self.compute_segment_style(pass, &segment.inner, ws) {
                break Some((segment, style));
            }
        };

        struct CurrentBlock {
            pen: Option<Pen>,
            style: ComputedStyle,
            builder: InlineContentBuilder,
        }

        impl CurrentBlock {
            fn flush(&mut self, to: &mut InlineSpanBuilder<'_>) {
                to.push_inline_block(BlockContainer {
                    style: std::mem::replace(&mut self.style, ComputedStyle::DEFAULT),
                    content: BlockContainerContent::Inline(self.builder.finish()),
                });
            }
        }

        let apply_padding_max = |style: &mut ComputedStyle, value: Option<Length>| {
            if let Some(value) = value {
                let padding_max = if ws.print_dir.is_vertical() {
                    style.make_padding_bottom_mut()
                } else {
                    style.make_padding_right_mut()
                };
                *padding_max = value;
            }
        };
        // Only used if inline-block layout is enabled to coalesce structurally-same-pen
        // segments into a single inline-block.
        // This is what YouTube appears to do from my testing.
        let mut current_block = CurrentBlock {
            pen: None,
            style: ComputedStyle::DEFAULT,
            builder: InlineContentBuilder::new(ComputedStyle::DEFAULT),
        };
        let mut first = true;
        let mut next = take_next(pass);
        while let Some((segment, mut style)) = next {
            next = take_next(pass);

            if first {
                let padding_value = Length::from_points(style.font_size() / 4);
                let padding_min = if ws.print_dir.is_vertical() {
                    style.make_padding_top_mut()
                } else {
                    style.make_padding_left_mut()
                };
                *padding_min = padding_value;
                first = false;
            }
            let right_padding = if next.is_none() {
                Some(Length::from_points(style.font_size() / 4))
            } else {
                None
            };

            let layout_to_builder =
                |pass: &mut FrameLayoutPass,
                 inner: &mut InlineSpanBuilder<'_>,
                 inner_style: ComputedStyle| match &segment.annotation {
                    None => {
                        inner.push_span(inner_style).push_text(&segment.inner.text);
                    }
                    Some(annotation_segment) => {
                        let mut ruby = inner.push_ruby(inner_style.create_derived());
                        ruby.push_base(inner_style.clone())
                            .push_text(&segment.inner.text);

                        if let Some(annotation_style) = self
                            .compute_segment_style(pass, annotation_segment, ws)
                            .map(|mut style| {
                                // If inline-block layout is enabled then background is handled by the
                                // containing block.
                                if !pass.srv3_use_inlines {
                                    *style.make_background_color_mut() = Color::TRANSPARENT;
                                }
                                *style.make_font_size_mut() /= 2.0;
                                style
                                    .make_font_feature_settings_mut()
                                    .set(OpenTypeTag::FEAT_RUBY, 1);
                                style
                            })
                        {
                            ruby.push_annotation(annotation_style)
                                .push_text(&annotation_segment.text);
                        }
                    }
                };

            if pass.srv3_use_inlines {
                apply_padding_max(&mut style, right_padding);
                layout_to_builder(pass, &mut root, style);
            } else {
                let inner_style = style.create_derived();
                if current_block
                    .pen
                    .as_ref()
                    .is_none_or(|pen| pen != &segment.inner.pen)
                    || current_block.style.visibility() != style.visibility()
                {
                    if current_block.pen.is_some() {
                        current_block.flush(&mut root);
                    }
                    current_block.pen = Some(segment.inner.pen);
                    current_block.builder.set_root_style(style.create_derived());
                    current_block.style = style;
                };

                apply_padding_max(&mut current_block.style, right_padding);
                layout_to_builder(pass, &mut current_block.builder.root(), inner_style);

                if right_padding.is_some() {
                    current_block.flush(&mut root);
                }
            };
        }

        if current_block.pen.is_some() {
            current_block.flush(&mut root);
        }

        drop(root);
        builder.finish()
    }
}

impl Window {
    pub fn layout(
        &self,
        pass: &mut FrameLayoutPass,
    ) -> Result<Option<(Point2L, layout::block::BlockContainerFragment)>, layout::InlineLayoutError>
    {
        let inner_style = {
            let mut result = self.segment_style.clone();
            *result.make_background_color_mut() = Color::TRANSPARENT;
            result
        };
        let mut lines = Vec::new();
        for line in &self.lines {
            if pass.add_event_range(line.range.clone()) {
                lines.push(BlockContainer {
                    style: inner_style.clone(),
                    content: BlockContainerContent::Inline(line.to_inline_content(
                        pass,
                        self.segment_style.clone(),
                        &self.window_style,
                    )),
                });
            }
        }

        if lines.is_empty() {
            return Ok(None);
        }

        let window_style = {
            let mut result = inner_style.clone();
            match self.window_style.print_dir {
                PrintDir::HorizontalLangDir | PrintDir::HorizontalRtl => (),
                PrintDir::VerticalMixed => {
                    *result.make_transform_mut() = Some(Transform(Rotation::FlipXY))
                }
            };
            result
        };
        let window = BlockContainer {
            style: window_style,
            content: BlockContainerContent::Block(lines),
        };
        let partial_window = layout::block::layout_initial(pass.lctx, &window)?;

        // TODO: This will not be necessary once we have `max-{width,height}`
        pass.lctx.initial_containing_block_size = Vec2::new(
            pass.sctx.player_width() * 96 / 100,
            pass.sctx.player_height() * 96 / 100,
        );
        let writing_mode = window.style.writing_mode();
        let max_size = Vec2W::from_physical(pass.lctx.initial_containing_block_size, writing_mode);
        let inline_size = partial_window
            .measure(
                pass.lctx,
                Vec2W::new(
                    LayoutConstraint::Fixed(
                        pass.lctx.initial_containing_block_size.block(writing_mode),
                    ),
                    LayoutConstraint::MaxContent,
                )
                .to_physical(writing_mode),
                Axes::from(Axis::inline(writing_mode)),
            )?
            .inline(writing_mode)
            .min(max_size.inline);

        let fragment = partial_window.layout_in(
            pass.lctx,
            Vec2W::new(max_size.block, inline_size),
            writing_mode,
            Direction::Ltr,
        )?;

        let mut pos = Point2L::new(
            (self.x * pass.sctx.player_width().into_f32()).into(),
            (self.y * pass.sctx.player_height().into_f32()).into(),
        );

        let fragment_size = fragment.fbox.size_for_layout();
        match self.segment_style.text_align() {
            TextAlign::Left => (),
            TextAlign::Center => {
                *pos.inline_mut(writing_mode) -= fragment_size.inline(writing_mode) / 2
            }
            TextAlign::Right => *pos.inline_mut(writing_mode) -= fragment_size.inline(writing_mode),
        }

        match self.block_align {
            Align::Min => (),
            Align::Center => *pos.block_mut(writing_mode) -= fragment_size.block(writing_mode) / 2,
            Align::Max => *pos.block_mut(writing_mode) -= fragment_size.block(writing_mode),
        }

        Ok(Some((pos, fragment)))
    }
}

fn pen_to_size_independent_style(
    pen: &Pen,
    set_default: bool,
    mut base: ComputedStyle,
) -> ComputedStyle {
    if set_default || pen.font_style != Pen::DEFAULT.font_style {
        *base.make_font_family_mut() = pen.font_style.to_families();
    }

    if pen.bold {
        *base.make_font_weight_mut() = I16Dot16::new(700);
    }

    if pen.italic {
        *base.make_font_slant_mut() = FontSlant::Italic;
    }

    let bgra_foreground_color = BGRA8::from_rgba32(pen.foreground_color);
    if pen.underline {
        base.make_text_decoration_line_mut().underline = true;
    }

    if set_default || pen.foreground_color != Pen::DEFAULT.foreground_color {
        *base.make_color_mut() = bgra_foreground_color;
    }

    if set_default || pen.background_color != Pen::DEFAULT.background_color {
        *base.make_background_color_mut() = Color::Srgb(BGRA8::from_rgba32(pen.background_color));
    }

    base
}

fn convert_segment(
    segment: &parse::Segment,
    pen: &parse::Pen,
    text: std::rc::Rc<str>,
    base_style: &ComputedStyle,
    span_kind: SegmentSpanKind,
) -> Segment {
    let mut pen = *pen;
    match span_kind {
        SegmentSpanKind::Normal => (),
        SegmentSpanKind::Bold => pen.bold = true,
        SegmentSpanKind::Italic => pen.italic = true,
        SegmentSpanKind::Underline => pen.underline = true,
    }

    Segment {
        pen,
        base_style: pen_to_size_independent_style(&pen, false, base_style.clone()),
        time_offset: segment.time_offset,
        text,
    }
}

struct WindowBuilder<'a> {
    log: &'a LogContext<'a>,
    base_style: ComputedStyle,
    logset: LogOnceSet,
}

impl WindowBuilder<'_> {
    fn create_window(
        &self,
        x: f32,
        y: f32,
        time: u32,
        duration: u32,
        point: Point,
        window_style: WindowStyle,
    ) -> Window {
        let (inline_align, block_align) = {
            let align = point.split();
            if window_style.print_dir.is_vertical() {
                (align.y, align.x)
            } else {
                (align.x, align.y)
            }
        };

        Window {
            x,
            y,
            range: time..time + duration,
            segment_style: {
                let mut style = self.base_style.clone();
                *style.make_text_align_mut() = match inline_align {
                    Align::Min => TextAlign::Left,
                    Align::Center => TextAlign::Center,
                    Align::Max => TextAlign::Right,
                };

                match window_style.print_dir {
                    PrintDir::HorizontalLangDir => (),
                    PrintDir::HorizontalRtl => {
                        *style.make_direction_mut() = Direction::Rtl;
                    }
                    PrintDir::VerticalMixed => {
                        *style.make_writing_mode_mut() = match window_style.scroll_dir {
                            parse::ScrollDir::LeftToRight => WritingMode::VerticalLtr,
                            parse::ScrollDir::RightToLeft => WritingMode::VerticalRtl,
                        };
                        // Transform for `VerticalMixed` applied later
                    }
                }

                style
            },
            block_align,
            lines: Vec::new(),
            window_style,
        }
    }

    fn try_take_ruby(
        &self,
        base: &parse::Segment,
        it: &mut std::slice::Iter<'_, parse::Segment>,
        window: &Window,
    ) -> Option<LineSegment> {
        let ruby_block = it.as_slice().first_chunk::<3>()?;
        let [RubyPart::Parenthesis, RubyPart::Ruby(part), RubyPart::Parenthesis] =
            ruby_block.each_ref().map(|s| s.pen.ruby_part)
        else {
            return None;
        };

        log_once_state!(in &self.logset; ruby_under_unsupported);

        match part.position {
            RubyPosition::Alternate | RubyPosition::Over => (),
            RubyPosition::Under => {
                warn!(
                    self.log,
                    once(ruby_under_unsupported),
                    "`ruby-position: under`-style ruby text is not supported yet"
                );
                return None;
            }
        };

        _ = it.next().unwrap();
        let annotation = it.next().unwrap();
        let result = LineSegment {
            inner: convert_segment(
                base,
                base.pen,
                base.text.clone(),
                &window.segment_style,
                SegmentSpanKind::Normal,
            ),
            annotation: Some(convert_segment(
                annotation,
                // SRV3 ruby don't have their internal elements styled and both
                // the base and annotation just derive their style from the ruby's
                // parent inline-block which itself is styled from the base's pen
                base.pen,
                annotation.text.clone(),
                &window.segment_style,
                SegmentSpanKind::Normal,
            )),
        };
        _ = it.next().unwrap();

        Some(result)
    }

    fn extend_lines(&mut self, window: &mut Window, event: &Event) {
        let event_range = event.time..event.time + event.duration;
        let mut current_line = VisualLine {
            range: event_range.clone(),
            segments: Vec::new(),
        };

        let mut it = event.segments.iter();
        while let Some(segment) = it.next() {
            if segment.pen.ruby_part == RubyPart::Base {
                if let Some(result) = self.try_take_ruby(segment, &mut it, window) {
                    current_line.segments.push(result);
                    continue;
                }
            }

            let push_segment_span = |current_line: &mut VisualLine,
                                     text: std::rc::Rc<str>,
                                     kind: SegmentSpanKind| {
                current_line.segments.push(LineSegment {
                    inner: convert_segment(segment, segment.pen, text, &window.segment_style, kind),
                    annotation: None,
                });
            };

            // TODO: let chains make this a bit cleaner (MSRV 1.87)
            if segment.text.contains('<') && segment.text.contains('>') {
                if let Ok(interior_spans) = parse_segment_interior_xml(&segment.text) {
                    let mut prev_kind = SegmentSpanKind::Normal;
                    for (text, kind) in interior_spans.into_iter() {
                        let is_first_segment = std::ptr::eq(event.segments.as_ptr(), segment);

                        // Yeah, this happens for some reason.
                        // It appears to happen only to the first segment of a <p>.
                        // Doesn't matter whether the target window has pre-existing content.
                        // TODO: In Firefox, empty lines created here have a non-zero
                        //       height while in subrandr they are invisible.
                        if !current_line.segments.is_empty() && is_first_segment {
                            if prev_kind != kind {
                                // TODO: This trailing empty segment makes right padding
                                //       not show up in Firefox while in subrandr it's
                                //       inconsistent.
                                push_segment_span(
                                    &mut current_line,
                                    "".into(),
                                    SegmentSpanKind::Normal,
                                );
                            }
                            window.lines.push(current_line);
                            current_line = VisualLine {
                                range: event_range.clone(),
                                segments: Vec::new(),
                            };
                        }
                        push_segment_span(&mut current_line, text, kind);
                        prev_kind = kind;
                    }

                    continue;
                }
            }

            let mut last = 0;
            loop {
                let end = segment.text[last..]
                    .find('\n')
                    .map_or(segment.text.len(), |i| last + i);

                let text = &segment.text[last..end];
                push_segment_span(&mut current_line, text.into(), SegmentSpanKind::Normal);

                if end == segment.text.len() {
                    break;
                }

                window.lines.push(current_line);
                current_line = VisualLine {
                    range: event_range.clone(),
                    segments: Vec::new(),
                };
                last = end + 1;
            }
        }

        window.lines.push(current_line);
    }
}

pub fn convert(
    log: &LogContext,
    mut parser: BodyParser,
    lang: Option<&LanguageIdentifier>,
) -> Result<Subtitles, parse::Error> {
    let mut result = Subtitles {
        windows: Vec::new(),
    };
    let mut window_builder = WindowBuilder {
        log,
        base_style: {
            let mut style =
                pen_to_size_independent_style(&Pen::DEFAULT, true, ComputedStyle::DEFAULT);
            if let Some(lang) = lang {
                if LocaleDirectionality::new_common().is_right_to_left(lang) {
                    *style.make_direction_mut() = Direction::Rtl;
                }
            }
            style
        },
        logset: LogOnceSet::new(),
    };

    let mut wname_to_index = HashMap::new();
    while let Some(element) = parser.read_next(log)? {
        match element {
            parse::BodyElement::Window(id, window) => {
                wname_to_index.insert(id, result.windows.len());
                result.windows.push(window_builder.create_window(
                    convert_coordinate(window.position.x as f32),
                    convert_coordinate(window.position.y as f32),
                    window.time,
                    window.duration,
                    window.position.point,
                    *window.style,
                ));
            }
            parse::BodyElement::Event(event) => {
                // YouTube's player seems to skip these segments (which appear in auto-generated subs sometimes).
                // Don't know what the exact rule is but this at least fixes auto-generated subs.
                if event.segments.iter().all(|segment| {
                    segment
                        .text
                        .bytes()
                        .all(|byte| matches!(byte, b'\r' | b'\n'))
                }) {
                    continue;
                }

                if let Some(&widx) = event
                    .window_id
                    .as_ref()
                    .and_then(|wname| wname_to_index.get(&**wname))
                {
                    window_builder.extend_lines(&mut result.windows[widx], &event);
                } else {
                    let mut window = window_builder.create_window(
                        convert_coordinate(event.window_position.x as f32),
                        convert_coordinate(event.window_position.y as f32),
                        event.time,
                        event.duration,
                        event.window_position.point,
                        *event.window_style,
                    );
                    window_builder.extend_lines(&mut window, &event);
                    result.windows.push(window);
                }
            }
        }
    }

    Ok(result)
}

impl Subtitles {
    pub fn iter(&self) -> SubtitleIterator<'_> {
        SubtitleIterator {
            windows: self.windows.iter(),
            lines: [].iter(),
        }
    }
}

pub struct SubtitleIterator<'a> {
    windows: std::slice::Iter<'a, Window>,
    lines: std::slice::Iter<'a, VisualLine>,
}

impl<'a> Iterator for SubtitleIterator<'a> {
    // TODO: I now understand what `impl_trait_in_assoc_type` is useful for.
    //       `type_alias_impl_trait` would allow getting rid of this struct entirely.
    type Item = &'a VisualLine;

    fn next(&mut self) -> Option<Self::Item> {
        loop {
            let Some(line) = self.lines.next() else {
                match self.windows.next() {
                    Some(w) => {
                        self.lines = w.lines.iter();
                        continue;
                    }
                    None => {
                        return None;
                    }
                }
            };

            return Some(line);
        }
    }
}

impl SubtitleEvent for VisualLine {
    fn time_range(&self) -> Range<u32> {
        self.range.clone()
    }

    fn text(&self, output: &mut String) {
        for segment in &self.segments {
            output.push_str(&segment.inner.text);
            if let Some(annotation) = &segment.annotation {
                output.push('(');
                output.push_str(&annotation.text);
                output.push(')');
            }
        }
    }
}

pub(crate) struct Layouter {
    subtitles: Rc<Subtitles>,
}

impl Layouter {
    pub fn new(subtitles: Rc<Subtitles>) -> Self {
        Self { subtitles }
    }

    pub fn subtitles(&self) -> &Rc<Subtitles> {
        &self.subtitles
    }

    pub fn layout(&mut self, pass: &mut FrameLayoutPass) -> Result<(), InlineLayoutError> {
        for window in &self.subtitles.windows {
            if !pass.add_event_range(window.range.clone()) {
                continue;
            }

            if let Some((pos, block)) = window.layout(pass)? {
                pass.emit_fragment(pos, block);
            }
        }
        Ok(())
    }
}
