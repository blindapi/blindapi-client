//! The device's half of an encoder (Cascade, Amber), with no network in it: texts become
//! ciphertexts ([`EncoderKeys::seal`]), the reply's ciphertexts become the texts' vectors
//! ([`EncoderKeys::open`]), and the vectors become labels ([`Teaching`], [`sort`]). Between
//! them the bytes travel; [`crate::Device::teach`] and [`crate::Device::classify`] do that.
//!
//! # What leaves the device
//!
//! For Cascade labels, in the caller's own words, and nothing else of what was decrypted: not a
//! text's vector, not a score against a label, not a margin or how sure the answer is. A vector
//! is 384 numbers computed from a decryption, and a decrypted number says something about the
//! secret key (`blindapi_page::encoder`, the module's first comment; the rule is that none
//! leaves a device as it was decrypted). So the comparison is made here: the device holds a
//! head for each set of labels it was taught ([`blindapi_page::head::Head`], fitted here to the
//! examples' vectors and kept in the device's own store as the secret key is) and answers with
//! a text's label, or the first few in order.
//!
//! For Amber the vector itself, with noise and rounded by the device's own rule
//! ([`crate::embed`]), and under a key of its own.
//!
//! Nothing here returns a [`Vector`] to a caller of the library's calls, and a `Vector` gives
//! no number to whoever holds one.
//!
//! # What is sent, and what is counted
//!
//! To the server every text is a page of its own: a window of at
//! most `lanes - 2` tokens, padded to `lanes`, as `streams` rows. A request holds as many
//! as the service takes rows; two texts of a 64-token model share a ciphertext where the
//! model file allows it, and a longer model's text has its ciphertexts to itself. The reply
//! is one ciphertext for each one sent.
//!
//! Each text of a request is one page of the key's budget and, if what came back for it is
//! not a reply, one failed reply ([`crate::tally`]): a text of four streams counts one, a
//! long text cut into four windows counts four. A text whose reply did not open has no
//! vector; the library does not send it again by itself under that key (`unanswered.md`), and
//! nothing sent afterwards depends on it.

use std::sync::Arc;

use blindapi_crypto::ct::carries;
use blindapi_crypto::{Chain, Ciphertext, Sealer, Secret};
use blindapi_page::encoder::{EncoderModel, Vector, Window, WINDOWS};
use blindapi_page::head::{Examples, Head};
use blindapi_page::model::SLOTS;
use zeroize::Zeroize;

use crate::class::Class;
use crate::error::Error;
use crate::model_files::ModelFile;
use crate::step::{opened, Sealed};
use crate::text::TextProgress;

/// What an encoder's texts need of the device: the release's chain and model, and the
/// secret key of the model's class made ready for sealing and opening. They seal and open
/// for that class alone, and no other class's key is taken ([`Class`]).
pub struct EncoderKeys {
    pub model: EncoderModel,
    sealer: Sealer<Arc<Chain>>,
    /// `spans` (a text's label leaves) or `embeddings` (its noised vector does): each
    /// has a secret key of its own, and these are the keys of one of them.
    class: Class,
}

/// What each ciphertext of a request of `texts` texts carries (its word). Every one says its rows are pages of their own. Two texts of one stream
/// share a ciphertext where `allowed` has the bit for two; a text of several streams has
/// its ciphertexts to itself, two streams to each where allowed.
pub fn encoder_words(texts: usize, streams: usize, allowed: u32) -> Vec<u32> {
    let two = allowed & carries::TWO != 0;
    // Rows that may share ciphertexts with each other: every text of one stream, or the
    // streams of one text.
    let (groups, rows) = if streams == 1 { (1, texts) } else { (texts, streams) };
    let mut words = Vec::new();
    for _ in 0..groups {
        let mut at = 0;
        while at < rows {
            let pair = two && at + 1 < rows;
            words.push(carries::APART | if pair { carries::TWO } else { 0 });
            at += if pair { 2 } else { 1 };
        }
    }
    words
}

impl EncoderKeys {
    /// From the release's `params.txt`, its client model file and the device's secret key
    /// for that chain and for `class`, `spans` or `embeddings`. The chain is read as a
    /// device reads one: only a `params.txt` this library carries by its hash.
    pub fn new(class: Class, params: &str, client_model: &[u8], secret: &Secret) -> Result<EncoderKeys, Error> {
        EncoderKeys::on(class, Chain::pinned(params).map_err(Error::Unusable)?, &ModelFile::any(client_model)?, secret)
    }

    /// The same for a chain already read.
    pub(crate) fn on(class: Class, chain: Chain, client_model: &ModelFile, secret: &Secret) -> Result<EncoderKeys, Error> {
        // An encoder's texts are sealed and opened under the key of an encoder's class and
        // no other: `spans`, or `embeddings` for a model whose vectors leave the device.
        if class != Class::Embeddings {
            Class::Spans.only(class, "a text's vector")?;
        }
        let model = client_model.encoder()?;
        if chain.slots != SLOTS || chain.fresh.is_none() {
            return Err(Error::Unusable("the release's chain does not say how to hold the model's rows".into()));
        }
        let sealer = Sealer::new(Arc::new(chain), secret).map_err(Error::Unusable)?;
        Ok(EncoderKeys { model, sealer, class })
    }

    pub fn class(&self) -> Class {
        self.class
    }

    pub fn chain(&self) -> &Chain {
        self.sealer.chain()
    }

    /// The most texts one request holds when the service takes `rows` rows in a request.
    pub fn texts_in(&self, rows: usize) -> usize {
        rows / self.model.streams
    }

    /// Texts sealed as one request: each window's rows, a ciphertext for each or for two as
    /// [`encoder_words`] has it. The rows are wiped once they are sealed.
    pub fn seal(&self, windows: &[Window]) -> Result<Sealed, Error> {
        let mut rows = Vec::with_capacity(windows.len() * self.model.streams);
        for window in windows {
            rows.extend(self.model.rows(&window.tokens)?);
        }
        let words = encoder_words(windows.len(), self.model.streams, self.model.carries);
        let mut body = Vec::new();
        let mut sealed = Ok(());
        let mut at = 0;
        for word in &words {
            let two = word & carries::TWO != 0;
            let ct = match two {
                true => self.sealer.seal_both(&rows[at], &rows[at + 1], *word),
                false => self.sealer.seal_both(&rows[at], &[], *word),
            };
            at += if two { 2 } else { 1 };
            sealed = ct
                .map_err(Error::Unusable)
                .and_then(|ct| ct.write(&mut body).map_err(|e| Error::Unusable(e.to_string())));
            if sealed.is_err() {
                break;
            }
        }
        rows.iter_mut().for_each(|row| row.zeroize());
        sealed.map(|()| Sealed { ciphertexts: words.len(), body })
    }

    /// The reply to a request of `texts` texts: each text's vector, in the order sent, or
    /// `None` for a text whose part of the reply is not one. Which way it was not is not
    /// said, and nothing may be done with that knowledge but counting it.
    ///
    /// A reply is one ciphertext for each one sent and nothing after them; anything else
    /// and no text has a vector. Each ciphertext carries two rows exactly where the
    /// request's did (its word is then 1, and 0 otherwise: a reply's rows are never said to
    /// be pages apart), and is opened on the chain's terms, not its own, at the place in the
    /// chain the model's file names where it names one (`Sealer::open_reply`). A text's rows are then held to what the model file says a
    /// reply is ([`EncoderModel::vector`]), every stream of it, each text by its own rows.
    pub fn open(&self, texts: usize, reply: &[u8]) -> Vec<Option<Vector>> {
        opened(|| self.vectors_in(texts, reply)).unwrap_or_else(|| (0..texts).map(|_| None).collect())
    }

    fn vectors_in(&self, texts: usize, reply: &[u8]) -> Vec<Option<Vector>> {
        let words = encoder_words(texts, self.model.streams, self.model.carries);
        let mut rows: Vec<Option<Vec<f64>>> = Vec::with_capacity(texts * self.model.streams);
        let mut input = reply;
        let mut whole = true;
        for word in &words {
            let two = word & carries::TWO;
            let Some(ct) = Ciphertext::read(&mut input).ok().flatten() else {
                whole = false;
                break;
            };
            let opened = match ct.carries == two {
                true => self.sealer.open_reply(&ct, self.model.reply_place).ok(),
                false => None,
            };
            match opened {
                Some((real, imaginary)) if two != 0 => rows.extend([Some(real), Some(imaginary)]),
                Some((real, mut imaginary)) => {
                    imaginary.zeroize();
                    rows.push(Some(real));
                }
                None => rows.extend((0..1 + two as usize).map(|_| None)),
            }
        }
        let whole = whole && input.is_empty();
        let mut vectors = Vec::with_capacity(texts);
        for text in rows.chunks_mut(self.model.streams).take(if whole { texts } else { 0 }) {
            let mut own: Vec<Vec<f64>> = text.iter_mut().filter_map(Option::take).collect();
            vectors.push(match own.len() == self.model.streams {
                true => self.model.vector(&own),
                false => None,
            });
            own.iter_mut().for_each(|row| row.zeroize());
        }
        rows.iter_mut().flatten().for_each(|row| row.zeroize());
        vectors.resize_with(texts, || None);
        vectors
    }
}

/// Some texts on their way through an encoder: cut into windows, the windows sealed a
/// request at a time, and each window's vector held here once its reply has opened.
pub struct VectorTask {
    /// For each text: its first window, how many it has, and whether it ran past them.
    texts: Vec<(usize, usize, bool)>,
    windows: Vec<Window>,
    /// A vector for each window answered so far, where its reply opened.
    vectors: Vec<Option<Vector>>,
    /// Windows handed out by [`VectorTask::next`].
    sent: usize,
    unopened: usize,
}

impl VectorTask {
    /// Read `texts` for `model`. A text of more tokens than one window holds is cut into
    /// windows, [`WINDOWS`] at most; what lies past them is not sent. Nothing is sent here.
    pub fn new(model: &EncoderModel, texts: &[&str]) -> Result<VectorTask, Error> {
        VectorTask::with_limit(model, texts, WINDOWS)
    }

    /// The same with another limit on the windows one text may take (never more than
    /// [`blindapi_page::encoder::MAX_WINDOWS`]).
    pub fn with_limit(model: &EncoderModel, texts: &[&str], most: usize) -> Result<VectorTask, Error> {
        let mut task = VectorTask { texts: Vec::new(), windows: Vec::new(), vectors: Vec::new(), sent: 0, unopened: 0 };
        for text in texts {
            let cut = model.cut(text, most)?;
            task.texts.push((task.windows.len(), cut.windows.len(), cut.cut_short));
            task.windows.extend(cut.windows);
        }
        Ok(task)
    }

    /// How many windows the texts are, each a page of its own to the server and to the
    /// key's budget.
    pub fn parts(&self) -> usize {
        self.windows.len()
    }

    pub fn progress(&self) -> TextProgress {
        TextProgress { answered: self.vectors.len(), parts: self.parts() }
    }

    /// The tokens of every window, in order: what the texts are to the model. For telling
    /// a text the device has met before ([`crate::embed`]).
    pub(crate) fn tokens(&self) -> impl Iterator<Item = &[u32]> {
        self.windows.iter().map(|window| window.tokens.as_slice())
    }

    /// The same, kept by themselves.
    pub(crate) fn clone_tokens(&self) -> Vec<Vec<u32>> {
        self.tokens().map(<[u32]>::to_vec).collect()
    }

    /// Whether each text ran past its last window, in the texts' order.
    pub fn cut_short(&self) -> Vec<bool> {
        self.texts.iter().map(|text| text.2).collect()
    }

    /// The next request, sealed, and how many windows it holds (each a page of the key's
    /// budget): as many of the windows still to go as the service takes in `rows` rows.
    /// `None` when every window has been handed out. Each window is handed out once, and
    /// the reply to a request is taken before the next is asked for.
    pub fn next(&mut self, keys: &EncoderKeys, rows: usize) -> Result<Option<(Sealed, usize)>, Error> {
        if self.sent == self.parts() {
            return Ok(None);
        }
        if self.vectors.len() != self.sent {
            return Err(Error::Unusable("the reply to the last request has not been taken".into()));
        }
        let count = keys.texts_in(rows).min(self.parts() - self.sent);
        if count == 0 {
            return Err(Error::Unusable(format!(
                "one text of this model is {} rows and the backend takes {rows} in a request",
                keys.model.streams
            )));
        }
        let sealed = keys.seal(&self.windows[self.sent..self.sent + count])?;
        self.sent += count;
        Ok(Some((sealed, count)))
    }

    /// How many of the windows are answered, and how many will be with the request handed out
    /// last.
    pub(crate) fn out(&self) -> (usize, usize) {
        (self.vectors.len(), self.sent)
    }

    /// What is on its way, for the log: the windows of the request handed out last, by
    /// number, `one` of them being what a window is called.
    pub(crate) fn on_its_way(&self, one: &str) -> String {
        crate::logs::which("the text", one, self.vectors.len(), self.sent, self.parts())
    }

    /// The request handed out last is to be handed out again: it got no reply, and is sent
    /// once more under another key ([`crate::rotation`]).
    pub(crate) fn hand_out_again(&mut self) {
        self.sent = self.vectors.len();
    }

    /// The reply to the request [`VectorTask::next`] gave last. A window whose part of it
    /// does not open has no vector; nothing may be sent because of it.
    pub fn take(&mut self, keys: &EncoderKeys, reply: &[u8]) {
        let count = self.sent - self.vectors.len();
        let opened = keys.open(count, reply);
        self.unopened += opened.iter().filter(|vector| vector.is_none()).count();
        self.vectors.extend(opened);
    }

    /// How many of the windows answered so far did not open. For the device's own count of
    /// replies that failed its checks ([`crate::tally`]); nothing else may be done with it.
    pub fn unopened(&self) -> usize {
        self.unopened
    }

    /// Each text's vector, in the texts' order: its one window's, or its windows' pooled by
    /// their own tokens. `None` for a text with a window that
    /// was not sent, not answered or did not open. For this module and the device; no
    /// caller of the library is handed one.
    pub(crate) fn finish(self) -> Vec<Option<Vector>> {
        let mut vectors: Vec<Option<Vector>> = self.vectors;
        vectors.resize_with(self.windows.len(), || None);
        let mut out = Vec::with_capacity(self.texts.len());
        for (first, count, _) in &self.texts {
            let range = *first..first + count;
            let mut parts: Vec<(Vector, usize)> = vectors[range.clone()]
                .iter_mut()
                .zip(&self.windows[range])
                .filter_map(|(vector, window)| vector.take().map(|vector| (vector, window.own)))
                .collect();
            out.push(match (parts.len() == *count, *count) {
                (false, _) => None,
                (true, 1) => parts.pop().map(|(vector, _)| vector),
                (true, _) => Vector::pooled(&parts),
            });
        }
        out
    }
}

/// One label a device is taught: the caller's word for it, a sentence that describes it,
/// and texts that are examples of it. The description counts as one more example; one of
/// the two may be left out, not both.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Label {
    pub label: String,
    pub description: String,
    pub examples: Vec<String>,
}

impl Label {
    /// Labels as a caller in another language gives them: JSON, a list of
    /// `{"label", "description", "examples"}`, the last two optional.
    pub fn list(json: &str) -> Result<Vec<Label>, Error> {
        let not_labels = || Error::Unusable("labels are a list of {label, description, examples}".into());
        let given: serde_json::Value = serde_json::from_str(json).map_err(|_| not_labels())?;
        let text = |value: &serde_json::Value| match value {
            serde_json::Value::Null => Some(String::new()),
            other => other.as_str().map(str::to_string),
        };
        let one = |label: &serde_json::Value| {
            let examples = match &label["examples"] {
                serde_json::Value::Null => Some(Vec::new()),
                other => other.as_array()?.iter().map(text).collect(),
            };
            Some(Label { label: label["label"].as_str()?.to_string(), description: text(&label["description"])?, examples: examples? })
        };
        let labels: Option<Vec<Label>> = given.as_array().ok_or_else(not_labels)?.iter().map(one).collect();
        labels.ok_or_else(not_labels)
    }
}

/// What came of teaching a device a set of labels. Words and counts; nothing of a vector.
#[derive(Clone, Debug, PartialEq)]
pub struct Taught {
    pub labels: Vec<String>,
    /// For each label, the texts it was taught with: its description and its examples,
    /// less the ones whose reply did not open.
    pub taught: Vec<u32>,
    /// Texts whose reply did not open. They taught nothing. Do not send them again because
    /// of that.
    pub dropped: usize,
    /// Texts that were longer than the model reads: taught from their beginning alone.
    pub cut_short: usize,
    /// Whether the device now holds the labels. It does not when some label was left with
    /// no text at all: a head that can never name a label would sort wrongly in silence.
    pub kept: bool,
}

impl Taught {
    /// The same as plain data, for a caller in another language.
    pub fn json(&self) -> serde_json::Value {
        serde_json::json!({"labels": self.labels, "taught": self.taught, "dropped": self.dropped, "cut_short": self.cut_short, "kept": self.kept})
    }
}

/// What a text was sorted as. Labels, best first; no number.
#[derive(Clone, Debug, PartialEq)]
pub struct Sorted {
    /// The text's label.
    pub label: String,
    /// The labels after it, in order: as many as were asked for, two at the most.
    pub next: Vec<String>,
    /// The text was longer than the model reads, and was sorted by its beginning alone.
    pub cut_short: bool,
}

impl Sorted {
    /// The same as plain data, for a caller in another language: labels and a flag.
    pub fn json(&self) -> serde_json::Value {
        serde_json::json!({"label": self.label, "next": self.next, "cut_short": self.cut_short})
    }
}

/// A set of labels being taught: every example and description on its way through the
/// encoder, and afterwards the head fitted to them (`blindapi_page::head` has the rule).
pub struct Teaching {
    pub task: VectorTask,
    labels: Vec<String>,
    /// For each text of the task, the label it teaches.
    owners: Vec<usize>,
}

impl Teaching {
    /// Read the labels' examples and descriptions for `model`. Nothing is sent here. The
    /// texts go in the order of the head's rows: every label's examples as given, label by
    /// label, then every label's description.
    pub fn new(model: &EncoderModel, labels: &[Label]) -> Result<Teaching, Error> {
        let names: Vec<&str> = labels.iter().map(|label| label.label.as_str()).collect();
        // Refuses a set that is not two labels or more, each once and none empty.
        Examples::new(model, &names)?;
        let said = |text: &&String| !text.trim().is_empty();
        let (mut texts, mut owners) = (Vec::new(), Vec::new());
        for (at, label) in labels.iter().enumerate() {
            if !label.examples.iter().chain([&label.description]).any(|text| said(&text)) {
                return Err(Error::Unusable(format!(
                    "the label `{}` has neither a description nor an example; nothing was sent",
                    label.label
                )));
            }
            texts.extend(label.examples.iter().filter(said).map(String::as_str));
            owners.resize(texts.len(), at);
        }
        for (at, label) in labels.iter().enumerate() {
            texts.extend([&label.description].into_iter().filter(said).map(String::as_str));
            owners.resize(texts.len(), at);
        }
        Ok(Teaching {
            task: VectorTask::new(model, &texts)?,
            labels: names.iter().map(|name| name.to_string()).collect(),
            owners,
        })
    }

    /// The head fitted to the texts, once every request has been answered, and what to tell
    /// the caller of it. There is no head while some label has no text whose reply opened.
    /// The head is the device's to keep ([`Head::kept`]); it goes to no caller.
    pub fn finish(self, model: &EncoderModel) -> Result<(Option<Head>, Taught), Error> {
        let names: Vec<&str> = self.labels.iter().map(String::as_str).collect();
        let mut examples = Examples::new(model, &names)?;
        let cut_short = self.task.cut_short().iter().filter(|short| **short).count();
        let mut dropped = 0;
        for (vector, label) in self.task.finish().iter().zip(&self.owners) {
            match vector {
                Some(vector) => examples.add(*label, vector)?,
                None => dropped += 1,
            }
        }
        let head = examples.fit();
        let taught = Taught { labels: self.labels, taught: examples.taught(), dropped, cut_short, kept: head.is_some() };
        Ok((head, taught))
    }
}

/// A text's labels from the head a device holds and the task that carried the text: its
/// label, and after it as many more as make `most` (three at the very most, since every
/// further place tells more of the vector). `None` when the text's reply did not open.
pub fn sort(head: &Head, task: VectorTask, most: usize) -> Option<Sorted> {
    let cut_short = task.cut_short().first().copied().unwrap_or(false);
    let vector = task.finish().into_iter().next().flatten()?;
    let mut named = head.nearest(&vector, most).into_iter().map(str::to_string);
    let label = named.next()?;
    Some(Sorted { label, next: named.collect(), cut_short })
}

#[cfg(test)]
mod tests {
    use super::encoder_words;

    /// How an encoder's texts are laid out in ciphertexts.
    #[test]
    fn texts_share_ciphertexts_only_as_the_protocol_says() {
        // A 64-token model: a text alone has the word 4, two that share one the word 5.
        assert_eq!(encoder_words(1, 1, 1), [4]);
        assert_eq!(encoder_words(2, 1, 1), [5]);
        assert_eq!(encoder_words(5, 1, 1), [5, 5, 4]);
        assert_eq!(encoder_words(3, 1, 0), [4, 4, 4]);
        // A longer reach: a text of 2 streams is one ciphertext with the word 5 or two with
        // the word 4, a text of 4 two or four, and two texts never share one.
        assert_eq!(encoder_words(1, 2, 1), [5]);
        assert_eq!(encoder_words(1, 2, 0), [4, 4]);
        assert_eq!(encoder_words(2, 4, 1), [5, 5, 5, 5]);
        assert_eq!(encoder_words(1, 4, 0), [4, 4, 4, 4]);
        assert_eq!(encoder_words(2, 3, 1), [5, 4, 5, 4]);
        assert_eq!(encoder_words(0, 1, 1), Vec::<u32>::new());
        // The first normalisation is the device's already: no word has its bit.
        assert!(encoder_words(7, 1, 3).iter().all(|word| word & 2 == 0));
    }

    /// What crosses to another language: labels in, and words, counts and flags out.
    #[test]
    fn labels_cross_to_another_language_as_plain_data() {
        use super::{Label, Sorted, Taught};
        let given = r#"[{"label": "billing", "description": "Invoices.", "examples": ["Charged twice."]}, {"label": "shipping", "examples": null}, {"label": "account", "description": null}]"#;
        let labels = Label::list(given).unwrap();
        assert_eq!(labels[0], Label { label: "billing".into(), description: "Invoices.".into(), examples: vec!["Charged twice.".into()] });
        assert_eq!(labels[1..], [Label { label: "shipping".into(), ..Label::default() }, Label { label: "account".into(), ..Label::default() }]);
        for not_labels in ["", "{}", "[1]", r#"[{"description": "no label"}]"#, r#"[{"label": "a", "examples": "one text"}]"#, r#"[{"label": "a", "examples": [1]}]"#, r#"[{"label": 7}]"#] {
            assert!(Label::list(not_labels).is_err(), "{not_labels}");
        }
        let sorted = Sorted { label: "billing".into(), next: vec!["account".into()], cut_short: false };
        assert_eq!(sorted.json().to_string(), r#"{"cut_short":false,"label":"billing","next":["account"]}"#);
        let taught = Taught { labels: vec!["a".into(), "b".into()], taught: vec![3, 2], dropped: 1, cut_short: 0, kept: true };
        assert_eq!(taught.json().to_string(), r#"{"cut_short":0,"dropped":1,"kept":true,"labels":["a","b"],"taught":[3,2]}"#);
    }
}
