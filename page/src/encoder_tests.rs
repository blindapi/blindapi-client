//! What an encoder's device side is held to: the reference and the model's
//! own end, from `tests/fixtures/encoder` (numbers the reference wrote).

use super::*;
use support::{floats, reply_rows, set};

fn numbers(value: &Value) -> Vec<f64> {
    value.as_array().unwrap().iter().map(|v| v.as_f64().unwrap()).collect()
}

fn off(got: &[f64], want: &[f64]) -> f64 {
    assert_eq!(got.len(), want.len());
    got.iter().zip(want).map(|(a, b)| (a - b).abs()).fold(0.0, f64::max)
}

/// The device's part of an encoder, held to the reference and the
/// model's own end for three models: 64 tokens a text, 128 in two streams and 256 in
/// four (`tests/fixtures/encoder`). For every text the
/// tokens and the windows; for every window each stream's row (a sample of its slots
/// and their sum, to a part in a thousand million: the reference sums in another order,
/// so the rows are not the same to the last bit); the vector from the reply; and for a
/// text of several windows the pooled vector.
#[test]
fn texts_become_the_rows_and_the_vectors_the_reference_has() {
    let own = [("p64", 64, 1, 17), ("p128", 128, 2, 5), ("p256", 256, 4, 4)];
    let sets = own.iter().map(|(name, lanes, streams, least)| (*name, support::folder(name), *lanes, *streams, *least));
    for (name, folder, lanes, streams, least) in sets {
        let (model, fixture) = support::set_in(&folder);
        assert!(model.reply_place.is_none(), "{name}");
        assert_eq!((model.lanes, model.streams, model.width, model.lane), (lanes, streams, 384, 512));
        assert_eq!(fixture["encoder"], model.name.as_str());
        let sample = fixture["sample"].as_u64().unwrap() as usize;
        let texts = fixture["texts"].as_array().unwrap();
        assert!(texts.len() >= least);
        let (mut windows, mut several, mut short) = (0, 0, 0);
        for case in texts {
            let text = case["text"].as_str().unwrap();
            let ids: Vec<u64> = model.tokenize(text).unwrap().iter().map(|id| u64::from(*id)).collect();
            assert_eq!(serde_json::json!(ids), case["ids"], "{name}: tokens of {text:?}");
            let cut = model.cut(text, WINDOWS).unwrap();
            let wanted = case["windows"].as_array().unwrap();
            assert_eq!(cut.windows.len(), wanted.len(), "{name}: windows of {text:?}");
            assert_eq!(Some(cut.cut_short), case["cut_short"].as_bool(), "{name}: {text:?}");
            let mut parts = Vec::new();
            for (window, want) in cut.windows.iter().zip(wanted) {
                assert_eq!(serde_json::json!(window.tokens), want["tokens"]);
                assert_eq!(window.own as u64, want["own"].as_u64().unwrap());
                let rows = model.rows(&window.tokens).unwrap();
                assert_eq!(rows.len(), streams);
                for (row, theirs) in rows.iter().zip(want["rows"].as_array().unwrap()) {
                    let sampled: Vec<f64> = row.iter().step_by(sample).copied().collect();
                    assert!(off(&sampled, &numbers(&theirs["sample"])) < 1e-9, "{name}: a row of {text:?}");
                    assert!((row.iter().sum::<f64>() - theirs["sum"].as_f64().unwrap()).abs() < 1e-6);
                }
                let reply = reply_rows(&model, &floats(want["reply"].as_str().unwrap()));
                let vector = model.vector(&reply).expect("a reply");
                assert!(off(&vector.0, &numbers(&want["vector"])) < 1e-9, "{name}: the vector of {text:?}");
                parts.push((vector, window.own));
                windows += 1;
            }
            // One window is its own vector; several are pooled by their own tokens. (A
            // text with no tokens weighs nothing and is its window's vector.)
            let pooled = match parts.len() {
                1 => parts.remove(0).0,
                _ => Vector::pooled(&parts).expect("windows that weigh something"),
            };
            assert!(off(&pooled.0, &numbers(&case["vector"])) < 1e-9, "{name}: the pooled vector of {text:?}");
            several += usize::from(wanted.len() > 1);
            short += usize::from(cut.cut_short);
        }
        // The long text is 504 tokens: four windows of 62 and more left over at 64 lanes,
        // exactly four windows of 126 at 128, and not in the set at 256.
        assert_eq!((several, short), match name { "p128" => (1, 0), "p256" => (0, 0), _ => (1, 1) }, "{name}: the long text");
        println!("{name}: {} texts, {windows} windows of {streams} streams, every row and vector the reference's", texts.len());
    }
}

/// What counts as a reply: the right number of rows, every
/// number finite and within the model's bound, every lane's mean square within its
/// range, for every stream and the padded lanes too. Anything else is no vector, and
/// nothing says which it was.
#[test]
fn a_reply_that_is_not_one_gives_no_vector() {
    for name in ["p64", "p128"] {
        let (model, fixture) = set(name);
        let window = &fixture["texts"][0]["windows"][0];
        let honest = reply_rows(&model, &floats(window["reply"].as_str().unwrap()));
        assert!(model.vector(&honest).is_some());
        let changed = |change: &dyn Fn(&mut Vec<Vec<f64>>)| {
            let mut rows = honest.clone();
            change(&mut rows);
            model.vector(&rows).is_none()
        };
        let last = model.streams - 1;
        // A row missing, one too many, a row of another length.
        assert!(changed(&|rows| drop(rows.pop())));
        assert!(changed(&|rows| rows.push(vec![0.0; SLOTS])));
        assert!(changed(&|rows| rows[0].truncate(SLOTS - 1)));
        // A number that is none, one past the bound, in the first lane and in the last
        // stream's last lane, which is padding.
        let end = (STREAM - 1) * model.lane + 5;
        for at in [3, end] {
            assert!(changed(&|rows| rows[last][at] = f64::NAN));
            assert!(changed(&|rows| rows[last][at] = f64::INFINITY));
            assert!(changed(&|rows| rows[last][at] = 1.01 * model.reply.bound / model.out_scale));
            assert!(changed(&|rows| rows[last][at] = -1.01 * model.reply.bound / model.out_scale));
        }
        // A lane of nothing, and a lane of numbers each inside the bound and together
        // too large: the mean square says so.
        assert!(changed(&|rows| rows[last][end - 5..end - 5 + model.width].fill(0.0)));
        let large = 0.99 * model.reply.bound / model.out_scale;
        assert!(large * large * model.out_scale * model.out_scale > model.reply.square.1);
        assert!(changed(&|rows| rows[0][..model.width].fill(large)));
        // The whole reply scaled, as a wrong scale would leave it, or nothing but noise.
        assert!(changed(&|rows| rows.iter_mut().flatten().for_each(|v| *v *= 64.0)));
        assert!(changed(&|rows| rows.iter_mut().flatten().for_each(|v| *v /= 64.0)));
        assert!(changed(&|rows| rows.iter_mut().flatten().enumerate().for_each(|(i, v)| *v = ((i * 7919 % 1009) as f64 - 504.0) * 1e4)));
        // What the spare slots of a lane hold is not read: the vector is the same.
        let mut spare = honest.clone();
        spare[0][model.width..model.lane].fill(123.0);
        assert_eq!(model.vector(&spare).unwrap().0, model.vector(&honest).unwrap().0);
    }
}

/// Which files are an encoder's. The file is the server's to send: a tagger's is not
/// taken for an encoder's, a pooling or a layout this client does not know is refused,
/// and what the file says of a reply narrows the widest band and never widens it.
#[test]
fn a_file_that_is_not_an_encoders_is_refused_and_no_file_widens_the_band() {
    let folder = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
    let filed = std::fs::read(folder.join("encoder/p128/client-model.bin")).unwrap();
    let with = |say: &dyn Fn(&mut Value), version: u32, constants: &[(&str, f64)]| {
        let mut file = filed.clone();
        file[4..8].copy_from_slice(&version.to_le_bytes());
        let length = u32::from_le_bytes(file[8..12].try_into().unwrap()) as usize;
        let mut header: Value = serde_json::from_slice(&file[12..12 + length]).unwrap();
        let entry = header["sections"]["constants"].clone();
        let at = entry["offset"].as_u64().unwrap() as usize;
        for (name, value) in constants {
            let index = entry["names"].as_array().unwrap().iter().position(|n| n == name).unwrap();
            file[at + 8 * index..at + 8 * index + 8].copy_from_slice(&value.to_le_bytes());
        }
        say(&mut header);
        let new = header.to_string();
        assert!(new.len() <= length);
        file[12..12 + length].copy_from_slice(format!("{new:<length$}").as_bytes());
        EncoderModel::from_bytes(&file)
    };
    let model = with(&|_| {}, 3, &[]).unwrap();
    assert_eq!((model.lanes, model.streams, model.carries), (128, 2, 1));
    assert!(model.reply.bound < 20.0 && model.reply.square.0 > 0.01 && model.reply.square.1 < 2.0);
    // A tagger's file, and an encoder's said to be a tagger's.
    assert!(EncoderModel::from_bytes(&std::fs::read(folder.join("client-model.bin")).unwrap()).is_err());
    assert!(crate::model::ClientModel::from_bytes(&filed).is_err());
    assert!(with(&|_| {}, 2, &[]).is_err());
    assert!(with(&|h| h["kind"] = "tagger".into(), 3, &[]).is_err());
    // A pooling it does not know; streams that are not the lanes; more than the service reads.
    assert!(with(&|h| h["pooling"] = "mean".into(), 3, &[]).is_err());
    assert!(with(&|h| h["streams"] = 4.into(), 3, &[]).is_err());
    assert!(with(&|h| h["streams"] = Value::Null, 3, &[]).is_err());
    assert!(with(&|h| h["lanes"] = 100.into(), 3, &[]).is_err());
    assert!(with(&|h| h["width"] = 512.into(), 3, &[]).is_err());
    // A file that asks for a wider band than any model's gets the widest and no more;
    // one whose range is empty is refused.
    let wide = with(&|_| {}, 3, &[("reply_bound", 1e30), ("reply_square_low", 1e-30), ("reply_square_high", 1e30)]).unwrap();
    assert_eq!((wide.reply.bound, wide.reply.square), (BOUND_LIMIT, SQUARE_LIMITS));
    assert!(with(&|_| {}, 3, &[("reply_square_low", 5.0)]).is_err());
    assert!(with(&|_| {}, 3, &[("reply_bound", f64::NAN)]).is_err());
    assert!(with(&|_| {}, 3, &[("out_scale", 0.0)]).is_err());
    // Only what a ciphertext may carry for an encoder: two rows, or one.
    assert_eq!(with(&|h| h["carries"] = 7.into(), 3, &[]).unwrap().carries, 1);
    assert_eq!(with(&|h| h["carries"] = Value::Null, 3, &[]).unwrap().carries, 0);
}

/// A vector shows nothing of itself, and is wiped when it goes.
#[test]
fn a_vector_shows_nothing_of_itself() {
    let (_, fixture) = set("p64");
    let vector = unit(numbers(&fixture["texts"][0]["vector"])).unwrap();
    assert_eq!(format!("{vector:?}"), "Vector(384 numbers that stay on the device)");
    // Numbers that cannot be a direction are no vector.
    assert!(unit(vec![0.0; 384]).is_none() && unit(vec![f64::NAN; 384]).is_none() && unit(Vec::new()).is_none());
    // Wiped: the numbers are not left in memory the library gave back.
    let mut numbers = vec![0.5; 4];
    wipe(&mut numbers);
    assert_eq!(numbers, [0.0; 4]);
    // Pooled: vectors of one width, and at least one.
    assert!(Vector::pooled(&[]).is_none());
    assert!(Vector::pooled(&[(unit(vec![1.0; 4]).unwrap(), 3), (unit(vec![1.0; 8]).unwrap(), 3)]).is_none());
}

/// The rule a vector is released by. A file has to state that its error was measured, on
/// enough texts and within what the library's noise was sized for; it may ask for more
/// noise or a coarser grid and never for less; its mean error vector is a small one.
#[test]
fn a_vector_is_released_only_by_the_librarys_rule_or_a_coarser_one() {
    use support::{measured, model_bytes, with_release};
    let plain = model_bytes("p64");
    let read = |release: Value, mean: Option<&[f32]>| EncoderModel::from_bytes(&with_release(&plain, release, mean)).unwrap();
    // The fixture's own file states nothing: no vector is released from it.
    let refused = EncoderModel::from_bytes(&plain).unwrap().release_rule().unwrap_err().to_string();
    assert!(refused.contains("states no measurement") && refused.contains("no vector is released"), "{refused}");
    // Measured as asked: the library's noise and grid.
    let model = read(measured(), None);
    let rule = model.release_rule().unwrap();
    assert_eq!((rule.noise, rule.step), (RELEASE_NOISE, RELEASE_STEP));
    // Everything else the file is, it still is.
    assert_eq!(model.rows(&[101, 102]).unwrap(), EncoderModel::from_bytes(&plain).unwrap().rows(&[101, 102]).unwrap());
    let with = |change: &dyn Fn(&mut Value)| {
        let mut stated = measured();
        change(&mut stated);
        read(stated, None)
    };
    // A file that asks for less gets the library's; one that asks for more gets what it asks.
    let finer = with(&|s| { s["noise"] = 0.0.into(); s["step"] = 0.0001.into(); });
    assert_eq!((finer.release_rule().unwrap().noise, finer.release_rule().unwrap().step), (RELEASE_NOISE, RELEASE_STEP));
    let coarser = with(&|s| { s["noise"] = 0.02.into(); s["step"] = 0.04.into(); });
    assert_eq!((coarser.release_rule().unwrap().noise, coarser.release_rule().unwrap().step), (0.02, 0.04));
    assert!(with(&|s| s["noise"] = 5.0.into()).release_rule().is_err());
    // Too few texts, a number missing, more error than the noise was sized for.
    for refused in [
        with(&|s| s["texts"] = 999.into()),
        with(&|s| s["texts"] = Value::Null),
        with(&|s| s["error_rms"] = Value::Null),
        with(&|s| s["error_rms"] = (1.01 * RELEASE_ERROR.0).into()),
        with(&|s| s["error_p999"] = (1.01 * RELEASE_ERROR.1).into()),
        with(&|s| s["error_max"] = (1.01 * RELEASE_ERROR.2).into()),
        with(&|s| s["error_max"] = (-1.0).into()),
        read(Value::Null, None),
        read("measured".into(), None),
    ] {
        assert!(refused.release_rule().is_err());
    }
    // A mean error vector: one of the model's width, of numbers the size of an error.
    let small = vec![0.004f32; 384];
    assert!(read(measured(), Some(&small)).release_rule().is_ok());
    assert!(read(measured(), Some(&small[..100])).release_rule().is_err());
    assert!(read(measured(), Some(&vec![0.021f32; 384])).release_rule().is_err());
    assert!(read(measured(), Some(&vec![f32::NAN; 384])).release_rule().is_err());
}

/// What is released: each coordinate with the mean error off, noise added, on the grid, in
/// a signed byte. With the noise's draws at nothing it is the rounding alone; with real
/// draws its spread is the noise's and the grid's and no smaller, and no two releases of
/// one vector are the same.
#[test]
fn a_released_vector_is_noised_and_rounded() {
    use support::{measured, model_bytes, with_release};
    let mean: Vec<f32> = (0..384).map(|i| if i == 3 { 0.016 } else { 0.0 }).collect();
    let model = EncoderModel::from_bytes(&with_release(&model_bytes("p64"), measured(), Some(&mean))).unwrap();
    let rule = model.release_rule().unwrap();
    let (_, fixture) = set("p64");
    let vector = unit(numbers(&fixture["texts"][0]["vector"])).unwrap();
    // Draws that make both Gaussians nothing: a radius of none.
    let mut nothing = |bytes: &mut [u8]| bytes.fill(0xff);
    let released = vector.released(rule, &mut nothing);
    assert_eq!((released.values.len(), released.step), (384, RELEASE_STEP));
    for (i, (value, exact)) in released.values.iter().zip(&vector.0).enumerate() {
        let wanted = ((exact - f64::from(mean[i])) / RELEASE_STEP).round();
        assert_eq!(f64::from(*value), wanted, "coordinate {i}");
    }
    // A vector far outside a byte's reach is held to the byte.
    let far = Vector(vec![5.0, -5.0, 0.0, 1.98]);
    assert_eq!(far.released(rule, &mut nothing).values, [127, -127, 0, 126]);
    // Real draws (a generator of the test's own, for a spread that can be held).
    let mut state = 0x9e37_79b9_7f4a_7c15u64;
    let mut random = |bytes: &mut [u8]| {
        for chunk in bytes.chunks_mut(8) {
            state = state.wrapping_add(0x9e37_79b9_7f4a_7c15);
            let mut z = state;
            z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
            z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
            chunk.copy_from_slice(&(z ^ (z >> 31)).to_le_bytes()[..chunk.len()]);
        }
    };
    let (mut sum, mut squares, mut count) = (0.0, 0.0, 0.0);
    let mut seen = std::collections::BTreeSet::new();
    for _ in 0..200 {
        let released = vector.released(rule, &mut random);
        for (i, (value, exact)) in released.values.iter().zip(&vector.0).enumerate() {
            let off = f64::from(*value) * released.step - (exact - f64::from(mean[i]));
            sum += off;
            squares += off * off;
            count += 1.0;
        }
        seen.insert(released.values);
    }
    let (mean_off, spread) = (sum / count, (squares / count).sqrt());
    // The noise and the grid together: the root of their squares, the grid's being a
    // twelfth of its step's.
    let wanted = (RELEASE_NOISE.powi(2) + RELEASE_STEP.powi(2) / 12.0).sqrt();
    assert!(mean_off.abs() < 0.0002, "off by {mean_off} on average");
    assert!((spread / wanted - 1.0).abs() < 0.03, "a spread of {spread}, not {wanted}");
    assert_eq!(seen.len(), 200);
    // What leaves says its numbers; what stays still says none.
    assert!(format!("{:?}", vector.released(rule, &mut random)).contains("values"));
    assert_eq!(format!("{vector:?}"), "Vector(384 numbers that stay on the device)");
}
