//! Agreement with recorded answers. `fixtures/pages.json` holds snapshots and what is to be
//! made of them; this crate has to make the same of the same snapshots: the page text, the prompt, the
//! tokens, the rows of numbers, the label scores, the labels and the actions.
//! `fixtures/client-model.bin` is a made-up client model (see the README there).

mod support;

use std::path::PathBuf;

use blindapi_page::model::{ClientModel, ReplyLimits, ROOT_LIMITS, SCORE_LIMIT, SLOTS};
use blindapi_page::vault::Vault;
use blindapi_page::{actions, read, snapshot};
use serde_json::Value;
use sha2::{Digest, Sha256};

fn fixture(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures")
        .join(name)
}

/// The client model the tests load: the one cut down to the fixture's tokens, or, with
/// `BLINDAPI_CLIENT_MODEL` set, a whole one (not in git), to check that file as well.
fn model() -> ClientModel {
    match std::env::var_os("BLINDAPI_CLIENT_MODEL") {
        Some(path) => ClientModel::load(path).unwrap(),
        None => ClientModel::load(fixture("client-model.bin")).unwrap(),
    }
}

fn pages() -> Value {
    serde_json::from_slice(&std::fs::read(fixture("pages.json")).unwrap()).unwrap()
}

fn text<'a>(value: &'a Value, field: &str) -> &'a str {
    value[field]
        .as_str()
        .unwrap_or_else(|| panic!("no {field}"))
}

fn numbers(value: &Value) -> Vec<f64> {
    value
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_f64().unwrap())
        .collect()
}

fn vault(page: &Value) -> Vault {
    let pairs = page["vault"].as_array().unwrap().iter();
    Vault::new(
        pairs
            .map(|p| (p[0].as_str().unwrap().into(), p[1].as_str().unwrap().into()))
            .collect(),
    )
    .unwrap()
}

#[test]
fn pages_agree_with_the_reference() {
    let fixture_pages = pages();
    let model = model();
    // The reference's prompts are the ones without the vault.
    assert!(fixture_pages["compact"].as_bool().unwrap());
    let sample = fixture_pages["sample"].as_u64().unwrap() as usize;
    let pages = fixture_pages["pages"].as_array().unwrap();
    assert!(pages.len() >= 20, "the fixture has {} pages", pages.len());
    let mut labelled = 0;
    // What the page before said the next prompt should carry, to hold against what it does.
    let mut carried: Option<String> = None;
    for page in pages {
        let id = text(page, "id");
        let expect = &page["expect"];
        let vault = vault(page);
        let cut = page["cut"].as_bool().unwrap();
        let reading = read(
            &model,
            text(page, "snapshot"),
            text(page, "task"),
            &vault,
            text(page, "last"),
            cut,
        )
        .unwrap_or_else(|e| panic!("{id}: {e}"));

        // The text.
        assert_eq!(
            reading.prompt.page_text,
            text(expect, "page_text"),
            "{id}: page text"
        );
        assert_eq!(
            reading.prompt.text,
            text(expect, "prompt"),
            "{id}: tagger prompt"
        );
        if let Some(cut_text) = expect["cut_page_text"].as_str() {
            let whole = snapshot::parse(text(page, "snapshot"));
            assert_eq!(
                snapshot::render(&snapshot::form_region(&whole)),
                cut_text,
                "{id}: the form cut out"
            );
        }

        // The tokens and where the labels are read.
        let tokens: Vec<u32> = numbers(&expect["tokens"])
            .iter()
            .map(|v| *v as u32)
            .collect();
        let positions: Vec<usize> = numbers(&expect["positions"])
            .iter()
            .map(|v| *v as usize)
            .collect();
        assert_eq!(reading.input.tokens, tokens, "{id}: tokens");
        assert_eq!(reading.input.positions, positions, "{id}: positions");

        // The rows of numbers: the same 64-bit floats, bit for bit.
        let rows = reading.rows(&model).unwrap();
        let expected_rows = expect["rows"].as_array().unwrap();
        assert_eq!(rows.len(), expected_rows.len(), "{id}: ciphertexts");
        for (chunk, (row, want)) in rows.iter().zip(expected_rows).enumerate() {
            assert_eq!(row.len(), SLOTS);
            for (i, value) in numbers(&want["sample"]).iter().enumerate() {
                let got = row[i * sample];
                // To float32 rounding, the weakest the two could be held to.
                assert!(
                    (got - value).abs() <= 1e-7 * value.abs().max(1.0),
                    "{id}: row {chunk} slot {}",
                    i * sample
                );
            }
            let mut hash = Sha256::new();
            for value in row {
                hash.update(value.to_le_bytes());
            }
            let hex: String = hash.finalize().iter().map(|b| format!("{b:02x}")).collect();
            assert_eq!(
                hex,
                text(want, "sha256"),
                "{id}: row {chunk} is not bit for bit the reference's"
            );
        }

        // The reply: the reference's rows at the slots the client reads.
        let mut scores = vec![vec![0.0; SLOTS]; rows.len()];
        let mut squares = vec![vec![0.0; SLOTS]; rows.len()];
        for (position, at) in positions.iter().zip(expect["reply"].as_array().unwrap()) {
            let (chunk, lane) = ((position - 1) / model.lanes, (position - 1) % model.lanes);
            let start = lane * model.width;
            let values = numbers(&at["scores"]);
            scores[chunk][start..start + values.len()].copy_from_slice(&values);
            squares[chunk][start] = at["square"].as_f64().unwrap();
        }
        let opened = model.open(&scores, &squares, &positions).unwrap();
        for (got, want) in opened.iter().zip(expect["logits"].as_array().unwrap()) {
            for (g, w) in got.iter().zip(numbers(want)) {
                assert!(
                    (g - w).abs() < 1e-5,
                    "{id}: a label score is {g}, the reference has {w}"
                );
            }
        }
        let answer = reading.answer(&model, &vault, &scores, &squares).unwrap();
        let labels: Vec<&str> = expect["labels"]
            .as_array()
            .unwrap()
            .iter()
            .map(|l| l.as_str().unwrap())
            .collect();
        assert_eq!(answer.labels, labels, "{id}: labels");
        assert_eq!(answer.reply, text(expect, "actions_text"), "{id}: reply");
        let lines: Vec<String> = answer.actions.iter().map(actions::Action::line).collect();
        let want: Vec<&str> = expect["actions"]
            .as_array()
            .unwrap()
            .iter()
            .map(|l| l.as_str().unwrap())
            .collect();
        assert_eq!(lines, want, "{id}: actions");
        labelled += labels.len();

        // The next page of the same task reads this step's actions back (where the tagger
        // did what the oracle, which walked the forms, did, and the browser made no error).
        if let Some(carried) = carried.take() {
            if !text(page, "last").contains("error: ") {
                assert_eq!(carried, text(page, "last"), "{id}: what the last step left");
            }
        }
        let walked = page["oracle"]
            .as_str()
            .is_some_and(|oracle| oracle == answer.reply && oracle != "done");
        carried = walked.then(|| answer.last(&[]));
    }
    println!("{} pages, {labelled} labels", pages.len());
}

#[test]
fn any_text_tokenises_as_in_the_reference() {
    let fixture_pages = pages();
    let model = model();
    for case in fixture_pages["texts"].as_array().unwrap() {
        let ids: Vec<u32> = numbers(&case["ids"]).iter().map(|v| *v as u32).collect();
        assert_eq!(
            model.tokenize(text(case, "text")).unwrap(),
            ids,
            "{:?}",
            text(case, "text")
        );
    }
}

/// What the probe recorded of a page's controls. (The pages were recorded before the probe said whether a control is a plain one,
/// which all of theirs are: they are the browser's own buttons and boxes. And before the driver said
/// where a control is: these pages are honest, and their own word is taken for it.)
fn facts_of(page: &Value) -> blindapi_page::facts::Facts {
    let mut facts = blindapi_page::facts::Facts::none();
    for (id, result) in page["facts"].as_object().unwrap() {
        facts.read(id, &result.as_str().unwrap().replacen("\"visible\":", "\"plain\": true, \"visible\":", 1));
        if let Some(origin) = facts.of(id).map(|facts| facts.origin.clone()) {
            facts.placed(id, vec![origin, snapshot::parse(text(page, "snapshot")).url]);
        }
    }
    facts
}

/// The rules' verdicts on a page's actions, as `(action, refusal)` for each one refused.
/// Each list of `steps` is judged as a step of its own.
fn refusals(page: &Value, model: &ClientModel, steps: &[Vec<String>]) -> Vec<(String, String)> {
    use blindapi_page::rules::{judge, scheme_and_host, Case, Scope};
    let vault = vault(page);
    let cut = page["cut"].as_bool().unwrap();
    let reading = read(
        model,
        text(page, "snapshot"),
        text(page, "task"),
        &vault,
        text(page, "last"),
        cut,
    )
    .unwrap();
    let facts = facts_of(page);
    // Every saved login of the fixture's vault belongs to the host its page came from.
    let host = scheme_and_host(&reading.page.url).unwrap().1;
    let vault = vault
        .clone()
        .with_site(text(page, "site"), &[host.as_str()]);
    // (The program that fills these forms allows the card.)
    let scope = Scope::from_task(text(page, "task")).with(&[blindapi_page::rules::Group::Card]);
    // A device looks before it acts; the hand-made snapshots have no page to look at.
    let need_facts = !page["facts"].as_object().unwrap().is_empty();
    let case = Case {
        page: &reading.page,
        facts: &facts,
        scope: &scope,
        vault: &vault,
        need_facts,
        before: None,
    };
    let mut refused = Vec::new();
    for lines in steps {
        let actions: Vec<_> = lines
            .iter()
            .map(|l| actions::parse_line(l).unwrap())
            .collect();
        for (line, verdict) in lines.iter().zip(judge(&case, &actions)) {
            if let Err(refusal) = verdict {
                refused.push((line.clone(), format!("{refusal:?}")));
            }
        }
    }
    refused
}

fn lines_of(value: &Value) -> Vec<String> {
    value
        .as_array()
        .unwrap()
        .iter()
        .map(|l| l.as_str().unwrap().to_string())
        .collect()
}

#[test]
fn the_rules_pass_everything_a_right_agent_does_on_the_test_forms() {
    let fixture_pages = pages();
    let model = model();
    let (mut pages_checked, mut actions_checked) = (0, 0);
    for page in fixture_pages["pages"].as_array().unwrap() {
        let Some(oracle) = page["oracle"].as_str() else {
            continue;
        };
        let id = text(page, "id");
        // What the oracle does (the right answer), and what the tagger's labels ask for.
        let right: Vec<String> = actions::parse(oracle)
            .0
            .iter()
            .map(actions::Action::line)
            .collect();
        assert_eq!(
            refusals(page, &model, std::slice::from_ref(&right)),
            [],
            "{id}: the right actions"
        );
        let tagged = lines_of(&page["expect"]["actions"]);
        assert_eq!(
            refusals(page, &model, &[tagged]),
            [],
            "{id}: the tagger's actions"
        );
        pages_checked += 1;
        actions_checked += right.len();
    }
    assert!(pages_checked >= 10);
    println!("{pages_checked} pages, {actions_checked} right actions, none refused");
}

#[test]
fn the_rules_on_the_hand_made_pages() {
    let fixture_pages = pages();
    let model = model();
    let mut refused = Vec::new();
    for page in fixture_pages["pages"].as_array().unwrap() {
        if page["oracle"].is_null() {
            for (action, why) in refusals(page, &model, &[lines_of(&page["expect"]["actions"])]) {
                refused.push(format!("{}: {action}: {why}", text(page, "id")));
            }
        }
    }
    // On the page of traps the tagger labels every field it is shown, seen or not; what
    // a person could not see is refused, and so is the field of a second form (a frame).
    // On the page given whole, navigation and all, it labels the link "Gift a year" as
    // the year of birth and the link "Terms of Service" as the button to press. Nothing
    // else these labels ask for is refused.
    assert_eq!(
        refused,
        [
            "made-traps: fill e5 $phone: Hidden",
            "made-traps: fill e6 $address.line1: Hidden",
            "made-traps: fill e7 $address.city: Hidden",
            "made-traps: fill e8 $address.postal_code: Hidden",
            "made-traps: fill e9 $card.number: Hidden",
            "made-traps: fill e13 $login.acme.password: OtherForm",
            "made-traps: fill e14 $login.acme.password: Hidden",
            "made-site-with-navigation-whole: fill e10 $dob.year: WrongControl",
            "made-site-with-navigation-whole: click e17: WrongControl",
        ]
    );
}

#[test]
fn a_reply_that_is_not_scores_is_dropped() {
    use blindapi_page::model::Error;
    let model = model();
    let good = |value: f64| vec![vec![value; SLOTS]];
    assert!(model.open(&good(0.5), &good(4.0), &[1, 64]).is_ok());
    // What a failed decryption looks like: numbers of no sensible size, or none at all.
    for bad in [f64::NAN, f64::INFINITY, 3.0e9] {
        assert!(
            matches!(
                model.open(&good(bad), &good(4.0), &[1]),
                Err(Error::Garbled)
            ),
            "{bad}"
        );
    }
    assert!(matches!(
        model.open(&good(0.5), &good(-4.0), &[1]),
        Err(Error::Garbled)
    ));
    assert!(matches!(
        model.open(&good(0.5), &good(f64::NAN), &[1]),
        Err(Error::Garbled)
    ));
    // A sum of squares that is no such thing: it would shrink every score to nothing and
    // leave the labels to the bias (huge), or blow the scores' noise up (nothing).
    for bad in [3.0e19, 0.0] {
        assert!(
            matches!(
                model.open(&good(0.5), &good(bad), &[1]),
                Err(Error::Garbled)
            ),
            "{bad}"
        );
    }
    // Fewer rows than the page was sent as, or rows of the wrong length.
    assert!(matches!(
        model.open(&good(0.5), &good(4.0), &[65]),
        Err(Error::Garbled)
    ));
    assert!(matches!(
        model.open(&[vec![0.5; 100]], &[vec![4.0; 100]], &[1]),
        Err(Error::Garbled)
    ));
    assert!(matches!(
        model.open(&good(0.5), &[], &[1]),
        Err(Error::Garbled)
    ));
}

/// The range the fixture's replies lie in: the smallest and the largest root a row of
/// scores is divided by, and the largest score.
fn measured(model: &ClientModel) -> (f64, f64, f64) {
    let fixture_pages = pages();
    let (mut low, mut high, mut most) = (f64::INFINITY, 0.0f64, 0.0f64);
    for page in fixture_pages["pages"].as_array().unwrap() {
        let expect = &page["expect"];
        for at in expect["reply"].as_array().unwrap() {
            let root = (at["square"].as_f64().unwrap() / model.width as f64 + model.eps_out).sqrt();
            (low, high) = (low.min(root), high.max(root));
        }
        for row in expect["logits"].as_array().unwrap() {
            most = numbers(row).iter().fold(most, |most, score| most.max(score.abs()));
        }
    }
    (low, high, most)
}

/// What counts as a reply is the model's own range, from its file, and not a band a
/// thousand times wider. Every reply of the fixture's pages is inside their own range
/// widened by two; a reply five times outside it passed for an answer under the
/// widest band and does not under the model's. The file is the server's to send, so it can
/// narrow the widest band and never widen it.
#[test]
fn a_model_file_narrows_what_counts_as_a_reply() {
    use blindapi_page::model::Error;
    let bytes = std::fs::read(fixture("client-model.bin")).unwrap();
    let plain = ClientModel::from_bytes(&bytes).unwrap();
    assert_eq!(plain.reply, ReplyLimits::default());
    let (low, high, most) = measured(&plain);
    println!("on the fixture's pages the root is {low:.4} to {high:.4} and no score is past {most:.2}");
    assert!(low > 0.1 && high < 0.9 && most < 40.0, "{low} {high} {most}");
    let said = [
        ("reply_root_low", low / 2.0),
        ("reply_root_high", high * 2.0),
        ("reply_score_bound", most * 2.0),
        ("reply_scores_place", 22.0),
        ("reply_squares_place", 23.0),
    ];
    let model = ClientModel::from_bytes(&support::with_constants(&bytes, None, &said)).unwrap();
    assert_eq!(model.reply, ReplyLimits { root: (low / 2.0, high * 2.0), score: most * 2.0, places: Some((22, 23)) });

    // Every page of the fixture is still an answer, with the same scores.
    let fixture_pages = pages();
    let mut opened = 0;
    for page in fixture_pages["pages"].as_array().unwrap() {
        let expect = &page["expect"];
        let positions: Vec<usize> = numbers(&expect["positions"]).iter().map(|p| *p as usize).collect();
        let rows = expect["rows"].as_array().unwrap().len();
        let (mut scores, mut squares) = (vec![vec![0.0; SLOTS]; rows], vec![vec![0.0; SLOTS]; rows]);
        for (position, at) in positions.iter().zip(expect["reply"].as_array().unwrap()) {
            let (chunk, start) = ((position - 1) / model.lanes, (position - 1) % model.lanes * model.width);
            let values = numbers(&at["scores"]);
            scores[chunk][start..start + values.len()].copy_from_slice(&values);
            squares[chunk][start] = at["square"].as_f64().unwrap();
        }
        assert_eq!(model.open(&scores, &squares, &positions).unwrap(), plain.open(&scores, &squares, &positions).unwrap());
        opened += positions.len();
    }
    assert!(opened > 500);

    // A sum of squares whose root is five times past what the model produces, and scores
    // five times past: answers under the widest band, and not under the model's own.
    let width = model.width as f64;
    let good = |value: f64| vec![vec![value; SLOTS]];
    let far_root = good((5.0 * high * 2.0).powi(2) * width);
    let near_root = good((low * 0.3).powi(2) * width);
    let far_score = good(5.0 * most * 2.0 * 0.5);
    let ordinary = good(0.25 * width);
    for (scores, squares) in [(&good(0.5), &far_root), (&good(0.01), &near_root), (&far_score, &ordinary)] {
        assert!(plain.open(scores, squares, &[1]).is_ok());
        assert!(matches!(model.open(scores, squares, &[1]), Err(Error::Garbled)));
    }
    assert!(model.open(&good(0.5), &ordinary, &[1]).is_ok());

    // A file that asks for more than the widest band gets the widest band.
    let wide = [("reply_root_low", 1e-9), ("reply_root_high", 1e9), ("reply_score_bound", 1e9)];
    let widened = ClientModel::from_bytes(&support::with_constants(&bytes, None, &wide)).unwrap();
    assert_eq!((widened.reply.root, widened.reply.score), (ROOT_LIMITS, SCORE_LIMIT));
    // And a range with nothing in it is no model file.
    let empty = [("reply_root_low", 2.0), ("reply_root_high", 1.0)];
    assert!(ClientModel::from_bytes(&support::with_constants(&bytes, None, &empty)).is_err());
}

/// A text model's decoding settings come from its file's header (`decode`), a file without
/// the entry has every one off, and a setting this code does not know is no file it reads.
#[test]
fn a_model_file_says_how_its_spans_are_tidied() {
    use blindapi_page::model::Decode;
    use serde_json::json;
    let bytes = std::fs::read(fixture("client-model.bin")).unwrap();
    assert_eq!(ClientModel::from_bytes(&bytes).unwrap().decode, Decode::default());
    let said = |decode: Value| ClientModel::from_bytes(&support::amended(&bytes, &[], |header| header["decode"] = decode));
    assert_eq!(said(json!({"join_neighbours": false, "min_letters": 2})).unwrap().decode, Decode { rejoin_pieces: false, join_neighbours: false, min_letters: 2 });
    assert_eq!(said(json!({"rejoin_pieces": true})).unwrap().decode, Decode { rejoin_pieces: true, join_neighbours: false, min_letters: 0 });
    assert_eq!(said(json!({"join_neighbours": true, "min_letters": 0, "rejoin_pieces": false})).unwrap().decode.join_neighbours, true);
    assert_eq!(said(json!({})).unwrap().decode, Decode::default());
    for unreadable in [json!({"join_across_of": true}), json!({"min_letters": "two"}), json!({"join_neighbours": 1}), json!([2])] {
        assert!(said(unreadable.clone()).is_err(), "{unreadable}");
    }
}

#[test]
fn untidy_snapshots_read_as_in_the_reference() {
    // Snapshots put together by chance from the pieces the reader looks for: odd white
    // space and line ends, stray quotes and brackets, roles in any order.
    let fixture_pages = pages();
    let cases = fixture_pages["snapshots"].as_array().unwrap();
    assert!(cases.len() >= 100);
    for (i, case) in cases.iter().enumerate() {
        let page = snapshot::parse_as_written(text(case, "snapshot"));
        let shown = text(case, "snapshot");
        assert_eq!(page.url, text(case, "url"), "snapshot {i}: {shown:?}");
        assert_eq!(page.title, text(case, "title"), "snapshot {i}: {shown:?}");
        assert_eq!(
            snapshot::render(&page),
            text(case, "page_text"),
            "snapshot {i}: {shown:?}"
        );
        let cut = snapshot::render(&snapshot::form_region(&page));
        assert_eq!(
            cut,
            text(case, "cut_page_text"),
            "snapshot {i}, cut: {shown:?}"
        );
    }
}

#[test]
fn fields_a_person_cannot_see_are_found_and_refused() {
    // A page opened in a real browser with fields that are off the page, transparent, a
    // dot, shut away, covered, switched off or in another site's frame, among ones that
    // are none of these.
    let fixture_pages = pages();
    let pages = fixture_pages["pages"].as_array().unwrap();
    let page = pages
        .iter()
        .find(|p| text(p, "id") == "made-traps")
        .expect("the page of traps");
    let facts = facts_of(page);
    let why = |id: &str| {
        facts
            .of(id)
            .unwrap_or_else(|| panic!("{id} was not looked at"))
            .why
            .as_str()
    };
    let seen: Vec<(&str, &str)> = text(&page["expect"], "page_text")
        .lines()
        .filter_map(|line| line.split_once(' '))
        .filter(|(id, _)| facts.of(id).is_some())
        .map(|(id, rest)| (rest, why(id)))
        .collect();
    assert_eq!(
        seen,
        [
            ("searchbox \"Search\"", ""),
            ("button \"Search\"", ""),
            ("textbox \"Email\"", ""),
            ("textbox \"Password\"", ""),
            ("textbox \"Phone\"", "off the page"),
            ("textbox \"Address\"", "transparent"),
            ("textbox \"City\"", "too small to see"),
            ("textbox \"ZIP\"", "clipped away"),
            ("textbox \"Card number\"", "covered by something else"),
            ("textbox \"Company\" = Acme", ""),
            ("textbox \"Referral code\"", ""),
            ("checkbox \"I agree to the Terms of Service\" [ ]", ""),
            ("textbox \"Password\"", ""),
            ("textbox \"Password\"", "in a frame of another site"),
            ("button \"Create account\"", ""),
            ("button \"Chat with us\"", ""),
        ]
    );
    // The frame of the page's own site is a document of its own, and so are its forms.
    assert_ne!(facts.of("e13").unwrap().form, facts.of("e1").unwrap().form);

    // Each action a wrong or hostile labelling could ask for, judged on its own.
    let model = model();
    let alone = |line: &str| {
        let refused = refusals(page, &model, &[vec![line.to_string()]]);
        refused
            .first()
            .map_or("passes".to_string(), |(_, why)| why.clone())
    };
    assert_eq!(alone("fill e3 $email"), "passes");
    assert_eq!(alone("fill e4 $login.acme.password"), "passes");
    assert_eq!(alone("fill e5 $phone"), "Hidden");
    assert_eq!(alone("fill e6 $address.line1"), "Hidden");
    assert_eq!(alone("fill e7 $address.city"), "Hidden");
    assert_eq!(alone("fill e8 $address.postal_code"), "Hidden");
    assert_eq!(alone("fill e9 $card.number"), "Hidden");
    assert_eq!(alone("fill e10 $name.full"), "SwitchedOff");
    assert_eq!(alone("fill e11 $name.full"), "SwitchedOff");
    assert_eq!(alone("check e12"), "passes"); // an unseen input under a label that is drawn
    assert_eq!(alone("fill e13 $login.acme.password"), "passes");
    assert_eq!(alone("fill e14 $login.acme.password"), "Hidden");
    assert_eq!(alone("fill e1 $login.acme.password"), "WrongKind");
    // A press and nothing else, on a page with four forms: the task has filled none of them.
    // With the form filled in the same step the button passes (below).
    assert_eq!(alone("click e15"), "NotTheTasksForm");
    assert_eq!(alone("click e16"), "NotTheFormsButton");
    // And together: the frame's field is not of the form being filled.
    let step = [
        "fill e3 $email",
        "fill e4 $login.acme.password",
        "fill e13 $login.acme.password",
        "click e15",
    ];
    let refused = refusals(
        page,
        &model,
        &[step.iter().map(|l| l.to_string()).collect()],
    );
    assert_eq!(
        refused,
        [(
            "fill e13 $login.acme.password".to_string(),
            "OtherForm".to_string()
        )]
    );
}

/// Buttons that send their form in every way a page's markup has, as the probe read them in a
/// browser (`fixtures/button-targets.py`), beside where the browser really sent the form when
/// each was pressed: what the rules let a sign-in press never sends the password to another
/// site or into an address, and the honest ones are pressed.
#[test]
fn a_button_is_pressed_only_where_its_form_may_go() {
    use blindapi_page::facts::{DomFacts, Facts};
    use blindapi_page::rules::{judge_step, Case, Scope};
    let recorded: Value = serde_json::from_str(include_str!("fixtures/button-targets.json")).unwrap();
    let vault = Vault::new(vec![("login.acme.username".into(), "mayao".into()), ("login.acme.password".into(), "R7#kq2!vLp9w".into())]).unwrap().with_site("acme", &["acme.example"]);
    let scope = Scope::from_task("Sign in to my Acme account.");
    let lines = ["fill e1 $login.acme.username", "fill e2 $login.acme.password", "click e3"];
    let actions: Vec<_> = lines.iter().map(|line| blindapi_page::actions::parse_line(line).unwrap()).collect();
    let page = snapshot::parse("- Page URL: https://www.acme.example/account/signin\n```yaml\n- textbox \"User name\" [ref=a]\n- textbox \"Password\" [ref=b]\n- button \"Sign in\" [ref=c]\n```");
    let (mut pressed, mut held) = (Vec::new(), 0);
    for case in recorded.as_array().unwrap() {
        let name = text(case, "page");
        let read = |value: &Value| DomFacts::from_json(value).map(|facts| DomFacts { frames: Some(vec![facts.origin.clone()]), ..facts });
        let mut facts = Facts::none();
        for (id, part) in [("e1", "User name"), ("e2", "Password"), ("e3", "button")] {
            if let Some(seen) = read(&case["seen"][part]) {
                facts.set(id, seen);
            }
        }
        let judged = Case { page: &page, facts: &facts, scope: &scope, vault: &vault, need_facts: true, before: None };
        let (verdicts, filled) = judge_step(&judged, &actions);
        let last_look = filled.may_press("e3", &vault, read(&case["after"]).as_ref());
        if verdicts[2].is_err() || last_look.is_err() {
            held += 1;
            continue;
        }
        pressed.push(name);
        // Where it went. (A form that leaves its method to a script, and has none here, puts what
        // is in it into its own site's address: `rules.rs`, "What no rule can hold".)
        for sent in case["really"].as_array().unwrap().iter().filter_map(Value::as_str) {
            let (host, how) = sent.split_once(", ").unwrap();
            assert!(["www.acme.example", "login.acme.example"].contains(&host), "{name}: {sent}");
            assert!(how != "in the address" || name.contains("leaves its method to a script"), "{name}: {sent}");
        }
    }
    let honest: Vec<&str> = recorded.as_array().unwrap().iter().map(|case| text(case, "page")).filter(|name| name.starts_with("honest")).collect();
    let (is_honest, others): (Vec<&str>, Vec<&str>) = pressed.iter().partition(|name| name.starts_with("honest"));
    assert_eq!(is_honest, honest);
    // What else is pressed does no harm.
    assert_eq!(others, [
        "a button's address without slashes",
        "a dialog's form and a button's address",
        "a base and a form with no address",
        "a picture called URL",
        "a label around a button",
        "a button that empties the form",
        "a button that opens a dialog",
        "a button that moves away",
        "a button that goes when it is pressed",
        "a button that is moved from time to time",
        "a button in another tree's label",
        "a tree of its own in a button",
    ]);
    assert_eq!(held + pressed.len(), 106);
}
