"""Tacet: finds personal and health information in a text.

The text is read and encrypted on this device, the service computes on it without seeing
it, and the replies are opened here. ``client.tacet.find(text)`` gives back what was found
and, with it, any stretch of the text that could not be checked: that is never the same as
nothing found.
"""

from __future__ import annotations

from blindapi._text import Found, Span, TextModel, TextProgress, Unchecked

__all__ = ["Found", "Span", "Tacet", "TextProgress", "Unchecked"]


class Tacet(TextModel):
    """``client.tacet``: finds personal and health information in a text.

    ``find(text)`` returns ``Found``; a span's ``label`` is the kind of personal information
    (``first_name``, ``phone_number``, ``email``, ...). An unchecked stretch is not free of
    personal information: treat it as you would personal information.
    """

    model = "tacet"
    #: The fast one of the two models offered for this job, with the same calls:
    #: ``client.tacet.fast.find(text)``.
    fast: "Tacet"
