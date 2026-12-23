//! A text's tokens cut into the windows it is sent as, one ciphertext each.
//!
//! The model looks back only, so the tag of token `t` is read `delay` tokens later, at token
//! `t + delay`: a window's last `delay` tokens get no tag from it, and the text is followed
//! by `delay` filler tokens so that its last tokens have somewhere to be read. A window that
//! starts in the middle of a text knows nothing of what came before, so its first `context`
//! tokens are read and not tagged; the window before tags them. Every token of the text is
//! tagged by exactly one window.
//!
//! A model that looks both ways ([`TextLayout::both_ways`]) reads what follows a token as
//! well, so there is no delay and no tail, and the margin is kept on both sides instead: a
//! window that is not the text's last leaves its last `context` tokens to the next. Its
//! windows are sent whole, a short text filled up with the filler token
//! ([`crate::Reading::tokens`]); the windows here still end where the text does.

use blindapi_page::model::TextLayout;

/// One window of a text, in tokens of the text.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Window {
    /// The first token read.
    pub start: usize,
    /// One past the last token read; past the end of the text it is filler.
    pub stop: usize,
    /// The first token whose tag is taken from this window.
    pub first: usize,
    /// One past the last such token.
    pub last: usize,
}

impl Window {
    /// How many of its tokens this window has a tag for, from its first token on. (A
    /// window of a model that looks both ways stops where the text does and has no delay,
    /// so it is every token of the text the window holds.)
    pub fn tagged(&self, layout: &TextLayout) -> usize {
        (self.stop - self.start).saturating_sub(layout.delay)
    }
}

/// The windows for a text of `tokens` tokens. A text with no tokens has none: nothing is
/// sent for it.
pub fn plan(tokens: usize, layout: &TextLayout) -> Vec<Window> {
    if tokens == 0 {
        return Vec::new();
    }
    let total = tokens + layout.delay;
    if total <= layout.window {
        return vec![Window {
            start: 0,
            stop: total,
            first: 0,
            last: tokens,
        }];
    }
    let mut starts: Vec<usize> = (0..total - layout.window)
        .step_by(layout.step())
        .collect();
    // A ciphertext holds a whole window whatever is in it, so the last one is moved back to
    // be full: its tokens get more to their left for nothing.
    starts.push(total - layout.window);
    let mut done = 0;
    let count = starts.len();
    starts
        .into_iter()
        .enumerate()
        .map(|(i, start)| {
            let stop = start + layout.window;
            let last = if i == count - 1 {
                tokens
            } else {
                stop - layout.right()
            };
            let window = Window {
                start,
                stop,
                first: done,
                last,
            };
            done = last;
            window
        })
        .collect()
}

/// How many windows [`plan`] makes, without making them: what a text costs, and all the
/// server learns of its length.
pub fn count(tokens: usize, layout: &TextLayout) -> usize {
    if tokens == 0 {
        return 0;
    }
    let total = tokens + layout.delay;
    if total <= layout.window {
        return 1;
    }
    1 + (total - layout.window).div_ceil(layout.step())
}

#[cfg(test)]
mod tests {
    use super::*;

    const LAYOUT: TextLayout = TextLayout {
        window: 64,
        delay: 6,
        context: 10,
        filler: 2,
        both_ways: false,
    };

    /// A model that looks both ways.
    const BOTH_WAYS: TextLayout = TextLayout {
        window: 64,
        delay: 0,
        context: 4,
        filler: 2,
        both_ways: true,
    };

    #[test]
    fn every_token_is_tagged_by_exactly_one_window() {
        for tokens in 0..700 {
            let windows = plan(tokens, &LAYOUT);
            assert_eq!(windows.len(), count(tokens, &LAYOUT), "{tokens} tokens");
            let mut next = 0;
            for (i, w) in windows.iter().enumerate() {
                assert_eq!(w.first, next, "{tokens} tokens, window {i}");
                assert!(
                    w.start <= w.first && w.first < w.last,
                    "{tokens} tokens, window {i}"
                );
                // A tag is read `delay` tokens after its token, inside the window.
                assert!(
                    w.last - w.start <= w.tagged(&LAYOUT),
                    "{tokens} tokens, window {i}"
                );
                assert!(w.stop - w.start <= LAYOUT.window);
                // Every window but the first leaves its first tokens to the one before.
                if i > 0 {
                    assert!(
                        w.first - w.start >= LAYOUT.context,
                        "{tokens} tokens, window {i}"
                    );
                    assert_eq!(w.stop - w.start, LAYOUT.window);
                }
                next = w.last;
            }
            assert_eq!(next, tokens);
        }
    }

    #[test]
    fn a_text_takes_one_window_up_to_58_tokens_and_one_more_for_every_48() {
        let counts = |n| count(n, &LAYOUT);
        assert_eq!(
            [
                counts(0),
                counts(1),
                counts(58),
                counts(59),
                counts(106),
                counts(107)
            ],
            [0, 1, 1, 2, 2, 3]
        );
        assert_eq!(counts(205), 5);
        // With four context tokens: one more for every 54.
        let tighter = TextLayout {
            context: 4,
            ..LAYOUT
        };
        let counts = |n| count(n, &tighter);
        assert_eq!(
            [
                counts(58),
                counts(59),
                counts(112),
                counts(113),
                counts(205)
            ],
            [1, 2, 2, 3, 4]
        );
        for tokens in 0..400 {
            assert_eq!(plan(tokens, &tighter).len(), counts(tokens));
        }
    }

    #[test]
    fn both_ways_every_token_is_tagged_once_with_context_on_each_side() {
        let layout = BOTH_WAYS;
        for tokens in 0..700 {
            let windows = plan(tokens, &layout);
            assert_eq!(windows.len(), count(tokens, &layout), "{tokens} tokens");
            let mut next = 0;
            for (i, w) in windows.iter().enumerate() {
                assert_eq!(w.first, next, "{tokens} tokens, window {i}");
                assert!(w.start <= w.first && w.first < w.last && w.last <= w.stop);
                assert!(w.stop <= tokens && w.stop - w.start <= layout.window);
                // Every tagged token has the context, or the text's own edge, on each side.
                assert!(w.start == 0 || w.first - w.start >= layout.context);
                assert!(w.stop == tokens || w.stop - w.last >= layout.context);
                // A tag is read at its own token, so the window has one for each it holds.
                assert_eq!(w.tagged(&layout), w.stop - w.start);
                if windows.len() > 1 {
                    assert_eq!(w.stop - w.start, layout.window);
                }
                next = w.last;
            }
            assert_eq!(next, tokens);
        }
    }

    #[test]
    fn both_ways_a_text_takes_one_window_up_to_64_tokens_and_one_more_for_every_56() {
        let counts = |n| count(n, &BOTH_WAYS);
        assert_eq!(
            [
                counts(0),
                counts(1),
                counts(64),
                counts(65),
                counts(120),
                counts(121),
                counts(176),
                counts(177)
            ],
            [0, 1, 1, 2, 2, 3, 3, 4]
        );
    }
}
