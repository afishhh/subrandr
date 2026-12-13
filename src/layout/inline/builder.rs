use crate::{
    layout::{block::BlockContainer, inline::InlineParagraph},
    style::ComputedStyle,
};

use super::{
    InlineBlock, InlineContent, InlineItem, InlineSpan, InlineSpanKind, InlineText,
    OBJECT_REPLACEMENT_CHARACTER,
};

mod white_space_collapse;
use white_space_collapse::*;

pub struct InlineContentBuilder {
    result_paragraphs: Vec<InlineParagraph>,

    text_runs: Vec<String>,
    // NOTE: This item list is a bit special and may contain `Text` items
    //       with an empty `content_range`. Those are treated as "tombstones"
    //       for deleted (collapsed) text items and get removed when finalizing
    //       into an `InlineContent`.
    items: Vec<InlineItem>,
    root_style: ComputedStyle,

    text_item_stack: Vec<TextStackItem>,
    n_dead_items: usize,

    current_collapse_state: CollapseState,
    /// Number of queued bytes of text not currently commited to a `TextItem`.
    buffered_item_text_length: usize,
    /// Whether a paragraph break is currently queued.
    ///
    /// If `true`, adding any content into a span or attempting another
    /// paragraph break will commit this paragraph break and start a new
    /// paragraph.
    queued_paragraph_break: bool,
}

impl InlineItem {
    fn is_tombstone(&self) -> bool {
        matches!(self, InlineItem::Text(InlineText { content_length: 0 }))
    }
}

struct TextStackItem {
    item_index: usize,
    run_index: usize,
    content_start: usize,
}

impl InlineContentBuilder {
    pub fn new(root_style: ComputedStyle) -> Self {
        Self {
            result_paragraphs: Vec::new(),
            text_runs: Vec::new(),
            items: Vec::new(),
            root_style,
            text_item_stack: Vec::new(),
            n_dead_items: 0,
            current_collapse_state: CollapseState::INITIAL,
            buffered_item_text_length: 0,
            queued_paragraph_break: false,
        }
    }

    pub fn set_root_style(&mut self, style: ComputedStyle) {
        self.root_style = style;
    }

    pub fn root(&mut self) -> InlineSpanBuilder<'_> {
        if self.text_runs.is_empty() {
            self.text_runs.push(String::new());
        }

        let style = self.root_style.clone();
        InlineSpanBuilder {
            parent: self,
            frame: InlineSpanFrame {
                prev: None,
                style,
                run_index: 0,
                run_text_item_stack_start: 0,
                saved_parent_collapse_state: None,
                paragraph_breaks_allowed: true,
            },
        }
    }

    fn pop_bytes_from_last_text_item(&mut self, count: usize) {
        let stack_item = self
            .text_item_stack
            .last()
            .expect("caller should ensure there is an item on the text item stack");
        let item = match self.items.get_mut(stack_item.item_index) {
            Some(InlineItem::Text(text)) => text,
            _ => unreachable!("Invalid item reference in text_item_stack"),
        };
        assert!(count <= item.content_length);

        let run_text = &mut self.text_runs[stack_item.run_index];
        let content_end = stack_item.content_start + item.content_length;
        run_text.drain(content_end - count..content_end);

        item.content_length -= count;
        if item.content_length == 0 {
            self.n_dead_items += 1;
            self.text_item_stack.pop();
        }
    }

    fn pop_text_byte(&mut self, buffered_run_index: usize) {
        if let Some(new) = self.buffered_item_text_length.checked_sub(1) {
            self.buffered_item_text_length = new;
            self.text_runs[buffered_run_index].pop();
        } else {
            self.pop_bytes_from_last_text_item(1);
        }
    }

    fn finish_run(&mut self, buffered_run_index: usize, text_stack_start: usize) {
        let action = self.current_collapse_state.finish();
        if let Some(PopByteAction) = action {
            self.pop_text_byte(buffered_run_index);
        }
        self.text_item_stack.truncate(text_stack_start);
    }

    fn commit_paragraph(&mut self) {
        self.finish_run(0, 0);

        self.result_paragraphs.push(InlineParagraph {
            text_runs: self.text_runs.drain(..).map(|s| s.into()).collect(),
            items: {
                let mut result = Vec::with_capacity(self.items.len() - self.n_dead_items);
                result.extend(self.items.drain(..).filter(|x| !x.is_tombstone()));
                debug_assert_eq!(result.len(), result.capacity());
                self.n_dead_items = 0;
                result.into_boxed_slice()
            },
        });
        self.text_runs.push(String::new());
    }

    pub fn finish(&mut self) -> InlineContent {
        self.commit_paragraph();

        InlineContent {
            paragraphs: self.result_paragraphs.drain(..).collect(),
            root_style: std::mem::take(&mut self.root_style),
        }
    }
}

struct InlineSpanFrame<'a> {
    prev: Option<&'a InlineSpanFrame<'a>>,
    style: ComputedStyle,
    run_index: usize,
    run_text_item_stack_start: usize,

    /// Whether this builder can push new paragraphs.
    ///
    /// `false` for builders that are descendants of a ruby container.
    paragraph_breaks_allowed: bool,

    /// Saved collapsing state of the parent span.
    /// If this is `Some`, then this builder owns the current collapsing span
    /// (in [`InlineContentBuilder::current_collapse_state`]) and is responsible for
    /// finalizing it.
    saved_parent_collapse_state: Option<CollapseState>,
}

pub struct InlineSpanBuilder<'a> {
    parent: &'a mut InlineContentBuilder,
    frame: InlineSpanFrame<'a>,
}

impl<'a> InlineSpanBuilder<'a> {
    fn push_child(&mut self, item: InlineItem) {
        self.parent.items.push(item);
    }

    pub fn current_run_text(&self) -> &str {
        &self.parent.text_runs[self.frame.run_index]
    }

    pub(crate) fn style(&self) -> &ComputedStyle {
        &self.frame.style
    }

    pub fn push_text(&mut self, mut text: &str) {
        let wsc = self.style().white_space_collapse();
        while !text.is_empty() {
            let (consumed, action) = self.parent.current_collapse_state.feed(wsc, text);
            self.do_collapse_action(action);
            text = &text[consumed..];
        }
    }

    #[expect(dead_code)]
    pub fn push_break(&mut self) {
        self.frame.commit_paragraph_break_if_pending(self.parent);
        let action = self.parent.current_collapse_state.feed_forced_break();
        self.do_collapse_action(action);
    }

    fn do_collapse_action(&mut self, action: CollapseAction<'_>) {
        if !matches!(action, CollapseAction::Skip) {
            self.frame.commit_paragraph_break_if_pending(self.parent);
        }

        match action {
            CollapseAction::PushText(text) => {
                self.parent.text_runs[self.frame.run_index].push_str(text);
                self.parent.buffered_item_text_length += text.len();
            }
            CollapseAction::PushBreak => {
                self.flush_text();
                self.parent.queued_paragraph_break = true;
            }
            CollapseAction::PopByte => self.parent.pop_text_byte(self.frame.run_index),
            CollapseAction::Skip => (),
        }
    }

    fn flush_text(&mut self) {
        if self.parent.buffered_item_text_length > 0 {
            let run_end = self.parent.text_runs[self.frame.run_index].len();
            self.parent.text_item_stack.push(TextStackItem {
                item_index: self.parent.items.len(),
                run_index: self.frame.run_index,
                content_start: run_end - self.parent.buffered_item_text_length,
            });
            self.push_child(InlineItem::Text(InlineText {
                content_length: self.parent.buffered_item_text_length,
            }));
            self.parent.buffered_item_text_length = 0;
        }
    }
}

impl<'a> InlineSpanFrame<'a> {
    fn is_root(&self) -> bool {
        self.prev.is_none()
    }

    fn walk_frames(&self, mut on_frame: impl FnMut(&InlineSpanFrame)) {
        let mut current = self;
        loop {
            on_frame(current);

            current = match current.prev {
                Some(prev) => prev,
                None => break,
            };
        }
    }

    fn commit_paragraph_break_if_pending(&self, builder: &mut InlineContentBuilder) {
        if std::mem::take(&mut builder.queued_paragraph_break) {
            assert_eq!(builder.buffered_item_text_length, 0);
            // Paragraph breaks are only allowed in the root collapsing run.
            assert_eq!(self.run_text_item_stack_start, 0);
            assert!(self.saved_parent_collapse_state.is_none());
            // And the root text run.
            assert_eq!(self.run_index, 0);

            builder.commit_paragraph();

            self.walk_frames(|frame| {
                if frame.is_root() {
                    return;
                }

                assert!(frame.saved_parent_collapse_state.is_none());

                builder.items.push(InlineItem::Span(InlineSpan {
                    style: frame.style.clone(),
                    kind: InlineSpanKind::Span { has_start: false },
                }));
            });
            builder.items.reverse();

            assert!(builder.text_item_stack.is_empty());
        }
    }
}

impl<'a> InlineSpanBuilder<'a> {
    fn push_object_replacement(&mut self) {
        self.flush_text();
        self.frame.commit_paragraph_break_if_pending(self.parent);

        let run = &mut self.parent.text_runs[self.frame.run_index];
        run.push(OBJECT_REPLACEMENT_CHARACTER);
    }

    fn push_run(&mut self) -> usize {
        let idx = self.parent.text_runs.len();
        self.parent.text_runs.push(String::new());
        idx
    }

    fn push_span_with(
        &mut self,
        style: ComputedStyle,
        kind: InlineSpanKind,
        run_index: usize,
        collapse_isolate: bool,
    ) -> InlineSpanBuilder<'_> {
        self.frame.commit_paragraph_break_if_pending(self.parent);

        debug_assert_eq!(self.parent.buffered_item_text_length, 0);
        let paragraph_breaks_allowed =
            self.frame.paragraph_breaks_allowed && matches!(kind, InlineSpanKind::Span { .. });
        self.push_child(InlineItem::Span(InlineSpan {
            style: style.clone(),
            kind,
        }));

        InlineSpanBuilder {
            frame: InlineSpanFrame {
                prev: Some(&self.frame),
                run_index,
                style,
                run_text_item_stack_start: if !collapse_isolate {
                    self.frame.run_text_item_stack_start
                } else {
                    self.parent.text_item_stack.len()
                },
                saved_parent_collapse_state: if collapse_isolate {
                    Some(std::mem::take(&mut self.parent.current_collapse_state))
                } else {
                    None
                },
                paragraph_breaks_allowed,
            },
            parent: self.parent,
        }
    }

    pub fn push_span(&mut self, style: ComputedStyle) -> InlineSpanBuilder<'_> {
        self.flush_text();
        self.push_span_with(
            style,
            InlineSpanKind::Span { has_start: true },
            self.frame.run_index,
            false,
        )
    }

    pub fn push_ruby(&mut self, style: ComputedStyle) -> InlineRubyBuilder<'_> {
        self.push_object_replacement();
        InlineRubyBuilder {
            span: self.push_span_with(style, InlineSpanKind::Ruby, self.frame.run_index, false),
            last_was_base: false,
        }
    }

    pub fn push_inline_block(&mut self, block: BlockContainer) {
        self.push_object_replacement();
        self.push_child(InlineItem::Block(InlineBlock {
            block: Box::new(block),
        }));
        self.parent.current_collapse_state.feed_atomic_inline();
    }
}

impl<'a> std::fmt::Write for InlineSpanBuilder<'a> {
    fn write_str(&mut self, s: &str) -> std::fmt::Result {
        self.push_text(s);
        Ok(())
    }
}

impl<'a> Drop for InlineSpanBuilder<'a> {
    fn drop(&mut self) {
        self.flush_text();

        if let Some(parent_collapse_state) = self.frame.saved_parent_collapse_state.take() {
            self.parent
                .finish_run(self.frame.run_index, self.frame.run_text_item_stack_start);
            self.parent.current_collapse_state = parent_collapse_state;
        }
        if !self.frame.is_root() {
            self.parent.items.push(InlineItem::SpanEnd);
        }
    }
}

pub struct InlineRubyBuilder<'a> {
    span: InlineSpanBuilder<'a>,
    last_was_base: bool,
}

impl<'a> InlineRubyBuilder<'a> {
    fn push(&mut self, style: ComputedStyle, annotation: bool) -> InlineSpanBuilder<'_> {
        if self.last_was_base != annotation {
            _ = self.push(ComputedStyle::DEFAULT, !annotation);
        }
        self.last_was_base = !annotation;

        self.span.flush_text();
        let run_index = self.span.push_run();
        self.span.push_span_with(
            style,
            InlineSpanKind::RubyInternal { run_index },
            run_index,
            annotation,
        )
    }

    pub fn push_base(&mut self, style: ComputedStyle) -> InlineSpanBuilder<'_> {
        self.push(style, false)
    }

    pub fn push_annotation(&mut self, style: ComputedStyle) -> InlineSpanBuilder<'_> {
        self.push(style, true)
    }
}

/// Documentation for white space collapsing implementation.
///
/// This doc comment documents white space collapsing because leaving it undocumented seemed
/// unwise (and doc comments are objectively better than normal comments for this).
///
/// # White space collapsing
///
/// White space collapsing is handled by [`InlineContentBuilder`] in an on-line fashion
/// so that the resulting [`InlineContent`] contains the already-collapsed strings.
///
/// Collapsing logic itself is implemented in the [`white_space_collapse`]
/// module as a [`CollapseState`] state machine. It can be fed input in the
/// form of text or  markers for atomic inlines or forced breaks and it returns
/// [`CollapseAction`]s.  [`CollapseAction`]s tell the user to append text,
/// remove some previously  returned text, push a paragraph break, etc.
/// The state machine also needs to be called into when the collapsing run ends.
///
/// Each collapsing run has its own [`CollapseState`]. The main [`InlineContentBuilder`]
/// only keeps track of the current collapse state. Spans that create a new
/// collapsing run save the parent state and store a new state into the main builder.
///
/// Note that *collapsing runs* do not map 1-1 to [`text_runs`]. This is because ruby
/// bases live in isolated *text runs* but **are not** separately isolated *collapsing runs*
/// (i.e. they collapse with their surrounding text).<br>
/// I don't have a spec reference for this but browsers do it like this
/// (though Chromium refuses to if the base has an annotation... yeah).
///
/// What items are part of the current *collapsing run* is tracked by [`InlineContentBuilder::text_item_stack`],
/// specifically:
/// 1. Each span builder keeps track of where in the stack the actual stack for its
///    particular collapsing run starts (when pushing an isolated builder this is
///    set to the top of the stack).
/// 2. The operations above only operate on items above this start point to prevent
///    interfering with other collapsing runs. After the collapsing run is finished the
///    the stack is truncated back to this point so the parent builder may start using it again.
/// 3. This stack contains [`TextStackItem`]s which, along with their associated text item,
///    store some information only needed during collapsing so it doesn't have to be stored in
///    [`InlineText`] and can instead be thrown away immediately once unnecessary.
///
/// ### Tombstones
///
/// Since the above process may end up effectively removing some text items, we introduce
/// a "tombstone" mechanism where text items whose [`content_length`] is zero are treated
/// as "tombstones". These are removed from the final item array when finalizing the
/// builder.
///
/// To ensure we know how many live items to allocate space for when finalizing, the number
/// of dead items is tracked in [`n_dead_items`] and `debug_assert!`ed to be correct later.
/// The above collapsing steps handle this by only ever removing bytes via
/// [`InlineContentBuilder::pop_bytes_from_last_text_item`] which takes care of this bookkeeping.
///
/// [`text_runs`]: InlineContentBuilder::text_runs
/// [`n_dead_items`]: InlineContentBuilder::n_dead_items
/// [`content_length`]: InlineText::content_length
#[cfg(doc)]
struct WhiteSpaceCollapseInternalDoc;
