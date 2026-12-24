# A text that brought back nothing is not sent twice

For a person who has not seen the code. The code is `unanswered.rs` beside this page; the models use it in `embed.rs` (Amber), `labels.rs` (Cascade) and `incomplete.rs` (Tacet and Heron). `rotation.md` has the promises about the key itself.

## The case

A program sends a collection of texts: to Amber for a vector, to Cascade for a label, to Tacet or Heron to find what is in them. Now and then a reply cannot be used. That text then has no vector or no label, or a stretch of it is marked as not checked. The library never sends a text again by itself because of that: whether a reply could be used depends a little on the device's secret key, and a service that knew which of its replies failed could work towards the key.

But the program around the library may do it without meaning to. A job that runs every night and sends "whatever has no result yet" sends exactly the texts that failed the night before. The service cannot read them, but it can count them. If it spoils one reply on purpose, the next night tells it how that one came out.

## What the device does now

- When a reply cannot be used, the device notes the text in the count it keeps for that key, in the same step in which it counts the failure. It keeps a scrambled fingerprint of the text and not the text. There are at most three, because a key is given up at its third failure.
- When the same text is asked for again under that key, the answer is the one it got the first time. For Amber that is no vector, and for Cascade no label. For Tacet and Heron it is the same incomplete result, with the same stretches marked as not checked: never one that reads as "nothing found". Nothing is sent, no session is opened and nothing is counted.
- For that, the device keeps an incomplete result of Tacet's or Heron's until the key is changed: the places and the kinds of what was found, and no word of the text.
- When the key has been changed, the text goes again by itself, once.
- A person can send one such text again with a call made for that (`embed_again_by_hand`, `classify_again_by_hand`, `text_again_by_hand`). It refuses every other text, it counts like any other request, and it writes a warning in the log each time.

## What this buys

- **The next night looks the same, however the replies came out.** An attack on a key works step by step, choosing each wrong answer by what the last one showed. Through this path the service now learns nothing until the key is no longer used, so there are no steps to take.
- **A text that always fails does not use up keys.** Sent anew by a program every night, it would fail every night, and every third night the device would have to make a new key and send up to 2,460 MB for it.

## What it does not buy

- **The limits still carry the argument, not this.** A key serves at most 10,000 pages, or 2,500 for Amber (a long text counts several), and three failures, and those numbers were chosen as if the service knew about every failure. That was so before this change and is so after it.
- **The service can still learn it later.** Once the key has been changed, the texts that failed go again and can be counted. The old key is used for nothing new by then, but what was sent under it stays protected by it, which is why the limits count such a failure in full.
- **The third failure shows at once,** because the device then changes its key.
- **It covers what the library sends, and nothing else.** A program that changes a text and tries again, puts the call for a person into a loop, or tells the service in some other way which texts have no vector gives it the same knowledge as before.
- **It is one device's memory.** Another device, a deleted key folder, or a version of the library up to 0.1.0a3 working in the same folder does not know what was noted.
- **Forms do not have it.** A person who tries a form again must be able to, so there a job that repeats what failed still shows it.
- **Teaching Cascade its labels does not have it either.** A set that is taught again goes whole, whatever came of it before, because one without the failed texts would be smaller by just that. That it is taught again can be seen.
- **A document that fails in three places at once** still costs a key each time it is sent, since that alone ends the key. It goes again under the next one.

## What it costs

A text whose reply failed keeps the result it had until the key is changed, which happens after 7,500 pages (1,875 for Amber), or until a person sends it again. A small collection may never get that far, so there the call for a person is the only way.

## The tests

In `sdk/tests/asked_again.rs` (Amber and Cascade) and `sdk/tests/asked_again_texts.rs` (Tacet and Heron), against a service played in memory that spoils the replies a test names.

- `a_nightly_job_shows_a_server_nothing_of_how_its_replies_came_out`: three nights of such a job. A service that spoils one or two replies of its choice sees exactly the same requests, on all three nights, as one that answers everything rightly.
- `a_text_that_gave_nothing_is_answered_from_the_device`, `a_text_another_program_got_nothing_for_a_moment_ago_is_not_sent`: also across runs of a program, and between two programs.
- `a_text_that_gave_nothing_goes_again_under_the_next_key`, `a_retired_key_keeps_no_text_back`: it is not kept back for longer than its key.
- `by_hand_a_text_that_gave_nothing_is_sent_once_more_and_no_other_is`: the call for a person, and that the limits hold for it.
- `the_log_tells_no_text_that_gave_nothing_from_one_that_has_its_vector`: the log says nothing either.
- `a_text_that_got_no_label_is_not_sent_again`: the same for Cascade.
- `a_nightly_job_over_documents_shows_a_server_nothing_of_how_its_replies_came_out`, `an_incomplete_result_is_given_again_as_it_was`, `an_incomplete_text_goes_again_under_the_next_key`, `by_hand_an_incomplete_text_is_sent_once_more_and_no_other_is`: the same for Tacet and Heron.
- `a_result_that_is_not_there_never_reads_as_nothing_found`: where the kept result is missing or damaged, the whole text is given back as not checked.

Nobody outside has reviewed this. The tests are by the author of the code.
