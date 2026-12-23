import logging
import sys

from blindapi import BlindAPI

# Show what the client is doing as it works. Without this line the library logs nothing.
logging.basicConfig(level=logging.INFO)

texts = [
    "Why is there an extra charge on my card?",
    "The courier says my package was delivered but nothing came.",
]

# This device is signed in already: `blindapi sign-in` in a terminal, or client.sign_in().
# Leaving the block ends the session the request opened.
with BlindAPI("https://api.example") as client:
    # Each text is encrypted on this device before it is sent, and its reply is opened here.
    embeddings = [client.amber.embed(text) for text in texts]

if None in embeddings:
    # A reply could not be used. Asking again gives the same answer.
    sys.exit("no embedding for one of the texts")
# How close two texts are in meaning. Keep the vectors where you would keep the texts: they
# say about as much.
first, second = (embedding.vector for embedding in embeddings)
print(round(sum(a * b for a, b in zip(first, second)), 2))
