//! A text model whose window is wider than one ciphertext's tokens (128 or 256
//! tokens), through real ciphertexts: a window is a page of
//! its own, its streams in order, two to a ciphertext where the model file allows it and
//! none of them said to be a page apart; the reply's rows are read at each token's own
//! stream and lane; and a reply that does not open leaves that window's tokens unchecked.
//!
//! The file is a fixture with its layout's window made wider, and the service of this test answers with scores it
//! makes up. `text/tests/reference.rs` holds the cut.

mod support;
#[path = "../../text/tests/support/mod.rs"]
mod text_support;

use std::sync::Arc;

use blindapi::crypto::ct::carries;
use blindapi::crypto::{Chain, Ciphertext, Sealer, Secret};
use blindapi::page::model::SLOTS;
use blindapi::step::words_for;
use blindapi::text::{Reading, Scores};
use blindapi::{Class, Keys, TextTask};
use support::chain;
use text_support::{with_window, Set};

#[test]
fn a_wide_window_is_a_page_of_its_streams_and_comes_back_token_for_token() {
    let params = chain(4, 1, 2, "");
    let parsed = Arc::new(Chain::parse(&params).unwrap());
    let secret = Secret::fresh(parsed.n);
    let sealer = Sealer::new(parsed.clone(), &secret).unwrap();
    let other = Sealer::new(parsed.clone(), &Secret::fresh(parsed.n)).unwrap();
    let set = Set::TacetBothWays;
    let fixture = set.texts();
    let texts = fixture["texts"].as_array().unwrap();
    let longest = texts.iter().max_by_key(|t| t["ids"].as_array().unwrap().len()).unwrap();
    let text = longest["text"].as_str().unwrap();
    let mut shapes = Vec::new();
    for (window, streams) in [(128, 2), (256, 4)] {
        // What a ciphertext may carry: one stream; two; two, or one with its normalisation;
        // one with its normalisation.
        for carried in [0u32, 1, 3, 2] {
            let wide = with_window(&set.model_bytes(), window);
            let file = match carried {
                0 => wide,
                _ => support::allowing(&wide, carried, 1e-6, 4.0),
            };
            let keys = Keys::new(Class::Spans, &params, &file, &secret).unwrap();
            let model = &keys.model;
            let (width, lanes, labels) = (model.width, model.lanes, model.labels.len());
            let reading = Reading::new(model, text).unwrap();
            assert!(reading.windows.len() >= 2, "a text of several wide windows");
            let words = words_for(streams, model.carries, false);
            let chosen = |token: usize| (7 * token + 3) % labels;
            // The scores an answerer would send for a window, a row a stream, and what they
            // are read as with no ciphertext between.
            let answer = |index: usize| {
                let cut = reading.windows[index];
                let inside = cut.stop.min(reading.ids.len()) - cut.start;
                let (mut scores, mut squares) = (vec![vec![0.0; SLOTS]; streams], vec![vec![0.0; SLOTS]; streams]);
                for i in 0..inside {
                    let (stream, at) = (i / lanes, (i % lanes) * width);
                    scores[stream][at + chosen(cut.start + i)] = 2.0;
                    squares[stream][at] = 0.09 * width as f64;
                }
                (scores, squares)
            };
            let plain: Vec<Option<Scores>> = (0..reading.windows.len())
                .map(|index| {
                    let (scores, squares) = answer(index);
                    reading.open_streams(model, index, &scores, &squares)
                })
                .collect();
            let wanted = reading.finish(model, text, &plain, 0.0);
            assert!(wanted.complete());

            // The whole text, and then again with the reply to its second window sealed
            // under a key the device does not have.
            for garbled in [None, Some(1)] {
                let mut task = TextTask::new(model, text).unwrap();
                let mut pages = 0;
                while let Some(sealed) = task.next(&keys).unwrap() {
                    // The answerer's side: the page's ciphertexts, opened with the device's
                    // own key, which no real answerer has.
                    let (mut input, mut rows, mut said) = (&sealed.body[..], Vec::new(), Vec::new());
                    while let Some(ct) = Ciphertext::read(&mut input).unwrap() {
                        said.push(ct.carries);
                        let (real, imaginary) = sealer.open_both(&ct).unwrap();
                        match ct.carries {
                            carries::TWO => rows.extend([real, imaginary]),
                            // A stream alone with its first normalisation: both halved.
                            carries::NORMED => rows.push(real.iter().map(|v| 2.0 * v).collect()),
                            _ => rows.push(real),
                        }
                    }
                    // One page: its streams in order, and no ciphertext says its rows are
                    // pages of their own.
                    assert_eq!(said, words, "window {pages}");
                    assert!(said.iter().all(|word| word & carries::APART == 0));
                    assert_eq!((sealed.ciphertexts, rows.len()), (words.len(), streams));
                    let sent = reading.rows(model, pages).unwrap();
                    for (stream, (got, want)) in rows.iter().zip(&sent).enumerate() {
                        let off = got.iter().zip(want).map(|(a, b)| (a - b).abs()).fold(0.0, f64::max);
                        assert!(off < 1e-6, "window {pages} stream {stream}: off by {off}");
                    }
                    // The reply: for every ciphertext in, its scores and then its sums of
                    // squares, two streams to a ciphertext where the request had two.
                    let (scores, squares) = answer(pages);
                    let with = if garbled == Some(pages) { &other } else { &sealer };
                    let (mut reply, mut at) = (Vec::new(), 0);
                    for word in &said {
                        for rows in [&scores, &squares] {
                            let ct = match *word {
                                carries::TWO => with.seal_both(&rows[at], &rows[at + 1], carries::TWO),
                                _ => with.seal(&rows[at]),
                            };
                            ct.unwrap().write(&mut reply).unwrap();
                        }
                        at += if *word == carries::TWO { 2 } else { 1 };
                    }
                    task.take(&keys, &reply);
                    pages += 1;
                }
                assert_eq!(pages, reading.windows.len(), "a window a page");
                let found = task.found(&keys);
                assert_eq!(found.parts, pages);
                match garbled {
                    None => {
                        assert!(found.complete() && found.dropped == 0);
                        assert_eq!(found.spans, wanted.spans, "window {window}, carries {carried}");
                        assert_eq!(task.unopened(), 0);
                    }
                    Some(_) => {
                        // The second window's own tokens were checked by nobody.
                        assert_eq!((found.dropped, found.unchecked.len(), task.unopened()), (1, 1, 1));
                        // (From the last token checked before them to the first after,
                        // or to the text's end where the window is its last.)
                        let cut = reading.windows[1];
                        let end = reading.ranges.get(cut.last).map_or(text.len(), |range| range.0);
                        assert_eq!(found.unchecked[0], (reading.ranges[cut.first - 1].1, end));
                    }
                }
            }
            shapes.push(format!("{window} tokens, carries {carried}: {} windows of {streams} streams in {} ciphertexts each", reading.windows.len(), words.len()));
        }
    }
    println!("{}", shapes.join("\n"));
}
