# What key renewal promises, and what holds each promise

For a person who has not seen the code. The code is `rotation.rs` beside this page; its first comment has the exact order of the steps.

## What it is

A device has a secret key and a much larger set of public keys made from it, which it uploads. The service computes with the public keys and never has the secret one. A device uses one secret key for a limited number of requests, and stops using it early if three replies under it could not be read. Renewal is what happens around those two limits, so that a person using the device never meets them as something that stopped working: a new secret key is made on the device, its public keys are uploaded, the service and the device change over, and the old secret key is deleted. What was counted under it stays, so that the count can never begin again.

"Test" below means an automated test in this repository. The name in brackets is the test's, in the file named beside it (under `sdk/tests/` unless it says otherwise).

## The promises

**1. The two limits hold, whatever the service says.** A key sends at most 10,000 pages, or 2,500 for Amber, and nothing that asks for a reply after three unreadable ones. A page is what the service sees as one: a page of a form, or a window of a text, so that a long text counts several. (With one exception, which is off unless a program asks for it: a form task whose traffic has one shape still sends its last padding pages under the old key, and their replies are never opened.) A service that offers higher limits, stalls or refuses the new keys changes nothing: the old key stops where it always would. (`budget.rs`: `a_key_sends_its_budget_of_pages_and_not_one_more`, `nothing_a_server_sends_raises_a_limit_or_resets_a_count`; `rotation.rs`: `a_server_that_stalls_neither_holds_a_renewal_back_nor_stretches_the_old_key`)

**2. The work goes on while the next key is prepared.** At three quarters of the limit the next key is made and its keys are uploaded, while requests go on under the old one. (`rotation.rs`: `a_key_is_renewed_before_its_pages_run_out_while_it_goes_on_working`)

**3. A key that has stopped is replaced before the next request.** That request takes as long as a first set-up, and then goes through. If the replacement fails, the person is told why, and the old key stays unused. (`rotation.rs`: `a_request_on_a_retired_key_renews_it_first_and_then_goes`, `a_renewal_that_does_not_go_through_leaves_the_old_key_retired_and_is_carried_on`)

**4. Every key has its own count, and it is never set back.** A program that still holds an old key finds it marked as replaced and sends nothing more under it. (`tally.rs`: `a_count_is_of_one_key_and_is_begun_once`; `two_programs.rs`: `a_retired_key_never_gets_a_fresh_count`, `a_key_is_never_there_without_its_count`)

**5. A renewal that is cut off can be finished.** The tests stop a renewal at every single thing it writes down, one after another, and have another program carry it on. That includes the moment when the service has changed over and the device has not yet noted it. (`rotation.rs`: `a_renewal_stopped_at_any_write_is_carried_to_its_end_by_the_next_program`, `a_request_after_a_switch_nobody_noted_goes_under_the_key_the_service_has`; `two_programs.rs`: `a_set_up_after_a_switch_nobody_noted_settles_it`)

**6. Several programs on one computer can share the keys.** Two that renew at once end with one new key, a late one does not undo a newer renewal, and a set-up gives way to a renewal. If one program finishes the work while another is still at it, the slower one ends well too, at whatever point that happens. (`one_upload_two_programs.rs`, which tries every point; `two_programs.rs`, all of it.)

**7. The new key has nothing to do with the old one, and their uploads cannot be combined.** The new key is drawn at random. The random numbers inside an upload depend on the secret key it is for, so two keys never share them, even if something goes wrong with the device's own notes. (`crypto/src/keys.rs`: `one_root_never_grows_the_same_seeds_for_two_secrets`, `two_bundles_of_one_secret_never_put_one_error_under_two_halves`)

**8. A device does not go back to earlier encryption settings.** The service can move a device to later settings that this library knows, once for each. It cannot move it back, or to and fro. (`onward.rs`: `a_device_goes_forward_only_and_a_server_cannot_send_it_to_and_fro`; `two_programs.rs`: `a_device_is_not_taken_back_by_a_file_that_was_held_back`, `what_a_late_program_puts_back_of_earlier_parameters_is_not_used`)

**9. A service that lies about the change is found out.** If it says it changed over and did not, replies under the new key cannot be read. Three of those stop that key, and it is renewed in turn. (`rotation.rs`: `a_server_that_lies_about_the_switch_is_found_out_by_the_new_keys_own_count`)

**10. Nothing is sent again because a reply could not be read.** A request that was on its way at the moment of the change is sent once more under the new key, and the device decides that from its own notes. A reply that arrived and could not be read is dropped. (`rotation.rs`: `a_request_on_its_way_at_the_switch_is_sent_once_more_under_the_new_key`, `nothing_is_sent_again_unless_the_key_was_changed_and_then_once`)

**11. Folders and programs of the earlier versions are handled.** An old folder keeps its key and its count. An old program still running on the same folder stops by itself. (`two_programs.rs`: `a_program_of_an_earlier_version_stops_and_spends_no_other_keys_budget`, `a_key_replaced_by_an_earlier_version_is_noticed_by_a_program_that_runs`)

**12. Keys the service no longer has are replaced, and not without end.** The service keeps uploaded keys for a limited time, and their owner can delete them. The next request then makes a new secret key, says why, uploads its keys and goes through; the old key sends nothing more, and its count stays where it was. A service that goes on saying that the keys are gone gets them at most three times in 30 days for each kind of key. After that the device sends no more of them for this reason by itself and tells the person to run the set-up. This limit is about keys that the service no longer has: a key that stops at one of its two limits (above) is replaced as often as that happens, also where three replies could not be read. (`keys_gone.rs`, all of it)

## What is not tested, or not checked by anyone else

- **Nobody outside has finished reviewing it.** A review by an outside cryptographer is still to be done.
- **A service may not take a second upload beside the first.** The device then finishes the new upload only at the moment of the change, and the next request waits until the service has the new keys. That way is tested too.
- **The tests use keys of a small made-up size.**
- **The numbers were not checked again here.** Why 10,000, 2,500 and three is argued in `tally.rs`; the numbers are the authors' choice. This page says only that the limits hold, not that they are the right ones.
- **A real power cut or a full disk** was imitated by refusing to write. No computer was switched off.
- **Windows, and folders shared over a network,** have not been tried. A key folder is meant for one computer.
- **Counting beside a Node program:** both sides follow one rule for taking turns, and the Rust side is tested against lock files written the way Node writes them. The two running at once is for the Node package's own tests to show.
- **A reply counts as unreadable after it is opened.** If the program is stopped in the instant between the two, that one failure is not counted. The service cannot choose that instant. A reply that crashed the opening itself would be counted, except in a browser, where such a crash cannot be caught.
- **Models that share a kind of key have to be moved to later settings together.** One that is left behind cannot work until its release follows. This is by design.

## How far the tests themselves were checked

A test only counts if it fails when the thing it protects is taken away. The protections in this code, and in the mode that gives a form task's traffic one shape (`shape.rs`), were taken out one at a time to see a test fail for each. This does not show that the list of protections is complete: the author of the code made it.
