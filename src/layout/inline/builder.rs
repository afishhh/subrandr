use crate::{layout::block::BlockContainer, style::ComputedStyle};

use super::{
    InlineBlock, InlineContent, InlineItem, InlineSpan, InlineSpanKind, InlineText,
    OBJECT_REPLACEMENT_CHARACTER,
};

mod white_space_collapse;
use white_space_collapse::*;

pub struct InlineContentBuilder {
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
    buffered_item_text_length: usize,
}

impl InlineItem {
    fn is_tombstone(&self) -> bool {
        matches!(self, Self::Text(InlineText { content_length: 0 }))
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
            text_runs: Vec::new(),
            items: Vec::new(),
            root_style,
            text_item_stack: Vec::new(),
            n_dead_items: 0,
            current_collapse_state: CollapseState::INITIAL,
            buffered_item_text_length: 0,
        }
    }

    pub fn set_root_style(&mut self, style: ComputedStyle) {
        self.root_style = style;
    }

    pub fn root(&mut self) -> InlineSpanBuilder<'_> {
        if self.text_runs.is_empty() {
            self.text_runs.push(String::new());
        }

        InlineSpanBuilder {
            parent: self,
            run_index: 0,
            span_index: usize::MAX,
            run_text_item_stack_start: 0,
            saved_parent_collapse_state: None,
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

    fn do_collapse_action(&mut self, buffered_run_index: usize, action: CollapseAction) {
        match action {
            CollapseAction::PushText(text) => {
                self.text_runs[buffered_run_index].push_str(text);
                self.buffered_item_text_length += text.len();
            }
            CollapseAction::PushBreak => {
                self.do_collapse_action(buffered_run_index, CollapseAction::PushText("\n"));
            }
            CollapseAction::PopByte => self.pop_text_byte(buffered_run_index),
            CollapseAction::Skip => (),
        }
    }

    fn finish_run(&mut self, buffered_run_index: usize, text_stack_start: usize) {
        let action = self.current_collapse_state.finish();
        self.do_collapse_action(buffered_run_index, action.into());
        self.text_item_stack.truncate(text_stack_start);
    }

    pub fn finish(&mut self) -> InlineContent {
        self.finish_run(0, 0);

        InlineContent {
            text_runs: self.text_runs.drain(..).map(|s| s.into()).collect(),
            items: {
                let mut result = Vec::with_capacity(self.items.len() - self.n_dead_items);
                result.extend(self.items.drain(..).filter(|x| !x.is_tombstone()));
                debug_assert_eq!(result.len(), result.capacity());
                result.into_boxed_slice()
            },
            root_style: std::mem::take(&mut self.root_style),
        }
    }
}

pub struct InlineSpanBuilder<'a> {
    parent: &'a mut InlineContentBuilder,
    run_index: usize,
    span_index: usize,
    run_text_item_stack_start: usize,
    saved_parent_collapse_state: Option<CollapseState>,
}

impl<'a> InlineSpanBuilder<'a> {
    fn push_child(&mut self, item: InlineItem) {
        self.parent.items.push(item);
    }

    pub fn current_run_text(&self) -> &str {
        &self.parent.text_runs[self.run_index]
    }

    pub(crate) fn style(&self) -> &ComputedStyle {
        match self.parent.items.get(self.span_index) {
            Some(InlineItem::Span(span)) => &span.style,
            Some(InlineItem::Text(_) | InlineItem::Block(_) | InlineItem::SpanEnd) => {
                unreachable!()
            }
            // This should only happen if the span index is `usize::MAX` in which case
            // we're the root span builder.
            None => &self.parent.root_style,
        }
    }

    pub fn push_text(&mut self, mut text: &str) {
        let wsc = self.style().white_space_collapse();
        while !text.is_empty() {
            let (consumed, action) = self.parent.current_collapse_state.feed(wsc, text);
            self.parent.do_collapse_action(self.run_index, action);
            text = &text[consumed..];
        }
    }

    fn flush_text(&mut self) {
        if self.parent.buffered_item_text_length > 0 {
            let run_end = self.parent.text_runs[self.run_index].len();
            self.parent.text_item_stack.push(TextStackItem {
                item_index: self.parent.items.len(),
                run_index: self.run_index,
                content_start: run_end - self.parent.buffered_item_text_length,
            });
            self.push_child(InlineItem::Text(InlineText {
                content_length: self.parent.buffered_item_text_length,
            }));
            self.parent.buffered_item_text_length = 0;
        }
    }

    fn push_object_replacement(&mut self) {
        self.flush_text();
        let run = &mut self.parent.text_runs[self.run_index];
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
        debug_assert_eq!(self.parent.buffered_item_text_length, 0);
        let span_index = self.parent.items.len();
        self.push_child(InlineItem::Span(InlineSpan { style, kind }));

        InlineSpanBuilder {
            run_index,
            span_index,
            run_text_item_stack_start: if !collapse_isolate {
                self.run_text_item_stack_start
            } else {
                self.parent.text_item_stack.len()
            },
            saved_parent_collapse_state: if collapse_isolate {
                Some(std::mem::take(&mut self.parent.current_collapse_state))
            } else {
                None
            },
            parent: self.parent,
        }
    }

    pub fn push_span(&mut self, style: ComputedStyle) -> InlineSpanBuilder<'_> {
        self.flush_text();
        self.push_span_with(style, InlineSpanKind::Span, self.run_index, false)
    }

    pub fn push_ruby(&mut self, style: ComputedStyle) -> InlineRubyBuilder<'_> {
        self.push_object_replacement();
        InlineRubyBuilder {
            span: self.push_span_with(style, InlineSpanKind::Ruby, self.run_index, false),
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

        if let Some(parent_collapse_state) = self.saved_parent_collapse_state.take() {
            self.parent
                .finish_run(self.run_index, self.run_text_item_stack_start);
            self.parent.current_collapse_state = parent_collapse_state;
        }

        if self.span_index != usize::MAX {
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
