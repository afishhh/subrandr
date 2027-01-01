use crate::style::computed::WhiteSpaceCollapse;

// TODO: Whitespace collapsing should ignore bidi formatting characters (see css-text-4 4.3.1).

#[derive(Debug, Clone)]
enum PrecedingSegmentBreak {
    Collapsible { transformed: bool },
    Preserved,
}

#[derive(Debug, Clone)]
pub struct CollapseState {
    has_start_of_inline: bool,
    segment_break: Option<PrecedingSegmentBreak>,
    had_collapsible_space: bool,
}

impl CollapseState {
    pub const INITIAL: Self = Self {
        has_start_of_inline: true,
        segment_break: None,
        had_collapsible_space: false,
    };

    const POST_OPAQUE_PRESERVED: Self = Self {
        has_start_of_inline: false,
        ..Self::INITIAL
    };

    const POST_PRESERVED_BREAK: Self = Self {
        segment_break: Some(PrecedingSegmentBreak::Preserved),
        ..Self::POST_OPAQUE_PRESERVED
    };
}

impl Default for CollapseState {
    fn default() -> Self {
        Self::INITIAL
    }
}

#[must_use]
#[derive(Debug, Clone, Copy)]
pub enum CollapseAction<'a> {
    PushText(&'a str),
    PushBreak,
    PopByte,
    Skip,
}

#[must_use]
#[derive(Debug, Clone, Copy)]
pub struct PopByteAction;

impl From<Option<PopByteAction>> for CollapseAction<'static> {
    fn from(value: Option<PopByteAction>) -> Self {
        match value {
            Some(PopByteAction) => CollapseAction::PopByte,
            None => CollapseAction::Skip,
        }
    }
}

impl CollapseState {
    pub fn feed<'a>(
        &mut self,
        wsc: WhiteSpaceCollapse,
        text: &'a str,
    ) -> (usize, CollapseAction<'a>) {
        if text.is_empty() {
            unreachable!("empty string passed to white space collapsing");
        }
        match wsc {
            // > If white-space-collapse is set to collapse or preserve-breaks, white space characters are considered collapsible and are processed by performing the following steps:
            WhiteSpaceCollapse::Collapse => self.feed_collapsible(text, true),
            WhiteSpaceCollapse::PreserveBreaks => self.feed_collapsible(text, false),
            WhiteSpaceCollapse::Preserve => self.feed_preserved(text),
        }
    }

    pub fn feed_forced_break(&mut self) -> CollapseAction<'static> {
        *self = Self::POST_PRESERVED_BREAK;
        CollapseAction::PushBreak
    }

    fn feed_preserved<'a>(&mut self, text: &'a str) -> (usize, CollapseAction<'a>) {
        let break_pos = text.find('\n').unwrap_or(text.len());
        if break_pos == 0 {
            return (1, CollapseAction::PushBreak);
        }

        self.feed_nonbreak_preserved(&text[..break_pos])
    }

    fn feed_nonbreak_preserved<'a>(&mut self, text: &'a str) -> (usize, CollapseAction<'a>) {
        assert!(!text.is_empty());

        *self = Self::POST_OPAQUE_PRESERVED;
        (text.len(), CollapseAction::PushText(text))
    }

    pub fn feed_atomic_inline(&mut self) {
        *self = Self::POST_OPAQUE_PRESERVED;
    }

    fn feed_collapsible<'a>(
        &mut self,
        text: &'a str,
        segment_breaks_are_collapsible: bool,
    ) -> (usize, CollapseAction<'a>) {
        let mut pos = text
            .bytes()
            .position(|b| matches!(b, b'\t' | b' ' | b'\n'))
            .unwrap_or(text.len());

        if pos != 0 {
            return self.feed_nonbreak_preserved(&text[..pos]);
        }

        while let Some(&byte) = text.as_bytes().get(pos) {
            match byte {
                // > 3. Every collapsible tab is converted to a collapsible space (U+0020).
                b' ' | b'\t' => {
                    let mut remove = false;

                    // > 4. Any collapsible space immediately following another collapsible space—​even one outside the boundary of the inline containing that space, provided both spaces are within the same inline formatting context—​is collapsed to have zero advance width. (It is invisible, but retains its soft wrap opportunity, if any.)
                    // NOTE: This has an edge case where a break opportunity must be preserved
                    //       even if we skip this case but we don't currently support suppressing
                    //       a break opportunity on a space so currently this isn't ever necessary
                    //       since the previous space will have a break opportunity.
                    if self.had_collapsible_space {
                        remove = true;
                    }

                    // > 1.2. Any sequence of collapsible spaces and tabs immediately following a segment break is removed.
                    if self.segment_break.is_some() {
                        remove = true;
                    }

                    if remove {
                        pos += 1;
                    } else {
                        self.had_collapsible_space = true;
                        return (pos + 1, CollapseAction::PushText(" "));
                    }
                }
                b'\n' => {
                    // > 1.1. Any sequence of collapsible spaces and tabs immediately preceding a segment break is removed.
                    // Tabs have already been replaced with spaces by this point so
                    // only spaces (of which there can be at most one) have to be removed.
                    if std::mem::take(&mut self.had_collapsible_space) {
                        return (pos, CollapseAction::PopByte);
                    }

                    // > 2. Collapsible segment breaks are transformed for rendering according to the segment break transformation rules.
                    // > 2.5. When white-space-collapse is collapse, segment breaks are collapsible, and are collapsed as follows:
                    if segment_breaks_are_collapsible {
                        // > 2.5.1. First, any collapsible segment break immediately following another collapsible segment break is removed.
                        if let Some(PrecedingSegmentBreak::Collapsible { .. }) = self.segment_break
                        {
                            return (pos + 1, CollapseAction::Skip);
                        }

                        // > 2.5.2. Then any remaining segment break is either transformed into a space (U+0020) or removed depending on the context before and after the break. The rules for this operation are UA-defined in this level.
                        // This is the first part of this UA-defined operation which we handle as follows:
                        // - Remove line breaks at the start of the inline (done here)
                        // - Remove line breaks at the end of the inline (done later)
                        // - Transform remaining line breaks into spaces (done here)
                        if self.has_start_of_inline {
                            self.segment_break =
                                Some(PrecedingSegmentBreak::Collapsible { transformed: false });
                            return (pos + 1, CollapseAction::Skip);
                        } else {
                            self.segment_break =
                                Some(PrecedingSegmentBreak::Collapsible { transformed: true });
                            return (pos + 1, CollapseAction::PushText(" "));
                        }
                    } else {
                        return (pos + 1, self.feed_forced_break());
                    }
                }
                _ => break,
            }
        }

        (pos, CollapseAction::Skip)
    }

    pub fn finish(&mut self) -> Option<PopByteAction> {
        // Remove trailing line break as part of 2.5.2 from `feed_collapsible`.
        if matches!(
            self.segment_break,
            Some(PrecedingSegmentBreak::Collapsible { transformed: true })
        ) {
            Some(PopByteAction)
        } else {
            None
        }
    }
}

#[cfg(test)]
mod test {
    use util::StringExt;

    use super::*;

    #[track_caller]
    fn test_collapse(input: &[(WhiteSpaceCollapse, &str)], expected: &[&str]) {
        let mut lines = Vec::<String>::new();

        let mut buf = String::new();
        let mut state = CollapseState::INITIAL;
        let mut do_action = |action: CollapseAction| match action {
            CollapseAction::PushText(text) => buf.push_str(text),
            CollapseAction::PushBreak => lines.push(buf.take_into()),
            CollapseAction::PopByte => buf.truncate(buf.len() - 1),
            CollapseAction::Skip => (),
        };

        for &(wsc, mut text) in input {
            while !text.is_empty() {
                let (consumed, action) = state.feed(wsc, text);
                do_action(action);
                text = &text[consumed..];
            }
        }
        do_action(state.finish().into());
        if !buf.is_empty() {
            lines.push(buf);
        }

        assert_eq!(lines, expected)
    }

    #[test]
    fn collapse_preserve() {
        test_collapse(
            &[(WhiteSpaceCollapse::Preserve, "this is\nall\n\npreserved")],
            &["this is", "all", "", "preserved"],
        );
    }

    #[test]
    fn collapse_segment_break_transformations() {
        test_collapse(
            &[(
                WhiteSpaceCollapse::Collapse,
                " \n   \n surrounding line breaks are removed\n\n",
            )],
            &["surrounding line breaks are removed"],
        );
        test_collapse(
            &[(
                WhiteSpaceCollapse::Collapse,
                "\n\n surrounding line breaks are removed \n  \n ",
            )],
            &["surrounding line breaks are removed"],
        );
        test_collapse(
            &[(WhiteSpaceCollapse::Collapse, "a\n\n   \n   b\n\nc")],
            &["a b c"],
        );
        test_collapse(
            &[
                (WhiteSpaceCollapse::Collapse, "a\n"),
                (WhiteSpaceCollapse::PreserveBreaks, "\n  b"),
            ],
            &["a ", "b"],
        );
    }

    #[test]
    fn collapse_mixed_spaces() {
        test_collapse(
            &[
                (WhiteSpaceCollapse::Collapse, " \t\t"),
                (WhiteSpaceCollapse::Preserve, " "),
                (WhiteSpaceCollapse::Collapse, "\t"),
            ],
            &["   "],
        );
        test_collapse(
            &[
                (WhiteSpaceCollapse::Collapse, " \t\t"),
                (WhiteSpaceCollapse::PreserveBreaks, " "),
                (WhiteSpaceCollapse::Collapse, "\t"),
            ],
            &[" "],
        );
    }
}
