import sys

from blindapi import BlindAPI

# Read private text from a file or from standard input, never with input(): what is typed
# at Python's prompt is kept in its history file.
text = sys.stdin.read()

# progress=True shows how far a call is at a terminal; without it nothing is shown.
with BlindAPI("https://api.example", progress=True) as client:
    if not client.signed_in:
        # Once per device: this shows an address and a code to allow in a browser.
        client.sign_in()
    # The first request sets this device up, which takes a while.
    # The text is encrypted on this device before it is sent, and the replies are opened here.
    found = client.tacet.find(text)
# Leaving the block ended the session. An open session keeps a machine running.

for span in found.spans:
    print(span.label, text[span.start : span.end])
# A stretch that could not be checked is listed. It is never the same as nothing found.
for stretch in found.unchecked:
    print("not checked:", stretch.start, stretch.end)
# Every finding replaced by its kind, and anything unchecked by [unchecked].
print(found.redacted)
