use rasterize::{
    color::BGRA8,
    scene::{Point2S, Rotation, SceneContentBuilder, SceneFilter},
    Rasterizer,
};
use thiserror::Error;
use util::math::{I26Dot6, NumericFrom, NumericInto, Point2, Rect2, Vec2};

use crate::{
    layout::{
        block::{BlockContainerFragment, BlockContainerFragmentContent},
        inline::{Baseline, InlineContentFragment, InlineItemFragment, RubyFragment, TextFragment},
        Axis, FixedL, FragmentBox, Point2L, Vec2L, Vec2W, Vec2WritingModeExt as _,
    },
    style::{
        computed::{ToPhysicalPixels, WritingMode},
        ComputedStyle,
    },
    text::{self, FontMetrics, GlyphCache},
};

mod decoration;
use decoration::*;

pub struct DisplayPass<'r> {
    pub output: SceneContentBuilder<'r>,
    dpi: u32,
    glyph_cache: &'r GlyphCache,
    rasterizer: &'r mut dyn Rasterizer,
    decoration_tracker: DecorationTracker,
}

#[derive(Debug, Error)]
pub enum DisplayError {
    #[error("Failed to display glyph {which}")]
    Glyph {
        which: String,
        source: text::GlyphDisplayError,
    },
}

struct DisplayContext<'c> {
    dpi: u32,
    glyph_cache: &'c GlyphCache,
    rasterizer: &'c mut dyn Rasterizer,
    decoration_ctx: DecorationContext<'c>,
}

// This is a bit funny but seems like the best way to round with transforms.
// It can be adapted to matrix math easily and makes sense as long a transform
// doesn't mix axes. In the case that a transform does mix axes then rounding
// makes little sense and we should just skip it.
fn round_offset_in_with(
    output: &SceneContentBuilder,
    value: f32,
    axis: Axis,
    round: impl Fn(f32) -> f32,
) -> f32 {
    let point = match axis {
        Axis::X => Vec2::new(value, 0.0),
        Axis::Y => Vec2::new(0.0, value),
    };
    let transform = output.current_transform();
    let transformed_point = transform.linear * point + transform.translation;
    let rounded_transformed_point =
        Vec2::new(round(transformed_point.x), round(transformed_point.y));

    let rounded_point = transform
        .linear
        .apply_inverse(rounded_transformed_point - transform.translation);
    match axis {
        Axis::X => rounded_point.x,
        Axis::Y => rounded_point.y,
    }
}

fn round_offset_in(output: &SceneContentBuilder, value: f32, axis: Axis) -> f32 {
    round_offset_in_with(output, value, axis, f32::round)
}

fn floor_offset_in(output: &SceneContentBuilder, value: f32, axis: Axis) -> f32 {
    round_offset_in_with(output, value, axis, f32::floor)
}

fn round_block_in(
    output: &SceneContentBuilder,
    mut value: Point2S,
    writing_mode: WritingMode,
) -> Point2S {
    let block_offset = value.block_mut(writing_mode);
    *block_offset = round_offset_in(output, *block_offset, Axis::block(writing_mode));
    value
}

impl<'r> DisplayPass<'r> {
    pub fn new(
        output: SceneContentBuilder<'r>,
        dpi: u32,
        glyph_cache: &'r GlyphCache,
        rasterizer: &'r mut dyn Rasterizer,
    ) -> Self {
        Self {
            output,
            dpi,
            glyph_cache,
            rasterizer,
            decoration_tracker: DecorationTracker::new(),
        }
    }

    fn root_ctx(&mut self, pos: Point2L) -> (SceneContentBuilder<'_>, DisplayContext<'_>) {
        (
            self.output.with_translation(pos.cast().to_vec()),
            DisplayContext {
                dpi: self.dpi,
                glyph_cache: self.glyph_cache,
                rasterizer: self.rasterizer,
                decoration_ctx: self.decoration_tracker.root(),
            },
        )
    }

    pub fn display_inline_content_fragment(
        &mut self,
        pos: Point2L,
        fragment: &InlineContentFragment,
    ) -> Result<(), DisplayError> {
        let (output, mut ctx) = self.root_ctx(pos);
        ctx.display_inline_content_fragment(output, fragment)
    }

    pub fn display_block_container_fragment(
        &mut self,
        pos: Point2L,
        fragment: &BlockContainerFragment,
    ) -> Result<(), DisplayError> {
        let (output, mut ctx) = self.root_ctx(pos);
        ctx.display_block_container_fragment(output, fragment)
    }
}

impl DisplayContext<'_> {
    fn enter_box(
        &mut self,
        style: &ComputedStyle,
        font_metrics_if_inline: Option<(&FontMetrics, WritingMode)>,
    ) -> DisplayContext<'_> {
        DisplayContext {
            dpi: self.dpi,
            glyph_cache: self.glyph_cache,
            rasterizer: self.rasterizer,
            decoration_ctx: self
                .decoration_ctx
                .push_decorations(style, font_metrics_if_inline),
        }
    }

    fn suspend_decorations(&mut self) -> DisplayContext<'_> {
        DisplayContext {
            dpi: self.dpi,
            glyph_cache: self.glyph_cache,
            rasterizer: self.rasterizer,
            decoration_ctx: self.decoration_ctx.suspend_active(),
        }
    }

    /// Should only be called on [transformable elements].
    ///
    /// [transformable elements]: (https://drafts.csswg.org/css-transforms-1/#transformable-element)
    fn enter_transformable_box(
        output: &mut SceneContentBuilder,
        fbox: &FragmentBox,
        style: &ComputedStyle,
        dpi: u32,
    ) {
        output.apply_translation(fbox.border_box().min.cast().to_vec());

        if let Some(transform) = style.transform() {
            let transform = transform.to_physical_pixels(dpi);
            if !transform.is_approximately_identity() {
                let origin = fbox.border_box().size() / FixedL::new(2);
                output.apply_translation(origin.cast());
                output.apply_transform(transform);
                output.apply_translation(-origin.cast());
            }
        }

        output.apply_translation(-fbox.border_box().min.cast().to_vec());

        Self::display_background(output, style, fbox);

        output.apply_translation(fbox.content_offset().cast());
    }
}

impl DisplayContext<'_> {
    fn push_text(
        &mut self,
        mut output: SceneContentBuilder,
        fragment: &TextFragment,
        shadow: Option<I26Dot6>,
        color: BGRA8,
    ) -> Result<(), DisplayError> {
        let scene_filter = shadow.map(|blur_radius| SceneFilter::ExtractAlpha {
            blur_stddev: blur_radius,
        });

        for (font, glyph) in fragment.glyphs.iter_glyphs_visual() {
            let font_metrics = font.metrics();
            let glyph_transform = fragment.glyph_transform();
            let mut offset = glyph_transform * Vec2L::new(glyph.x_offset, -glyph.y_offset);
            let advance = glyph_transform * Vec2L::new(glyph.x_advance, -glyph.y_advance);

            // HarfBuzz gives us glyphs aligned on the appropriate baseline for the passed
            // direction. The baseline we want to align on does not always match the above
            // so we need to re-align the glyphs in those cases.
            // TODO: This may give suboptimal results when the baselines are synthetic if
            //       our calculations don't match HarfBuzz.
            let glyph_baseline = if !fragment.is_typographic_mode_vertical() {
                Baseline::Alphabetic
            } else {
                Baseline::Central
            };
            let dominant_baseline = fragment.align_to;
            if glyph_baseline != dominant_baseline {
                let vertical = fragment.is_typographic_mode_vertical();
                let correction = dominant_baseline.metrics(font_metrics, vertical).ascender
                    - glyph_baseline.metrics(font_metrics, vertical).ascender;
                if fragment.is_vertical() {
                    offset.x += correction;
                } else {
                    offset.y += correction;
                }
            }

            output.with_translation(offset.cast()).try_subscene(
                scene_filter,
                color,
                |mut transform| {
                    let rotation_swaps_axes = match transform.linear.rotation {
                        Rotation::None | Rotation::FlipXY => false,
                        Rotation::Clockwise90 | Rotation::CounterClockwise90 => true,
                    };
                    let (offset_value, offset_axis_is_y) =
                        if fragment.is_vertical() ^ rotation_swaps_axes {
                            (transform.translation.y, true)
                        } else {
                            (transform.translation.x, false)
                        };

                    transform.linear.rotation = glyph_transform * transform.linear.rotation;

                    font.glyph_subscene(
                        self.glyph_cache,
                        glyph.index,
                        offset_value,
                        offset_axis_is_y,
                        transform.linear,
                        self.rasterizer,
                    )
                    .map(|x| x.0.clone())
                    .map_err(|err| DisplayError::Glyph {
                        which: format!("{} of {font:?}", glyph.index),
                        source: err,
                    })
                },
            )?;

            output.apply_translation(advance.cast());
        }

        Ok(())
    }

    fn display_line_decoration(
        output: &mut SceneContentBuilder,
        inline_start: f32,
        inline_end: f32,
        baseline_pos: f32,
        decoration: &ActiveDecoration,
        writing_mode: WritingMode,
    ) {
        let decoration_block_offset = baseline_pos + f32::numeric_from(decoration.baseline_offset);
        let min = Vec2W::new(decoration_block_offset, inline_start)
            .to_physical(writing_mode)
            .to_point();
        let max = Vec2W::new(
            decoration_block_offset + f32::numeric_from(decoration.thickness),
            inline_end,
        )
        .to_physical(writing_mode)
        .to_point();

        output.filled_rect(Rect2::new(min, max), decoration.color);
    }

    fn display_text(
        &mut self,
        output: &mut SceneContentBuilder,
        pos: Point2S,
        baseline_off: f32,
        fragment: &TextFragment,
        writing_mode: WritingMode,
    ) -> Result<(), DisplayError> {
        // TODO: This should also draw an offset underline I think and possibly strike through?
        for shadow in fragment.style.text_shadows().iter().rev() {
            let color = shadow.color.to_used(&fragment.style);
            if color.a > 0 {
                let blur_radius = shadow.blur_radius.to_physical_pixels(self.dpi);
                let stddev = if blur_radius > I26Dot6::from_quotient(1, 16) {
                    // https://drafts.csswg.org/css-backgrounds-3/#shadow-blur
                    // A non-zero blur radius indicates that the resulting shadow should be blurred,
                    // ... by applying to the shadow a Gaussian blur with a standard deviation
                    // equal to half the blur radius.
                    blur_radius / 2
                } else {
                    FixedL::ZERO
                };

                let shadow_pos = round_block_in(
                    output,
                    pos + shadow.offset.to_physical_pixels(self.dpi).cast::<f32>(),
                    writing_mode,
                )
                .to_vec();
                self.push_text(
                    output.with_translation(shadow_pos),
                    fragment,
                    Some(stddev),
                    color,
                )?;
            }
        }

        let text_inline_start = pos.inline(writing_mode);
        let text_inline_end = text_inline_start + f32::numeric_from(fragment.inline_size);

        // Decorations are drawn in the order specified by https://drafts.csswg.org/css-text-decor/#painting-order
        for decoration in self
            .decoration_ctx
            .active_decorations()
            .iter()
            .filter(|x| matches!(x.kind, DecorationKind::Underline))
        {
            Self::display_line_decoration(
                output,
                text_inline_start,
                text_inline_end,
                baseline_off,
                decoration,
                writing_mode,
            );
        }

        let color = fragment.style.color();
        if color.a > 0 {
            self.push_text(output.with_translation(pos.to_vec()), fragment, None, color)?;
        }

        for decoration in self
            .decoration_ctx
            .active_decorations()
            .iter()
            .filter(|x| matches!(x.kind, DecorationKind::LineThrough))
        {
            Self::display_line_decoration(
                output,
                text_inline_start,
                text_inline_end,
                baseline_off,
                decoration,
                writing_mode,
            );
        }

        Ok(())
    }

    fn display_background_at(
        output: &mut SceneContentBuilder,
        pos: Point2L,
        style: &ComputedStyle,
        fragment_box: &FragmentBox,
    ) {
        let background = style.background_color().to_used(style);
        if style.visibility().is_visible() && background.a > 0 {
            // This seems like reasonable rounding for inline backgrounds because:
            // 1. Adjacent backgrounds will not overlap or have gaps unless they are less than 1 pixel wide.
            // 2. It rounds the background box to whole integers avoiding conflation artifacts.
            // Not sure what browsers do here though maybe that's worthwhile to investigate.
            let rect = fragment_box.padding_box().translate(pos.to_vec());
            let round_point = |p: Point2S| {
                // TODO: Now that we support writing modes the distinction for x/y no longer makes
                //       sense in vertical ones. Maybe just round both coordinates...?
                //       Also would make it consistent when rotated.
                Point2::new(
                    floor_offset_in(output, p.x, Axis::X),
                    round_offset_in(output, p.y, Axis::Y),
                )
            };
            output.filled_rect(rect.cast().map(round_point), background);
        }
    }

    fn display_background(
        output: &mut SceneContentBuilder,
        style: &ComputedStyle,
        fragment_box: &FragmentBox,
    ) {
        Self::display_background_at(output, Point2L::ZERO, style, fragment_box);
    }

    fn display_ruby_fragment(
        &mut self,
        output: &mut SceneContentBuilder,
        pos: Point2L,
        baseline_pos: f32,
        fragment: &RubyFragment,
        writing_mode: WritingMode,
    ) -> Result<(), DisplayError> {
        let content_pos = pos + fragment.fbox.content_offset();
        let mut last_inline = pos.inline(writing_mode);
        for &(base_offset, ref base, annotation_offset, ref annotation) in &fragment.content {
            {
                let base_pos = content_pos + base_offset;
                Self::display_background_at(output, base_pos, &base.style, &base.fbox);
                // Careful spec reading suggests ruby containers only *propagate* decorations:
                // https://drafts.csswg.org/css-text-decor/#line-decoration
                let mut ruby_scope = self.enter_box(&fragment.style, None);
                let mut base_scope = ruby_scope.enter_box(
                    &base.style,
                    Some((base.primary_font.metrics(), writing_mode)),
                );

                if base.style.visibility().is_visible() {
                    let initial_base_padding_end = base_pos.inline(writing_mode)
                        + base
                            .children
                            .first()
                            .map_or(FixedL::ZERO, |x| x.0.inline(writing_mode));
                    for decoration in base_scope.decoration_ctx.active_decorations() {
                        Self::display_line_decoration(
                            output,
                            last_inline.numeric_into(),
                            initial_base_padding_end.numeric_into(),
                            baseline_pos,
                            decoration,
                            writing_mode,
                        );
                    }
                }

                for &(base_item_offset, ref base_item) in &base.children {
                    base_scope.display_inline_item_fragment(
                        output,
                        base_pos + base.fbox.content_offset() + base_item_offset,
                        baseline_pos,
                        base_item,
                        writing_mode,
                    )?;
                }

                let base_inline_end =
                    base_pos.inline(writing_mode) + base.fbox.inline_size(writing_mode);
                if base.style.visibility().is_visible() {
                    let final_base_padding_end = base_pos.inline(writing_mode)
                        + base
                            .children
                            .last()
                            .map_or(FixedL::ZERO, |x| x.0.inline(writing_mode));
                    for decoration in base_scope.decoration_ctx.active_decorations() {
                        Self::display_line_decoration(
                            output,
                            final_base_padding_end.numeric_into(),
                            base_inline_end.numeric_into(),
                            baseline_pos,
                            decoration,
                            writing_mode,
                        );
                    }
                }

                last_inline = base_inline_end;
            }

            {
                let annotation_pos = pos + fragment.fbox.content_offset() + annotation_offset;
                let mut suspend_scope = self.suspend_decorations();
                let mut annotation_scope = suspend_scope.enter_box(
                    &annotation.style,
                    Some((annotation.primary_font.metrics(), writing_mode)),
                );
                Self::display_background_at(
                    output,
                    annotation_pos,
                    &annotation.style,
                    &annotation.fbox,
                );
                let annotation_content_offset = annotation_pos + annotation.fbox.content_offset();
                for &(annotation_item_offset, ref annotation_item) in &annotation.children {
                    annotation_scope.display_inline_item_fragment(
                        output,
                        annotation_content_offset + annotation_item_offset,
                        (annotation_content_offset.block(writing_mode)
                            + annotation.baseline_block_offset)
                            .numeric_into(),
                        annotation_item,
                        writing_mode,
                    )?;
                }
            }
        }

        Ok(())
    }

    fn display_inline_item_fragment(
        &mut self,
        output: &mut SceneContentBuilder,
        pos: Point2L,
        baseline_pos: f32,
        fragment: &InlineItemFragment,
        writing_mode: WritingMode,
    ) -> Result<(), DisplayError> {
        match fragment {
            InlineItemFragment::Span(span) => {
                Self::display_background_at(output, pos, &span.style, &span.fbox);

                let mut scope = self.enter_box(
                    &span.style,
                    Some((span.primary_font.metrics(), writing_mode)),
                );
                for &(offset, ref child) in &span.content {
                    let child_pos = pos + span.fbox.content_offset() + offset;
                    scope.display_inline_item_fragment(
                        output,
                        child_pos,
                        baseline_pos,
                        child,
                        writing_mode,
                    )?;
                }
            }
            InlineItemFragment::Text(text) => {
                if text.style.visibility().is_visible() {
                    self.display_text(
                        output,
                        round_block_in(output, pos.cast(), writing_mode),
                        baseline_pos,
                        text,
                        writing_mode,
                    )?;
                }
            }
            InlineItemFragment::Ruby(ruby) => {
                self.display_ruby_fragment(output, pos, baseline_pos, ruby, writing_mode)?
            }
            InlineItemFragment::Block(block) => self.display_block_container_fragment(
                output.with_translation(pos.cast().to_vec()),
                block,
            )?,
        }

        Ok(())
    }

    fn display_inline_content_fragment(
        &mut self,
        mut output: SceneContentBuilder,
        fragment: &InlineContentFragment,
    ) -> Result<(), DisplayError> {
        let writing_mode = fragment.style.writing_mode();
        let mut scope = self.enter_box(
            &fragment.style,
            Some((&fragment.primary_font_metrics, writing_mode)),
        );

        for &(offset, ref line) in &fragment.lines {
            let current = offset.to_point();
            let baseline_pos = round_offset_in(
                &output,
                (current.block(writing_mode) + line.dominant_baseline_offset).numeric_into(),
                Axis::block(writing_mode),
            );

            for &(offset, ref item) in &line.children {
                let current = current + offset;

                scope.display_inline_item_fragment(
                    &mut output,
                    current,
                    baseline_pos,
                    item,
                    writing_mode,
                )?
            }
        }

        Ok(())
    }

    fn display_block_container_fragment(
        &mut self,
        mut output: SceneContentBuilder<'_>,
        fragment: &BlockContainerFragment,
    ) -> Result<(), DisplayError> {
        Self::enter_transformable_box(&mut output, &fragment.fbox, &fragment.style, self.dpi);

        let mut scope = self.enter_box(&fragment.style, None);
        match &fragment.content {
            &BlockContainerFragmentContent::Inline(offset, ref inline) => {
                scope.display_inline_content_fragment(
                    output.with_translation(offset.cast()),
                    inline,
                )?;
            }
            BlockContainerFragmentContent::Block(children) => {
                for &(child_off, ref child) in children {
                    scope.display_block_container_fragment(
                        output.with_translation(child_off.cast()),
                        child,
                    )?;
                }
            }
        }

        Ok(())
    }
}
