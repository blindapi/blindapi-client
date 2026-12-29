# Where the test data comes from

For this folder and `text/tests/fixtures`.

- **Pages and texts** (`pages.json`, `texts.json`) were written for these tests. The sites, people, accounts, card numbers and passwords in them are made up.
- **`button-targets.json`** is what a real browser says about made-up pages whose buttons send a form in different ways, and where it really sent the form. `button-targets.py` writes it.
- **`parts.json`** is what a real browser says about made-up pages that ask for more than one person's details. `parts.py` writes it.
- **`writes.json`** says what fields of many kinds, on made-up pages, hold after a text is written into them, and what the script that writes answers. It was written for the tests.
- **The models are made up too.** Each `client-model.bin` has the form of the file the service hands a device, with random numbers in it and a small vocabulary. The replies in the fixtures were written to say what the tests expect. A model file the service hands out is larger; its form is described in `page/src/model.rs` and `page/src/encoder.rs`.
- **`crypto/tests/fixtures/chains`** are the encryption parameters this library accepts, as a device receives them. They are public. The other files there are recorded numbers for made-up keys.

The vocabularies are short lists of word pieces taken from openly licensed tokenizers.
