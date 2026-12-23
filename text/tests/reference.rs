//! Agreement with recorded answers. `fixtures/texts.json` holds made-up texts and what is to
//! be made of them; this crate has to make the same of the same texts: the tokens and their
//! places, the windows, each window's row of numbers, the tag scores from a reply, and the
//! spans. `fixtures/client-model.bin` is a made-up client model.

mod support;

use blindapi_page::model::{ClientModel, SLOTS};
use blindapi_text::{Reading, Scores, Units};
use serde_json::Value;
use sha2::{Digest, Sha256};
use support::{floats, model, near, outside_agrees, reply, reply_as, whole, Set};

fn spans_as_the_reference_writes_them(found: &blindapi_text::Found, text: &str) -> Value {
    found.json(text, Units::Chars)["spans"].clone()
}

/// What a fixture has to hold for the test of it to mean something.
struct Least {
    texts: usize,
    windows: usize,
    spans: usize,
    longest: usize,
}

fn agrees_with_the_reference(set: Set, model: &ClientModel, least: Least) {
    let fixture = set.texts();
    assert_eq!(fixture["adapter"].as_str(), Some(set.adapter()), "{set:?}: the set is this model's");
    let layout = model.text.expect("a model that reads a text");
    assert_eq!(layout.both_ways, set.both_ways(), "{set:?}");
    assert_eq!(
        serde_json::json!({"window": layout.window, "delay": layout.delay, "context": layout.context, "filler": layout.filler}),
        fixture["layout"]
    );
    let sample = whole(&fixture["sample"]);
    let texts = fixture["texts"].as_array().unwrap();
    let (mut windows, mut spans, mut longest) = (0, 0, 0);
    // Tags and texts on which a window sent with its first normalisation is answered
    // otherwise: with every window sent so, and with only an odd last one.
    let (mut tags_moved, mut spans_moved) = ([0, 0], [0, 0]);
    for (at, case) in texts.iter().enumerate() {
        let text = case["text"].as_str().unwrap();
        let reading = Reading::new(&model, text).unwrap();
        let ids: Vec<usize> = reading.ids.iter().map(|id| *id as usize).collect();
        assert_eq!(serde_json::json!(ids), case["ids"], "text {at}: tokens");
        let ranges: Vec<[usize; 2]> = reading
            .ranges
            .iter()
            .map(|(a, b)| [Units::Chars.of(text, *a), Units::Chars.of(text, *b)])
            .collect();
        assert_eq!(
            serde_json::json!(ranges),
            case["ranges"],
            "text {at}: the tokens' places"
        );
        let wanted = case["windows"].as_array().unwrap();
        assert_eq!(reading.windows.len(), wanted.len(), "text {at}: windows");
        let mut opened: Vec<Option<Scores>> = Vec::new();
        let mut opened_normed: Vec<Option<Scores>> = Vec::new();
        for (index, (window, want)) in reading.windows.iter().zip(wanted).enumerate() {
            let place = [window.start, window.stop, window.first, window.last];
            assert_eq!(
                serde_json::json!(place),
                serde_json::json!([want["start"], want["stop"], want["first"], want["last"]]),
                "text {at} window {index}"
            );
            let tokens: Vec<usize> = reading.tokens(index).iter().map(|t| *t as usize).collect();
            assert_eq!(
                serde_json::json!(tokens),
                want["tokens"],
                "text {at} window {index}: what the model reads"
            );
            // The row of numbers, bit for bit.
            let row = reading.row(&model, index).unwrap();
            let bytes: Vec<u8> = row.iter().flat_map(|v| v.to_le_bytes()).collect();
            let digest: String = Sha256::digest(&bytes)
                .iter()
                .map(|b| format!("{b:02x}"))
                .collect();
            let sampled: Vec<f64> = row.iter().step_by(sample).copied().collect();
            // The sample says where a row went wrong; the hash says that it did not. (The
            // fixture's numbers are read back to within a unit in the last place.)
            assert!(
                near(&sampled, &want["row"]["sample"], 1e-15),
                "text {at} window {index}: the row's sample"
            );
            assert_eq!(
                digest,
                want["row"]["sha256"].as_str().unwrap(),
                "text {at} window {index}: the row"
            );
            // The reply finished into tag scores: the same arithmetic on the same numbers.
            let (scores, squares) = reply(&model, want, layout.delay);
            let scored = reading
                .open(&model, index, &scores, &squares)
                .expect("scores");
            assert_eq!(scored.len(), window.tagged(&layout));
            if layout.both_ways {
                // Every window is sent whole, and a tag is read at its own token.
                assert_eq!(tokens.len(), 1 + layout.window, "text {at} window {index}");
                assert_eq!(scored.len(), window.stop - window.start);
            }
            assert!(
                near(&scored[0], &want["logits_first"], 1e-12),
                "text {at} window {index}: the first token's scores"
            );
            let total: f64 = scored.iter().flatten().sum();
            assert!(
                (total - want["logits_sum"].as_f64().unwrap()).abs() < 1e-6,
                "text {at} window {index}: the scores' sum"
            );
            opened.push(Some(scored));
            // The same window sent alone with its first normalisation: that
            // request has a reply of its own, which finishes to the scores recorded for it.
            let (scores, squares) = reply_as(&model, want, layout.delay, true);
            let normed = reading.open(&model, index, &scores, &squares).expect("scores");
            assert!(
                near(&normed[0], &want["logits_norm_first"], 1e-12),
                "text {at} window {index}: the first token's scores, sent with its normalisation"
            );
            let total: f64 = normed.iter().flatten().sum();
            assert!(
                (total - want["logits_norm_sum"].as_f64().unwrap()).abs() < 1e-6,
                "text {at} window {index}: the scores' sum, sent with its normalisation"
            );
            opened_normed.push(Some(normed));
        }
        let found = reading.finish(&model, text, &opened, 0.0);
        assert_eq!(
            spans_as_the_reference_writes_them(&found, text),
            case["spans"],
            "text {at}: spans of {text:?}"
        );
        // A reply is held to the answer of the layout it was asked in. Three layouts: no
        // normalisation sent; every window alone with its own (`carries` 2); windows two a
        // ciphertext and an odd last one alone with its own (`carries` 3). For each, the
        // best tag of every token and the spans are the reference's for that layout.
        let mut last_normed = opened.clone();
        if let (1, Some(last)) = (opened.len() % 2, last_normed.last_mut()) {
            *last = opened_normed.last().unwrap().clone();
        }
        let tags_of = |opened: &[Option<Scores>]| -> Vec<&str> {
            let each = reading.windows.iter().zip(opened).flat_map(|(window, scores)| {
                let scores = scores.as_ref().unwrap();
                (window.first..window.last).map(move |token| &scores[token - window.start])
            });
            let best = |row: &Vec<f64>| (0..row.len()).max_by(|a, b| row[*a].total_cmp(&row[*b])).unwrap();
            each.map(|row| model.labels[best(row)].as_str()).collect()
        };
        let layouts = [(&opened, "tags", "spans"), (&opened_normed, "tags_norm", "spans_norm"), (&last_normed, "tags_norm_last", "spans_norm_last")];
        for (which, (opened, tags, spans)) in layouts.into_iter().enumerate() {
            assert_eq!(serde_json::json!(tags_of(opened)), case[tags], "text {at}: {tags}");
            let read = spans_as_the_reference_writes_them(&reading.finish(&model, text, opened, 0.0), text);
            assert_eq!(read, case[spans], "text {at}: {spans} of {text:?}");
            if which > 0 {
                tags_moved[which - 1] += case[tags].as_array().unwrap().iter().zip(case["tags"].as_array().unwrap()).filter(|(a, b)| a != b).count();
                spans_moved[which - 1] += usize::from(case[spans] != case["spans"]);
            }
        }
        assert!(found.complete() && found.dropped == 0 && found.parts == wanted.len());
        for span in &found.spans {
            assert!(
                text.is_char_boundary(span.start)
                    && text.is_char_boundary(span.end)
                    && span.start < span.end
            );
        }
        windows += wanted.len();
        spans += found.spans.len();
        longest = longest.max(wanted.len());
    }
    assert!(
        texts.len() >= least.texts
            && windows >= least.windows
            && spans >= least.spans
            && longest >= least.longest,
        "{set:?}: the fixture is thin: {} texts, {windows} windows, {spans} spans",
        texts.len()
    );
    println!(
        "{set:?}: {} texts, {windows} windows, {spans} spans as the reference has them; with every window sent with its normalisation {} tags and {} texts' spans are others, with an odd last window alone {} and {}",
        texts.len(), tags_moved[0], spans_moved[0], tags_moved[1], spans_moved[1]
    );
}

#[test]
fn texts_agree_with_the_reference() {
    let least = Least {
        texts: 15,
        windows: 24,
        spans: 80,
        longest: 9,
    };
    agrees_with_the_reference(Set::Tacet, &model(), least);
}

/// The models that look both ways (client model file version 2): no delay, context on both
/// sides of a window, every window sent whole with filler after a short text.
#[test]
fn texts_agree_with_the_reference_for_tacet_looking_both_ways() {
    for set in [Set::TacetBothWays] {
        let least = Least {
            texts: 16,
            windows: 26,
            spans: 80,
            longest: 8,
        };
        agrees_with_the_reference(set, &set.model(), least);
    }
}

/// Heron, the entity model.
#[test]
fn texts_agree_with_the_reference_for_heron() {
    let least = Least {
        texts: 15,
        windows: 24,
        spans: 35,
        longest: 8,
    };
    let set = Set::HeronBothWays;
    agrees_with_the_reference(set, &set.model(), least);
    // Its spans are typed by the eight entity types, which are the model file's own.
    let types: Vec<&str> = "art building event location organization other person product"
        .split(' ')
        .collect();
    assert_eq!(blindapi_text::kinds(&set.model()), types);
    assert_eq!(blindapi_text::kinds(&Set::Tacet.model()).len(), 55);
}


/// The longest text of the fixture, read, with every window's scores.
fn longest() -> (ClientModel, String, Reading, Vec<Option<Scores>>, Value) {
    longest_of(Set::Tacet)
}

fn longest_of(set: Set) -> (ClientModel, String, Reading, Vec<Option<Scores>>, Value) {
    let fixture = set.texts();
    let model = set.model();
    let delay = model.text.unwrap().delay;
    let case = fixture["texts"]
        .as_array()
        .unwrap()
        .iter()
        .max_by_key(|t| t["windows"].as_array().unwrap().len())
        .unwrap()
        .clone();
    let text = case["text"].as_str().unwrap().to_string();
    let reading = Reading::new(&model, &text).unwrap();
    let opened = (0..reading.windows.len())
        .map(|index| {
            let (scores, squares) = reply(&model, &case["windows"][index], delay);
            reading.open(&model, index, &scores, &squares)
        })
        .collect();
    (model, text, reading, opened, case)
}

/// For every model: the one that looks back, the ones that look both ways, the entity model.
#[test]
fn a_window_that_did_not_open_leaves_its_stretch_unchecked() {
    for set in Set::ALL {
        a_dropped_window_is_unchecked(set);
    }
}

fn a_dropped_window_is_unchecked(set: Set) {
    let (model, text, reading, mut opened, case) = longest_of(set);
    let whole = reading.finish(&model, &text, &opened, 0.0);
    // A window in the middle of the text: the one whose own tokens hold the most spans.
    let holds = |index: &usize| {
        let window = reading.windows[*index];
        let (from, to) = (
            reading.ranges[window.first].0,
            reading.ranges[window.last - 1].1,
        );
        let inside = |span: &&blindapi_text::Span| span.start < to && span.end > from;
        whole.spans.iter().filter(inside).count()
    };
    let dropped = (1..opened.len() - 1).max_by_key(holds).unwrap();
    opened[dropped] = None;
    let found = reading.finish(&model, &text, &opened, 0.0);
    let window = reading.windows[dropped];
    // The stretch runs from the last token checked before it to the first one after.
    let stretch = (
        reading.ranges[window.first - 1].1,
        reading.ranges[window.last].0,
    );
    assert_eq!(found.unchecked, vec![stretch]);
    assert!(!found.complete() && found.dropped == 1 && found.parts == reading.windows.len());
    assert!(
        stretch.1 - stretch.0 > 50,
        "the stretch is {} bytes",
        stretch.1 - stretch.0
    );
    // Nothing is said of the stretch, and nothing is lost outside it.
    let chars = |byte: usize| Units::Chars.of(&text, byte);
    let said = found.json(&text, Units::Chars);
    let all = whole.json(&text, Units::Chars);
    let kept = outside_agrees(
        &said["spans"],
        &all["spans"],
        chars(stretch.0),
        chars(stretch.1),
    )
    .unwrap();
    assert!(
        kept < whole.spans.len() && kept > whole.spans.len() / 2,
        "{set:?}: {kept} of {} spans kept",
        whole.spans.len()
    );
    // What is safe to pass on has neither the spans nor the stretch in it.
    let redacted = found.redacted(&text);
    assert_eq!(redacted.matches("[unchecked]").count(), 1);
    for span in &whole.spans {
        // (A span of a few letters may be part of a word elsewhere in the text.)
        let told = &text[span.start..span.end];
        assert!(
            told.len() < 6 || !redacted.contains(told),
            "{set:?}: {told:?} is still there"
        );
    }
    assert!(!redacted.contains(&text[stretch.0..stretch.1]));
    // For a caller in another language: the same, with places in its own units.
    let plain = found.json(&text, Units::Utf16);
    assert_eq!(plain["complete"], false);
    assert_eq!(
        plain["unchecked"][0]["start"],
        Units::Utf16.of(&text, stretch.0)
    );
    assert_eq!(plain["spans"].as_array().unwrap().len(), found.spans.len());
    assert_eq!(case["spans"].as_array().unwrap().len(), whole.spans.len());
}

#[test]
fn the_first_and_the_last_window_unchecked_reach_the_ends_of_the_text() {
    for set in Set::ALL {
        the_ends_unchecked(set);
    }
}

fn the_ends_unchecked(set: Set) {
    let (model, text, reading, mut opened, _) = longest_of(set);
    let last = opened.len() - 1;
    opened[0] = None;
    opened[last] = None;
    let found = reading.finish(&model, &text, &opened, 0.0);
    assert_eq!(found.unchecked.len(), 2);
    assert_eq!(found.unchecked[0].0, 0);
    assert_eq!(found.unchecked[1].1, text.len());
    // And with nothing opened, nothing is known of any of it.
    let nothing: Vec<Option<Scores>> = vec![None; opened.len()];
    let found = reading.finish(&model, &text, &nothing, 0.0);
    assert_eq!(
        (found.spans.len(), found.unchecked.clone()),
        (0, vec![(0, text.len())])
    );
    assert_eq!(found.redacted(&text), "[unchecked]");
}

#[test]
fn a_reply_that_is_not_scores_does_not_open() {
    let (model, _, reading, _, case) = longest();
    let delay = model.text.unwrap().delay;
    let (scores, squares) = reply(&model, &case["windows"][0], delay);
    assert!(reading.open(&model, 0, &scores, &squares).is_some());
    // What a decryption under another key looks like: numbers of no size in particular.
    let noise: Vec<f64> = (0..SLOTS)
        .map(|i| ((i * 7919 % 1009) as f64 - 504.0) * 1e9)
        .collect();
    assert!(reading.open(&model, 0, &noise, &noise).is_none());
    assert!(reading
        .open(&model, 0, &scores, &vec![0.0; SLOTS])
        .is_none());
    let mut holed = scores.clone();
    holed[(delay + 20) * model.width + 5] = f64::NAN;
    assert!(reading.open(&model, 0, &holed, &squares).is_none());
    assert!(reading.open(&model, 0, &scores[..100], &squares).is_none());
    assert!(reading.open(&model, 99, &scores, &squares).is_none());
}

#[test]
fn a_text_with_nothing_in_it_sends_nothing() {
    let model = model();
    let reading = Reading::new(&model, "").unwrap();
    assert!(reading.windows.is_empty());
    let found = reading.finish(&model, "", &[], 0.0);
    assert!(found.spans.is_empty() && found.complete() && found.parts == 0);
    assert_eq!(found.redacted(""), "");
}

/// Every fixture reply is far inside the widest band a device has for a reply (the page
/// crate's `ReplyLimits`).
#[test]
fn what_each_models_replies_measure() {
    use blindapi_page::model::{ROOT_LIMITS, SCORE_LIMIT};
    for set in Set::ALL {
        let model = set.model();
        let texts = set.texts();
        let layout = model.text.expect("a model that reads text");
        let (mut low, mut high, mut most, mut windows) = (f64::INFINITY, 0.0f64, 0.0f64, 0);
        for text in texts["texts"].as_array().unwrap() {
            let reading = Reading::new(&model, text["text"].as_str().unwrap()).unwrap();
            for (index, want) in text["windows"].as_array().unwrap().iter().enumerate() {
                for square in floats(&want["squares"]) {
                    let root = (square / model.width as f64 + model.eps_out).sqrt();
                    (low, high) = (low.min(root), high.max(root));
                }
                let (scores, squares) = reply(&model, want, layout.delay);
                let scored = reading.open(&model, index, &scores, &squares).expect("scores");
                most = scored.iter().flatten().fold(most, |most, score| most.max(score.abs()));
                windows += 1;
            }
        }
        println!("{set:?}: over {windows} windows the root is {low:.4} to {high:.4} and no score is past {most:.2}");
        assert!(low / 2.0 > ROOT_LIMITS.0 * 10.0 && high * 2.0 < ROOT_LIMITS.1 / 10.0 && most * 2.0 < SCORE_LIMIT / 2.0, "{set:?}");
    }
}

/// A window wider than one ciphertext's tokens (128 or 256 tokens, 2 or 4 streams
/// of 64). The cut is the recorded one, for windows of 64, 128 and 256 tokens looking both ways,
/// with 0 and 4 context tokens, over texts of every length up to three windows and a few
/// long ones (`fixtures/wide/plans.json`).
#[test]
fn a_wide_window_is_cut_as_recorded() {
    use blindapi_page::model::TextLayout;
    let file = std::fs::read(support::fixture("wide").join("plans.json")).unwrap();
    let theirs: Value = serde_json::from_slice(&file).unwrap();
    assert_eq!((theirs["both_ways"].as_bool(), theirs["delay"].as_u64()), (Some(true), Some(0)));
    let (mut cases, mut widths) = (0, std::collections::BTreeSet::new());
    for case in theirs["cases"].as_array().unwrap() {
        let (window, context, tokens) = (whole(&case[0]), whole(&case[1]), whole(&case[2]));
        let layout = TextLayout { window, delay: 0, context, filler: 2, both_ways: true };
        let cut: Vec<[usize; 4]> = blindapi_text::windows::plan(tokens, &layout)
            .iter()
            .map(|w| [w.start, w.stop, w.first, w.last])
            .collect();
        assert_eq!(serde_json::json!(cut), case[3], "{tokens} tokens in windows of {window} with {context} of context");
        cases += 1;
        widths.insert(window);
    }
    assert!(cases > 2000 && widths.into_iter().eq([64, 128, 256]), "{cases} cases");
}

/// What a wide window is on its way out and back, on a model file that says its window is
/// 128 or 256 tokens (made out of a fixture file). The start token is the server's and not
/// sent; the text and then the filler token, up to whole streams of 64; token `i` in stream
/// `(i - 1) div 64` at lane `(i - 1) mod 64`; a tag read at its own token's stream and
/// lane. Every token of the text is tagged by exactly one window, and a file whose window
/// is 64 gives what it gave, row for row.
#[test]
fn a_wide_window_goes_as_whole_streams_and_is_read_at_each_tokens_own_lane() {
    let set = Set::TacetBothWays;
    let narrow = set.model();
    let fixture = set.texts();
    let texts = fixture["texts"].as_array().unwrap();
    let longest = texts.iter().max_by_key(|t| t["ids"].as_array().unwrap().len()).unwrap();
    let short = texts.iter().filter(|t| !t["ids"].as_array().unwrap().is_empty()).min_by_key(|t| t["ids"].as_array().unwrap().len()).unwrap();
    for (window, streams) in [(64, 1), (128, 2), (256, 4)] {
        let model = ClientModel::from_bytes(&support::with_window(&set.model_bytes(), window)).unwrap();
        let (width, lanes) = (model.width, model.lanes);
        for case in [longest, short] {
            let text = case["text"].as_str().unwrap();
            let reading = Reading::new(&model, text).unwrap();
            assert_eq!(reading.streams(&model), streams);
            let ids = reading.ids.clone();
            let layout = model.text.unwrap();
            assert_eq!(reading.windows, blindapi_text::windows::plan(ids.len(), &layout));
            let mut tagged = 0;
            for (index, cut) in reading.windows.iter().enumerate() {
                // What the model reads: the start token, the window's tokens, filler to the end.
                let tokens = reading.tokens(index);
                assert_eq!(tokens.len(), 1 + window);
                assert_eq!(tokens[0], 1, "the start token, which is the server's");
                let inside = cut.stop.min(ids.len()) - cut.start;
                assert_eq!(&tokens[1..1 + inside], &ids[cut.start..cut.start + inside]);
                assert!(tokens[1 + inside..].iter().all(|token| *token == layout.filler));
                // Its rows: one a stream, each token where the answerer reads it.
                let rows = reading.rows(&model, index).unwrap();
                assert_eq!(rows.len(), streams);
                for (i, token) in tokens[1..].iter().enumerate() {
                    let (stream, lane) = (i / lanes, i % lanes);
                    // A token's numbers are its own wherever it stands: those of a page
                    // that is that token alone, which the form model's fixtures hold.
                    let alone = &model.rows(&[1, *token]).unwrap()[0][..width];
                    assert_eq!(&rows[stream][lane * width..(lane + 1) * width], alone, "token {i} of window {index}");
                }
                if streams == 1 {
                    assert_eq!(rows[0], Reading::new(&narrow, text).unwrap().row(&narrow, index).unwrap(), "a window of 64 is what it was");
                } else {
                    assert!(reading.row(&model, index).is_err(), "a wide window is not one ciphertext");
                }
                // The reply: at every token's stream and lane the scores of a tag chosen by
                // the token's place, short of their last normalisation, and the sum of
                // squares that finishes them. Read back, each token has its own.
                let labels = model.labels.len();
                let (mut scores, mut squares) = (vec![vec![0.0; SLOTS]; streams], vec![vec![0.0; SLOTS]; streams]);
                let chosen = |i: usize| (7 * (cut.start + i) + 3) % labels;
                for i in 0..inside {
                    let (stream, at) = (i / lanes, (i % lanes) * width);
                    scores[stream][at + chosen(i)] = 2.0;
                    squares[stream][at] = 0.09 * width as f64;
                }
                let opened = reading.open_streams(&model, index, &scores, &squares).expect("scores");
                assert_eq!(opened.len(), inside);
                for (i, row) in opened.iter().enumerate() {
                    let best = (0..labels).max_by(|a, b| row[*a].total_cmp(&row[*b])).unwrap();
                    // The bias is the model's own and may move a near tie; a score of 2 over
                    // a root of 0.3 is far from one.
                    assert_eq!(best, chosen(i), "token {i} of window {index}");
                }
                // A row short of the window's streams, or the streams in one row, is no reply.
                if streams > 1 {
                    assert!(reading.open_streams(&model, index, &scores[..1], &squares[..1]).is_none() || inside <= lanes);
                    assert!(reading.open(&model, index, &scores[0], &squares[0]).is_none() || inside <= lanes);
                }
                assert_eq!(cut.first, tagged, "window {index} tags from where the one before stopped");
                tagged = cut.last;
            }
            assert_eq!(tagged, ids.len(), "every token is tagged by exactly one window");
        }
    }
}

/// Which windows a model file may say. A window is a whole number of ciphertexts' tokens,
/// at most 8 streams, and more than one only for a model
/// that looks both ways: anything else is a file this library refuses, so a text is never
/// cut in a way its model does not read. (The file's version and its layout must also
/// agree on which way the model looks, as before.)
#[test]
fn a_model_file_says_a_window_of_whole_streams_or_is_refused() {
    let both = Set::TacetBothWays.model_bytes();
    for window in [64, 128, 256, 512] {
        let model = ClientModel::from_bytes(&support::with_window(&both, window)).unwrap();
        assert_eq!(model.text.unwrap().window, window);
    }
    // Not a whole number of streams, none at all, more than 8, and
    // a window no longer than its own margins.
    for window in [0, 1, 63, 65, 96, 127, 576, 1024] {
        let refused = ClientModel::from_bytes(&support::with_window(&both, window)).err();
        assert!(refused.is_some_and(|why| why.to_string().contains("does not fit a ciphertext")), "a window of {window}");
    }
    let margins = support::with_header(&both, |header| header["layout"]["context"] = serde_json::json!(32));
    assert!(ClientModel::from_bytes(&margins).is_err());
    // A model that looks back only reads one stream at a time: a wider window is refused.
    let back = Set::Tacet.model_bytes();
    assert!(ClientModel::from_bytes(&support::with_window(&back, 64)).is_ok());
    assert!(ClientModel::from_bytes(&support::with_window(&back, 128)).is_err());
}

/// What the passes do at their edges, on made-up text, a case each.
#[test]
fn the_decoding_passes_at_their_edges() {
    use blindapi_text::spans::{rejoined, tidy, Span};
    let span = |start: usize, end: usize, label: &str| Span { start, end, label: label.into() };
    // Exactly one space between two spans of one type joins them; two spaces, a tab,
    // another type or a comma does not. Left to right, so a run of three becomes one.
    let text = "Ada Lovelace  Mary Shelley, Bob\tAnn";
    let spans = vec![span(0, 3, "person"), span(4, 12, "person"), span(14, 18, "person"), span(19, 26, "person"), span(28, 31, "person"), span(32, 35, "person")];
    let joined = tidy(text, spans.clone(), true, 0);
    assert_eq!(joined, [span(0, 12, "person"), span(14, 26, "person"), span(28, 31, "person"), span(32, 35, "person")]);
    assert_eq!(tidy(text, vec![span(0, 3, "person"), span(4, 12, "location")], true, 0).len(), 2);
    assert_eq!(tidy(text, spans.clone(), false, 0), spans);
    // Letters and digits are counted as Python counts them: a letter of any script and
    // any digit is one; a sign, an apostrophe or a combining mark is none.
    let text = "s $ 7 é ٣ x\u{301} ab '90 №5";
    let each: Vec<Span> = vec![span(0, 1, "a"), span(2, 3, "a"), span(4, 5, "a"), span(6, 8, "a"), span(9, 11, "a"), span(12, 15, "a"), span(16, 18, "a"), span(19, 22, "a"), span(23, 27, "a")];
    for one in &each {
        assert!(text.is_char_boundary(one.start) && text.is_char_boundary(one.end));
    }
    let kept: Vec<&str> = tidy(text, each.clone(), false, 2).iter().map(|s| &text[s.start..s.end]).collect();
    assert_eq!(kept, ["ab", "'90"]);
    let kept: Vec<&str> = tidy(text, each.clone(), false, 1).iter().map(|s| &text[s.start..s.end]).collect();
    assert_eq!(kept, ["s", "7", "é", "٣", "x\u{301}", "ab", "'90", "№5"]);
    // Joined first, then counted: two initials side by side are two letters.
    assert_eq!(tidy("J K", vec![span(0, 1, "person"), span(2, 3, "person")], true, 2), [span(0, 3, "person")]);
    assert!(tidy("J K", vec![span(0, 1, "person"), span(2, 3, "person")], false, 2).is_empty());

    // Pieces of one unbroken string are one span again; a space, a comma, a semicolon or
    // a bar between them, another type, nothing between them, or too much, leaves them.
    let text = "https://ex.example/a/b?c=1 a,b a;b a|b ab";
    let pieces = vec![span(0, 5, "url"), span(8, 18, "url"), span(19, 26, "url")];
    assert_eq!(rejoined(text, pieces.clone(), 40), [span(0, 26, "url")]);
    assert_eq!(rejoined(text, pieces.clone(), 2), [span(0, 5, "url"), span(8, 26, "url")]);
    for (first, second) in [(27, 29), (31, 33), (35, 37)] {
        let apart = vec![span(first, first + 1, "url"), span(second, second + 1, "url")];
        assert_eq!(rejoined(text, apart.clone(), 40), apart);
    }
    let touching = vec![span(39, 40, "url"), span(40, 41, "url")];
    assert_eq!(rejoined(text, touching.clone(), 40), touching);
    let mixed = vec![span(0, 5, "url"), span(8, 18, "email")];
    assert_eq!(rejoined(text, mixed.clone(), 40), mixed);
}
