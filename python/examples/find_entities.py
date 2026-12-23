import logging

from blindapi import BlindAPI

# Show what the client is doing as it works. Without this line the library logs nothing.
logging.basicConfig(level=logging.INFO)

text = "Zoë Müller-Lüdenscheidt moved from Zürich to São Paulo to work for Embraer."

# This device is signed in already: `blindapi sign-in` in a terminal, or client.sign_in().
# Leaving the block ends the session the request opened.
with BlindAPI("https://api.example") as client:
    # The text is encrypted on this device before it is sent, and the replies are opened here.
    found = client.heron.find(text)

# Each span is an entity. Its label is one of blindapi.heron.ENTITY_TYPES.
for entity in found.spans:
    print(entity.label, text[entity.start : entity.end])
# A stretch that could not be checked may hold entities: it is listed, never left out.
for stretch in found.unchecked:
    print("not checked:", stretch.start, stretch.end)
