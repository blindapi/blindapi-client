import logging
import sys

from blindapi import BlindAPI
from blindapi.cascade import Label

# Show what the client is doing as it works. Without this line the library logs nothing.
logging.basicConfig(level=logging.INFO)

# This device is signed in already: `blindapi sign-in` in a terminal, or client.sign_in().
client = BlindAPI("https://api.example")

# Teach your own labels once: a sentence that describes each and, if you have them,
# examples. They are kept on this device under the name you give them.
if client.cascade.labels("support") is None:
    taught = client.cascade.teach(
        "support",
        [
            Label(
                "billing",
                "Questions about invoices, charges, refunds and payment methods.",
                ["I was charged twice for my subscription this month."],
            ),
            Label(
                "shipping",
                "Questions about delivery times, tracking numbers and lost parcels.",
                ["My parcel has been stuck in transit for a week."],
            ),
            Label(
                "account",
                "Questions about signing in, passwords and profile settings.",
                ["I forgot my password and the reset email never arrives."],
            ),
        ],
    )
    if not taught.kept:
        client.close()
        sys.exit("the labels could not be taught this time")

# Then sort any text. It is encrypted here before it is sent, and the reply is opened here.
sorted_as = client.cascade.classify("support", "Why is there an extra charge on my card?", most=3)
# Done: end the session, which keeps a machine running while it is open.
client.close()
if sorted_as is None:
    # The reply could not be used. Asking again gives the same answer.
    print("no label")
else:
    # Labels, best first. No score comes back.
    print(sorted_as.label, *sorted_as.next)
